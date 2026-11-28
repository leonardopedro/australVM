#!/usr/bin/env python3
"""mmb_emit — synthesize an `.mmb` directly, without `mm0-rs compile` (§14.6).

`mm0-rs compile` is the expensive half of `scripts/lean-proof-scan` and the
half that dies: it elaborates the whole `.mm1` into an in-memory proof term
before writing anything, so the `ConLeche.Model` rows that reach 10^5–10^6
rules need 13–20 GB and minutes of wall clock. The binary IR it produces is
small and `mm0-c` re-checks it in seconds — the cost is in the elaboration the
proof was already done in Python, not in the file.

This module writes that file directly, following the layout `mm0-c` reads:
`../mm0-rs/mm0-c/{types,parser,verifier,index}.c` and `mmb.md`.

Phase 4 rung 4a (`--prefix`): the theory alone — `docs/cic.mm0` +
`docs/cic_typing.mm0`, 3 sorts, 30 terms/defs, 21 axioms — with no generated
declarations. `mm0-c prefix.mmb < prefix.mm0` must exit 0. Everything after
that (proof streams for generated `sdK`/`thm_*`) builds on the same encoders.

Usage:
    python3 scripts/mmb_emit.py --prefix DIR     # theory only, then mm0-c
    python3 scripts/mmb_emit.py --selftest       # the 4a control
"""

from __future__ import annotations

import argparse
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
THEORIES = [ROOT / "docs" / "cic.mm0", ROOT / "docs" / "cic_typing.mm0"]

# ── formats (mm0-c/types.c) ─────────────────────────────────────────────────
MM0B_MAGIC = 0x42304D4D  # "MM0B"
MM0B_VERSION = 1

SORT_PURE = 1
SORT_STRICT = 2
SORT_PROVABLE = 4
SORT_FREE = 8

CMD_DATA_0 = 0x00
CMD_DATA_8 = 0x40
CMD_DATA_16 = 0x80
CMD_DATA_32 = 0xC0
CMD_END = 0x00

CMD_STMT_AXIOM = 0x02
CMD_STMT_SORT = 0x04
CMD_STMT_TERM = 0x05
CMD_STMT_THM = 0x06

CMD_PROOF_TERM = 0x10
CMD_PROOF_TERM_SAVE = 0x11
CMD_PROOF_REF = 0x12
CMD_PROOF_HYP = 0x16
CMD_PROOF_CONV = 0x17
CMD_PROOF_REFL = 0x18
CMD_PROOF_SYMM = 0x19
CMD_PROOF_CONG = 0x1A
CMD_PROOF_UNFOLD = 0x1B
CMD_PROOF_CONV_CUT = 0x1C
CMD_PROOF_CONV_SAVE = 0x1E
CMD_PROOF_SAVE = 0x1F

CMD_UNIFY_TERM = 0x30
CMD_UNIFY_TERM_SAVE = 0x31
CMD_UNIFY_REF = 0x32
CMD_UNIFY_DUMMY = 0x33
CMD_UNIFY_HYP = 0x36

# `arg = u64`: low 55 bits are binder dependencies, bit 55 reserved, bits 56-62
# the sort, bit 63 "this is a bound variable".
TYPE_BOUND = 1 << 63


def pack_cmd(op: int, data: int = 0) -> bytes:
    """One `(cmd, data)` pair: 1, 2, 3 or 5 bytes (mmb.md, "Encoding")."""
    if data == 0:
        return bytes([op | CMD_DATA_0])
    if data <= 0xFF:
        return bytes([op | CMD_DATA_8, data])
    if data <= 0xFFFF:
        return bytes([op | CMD_DATA_16]) + data.to_bytes(2, "little")
    if data <= 0xFFFFFFFF:
        return bytes([op | CMD_DATA_32]) + data.to_bytes(4, "little")
    raise ValueError(f"data field overflows 32 bits: {data}")


def stmt(op: int, payload: bytes = b"") -> bytes:
    """A statement command whose `data` is its own length plus its payload.

    `mm0-c` computes `next_stmt = stmt + data` and then requires
    `next_stmt == end_of_proof`, so `data` counts the statement command too —
    and the command's size is a function of `data`, so solve for the smallest
    encoding that agrees with itself (`verifier.c:verify`, the DEF/AXIOM
    cases).
    """
    for size in (2, 3, 5):
        data = size + len(payload)
        if size == 2 and data > 0xFF:
            continue
        if size == 3 and data > 0xFFFF:
            continue
        enc = pack_cmd(op, data)
        if len(enc) != size:  # cannot happen, but never write an inconsistent pair
            raise AssertionError("statement length is not a fixed point")
        return enc + payload
    raise ValueError("statement payload overflows 32 bits")


def empty_stmt(op: int) -> bytes:
    """A statement with no proof stream: `data == size` (`CMD_STMT_SORT`)."""
    enc = pack_cmd(op, 2)
    assert len(enc) == 2, "a 2-byte statement must encode in 2 bytes"
    return enc


# ── expressions ─────────────────────────────────────────────────────────────
# An expression is `("var", i)` or `("term", termid, [args...])`. The two
# encoders differ only in opcodes: the proof stream constructs a term, the
# unify stream takes one apart. Neither ever needs `Save`/`Ref` for a
# composite: a repeated subterm is a distinct store node in `mm0-c`'s parse of
# the `.mm0` too, and `UTerm` decomposes whichever node is on the stack.

def proof_expr(e: tuple, out: bytearray) -> None:
    if e[0] == "var":
        out += pack_cmd(CMD_PROOF_REF, e[1])
        return
    # Reverse polish: `Term` pops its arguments, so the arguments come first.
    _, tid, args = e
    for a in args:
        proof_expr(a, out)
    out += pack_cmd(CMD_PROOF_TERM, tid)


def unify_expr(e: tuple, out: bytearray) -> None:
    if e[0] == "var":
        out += pack_cmd(CMD_UNIFY_REF, e[1])
        return
    _, tid, args = e
    out += pack_cmd(CMD_UNIFY_TERM, tid)
    for a in args:
        unify_expr(a, out)


# ── signature ───────────────────────────────────────────────────────────────
class Decl:
    """One `sort`/`term`/`def`/`axiom` of the theory, in file order."""

    def __init__(self, kind, name, binders=None, sort=None, body=None,
                 hyps=None, concl=None):
        self.kind = kind          # "sort" | "term" | "def" | "axiom"
        self.name = name
        self.binders = binders or []   # [(var_name, sort_name)]
        self.sort = sort
        self.body = body          # def value expression
        self.hyps = hyps or []    # axiom premises, in declaration order
        self.concl = concl


class MathError(ValueError):
    pass


def _lex(text: str):
    """Tokens of an MM0 signature: identifiers, punctuation, `$…$` math.

    The math token is kept whole; its own lexer (below) is the only place that
    knows `(`/`)` are delimiters (`delimiter $ ( ) $;` in `cic.mm0`).
    """
    i, n = 0, len(text)
    punct = "$():;=>{}.,"
    while i < n:
        c = text[i]
        if c == "-" and text[i:i + 2] == "--":
            while i < n and text[i] != "\n":
                i += 1
            continue
        if c.isspace():
            i += 1
            continue
        if c == "$":
            j = text.find("$", i + 1)
            if j < 0:
                raise MathError(f"unterminated math string at offset {i}")
            yield ("math", text[i + 1:j])
            i = j + 1
            continue
        if c in punct:
            yield (c, c)
            i += 1
            continue
        if c.isalpha() or c == "_":
            j = i + 1
            while j < n and (text[j].isalnum() or text[j] == "_"):
                j += 1
            yield ("ident", text[i:j])
            i = j
            continue
        if c == '"':
            j = text.find('"', i + 1)
            if j < 0:
                raise MathError(f"unterminated string at offset {i}")
            yield ("string", text[i + 1:j])
            i = j + 1
            continue
        if c.isdigit():
            j = i + 1
            while j < n and text[j].isdigit():
                j += 1
            yield ("number", text[i:j])
            i = j
            continue
        raise MathError(f"unexpected character {c!r} at offset {i}")


def _math_tokens(text: str) -> list[str]:
    toks, i, n = [], 0, len(text)
    while i < n:
        c = text[i]
        if c.isspace():
            i += 1
        elif c in "()":
            toks.append(c)
            i += 1
        else:
            j = i
            while j < n and not text[j].isspace() and text[j] not in "()":
                j += 1
            toks.append(text[i:j])
            i = j
    return toks


def parse_math(text: str, terms: dict[str, tuple[int, int]],
               scope: dict[str, int]) -> tuple:
    """`teq (tapp (tabs b) a) (tsubst b a)` → an expression tree.

    Constants are applied in prefix form to exactly their declared arity; the
    `.mm0` writer never needs parentheses for that, and this parser does not
    accept fewer or more arguments than the signature gives.
    """
    toks = _math_tokens(text)
    pos = 0

    def expr() -> tuple:
        nonlocal pos
        if pos >= len(toks):
            raise MathError(f"math string ended early: {text!r}")
        tok = toks[pos]
        pos += 1
        if tok == "(":
            e = expr()
            if pos >= len(toks) or toks[pos] != ")":
                raise MathError(f"missing ')' in {text!r}")
            pos += 1
            return e
        if tok in scope:
            return ("var", scope[tok])
        if tok not in terms:
            raise MathError(f"unknown constant or variable {tok!r} in {text!r}")
        tid, arity = terms[tok]
        return ("term", tid, [expr() for _ in range(arity)])

    e = expr()
    if pos != len(toks):
        raise MathError(f"trailing tokens in {text!r}: {toks[pos:]}")
    return e


def parse_signature(path: Path) -> list[Decl]:
    """The module's own `sort`/`term`/`def`/`axiom` declarations, in order.

    Everything it does not model is an error, not a skip: a silently dropped
    declaration is an `.mmb` that disagrees with the `.mm0` `mm0-c` is going
    to parse beside it.
    """
    toks = list(_lex(path.read_text()))
    pos = 0
    out: list[Decl] = []
    mods = 0

    def peek():
        return toks[pos] if pos < len(toks) else (None, None)

    def take(kind=None, value=None):
        nonlocal pos
        if pos >= len(toks):
            raise MathError(f"{path.name}: unexpected end of file")
        t = toks[pos]
        if (kind and t[0] != kind) or (value and t[1] != value):
            raise MathError(f"{path.name}: expected {value or kind}, got {t[1]!r}")
        pos += 1
        return t[1]

    def binders() -> list[tuple[str, str]]:
        nonlocal pos
        bs = []
        while peek()[0] == "(":
            take("(")
            names = []
            while peek()[1] != ":":
                names.append(take("ident"))
                if peek()[0] == ".":
                    raise MathError(f"{path.name}: dummies are not modelled")
            take(":")
            s = take("ident")
            take(")")
            bs.extend((nm, s) for nm in names)
        return bs

    while pos < len(toks):
        kind, val = peek()
        if kind != "ident":
            raise MathError(f"{path.name}: expected a keyword, got {val!r}")
        if val in ("pure", "strict", "provable", "free"):
            mods |= {"pure": SORT_PURE, "strict": SORT_STRICT,
                     "provable": SORT_PROVABLE, "free": SORT_FREE}[val]
            pos += 1
            continue
        if val == "sort":
            pos += 1
            name = take("ident")
            take(";")
            d = Decl("sort", name)
            d.mods = mods
            mods = 0
            out.append(d)
            continue
        if val in ("term", "def"):
            pos += 1
            name = take("ident")
            bs = binders()
            take(":")
            sort = take("ident")
            body = None
            if peek()[0] == "=":
                take("=")
                body = take("math")
            take(";")
            if val == "term" and body is not None:
                raise MathError(f"{path.name}: term {name} has a body")
            if val == "def" and body is None:
                raise MathError(f"{path.name}: def {name} has no body")
            out.append(Decl(val, name, binders=bs, sort=sort, body=body))
            continue
        if val == "axiom":
            pos += 1
            name = take("ident")
            bs = binders()
            take(":")
            parts = [take("math")]
            while peek()[0] == ">":
                take(">")
                parts.append(take("math"))
            take(";")
            out.append(Decl("axiom", name, binders=bs, sort="Prop",
                            hyps=parts[:-1], concl=parts[-1]))
            continue
        if val == "import":
            # The two theories are concatenated with their `import` lines
            # dropped (`lean-proof-scan:theory_text`), so an import carries no
            # declaration of its own here.
            while pos < len(toks) and peek()[1] != ";":
                pos += 1
            take(";")
            continue
        if val in ("delimiter", "infixr", "infixl", "prefix", "notation",
                   "coercion", "output"):
            # Presentation only; `mm0-c` reads these from the `.mm0` itself and
            # they never reach the binary tables.
            while pos < len(toks) and peek()[1] != ";":
                pos += 1
            take(";")
            continue
        if val == "theorem":
            raise MathError(
                f"{path.name}: `theorem` is not part of the theory prefix; "
                "generated theorems are emitted from the derivation AST, "
                "not re-parsed")
        raise MathError(f"{path.name}: unknown directive {val!r}")
    return out


class Signature:
    """Sorts, term table and theorem table as `mm0-c` indexes them."""

    def __init__(self, decls: list[Decl]):
        self.decls = decls
        self.sorts = [d for d in decls if d.kind == "sort"]
        self.terms = [d for d in decls if d.kind in ("term", "def")]
        self.thms = [d for d in decls if d.kind == "axiom"]
        self.sort_id = {d.name: i for i, d in enumerate(self.sorts)}
        self.term_id = {d.name: i for i, d in enumerate(self.terms)}
        self.term_sig = {d.name: (i, len(d.binders))
                         for i, d in enumerate(self.terms)}
        self.encoded: dict[str, tuple] = {}   # name → (unify bytes, proof bytes)
        self._encode()

    def _args(self, d: Decl) -> list[int]:
        """Binder words. This theory has no dependent or bound binders: every
        argument is a plain variable of a declared sort, with `deps = 0`."""
        out = []
        seen = set()
        for name, sname in d.binders:
            if name in seen:
                raise MathError(f"{d.name}: duplicate binder {name}")
            seen.add(name)
            if sname not in self.sort_id:
                raise MathError(f"{d.name}: unknown sort {sname}")
            out.append(self.sort_id[sname] << 56)
        return out

    def _expr(self, d: Decl, text: str) -> tuple:
        scope = {name: i for i, (name, _s) in enumerate(d.binders)}
        return parse_math(text, self.term_sig, scope)

    def _encode(self) -> None:
        for d in self.terms:
            unify = bytearray()
            proof = bytearray()
            if d.kind == "def":
                body = self._expr(d, d.body)
                unify_expr(body, unify)
                unify += pack_cmd(CMD_END)
                proof_expr(body, proof)
            unify += pack_cmd(CMD_END)
            proof += pack_cmd(CMD_END)
            self.encoded[d.name] = (bytes(unify), bytes(proof))
        for d in self.thms:
            concl = self._expr(d, d.concl)
            hyps = [self._expr(d, h) for h in d.hyps]
            unify = bytearray()
            unify_expr(concl, unify)
            # mmb.md: `<concl>, UHyp, <hn>, ..., UHyp, <h1>` — the hypotheses
            # follow the conclusion in *reverse* declaration order, which is
            # how `parser.c` prepends them to `p_hyps` as it reads the `.mm0`.
            for h in reversed(hyps):
                unify += pack_cmd(CMD_UNIFY_HYP)
                unify_expr(h, unify)
            unify += pack_cmd(CMD_END)
            proof = bytearray()
            for h in hyps:
                proof_expr(h, proof)
                proof += pack_cmd(CMD_PROOF_HYP)
            proof_expr(concl, proof)
            proof += pack_cmd(CMD_END)
            self.encoded[d.name] = (bytes(unify), bytes(proof))


# ── file assembly ───────────────────────────────────────────────────────────
def _align(buf: bytearray, n: int) -> None:
    while len(buf) % n:
        buf.append(0)


def build(sig: Signature) -> bytes:
    """Header, tables, proof stream, then the debugging index (mmb.md)."""
    num_sorts, num_terms, num_thms = len(sig.sorts), len(sig.terms), len(sig.thms)
    header_size = 40

    # Reserve the header and the sort table; the pointers are patched below.
    buf = bytearray(b"\0" * header_size)
    for d in sig.sorts:
        buf.append(getattr(d, "mods", 0))
    _align(buf, 8)

    p_terms = len(buf)
    buf += b"\0" * (8 * num_terms)
    p_thms = len(buf)
    buf += b"\0" * (8 * num_thms)

    # Term data: `[arg; num_args] , ret , unify_stream`, 8-aligned.
    term_data: list[int] = []
    for d in sig.terms:
        args = sig._args(d)
        ret = sig.sort_id[d.sort]
        _align(buf, 8)
        term_data.append(len(buf))
        for a in args:
            buf += a.to_bytes(8, "little")
        buf += (ret << 56).to_bytes(8, "little")
        unify, _proof = sig.encoded[d.name]
        buf += unify
    thm_data: list[int] = []
    for d in sig.thms:
        args = sig._args(d)
        _align(buf, 8)
        thm_data.append(len(buf))
        for a in args:
            buf += a.to_bytes(8, "little")
        unify, _proof = sig.encoded[d.name]
        buf += unify

    # Proof stream: sorts, terms/defs, axioms in declaration order — the order
    # `mm0-c` advances its counters in, which is the order of the `.mm0`.
    p_proof = len(buf)
    stmt_ofs: list[tuple[str, str, int]] = []  # (kind, name, offset)
    # Declaration order, not kind order: `mm0-c` advances its `.mm0` cursor by
    # exactly one declaration per statement (`verify` calls `parse_until` on
    # the statement's own type), so the theory's interleaving of `term` and
    # `axiom` has to survive into the binary.
    for d in sig.decls:
        stmt_ofs.append((d.kind, d.name, len(buf)))
        if d.kind == "sort":
            buf += empty_stmt(CMD_STMT_SORT)
        elif d.kind == "term":
            buf += empty_stmt(CMD_STMT_TERM)
        elif d.kind == "def":
            buf += stmt(CMD_STMT_TERM, sig.encoded[d.name][1])
        else:
            buf += stmt(CMD_STMT_AXIOM, sig.encoded[d.name][1])
    buf += pack_cmd(CMD_END)
    buf += b"\0\0\0\0"  # `cmd_unpack` may read 5 bytes past the END

    # Term and theorem table entries now that the pointers are known.
    for i, d in enumerate(sig.terms):
        entry = bytearray()
        entry += len(d.binders).to_bytes(2, "little")
        entry.append(sig.sort_id[d.sort] | (0x80 if d.kind == "def" else 0))
        entry.append(0)
        entry += term_data[i].to_bytes(4, "little")
        buf[p_terms + 8 * i:p_terms + 8 * i + 8] = entry
    for i, d in enumerate(sig.thms):
        entry = bytearray()
        entry += len(d.binders).to_bytes(2, "little")
        entry += b"\0\0"
        entry += thm_data[i].to_bytes(4, "little")
        buf[p_thms + 8 * i:p_thms + 8 * i + 8] = entry

    # Index ("Name"): the verifier never needs it, but every error message it
    # prints uses it, and a phase whose output is `stmt 0x1f3a: unify failure`
    # is a phase nobody can debug.
    _align(buf, 8)
    p_index = len(buf)
    norm = {"sort": "sort", "term": "term", "def": "term",
            "axiom": "thm"}
    by_kind = {k: [(n, o) for kk, n, o in stmt_ofs if norm[kk] == k]
               for k in ("sort", "term", "thm")}
    name_entries_ofs = len(buf) + 8 + 16  # num_entries + one index_record
    names = bytearray()
    name_ptrs: list[int] = []
    for d in sig.sorts:
        name_ptrs.append(len(names))
        names += d.name.encode() + b"\0"
    for d in sig.terms:
        name_ptrs.append(len(names))
        names += d.name.encode() + b"\0"
    for d in sig.thms:
        name_ptrs.append(len(names))
        names += d.name.encode() + b"\0"
    _align(names, 8)
    names_abs = name_entries_ofs + 16 * len(name_ptrs)
    entries = bytearray()
    for i, (kind, d) in enumerate(
            [("sort", d) for d in sig.sorts]
            + [("term", d) for d in sig.terms]
            + [("thm", d) for d in sig.thms]):
        ofs = dict(by_kind[kind])[d.name]
        entries += ofs.to_bytes(8, "little")
        entries += (names_abs + name_ptrs[i]).to_bytes(8, "little")
    buf += (1).to_bytes(8, "little")               # num_entries
    buf += (0x656D614E).to_bytes(4, "little")      # "Name"
    buf += (0).to_bytes(4, "little")
    buf += names_abs.to_bytes(8, "little")
    assert len(buf) == name_entries_ofs
    buf += entries
    if len(buf) < names_abs:
        buf += b"\0" * (names_abs - len(buf))
    buf += names

    # Header.
    h = bytearray()
    h += MM0B_MAGIC.to_bytes(4, "little")
    h.append(MM0B_VERSION)
    h.append(num_sorts)
    h += (0).to_bytes(2, "little")
    h += num_terms.to_bytes(4, "little")
    h += num_thms.to_bytes(4, "little")
    h += p_terms.to_bytes(4, "little")
    h += p_thms.to_bytes(4, "little")
    h += p_proof.to_bytes(4, "little")
    h += (0).to_bytes(4, "little")
    h += p_index.to_bytes(8, "little")
    assert len(h) == header_size
    buf[0:header_size] = h
    return bytes(buf)


def theory_text() -> str:
    """The two theories joined, imports dropped — exactly what the scan feeds
    `mm0-c` as the `.mm0` half of the pair."""
    parts = []
    for p in THEORIES:
        for line in p.read_text().splitlines():
            if line.startswith("import"):
                continue
            parts.append(line)
    return "\n".join(parts) + "\n"


def theory_signature() -> Signature:
    decls: list[Decl] = []
    for p in THEORIES:
        decls += parse_signature(p)
    return Signature(decls)


def run_mm0_c(mmb: Path, mm0: Path) -> tuple[int, str]:
    exe = Path.home() / ".local" / "bin" / "mm0-c"
    cmd = [str(exe) if exe.exists() else "mm0-c", str(mmb)]
    with mm0.open() as fh:
        p = subprocess.run(cmd, stdin=fh, capture_output=True, text=True)
    return p.returncode, (p.stdout + p.stderr)


def prefix(out_dir: Path) -> int:
    mm0 = out_dir / "prefix.mm0"
    mmb = out_dir / "prefix.mmb"
    out_dir.mkdir(parents=True, exist_ok=True)
    sig = theory_signature()
    mm0.write_text(theory_text())
    data = build(sig)
    mmb.write_bytes(data)
    print(f"prefix: {len(sig.sorts)} sorts, {len(sig.terms)} terms/defs, "
          f"{len(sig.thms)} axioms, {len(data)} B .mmb")
    rc, log = run_mm0_c(mmb, mm0)
    if rc == 0:
        print("mm0-c: accepted the theory prefix")
    else:
        print(f"mm0-c: refused (exit {rc})\n{log.strip()}", file=sys.stderr)
    return rc


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--prefix", metavar="DIR",
                    help="write the theory prefix .mm0 + .mmb and check it")
    ap.add_argument("--selftest", action="store_true",
                    help="emit and verify the theory prefix in a temp dir")
    args = ap.parse_args()
    if args.prefix:
        return prefix(Path(args.prefix))
    if args.selftest:
        import tempfile
        with tempfile.TemporaryDirectory() as td:
            return prefix(Path(td))
    ap.print_help()
    return 2


if __name__ == "__main__":
    sys.exit(main())
