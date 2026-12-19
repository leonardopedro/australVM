# Egison-style matching for australVM

This is the v1, deliberately narrow slice of `PLAN_egison.md`: a
build-time rule generator plus generated, monomorphic Austral modules for the
finite depth-first and breadth-first subset. It is a library, not a language extension — every
rule is ordinary Austral source that a caller imports.

## Provenance (E0)

The reference pins are recorded rather than executed here:

- **mini-egison 1.0.0**, `egison/egison-haskell` at
  `d72c4eeb39bda8fe19d81e90fb31871fc48a3582`, is the external user-matcher
  reference (`sample/unordered-pair.hs`). The unordered-pair rule ports its
  two orientations and child-matcher filtering.
- **Egison 5.1.0**, `egison/egison` at
  `92798dd0503693291a4ab34fd08898a25165ffa9`, supplies matcher definitions,
  expected results and negative fixtures. Its `Multiset Eql` fixture and
  `unconsWith` rule motivate the multiset/list distinction: list `cons` has
  one split, multiset `cons` has one per occurrence. v1 specializes the two
  matchers as separate types, as E0 requires.
- **GHC comes from the flake** (`nix build .#egison-comparator`,
  sweet-egison 0.1.2.1 on GHC 9.10.3, `-O2`); it is not on the host PATH. A
  host without that binary reports the oracle as a gap, never a pass (see
  `scripts/egison-conformance` for what is measured without it).

## Layout

```
Core.aui/.aum              Target, Pair, Verdict, FilterMode, FoldMode, PredicateMode, SearchStrategy
Producer.aui/.aum          resumable input source over a Target
rules/rules.egison         the declarative rule set
rules/<Rule>.aui/.aum      generated; do not edit
../../scripts/egison-gen   parser / classifier / emitter, with --check
```

Generate or verify with:

```sh
python3 scripts/egison-gen          # rewrite the generated modules
python3 scripts/egison-gen --check  # fail if they would change
```

A rule names one of the v1 templates (`adjacent_pair`, `list_pairs`,
`multiset_pairs`, `unordered_pair`, `set_pairs`, `stream_adjacent`,
`user_matcher`). A stream
rule also declares the series stride its value pattern assumes (`stride:`), so
`twin_prime` (adjacent, `stride` = offset) and `sexy_prime` (three cells apart,
`stride: 2` for offset 6) share one template. A pattern outside that vocabulary
is a build-time refusal. Two E2 negative fixtures are pinned this way: a
scalar pattern under the multiset matcher (the plan's
`06-target-type-mismatch.egi`) and a bound integer used as a value pattern
for the whole list tail (`31-nonlinear-target-type.egi`). The generator's
`--selftest` flag requires both refusals, and `scripts/egison-conformance`
runs it before the JIT cases. The generated module's header
records the source rule, target kind, pattern and strategy so a compiled
artifact says what it is.

A `@certified_rewrite` block (PLAN_egison.md `E7.1`) declares one opt-in
symbolic rewrite, not a matcher rule: `lhs`, `rhs` and the `site` the
left-hand side occurs in. The generator proves `lhs = rhs` once with
`../unfer/logos`'s `iso` subcommand (UNF/TED equivalence, one witness per
rule) and refuses the build when the proof gives no equivalence witness, when
the site does not hold the left-hand side, or when the declarations disagree
with `rules/certified_rewrites.egison`. Without `logos` the generator prints
the proof as a gap and still builds the rule modules. The rewritten mode of
`scripts/egison-conformance` (`EGISON_CERTIFIED_REWRITES=1`) applies the same
literal substitution to a scratch copy of `FockOrderRunner.aum`, and every
conformance case must give the same result as the unrewritten run.

A binder may carry `@ (? even)`, `@ (? odd)` or `@ (? prime)` — a predicate
pattern — and `@ #K` or `@ #(p + K)` — a value pattern. The predicate is a typed
`PredicateMode` union in `Egison.Core`, not a function value, because a called
`Fn` parameter is not resolvable on the JIT. A predicate expression can
combine the atoms with `!`, `&&`, `||` and parentheses, in that precedence
order, e.g. `@ (? odd && ! ? prime)`. v1 supports predicates on set and stream
binders, and set value matching on both set binders: a literal `@ #K` or a
test against the earlier binding `@ #(x + K)` (`set_value_pairs` fixture).

A `user_matcher` rule resolves a consumer-defined Austral matcher statically:
fields `matcher:`, `target_type:` and `constructor:` name the module, its
target type and the constructor with its child matcher types (e.g.
`pair(eql, eql)`). The matcher module exports `decompositionCount`,
`decompositionLeft`, `decompositionRight` and `finishTarget`; the generated
cursor keeps the resumable decomposition index, calls those functions, and
applies the pattern's nested value test on an `eql` child. The fixtures
`user_pair_adjacent`, `user_pair_free` and `user_pair_filter_first` use
`Example.UserPairMatcher` (in `examples/egison`) with patterns
`($a, $b @ #(a + 1))`, `($a, $b)` and `($a @ #2, $b)`. A value test on a
non-`eql` child is a build-time refusal.

## API (per generated rule module)

All rules are over `Int64`. `start` and `foldRows` keep the original
depth-first order; the `*With` forms take an explicit `SearchStrategy`.

```austral
union SearchStrategy: Free is
    case DepthFirst;
    case BreadthFirst;
end;

union PredicateMode: Free is
    case EvenPredicate;
    case OddPredicate;
    case PrimePredicate;
end;

type Cursor: Linear;

function start(target: Target, count: Index): Cursor;          -- list/multiset/set rules
function start(first: Int64, second: Int64,
               filter: FilterMode): Cursor;                    -- unordered_pair
function startWith(...same arguments..., strategy: SearchStrategy): Cursor;

generic [R: Region]
function advance(cursor: &![Cursor, R]): Verdict;

function finish(cursor: Cursor): Unit;
function finishKeeping(cursor: Cursor): Target;   -- hand the target back, no release

function firstRow(...): Option[Pair];
function firstRowWith(...same arguments..., strategy: SearchStrategy): Option[Pair];
function foldRows(..., mode: FoldMode): Int64;
function foldRowsWith(...same arguments..., strategy: SearchStrategy, mode: FoldMode): Int64;

-- list/multiset only
function startProducer(producer: Producer, strategy: SearchStrategy): Cursor;
function foldRowsProducer(producer: Producer, strategy: SearchStrategy, mode: FoldMode): Int64;

-- list_pairs, twin_prime and sexy_prime: unbounded input
union StreamCursor: Linear is ...;   -- opaque
function startStream(seriesFirst: Int64, seriesStep: Int64,
                     strategy: SearchStrategy): StreamCursor;
function advanceStream(cursor: &![StreamCursor, R]): Verdict;
function advanceStreamRow(cursor: &![StreamCursor, R]): Bool;
function streamRowLeft(cursor: &![StreamCursor, R]): Int64;
function streamRowRight(cursor: &![StreamCursor, R]): Int64;
function finishStream(cursor: StreamCursor): Unit;
function streamReach(cursor: &![StreamCursor, R]): Int64;
function streamAllocated(cursor: &![StreamCursor, R]): Int64;
```

### Search strategies

`BreadthFirst` advances one alternative per pending parent per round: list
pairs enumerate by span (all `(i, i+1)` before any `(i, i+2)`), and multiset
pairs by circular offset (one `j` per `i` before the next round). Adjacency,
unordered pairs and sets have one round of alternatives in this v1
vocabulary, so their BFS order is identical to DFS and conformance pins that
equality. A stream rule has a single pending choice per row, so both
strategies enumerate the same rows there too. DFS is untouched: every
existing runner value is byte-for-byte the same, and the new BFS values are
checked separately.

On an **unbounded** source the round order is not fair — span 1 is infinite,
so `(0, 2)` would never appear — so `advanceStream` uses the fair diagonal
instead: `(i, j)` ordered by `i + j`, then by `i`, which yields
`(0,1), (0,2), (0,3), (1,2), (0,4), …` and reaches every pair in a finite
prefix. `DepthFirst` over the same source is lexicographic, which is the
contrast the plan asks for: its prefix stays at `(0,1), (0,2), (0,3), …` and
never reaches index 1 as the head.

### Resumable producers

`Egison.Producer` is a linear source with `remaining`, `take` and
`finishProducer`. Its position lives in the value, so a caller can pause
between takes and resume, or stop early and release it. The list/multiset
rules accept a producer through `startProducer`/`foldRowsProducer`; those
hand the whole backing target to the cursor with `takeAll` (the producer's
take position is ignored at hand-off). A streaming rule that pulls one cell at
a time would need a callable generator, and called `Fn[...]` values are not
resolvable on the JIT, so the hand-off is the bounded integration.

### Unbounded input

`startStream(first, step, strategy)` matches over the series
`first, first+step, first+2*step, …` without materialising it: cell `k` is
computed from `k`, so the source allocates nothing, has no length, and
`advanceStream` never reports `Done`. The caller bounds demand by how many
rows it advances; `streamReach` reports the highest series index read so far,
which is the input a prefix demanded, and `streamAllocated` reports the target
cells the search materialised, which stays 0 because cell `k` is recomputed
rather than stored. At the plan's fair-search prefix (the first 50 `(p, p+2)`
results) the twin-prime rule demands 743 odd-series cells and materialises 0;
the `(p, p+6)` rule's first 50 rows demand 283 and its first 128 rows demand
998, materialising 0 at both sizes. This is the unbounded half of E3
that needs no callable: the generator is data (`first`, `step`), not a
function value. A caller-supplied generator function is still out of reach on
the JIT.

The twin-prime rule is a `stream` rule with the pattern
`_ ++ $p @ (? prime) : $q @ #(p + 2) @ (? prime) : _`. Over the odd series
`3, 5, 7, …` (stride 2) adjacent cells are `(p, p + 2)`, so the pattern
reduces to two primality predicates on `Egison.Core`'s trial division. A
stream rule declares the stride its value pattern assumes (`stride:`, default
the offset): the pair sits `offset / stride` cells apart, which is 1 for the
twins and 3 for `sexy_prime`, whose pattern skips a cell between the binders
(`_ ++ $p @ (? prime) : _ ++ $q @ #(p + 6) @ (? prime) : _`). Any other stride
reports `Limit(1)` instead of scanning forever for a pair that cannot exist,
and a pattern whose skip and declared stride disagree is refused by the
generator rather than emitted as a search that can never match. `advance`
never reports `Done`, so the caller bounds demand by row count exactly as for
`startStream`.

- `start` consumes the target (for the list/multiset rules) and `finish`
  consumes the cursor; the cursor releases the buffer in `finish`.
  `finishKeeping` is the same close without the release, returning the target
  so a caller can scan the same source again (the benchmark harness uses it to
  time a repeated scan with the input built once). Calling
  `finish` twice, or using the cursor after it, is a linearity error and is
  pinned by `test-programs/suites/040-egison/`.
- `advance` returns `Found`, `Done`, or `Limit`; a `Limit` is not an empty
  search and is never collapsed into one. `Found` carries the row's two values
  as `left`/`right` (flat, so a row allocates one verdict rather than a verdict
  and a `Pair`); `firstRow` rebuilds the `Pair` its `Option[Pair]` returns, and
  a fold uses `reduceValues(mode, left, right)`.
- `advanceRow` is the same step without the verdict: it returns `true` and
  leaves the row readable through `rowLeft`/`rowRight`, or `false` at the end
  of the search. A fold loops on it, and a caller that only tests the row
  should too, so neither pays an allocation per row. `advance` is a wrapper
  over it. `advanceStreamRow` is the same step for a `StreamCursor`, with
  `streamRowLeft`/`streamRowRight`; `advanceStream` wraps it, so the stride
  `Limit` is still visible there.
- `foldRows` walks the depth-first order directly for the rules whose rows are
  a plain join of position ranges (`ListPairs`' `i < j`, `SetPairs` and
  `SetEvenPairs`' `reps x reps`), so a fold does not pay `advanceRow`'s call
  and cursor stores per row. The row itself is applied inline — the mode's
  `left + right` or `h*131 + (left*31 + right)` — instead of a call to
  `reduceValues`, which is kept for callers that want a row as a value. The
  rows and their order are unchanged (the fold reads `position`/`inner` so a
  resumed cursor continues where it stopped), breadth-first still uses
  `advanceRow` because its order is a different traversal, and every checksum
  the bench freezes is unchanged. The stepping API is untouched.
- `firstRow` is the "first result only" helper and `foldRows` consumes the
  whole search. Both consume the target they are given.
- `Cursor` is linear, so early close is explicit: stop calling `advance` and
  call `finish`.
- `ChecksumOf` folds `h*131 + (left*31 + right)` modulo `1000000007`, which
  makes the value sensitive to enumeration order as well as multiplicity.
  `SumOf` is the order-insensitive total.

## v1 vocabulary and limits

Supported: list `cons`/`join`-shaped splits (`_ ++ p : rest`), every split of
a list as the lengths of its two parts (`$xs ++ $ys`, fixture rule
`list_splits`: a five-element list gives the six splits `(0, 5)` … `(5, 0)`),
adjacent
equality-by-offset (`#(p + 2)`), multiset `cons` over occurrences (including
the nonlinear `Multiset Eql` pattern `$x : $x : _`, where a repeated binder
name requires equal values: `[7, 8, 7]` gives `(7, 7)` twice, fixture rule
`multiset_eql_pairs`), the multiset cons with its ordered remainder —
`$x : $xs` reports the remainder by the checksum `acc*131 + (value + 1)`
over its cells in target order, and `$x : _` is the wildcard fast path that
reads no remainder cell and reports the remainder's length (fixture rules
`multiset_cons` and `multiset_head`) — ordered pairs `(x, y)`, the two-orientation unordered
pair with a consumer-defined child matcher (`FilterMode`), the set matcher and
the predicate patterns `(? even)`, `(? odd)`, `(? prime)` on set and stream
binders, including the follow-up operators `!`, `&&` and `||` over those atoms
(fixture rule `set_logic_pairs`), and set value matching (`@ #K` and
`@ #(x + K)` on set binders, fixture rule `set_value_pairs`), and the
consumer-defined `Example.UserPairMatcher` fixtures (`user_pair_adjacent`,
`user_pair_free`, `user_pair_filter_first`).

A set is unordered and multiplicity-insensitive: a repeated value is one
element, rows are ordered by each selected value's first occurrence, and a
selection keeps the original set — the plan's set-cons rule — so
`$x : $y : _` enumerates every ordered pair over the set, including `(x, x)`.
That is what separates it from the multiset matcher, whose `cons` removes one
occurrence and whose pairs are `i != j`.

Not in v1: multiset join and set join, nonlinear patterns beyond the multiset
equality fixture, user-written matcher values at runtime, and non-`Int64`
elements. Those are the plan's later vocabulary. The two joins keep their
upstream examples as candidates in
`docs/data/egison/collection-join-candidates.tsv`, checked for the join law by
`scripts/egison-conformance`; a rule that asks for one is refused by name. Unbounded input exists as the arithmetic series (`startStream`),
because a general infinite stream would need a generator function value.

## Backend status (measured 2026-12-07)

Execution is through the CPS/JIT path. The C path is **not** usable for this
library yet:

- `Standard.Buffer` aborts on the JIT because `Austral.Memory`'s
  `arraySizeInBytes` is not among the symbols `cranelift_init` registers.
- `positiveOffset` diverges between backends (the C backend scales by element
  size; the JIT adds raw bytes).
- `Address[i] :=` works on the JIT, but C codegen emits `au_array_index`,
  which expects a span, from an `Address` index expression.
- Spans (`span`, `spanWrite`, `sp[i]`) are unresolved on the JIT
  (`__span_index`).
- A called `Fn[...]` parameter is not resolvable on the JIT (`can't resolve
  symbol step`), which is why reducers are a `FoldMode` union instead of
  function pointers.
- `open`, `close` and `accept` are refused as host-symbol names by the CPS LFI
  admission gate, hence the `start`/`advance`/`finish` and `admit` names.

Working storage is therefore an opaque `Target` wrapping an
`Address[Int64]`: `put` writes through `Address[i]`, `get` reads through a
`Pointer` obtained with `@embed`. A zero-length target allocates one cell,
because `allocateBuffer(0)` aborts.

Generated rules export the same names, so two rules cannot share one JIT
symbol table. Link and call one rule per process; the conformance runner and
the example runners do exactly that.

## Verification

`scripts/egison-conformance` computes the expected ordered results in Python
for every target of length 0–5 over `{0,1,2}` and compares them with the
checksums returned by separate JIT processes (one per rule module). It also
covers BFS order for all rules, the nonlinear `Multiset Eql` fixture,
the consumer-defined `Example.UserPairMatcher` fixtures (free bindings on
`(1, 1)` keep both orientations; a first-child `#2` filter on `(1, 2)` keeps
only `(2, 1)`),
resumed matching, first-result, no-match, overlapping
rows, duplicate values (including `[1, 1, 2]` as the set `{1, 2}`), predicate
patterns on the set matcher, producer hand-off, resuming a producer across two
`take` calls, a nine-row BFS prefix taken by early cancellation while
siblings are still queued (`lp_bfs_prefix`), one cursor reused across two
breadth-first scans through `rewind` (`lp_rewind`, the L6 reuse path), three
unbounded cases over
`0, 1, 2, …`: the fair nine-row `BreadthFirst` prefix, the lexicographic
`DepthFirst` prefix, and the demanded-input count (`lp_stream_*`), and seven
twin-prime cases over the odd series: the nine-row prefix under both
strategies, its reach of 50, the `Limit(1)` a stride-1 series reports, and the
plan's first-50 prefix with its demand and allocation counts (`tp_*`), and
nine `(p, p+6)` cases: the nine-row prefix under both strategies, the
stride-1 `Limit(1)`, and the first 50 and first 128 rows with their checksums,
demand counts and allocation (`sp_*`). The suite also compares each of those
demand counts with the number `PLAN_egison.md` states, so a stale plan figure
fails the run.

```sh
scripts/egison-conformance
python3 test-programs/runner.py 040-egison   # linearity negatives
```

`scripts/egison-cell [RULE]` packages one rule slice as a signed `.avm` v3 cell
(`--emit-cps-only --emit-cps-bundle`, then `cps2cell` and `avm-pkg build`),
admits it with `lfi-verify`, refuses a tampered copy by signature, and runs it
under `cps_worker --image`; the cell must return `x0=217` from
`foldRows(target, 1, ChecksumOf())`. The default slice is `MultisetHead`.

`scripts/egison-gen-drift-control` exercises the generator check: it drifts the
`(p, p+6)` rule's offset in a scratch copy of the rule tree and requires
`verify-invariants` to fail the `Egison: the committed rule modules match
scripts/egison-gen` line (one full gate run, nothing edited).

`scripts/egison-conformance-drift-control` exercises the oracle: it symlinks the
real rules, runners, compiler and plan beside a copy of
`scripts/egison-conformance`, changes one expected checksum there (the single
`(1, 3)` adjacent pair now expects 35 rather than 34), and requires
`verify-invariants` to fail `Egison: the conformance oracle agrees with the JIT`
while the generator line stays green (one pristine suite run plus one full gate
run, nothing edited).
