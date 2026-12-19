# Rust ↔ AustralVM translation fixtures (§12)

This directory is the fixture set for [`scripts/llm-translate`](../../scripts/llm-translate),
the bounded translation loop of [PLAN_avm_pkg.md §12](../../PLAN_avm_pkg.md).
A model, or `stub-generator` standing in for one, writes an Austral module; the
loop first reads the Rust reference from its MIR and then accepts a candidate
only when the gates agree. An explicit input set adds the behavioural gate.

## The pair

| file | role |
|---|---|
| `AddPair.rs` | the reference function, `fn add_pair(x: i64, y: i64) -> i64` |
| `AddPair.aum` | its trusted Austral translation, plus a `main` that calls it with `(3, 4)` |
| `stub-generator` | a fixture generator: `clean`, `twostmt`, `mutant`, `cheat`, `broken`, `eventually`, `ifbody`, `ifother`, `ifchoose`, `ifchoose-swap`, `loopbody`, `loopwrong`, `loopother`, `loopbound`, `boolpick` |
| `IfBranch.aum` | the G12.2 control: an `if` body the compiler accepts and the net translator refuses |
| `IfSame.aum` | the G12.9 reference: the `if` body the CPS comparison starts from |
| `IfRenamed.aum` | the same `if` body in a second module, so the CPS bodies and lowerings must agree |
| `IfSwapped.aum` | the G12.9 control: swapped arms, so the CPS bodies must differ |
| `IfOther.aum` | the G12.9 control: the same `choose` and a `main` that calls it with `4`, so the whole lowering differs |
| `IfChoose.rs` | the Rust side of that `if` fragment, for `run`: its MIR reads as `cmp_lt` and `if` |
| `IfChoose.aum` | the same `choose` in the `let` + `return (if … then … else …)` form, for the `coreir` differential |
| `IfExpr.rs` / `IfExpr.aum` | the expression-`if` pair for the `rust-cps` differential (typed parameters so the compiler accepts the reference) |
| `LetSum.rs` / `LetSum.aum` | the `let` pair for the `rust-cps` differential |
| `BranchSum.rs` | the G12.7 `if` fixture: a comparison and a bool switch, read as `cmp_gt` and `if` |
| `TuplePair.rs` | the G12.7 tuple-return fixture: `(i64, i64)` read as `tuple` |
| `TuplePair.aum` | the same pair in the `Tag200(y, x)` wire form, for the `coreir` differential |
| `TuplePairCps.aum` | the same pair as a compiler-valid union, for the `rust-cps` differential |
| `TupleWrong.rs` | the G12.7 control: a `(i64, bool)` return the reader refuses with the type shown |
| `BumpMut.rs` | the G12.7 `&mut i64` fixture: one `&mut i64` parameter read as the returned `(i64, i64)` pair |
| `BumpMut.aum` | the same returned pair in the `Tag200` wire form, for the `coreir` differential |
| `BumpMutCps.aum` | the same pair as a compiler-valid union, for the `rust-cps` differential |
| `MutWrong.rs` | the G12.7 control: a second `&mut` parameter the reader refuses as `parameter` |
| `LoopSum.rs` | the G12.7 control: a `while` body the MIR reader must refuse as a `loop` |
| `LoopFor.rs` / `LoopWhile.rs` | the M3 loop fixtures: a counted `for i in 0..=9` and a bounded `while` that must lower to the same finite-range fold |
| `LoopExclusive.rs` | the M3 exclusive-range fixture: `for i in 0..10`, ten iterations, the same fold as `to 9` |
| `LoopExclusiveVar.rs` | the M3 control: `for i in 0..n`, refused because a variable end cannot be folded |
| `LoopBound.rs` / `LoopBound.aum` | the M3 variable-bound pair: `for i in 0..=m` lowers and runs like the Austral `for i from 0 to m` with `m: Index` |
| `LoopIf.rs` / `LoopIf.aum` | the M3 loop-`if` pair: an `if` with no `else` inside a counted `for` lowers to the compiler's `if` statement (`else { skip }`) |
| `LoopIfElse.rs` / `LoopIfElse.aum` | the M3 loop-`if`/`else` pair: both arms inside a counted `for` lower to the compiler's `if`/`else` statement |
| `NestedLoop.rs` / `NestedLoop.aum` | the M3 nested-loop pair: a counted `for` inside another counted `for` lowers to the compiler's nested `while` |
| `SequentialLoop.rs` / `SequentialLoop.aum` | the M3 sequential-loop pair: two counted `for` loops one after the other lower to the compiler's two `while` loops |
| `NestedLoopIf.rs` / `NestedLoopIf.aum` | the M3 nested-loop-if pair: an `if` inside the inner loop of a nested counted `for` |
| `LoopInIf.rs` / `LoopInIf.aum` | the M3 loop-in-if pair: a counted `for` inside an `if` arm |
| `LoopBoolIf.rs` / `LoopBoolIf.aum` | the M3 loop-bool-if pair: a Bool `&&` condition in an `if`/`else` inside a counted loop |
| `LoopLet.rs` / `LoopLet.aum` | the M3 loop-let pair: a `let` local inside a counted loop |
| `LoopInElse.rs` / `LoopInElse.aum` | the M3 loop-in-else pair: a counted loop inside an `else` arm |
| `LoopTwoIf.rs` / `LoopTwoIf.aum` | the M3 loop-two-if pair: two `if` statements in sequence inside a counted loop |
| `LoopStart.rs` / `LoopStart.aum` | the M3 loop-start pair: a counted loop whose start is not zero |
| `LoopWhileIf.rs` / `LoopWhileIf.aum` | the M3 loop-while-if pair: an `if`/`else` inside a bounded `while` loop |
| `LoopIfLet.rs` / `LoopIfLet.aum` | the M3 loop-if-let pair: a `let` local inside an `if` arm inside a counted loop |
| `LoopIfLetArm.rs` / `LoopIfLetArm.aum` | the M3 loop-if-let-arm pair: a `let` local inside a one-armed `if` inside a counted loop |
| `LoopElseLet.rs` / `LoopElseLet.aum` | the M3 loop-else-let pair: a `let` local inside an `else` arm inside a counted loop |
| `LoopTwoLet.rs` / `LoopTwoLet.aum` | the M3 loop-two-let pair: a second `let` local that uses the first inside a counted loop |
| `LoopNestedIfLet.rs` / `LoopNestedIfLet.aum` | the M3 loop-nested-if-let pair: a `let` local inside an `if` nested in an `if` inside a counted loop |
| `LoopWhileIfLet.rs` / `LoopWhileIfLet.aum` | the M3 loop-while-if-let pair: a `let` local inside an `if` inside a bounded `while` loop |
| `LoopInIfLet.rs` / `LoopInIfLet.aum` | the M3 loop-in-if-let pair: a `let` local inside a counted `for` inside an `if` arm |
| `LoopInElseLet.rs` / `LoopInElseLet.aum` | the M3 loop-in-else-let pair: a `let` local inside a counted `for` inside an `else` arm |
| `LoopIfTwoLet.rs` / `LoopIfTwoLet.aum` | the M3 loop-if-two-let pair: two `let` locals inside an `if` arm inside a counted loop |
| `LoopIfElseTwoLet.rs` / `LoopIfElseTwoLet.aum` | the M3 loop-if-else-two-let pair: two `let` locals inside an `else` arm inside a counted loop |
| `LoopElseNestedIfLet.rs` / `LoopElseNestedIfLet.aum` | the M3 loop-else-nested-if-let pair: a `let` local inside an `if` nested in an `else` arm inside a counted loop |
| `LoopWhileLet.rs` / `LoopWhileLet.aum` | the M3 loop-while-let pair: a `let` local inside a bounded `while` loop body |
| `LoopWhileTwoLet.rs` / `LoopWhileTwoLet.aum` | the M3 loop-while-two-let pair: a second `let` local that uses the first inside a bounded `while` loop body |
| `LoopWhileElseLet.rs` / `LoopWhileElseLet.aum` | the M3 loop-while-else-let pair: a `let` local inside an `else` arm inside a bounded `while` loop |
| `LoopWhileElseNestedIfLet.rs` / `LoopWhileElseNestedIfLet.aum` | the M3 loop-while-else-nested-if-let pair: a `let` local inside an `if` nested in an `else` arm inside a bounded `while` loop |
| `LoopWhileElseTwoLet.rs` / `LoopWhileElseTwoLet.aum` | the M3 loop-while-else-two-let pair: two `let` locals inside an `else` arm inside a bounded `while` loop |
| `LoopWhileElseNestedIfTwoLet.rs` / `LoopWhileElseNestedIfTwoLet.aum` | the M3 loop-while-else-nested-if-two-let pair: two `let` locals inside an `if` nested in an `else` arm inside a bounded `while` loop |
| `LoopWhileIfElseNestedIf.rs` / `LoopWhileIfElseNestedIf.aum` | the M3 loop-while-if-else-nested-if pair: an `if`/`else` nested in the `if` arm of a bounded `while` loop |
| `LoopWhileTwoIf.rs` / `LoopWhileTwoIf.aum` | the M3 loop-while-two-if pair: two `if` statements in sequence inside a bounded `while` loop |
| `LoopWhileIfBothLet.rs` / `LoopWhileIfBothLet.aum` | the M3 loop-while-if-both-let pair: a `let` local in both arms of an `if`/`else` inside a bounded `while` loop |
| `LoopWhileElseNestedIf.rs` / `LoopWhileElseNestedIf.aum` | the M3 loop-while-else-nested-if pair: an `if`/`else` nested in the `else` arm of a bounded `while` loop |
| `LoopWhileBothArmsNestedIf.rs` / `LoopWhileBothArmsNestedIf.aum` | the M3 loop-while-both-arms-nested-if pair: an `if`/`else` nested in both arms of an `if`/`else` inside a bounded `while` loop |
| `LoopWhileBothArmsNestedIfLet.rs` / `LoopWhileBothArmsNestedIfLet.aum` | the M3 loop-while-both-arms-nested-if-let pair: a `let` local in each nested `if` arm of an `if`/`else` nested in both arms inside a bounded `while` loop |
| `LoopWhileIfNestedIfElseLet.rs` / `LoopWhileIfNestedIfElseLet.aum` | the M3 loop-while-if-nested-if-else-let pair: a `let` local in the `else` arm of an `if` nested in the `if` arm of a bounded `while` loop |
| `LoopWhileIfNestedIfLet.rs` / `LoopWhileIfNestedIfLet.aum` | the M3 loop-while-if-nested-if-let pair: a `let` local in the `if` arm of an `if` nested in the `if` arm of a bounded `while` loop |
| `LoopWhileNestedWhile.rs` / `LoopWhileNestedWhile.aum` | the M3 loop-while-nested-while pair: a bounded `while` loop nested inside another bounded `while` loop |
| `LoopWhileNestedWhileLet.rs` / `LoopWhileNestedWhileLet.aum` | the M3 loop-while-nested-while-let pair: a `let` local inside a bounded `while` loop nested inside another bounded `while` loop |
| `LoopWhileIfNestedWhile.rs` / `LoopWhileIfNestedWhile.aum` | the M3 loop-while-if-nested-while pair: a bounded `while` loop nested inside the `if` arm of a bounded `while` loop |
| `LoopWhileElseNestedWhile.rs` / `LoopWhileElseNestedWhile.aum` | the M3 loop-while-else-nested-while pair: a bounded `while` loop nested inside the `else` arm of a bounded `while` loop |
| `LoopWhileBothArmsNestedWhile.rs` / `LoopWhileBothArmsNestedWhile.aum` | the M3 loop-while-both-arms-nested-while pair: a bounded `while` loop nested in both arms of an `if`/`else` inside a bounded `while` loop |
| `LoopWhileIfNestedWhileLet.rs` / `LoopWhileIfNestedWhileLet.aum` | the M3 loop-while-if-nested-while-let pair: a `let` local inside a bounded `while` loop nested inside the `if` arm of a bounded `while` loop |
| `LoopWhileElseNestedWhileLet.rs` / `LoopWhileElseNestedWhileLet.aum` | the M3 loop-while-else-nested-while-let pair: a `let` local inside a bounded `while` loop nested inside the `else` arm of a bounded `while` loop |
| `LoopWhileNestedWhileTwoLet.rs` / `LoopWhileNestedWhileTwoLet.aum` | the M3 loop-while-nested-while-two-let pair: two `let` locals inside a bounded `while` loop nested inside another bounded `while` loop |
| `LoopWhileBothArmsNestedWhileLet.rs` / `LoopWhileBothArmsNestedWhileLet.aum` | the M3 loop-while-both-arms-nested-while-let pair: a `let` local inside a bounded `while` loop nested in both arms of an `if`/`else` inside a bounded `while` loop |
| `LoopWhileNestedWhileNestedWhile.rs` / `LoopWhileNestedWhileNestedWhile.aum` | the M3 loop-while-nested-while-nested-while pair: a bounded `while` loop nested inside a bounded `while` loop nested inside a bounded `while` loop |
| `LoopWhileNestedWhileNestedWhileLet.rs` / `LoopWhileNestedWhileNestedWhileLet.aum` | the M3 loop-while-nested-while-nested-while-let pair: a `let` local inside the innermost of three nested bounded `while` loops |
| `BoolPick.rs` / `BoolPick.aum` | the `Bool` pair: a `bool`/`Bool` parameter and return for the MIR reader, `run`, the behavioural gate (`true`/`false` input tokens) and the `rust-cps` statement-`if` differential |
| `BoolLit.rs` | the G12.7 bool-literal fixture: `const true` / `const false` on a bool place read as `bool_const` |
| `BoolAnd.rs` / `BoolOr.rs` / `BoolNot.rs` / `BoolMixed.rs` | the Bool-operator fixtures: `&&`, `||`, `!` and a nested expression for the `rust-cps` differential against `BoolOps.aum` (and the behavioural gate for `mixed`) |
| `BoolOps.aum` | the Austral `and`/`or`/`not` reference for the Bool-operator `rust-cps` and behavioural rows |
| `LoopSum.aum` | the Austral `for` reference for the M3 `rust-cps` and behavioural rows |
| `BoolParam.rs` | the G12.7 `bool`-parameter check: the reader counts it as a bool parameter instead of dropping it |
| `U8Param.rs` | the G12.7 control: a `u8` parameter the MIR reader must refuse as `parameter` |
| `OverflowMul.rs` / `OverflowMul.aum` | the G12.5 trap pair: a `u64` product that does not fit |

`AddPair.rs` has a Rust→CoreIR lowering in `../unfer/logos` (`rust_front`, M2 of
§12) and a Rust→CPS lowering built from it (`logos rust-cps`). On this side a
MIR reader (`scripts/llm-translate mir`) names the ops of a Rust body
(arithmetic, the `if` shape, the tuple return) and refuses any other construct,
so the Rust file is read rather than quoted; `coreir` and `rust-cps` (below)
lower it through logos and compare it with the Austral reference and with the
compiler's own CPS lowering. `AddPair.aum` stays the human-authored ground
truth the gates compare against.

## The gates

0. **The Rust read** — `scripts/llm-translate mir` reads the reference
   function out of `rustc -Zunpretty=mir` before anything is compared. A body
   outside the fragment (a loop, a call, a non-`i64` parameter) stops the run
   as a gap, and so does a missing `rustc`. Without this stage a loop could be
   "verified" against a straight-line Austral reference, because the Rust file
   would be prompt text only.
1. **Static gate** — `austral compile --pkg-totality=true`. Types, linearity
   and the fold-only totality rules. A candidate with an unused parameter never
   reaches the comparison.
2. **Closed-value gate** — `dnx-verify austral-check --reference-file … `
   reduces both modules' `main` and compares canonical nets.
3. **Body gate** — the net layer's `dnx-verify austral-hash --expr '<body>'`
   for each side; the two digests must match. The body is the function itself
   with its parameters unknown, so this gate compares the program and not one
   of its values. An `if` or loop body is not that shape: the net layer refuses it, so
   the run compares the two modules' CPS lowering instead (G12.9, below), and
   the record names which gate decided in `body_gate`. A loop reference also
takes the CPS gate to bypass the MIR read, and its Rust side is compared with
`rust-cps` as the reference gate (rows 58–60).

The third gate is not redundant. A body of `((x - y) + 8)` returns the
reference's 7 on `main`'s fixed call and passes the second gate; only the third
gate sees that the nets differ. `stub-generator cheat` is that body, and
selftest row 4 pins it.

4. **Behavioural gate** (step 5 of §12.3, G12.8) — with `--inputs`, both
   functions are compiled and run on the same bounded input set. The Rust side
   is an `include!` driver built with `-C overflow-checks=on -C panic=abort`;
   the Austral side is a driver module that imports the function and prints
   each call with `printLn`. The output channel is stdout through `printLn`:
   the compiler refuses an `Int64` entrypoint, but an `ExitCode` entrypoint
   can print a computed `Int64`. The two output lists must match; if both
   sides stop on the input set (a trap), step 5 counts that as equal. The gate
   covers `i64`/`Int64`, `i64`/`Index` and `bool`/`Bool` parameters and an
   `Int64` or `Bool` return (an `Index` argument must be non-negative; a `Bool`
   argument is `true` or `false`); anything else is a gap. Without `--inputs` the record reads `not covered`, never a pass.

## What the compared fragment is

The net translator (`../unfer/logos`) accepts `let` / `return` / `clone` /
`destroy` bodies with `Int64` / `Float64` / `Bool` values — no loop, no `for`,
and no recursive call; an `if` is compared at the CPS lowering (below). `scripts/llm-translate` therefore enforces a
narrower shape of its own: the function body is `let NAME: TYPE := <expr>;`
lines and then exactly one `return <expr>;`, one statement per line. It is
returned as one statement list, which is what the body gate hashes, and
`let s: Int64 := x + y; return s;` reads as the same net as `x + y`. Any other
statement — a mutation (`x = y;`), a second `return`, an `if` — is refused with
exit 2 (outside the fragment), not half-parsed, because a half-parsed comparison
could call two different programs equal. That is the net path's shape only: a
body that is exactly one `if` is not refused, it is compared at the CPS
lowering instead.

Two limits measured on 2026-12-14 with the `../dnx` build of that day:

- the closed-value gate is a value check, not a translation check: any body
  that yields 7 in `main` is `equivalent` there;
- the open-body gate is strict about nets, so `(y + x)` is reported *different*
  from `(x + y)` although both are the same function. A gate may be stricter
  than semantics; it must not be weaker, and it must say which it is.

Mixing operators in one expression without parentheses (`x - y + 8`) is a parse
error in this compiler; `((x - y) + 8)` is accepted. The stub writes the
parenthesised form for that reason.

A third limit is worth knowing because it shapes the fixtures: the net
translator refuses a module whose first line is a comment (`expected `let`,
`clone`, `destroy`, or `return` statement at byte 0`), so the fixtures carry no
header comments. The explanation lives here instead.

## Two frontends, one verdict

This tree compiles Austral twice: `lib/Compiler.ml` turns a module into CPS IR
(the cell the engine runs), and `../unfer/logos` turns it into a net (what the
gates compare). A module one accepts and the other rejects is a soundness risk,
so `scripts/llm-translate frontends FILE...` runs both over the same file:

```sh
./scripts/llm-translate frontends examples/rust-translate/AddPair.aum
# [pass] …: both frontends accept it
./scripts/llm-translate frontends examples/rust-translate/LoopSum.aum
# [FAIL] …: the compiler accepts it, the net translator refuses it: …
```

Exit 0 means no file was accepted by exactly one, 1 means a file was, 2 means a
frontend is absent. A file both refuse prints a `[gap]` line and does not change
the exit status: the frontends agree, but nothing was compared. Selftest rows 9 and 10 pin both
halves, and `LoopSum.aum` is the control: it must stay a disagreement. The live
`../unfer` translator now reads a statement `if` (measured 2026-12-19, when
`IfBranch.aum` started passing), so the control is the loop.

## The Rust side, read from MIR (G12.7)

A stable `rustc` prints MIR only with `RUSTC_BOOTSTRAP=1` set; the flake's
1.99.1 prints it that way. `scripts/llm-translate mir --rust FILE [--function NAME]`
reads the function out of that dump and decides whether its body is inside the
compared fragment:

```sh
./scripts/llm-translate mir --rust examples/rust-translate/AddPair.rs --function add_pair
# [pass] …AddPair.rs: add_pair is in the fragment: add (2 i64 parameter(s), i64 return)
./scripts/llm-translate mir --rust examples/rust-translate/BranchSum.rs --function branch_sum
# [pass] …BranchSum.rs: branch_sum is in the fragment: sub, cmp_gt, if (2 i64 parameter(s), i64 return)
./scripts/llm-translate mir --rust examples/rust-translate/LoopSum.rs --function loop_sum
# [FAIL] …LoopSum.rs: loop_sum is outside the compared fragment: loop
#        loop      goto -> bb1;
```

`x + y` lowers to `AddWithOverflow` plus its `assert`, and that pair is reported
as one `add`; `sub` and `mul` are the same shape. A comparison followed by
`switchInt(move _3)` on a `bool` temporary is M2's `if` shape, and it reads as
one comparison name and one `if`. A `while` body has the same comparison and the
same switch, so only a back edge (`goto -> bb1` from a later block) separates a
loop from an `if`; the reader refuses that as `loop`, and a `switchInt` on a
value that is not a `bool` as `match`. Every parameter must be `i64` or `bool`;
a header with any other parameter type is refused as `parameter`, because
counting only `: i64` in the header dropped the other parameters and still
reported the body as inside the fragment. Everything else is a finding: the reader
is a whitelist, so a construct it does not know is refused with its line, never
admitted. Exit 0 means in the fragment, 1 means outside it, 2 means nothing was
measured (no `rustc`, the file does not compile, or the function is not in it).
This names the MIR ops in the CPS vocabulary; it does not lower them to CoreIR
or CPS, and it does not compare nets. Selftest rows 13-16 pin the `add`, the
`if`, the loop and the parameter rule; row 18 pins the read running first in
`run` itself; rows 25 and 26 pin M2's tuple return — `(i64, i64)` read as one
`tuple`, and `(i64, bool)` refused with its type named. Rows 36 and 37 pin
M2's `&mut i64` parameter: `BumpMut.rs`'s one `&mut i64` parameter reads as the
returned `(i64, i64)` pair, with `*x` and `*x = EXPR;` accepted, and
`MutWrong.rs`'s second `&mut` parameter is refused as `parameter`. A Bool
literal on a bool place (`_0 = const true` / `const false`) reads as one
`bool_const`; `BoolLit.rs` pins it (row 74). The Rust→CoreIR
lowering in `../unfer/logos` implements the same convention: `*x` reads,
`*x = EXPR;` rebinds at the top level of the body, the returned pair is
`(new x, Rust result)`, and a write inside an `if` arm is refused.

## The Rust lowering (`coreir`)

Naming the ops from MIR is not lowering them. The Rust→CoreIR front end lives
in `../unfer/logos` (`rust_front`), and `scripts/llm-translate coreir` runs it
through `logos iso-rust`: the Rust source is lowered, the Austral reference is
parsed by logos' straight-line Austral parser, and the two normal forms are
compared by UNF hash plus the isomorphism witness:

```sh
./scripts/llm-translate coreir \
  --rust examples/rust-translate/AddPair.rs \
  --austral examples/rust-translate/AddPair.aum \
  --function add_pair
# [pass] …AddPair.rs: add_pair lowers to the same normal form as in …AddPair.aum: (Add64 x y) (unf a2c99368…)
```

`IfChoose.aum` is the same `choose` written `let one: Int64 := 1; let two: Int64
:= 2; return (if n < 2 then one else two);`, which both the compiler and the
logos parser accept, so the `if` fragment has a differential too (row 28). The
symbolic lowering is `(ite (Lt64 n 2) 1 2)`. The tuple return has one too
(row 38): `TuplePair.aum` writes the returned pair as the constructor
`Tag200(y, x)`, the wire form the emitter uses for `Con(TUPLE_TAG, …)`, and
both sides read `Tag200(y, x)`; a swapped pair is refused (row 40). The
`&mut i64` pair is row 39: `BumpMut.aum` reads `(Add64 x y)` into `nx`, uses
the clone chain the linear checker needs to consume it twice, and returns
`Tag200(a, b)`, which matches the Rust lowering's `(new x, Rust result)` pair.
The binary is found through
`UNFER_LOGOS_BIN`, else `../unfer/target/{release,debug}/logos`; without it the
rows are `[gap]`, and the subcommand exits 2. A changed operator is refused
with both normal forms shown (row 29). This compares the Rust front end with
the Austral one; the differential against the compiler's CPS lowering is
`rust-cps` (below).

`run` uses the same comparison as its stage 0c, before the generator is called.
An agreeing pair is recorded in `reference_gate` as `equivalent`; a pair that
lowers to different normal forms stops the run with exit 1 before any candidate
is written (row 31); and a host without the logos binary or a reference the
logos parser cannot read records `not covered` (rows 32 and 23), the same way
`behavioural_gate` records what the loop cannot compare.

## The Rust→CPS lowering (`rust-cps`)

`logos rust-cps FILE.rs --entry NAME` composes the Rust→CoreIR lowering with a
CoreIR→CPS lowering and prints the body in the compiler's own CPS text shape.
`scripts/llm-translate rust-cps --rust … --austral … --function …` compares
that body with the compiler's `CPS_DEBUG` body for the Austral reference:

```sh
./scripts/llm-translate rust-cps \
  --rust examples/rust-translate/BumpMut.rs \
  --austral examples/rust-translate/BumpMutCps.aum \
  --function bump
# [pass] …BumpMut.rs: bump lowers to the same CPS body as …BumpMutCps.aum: let v1 = 0; v1 = (x + y); return __union_new(24, 0, v1, v1)
```

The conventions are the compiler's, measured on its `CPS_DEBUG` output: a
local is declared zeroed and assigned (`let s = 0; s = (x + y);`), an expression
`if` is `__if_expr(cond, yes, no)`, a statement `if` whose two arms each
`return` is the compiler's `if` statement
(`let v1 = flag; skip; if v1 { return (x > 0) } else { return (y < 0) }`), the
returned pair is `__union_new(24, 0, a, b)` (two fields, first case), and
linearity's `Clone`/`Drop` nodes are erased because CPS variables are not
linear. The two bodies are compared literally after renaming the locals bound
by `let`, since the Rust lowering picks its own names (`__x__1` for the `&mut`
pair) while the compiler prints the Austral source's names; parameters must
match by name. Rows 41–45 pin the straight-line body, expression-if, `let`,
tuple return and `&mut i64` pair, row 46 changes `x + y` to `x - y` in the
reference and expects the refusal with both bodies shown, and row 75 pins the
statement `if` shape on `BoolPick.rs`/`BoolPick.aum`. A `rust-cps` comparison
needs both `logos` and `austral`; a missing either is exit 2, `[gap]`. With
`../unfer` main on 2026-12-16, rows 75–79, 82–86, 94–95, 97–98, 100–101, 106–107, 109–110, 115–116, 118–119, 121–122, 124–125, 130–131, 133–134, 136–137, 139–140, 142–143, 145–146, 148–149, 157–158, 160–161, 163–164, 166–167, 169–170, 172–173, 175–176, 178–179, 181–182, 184–185 and 187–188 report `[gap]`: logos
`rust-cps` lowers a statement `if` to `__if_expr` and refuses `if`, `&&`, `||`
and `!` in the Rust fragment.

M3 adds the finite-range loop (rows 51–53, 58–62 and 64–68): a counted Rust
`for i in 0..=9 { … }` and a bounded Rust `while` (a `let mut` counter, guard
`i <= 9`, body ending `i = i + 1;`) both lower to the same CPS body the
compiler emits for the Austral `for i from 0 to 9` in `LoopSum.aum` — the two
bound temporaries, the loop variable, `while (i <= end)` with the increment
appended, and a temporary per assignment. Row 53 changes the loop body in the
reference and requires the refusal with both bodies shown. The exclusive
range `0..10` folds to the same bound `9` (row 61), and a variable exclusive
end (`0..n`) is refused, not read as inclusive (row 62); row 63 checks the
exclusive range on the behavioural inputs. A variable inclusive bound is
compared with the Austral `Index` reference (row 64), and the behavioural gate
now takes `i64`/`Index` parameters too (row 65): `Index` arguments must be
non-negative, and row 66 pins the refusal of a negative one by parameter name.
Row 67 runs that `Index`-bound reference through `run` and checks that the
prompt names the reference's own signature and loop header; row 68 adds
`--inputs` to that run so the behavioural gate runs too. Rows 69–70 add the
behavioural gate's `Bool` parameter and `Bool` return: `true`/`false` input
tokens and outputs, with a non-boolean token refused by parameter name. The
MIR reader now counts `bool` parameters and a `bool` return too (row 16, a
counted bool parameter; row 71, `BoolPick.rs` reading as `cmp_lt, cmp_gt, if`),
and a `u8` parameter is the refusal control (row 72). Row 73 runs `BoolPick`
through `run`: the MIR gate reads it in the fragment, the CPS gate verifies it,
and the logos reference gate is `equivalent` (`rust_front` now lowers `bool`
parameters and return, and the Austral parser reads the statement `if`).
Row 74 admits a Bool literal on a bool place in the MIR reader
(`BoolLit.rs` reads as `cmp_gte, if, bool_const`), naming `const true` and
`const false` instead of refusing them as an unknown operation. Row 75 lowers
`BoolPick.rs`'s statement `if` to the compiler's `if` statement in CPS
(`let v1 = flag; skip; if v1 { return (x > 0) } else { return (y < 0) }`), not
`__if_expr`. Rows 76–79 extend the loop fragment with an `if` inside a counted
loop body: an `if` (no `else`) lowers to `let v5 = (v4 > 5); skip; if v5 { … } else { skip }`
(row 76), an `if`/`else` lowers to both arms (row 77), a changed comparison in
the reference is reported different with both bodies shown (row 78), and an
`else if` inside a loop body is refused by name (row 79). Rows 80–81 run both
pairs through the behavioural gate (`0;4` gives `0, 16` for `LoopIf` and `6,
22` for `LoopIfElse`). Rows 82–86 add the Bool operators: Rust `&&` lowers to
`return (a && b)` (row 82), `||` to `return (a || b)` (row 83), `!` to
`return !a` (row 84), and a nested expression follows the compiler's precedence
(`return ((!a || b) && !c)`, row 85); a changed operator in the reference is
reported different with both bodies shown (row 86). Row 87 runs the nested
expression through the behavioural gate on four `Bool` inputs. Rows 88–89 add a
counted `for` nested inside another counted `for`: the lowering agrees with the
compiler's nested `while` (row 88), and a changed inner bound in the reference
is reported different with both bodies shown (row 89). Row 90 runs the nested
loop through the behavioural gate on `0;4` (`0, 120`). Rows 91–92 add two
counted `for` loops in sequence: the lowering agrees with the compiler's two
`while` loops (row 91), and a changed bound in the second loop is reported
different with both bodies shown (row 92). Row 93 runs the sequence through
the behavioural gate on `0;4` (`5, 17`). Rows 94–95 add an `if` inside the inner
loop of a nested counted `for`: the lowering agrees (row 94), and a changed
condition (`n > 1`) is reported different with both bodies shown (row 95). Row
96 runs it through the behavioural gate on `0;4` (`0, 24`). Rows 97–98 add a
counted loop inside an `if` arm: the lowering agrees (row 97), and a changed
bound (`to 3`) is reported different with both bodies shown (row 98). Row 99
runs it through the behavioural gate on `0;4` (`0, 12`). Rows 100–101 add a Bool
`&&` condition in an `if`/`else` inside a counted loop: the lowering agrees (row
100), and a changed condition (`n < 5`) is reported different with both bodies
shown (row 101). Row 102 runs it through the behavioural gate on `0;4;20` (`3,
12, 3`). Rows 103–104 add a `let` local inside a counted loop: the lowering
agrees (row 103), and a changed bound (`to 3`) is reported different with both
bodies shown (row 104). Row 105 runs it through the behavioural gate on `0;4`
(`3, 15`). Rows 106–107 add a counted loop inside an `else` arm: the lowering
agrees (row 106), and a changed bound (`to 3`) is reported different with both
bodies shown (row 107). Row 108 runs it through the behavioural gate on `-2;4`
(`-6, 1`). Rows 109–110 add two `if` statements in sequence inside a counted
loop: the lowering agrees (row 109), and a changed condition (`n > 2`) is
reported different with both bodies shown (row 110). Row 111 runs it through
the behavioural gate on `0;1;4` (`0, 3, 15`). Rows 112–113 add a counted loop
whose start is not zero: the lowering agrees (row 112), and a changed start
(`from 2`) is reported different with both bodies shown (row 113). Row 114 runs
it through the behavioural gate on `0;4` (`0, 12`). Rows 115–116 add an
`if`/`else` inside a bounded `while` loop: the lowering agrees (row 115), and
a changed condition (`i > 4`) is reported different with both bodies shown
(row 116). Row 117 runs it through the behavioural gate on `0;4` (`6, 14`).
Rows 118–119 add a `let` local inside an `if` arm inside a counted loop: the
lowering agrees (row 118), and a changed condition (`i > 2`) is reported
different with both bodies shown (row 119). Row 120 runs it through the
behavioural gate on `0;4` (`4, 12`). Rows 121–122 add a `let` local inside a
one-armed `if` inside a counted loop: the lowering agrees (row 121), and a
changed condition (`i > 2`) is reported different with both bodies shown
(row 122). Row 123 runs it through the behavioural gate on `0;4` (`2, 10`).
Rows 124–125 add a `let` local inside an `else` arm inside a counted loop: the
lowering agrees (row 124), and a changed condition (`i > 2`) is reported
different with both bodies shown (row 125). Row 126 runs it through the
behavioural gate on `0;4` (`2, 18`).
Rows 127–128 add a second `let` local that uses the first inside a counted
loop: the lowering agrees (row 127), and a changed bound (`0 to 2`) is reported
different with both bodies shown (row 128). Row 129 runs it through the
behavioural gate on `0;4` (`4, 36`).
Rows 130–131 add a `let` local inside an `if` nested in an `if` inside a
counted loop: the lowering agrees (row 130), and a changed inner condition
(`n > 2`) is reported different with both bodies shown (row 131). Row 132 runs
it through the behavioural gate on `0;4` (`0, 10`).
Rows 133–134 add a `let` local inside an `if` inside a bounded `while` loop:
the lowering agrees (row 133), and a changed condition (`i > 3`) is reported
different with both bodies shown (row 134). Row 135 runs it through the
behavioural gate on `0;4` (`6, 18`).
Rows 136–137 add a `let` local inside a counted `for` inside an `if` arm:
the lowering agrees (row 136), and a changed condition (`n > 1`) is reported
different with both bodies shown (row 137). Row 138 runs it through the
behavioural gate on `0;4` (`0, 15`).
Rows 139–140 add a `let` local inside a counted `for` inside an `else` arm:
the lowering agrees (row 139), and a changed bound (`0 to 1`) is reported
different with both bodies shown (row 140). Row 141 runs it through the
behavioural gate on `0;-1` (`3, 0`).
Rows 142–143 add two `let` locals inside an `if` arm inside a counted loop:
the lowering agrees (row 142), and a changed condition (`i > 2`) is reported
different with both bodies shown (row 143). Row 144 runs it through the
behavioural gate on `0;4` (`2, 26`).
Rows 145–146 add two `let` locals inside an `else` arm inside a counted loop:
the lowering agrees (row 145), and a changed condition (`i > 2`) is reported
different with both bodies shown (row 146). Row 147 runs it through the
behavioural gate on `0;4` (`2, 26`).
Rows 148–149 add a `let` local inside an `if` nested in an `else` arm inside a
counted loop: the lowering agrees (row 148), and a changed inner condition
(`n > 2`) is reported different with both bodies shown (row 149). Row 150 runs
it through the behavioural gate on `0;4` (`2, 18`).
Rows 151–152 add a `let` local inside a bounded `while` loop body: the lowering
agrees (row 151), and a changed bound (`to 4`) is reported different with both
bodies shown (row 152). Row 153 runs it through the behavioural gate on `0;4`
(`6, 30`).
Rows 154–155 add a second `let` local that uses the first inside a bounded
`while` loop body: the lowering agrees (row 154), and a changed bound (`to 4`) is
reported different with both bodies shown (row 155). Row 156 runs it through
the behavioural gate on `0;4` (`6, 54`).
Rows 157–158 add a `let` local inside an `else` arm inside a bounded `while`
loop: the lowering agrees (row 157), and a changed condition (`i > 3`) is
reported different with both bodies shown (row 158). Row 159 runs it through
the behavioural gate on `0;4` (`3, 27`).
Rows 160–161 add a `let` local inside an `if` nested in an `else` arm inside a
bounded `while` loop: the lowering agrees (row 160), and a changed inner
condition (`n > 2`) is reported different with both bodies shown (row 161).
Row 162 runs it through the behavioural gate on `0;4` (`2, 26`).
Rows 163–164 add two `let` locals inside an `else` arm inside a bounded `while`
loop: the lowering agrees (row 163), and a changed condition (`i > 3`) is
reported different with both bodies shown (row 164). Row 165 runs it through
the behavioural gate on `0;4` (`3, 39`).
Rows 166–167 add two `let` locals inside an `if` nested in an `else` arm inside
a bounded `while` loop: the lowering agrees (row 166), and a changed condition
(`n > 2`) is reported different with both bodies shown (row 167). Row 168 runs
it through the behavioural gate on `0;4` (`2, 34`).
Rows 169–170 add an `if`/`else` nested in the `if` arm of a bounded `while`
loop: the lowering agrees (row 169), and a changed condition (`n > 2`) is
reported different with both bodies shown (row 170). Row 171 runs it through
the behavioural gate on `0;4` (`2, 26`).
Rows 172–173 add two `if` statements in sequence in a bounded `while` loop:
the lowering agrees (row 172), and a changed condition (`i < 3`) is reported
different with both bodies shown (row 173). Row 174 runs it through the
behavioural gate on `0;4` (`4, 16`).
Rows 175–176 add a `let` local in both arms of an `if`/`else` inside a bounded
`while` loop: the lowering agrees (row 175), and a changed condition (`i > 2`)
is reported different with both bodies shown (row 176). Row 177 runs it through
the behavioural gate on `0;4` (`10, 34`).
Rows 178–179 add an `if`/`else` nested in the `else` arm of a bounded `while`
loop: the lowering agrees (row 178), and a changed condition (`i > 2`) is
reported different with both bodies shown (row 179). Row 180 runs it through
the behavioural gate on `0;4` (`4, 16`).
Rows 181–182 add an `if`/`else` nested in both arms of an `if`/`else` inside a
bounded `while` loop: the lowering agrees (row 181), and a changed condition
(`i > 2`) is reported different with both bodies shown (row 182). Row 183 runs
it through the behavioural gate on `0;4` (`14, 16`).
Rows 184–185 add a `let` local in each nested `if` arm of an `if`/`else` nested
in both arms inside a bounded `while` loop: the lowering agrees (row 184), and
a changed condition (`i > 2`) is reported different with both bodies shown
(row 185). Row 186 runs it through the behavioural gate on `0;4` (`14, 34`).
Rows 187–188 add a `let` local in the `else` arm of an `if` nested in the `if`
arm of a bounded `while` loop: the lowering agrees (row 187), and a changed
condition (`i > 2`) is reported different with both bodies shown (row 188).
Row 189 runs it through the behavioural gate on `0;4` (`8, 12`).
The CoreIR
lowering is not widened: `coreir` still refuses a loop and names the keyword
(row 57). For `run`, a loop reference takes the CPS gate with the MIR gate
recorded as not covered and the Rust side read by `rust-cps` as the reference
gate; row 58 pins the verified run, row 59 a changed loop body refused, and
row 60 a disagreeing loop reference pair refused before generation.

## The CPS pair (G12.9)

The net layer refuses an `if` body (row 10), so the CPS lowering is the only
layer that sees it. `scripts/llm-translate cps` lowers both modules with
`--use-cps-jit --emit-cps-only`, reads each function's body from the compiler's
`CPS_DEBUG` text, and requires the two bodies to be equal — and the two whole
lowerings too:

```sh
./scripts/llm-translate cps \
  --reference examples/rust-translate/IfSame.aum \
  --candidate examples/rust-translate/IfRenamed.aum \
  --function choose
# [pass] …IfRenamed.aum: choose lowers to the same CPS body as in …IfSame.aum, and both modules lower identically
#        let _t132 = (n < 2); skip; if _t132 { return 1 } else { return 2 }
```

The whole-lowering half was measured on the gate as first written: a candidate
whose `choose` was identical and whose `main` called it with `4` instead of `3`
had the same body and passed a body-only check. `IfOther.aum` is that fixture
and row 22 requires it to fail, naming the line that differs outside the
compared function. `IfRenamed.aum` is `IfSame.aum` under another module name,
so the module name is not part of the comparison.

The text is comparable across modules: the module name does not enter it, and
temporary names are unchanged by a rename. The check is
structural equality, so an equivalent `if` written another way reads as
different — `IfSwapped.aum` is that case, and row 21 requires it to fail. Exit
0 means equal, 1 means different (body, or the rest of the module), 2 means a
module did not lower or has no such function.

`run` uses the same comparison, so an `if` candidate is compared and not
refused. When the reference body contains an `if`, the run selects the CPS
gate, the closed-value gate is recorded as `not-covered`, and the net oracle is
not needed at all — a host without `dnx-verify` still gets a verdict. Row 23
makes that run with an absent oracle named; row 24 is its control, the
candidate `IfOther.aum` refused through `run` because the whole lowering
differs.

That routing covers both `if` forms. `IfChoose.aum` writes the `if` inside the
`return`, so it passed the `let`/`return` shape and the net oracle then refused
the `if` inside the return (`expected )` at byte 59) — the run stopped as a gap
there. The `if` test now comes first, so `IfChoose.aum` goes to the CPS gate
and the reference pair agrees through logos (`reference_gate` says
`equivalent`); row 34 pins that run, and row 35 pins the swapped-arms control
refused by the CPS gate.

## The trap pair (G12.5)

A product that does not fit is not a value, so both sides must stop the
process. `scripts/llm-translate trap --rust … --austral …` builds and runs each
side out of process and asserts what a process can assert:

```sh
./scripts/llm-translate trap \
  --rust examples/rust-translate/OverflowMul.rs \
  --austral examples/rust-translate/OverflowMul.aum
# [pass] …OverflowMul.rs: aborted (SIGABRT, status 134) with the message
# [pass] …OverflowMul.aum: stopped the process (status 255) with the message
```

The Rust side is built with `-C panic=abort`, so its failure is a signal and
not a returned error. The Austral side is built with `--target-type=exe`; it
prints `Overflow in trappingMultiply (Nat64)` and stops with status 255. Both
fixtures print an `unreachable` marker when the product fits, and the gate
requires that marker's absence: a fixture without it is refused (exit 2),
because a return and a trap would then look the same. Exit 1 means a side
returned. The JIT's uncatchable abort is a different measurement, pinned by the
re-exec tests in `safestos/cranelift/tests/cps_tests.rs`; this gate covers the
two executables and needs `rustc` and `austral`.

## Commands

```sh
# the whole selftest: two hundred and twenty-seven rows over the fixtures, no model involved
./scripts/llm-translate selftest

# one run against a real generator: the command reads the prompt on stdin and
# writes the candidate module on stdout
./scripts/llm-translate run \
  --rust examples/rust-translate/AddPair.rs \
  --reference examples/rust-translate/AddPair.aum \
  --candidate /tmp/candidate.aum \
  --generator 'my-model-cli --temperature 0' \
  --record /tmp/run.json

# compare both sides on an explicit bounded input set
./scripts/llm-translate behaviour \
  --rust examples/rust-translate/AddPair.rs \
  --austral examples/rust-translate/AddPair.aum \
  --function add_pair --inputs "0 0;1 2;3 4"

# extract the compared body from a module
./scripts/llm-translate body examples/rust-translate/AddPair.aum add_pair
```

Exit 0 means verified, 1 means refused (with the gate that refused it in the
record), 2 means the run could not be made — no generator, no `dnx-verify`, no
`austral`, no `rustc` for the Rust read, or a body outside the fragment. The
`[gap]` lines are not passes.

## Node-level counterexamples (M4)

When `dnx-verify` reports `different`, it also prints the first differing nodes
in the canonical walk: position, slot path and both labels. With `--json` the
same list is under `counterexample`. `run` puts that text in the next prompt,
so a repair attempt sees which node changed, not only that the digests differ.
The body gate uses `austral-check --reference-expr/--austral-expr` for the same
diff over the two bodies. Selftest rows 226-227 pin both paths; an oracle that
predates M4 reports those rows as `[gap]`, never as a pass.

`--record` writes the bounds with the verdict: `attempts`, `max_retries`,
`inputs`, `step_bound`, and `behavioural_gate`. Without `--inputs` that last
field reads `not covered — no --inputs given`, because no sample set was named;
with `--inputs` it reads `agreed on inputs: ...` and `inputs` holds the set.
The output channel is Pervasive `printLn` to stdout (G12.8): selftest rows 47–50
pin an agreeing input set, a differing one, both sides stopping, and the record
fields through `run`. Rows 54–56 do the same for M3's loops: the Rust `for`
and the bounded `while` agree with the Austral `for` on `0;1;4;-3`, and a
reference one iteration short is refused with `input 1: rust 10, austral 9`.
Rows 58–60 cover the loop pair through `run`: verified at the CPS lowering
with the MIR gate not covered, a changed loop body refused, and a disagreeing
loop reference pair refused before generation.
The trap pair also compares a stop and a message, not a value.
