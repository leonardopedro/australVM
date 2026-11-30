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
declarations. `mm0-c prefix.mmb < prefix.mm0` must exit 0.

Phase 4 rung 4b (`--artifact DIR`): an assembled artifact's `full.mm0` and
`full.mm1`, including the generated `def`s and the theorem proof streams. The
`.mm1` carries only the rule tree; a rule's arguments and conclusion are
recovered by solving the whole derivation as one unification problem (see
`Signature._plan_proof`), and definitions the `.mm0` states folded are
converted with explicit `Unfold`/`Cong` steps, because `mm0-c` demands a proof
of every conversion `mm0-rs` performs silently.

Phase 4 rung 4c (`--chunk-store-bytes N`): the same artifact, bounded by
`mm0-c`'s per-statement store. Every statement — `def`, `axiom`, `theorem` — is
emitted by one sharing pass, and a theorem proof that is still too large is cut
into `local theorem`s, each of which `mm0-c` checks with a fresh store, heap and
stack.

Usage:
    python3 scripts/mmb_emit.py --prefix DIR     # theory only, then mm0-c
    python3 scripts/mmb_emit.py --artifact DIR   # full.mmb for an artifact
    python3 scripts/mmb_emit.py --artifact DIR --chunk-store-bytes N
    python3 scripts/mmb_emit.py --artifact DIR --dry-run   # instantiation only
    python3 scripts/mmb_emit.py --selftest       # the 4a/4b/4c controls
"""

from __future__ import annotations

import argparse
import subprocess
import sys
import time
from pathlib import Path

# `--timing`: where a row's wall clock and memory actually go. A phase report is
# the only thing that tells a 23-minute layout from a 23-minute emit, and the
# memory column is what says whether a budget is the emitter's or the row's.
_T0 = time.monotonic()
TIMING = False


def phase(label: str) -> None:
    if not TIMING:
        return
    rss = 0
    try:
        with open("/proc/self/statm") as fh:
            rss = int(fh.read().split()[1]) * 4096 >> 20
    except OSError:
        pass
    print(f"[t] {label}: {time.monotonic() - _T0:.1f} s, rss {rss} MB",
          file=sys.stderr, flush=True)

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
CMD_STMT_LOCAL_THM = 0x0E

CMD_PROOF_TERM = 0x10
CMD_PROOF_TERM_SAVE = 0x11
CMD_PROOF_REF = 0x12
CMD_PROOF_THM = 0x14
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

# ── the store budget (`verifier_types.c`) ───────────────────────────────────
# `g_store` is reset at the start of every statement (`verifier.c:verify`, the
# DEF and THM cases), so a statement — not the file — is what has to fit, and
# the highwater is the largest single statement. `store_var` is
# `u64 type; u8 tag; u16 var`, `store_term` is
# `u64 type; u8 tag; u16 num_args; u32 termid` plus one `u32` per argument, and
# `store_conv` is two `u32`s; only the `type` member is `packed`, so the struct
# keeps natural alignment (12, 16 + 4·arity, and 8 bytes).
STORE_VAR = 12
STORE_TERM = 16
STORE_CONV = 8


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


def _show(e, limit: int = 160) -> str:
    """A short, printable form of an expression, for error messages."""
    s = _show_all(e)
    return s if len(s) <= limit else s[:limit] + "…"


def _show_named(e, names, limit: int = 120) -> str:
    """An expression with its term names, for the dry run."""
    if e[0] == "var":
        return f"?{e[1]}"
    if e[0] == "meta":
        return f"??{e[1]}"
    if not e[2]:
        return names[e[1]]
    text = "(" + names[e[1]]
    for a in e[2]:
        text += " " + _show_named(a, names)
    text += ")"
    return text if len(text) <= limit else text[:limit] + "…"


def _show_all(e) -> str:
    if e[0] == "var":
        return f"?{e[1]}"
    if e[0] == "meta":
        return f"??{e[1]}"
    if not e[2]:
        return f"t{e[1]}"
    return "(" + f"t{e[1]} " + " ".join(_show_all(a) for a in e[2]) + ")"


def _inst(pattern, subst: dict, missing=None):
    """Substitute a rule's arguments into one of its patterns.

    `missing(k)` names an argument that is not fixed yet; without it, that is
    an error (a def body is always fully applied).
    """
    if pattern[0] == "var":
        v = subst.get(pattern[1])
        if v is None:
            if missing is None:
                raise MathError(
                    f"argument {pattern[1]} is not determined")
            return missing(pattern[1])
        return v
    return ("term", pattern[1],
            tuple(_inst(a, subst, missing) for a in pattern[2]))


def unfold(e, def_bodies: dict[int, tuple]) -> tuple:
    """The value of a `def` applied to `e`'s own arguments."""
    return _inst(def_bodies[e[1]], {k: a for k, a in enumerate(e[2])})


# ── signature ───────────────────────────────────────────────────────────────
class Decl:
    """One `sort`/`term`/`def`/`axiom`/`theorem`, in file order."""

    def __init__(self, kind, name, binders=None, sort=None, body=None,
                 hyps=None, concl=None):
        self.kind = kind          # sort|term|def|axiom|theorem
        self.name = name
        self.binders = binders or []   # [(var_name, sort_name)]
        self.sort = sort
        self.body = body          # def value expression
        self.hyps = hyps or []    # premises, in declaration order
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
        return ("term", tid, tuple(expr() for _ in range(arity)))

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
        if val == "pub":
            # Visibility is a `.mm0`/`.mm1` spelling: the binary statement is
            # the same either way (`IS_CMD_STMT_LOCAL` only matters for
            # `local`, which this theory does not use).
            pos += 1
            continue
        if val == "local":
            raise MathError(f"{path.name}: `local` declarations are not modelled")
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
            pos += 1
            name = take("ident")
            bs = binders()
            take(":")
            stmt = take("math")
            take(";")
            out.append(Decl("theorem", name, binders=bs, sort="Prop",
                            concl=stmt))
            continue
        raise MathError(f"{path.name}: unknown directive {val!r}")
    return out


class Rule:
    """A theorem-table entry, as a proof obligation: `(args) ; hyps ⊢ concl`.

    `mm0-c`'s `Thm` command takes the *arguments* and the *conclusion* from
    the stack and then unifies, so a proof stream needs both; the `.mm1` tree
    records only the subproofs and leaves the instantiation to elaboration.
    The instantiation is recovered the same way elaboration finds it: by
    matching the rule's conclusion pattern against the statement the parent
    demands, top-down.
    """

    __slots__ = ("id", "name", "nargs", "hyps", "concl")

    def __init__(self, tid: int, name: str, nargs: int, hyps: list,
                 concl: tuple):
        self.id = tid
        self.name = name
        self.nargs = nargs
        self.hyps = hyps
        self.concl = concl


class Node:
    """One rule application, after the instantiation problem has been solved."""

    __slots__ = ("rule", "kids", "mvars", "label",
                 "want", "derived", "args", "cut_kids", "thm_id")

    def __init__(self, rule: "Rule", kids: list["Node"], mvars: list,
                 label: str):
        self.rule, self.kids, self.mvars, self.label = rule, kids, mvars, label
        # `derived` and `args` stay `None`/empty when the plan is built on
        # demand (`Signature.on_demand`); a cut node keeps `want` in both modes,
        # because it is the conclusion of its own local theorem and the parent
        # has to say it again when it applies that theorem.
        self.want = None       # the statement the parent demands of this node
        self.derived = None    # the statement this application actually proves
        self.args = []         # one resolved expression per rule argument
        self.cut_kids = []     # children emitted as local theorems, not here
        self.thm_id = None     # set when this node is a local theorem itself


DEREFED_MAX = 400_000


class Resolver:
    """Rebuild a solved node's statements when they are used.

    Holding one solved statement per rule is what a large row cannot afford:
    `EnvModelM.renameCore` has 770,595 rule applications and 2,727,667
    arguments, and keeping 21 KB of statement per rule was 24 GB before an
    artifact existed. So the plan keeps the substitution and nothing else:
    `both` and `want` rebuild one statement at a time and drop their memo on
    return.

    The memo is there because the substitution is a DAG — a statement that
    mentions the same subterm twice must resolve it once, or the rebuild is a
    tree and a tree of a shared DAG is exponential (15 GB on `CtxOkP.extend`
    alone) — and it is dropped after each statement because *keeping* the
    statements is what this path exists to avoid.

    What outlives a statement is one resolved expression per *metavariable*.
    The substitution is fixed once the plan is solved, so dereferencing a
    metavariable is a pure function of it, and every node whose pattern
    mentions it resolves to the same tuple. Dropping that too re-expands the
    same DAG for every one of the ~8 statements a rule application is asked
    for (`_layout`, then the counting and streaming passes, each of which
    resolves a node's conclusion twice), which is where the third of the fast
    path's wall clock that this path used to spend went. The set of
    metavariables is a property of the theory's instantiation — 2,727,667 on
    `EnvModelM.renameCore` — and not of its 770,595 rule applications, so the
    retained set is bounded the same way the plan is; the ~21 KB per rule
    application that made the fast path 24 GB is never held here.
    """

    __slots__ = ("subst", "def_bodies", "derefed")

    def __init__(self, subst: dict[int, tuple], def_bodies: dict[int, tuple]):
        self.subst, self.def_bodies = subst, def_bodies
        self.derefed: dict[int, tuple] = {}   # metavariable → its statement

    def _deref(self, e):
        while e[0] == "meta":
            v = self.subst.get(e[1])
            if v is None:
                return e
            e = v
        return e

    def _resolve(self, e, memo: dict[int, tuple]) -> tuple:
        key = id(e)
        hit = memo.get(key)
        if hit is not None:
            return hit[1]
        if e[0] == "meta":
            # A metavariable's statement is the same in every node that mentions
            # it, so it is kept past this statement (see the class docstring).
            m = e[1]
            out = self.derefed.get(m)
            if out is not None:
                memo[key] = (e, out)
                return out
            d = self._deref(e)
            out = (("term", d[1], tuple(self._resolve(a, memo) for a in d[2]))
                   if d[0] == "term" else d)
            if len(self.derefed) >= DEREFED_MAX:
                # Keeping every metavariable's statement is the whole expanded
                # DAG: on `EnvModelM.renameCore` that is 2.4 GB on top of a
                # 7.7 GB run, which is the difference between fitting and
                # dying in `_layout`. The reuse that pays is between a node and
                # its children — a parent's premise is a child's conclusion —
                # so a bounded cache keeps the locality and not the row.
                self.derefed.clear()
            self.derefed[m] = out
            memo[key] = (e, out)
            return out
        d = self._deref(e)
        if d[0] == "term":
            out = ("term", d[1], tuple(self._resolve(a, memo) for a in d[2]))
        else:
            out = d
        # The entry holds its own key's input, so the id of a memoised node
        # cannot be reused by a later tuple while the entry lives.
        memo[key] = (e, out)
        return out

    def _inst(self, pattern, mvars: list) -> tuple:
        if pattern[0] == "var":
            return self._deref(mvars[pattern[1]])
        return ("term", pattern[1],
                tuple(self._inst(a, mvars) for a in pattern[2]))

    def both(self, n: Node) -> tuple[list[tuple], tuple]:
        """`(arguments, conclusion)` of `n`, resolved against one memo."""
        memo: dict[int, tuple] = {}
        args = [self._resolve(m, memo) for m in n.mvars]
        return args, self._resolve(self._inst(n.rule.concl, n.mvars), memo)

    def derived(self, n: Node) -> tuple:
        """The statement `n`'s application proves."""
        return self._resolve(self._inst(n.rule.concl, n.mvars), {})

    def want(self, parent: Node, i: int) -> tuple:
        """The statement `parent` demands of its `i`-th subproof."""
        return self._resolve(self._inst(parent.rule.hyps[i], parent.mvars), {})


class Chunk:
    """A cut subproof, emitted as a `local theorem` of its own.

    Its hypotheses are the statements its cut children prove, its conclusion is
    the statement its parent demands, and — because `mm0-c` empties the store at
    the start of every statement — its own store only has to hold this one
    fragment.
    """

    __slots__ = ("node", "decl", "hyps", "concl", "res")

    def __init__(self, node: Node, decl: "Decl", hyps: list[tuple[Node, tuple]],
                 concl: tuple):
        self.node, self.decl, self.hyps, self.concl = node, decl, hyps, concl
        self.res = None            # the plan's resolver, set by `_plan_proof`


class Plan:
    """One theorem's derivation: the root, the statement, and its chunks."""

    __slots__ = ("decl", "root", "declared", "chunks", "res")

    def __init__(self, decl: "Decl", root: Node, declared: tuple,
                 chunks: list[Chunk], res: "Resolver"):
        self.decl, self.root, self.declared = decl, root, declared
        self.chunks, self.res = chunks, res


class Stream:
    """One statement's proof stream: its own store, heap and slots.

    `mm0-c` resets `g_store`, `g_heap` and the stack at the start of every
    `def`/`thm`/local statement, so the stream — not the file — is the unit a
    proof has to fit in, and saving a node to the heap costs a slot that the
    next statement does not inherit.
    """

    def __init__(self, sig: "Signature", nargs: int, heap: int,
                 res: "Resolver | None" = None):
        self.sig = sig
        self.res = res            # rebuilds statements as the stream uses them
        self.nargs = nargs        # binders of the enclosing declaration
        self.out = bytearray()
        self.slots: dict[tuple, int] = {}
        self.counts: dict[tuple, int] = {}
        self.heap = heap          # slots 0..heap-1 are already taken
        self.counting = True
        self.store = 0            # bytes of `g_store` this stream allocates

    def op(self, op: int, data: int = 0) -> None:
        if not self.counting:
            self.out += pack_cmd(op, data)

    def alloc(self, tid: int) -> None:
        """One `Term` command's share of the statement's store."""
        if not self.counting:
            self.store += STORE_TERM + 4 * len(self.sig.terms[tid].binders)

    def emit(self, e) -> None:
        """Put one node for `e` on the stack.

        Sharing is by *need*: a composite that occurs once is built with
        `Term`, which costs a stack word and nothing else; a composite that
        occurs more than once is saved once and referred to, because `mm0-c`
        matches a declaration's expression with `URef`, which is pointer
        equality — a statement that uses `(tcons ?a ?b)` twice must see one
        node twice, not two equal ones.
        """
        if e[0] == "var":
            self.op(CMD_PROOF_REF, e[1])
            return
        if e[0] == "meta":
            raise MathError("an argument stayed undetermined")
        if self.counting:
            self.counts[e] = self.counts.get(e, 0) + 1
            for a in e[2]:
                self.emit(a)
            return
        slot = self.slots.get(e)
        if slot is not None:
            self.out += pack_cmd(CMD_PROOF_REF, slot)
            return
        if not e[2]:
            self.slots[e] = self.heap
            self.heap += 1
            self.alloc(e[1])
            self.out += pack_cmd(CMD_PROOF_TERM_SAVE, e[1])
            return
        for a in e[2]:
            self.emit(a)
        if self.counts.get(e, 0) > 1:
            self.slots[e] = self.heap
            self.heap += 1
            self.alloc(e[1])
            self.out += pack_cmd(CMD_PROOF_TERM_SAVE, e[1])
        else:
            self.alloc(e[1])
            self.out += pack_cmd(CMD_PROOF_TERM, e[1])

    def both(self, n: Node) -> tuple[list[tuple], tuple]:
        """`n`'s arguments and conclusion: kept by the plan, or rebuilt."""
        if n.derived is not None:
            return n.args, n.derived
        return self.res.both(n)

    def derived_of(self, n: Node) -> tuple:
        """The statement `n`'s application proves."""
        return n.derived if n.derived is not None else self.res.derived(n)

    def want_of(self, parent: Node, i: int) -> tuple:
        """The statement `parent` demands of its `i`-th subproof."""
        kid = parent.kids[i]
        return kid.want if kid.want is not None else self.res.want(parent, i)

    def goal(self, n: Node, refs: dict[Node, int]) -> None:
        """Emit the derivation of `n`'s conclusion and apply `n`'s rule to it.

        The rule's arguments and conclusion are resolved only after the
        subproofs, so no statement is held across a descent: that, and not the
        recursion, is what keeps the stream's peak independent of the row.
        """
        for i, kid in enumerate(n.kids):
            self.subproof(kid, self.want_of(n, i), refs)
        args, derived = self.both(n)
        for a in args:
            self.emit(a)
        self.emit(derived)
        self.op(CMD_PROOF_THM, n.rule.id)

    def subproof(self, kid: Node, want: tuple, refs: dict[Node, int]) -> None:
        """Emit a proof of `want` — the statement the parent demands."""
        slot = refs.get(kid)
        if slot is not None:        # a hypothesis of the statement being built
            self.emit(("var", slot))
            return
        if kid.thm_id is not None:  # cut: apply the local theorem instead
            self.apply(kid)
            return
        if want == self.derived_of(kid):
            self.goal(kid, refs)
            return
        # `Conv` pops the proof first and the expression second, so the
        # expression has to be on the stack before the subproof.
        self.emit(want)
        self.goal(kid, refs)
        self.op(CMD_PROOF_CONV)
        self.prove_conv(want, self.derived_of(kid))

    def apply(self, kid: Node) -> None:
        """Apply `kid`'s local theorem, producing a proof of `kid.want`.

        The local theorem's declaration is the enclosing theorem's binders, so
        the arguments are the variables `Ref 0 .. Ref n-1` — no expression is
        rebuilt to say them again.
        """
        for i in range(self.nargs):
            self.emit(("var", i))
        for grandchild in kid.cut_kids:
            self.subproof(grandchild, grandchild.want, {})
        # `Thm` pops the target first, then the arguments, then the hypothesis
        # proofs in reverse declaration order — so the target goes on last.
        self.emit(kid.want)
        self.op(CMD_PROOF_THM, kid.thm_id)

    def prove_conv(self, a, b) -> None:
        """Emit a proof of the obligation `a =?= b` (`a` the conv side).

        Definitions are unfolded on whichever side has one; two terms with the
        same head are compared argument-wise with `Cong`; the leaves are the
        shared constants and the declaration's own variables, where `Refl`
        holds because both nodes are literally the same slot.
        """
        pending = [(a, b)]
        while pending:
            a, b = pending.pop()
            if a[0] == "term" and b[0] == "term" and a[1] == b[1]:
                if len(a[2]) != len(b[2]):
                    raise MathError(
                        f"arity mismatch: {_show(a)} vs {_show(b)}")
                self.op(CMD_PROOF_CONG)
                for i in range(len(a[2]) - 1, -1, -1):
                    pending.append((a[2][i], b[2][i]))
                continue
            if a == b and a[0] == "var":
                self.op(CMD_PROOF_REFL)
                continue
            if a[0] == "term" and a[1] in self.sig.def_bodies:
                body = unfold(a, self.sig.def_bodies)
                self.emit(body)
                self.op(CMD_PROOF_UNFOLD)
                pending.append((body, b))
                continue
            if b[0] == "term" and b[1] in self.sig.def_bodies:
                self.op(CMD_PROOF_SYMM)
                body = unfold(b, self.sig.def_bodies)
                self.emit(body)
                self.op(CMD_PROOF_UNFOLD)
                pending.append((body, a))
                continue
            raise MathError(
                f"no conversion from {_show(a)} to {_show(b)}: the statements "
                "differ by more than definition unfolding")


class Signature:
    """Sorts, term table and theorem table as `mm0-c` indexes them."""

    def __init__(self, decls: list[Decl], proofs: dict[str, object] | None = None,
                 explain: list[str] | None = None, chunk_bytes: int = 0,
                 on_demand: bool = False):
        self.decls = list(decls)
        self.proofs = proofs or {}          # theorem name → proof tree
        self.explain = explain              # collects the dry-run report
        self.chunk_bytes = chunk_bytes      # 0: one statement per theorem
        # `on_demand`: resolve each rule's statements where they are used and
        # drop them again, instead of resolving the whole plan once. Same bytes,
        # about three times the wall clock, and a plan whose memory does not grow
        # with the number of rules (see `Resolver`).
        self.on_demand = on_demand
        self._tables()
        phase("tables")
        self.plans: dict[str, Plan] = {}
        self.encoded: dict[str, tuple] = {}   # name → (unify bytes, proof bytes)
        self.proof_offsets: dict[str, int] = {}  # theorem → proof start in the file
        self.stores: dict[str, int] = {}      # statement → bytes of store
        self._plan()
        phase("plan")
        self._encode()
        phase("encode")

    def _tables(self) -> None:
        """Sort/term/theorem tables, and the rules a proof can apply."""
        self.sorts = [d for d in self.decls if d.kind == "sort"]
        self.terms = [d for d in self.decls if d.kind in ("term", "def")]
        self.thms = [d for d in self.decls if d.kind in ("axiom", "theorem")]
        self.sort_id = {d.name: i for i, d in enumerate(self.sorts)}
        self.term_id = {d.name: i for i, d in enumerate(self.terms)}
        self.term_sig = {d.name: (i, len(d.binders))
                         for i, d in enumerate(self.terms)}
        # `def` bodies, for `Unfold`: a definition's value as a pattern over its
        # own binders. This is what a conversion proof expands step by step.
        self.def_bodies: dict[int, tuple] = {
            i: self._expr(d, d.body)
            for i, d in enumerate(self.terms) if d.kind == "def"
        }
        # Provisional ids: `_plan` renumbers them once the local theorems a
        # chunked proof needs have been inserted into the table.
        self.rules: dict[str, Rule] = {}
        for i, d in enumerate(self.thms):
            self.rules[d.name] = Rule(
                i, d.name, len(d.binders),
                [self._expr(d, h) for h in d.hyps],
                self._expr(d, d.concl))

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
                if self.chunk_bytes:
                    proof += self._emit_def(d, body)
                else:
                    proof_expr(body, proof)
            unify += pack_cmd(CMD_END)
            proof += pack_cmd(CMD_END)
            self.encoded[d.name] = (bytes(unify), bytes(proof))
        for d in self.thms:
            if d.kind == "local_theorem":
                concl, hyps = d.chunk.concl, [h for _kid, h in d.chunk.hyps]
            else:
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
            if d.kind == "theorem":
                if d.name not in self.proofs:
                    raise MathError(
                        f"no proof supplied for theorem {d.name}; the `.mm1` "
                        "is where the derivation lives")
                if hyps:
                    raise MathError(
                        f"theorem {d.name} has hypotheses; a theorem's own "
                        "premises need `Hyp` + `Ref` plumbing this emitter has "
                        "not needed yet")
                proof += self._emit_theorem(self.plans[d.name])
            elif d.kind == "local_theorem":
                proof += self._emit_chunk(d.chunk)
            elif self.chunk_bytes:
                proof += self._emit_axiom(d, concl, hyps)
            else:
                for h in hyps:
                    proof_expr(h, proof)
                    proof += pack_cmd(CMD_PROOF_HYP)
                proof_expr(concl, proof)
            proof += pack_cmd(CMD_END)
            self.encoded[d.name] = (bytes(unify), bytes(proof))

    # ── chunking: one statement per store-sized piece of the proof ──────
    def _plan(self) -> None:
        """Insert the local theorems a chunked proof needs, in table order.

        A piece of a derivation becomes a `local theorem` (`CMD_STMT_LOCAL_THM`)
        whose hypotheses are the statements its cut children prove and whose
        conclusion is the statement its parent demands. `mm0-c` empties the
        store, the heap and the stack at the start of every statement, so the
        peak becomes the largest piece instead of the whole derivation.

        Nothing about this reaches the `.mm0`: `verify` calls `parse_until` only
        for a non-local statement, so a local theorem is checked against the
        binary's own theorem table and never looked up in the spec file the
        checker reads on stdin.
        """
        final: list[Decl] = []
        for n, d in enumerate(self.decls):
            if d.kind == "theorem" and d.name in self.proofs:
                plan = self._plan_proof(d, self.explain)
                self.plans[d.name] = plan
                final.extend(ch.decl for ch in plan.chunks)
                if (n + 1) % 25 == 0:
                    phase(f"plan {n + 1}/{len(self.decls)} {d.name}")
            final.append(d)
        self.decls = final
        self.thms = [d for d in self.decls
                     if d.kind in ("axiom", "theorem", "local_theorem")]
        for i, d in enumerate(self.thms):
            if d.kind == "local_theorem":
                chunk = d.chunk
                chunk.node.thm_id = i
                self.rules[d.name] = Rule(
                    i, d.name, len(d.binders),
                    [h for _kid, h in chunk.hyps], chunk.concl)
            else:
                self.rules[d.name].id = i

    def _statement(self, nargs: int, heap: int, body,
                   res: "Resolver | None" = None) -> bytes:
        """Emit one statement: a counting pass, then the stream itself."""
        st = Stream(self, nargs, heap, res)
        body(st)                       # count which nodes need saving
        st.counting = False
        del st.out[:]
        st.slots.clear()
        st.heap = heap
        # `load_args` allocates one `store_var` per binder before the stream runs.
        st.store = nargs * STORE_VAR
        body(st)
        return bytes(st.out), st.store

    def _emit_def(self, d: Decl, body: tuple) -> bytes:
        """A `def`'s value, sharing nodes that occur more than once.

        `proof_expr` builds every occurrence, which is what makes a `def` the
        largest statement in the artifact: `sd1254` of `ConLeche.Model`
        allocates 146,300,816 B of store that way, 9% past the 2²⁷ cap on its
        own, while its body mentions far fewer distinct nodes than occurrences.
        """
        nargs = len(d.binders)

        def body_stream(st: Stream) -> None:
            st.emit(body)

        data, store = self._statement(nargs, nargs, body_stream)
        self.stores[d.name] = store
        return data

    def _emit_axiom(self, d: Decl, concl: tuple, hyps: list[tuple]) -> bytes:
        """An `axiom`'s statement stream, sharing nodes that repeat."""
        nargs = len(d.binders)

        def body_stream(st: Stream) -> None:
            for h in hyps:
                st.emit(h)
                st.out += pack_cmd(CMD_PROOF_HYP)
                st.heap += 1
            st.emit(concl)

        data, store = self._statement(nargs, nargs, body_stream)
        self.stores[d.name] = store
        return data

    def _emit_theorem(self, plan: Plan) -> bytes:
        nargs = len(plan.decl.binders)
        # One statement, resolved once: the root is emitted twice (count, then
        # stream) and re-resolving it would cost the same twice for nothing.
        root_derived = (plan.root.derived if plan.root.derived is not None
                        else plan.res.derived(plan.root))

        def body(st: Stream) -> None:
            if plan.declared == root_derived:
                st.goal(plan.root, {})
            else:
                st.emit(plan.declared)
                st.goal(plan.root, {})
                st.op(CMD_PROOF_CONV)
                st.prove_conv(plan.declared, root_derived)

        data, store = self._statement(nargs, nargs, body, plan.res)
        self.stores[plan.decl.name] = store
        return data

    def _emit_chunk(self, chunk: Chunk) -> bytes:
        nargs = len(chunk.decl.binders)
        derived = (chunk.node.derived if chunk.node.derived is not None
                   else chunk.res.derived(chunk.node))

        def body(st: Stream) -> None:
            refs: dict[Node, int] = {}
            for kid, hyp in chunk.hyps:
                st.emit(hyp)
                st.out += pack_cmd(CMD_PROOF_HYP)
                slot = st.heap
                st.heap += 1
                if not st.counting:
                    refs[kid] = slot
            if chunk.concl == derived:
                st.goal(chunk.node, refs)
            else:
                st.emit(chunk.concl)
                st.goal(chunk.node, refs)
                st.op(CMD_PROOF_CONV)
                st.prove_conv(chunk.concl, derived)

        data, store = self._statement(nargs, nargs, body, chunk.res)
        self.stores[chunk.decl.name] = store
        return data

    # ── cost model for the partitioner ───────────────────────────────────
    def _cost(self, e, memo: dict | None = None) -> int:
        """Store bytes an emission of `e` allocates.

        `Stream.emit` builds a node once and refers to it every time after
        that (a `SAVE` followed by `REF`s), so the store pays one `store_term`
        per *distinct* node however often it is mentioned. Distinctness is
        structural, not identity: the stream's own share table (`Stream.slots`)
        is keyed by the expression itself, so two equal-but-separately-built
        trees are one node there and have to be one node here.
        """
        if e[0] != "term":
            return 0
        if memo is None:
            memo = {}
        hit = memo.get(e)
        if hit is not None:
            return hit
        total = STORE_TERM + 4 * len(e[2])
        for a in e[2]:
            total += self._cost(a, memo)
        memo[e] = total
        return total

    def _conv_cost(self, a, b, memo: dict | None = None) -> int:
        """Store bytes `prove_conv(a, b)` can allocate."""
        if memo is None:
            memo = {}
        total = 0
        pending = [(a, b)]
        while pending:
            a, b = pending.pop()
            if a[0] == "term" and b[0] == "term" and a[1] == b[1]:
                pending.extend(zip(a[2], b[2]))
                continue
            if a == b and a[0] == "var":
                continue
            if a[0] == "term" and a[1] in self.def_bodies:
                body = unfold(a, self.def_bodies)
                total += self._cost(body, memo)
                pending.append((body, b))
                continue
            if b[0] == "term" and b[1] in self.def_bodies:
                body = unfold(b, self.def_bodies)
                total += self._cost(body, memo)
                pending.append((a, body))
                continue
            raise MathError(
                f"no conversion from {_show(a)} to {_show(b)}: the statements "
                "differ by more than definition unfolding")
        return total

    def _layout(self, res: Resolver, n: Node, want: tuple, budget: int,
                cuts: set) -> tuple[int, int, int]:
        """Greedy chunking: inline a child while the statement still fits.

        Returns `(body, frag, app)` in store bytes: `body` is what `n` costs as
        an inlined subproof, `frag` what it costs as a statement of its own
        (`body` plus its hypothesis prologue), and `app` what *applying* the
        local theorem costs its parent — its arguments, its target, and the
        applications of its own hypotheses. `want` is the statement the parent
        demands; a node's own statements are resolved here and dropped again, so
        the layout holds one node's statements rather than the row's.
        """
        args, derived = ((n.args, n.derived) if n.derived is not None
                         else res.both(n))
        own_memo: dict = {}
        own = (sum(self._cost(a, own_memo) for a in args)
               + self._cost(derived, own_memo))
        if want != derived:
            own += (self._cost(want, own_memo)
                    + self._conv_cost(want, derived, own_memo))
        laid = []
        for i, kid in enumerate(n.kids):
            kwant = (kid.want if kid.want is not None else res.want(n, i))
            laid.append((kid, kwant) + self._layout(res, kid, kwant, budget, cuts))
        total, n.cut_kids = own, []
        for kid, kwant, kbody, _kfrag, kapp in laid:
            if total + kbody <= budget:
                total += kbody
            else:
                total += kapp
                n.cut_kids.append(kid)
                cuts.add(kid)
                kid.want = kwant       # the only statement this node keeps
        prologue_memo: dict = {}
        prologue = sum(self._cost(kid.want, prologue_memo) for kid in n.cut_kids)
        n_frag = total + prologue
        own_only_memo: dict = {}
        n_app = (sum(self._cost(a, own_only_memo) for a in args)
                 + self._cost(want, own_only_memo)
                 + sum(kid_app for kid, _kw, _b, _f, kid_app in laid
                       if kid in n.cut_kids))
        return total, n_frag, n_app

    # ── proof terms → proof streams ─────────────────────────────────────────
    def _plan_proof(self, d: Decl, explain: list[str] | None) -> Plan:
        """Solve one theorem's instantiation and cut it into statements.

        A node is an atom (a rule with no premises) or `(rule subproof…)`, one
        subproof per hypothesis. The binary stream needs more than the tree: a
        rule's *arguments* and its *conclusion*, which the `.mm1` leaves to
        elaboration. They are not available top-down — `ty_app`'s `a` and `b`
        appear only in its first premise, and `ty_var0`'s context only in the
        statement its parent demands — so the whole tree is first solved as one
        unification problem:

          * every rule application gets a metavariable per argument,
          * each premise contributes the equation
            `hypothesis[parent] = conclusion[child]`,
          * the root's conclusion is equated with the statement to be proved,
          * definitions are opaque terms that may be unfolded when the two
            sides are headed differently (that is the conversion `mm0-c` asks
            for explicitly).

        Solving binds every argument. Emission then walks the tree: a child is
        emitted under its own derived conclusion, and wherever the parent needs
        a *different* (but definitionally equal) statement, `Conv` plus
        `prove_conv` bridges the two.

        Once the terms are known, `_layout` decides where to cut the tree. A cut
        node becomes a `local theorem` of its own, so its store, heap and stack
        start empty; the parent then only has to apply it.

        `explain`, when given, collects one line per rule application naming
        each argument and the equation that fixed it — the dry run.
        """
        counter = [0]
        nodes = [0]

        def build(src) -> Node:
            if isinstance(src, str):
                rule, kids_src = self._rule(src), ()
            else:
                rule, kids_src = self._rule(src[0]), src[1:]
            if len(kids_src) != len(rule.hyps):
                raise MathError(
                    f"{rule.name}: {len(kids_src)} subproof(s) for "
                    f"{len(rule.hyps)} hypothesis(es)")
            nodes[0] += 1
            label = f"{rule.name}#{nodes[0]}"
            mvars = []
            for _ in range(rule.nargs):
                mvars.append(("meta", counter[0]))
                counter[0] += 1
            return Node(rule, [build(k) for k in kids_src], mvars, label)

        # ── the instantiation problem ──────────────────────────────────────
        subst: dict[int, tuple] = {}      # metavariable → expression
        origin: dict[int, str] = {}       # metavariable → where it was fixed
        resolved: dict[int, tuple] = {}   # id(expression) → (expression, value)

        def deref(e):
            while e[0] == "meta":
                v = subst.get(e[1])
                if v is None:
                    return e
                e = v
            return e

        def resolve(e):
            """An expression over the current substitution, DAG and all.

            The substitution is a DAG: one subterm is reached from many
            metavariables. Rebuilding it per path turns that DAG into a tree,
            and a tree of a shared DAG is exponential — on `CtxOkP.extend`
            this pass alone went from 335 MB to 15 GB against a 30 GB machine,
            while unification itself never passed 335 MB. One entry per
            *distinct* input node keeps the sharing, which is what the emitted
            stream wants anyway: `Stream.emit` saves a node that occurs twice
            and refers to it after that.

            The entry holds its own key's input, so the id of a memoised node
            cannot be reused by a later tuple while the entry lives.
            """
            key = id(e)
            hit = resolved.get(key)
            if hit is not None:
                return hit[1]
            d = deref(e)
            if d[0] == "term":
                out = ("term", d[1], tuple(resolve(a) for a in d[2]))
            else:
                out = d
            resolved[key] = (e, out)
            return out

        def inst(pattern, mvars):
            if pattern[0] == "var":
                return deref(mvars[pattern[1]])
            return ("term", pattern[1],
                    tuple(inst(a, mvars) for a in pattern[2]))

        def occurs(m: int, e) -> bool:
            e = deref(e)
            if e[0] == "meta":
                return e[1] == m
            if e[0] == "var":
                return False
            return any(occurs(m, a) for a in e[2])

        def unify(a, b, where: str) -> None:
            work = [(a, b)]
            while work:
                a, b = work.pop()
                a, b = deref(a), deref(b)
                if a == b:
                    continue
                if a[0] == "meta":
                    if occurs(a[1], b):
                        raise MathError(f"{where}: cyclic instantiation")
                    subst[a[1]] = b
                    origin.setdefault(a[1], where)
                    continue
                if b[0] == "meta":
                    if occurs(b[1], a):
                        raise MathError(f"{where}: cyclic instantiation")
                    subst[b[1]] = a
                    origin.setdefault(b[1], where)
                    continue
                if a[0] == "term" and b[0] == "term" and a[1] == b[1]:
                    if len(a[2]) != len(b[2]):
                        raise MathError(f"{where}: arity mismatch")
                    work.extend(zip(a[2], b[2]))
                    continue
                if a[0] == "term" and a[1] in self.def_bodies:
                    work.append((unfold(a, self.def_bodies), b))
                    continue
                if b[0] == "term" and b[1] in self.def_bodies:
                    work.append((a, unfold(b, self.def_bodies)))
                    continue
                raise MathError(
                    f"{where}: {_show(a)} and {_show(b)} are not the same "
                    "statement, even up to definition unfolding")

        root = build(self.proofs[d.name])
        stack = [root]
        while stack:
            n = stack.pop()
            stack.extend(n.kids)
            for i, (hyp, kid) in enumerate(zip(n.rule.hyps, n.kids)):
                unify(inst(hyp, n.mvars),
                      inst(kid.rule.concl, kid.mvars),
                      f"{n.label} premise {i + 1} vs {kid.label}")
        declared = self._expr(d, d.concl)
        unify(inst(root.rule.concl, root.mvars), declared,
              f"{root.label} conclusion vs the declared statement")

        # Every argument must now be fixed: the leaves are the theorem's own
        # binders, so a rule's arguments and its conclusion are ground
        # expressions over variables `0 .. n-1`.
        stack = [root]
        while stack:
            n = stack.pop()
            free = [i for i, m in enumerate(n.mvars) if deref(m)[0] == "meta"]
            if free:
                raise MathError(
                    f"{n.label}: argument {free[0]} is never fixed by any "
                    "subproof or by the statement being proved")
            stack.extend(n.kids)
        if not self.on_demand:
            # One resolution per node, kept, so the stream only looks statements
            # up: the fast path, and what a sweep wants. It costs ~21 KB of
            # store per rule application — fine at 47,000 rules, 16 GB at
            # `EnvModelM.renameCore`'s 770,595.
            stack = [root]
            while stack:
                n = stack.pop()
                n.derived = resolve(inst(n.rule.concl, n.mvars))
                n.args = [resolve(m) for m in n.mvars]
                stack.extend(n.kids)
            root.want = declared
            stack = [root]
            while stack:
                n = stack.pop()
                for hyp, kid in zip(n.rule.hyps, n.kids):
                    kid.want = resolve(inst(hyp, n.mvars))
                    stack.append(kid)

        if explain is not None:
            names = [dd.name for dd in self.terms]

            def origin_of(m) -> str:
                seen = set()
                while m[0] == "meta":
                    if m[1] in origin:
                        return origin[m[1]]
                    if m[1] in seen or m[1] not in subst:
                        return "never fixed"
                    seen.add(m[1])
                    m = subst[m[1]]
                return "fixed directly by its equation"

            def walk_explain(n, depth=0):
                pad = "  " * depth
                explain.append(f"{pad}{n.label}")
                for i, m in enumerate(n.mvars):
                    explain.append(
                        f"{pad}  arg {i} = {_show_named(resolve(m), names)}")
                    explain.append(f"{pad}        fixed by {origin_of(m)}")
                for kid in n.kids:
                    walk_explain(kid, depth + 1)

            walk_explain(root)

        # ── chunking ───────────────────────────────────────────────────────
        res = Resolver(subst, self.def_bodies)
        cuts: set[Node] = set()
        if self.chunk_bytes:
            self._layout(res, root, declared, self.chunk_bytes, cuts)
        order: list[Node] = []

        def post(n: Node) -> None:
            for kid in n.kids:
                post(kid)
            if n in cuts:
                order.append(n)

        post(root)
        chunks: list[Chunk] = []
        for i, n in enumerate(order):
            decl = Decl("local_theorem", f"{d.name}.chunk{i}",
                        binders=d.binders, sort="Prop")
            decl.chunk = Chunk(n, decl,
                               [(kid, kid.want) for kid in n.cut_kids], n.want)
            decl.chunk.res = res
            chunks.append(decl.chunk)
        if explain is not None and chunks:
            explain.append(f"chunking: {len(chunks)} local theorem(s), "
                           f"budget {self.chunk_bytes} B per statement")
        return Plan(d, root, declared, chunks, res)

    def _rule(self, name: str) -> Rule:
        rule = self.rules.get(name)
        if rule is None:
            raise MathError(f"proof applies unknown rule {name!r}")
        return rule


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
        elif d.kind == "axiom":
            buf += stmt(CMD_STMT_AXIOM, sig.encoded[d.name][1])
        else:
            payload = sig.encoded[d.name][1]
            # A local theorem is checked exactly like a theorem, but `verify`
            # does not call `parse_until` for it: nothing about it appears in
            # the `.mm0` the checker reads beside the binary.
            enc = stmt(CMD_STMT_LOCAL_THM if d.kind == "local_theorem"
                       else CMD_STMT_THM, payload)
            # Where the proof stream starts, so a control can corrupt a byte the
            # verifier actually reads rather than trailing padding.
            sig.proof_offsets[d.name] = len(buf) + len(enc) - len(payload)
            buf += enc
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
            "axiom": "thm", "theorem": "thm", "local_theorem": "thm"}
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


def parse_proofs(mm1_text: str) -> dict[str, object]:
    """The `.mm1`'s theorem proofs, as trees of `(rule subproof…)`/atoms.

    The proof file is where the derivation lives; the `.mm0` only states the
    goal. Parsing is iterative because a derivation nests as deeply as the term
    it types, and a recursive descent would hit Python's recursion limit on
    exactly the rows Phase 4 exists to serialize.
    """
    import re as _re
    proofs: dict[str, object] = {}
    for m in _re.finditer(r"(?:^|\n)\s*(?:pub\s+)?theorem\s+([A-Za-z_][A-Za-z0-9_.]*)\s*:",
                          mm1_text):
        name = m.group(1)
        # `$ statement $ =\n  '(proof);` — the `=` and the quote are separated
        # by a newline in every artifact the emitter writes.
        pf = _re.compile(r"=\s*'\s*").search(mm1_text, m.end())
        if pf is None:
            raise MathError(f"{name}: theorem has no proof (`= '...`)")
        j = pf.end()
        if mm1_text.startswith("(", j):
            root, _end = _parse_sexpr(mm1_text, j)
        else:
            # A rule without premises is an atom and its arguments are
            # inferred: `'(ax_id);` is the whole proof of `$ tty tk0 $`.
            ident = _re.compile(r"[A-Za-z_][A-Za-z0-9_.]*").match(mm1_text, j)
            if ident is None:
                raise MathError(f"{name}: unrecognised proof")
            root = ident.group(0)
        proofs[name] = root
    return proofs


def _parse_sexpr(text: str, i: int):
    """Read one `(...)` term starting at `text[i]`; return (tree, index past it)."""
    stack: list[list] = []
    n = len(text)
    while i < n:
        c = text[i]
        if c == "(":
            stack.append([])
            i += 1
        elif c == ")":
            if not stack:
                raise MathError("unbalanced proof term")
            done = tuple(stack.pop())
            i += 1
            if stack:
                stack[-1].append(done)
            else:
                return done, i
        elif c.isspace() or c == "'":
            i += 1
        else:
            j = i
            while j < n and (text[j].isalnum() or text[j] in "_.-"):
                j += 1
            if j == i:
                raise MathError(f"unexpected {c!r} in proof term at {i}")
            if not stack:
                raise MathError("proof term must begin with '('")
            stack[-1].append(text[i:j])
            i = j
    raise MathError("unterminated proof term")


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


def artifact(dirpath: Path, dry_run: bool = False,
             chunk_bytes: int = 0, on_demand: bool = False) -> int:
    """Emit `full.mmb` for an assembled artifact (`full.mm0` + `full.mm1`).

    This is the Phase 4 replacement for `mm0-rs compile`: the declaration
    tables come from the `.mm0` `mm0-c` will read, and the proofs come from the
    `.mm1` proof file the emitter already writes. The binary is then checked by
    the same `mm0-c` run the scan performs, so nothing is trusted that was not
    checked before.
    """
    mm0 = dirpath / "full.mm0"
    mm1 = dirpath / "full.mm1"
    mmb = dirpath / "full.mmb"
    for p in (mm0, mm1):
        if not p.exists():
            print(f"mmb_emit: missing {p}", file=sys.stderr)
            return 2
    decls = parse_signature(mm0)
    phase("parse .mm0")
    proofs = parse_proofs(mm1.read_text())
    phase("parse .mm1")
    thms = [d for d in decls if d.kind == "theorem"]
    missing = [d.name for d in thms if d.name not in proofs]
    if missing:
        print(f"mmb_emit: no proof for {len(missing)} theorem(s): "
              f"{', '.join(missing[:3])}", file=sys.stderr)
        return 2
    explain: list[str] | None = [] if dry_run else None
    sig = Signature(decls, proofs, explain, chunk_bytes, on_demand)
    if dry_run:
        print("\n".join(explain))
        print("dry run: every rule application is instantiated; nothing written")
        return 0
    data = build(sig)
    phase("build .mmb")
    mmb.write_bytes(data)
    nlocal = sum(1 for d in sig.thms if d.kind == "local_theorem")
    print(f"artifact: {len(sig.sorts)} sorts, {len(sig.terms)} terms/defs, "
          f"{len(sig.thms)} axioms/theorems, {len(data)} B .mmb "
          f"({len(thms)} proof stream(s), {nlocal} local theorem(s))")
    if sig.stores:
        name, size = max(sig.stores.items(), key=lambda kv: kv[1])
        if not chunk_bytes:
            print(f"store: largest statement {size} B ({name})")
        elif size <= chunk_bytes:
            print(f"store: largest statement {size} B ({name}) of {chunk_bytes} B budget")
        else:
            # A node's own arguments and conclusion are one statement however
            # the proof is cut, so the budget is a floor as well as a ceiling.
            print(f"store: largest statement {size} B ({name}) is OVER the "
                  f"{chunk_bytes} B budget: one rule application's own "
                  "arguments and conclusion cannot be cut further")
    rc, log = run_mm0_c(mmb, mm0)
    if rc == 0:
        print("mm0-c: accepted the artifact")
    else:
        # The verifier echoes the whole proof on failure; a failing row is
        # 10^4 rules and 10^7 bytes, so the log goes to a file next to the
        # binary and only the verdict plus its first lines are printed.
        logpath = mmb.with_suffix(".mm0c.log")
        logpath.write_text(log)
        head = "\n".join(log.strip().splitlines()[:6])
        print(f"mm0-c: refused (exit {rc}); full log in {logpath}\n{head}",
              file=sys.stderr)
    return rc


SELFTEST_MM0 = """\
-- The emitter's own controls. Three theorems, each exercising one way a
-- binary proof stream can be wrong:
--
--   thm_proof   a bare rule application: argument list, conclusion, `Thm`
--   thm_unfold  conclusion stated unfolded: one `Unfold` on the conv side
--   thm_proj    a projection under a lift: `Unfold`, then `Cong` into the
--               lift's argument, then the shared `tpr` nodes
--   thm_chain   three nested applications: what chunking has to cut
provable sort Prop;
sort Term;
sort nat;

delimiter $ ( ) $;

term tk0: Term;
term tn0: nat;
term tw (a: Term): Term;
term tpr (a: Term) (i: nat): Term;
term tty (a: Term): Prop;

def td (a: Term): Term = $ tw a $;
def tlift (a: Term) (i: nat): Term = $ tw (tpr a i) $;

axiom ax_id (a: Term): $ tty a $;
axiom ax_d (a: Term): $ tty (td a) $;
axiom ax_lift (a: Term) (i: nat): $ tty (tlift a i) $;
axiom ax_w (a: Term): $ tty a $ > $ tty (tw a) $;

theorem thm_proof: $ tty tk0 $;
theorem thm_unfold: $ tty (tw tk0) $;
theorem thm_proj: $ tty (tw (tpr tk0 tn0)) $;
theorem thm_chain: $ tty (tw (tw (tw tk0))) $;
"""

SELFTEST_MM1 = """\
theorem thm_proof: $ tty tk0 $ =
  'ax_id;
theorem thm_unfold: $ tty (tw tk0) $ =
  'ax_d;
theorem thm_proj: $ tty (tw (tpr tk0 tn0)) $ =
  'ax_lift;
theorem thm_chain: $ tty (tw (tw (tw tk0))) $ =
  '(ax_w (ax_w (ax_w ax_id)));
"""


SELFTEST_CHUNK_BYTES = 200


def selftest() -> int:
    """Emit and verify a small artifact, then try to break it.

    The controls are negative as well as positive: a `.mmb` that `mm0-c`
    accepts proves nothing unless a corrupted proof byte makes it refuse, and
    a conversion is only tested if the statement differs from the premise.
    """
    import tempfile
    with tempfile.TemporaryDirectory() as td:
        d = Path(td)
        (d / "full.mm0").write_text(SELFTEST_MM0)
        (d / "full.mm1").write_text(SELFTEST_MM1)
        rc = artifact(d)
        if rc:
            print(f"selftest: the artifact was refused (exit {rc})",
                  file=sys.stderr)
            return rc
        sig = Signature(parse_signature(d / "full.mm0"),
                        parse_proofs((d / "full.mm1").read_text()))
        data = build(sig)
        if data != (d / "full.mmb").read_bytes():
            print("selftest: the emitter is not byte-deterministic",
                  file=sys.stderr)
            return 1
        missing = [n for n in ("thm_proof", "thm_unfold", "thm_proj")
                   if n not in sig.proof_offsets]
        if missing:
            print(f"selftest: no proof stream for {', '.join(missing)}",
                  file=sys.stderr)
            return 1
        for name, off in sorted(sig.proof_offsets.items()):
            bad = bytearray(data)
            bad[off] ^= 0x40
            (d / "bad.mmb").write_bytes(bad)
            rc, log = run_mm0_c(d / "bad.mmb", d / "full.mm0")
            if rc == 0:
                print(f"selftest: {name}: a corrupted proof stream was "
                      "accepted", file=sys.stderr)
                return 1
            print(f"selftest: {name}: proof byte {off} corrupted, "
                  f"mm0-c refused (exit {rc})")
        # The dry run has to instantiate without writing a binary.
        (d / "full.mmb").unlink()
        rc = artifact(d, dry_run=True)
        if rc or (d / "full.mmb").exists():
            print("selftest: the dry run wrote a file or failed",
                  file=sys.stderr)
            return 1
        print("selftest: dry run instantiated every rule and wrote nothing")
        plain_store = max(sig.stores.values())
    # Chunking (rung 4c): a budget small enough to cut has to verify, has to
    # actually emit local theorems, has to make each of them load-bearing, and
    # has to leave every statement smaller than the single-statement build.
    with tempfile.TemporaryDirectory() as td:
        d = Path(td)
        (d / "full.mm0").write_text(SELFTEST_MM0)
        (d / "full.mm1").write_text(SELFTEST_MM1)
        rc = artifact(d, chunk_bytes=SELFTEST_CHUNK_BYTES)
        if rc:
            print("selftest: the chunked artifact was refused", file=sys.stderr)
            return rc
        sig = Signature(parse_signature(d / "full.mm0"),
                        parse_proofs((d / "full.mm1").read_text()),
                        chunk_bytes=SELFTEST_CHUNK_BYTES)
        locals_ = [x.name for x in sig.thms if x.kind == "local_theorem"]
        if not locals_:
            print("selftest: the chunk budget cut nothing", file=sys.stderr)
            return 1
        data = build(sig)
        for name in locals_:
            bad = bytearray(data)
            bad[sig.proof_offsets[name]] ^= 0x40
            (d / "bad.mmb").write_bytes(bad)
            rc, log = run_mm0_c(d / "bad.mmb", d / "full.mm0")
            if rc == 0:
                print(f"selftest: {name}: a corrupted local theorem was "
                      "accepted", file=sys.stderr)
                return 1
            print(f"selftest: {name}: proof byte "
                  f"{sig.proof_offsets[name]} corrupted, mm0-c refused "
                  f"(exit {rc})")
        chunked_store = max(sig.stores.values())
        if chunked_store >= plain_store:
            print(f"selftest: chunking did not shrink the largest statement "
                  f"({chunked_store} vs {plain_store} B)", file=sys.stderr)
            return 1
        print(f"selftest: {len(locals_)} local theorem(s) cut the largest "
              f"statement from {plain_store} to {chunked_store} B")
    with tempfile.TemporaryDirectory() as td:
        if prefix(Path(td)):
            return 1
    print("selftest: OK")
    return 0


def theory_signature() -> Signature:
    decls: list[Decl] = []
    for p in THEORIES:
        decls += parse_signature(p)
    return Signature(decls)


RECURSION_LIMIT = 400_000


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
    ap.add_argument("--artifact", metavar="DIR",
                    help="emit full.mmb from DIR/full.mm0 and DIR/full.mm1, "
                         "then check it with mm0-c")
    ap.add_argument("--dry-run", action="store_true",
                    help="with --artifact: print each rule's instantiation"
                         " instead of writing a file")
    ap.add_argument("--chunk-store-bytes", metavar="N", type=int, default=0,
                    help="with --artifact: keep every mm0-c statement under N "
                         "bytes of store by sharing repeated nodes in "
                         "def/axiom statements and cutting theorem proofs "
                         "into local theorems (0: emit each declaration as "
                         "one statement, sharing only inside a theorem proof)")
    ap.add_argument("--resolve-on-demand", action="store_true",
                    help="with --artifact: rebuild each rule's statements "
                         "where the stream uses them and keep none of them, "
                         "which bounds the plan's memory on a very large proof "
                         "at about three times the wall clock")
    ap.add_argument("--timing", action="store_true",
                    help="report each phase's wall clock and resident memory on "
                         "stderr, so a slow row says which phase is slow")
    ap.add_argument("--selftest", action="store_true",
                    help="emit and verify the theory prefix in a temp dir")
    args = ap.parse_args()
    global TIMING
    TIMING = args.timing
    # A statement nests as deep as the proof that builds it: `EnvModelM.renameCore`
    # reaches past the default 1,000 and stopped the parse with `RecursionError`.
    # From CPython 3.11 a Python-to-Python call no longer consumes C stack, so the
    # limit is a depth budget and not a stack-size one.
    sys.setrecursionlimit(RECURSION_LIMIT)
    if args.prefix:
        return prefix(Path(args.prefix))
    if args.artifact:
        return artifact(Path(args.artifact), args.dry_run,
                        args.chunk_store_bytes, args.resolve_on_demand)
    if args.selftest:
        return selftest()
    ap.print_help()
    return 2


if __name__ == "__main__":
    sys.exit(main())
