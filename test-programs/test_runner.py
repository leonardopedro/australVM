# Part of the Austral project, under the Apache License v2.0 with LLVM Exceptions.
# See LICENSE file for details.
#
# SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
"""Tests for the runner's suite list and its copy-source fixtures.

The default run is `DEFAULT_SUITES`, and `collect_tests` refuses a `suites/`
directory the tuple does not name (a suite nobody compiles) and a tuple entry
with no directory (a stale name). Both refusals are only worth having if they
can fail, so each is held to a scratch pair here, and the repository's own pair
is checked to agree.

A suite that copies an example (`source-copy.txt`) is checked the same way, in
both directions: every `examples/…` module the origin declares must be in the
copy, and the copy may not hold a module the origin no longer has. That is the
same comparison the e2e case runs, but here it needs no compiler, so a stale or
dropped module is named in seconds instead of after a full `make test`.

Run with `python3 test-programs/test_runner.py`.
"""

import os
import tempfile
import unittest
from unittest import mock

import runner


def _write(directory: str, name: str, text: str) -> None:
    with open(os.path.join(directory, name), "w", encoding="utf-8") as stream:
        stream.write(text)


class SuiteListTest(unittest.TestCase):
    def test_the_repository_list_matches_the_tree(self) -> None:
        tests = runner.collect_tests()
        suites = {test.suite_name for test in tests}
        self.assertEqual(suites, set(runner.DEFAULT_SUITES))
        self.assertEqual(len(runner.DEFAULT_SUITES), len(suites))
        self.assertIn("027-handle-pragma", suites)

    def test_the_handle_pragma_suite_collects_both_refusals(self) -> None:
        tests = [
            test
            for test in runner.collect_tests()
            if test.suite_name == "027-handle-pragma"
        ]
        self.assertEqual(
            sorted(test.name for test in tests),
            ["000-dispose-signature", "001-not-foreign"],
        )
        # Both are compiler-error fixtures: `austral-stderr.txt` is what makes
        # the runner a TestFailure rather than a program that must compile.
        for test in tests:
            self.assertIsInstance(test, runner.TestFailure)

    def test_a_directory_without_a_list_entry_is_refused(self) -> None:
        with tempfile.TemporaryDirectory() as suites_dir:
            os.makedirs(os.path.join(suites_dir, "999-unwired"))
            with self.assertRaises(ValueError) as caught:
                runner.collect_tests(suites_dir=suites_dir, suites=())
        message = str(caught.exception)
        self.assertIn("999-unwired", message)
        self.assertIn("not wired into DEFAULT_SUITES", message)

    def test_a_list_entry_without_a_directory_is_refused(self) -> None:
        with tempfile.TemporaryDirectory() as suites_dir:
            with self.assertRaises(ValueError) as caught:
                runner.collect_tests(
                    suites_dir=suites_dir, suites=("999-ghost",)
                )
        message = str(caught.exception)
        self.assertIn("999-ghost", message)
        self.assertIn("no directory", message)

    def test_the_pool_is_bounded_by_the_selection_and_the_machine(self) -> None:
        # `ProcessPoolExecutor()` defaults to one worker per CPU, which is what
        # exhausted memory on a full run. The bound is a real cap, not a hint.
        self.assertEqual(runner.worker_count([]), 1)
        self.assertLessEqual(
            runner.worker_count(list(range(1000))), runner.MAX_WORKERS
        )
        self.assertLessEqual(
            runner.worker_count([object()] * 1000), os.cpu_count() or 1
        )
        self.assertEqual(
            runner.worker_count([object()] * 3), min(3, os.cpu_count() or 1)
        )

    def test_every_copy_source_fixture_still_holds_its_origin_modules(self) -> None:
        # The e2e case compiles each suite, so a copy that lost a module — or
        # kept one the origin no longer has — was only found after `make test`
        # and the rest of the run; the same comparison here is file IO and
        # fails with the offending name. It uses
        # the runner's own case, so the fast check and the compiled one cannot
        # disagree about what a copy must hold.
        fixtures = [
            test
            for test in runner.collect_tests()
            if isinstance(test, runner.TestFixtureCopy)
        ]
        self.assertGreaterEqual(len(fixtures), 2, "no copy-source fixture to check")
        for test in fixtures:
            result = runner._run_fixture_copy_test(test)
            detail = ""
            if isinstance(result, runner.TestFail):
                detail = result.reason + "\n" + "\n".join(
                    f"{name}: {value}" for name, value in result.outputs
                )
            self.assertIsInstance(
                result,
                runner.TestPass,
                f"{test.suite_name}/{test.name} does not match `{test.source_dir}`:\n{detail}",
            )

    def test_a_copy_that_drops_a_module_is_refused(self) -> None:
        with tempfile.TemporaryDirectory() as scratch:
            origin = os.path.join(scratch, "examples", "origin")
            copy = os.path.join(scratch, "suite", "case")
            os.makedirs(origin)
            os.makedirs(copy)
            _write(origin, "Alpha.aui", "interface Alpha is\nend interface.\n")
            _write(origin, "Beta.aum", "module body Beta is\nend module body.\n")
            _write(copy, "Alpha.aui", "interface Alpha is\nend interface.\n")
            test = runner.TestFixtureCopy(
                name="case/copy",
                suite_name="999-scratch",
                directory=copy,
                source_dir=origin,
            )
            result = runner._run_fixture_copy_test(test)
            self.assertIsInstance(result, runner.TestFail)
            dropped = "\n".join(
                f"{label}: {value}" for label, value in result.outputs
            )
            self.assertIn("Beta.aum", dropped)
            self.assertIn("MISSING FROM COPY", dropped)

    def test_a_copy_that_keeps_a_removed_module_is_refused(self) -> None:
        # The other direction: the origin dropped a module and the fixture kept
        # compiling it. Without this the `extra`/`NOT IN ORIGIN` half of the
        # comparison could stop working and every copy-source suite would
        # quietly run code `examples/` no longer declares.
        with tempfile.TemporaryDirectory() as scratch:
            origin = os.path.join(scratch, "examples", "origin")
            copy = os.path.join(scratch, "suite", "case")
            os.makedirs(origin)
            os.makedirs(copy)
            _write(origin, "Alpha.aui", "interface Alpha is\nend interface.\n")
            _write(copy, "Alpha.aui", "interface Alpha is\nend interface.\n")
            _write(copy, "Retired.aum", "module body Retired is\nend module body.\n")
            test = runner.TestFixtureCopy(
                name="case/copy",
                suite_name="999-scratch",
                directory=copy,
                source_dir=origin,
            )
            result = runner._run_fixture_copy_test(test)
            self.assertIsInstance(result, runner.TestFail)
            stale = "\n".join(
                f"{label}: {value}" for label, value in result.outputs
            )
            self.assertIn("Retired.aum", stale)
            self.assertIn("NOT IN ORIGIN", stale)

    def test_a_wired_but_empty_suite_is_not_a_disagreement(self) -> None:
        with tempfile.TemporaryDirectory() as suites_dir:
            os.makedirs(os.path.join(suites_dir, "998-empty"))
            self.assertEqual(
                runner.collect_tests(
                    suites_dir=suites_dir, suites=("998-empty",)
                ),
                [],
            )


class TestVerdictCacheTest(unittest.TestCase):
    def _with_cache_env(self, directory: str):
        return mock.patch.dict(
            os.environ,
            {
                "AUSTRAL_CACHE_DIR": os.path.join(directory, "cache"),
                "AUSTRAL_NO_TEST_CACHE": "",
                "AUSTRAL_CACHE_VERIFY": "remember",
            },
        )

    def _pure_fixture(self, directory: str) -> runner.TestSuccess:
        _write(
            directory,
            "Test.aum",
            "module body Test is\n"
            "    function main(): ExitCode is\n"
            "        return ExitSuccess();\n"
            "    end;\n"
            "end module body.\n",
        )
        return runner.TestSuccess(
            name="case",
            suite_name="999-scratch",
            directory=directory,
            cli=None,
            expected_output=None,
        )

    def test_pure_test_hits_and_invalidates_on_cone_edit(self) -> None:
        with tempfile.TemporaryDirectory() as scratch:
            fixture = os.path.join(scratch, "fixture")
            os.makedirs(fixture)
            test = self._pure_fixture(fixture)
            with self._with_cache_env(scratch):
                self.assertTrue(runner.is_pure_test(test))
                key1 = runner._test_cache_key(test)
                self.assertIsNotNone(key1)
                self.assertIsNone(runner._test_cache_read(key1))
                runner._test_cache_write(key1, "pass")
                self.assertEqual(runner._test_cache_read(key1), "pass")
                # A transitive dependency in the same fixture cone is part of
                # the digest.
                _write(
                    fixture,
                    "Dep.aum",
                    "module body Dep is\n"
                    "    function helper(): Int64 is\n"
                    "        return 1;\n"
                    "    end;\n"
                    "end module body.\n",
                )
                with open(os.path.join(fixture, "Test.aum"), encoding="utf-8") as stream:
                    body = stream.read()
                _write(fixture, "Test.aum", "import Dep (helper);\n" + body)
                key2 = runner._test_cache_key(test)
                self.assertNotEqual(key1, key2)
                _write(
                    fixture,
                    "Dep.aum",
                    "module body Dep is\n"
                    "    function helper(): Int64 is\n"
                    "        return 2;\n"
                    "    end;\n"
                    "end module body.\n",
                )
                key3 = runner._test_cache_key(test)
                self.assertNotEqual(key2, key3)

    def test_expected_files_and_external_cli_sources_invalidate_the_key(self) -> None:
        with tempfile.TemporaryDirectory() as scratch:
            fixture = os.path.join(scratch, "fixture")
            os.makedirs(fixture)
            test = self._pure_fixture(fixture)
            _write(fixture, "program-stdout.txt", "1\n")
            with self._with_cache_env(scratch):
                key1 = runner._test_cache_key(test)
                self.assertIsNotNone(key1)
                _write(fixture, "program-stdout.txt", "2\n")
                key2 = runner._test_cache_key(test)
                self.assertNotEqual(key1, key2, "expected output must be in the cone")

                external = os.path.join(scratch, "Dep.aum")
                _write(
                    scratch,
                    "Dep.aum",
                    "module body Dep is\n"
                    "    function helper(): Int64 is\n"
                    "        return 1;\n"
                    "    end;\n"
                    "end module body.\n",
                )
                _write(fixture, "pure.txt", "pure\n")
                cli_test = runner.TestSuccess(
                    name="cli",
                    suite_name="999-scratch",
                    directory=fixture,
                    cli="./austral compile " + external,
                    expected_output=None,
                )
                key3 = runner._test_cache_key(cli_test)
                self.assertIsNotNone(key3)
                _write(
                    scratch,
                    "Dep.aum",
                    "module body Dep is\n"
                    "    function helper(): Int64 is\n"
                    "        return 2;\n"
                    "    end;\n"
                    "end module body.\n",
                )
                key4 = runner._test_cache_key(cli_test)
                self.assertNotEqual(key3, key4, "external CLI source must be in the cone")

    def test_impure_and_capability_tests_never_enter_cache(self) -> None:
        with tempfile.TemporaryDirectory() as scratch:
            fixture = os.path.join(scratch, "fixture")
            os.makedirs(fixture)
            test = self._pure_fixture(fixture)
            _write(
                fixture,
                "Test.aum",
                "module body Test is\n"
                "    function main(root: RootCapability): ExitCode is\n"
                "        print(\"hi\");\n"
                "        surrenderRoot(root);\n"
                "        return ExitSuccess();\n"
                "    end;\n"
                "end module body.\n",
            )
            with self._with_cache_env(scratch):
                self.assertFalse(runner.is_pure_test(test))
                self.assertIsNone(runner._test_cache_key(test))
                _write(fixture, "test-meta.json", '{"caps": ["fs"]}')
                self.assertFalse(runner.is_pure_test(test))
                _write(fixture, "test-meta.json", '{"caps": []}')
                self.assertTrue(runner.is_pure_test(test))

    def test_no_test_cache_and_dirty_and_full(self) -> None:
        with tempfile.TemporaryDirectory() as scratch:
            fixture = os.path.join(scratch, "fixture")
            os.makedirs(fixture)
            test = self._pure_fixture(fixture)
            with self._with_cache_env(scratch):
                key = runner._test_cache_key(test)
                self.assertIsNotNone(key)
                runner._test_cache_write(key, "pass")
                called = {"n": 0}

                def fresh(t, replace_stderr):
                    called["n"] += 1
                    return runner.TestPass(test=t)

                with mock.patch.object(runner, "run_test_inner", side_effect=fresh):
                    self.assertIsInstance(runner.run_test(test, False), runner.TestPass)
                    self.assertEqual(called["n"], 0, "remember reuses cached pass")
                with mock.patch.dict(os.environ, {"AUSTRAL_CACHE_VERIFY": "dirty"}):
                    with mock.patch.object(runner, "run_test_inner", side_effect=fresh):
                        self.assertIsInstance(runner.run_test(test, False), runner.TestPass)
                        self.assertEqual(called["n"], 1, "dirty forces a rerun")
                with mock.patch.dict(os.environ, {"AUSTRAL_CACHE_VERIFY": "full"}):
                    with mock.patch.object(
                        runner,
                        "run_test_inner",
                        return_value=runner.TestFail(
                            test=test,
                            austral_cmd=None,
                            cc_cmd=None,
                            reason="fresh fail",
                            outputs=[],
                        ),
                    ):
                        result = runner.run_test(test, False)
                        self.assertIsInstance(result, runner.TestFail)
                        self.assertIn("Conflict", result.reason)
                    # The stale entry must be gone so a later remember run
                    # cannot reuse the failed pass.
                    self.assertIsNone(runner._test_cache_read(key))
                runner._test_cache_write(key, "pass")
                with mock.patch.dict(os.environ, {"AUSTRAL_CACHE_VERIFY": "dirty"}):
                    with mock.patch.object(
                        runner,
                        "run_test_inner",
                        return_value=runner.TestFail(
                            test=test,
                            austral_cmd=None,
                            cc_cmd=None,
                            reason="dirty fail",
                            outputs=[],
                        ),
                    ):
                        result = runner.run_test(test, False)
                        self.assertIsInstance(result, runner.TestFail)
                    self.assertIsNone(runner._test_cache_read(key))
                with mock.patch.dict(os.environ, {"AUSTRAL_NO_TEST_CACHE": "1"}):
                    self.assertIsNone(runner._test_cache_key(test))

    def test_reaching_cone_selection_includes_transitive_imports(self) -> None:
        with tempfile.TemporaryDirectory() as scratch:
            a_dir = os.path.join(scratch, "a")
            b_dir = os.path.join(scratch, "b")
            os.makedirs(a_dir)
            os.makedirs(b_dir)
            _write(
                a_dir,
                "Dep.aum",
                "module body Dep is\n"
                "    function alpha(): Int64 is\n"
                "        return 1;\n"
                "    end;\n"
                "end module body.\n",
            )
            _write(
                a_dir,
                "Test.aum",
                "import Dep (alpha);\n"
                "module body Test is\n"
                "    function main(): ExitCode is\n"
                "        return ExitSuccess();\n"
                "    end;\n"
                "end module body.\n",
            )
            _write(
                b_dir,
                "Test.aum",
                "module body Test is\n"
                "    function beta(): Int64 is\n"
                "        return 2;\n"
                "    end;\n"
                "end module body.\n",
            )
            a = runner.TestSuccess("case", "999-a", a_dir, None, None)
            b = runner.TestSuccess("case", "999-b", b_dir, None, None)
            self.assertEqual(
                [t.suite_name for t in runner.select_tests_reaching([a, b], "alpha")],
                ["999-a"],
            )
            self.assertEqual(
                [t.suite_name for t in runner.select_tests_reaching([a, b], "beta")],
                ["999-b"],
            )


if __name__ == "__main__":
    unittest.main()
