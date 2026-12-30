#!/usr/bin/env python3
# Part of the Austral project, under the Apache License v2.0 with LLVM Exceptions.
# See LICENSE file for details.
#
# SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
"""
This script runs the end-to-end tests of the compiler.
"""
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time
from concurrent.futures import ProcessPoolExecutor, Future

#
# Constants
#

# The `test-programs/` directory.
DIR: str = "test-programs/"

# How many tests may compile at once.
#
# `ProcessPoolExecutor()` defaults to one worker per CPU. Each worker runs the
# compiler (and several fixtures also run the JIT), and a full default run on a
# 12-core host with 12 GB of RAM exhausted memory: more compiling at once is
# not the same as finishing sooner. A full run does not need more than this,
# and `worker_count` caps it further on a smaller host or a smaller selection.
MAX_WORKERS: int = 4

# `./austral` links the cranelift bridge as a shared library. Callers used to
# have to export `LD_LIBRARY_PATH` themselves; without it every fixture died at
# the loader with `libaustral_cranelift_bridge.so: cannot open shared object
# file`, which says nothing about the fixture. The runner now finds the bridge
# itself: both the tree root and the bridge's release directory, ahead of
# whatever the caller already had (a caller's entry stays usable, it just does
# not have to carry ours).
_ROOT: str = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
_BRIDGE_DIRS: list[str] = [
    _ROOT,
    os.path.join(_ROOT, "safestos", "cranelift", "target", "release"),
]
os.environ["LD_LIBRARY_PATH"] = os.pathsep.join(
    _BRIDGE_DIRS
    + ([os.environ["LD_LIBRARY_PATH"]] if os.environ.get("LD_LIBRARY_PATH") else [])
)

# What counts as a module source. A `source-copy.txt` fixture is compared over
# exactly these, so the copy is held to the modules its origin declares and to
# nothing else (a neighbour like `RequestStateReference.rs` is not copied).
MODULE_SUFFIXES: tuple[str, ...] = (".aui", ".aum")


def module_sources(directory: str) -> list[str]:
    """The `*.aui`/`*.aum` file names directly inside `directory`."""
    return sorted(
        name for name in os.listdir(directory) if name.endswith(MODULE_SUFFIXES)
    )


#
# Error Reporting
#


def report(properties, outputs):
    print("\n\n--- BEGIN ERROR ---")
    for name, value in properties:
        print(f"{name}: {value}")
    for name, value in outputs:
        print(f"--- BEGIN {name} ---")
        print(value)
        print(f"--- END {name} ---\n")
    print("--- END ERROR ---")
    exit(-1)


#
# Classes
#


class Test(object):
    """
    Base class of test objects.
    """

    name: str
    suite_name: str
    directory: str
    c_path: str
    bin_path: str

    def __init__(self, name: str, suite_name: str, directory: str, cli: str | None):
        self.name = name
        self.suite_name = suite_name
        self.directory = directory
        self.cli = cli
        ident: str = suite_name + "_" + name
        self.c_path = "/tmp/austral_e2e_" + ident + ".c"
        self.bin_path = "/tmp/austral_e2e_" + ident + ".bin"


class TestSuccess(Test):
    """
    A test that is expected to succeed.
    """

    expected_output: str | None
    compile_only: bool

    def __init__(
        self,
        name: str,
        suite_name: str,
        directory: str,
        cli: str | None,
        expected_output: str | None,
        compile_only: bool = False,
    ):
        super().__init__(name, suite_name, directory, cli)
        self.expected_output = expected_output
        self.compile_only = compile_only


class TestFailure(Test):
    """
    A test that is expected to fail when compiling the code.
    """

    expected_compiler_error: str

    def __init__(
        self,
        name: str,
        suite_name: str,
        directory: str,
        cli: str | None,
        expected_compiler_error: str,
    ):
        super().__init__(name, suite_name, directory, cli)
        self.expected_compiler_error = expected_compiler_error


class TestProgramFailure(Test):
    """
    A test that is expected to compile successfully, but the compiled program
    should return a failure exit code, and print to stderr.
    """

    expected_program_stderr: str

    def __init__(
        self,
        name: str,
        suite_name: str,
        directory: str,
        cli: str | None,
        expected_program_stderr: str,
    ):
        super().__init__(name, suite_name, directory, cli)
        self.expected_program_stderr = expected_program_stderr


class TestFixtureCopy(Test):
    """
    A case that checks a fixture copy still matches the fixture it came from.

    A suite that copies a module (rather than compiling the example in place)
    cannot see the example change: the copy keeps compiling the old program and
    the suite goes on passing. `source-copy.txt` names the origin directory
    relative to the repository root; this case compares the set of `*.aui` and
    `*.aum` names on both sides and each file's bytes. An origin with no module
    sources is a failure, so the comparison cannot pass vacuously.
    """

    source_dir: str

    def __init__(
        self, name: str, suite_name: str, directory: str, source_dir: str
    ):
        super().__init__(name=name, suite_name=suite_name, directory=directory, cli=None)
        self.source_dir = source_dir


class TestLoaderPath(Test):
    """
    A case with no source: it checks the runner's own loader setup.

    The suite's other cases all prove something about Austral code; this one
    proves that `./austral` starts because the runner put the bridge on the
    loader's path, not because whoever invoked the runner had exported
    `LD_LIBRARY_PATH`.
    """

    note: str

    def __init__(self, name: str, suite_name: str, directory: str, note: str):
        super().__init__(name, suite_name, directory, cli=None)
        self.note = note


class TestResult(object):
    """
    Base class of test results.
    """

    test: Test

    def __init__(self, test: Test):
        self.test = test


class TestPass(TestResult):
    """
    Represents a passing test.
    """

    def __init__(self, test: Test):
        super().__init__(test)


class TestFail(TestResult):
    """
    Represents a test that failed.
    """

    austral_cmd: list[str] | None
    cc_cmd: list[str] | None
    reason: str
    outputs: list[tuple[str, str]]

    def __init__(
        self,
        test: Test,
        austral_cmd: list[str] | None,
        cc_cmd: list[str] | None,
        reason: str,
        outputs: list[tuple[str, str]],
    ):
        super().__init__(test)
        self.austral_cmd = austral_cmd
        self.cc_cmd = cc_cmd
        self.reason = reason
        self.outputs = outputs


#
# Reporting
#


def report_test_results(results: list[TestResult]):
    fails: list[TestFail] = []

    for result in results:
        if isinstance(result, TestPass):
            report_pass(result)
        elif isinstance(result, TestFail):
            report_fail(result)
            fails.append(result)
        else:
            raise ValueError("Unknown test result type: ", result)

    if fails:
        with open("FAILURES.txt", "w") as stream:
            for fail in fails:
                report_fail_details(fail, stream)

        print("\n\nDetailed failures written to FAILURES.txt")


def report_pass(result: TestPass):
    suite: str = result.test.suite_name
    name: str = result.test.name
    print(f"{suite.ljust(45)}  {name.ljust(45)}  PASS")


def report_fail(result: TestFail):
    suite: str = result.test.suite_name
    name: str = result.test.name
    print(f"{suite.ljust(45)}  {name.ljust(45)}  FAIL")


def report_fail_details(result: TestFail, stream):
    print("Suite:", result.test.suite_name, file=stream)
    print("Test:", result.test.name, file=stream)
    print("C File:", result.test.c_path, file=stream)
    print("Bin File:", result.test.bin_path, file=stream)
    print("Austral command:", try_join(result.austral_cmd), file=stream)
    print("GCC command:", try_join(result.cc_cmd), file=stream)
    print("Reason:", result.reason, file=stream)
    for key, value in result.outputs:
        print(key, file=stream)
        for line in value.split("\n"):
            print(f"\t{line}", file=stream)
        print(file=stream)
    print("\n\n\n\n\n", file=stream)


def try_join(l: list[str] | None) -> str:
    if l is None:
        return ""
    else:
        return " ".join(l)


#
# Collection
#

# The suites the default run compiles, in run order.
#
# This is the list the runner's no-argument invocation uses. It is explicit so
# that wiring a suite is a recorded decision rather than a side effect of a
# directory existing: `collect_tests` refuses a `suites/` directory this tuple
# does not name (a suite nobody compiles), and refuses a name with no directory
# (a stale entry). Adding a suite is therefore an edit here; dropping one is an
# edit too, and both cannot happen silently.
DEFAULT_SUITES: tuple[str, ...] = (
    "001-trivial",
    "002-constants",
    "003-record",
    "004-union",
    "005-fixed-string",
    "006-linearity",
    "007-borrowing",
    "008-typeclasses",
    "009-names",
    "010-functions",
    "011-bugs",
    "012-numbers",
    "013-ref-transforms",
    "014-int-constants",
    "015-mutability",
    "016-spans",
    "017-austral-memory",
    "018-group-borrow",
    "019-extern-rust",
    "020-liquid-syntax",
    "021-virtio",
    "022-gpu",
    # 022-distributed: D17's linear wrappers. Five compile-time fixtures pin the
    # refusals the wrapper types exist for (copy, use-after-submit, double
    # receipt, wrong-state access, leak); the positive transport and the host
    # authority's forged-ID/replay cases run in scripts/check-distributed-wrappers.
    "022-distributed",
    "023-liquid-index-closure",
    "023-runner-loader",
    "024-gpu-jobs",
    "024-liquid-split",
    "025-gpu-f32",
    "025-linear-handles",
    "026-gpu-bounded-fold",
    # 027-handle-pragma: the `Handle_Ownership` pragma's two typing refusals (a
    # dispose import whose signature is not the wrapper ABI, and the pragma on a
    # function that is not a foreign import). Both are fixtures with captured
    # stderr, so a reworded diagnostic is a fixture update.
    "027-handle-pragma",
    # 027-liquid-descent: L11e's opt-in `Liquid_Descent` pragma — one measure
    # printed by both the fold and the descent function, and two fixtures whose
    # recursive call is refused (the original argument, a rebuilt value).
    "027-liquid-descent",
    # 028-distributed-request-state: D16's first total transition. The lifecycle
    # runs through the CPS JIT and is diffed against the Rust reference by
    # `scripts/check-request-state`; the other three fixtures pin the totality
    # gate's refusals (foreign call, loop, recursion).
    "028-distributed-request-state",
    # 029-pkg-totality: the package totality pass end to end — a
    # structurally descending fold accepted (compile-only: a by-value
    # recursive union has no C representation), and the two refusals that
    # keep the rule strict (the original argument, and a mutual cycle).
    "029-pkg-totality",
    # 030-liquid-family: L12.1's explicit index sorts — one accepted
    # length-preserving `map`/`copy` pair (compile-only: a by-value recursive
    # union has no C representation) and three refusals (wrong element width,
    # a branch binder at declaration level, a branch equality used after its
    # `case`).
    "030-liquid-family",
    # 031-liquid-dependent: L12.2's dependent result index with its call-site
    # substitution, the conversion-checked `Liquid_Eq` and the labelled
    # `Liquid_Assume`, plus the three refusals that keep them honest.
    "031-liquid-dependent",
    # 032-liquid-law: L12.3's inductive law, checked per constructor branch
    # with the structural self-call as the induction hypothesis and one stated
    # rewrite rule for the step case.
    "032-liquid-law",
    # 033-liquid-tree-law: the same law on a binary family whose step
    # constructor has two recursive slots — one index hypothesis per slot,
    # an index of `1 + (left + right)`, and a measure that must read both.
    "033-liquid-tree-law",
    # 034-lfi-ring: L9's module-side binding, whose `Ring` is a linear value
    # over the host's ring control page. The accepted fixture attaches and
    # detaches once; the two refusals are the use-after-consume and the leak
    # the linearity checker has to catch rather than leave to the host.
    "034-lfi-ring",
    # 040-egison: the Egison-style matcher library. The two fixtures pin the
    # linear-cursor refusals (double close, use after close). Behavioural
    # conformance is scripts/egison-conformance, which drives the CPS/JIT
    # server because the C backend miscompiles raw Address indexing.
    "040-egison",
    # 041-tent2m-aui: UL3's `.aui` contract surface — fock_sirk, ode_sirk and
    # sirk_core_model hand their `f64` figures over as `[lo, hi]` enclosures on
    # the `2M` tent horizon, and the body that hands back the bare float is
    # refused.
    "041-tent2m-aui",
    # 042-crt-aui: UL3b's `.aui` contract surface — `CrtFrame[k, P, S]` and
    # `ExactCrtRat[q, S, P]` carry the centered wraparound margin and the
    # `q.den | S` hypothesis as stated requirements, and the body that drops the
    # tag and hands back a bare `Int64` is refused.
    "042-crt-aui",
    # 043-pcnl-aui: UL4's `.aui` surface for `../unfer/pcnl` — the transfer
    # pool's N6 requirements, the exact simplex, the SWA basin/window pair and
    # the distillation spread certificate. The four refusals are the
    # prohibitions the packet names: a test-split leak, a mean-only target, an
    # unaligned average and a canary-to-DT coercion, each a type error rather
    # than a runtime check.
    "043-pcnl-aui",
)


def collect_tests(
    suites_dir: str | None = None,
    suites: tuple[str, ...] | None = None,
) -> list[Test]:
    """
    Get the tests of every suite in `DEFAULT_SUITES`.

    Raises `ValueError` when `suites/` and `DEFAULT_SUITES` disagree, in either
    direction: an unlisted suite would be compiled by no default run, and a
    listed suite with no directory is a stale entry.

    `suites_dir` and `suites` name another pair to collect from. The defaults
    are the repository's, so the CLI needs no arguments; the parameters exist so
    `test_runner.py` can hold the disagreement rule to a scratch pair instead of
    planting directories in the tree.
    """
    # Result aggregator.
    tests: list[Test] = []
    # Find the `suites/`` directory.
    if suites_dir is None:
        suites_dir = os.path.join(DIR, "suites")
    if suites is None:
        suites = DEFAULT_SUITES
    # Find the test suites.
    discovered: list = sorted(
        name
        for name in os.listdir(suites_dir)
        if os.path.isdir(os.path.join(suites_dir, name))
    )
    unwired: list = [name for name in discovered if name not in suites]
    missing: list = [name for name in suites if name not in discovered]
    if unwired:
        raise ValueError(
            "Suite(s) present in suites/ but not wired into DEFAULT_SUITES, so "
            "the default run compiles none of them: "
            + ", ".join(unwired)
            + ". Add them to DEFAULT_SUITES in test-programs/runner.py."
        )
    if missing:
        raise ValueError(
            "Suite(s) named in DEFAULT_SUITES with no directory under suites/: "
            + ", ".join(missing)
            + ". Remove them from DEFAULT_SUITES in test-programs/runner.py."
        )
    suite_names: list = list(suites)
    # Iterate over each test suite.
    for suite_name in suite_names:
        # Find the tests in this suite.
        suite_dir: str = os.path.join(suites_dir, suite_name)
        test_names: list = sorted(
            [name for name in os.listdir(suite_dir) if name != "README.md"]
        )
        # Iterate over each test.
        for test_name in test_names:
            test_dir: str = os.path.join(suite_dir, test_name)
            expected_error: str | None = _get_file_contents(
                test_dir, "austral-stderr.txt"
            )
            expected_output: str | None = _get_file_contents(
                test_dir, "program-stdout.txt"
            )
            program_stderr: str | None = _get_file_contents(
                test_dir, "program-stderr.txt"
            )
            cli: str | None = _get_file_contents(test_dir, "cli.txt")
            compile_only: bool = (
                _get_file_contents(test_dir, "compile-only.txt") is not None
            )
            loader_note: str | None = _get_file_contents(test_dir, "loader-path.txt")
            source_copy: str | None = _get_file_contents(test_dir, "source-copy.txt")
            if source_copy is not None:
                # An extra case beside the program: the runner checks the
                # copied sources still match their origin, then the metadata
                # below decides what the program itself is expected to do.
                tests.append(
                    TestFixtureCopy(
                        name=test_name + "/copy",
                        suite_name=suite_name,
                        directory=test_dir,
                        source_dir=source_copy,
                    )
                )
            if loader_note is not None:
                # Not a program: the runner checks its own environment.
                tests.append(
                    TestLoaderPath(
                        name=test_name,
                        suite_name=suite_name,
                        directory=test_dir,
                        note=loader_note,
                    )
                )
                continue
            if (expected_error is not None) and (expected_output is not None):
                raise ValueError(
                    "Can't have both `austral-stderr.txt` and `program-stdout.txt` in the same test."
                )
            if compile_only and (expected_output is not None or program_stderr is not None):
                raise ValueError(
                    "`compile-only.txt` means the program is never run, so it cannot "
                    "also expect `program-stdout.txt` or `program-stderr.txt`."
                )
            elif (expected_error is not None) and (expected_output is None):
                # The test should fail to compile, and the compiler output must
                # match the contents of the file.
                tests.append(
                    TestFailure(
                        name=test_name,
                        suite_name=suite_name,
                        directory=test_dir,
                        cli=cli,
                        expected_compiler_error=expected_error,
                    )
                )
            elif (expected_error is None) and (expected_output is not None):
                # The program should compile, run successfully, produce stdout
                # that matches the contents of the file.
                tests.append(
                    TestSuccess(
                        name=test_name,
                        suite_name=suite_name,
                        directory=test_dir,
                        cli=cli,
                        expected_output=expected_output,
                        compile_only=compile_only,
                    )
                )
            # There is neither an `austral-stderr.txt` nor an `program-stdout.txt `file.
            else:
                if program_stderr is None:
                    # The program should compile and run successfully and produce no
                    # stdout.
                    tests.append(
                        TestSuccess(
                            name=test_name,
                            suite_name=suite_name,
                            directory=test_dir,
                            cli=cli,
                            expected_output=None,
                            compile_only=compile_only,
                        )
                    )
                else:
                    # The program should compile successfully, return a failure
                    # exit code, and print stderr.
                    tests.append(
                        TestProgramFailure(
                            name=test_name,
                            suite_name=suite_name,
                            directory=test_dir,
                            cli=cli,
                            expected_program_stderr=program_stderr,
                        )
                    )
    return tests


def _get_file_contents(test_dir: str, filename: str) -> str | None:
    if os.path.isfile(os.path.join(test_dir, filename)):
        with open(os.path.join(test_dir, filename), "r") as stream:
            data: str = stream.read().strip()
            if not data:
                raise ValueError(f"`{filename}` exists, but it is empty.")
            return data
    else:
        return None


#
# EX8e: pure test-verdict cache and reaching-cone selection
#

TEST_CACHE_SCHEMA = "austral.test-verdict/1"

_CACHE_VERIFY_MODES = {"full", "verify", "dirty", "remember"}


def _cache_verify_mode() -> str:
    value = os.environ.get("AUSTRAL_CACHE_VERIFY", "remember").strip().lower()
    if value == "verify":
        return "full"
    return value if value in _CACHE_VERIFY_MODES else "remember"


def _test_cache_enabled() -> bool:
    value = os.environ.get("AUSTRAL_NO_TEST_CACHE", "").strip().lower()
    return value not in ("1", "true", "on", "yes")


def _test_cache_root() -> str | None:
    if not _test_cache_enabled():
        return None
    explicit = os.environ.get("AUSTRAL_CACHE_DIR", "").strip()
    if explicit:
        if explicit.lower() in ("0", "off"):
            return None
        if not os.path.isabs(explicit) or ".." in explicit.split("/"):
            print(f"runner: refusing cache root {explicit!r} (must be absolute without '..')", file=sys.stderr)
            return None
        cwd = os.path.realpath(os.getcwd())
        real = os.path.realpath(explicit)
        if real == cwd or real.startswith(cwd + os.sep):
            print(f"runner: refusing cache root {explicit!r} inside the checkout", file=sys.stderr)
            return None
        return os.path.join(explicit, "test-verdicts")
    base = os.environ.get("XDG_CACHE_HOME", "").strip()
    if not base:
        home = os.environ.get("HOME", "").strip()
        base = os.path.join(home, ".cache") if home else os.path.join(tempfile.gettempdir(), "austral-cache")
    return os.path.join(base, "austral", "cache", "test-verdicts")


def _sha256_bytes(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def _framed(label: str, value: str) -> str:
    data = value.encode("utf-8")
    return f"{len(label)}:{label}{len(data)}:{value}"


_CC_IDENTITY: str | None = None


def _cc_identity() -> str:
    """Identity of the C compiler the runner executes, not just its name."""
    global _CC_IDENTITY
    if _CC_IDENTITY is not None:
        return _CC_IDENTITY
    path = shutil.which("gcc") or "<absent>"
    version = ""
    if path != "<absent>":
        try:
            done = subprocess.run(
                [path, "--version"],
                stdout=subprocess.PIPE,
                stderr=subprocess.PIPE,
                timeout=5,
            )
            lines = done.stdout.decode("utf-8", errors="replace").splitlines()
            version = lines[0].strip() if lines else ""
        except (OSError, subprocess.SubprocessError):
            version = ""
    _CC_IDENTITY = _framed("gcc", path) + _framed("gcc_version", version)
    return _CC_IDENTITY


def _stage_digest() -> str | None:
    """Whole-image StageId: compiler executable + bridge + runner + C toolchain."""
    compiler = os.path.join(_ROOT, "austral")
    try:
        with open(compiler, "rb") as stream:
            image = stream.read()
    except OSError:
        return None
    if not image:
        return None
    h = hashlib.sha256()
    h.update(_framed("schema", TEST_CACHE_SCHEMA).encode("utf-8"))
    h.update(_framed("compiler", _sha256_bytes(image)).encode("utf-8"))
    bridge = os.path.join(_ROOT, "libaustral_cranelift_bridge.so")
    release = os.path.join(_ROOT, "safestos", "cranelift", "target", "release", "libaustral_cranelift_bridge.so")
    for path in (bridge, release):
        if os.path.isfile(path):
            with open(path, "rb") as stream:
                b = stream.read()
            if b:
                h.update(_framed("bridge", _sha256_bytes(b)).encode("utf-8"))
                break
    with open(os.path.abspath(__file__), "rb") as stream:
        h.update(_framed("runner", _sha256_bytes(stream.read())).encode("utf-8"))
    h.update(_framed("cc", _cc_identity()).encode("utf-8"))
    return h.hexdigest()


_ENV_PREFIXES = ("AUSTRAL_", "AUSTRALVM_", "AVM_", "WHY3_", "UNFER_", "EGISON_", "CPS_")


def _audited_env_digest() -> str:
    # Cache-control variables select how this cache is used, not what a test
    # computes; excluding them keeps one key across remember/dirty/full runs.
    cache_controls = {
        "AUSTRAL_CACHE_VERIFY",
        "AUSTRAL_NO_TEST_CACHE",
        "AUSTRAL_CACHE_DIR",
        "AUSTRAL_CACHE_ROOT",
        "AUSTRAL_CACHE_MAX_AGE_DAYS",
        "AUSTRAL_STD_STORE",
    }
    audited_extra = {"PATH", "HOME", "XDG_CONFIG_HOME", "NETCERT"}
    items = sorted(
        (name, value)
        for name, value in os.environ.items()
        if (name.startswith(_ENV_PREFIXES) or name in audited_extra)
        and name not in cache_controls
    )
    h = hashlib.sha256()
    for name, value in items:
        h.update(_framed(name, value).encode("utf-8"))
    return h.hexdigest()


def _cone_files(test: Test) -> list[str]:
    """The transitive input cone of a fixture.

    Includes every regular file in the fixture directory (sources, expected
    output/stderr, metadata), module sources named by `cli.txt` (which often
    live under `stdlib/` or `examples/`), and same-directory imports of any
    module source in that set.
    """
    directory = test.directory
    initial: set[str] = set()
    if os.path.isdir(directory):
        for name in sorted(os.listdir(directory)):
            path = os.path.join(directory, name)
            if os.path.isfile(path):
                initial.add(os.path.abspath(path))
    cli = test.cli
    if cli is None:
        cli_path = os.path.join(directory, "cli.txt")
        if os.path.isfile(cli_path):
            try:
                with open(cli_path, "r", encoding="utf-8", errors="replace") as stream:
                    cli = stream.read()
            except OSError:
                cli = None
    if cli:
        command = cli.replace("$DIR", directory).replace("$C_PATH", test.c_path)
        excluded = {
            os.path.abspath(test.c_path),
            os.path.abspath(test.bin_path),
        }
        for token in re.split(r"\s+", command.strip()):
            if not token:
                continue
            value = token.split("=", 1)[1] if token.startswith("-") and "=" in token else token
            for piece in value.split(","):
                piece = piece.strip().strip("'\"")
                if not piece or piece.startswith("-") or not piece.endswith(MODULE_SUFFIXES):
                    continue
                for base in (os.getcwd(), _ROOT):
                    candidate = piece if os.path.isabs(piece) else os.path.join(base, piece)
                    if os.path.isfile(candidate):
                        absolute = os.path.abspath(candidate)
                        if absolute not in excluded:
                            initial.add(absolute)
                        break
    wanted = sorted(initial)
    seen = set(wanted)
    index = 0
    while index < len(wanted):
        path = wanted[index]
        index += 1
        if not path.endswith(MODULE_SUFFIXES):
            continue
        try:
            with open(path, "r", encoding="utf-8", errors="replace") as stream:
                text = stream.read()
        except OSError:
            continue
        parent = os.path.dirname(path)
        for imported in re.findall(r"\bimport\s+([A-Za-z_][A-Za-z0-9_.]*)", text):
            short = imported.split(".")[-1]
            for suffix in (".aui", ".aum"):
                candidate_path = os.path.abspath(os.path.join(parent, short + suffix))
                if os.path.isfile(candidate_path) and candidate_path not in seen:
                    seen.add(candidate_path)
                    wanted.append(candidate_path)
    return wanted


def _module_cone_text(test: Test) -> str:
    chunks: list[str] = []
    for path in _cone_files(test):
        if not path.endswith(MODULE_SUFFIXES):
            continue
        try:
            with open(path, "r", encoding="utf-8", errors="replace") as stream:
                chunks.append(stream.read())
        except OSError:
            pass
    return "\n".join(chunks)


def _cone_digest(test: Test) -> str | None:
    files = _cone_files(test)
    if not files:
        return None
    h = hashlib.sha256()
    h.update(_framed("schema", TEST_CACHE_SCHEMA).encode("utf-8"))
    base = os.path.abspath(test.directory)
    for path in sorted(files):
        try:
            with open(path, "rb") as stream:
                data = stream.read()
        except OSError:
            return None
        rel = os.path.relpath(path, base)
        h.update(_framed("path", rel).encode("utf-8"))
        h.update(_framed("bytes", _sha256_bytes(data)).encode("utf-8"))
    return h.hexdigest()


def _meta_caps(test: Test) -> list | None:
    meta_path = os.path.join(test.directory, "test-meta.json")
    if not os.path.isfile(meta_path):
        return None
    try:
        with open(meta_path, "r", encoding="utf-8") as stream:
            meta = json.load(stream)
        caps = meta.get("caps") if isinstance(meta, dict) else None
        if isinstance(caps, list):
            return caps
        return ["unknown-meta"]
    except (OSError, ValueError):
        return ["invalid-meta"]


def is_pure_test(test: Test) -> bool:
    """Strict purity check: an impure/capability test never enters the cache."""
    if isinstance(test, (TestFixtureCopy, TestLoaderPath)):
        return False
    caps = _meta_caps(test)
    if caps is not None:
        return len(caps) == 0
    if os.path.isfile(os.path.join(test.directory, "pure.txt")):
        return True
    # A CLI test invokes an external command; unless it declares purity with
    # metadata, never infer purity from its source text.
    if test.cli is not None:
        return False
    if isinstance(test, TestSuccess) and test.compile_only:
        return True
    if isinstance(test, TestFailure):
        return True
    if isinstance(test, TestProgramFailure):
        return False
    forbidden = re.compile(
        r"\b(print|printLn|readLine|RootCapability|surrenderRoot|argumentCount|"
        r"nthArgument|countdown|embed|clock|socket|readFile|writeFile|system|foreign|extern)\b"
        r"|@embed|\b(uk_|uz_|rs_)[A-Za-z0-9_]*"
    )
    return forbidden.search(_module_cone_text(test)) is None


def _test_cache_key(test: Test) -> str | None:
    if not is_pure_test(test):
        return None
    root = _test_cache_root()
    if root is None:
        return None
    stage = _stage_digest()
    if stage is None:
        return None
    cone = _cone_digest(test)
    if cone is None:
        return None
    h = hashlib.sha256()
    for label, value in (
        ("schema", TEST_CACHE_SCHEMA),
        ("stage", stage),
        ("cone", cone),
        ("env", _audited_env_digest()),
        ("test", test.suite_name + "/" + test.name),
    ):
        h.update(_framed(label, value).encode("utf-8"))
    return h.hexdigest()


def _test_cache_path(key: str) -> str | None:
    root = _test_cache_root()
    if root is None:
        return None
    return os.path.join(root, key + ".json")


def _test_cache_read(key: str) -> str | None:
    path = _test_cache_path(key)
    if path is None or not os.path.isfile(path):
        return None
    try:
        with open(path, "r", encoding="utf-8") as stream:
            data = json.load(stream)
        if (
            isinstance(data, dict)
            and data.get("schema") == TEST_CACHE_SCHEMA
            and data.get("key") == key
            and data.get("verdict") in ("pass", "fail")
        ):
            return str(data["verdict"])
    except (OSError, ValueError):
        return None
    return None


def _test_cache_write(key: str, verdict: str) -> None:
    path = _test_cache_path(key)
    if path is None:
        return
    try:
        os.makedirs(os.path.dirname(path), exist_ok=True)
        tmp = f"{path}.tmp.{os.getpid()}.{time.time_ns()}"
        with open(tmp, "w", encoding="utf-8") as stream:
            json.dump({"schema": TEST_CACHE_SCHEMA, "key": key, "verdict": verdict}, stream)
        os.replace(tmp, path)
    except OSError:
        pass


def _test_cache_delete(key: str) -> None:
    path = _test_cache_path(key)
    if path is None:
        return
    try:
        os.remove(path)
    except OSError:
        pass


def select_tests_reaching(tests: list[Test], symbol: str) -> list[Test]:
    """Reaching-cone selection: tests whose transitive source cone contains symbol."""
    pattern = re.compile(r"\b" + re.escape(symbol) + r"\b")
    selected: list[Test] = []
    for test in tests:
        if isinstance(test, (TestFixtureCopy, TestLoaderPath)):
            continue
        if pattern.search(_module_cone_text(test)):
            selected.append(test)
    return selected


#
# Test Execution
#


def run_test(test: Test, replace_stderr: bool) -> TestResult | None:
    try:
        key = _test_cache_key(test)
        mode = _cache_verify_mode()
        if key is not None and mode != "dirty":
            cached = _test_cache_read(key)
            if cached == "pass":
                if mode != "full":
                    return TestPass(test=test)
                fresh = run_test_inner(test, replace_stderr)
                if isinstance(fresh, TestPass):
                    return fresh
                _test_cache_delete(key)
                return TestFail(
                    test=test,
                    austral_cmd=None,
                    cc_cmd=None,
                    reason="test verdict cache Conflict: cached pass differs from a fresh run under AUSTRAL_CACHE_VERIFY=full",
                    outputs=[("CACHE KEY", key)],
                )
        result: TestResult = run_test_inner(test, replace_stderr)
        if key is not None:
            if isinstance(result, TestPass):
                _test_cache_write(key, "pass")
            else:
                # A stale pass entry must not survive a fresh failing run
                # (notably under verify=dirty, which skips the lookup).
                _test_cache_delete(key)
        return result
    except Exception as e:
        print(e)
        return None


def run_test_inner(test: Test, replace_stderr: bool) -> TestResult:
    if isinstance(test, TestSuccess):
        return _run_success_test(test)
    elif isinstance(test, TestFailure):
        return _run_failure_test(test, replace_stderr)
    elif isinstance(test, TestProgramFailure):
        return _run_program_failure_test(test)
    elif isinstance(test, TestFixtureCopy):
        return _run_fixture_copy_test(test)
    elif isinstance(test, TestLoaderPath):
        return _run_loader_path_test(test)
    else:
        raise ValueError("Unknown test type.")


def _test_cmd(test: Test) -> list[str]:
    if test.cli:
        cli: str = test.cli
        cli: str = cli.replace("$DIR", test.directory)
        cli: str = cli.replace("$C_PATH", test.c_path)
        return cli.split(" ")
    else:
        body_path: str = os.path.join(test.directory, "Test.aum")
        return [
            "./austral",
            "compile",
            f"{body_path}",
            "--entrypoint=Test:main",
            "--target-type=c",
            f"--output={test.c_path}",
            "--error-format=json",
        ]


def _run_success_test(test: TestSuccess) -> TestResult:
    # Find the source files.
    expected_output = test.expected_output
    suite_name: str = test.suite_name
    test_name: str = test.name
    # Construct the compiler command.
    compile_cmd: list[str] = _test_cmd(test)
    # Call the compiler.
    result: subprocess.CompletedProcess = subprocess.run(
        compile_cmd, stdout=subprocess.PIPE, stderr=subprocess.PIPE
    )
    code: int = result.returncode
    if code != 0:
        # Compilation failed.
        return TestFail(
            test=test,
            austral_cmd=compile_cmd,
            cc_cmd=None,
            reason="Austral compilation failed, but was expected to succeed.",
            outputs=[
                ("AUSTRAL STDOUT", result.stdout.decode("utf-8")),
                ("AUSTRAL STDERR", result.stderr.decode("utf-8")),
            ],
        )
    if test.compile_only:
        # The fixture measures the compiler, not the program (a by-value
        # recursive union has no C representation, so gcc cannot accept the
        # emitted file; that is a codegen limit the fixture must not hide
        # behind a fake run). What it can hold to account is that the
        # compiler accepted the module and wrote the artifact it was asked
        # for, so an empty or missing output fails here.
        if (not os.path.exists(test.c_path)) or os.path.getsize(test.c_path) == 0:
            return TestFail(
                test=test,
                austral_cmd=compile_cmd,
                cc_cmd=None,
                reason="Compiler succeeded but wrote no output, which a compile-only fixture requires.",
                outputs=[("OUTPUT PATH", test.c_path)],
            )
        return TestPass(test=test)
    # The compiler executed successfully. Compile the program with GCC.
    gcc_cmd: list = [
        "gcc",
        "-fwrapv",  # Modular arithmetic semantics
        "-Wno-builtin-declaration-mismatch",
        test.c_path,
        "-lm",  # Math stdlib,
        "-o",
        test.bin_path,
    ]
    # Call GCC.
    result: subprocess.CompletedProcess = subprocess.run(
        gcc_cmd, stdout=subprocess.PIPE, stderr=subprocess.PIPE
    )
    code: int = result.returncode
    if code != 0:
        # GCC compilation failed.
        return TestFail(
            test=test,
            austral_cmd=compile_cmd,
            cc_cmd=gcc_cmd,
            reason="GCC compilation failed, but was expected to succeed.",
            outputs=[
                ("GCC STDOUT", result.stdout.decode("utf-8")),
                ("GCC STDERR", result.stderr.decode("utf-8")),
            ],
        )
    # GCC compilation succeeded. Run the program.
    result: subprocess.CompletedProcess = subprocess.run(
        [test.bin_path],
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
    )
    code: int = result.returncode
    if code != 0:
        # Program did not terminate successfully.
        return TestFail(
            test=test,
            austral_cmd=compile_cmd,
            cc_cmd=gcc_cmd,
            reason="Program terminated abnormally.",
            outputs=[
                ("STDOUT", result.stdout.decode("utf-8")),
                ("STDERR", result.stderr.decode("utf-8")),
            ],
        )
    # Program ran successfully. Did it produce output?
    stdout: str = result.stdout.decode("utf-8").strip()
    if stdout and expected_output:
        # Have output, expected output. Check they match.
        if stdout == expected_output:
            # Output matches. Pass.
            return TestPass(test=test)
        else:
            # Output mismatch. Error.
            return TestFail(
                test=test,
                austral_cmd=compile_cmd,
                cc_cmd=gcc_cmd,
                reason="Program produced the wrong stdout.",
                outputs=[
                    ("ACTUAL STDOUT", stdout),
                    ("EXPECTED STDOUT", expected_output),
                ],
            )
    elif stdout and (not expected_output):
        # Have output, did not expect it. Error.
        return TestFail(
            test=test,
            austral_cmd=compile_cmd,
            cc_cmd=gcc_cmd,
            reason="Program produced stdout, which we did not expect.",
            outputs=[
                ("STDOUT", stdout),
            ],
        )
    elif (not stdout) and expected_output:
        # Don't have output, expected it. Error.
        return TestFail(
            test=test,
            austral_cmd=compile_cmd,
            cc_cmd=gcc_cmd,
            reason="Program did not produce stdout, but we expected it.",
            outputs=[
                ("EXPECTED OUTPUT", expected_output),
            ],
        )
    else:
        # Don't have output, didn't expect it. Pass.
        return TestPass(test=test)

    return TestPass(test=test)


def trim_lines(text):
    return "\n".join(
        [line if line.strip() else "" for line in text.strip().split("\n")]
    )


def strip_run_varying(text: str) -> str:
    """Drop diagnostic lines that cannot be pinned, from compiler stderr.

    The hardware build gate prints one `HW GATE: <module> admitted …` line per
    admitted module, and that line names the run's own scratch path
    (`LRAT /tmp/austral-hw-certs-<pid>/…`). A fixture cannot carry it — the path
    belongs to one process — so comparing stderr verbatim would make every
    refusal fixture that reaches the emit lane red for a reason that says
    nothing about the refusal. Expected fixtures therefore hold the error alone
    and this strips the gate's own chatter before the comparison.
    """
    return "\n".join(
        line for line in text.split("\n") if not line.startswith("HW GATE: ")
    )


def _run_failure_test(test: TestFailure, replace_stderr: bool) -> TestResult:
    suite_name: str = test.suite_name
    test_name: str = test.name
    # Construct the compiler command.
    compile_cmd: list[str] = _test_cmd(test)
    # Call the compiler.
    result: subprocess.CompletedProcess = subprocess.run(
        compile_cmd, stdout=subprocess.PIPE, stderr=subprocess.PIPE
    )
    code: int = result.returncode
    if code == 0:
        # Compilation succeeded.
        return TestFail(
            test=test,
            austral_cmd=compile_cmd,
            cc_cmd=None,
            reason="Austral compiler succeeded, but was expected to fail.",
            outputs=[
                ("EXPECTED STDERR", test.expected_compiler_error),
            ],
        )
    # Compilation failed. Does the actual stderr match expected?
    if replace_stderr:
        # If replace_stderr is true, just take the actual stderr and overwrite the expected stderr.
        stderr: str = trim_lines(strip_run_varying(result.stderr.decode("utf-8")))
        with open(test.directory + "/austral-stderr.txt", "w") as stream:
            stream.write(stderr)
    else:
        stderr: str = trim_lines(strip_run_varying(result.stderr.decode("utf-8")))
        if stderr != trim_lines(test.expected_compiler_error):
            return TestFail(
                test=test,
                austral_cmd=compile_cmd,
                cc_cmd=None,
                reason="Austral compiler failed, but compiler output does not match what we expected.",
                outputs=[
                    ("EXPECTED STDERR", test.expected_compiler_error),
                    ("ACTUAL STDERR", stderr),
                ],
            )
    # Compilation failed and output matches.
    return TestPass(test=test)


def _run_program_failure_test(test: TestProgramFailure) -> TestResult:
    # Find the source files.
    expected_stderr: str = test.expected_program_stderr
    suite_name: str = test.suite_name
    test_name: str = test.name
    # Construct the compiler command.
    compile_cmd: list[str] = _test_cmd(test)
    # Call the compiler.
    result: subprocess.CompletedProcess = subprocess.run(
        compile_cmd, stdout=subprocess.PIPE, stderr=subprocess.PIPE
    )
    code: int = result.returncode
    if code != 0:
        # Compilation failed: print the output.
        return TestFail(
            test=test,
            austral_cmd=compile_cmd,
            cc_cmd=None,
            reason="Austral compilation failed, but was expected to succeed.",
            outputs=[
                ("AUSTRAL STDOUT", result.stdout.decode("utf-8")),
                ("AUSTRAL STDERR", result.stderr.decode("utf-8")),
            ],
        )
    # The compiler executed successfully. Compile the program with GCC.
    gcc_cmd: list[str] = [
        "gcc",
        "-fwrapv",  # Modular arithmetic semantics
        "-Wno-builtin-declaration-mismatch",
        test.c_path,
        "-lm",  # Math stdlib,
        "-o",
        test.bin_path,
    ]
    # Call GCC.
    result: subprocess.CompletedProcess = subprocess.run(
        gcc_cmd, stdout=subprocess.PIPE, stderr=subprocess.PIPE
    )
    code: int = result.returncode
    if code != 0:
        # GCC compilation failed.
        return TestFail(
            test=test,
            austral_cmd=compile_cmd,
            cc_cmd=gcc_cmd,
            reason="GCC compilation failed, but was expected to succeed.",
            outputs=[
                ("GCC STDOUT", result.stdout.decode("utf-8")),
                ("GCC STDERR", result.stderr.decode("utf-8")),
            ],
        )
    # GCC compilation succeeded. Run the program.
    result: subprocess.CompletedProcess = subprocess.run(
        [test.bin_path],
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
    )
    code: int = result.returncode
    if code == 0:
        # Program did terminated successfully, but we didn't want that.
        return TestFail(
            test=test,
            austral_cmd=compile_cmd,
            cc_cmd=gcc_cmd,
            reason="Program terminated successfully, but we expected a failure.",
            outputs=[
                ("STDOUT", result.stdout.decode("utf-8")),
                ("STDERR", result.stderr.decode("utf-8")),
            ],
        )
    # Did it produce output?
    stderr: str = result.stderr.decode("utf-8").strip()
    if stderr:
        # Have stderr, expected stderr. Check they match.
        if stderr == expected_stderr:
            # Output matches. Pass.
            return TestPass(test=test)
        else:
            # Output mismatch. Error.
            return TestFail(
                test=test,
                austral_cmd=compile_cmd,
                cc_cmd=gcc_cmd,
                reason="Program produced stderr, but it was not what we expected",
                outputs=[
                    ("ACTUAL STDERR", stderr),
                    ("EXPECTED STDERR", expected_stderr),
                ],
            )
    else:
        # Don't have output, expected it. Error.
        return TestFail(
            test=test,
            austral_cmd=compile_cmd,
            cc_cmd=gcc_cmd,
            reason="Program did not produce stderr, but we expected stderr",
            outputs=[
                ("EXPECTED STDERR", expected_stderr),
            ],
        )

    return TestPass(test=test)


BRIDGE_LIBRARY = "libaustral_cranelift_bridge.so"


def _run_fixture_copy_test(test: TestFixtureCopy) -> TestResult:
    """
    Compares the copy with its declared origin, both ways.

    Both directions matter: a missing copy means the suite is compiling
    something else (or nothing), and an extra module beside it means the case
    runs code the origin never had.
    """
    origin = os.path.join(_ROOT, test.source_dir)
    compile_cmd: list[str] = [
        "diff",
        "-r",
        origin,
        test.directory,
    ]

    if not os.path.isdir(origin):
        return TestFail(
            test=test,
            austral_cmd=compile_cmd,
            cc_cmd=None,
            reason=f"the declared copy origin `{test.source_dir}` is not a directory",
            outputs=[("ORIGIN", origin), ("COPY", test.directory)],
        )
    wanted: list[str] = module_sources(origin)
    if not wanted:
        return TestFail(
            test=test,
            austral_cmd=compile_cmd,
            cc_cmd=None,
            reason=f"the declared copy origin `{test.source_dir}` holds no "
            "`.aui`/`.aum` module, so this case could not detect drift",
            outputs=[("ORIGIN", origin)],
        )
    present: list[str] = module_sources(test.directory)
    missing: list[str] = [name for name in wanted if name not in present]
    extra: list[str] = [name for name in present if name not in wanted]
    differing: list[str] = []
    for name in wanted:
        if name not in present:
            continue
        with open(os.path.join(origin, name), "rb") as stream:
            original: bytes = stream.read()
        with open(os.path.join(test.directory, name), "rb") as stream:
            copied: bytes = stream.read()
        if original != copied:
            differing.append(name)
    if missing or extra or differing:
        outputs: list[tuple[str, str]] = [
            ("ORIGIN", origin),
            ("COPY", test.directory),
        ]
        if missing:
            outputs.append(("MISSING FROM COPY", "\n".join(missing)))
        if extra:
            outputs.append(("NOT IN ORIGIN", "\n".join(extra)))
        if differing:
            outputs.append(("DIFFERENT BYTES", "\n".join(differing)))
        return TestFail(
            test=test,
            austral_cmd=compile_cmd,
            cc_cmd=None,
            reason=f"the copy no longer matches `{test.source_dir}`; refresh the "
            "copied sources or compile the example in place",
            outputs=outputs,
        )
    return TestPass(test=test)


def _run_loader_path_test(test: TestLoaderPath) -> TestResult:
    """
    Two runs of the compiler, and the pair is the oracle:

    * in the runner's own environment `./austral` must start, and
    * with `LD_LIBRARY_PATH` removed it must fail at the *loader*, naming the
      bridge.

    The second run is what makes the first mean something. If the runner ever
    stops exporting the path, the first run reports this same loader error; if
    the loader ever stops needing it (an rpath appears, the library gets
    installed), the second run starts and this case says it can no longer
    distinguish the runner's contribution from the environment's.
    """
    compile_cmd: list[str] = ["./austral", "--version"]

    def run(env: dict[str, str]) -> subprocess.CompletedProcess:
        return subprocess.run(
            compile_cmd, stdout=subprocess.PIPE, stderr=subprocess.PIPE, env=env
        )

    owned: subprocess.CompletedProcess = run(dict(os.environ))
    if owned.returncode != 0:
        return TestFail(
            test=test,
            austral_cmd=compile_cmd,
            cc_cmd=None,
            reason="the compiler does not start in the runner's own environment; "
            "the runner is expected to put the bridge on the loader's path",
            outputs=[
                ("AUSTRAL STDOUT", owned.stdout.decode("utf-8")),
                ("AUSTRAL STDERR", owned.stderr.decode("utf-8")),
                ("LD_LIBRARY_PATH", os.environ.get("LD_LIBRARY_PATH", "<unset>")),
            ],
        )

    stripped_env: dict[str, str] = dict(os.environ)
    stripped_env.pop("LD_LIBRARY_PATH", None)
    stripped: subprocess.CompletedProcess = run(stripped_env)
    stripped_stderr: str = stripped.stderr.decode("utf-8")
    if stripped.returncode == 0 or BRIDGE_LIBRARY not in stripped_stderr:
        return TestFail(
            test=test,
            austral_cmd=compile_cmd,
            cc_cmd=None,
            reason="the compiler starts without LD_LIBRARY_PATH and without "
            f"naming {BRIDGE_LIBRARY}, so this case cannot tell the runner's "
            "path from the environment's (the loader no longer needs it)",
            outputs=[
                ("AUSTRAL STDOUT", stripped.stdout.decode("utf-8")),
                ("AUSTRAL STDERR", stripped_stderr),
                ("EXPECTED IN STDERR", BRIDGE_LIBRARY),
            ],
        )

    return TestPass(test=test)


#
# Test Runner
#


def filter_tests(
    tests: list[Test],
    suite_pattern: str | None,
    name_pattern: str | None,
) -> list[Test]:
    filtered: list[Test] = []
    for test in tests:
        if suite_pattern is not None:
            if test.suite_name.find(suite_pattern) == -1:
                continue

        if name_pattern is not None:
            if test.name.find(name_pattern) == -1:
                continue

        filtered.append(test)

    return filtered


def run_all_tests(
    tests: list[Test],
    suite_pattern: str | None,
    name_pattern: str | None,
    replace_stderr: bool,
) -> list[TestResult]:
    """
    Run the given suites.

    If suite_pattern is given, only tests in suites containing the given string are considered.
    If name_pattern is given, only tests that have names containing the given string are run.
    An empty pattern means match all.
    """
    filtered: list[Test] = filter_tests(tests, suite_pattern, name_pattern)
    return run_tests_parallel(filtered, replace_stderr)


def worker_count(tests: list[Test]) -> int:
    """Workers for `tests`: never more than the tests, `MAX_WORKERS`, or the CPUs."""
    return max(1, min(len(tests), MAX_WORKERS, os.cpu_count() or 1))


def run_tests_parallel(
    tests: list[Test],
    replace_stderr: bool,
) -> list[TestResult]:
    with ProcessPoolExecutor(max_workers=worker_count(tests)) as executor:
        futures: list[Future[TestResult | None]] = [
            executor.submit(run_test, test, replace_stderr)
            for test in tests
        ]
    results: list[TestResult] = [r for f in futures if (r := f.result()) is not None]
    assert len(results) == len(tests)

    return sorted(results, key=lambda r: r.test.suite_name + "_" + r.test.name)


#
# Entrypoint
#


def have_failures(l: list[TestResult]) -> bool:
    for result in results:
        if isinstance(result, TestFail):
            return True
    return False


if __name__ == "__main__":
    argv: list[str] = sys.argv[1:]
    replace_stderr: bool = "--replace-stderr" in argv
    if "--list" in argv:
        idx = argv.index("--list")
        if idx + 1 >= len(argv) or argv[idx + 1].startswith("--"):
            print("runner: --list requires a symbol", file=sys.stderr)
            exit(2)
        symbol = argv[idx + 1]
        try:
            tests = collect_tests()
            for test in select_tests_reaching(tests, symbol):
                print(f"{test.suite_name}/{test.name}")
            exit(0)
        except ValueError as e:
            print(e)
            exit(-1)
    args: list[str] = [arg for arg in argv if not arg.startswith("--")]
    suite_pattern: str | None = args[0] if len(args) > 0 else None
    name_pattern: str | None = args[1] if len(args) > 1 else None
    try:
        print("Collecting...")
        tests: list[Test] = collect_tests()
        print("Running...")
        results: list[TestResult] = run_all_tests(
            tests,
            suite_pattern,
            name_pattern,
            replace_stderr,
        )
        report_test_results(results)
        if have_failures(results):
            print("\nSome tests failed")
            exit(-1)
        else:
            print("\nAll tests passed")
            exit(0)
    except ValueError as e:
        print(e)
        exit(-1)
