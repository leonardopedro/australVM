# Production plan: ECMAScript/TypeScript → Δ-Net translator (`crates/dnx-js`)

This plan replaces the prototype blueprint. The prototype had a self-contained
`CoreExpr`/`DeltaNet` pair with a partial reducer. Production uses the real dnx
pipeline: oxc → typed JS IR (`CoreExpr`) → `dnx_ast::Ast<NixPrimVal, NixPrimFun>`
→ `dnx-elab` → `dnx-core` ΔK interaction net → `dnx-core` normalizer →
`dnx-read` readback. One Δ-Net engine serves every frontend.

## 1. Non-negotiable production properties

1. **One Δ-Net engine.** The translator emits `dnx_ast::Ast`; it does not carry
   a second custom interaction-net type or reducer. All nets come from
   `dnx-elab` and reduce on `dnx-core`.
2. **No silent drops.** Every JS/TS construct either lowers to the documented
   semantics or returns `LowerError` with a message and a byte `Span`. There is
   no "fall through with null" path for an unsupported form.
3. **Diagnostics with locations.** Errors carry a byte span. Parse and semantic
   errors use the first diagnostic label's span; lowering errors use their
   construct span. `render_error` prints `file:line:column: message` plus the
   source line, so a build tool can show the fault.
4. **Deterministic output.** SSA names, record field order and prelude names are
   deterministic; repeated compiles of the same source produce the same IR.
5. **No panics on user input.** Malformed input, unsupported syntax and deep
   nesting return errors, never panics or stack overflow in parser paths.
6. **Linearity-legal dnx IR.** Every binder emitted to `dnx_ast::Ast` is wrapped
   with `Era` (0 uses), direct wire (1 use), or a `Rep` chain (N uses) so
   `dnx-elab::pass1` accepts the term.
7. **Documented subset.** The supported JS/TS subset is listed below and tested;
   unsupported forms are refused by name.

## 2. Pipeline and modules

- `src/ir.rs` — `CoreExpr`, `Literal`, `BinOp`, `UnaryOp`, `Span`, `LowerError`.
  `CoreExpr` now distinguishes record projection (`FieldAccess`) from array
  indexing (`Index`), strict/loose equality, bitwise and exponent operators.
- `src/lower.rs` — oxc AST → `CoreExpr`:
  - SSA environment keyed by `SymbolId` (plus name fallback for synthesized
    bindings), deterministic fresh names, loop/join continuation lowering.
  - statements: variable declarations (`let`/`const`/`var`), function
    declarations, `if`/`else`, blocks, `while`, `do…while`,
    `for (init; test; update)`, `for (const x of iterable)` over an iterable
    with a statically known length (literal array/string or a binding
    initialised directly from one), `switch`/`case`/`default` with fallthrough,
    `break` inside `switch`, and `return` inside a switch case (an envelope
    lets a return bypass the code after the switch), `return`, expression
    statements, `export` declarations, empty statements. A function declaration
    referenced before its declaration position hoists to the start of its
    block/function/program scope and is ordered by direct call dependency (calls
    before a declaration work; a lifted function pulls in function declarations
    it references so the mutual-recursion check still fires). A function used
    from its declaration position onward stays in place, so its body captures
    earlier `let`/`const` bindings in the same scope (for example
    `let x = 2; function f() { return x * 2; } f()` works). A function whose
    body writes an earlier outer binding keeps the lifted lowering (the write
    becomes a local binding there), preserving the existing captured-mutation
    behavior.
  - expressions: null/bool/number/string literals, untagged template literals,
    identifiers, parenthesized, arrow/function expressions, calls,
    `dnx.effect(...)`, conditional `?:`, arithmetic/comparison/equality/logical/
    bitwise/exponentiation, `in` (own object key, array index or `length`),
    `??` (nullish coalescing over the shared null/undefined value),
    unary `-`/`+`/`!`/`~`/`typeof`/`void`, update expressions as statements
    (`x++`, `--x`), simple/compound identifier assignments and short-circuit
    logical assignments (`||=`, `&&=`, `??=`) as statements, and chained
    simple assignment statements (`a = b = 3` lowers the inner assignment and
    binds the outer variable to its new value),
    object/array literals (including array spread, object spread and computed
    object keys; getters and setters are refused, array holes read as the shared
    null/undefined value), static member access, computed member access (literal
    or dynamic keys), optional chaining `?.` on static/computed member reads and
    calls (short-circuits the rest of the chain, does not evaluate skipped keys
    or arguments),
    object/array destructuring declarations (nested), default values in
    declarations and parameters, and object/array destructuring parameters.
  - refusals with spans: classes, imports, async/await, generators, `yield`,
    `try`/`catch`/`finally`, `throw`, `continue`, labels, `break` outside a
    switch or inside a loop, `for…in`, `for…of` over an iterable with an
    unknown length, `with`, spread call arguments and rest parameters, object
    getters/setters, property mutation, mutation of a
    variable captured by a nested function (it would need shared state), and
    mutually recursive hoisted function declarations.
- `src/backend.rs` — `CoreExpr` → `Ast<NixPrimVal, NixPrimFun>`:
  - alpha-renames every binder to a globally unique name, then counts uses and
    emits `Era`/`Rep` wrappers.
  - lowers records to `Insert` over `EmptyAttrSet`, fields to `js_field`
    (missing own property reads as the shared undefined/null value; reading
    through null errors), arrays
    to records with numeric keys plus a `length` field, constant array indexing
    to a literal-key `Select` and dynamic indexing to `js_index`, conditionals
    to truthiness + Church-bool application,
    `Fix` to native `Ast::Fix`.
  - maps JS operations to extended primitives (`js_add`, `js_sub`, `js_mul`,
    `js_div`, `js_mod`, `js_exp`, `js_neg`, `js_pos`, `js_not`, `js_truthy`,
    `js_typeof`, `js_length`, `js_field`, `js_index`, `js_to_string`, `js_inc`,
    `js_dec`, `js_object_set`, `js_object_delete`,
    `js_object_get_own_property_names`, `js_array_construct`, strict/loose equality,
    comparisons, bitwise, built-in `Math`/`JSON`/`Object`/`Array`/`Number`/
    `String` helpers, `js_array_build`/`js_object_build` for array/object literals
    with spread or computed keys, and the `js_method0`/`js_method1`/`js_method2`
    method dispatchers).
  - before AST lowering, an `InlineFixLets` pass removes `let` beta-redexes
    inside `Fix` bodies where the engine hangs on them: literal values are
    substituted, unused pure bindings are dropped, array `Index` bindings are
    substituted, and single-use user bindings (names without `$`) are inlined;
    internal loop-state and call bindings stay as `let`. Only nested `App` calls
    in strict operand positions are hoisted as `$callN` bindings; `FieldAccess`,
    `Index` and `UnaryOp` are no longer hoisted, so loops can read object fields
    and array elements. A post-hoist `inline_fix_prim_calls` pass inlines a
    single-use `$callN` binding inside a `Fix` body when its head is a
    primitive call (`__jsprim_*`, any curried arity), because the reducer keeps
    that primitive redex alive inside the cyclic net; user and recursive calls
    stay hoisted. This makes primitive and method calls inside loops terminate
    (for example `for (const c of 'abc') s += c.charCodeAt(0)`).
- `src/runtime.rs` — `JsRuntime`: build the prelude (`nil`, `cons`), elaborate
  with the JS prim table, force WHNF, read back as `NixEvalResult` (same type
  as Nix/Python results). `compile_js_to_ast` is the compiler-level entry
  point; `eval_js_source` / `eval_js_file` are the runtime entry points.
- `src/lib.rs` — public API and `render_error`.
- `src/main.rs` (in `crates/dnx`) — `dnx js eval [--file PATH] EXPR` and
  `dnx js FILE.js|.ts`, using the shared `print_eval`.
- `tests/lower.rs` — lowering, diagnostics, Δ-Net elaboration and runtime tests.

## 3. Supported subset and semantics

- Semantics follow JavaScript for the pure subset: numbers are IEEE-754 `f64`
  (integral values print as integers, fractional as floats), `+` concatenates
  when either side is a string, comparisons/equality follow JS numeric/string
  rules (strict vs loose equality separated), `typeof` returns JS type names,
  truthiness follows JS (`false`, `0`, `""`, `null` are falsy).
- Objects and arrays are attribute sets (`PrimValue::AttrSet`); arrays use
  numeric keys, a `length` field and a hidden marker attribute so a plain
  object with `length`/numeric fields is not mistaken for an array, and are
  read back as `NixEvalResult::List`.
  Strings are `PrimValue::Str`, booleans are `PrimValue::Bool`. `.length`
  reads the field for arrays/objects and UTF-16 code units for strings.
- `undefined` is represented as `null` (the shared value has no separate
  undefined); this is documented in the plan and tested. Default values in
  parameters and destructuring therefore also apply to `null`, because the two
  JS values share one representation. `typeof undefined` still returns the
  string `"undefined"` because the identifier is known without evaluating it;
  `typeof` on an unbound identifier returns `"undefined"`, and `typeof` on a
  known global (`Math`, `JSON`, `Array`, `Object`, `String`, `Number`,
  `Boolean`, `parseInt`, `parseFloat`, `isNaN`, `isFinite`, URI functions,
  `NaN`, `Infinity`) returns its JS type without evaluating it. A variable or
  expression that holds the shared null/undefined value (`let z; typeof z`,
  an out-of-range index) returns `"object"`.
- A block-bodied function or arrow returns the shared null/undefined value when
  no `return` runs; a concise arrow (`x => expr`) returns its expression value.
  Calling with fewer arguments pads missing parameters with the shared
  null/undefined value, so parameter defaults run; extra arguments are ignored
  once the function arity is known (declarations, arrows, and assigned function
  expressions). Calling an unknown arity still applies the old rule.
- Switch branches lower to an envelope record carrying a return flag and a
  state record of mutated variables. A top-level `return` in a case yields its
  value directly; `break` and fallthrough feed the state record to the code
  after the switch. Nested switches preserve the outer envelope while returning.
- A block or branch of `if` at the end of a statement list yields its last
  value; a plain `switch` statement still evaluates to the shared null value as
  a script completion (documented approximation). `in` checks own object keys,
  array indices/`length`, and does not model prototype chains (so
  `'toString' in {}` is `false`, unlike Node).
- `dnx.effect(label, ...args)` lowers to a declared `Ast::Perform` boundary. It
  is not run by the pure evaluator; `eval` reports an effect error.
- Side effects are limited to the declared `dnx.effect` boundary. Local
  `let`/`var` mutation becomes SSA bindings; shared object/array mutation is
  refused (`LowerError::ImpureMutation`).
- `switch` evaluates its discriminant once, tests non-default cases in source
  order with strict equality, selects `default` when no case matches (including
  when `default` sits between two cases), and falls through later labels in
  source order. `break` exits the innermost switch.

## 4. Acceptance checks

1. `cargo test -p dnx-js`: lowering tests for every supported statement and
   expression family, span/line diagnostics, refusal tests, linearity check via
   `dnx-elab::pass1`, and runtime equality of JS results with expected values.
2. `dnx js eval` works for arithmetic, strings, conditionals, functions,
   closures, records, arrays, destructuring, `while`/`for` loops and recursion
   within the engine budget.
3. `cargo build -p dnx` succeeds with the new `js` subcommand.
4. `cargo fmt -p dnx-js` is clean.

## 5. Phases

- [x] Phase 0: prototype crate, oxc parse/TS strip, SSA lowering, destructuring
      (previous work; the custom reducer was removed when the shared dnx engine
      replaced it).
- [x] Phase 1: production IR/error spans + diagnostics rendering.
- [x] Phase 2: production lowering coverage (`for`, `do…while`, updates,
      template literals, `typeof`/`void`, bitwise/exponent, `Index`, strict/loose
      equality, refusal diagnostics).
- [x] Phase 3: dnx Ast backend with alpha-renaming, Rep/Era wrapping, prelude,
      JS primitive table.
- [x] Phase 4: `JsRuntime` evaluation on `dnx-core`/`dnx-elab`/`dnx-read`.
- [x] Phase 5: `dnx js` CLI, tests, docs, formatting.

## 6. Implementation notes (engine-facing lowering rules)

- Plain blocks lower as sequential SSA (probe the body, lower the continuation
  with the updated bindings, lower the body with that continuation as tail) so
  no join lambda is inserted inside a loop iteration.
- `do…while` is lowered as `body; while (cond) body` so the recursive loop
  lambda starts with a branch rather than a let-binding.
- Loop exits and the final program result are wrapped in one identity
  application `(λx. x) value`; this forces the final wire through a β-step so a
  bare loop parameter reads back at its final value. Function bodies are not
  wrapped: a wrapper around a `Fix` body blocks cyclic-net reduction (step
  limit or LO path depth on recursion).
- Arrays are records (numeric keys + `length`), not Scott lists: the current
  engine hangs on the prelude list `length`/`map` recursion. Constant numeric
  indices lower to `Select`; dynamic indices (and string indices) lower to the
  `js_index` primitive (for example `let a=[10,20,30]; let i=1; a[i]` → `20`).
  `for…of` lowers to a tail-recursive index loop whose bound is the iterable's
  statically known length (literal array/string or a binding initialised
  directly from one); unknown-length iterables are refused with a span, because
  a `let`-computed `a.length` in a loop condition still hangs in the engine
  (`let len = a.length; while (i < len) { ... }`). With the `InlineFixLets`
  pass and the narrower hoister, loops can read array elements, read object
  fields, and bind `let x = a[i]` inside the body; `for (const [x, y] of ...)`
  destructuring also evaluates. `s = s + 1` with an unused loop item works
  because unused pure bindings are dropped.
- Loop mutated-variable sets keep only names already bound in the enclosing
  scope, so a nested loop's own counter is not passed as outer loop state
  (regression: nested `for (let j ...)` produced an unbound `j` in the backend).
- Array projections and the final program result each pass through one
  identity β-step. This forces an unreduced loop result or Scott-list
  projection to WHNF before a primitive consumes it, preventing primitive
  ordering errors in chains that combine loop results with multiple
  projections (regression: `sum(5) + obj.a + x + y`).
- Recursive functions lower to `Fix (λf. λparams. body)`. Before dnx AST
  lowering, nested calls in strict operand positions are hoisted into `let`
  bindings (deterministic `$callN` names), so `return 1 + count(n - 1)` and
  `fact(n) = n * fact(n - 1)` both reduce.
- Remaining `dnx-core` recursion limits (measured; the Nix frontend hits the
  same engine limits on equivalent `fix` terms): two recursive calls in one
  function (for example `fib(n) = fib(n - 1) + fib(n - 2)`) report LO path
  depth exceeded; a direct self tail call that returns a parameter or runs
  after a local `let` returns the initial value or hangs; returning a
  recursive call without a primitive consumer can fail readback with
  `net not canonical`. `continue` stays refused for the same reason: a
  continue branch adds a second recursive call site to the loop function. A
  branch merge that calls a join lambda inside a recursive loop (for example a
  loop body with an `if` that mutates loop state, or a `switch` that mutates
  loop state) also hangs; the same merge outside a loop or a loop without a
  mutating branch works. Measured 2026-12-30: replacing the `if` join lambda
  with a state record (one recursive call after the branch) still hangs, and
  inlining the join lambda into both branches still hits LO path depth, so the
  trigger is a branch (or nested `Fix`) inside a recursive `Fix` body, not only
  duplicate call sites. Sequential or nested `fix` loops that actually recurse
  also hang in the engine (measured with plain Nix `fix` terms: two sequential
  loops, `[1 2 3]` `map`/`length` prelude recursion); nested loops currently
  lower to valid AST but do not evaluate on this engine. Any loop with an `if`
  or a nested loop inside its body hits one of these limits.
- Array literals formerly lowered to Scott `cons`/`nil`; the engine's list
  prelude (`length`, `map`) hangs on non-empty lists, so arrays were changed to
  attribute-set records.
- Built-in runtime prims (via the `__jsprim_js_*` backend hook):
  - `Math`: `max`/`min`/`hypot` (variadic `hypot` uses the ECMAScript/V8
    scaling algorithm: one shared max, sum of squared ratios, then `max *
    sqrt(sum)`, which matches Node's rounding for small and large arguments),
    `random` (seeded SplitMix64, uniform in `[0, 1)`, arguments evaluated and
    ignored), `abs`/`floor`/
    `ceil`/`round`/`trunc`/`sqrt`/`cbrt`/`pow`/`sign`/`sin`/`cos`/`tan`/`asin`/
    `acos`/`atan`/`atan2`/`log`/`log2`/`log10`/`exp`/`log1p`/`expm1`/`sinh`/
    `cosh`/`tanh`/`asinh`/`acosh`/`atanh`, `imul`, `clz32` and `fround`, and
    constants `PI`, `E`, `LN2`, `LN10`, `LOG2E`, `LOG10E`, `SQRT2`, `SQRT1_2`.
    `Math.pow` and `**` follow ECMAScript special cases (`1 ** NaN` is `NaN`,
    `NaN ** 0` is `1`, signed zero and infinity bases).
  - Globals: `parseInt` (1 or 2 args), `parseFloat`, `String`, `Number`,
    `Boolean`, `isNaN`, `isFinite`, `encodeURIComponent`, `encodeURI`,
    `decodeURIComponent`, `decodeURI` (UTF-8 percent encoding with the JS
    unescaped sets; decoder validates percent escapes and UTF-8, `decodeURI`
    preserves escaped reserved characters in their original spelling, and
    malformed input is a runtime URIError-style error); `String.fromCharCode` and
    `String.fromCodePoint` (variadic, lowered as an argument list);
    `Number.isNaN`/`isFinite`/`isInteger`/`isSafeInteger`,
    `Number.parseInt`/`parseFloat`, and constants `MAX_SAFE_INTEGER`,
    `MIN_SAFE_INTEGER`, `EPSILON`, `MAX_VALUE`, `MIN_VALUE`, `NaN`,
    `POSITIVE_INFINITY`, `NEGATIVE_INFINITY`; `Array.isArray`, `Array.of`,
    `Array.from` (strings by code point, arrays and array-like objects) and the
    `Array(...)` constructor call (`Array(n)` fills `n` shared-null slots; one
    non-number argument makes a one-element array; zero or multiple arguments
    make an array of the arguments; a negative/fractional/NaN length is a
    runtime error); `Object.keys`/`values`/`entries`/`fromEntries` and
    `Object.getOwnPropertyNames` (object field order follows
    the deterministic record order; array keys are `"0"..`; strings give UTF-16
    index keys and code-unit values; number/boolean primitives give no keys;
    `getOwnPropertyNames` appends `"length"` for arrays and strings),
    `Object.is` (SameValue for numbers: `NaN` equals `NaN`, `0` differs from
    `-0`; objects/arrays keep the structural-equality approximation),
    `Object.hasOwn` (objects, array indices/`length`, string indices/`length`),
    and `Object.assign` (argument-list prim, merges plain-object/array/string
    enumerable properties left to right into a new record; array targets keep
    the array marker and `length`, extending with shared-null holes when an
    index passes the old length; null/primitive sources are ignored; the target
    value is not mutated in place); `Object.freeze`/`Object.seal` (mark the
    object or array with a hidden attribute; `Object.freeze(o)`/`Object.seal(o)`
    as a statement rebinds the variable to the marked value, and an expression
    form returns the marked copy), `Object.isFrozen`/`Object.isSealed` (true for
    marked objects, and arrays inherit both markers respectively; primitives
    are true; null/undefined is a runtime error); on a frozen object property
    writes and `delete` are ignored, a sealed object allows writes to existing
    keys and ignores new keys, and array mutators (`push`, `pop`, `shift`,
    `unshift`, `splice`, `sort`, `reverse`, `fill`, `copyWithin`) fail on a
    frozen array (`pop`/`shift`/`push`/`unshift`/`splice` also on a sealed one);
    `Object.defineProperty`/`Object.defineProperties` (data descriptors with
    `value` and `enumerable`; a non-enumerable key is stored in the hidden
    `\u{0}js_non_enum` list and skipped by `Object.keys`/`values`/`entries`,
    JSON output and object spreads but included by `getOwnPropertyNames`;
    accessor descriptors are refused), `Object.getOwnPropertyDescriptor` (returns
    `value`/`writable`/`enumerable`/`configurable`), `Object.preventExtensions`
    / `Object.isExtensible` (hidden `\u{0}js_non_ext` marker; new keys are
    ignored on a non-extensible object), `Object.create(null)` (empty object;
    prototype objects are refused), and `valueOf` (returns the receiver for
    primitives, arrays and objects); a statement `Object.defineProperty(o, ...)`
    or `Object.defineProperties(o, ...)` rebinds the target variable like
    `freeze`/`seal`; hidden marker keys (`\u{0}js_array`, `\u{0}js_spread`,
    `\u{0}js_frozen`, `\u{0}js_sealed`, `\u{0}js_non_enum`, `\u{0}js_non_ext`)
    are filtered from key listings, JSON output and object spreads;
    `JSON.stringify` (1 to 3 arguments: value, optional replacer (null or a
    non-array value with no effect; an array filters object keys and orders
    them by the array's string/number entries, duplicates ignored; a function
    replacer is refused), and optional space number/string; compact output
    without space and two-space/string indented JSON with newlines when space
    is set) and `JSON.parse` (recursive
    JSON parser over strings, numbers, booleans, null, arrays as attrset
    arrays, and objects; a second argument of `null`/`undefined` is ignored like
    JS, a function reviver is refused; invalid JSON is a runtime error).
  - String methods: `toString`, `toUpperCase`, `toLowerCase`, `trim`,
    `trimStart`/`trimLeft`, `trimEnd`/`trimRight`, `charAt`, `charCodeAt`,
    `codePointAt`, `at`, `indexOf`, `lastIndexOf`, `includes`, `startsWith`,
    `endsWith`, `localeCompare`, `slice`, `substring`, `substr`, `split`,
    `repeat`, `concat`, `padStart`, `padEnd`, `replace`, `replaceAll`. They use
    UTF-16 code units for indexing and length, consistent with `.length`.
    `charAt`/`charCodeAt`/`codePointAt` treat `NaN` as index 0 and do not wrap
    negative indexes; `.at` wraps negative indexes; `lastIndexOf` treats a
    string `NaN` position as the end and an array `NaN` position as 0; `split`
    applies ECMAScript `ToUint32` to the limit and `repeat` rejects negative or
    infinite counts. Constant element access (numeric or string key) and
    constant string keys on strings go through the same runtime index
    dispatcher as dynamic indexing.
    `localeCompare` uses a simple code-unit order (string `<`/`>` also compare
    UTF-16 code units, not Unicode scalar values). `replace`/`replaceAll` take a
    string pattern (first match or every non-overlapping match), expand `$&`,
    `` $` ``, `$'` and `$$` in the replacement, and support the empty pattern;
    function replacers are refused with a runtime error. `String.prototype.concat`
    and `Array.prototype.concat` accept any number of arguments. `trim*` strips
    the ECMAScript whitespace set (including BOM, not Rust's U+0085).
    Number methods: `toFixed` (0 to 100 digits), `toPrecision` (1 to 100
    significant digits, exact binary decimal rounding), `toExponential`
    (optional 0 to 100 fraction digits; omitted digits use the shortest
    round-trip digits, ties round half-up on the magnitude, `-0` prints without
    a sign) and `toString(radix)` for radix 2 to 36 on integer values. Radix
    conversion uses exact big-integer limbs, so large powers of two (for
    example `(1e21).toString(16)`) match Node exactly; for very large integers
    above `2^53` and a non-power-of-two radix, Node's V8 radix routine uses an
    implementation-approximated rounded string (for example `(12345678901234567890).toString(36)`
    ends `g00`), while this translator prints the exact binary integer value
    (ending `hog`). A non-integer with radix other than 10 errors; radix 10
    uses the full JS formatting path.
  - Array methods: `join`, `indexOf`, `lastIndexOf`, `includes`, `slice`,
    `concat`, `flat` (optional depth, default 1, `Infinity` flattens all),
    `toReversed`, `toSorted` (optional comparator is refused; default is stable
    UTF-16 string ordering like JS without comparator), `with` (wrapped
    negative index, out-of-range error), `toSpliced` (optional start/deleteCount
    plus any number of inserted items; omitted start/deleteCount follow JS,
    including `toSpliced()` returning a copy), `at`, `toString` (empty
    `lastIndexOf` returns -1; `includes` uses SameValueZero, so
    `[NaN].includes(NaN)` is `true` while `indexOf`/`lastIndexOf` stay `-1`; a
    negative `fromIndex` on array `indexOf`/`includes` counts from the end).
    These are pure value operations returning new arrays/strings; callback and
    mutating methods are refused in expression position by name (`map`,
    `filter`, `reduce`, `forEach`, `find`, `findIndex`, `some`, `every`,
    `pop`, `shift`, `unshift`, `splice`, `fill`, `sort`/`reverse`, etc.).
  - `a.push(x)`, `a.sort()`, `a.reverse()`, `a.pop()`, `a.shift()`,
    `a.unshift(...)`, `a.splice(...)`, and `a.fill(...)` as statements on a
    bound variable rebind the array; non-statement calls and aliasing are
    refused/documented as a limitation. `sort` uses the default UTF-16 string
    ordering (a comparator is refused); `splice` follows `toSpliced` argument
    rules; `fill` follows negative-index clamping and fills with the shared
    null value when called without arguments.
  - `delete obj.key` / `delete obj[key]` as a statement on a bound object
    variable removes the own property; nested `delete obj.a.b` and array
    `delete a[0]` are refused, and expression-position `delete` is refused.
  - `obj.x = v`, `obj[k] = v`, `arr[i] = v`, and their compound/logical forms
    (`+=`, `-=`, `*=`, `/=`, `%=`, `**=`, shifts, bitwise, `||=`, `&&=`, `??=`)
    as statements on a bound variable rebind it to an updated record/array.
    Array index writes extend with shared nulls; `arr.length = n` truncates or
    extends; a non-index property write on an array is refused. Property and
    index `++`/`--` statements are also supported and convert the old value
    with `ToNumber` (like JS). Nested property targets (`o.a.x = 1`) and
    mutation of captured objects are refused; expression-position property
    assignment/update is refused.
  - `js_add` follows JS `+`: two primitive numbers/bools/null add numerically
    (`1 + true` is `2`), while strings, arrays and objects concatenate
    (`[1,2] + 1` is `"1,21"`); `undefined` and `null` still share one value.
    Loose equality converts an array/object against a number or string with
    `ToPrimitive` (`[1] == 1`, `[] == 0`, `{} == '[object Object]'`), while
    object-object equality stays the documented structural approximation.
  - Numeric coercion follows JS `ToNumber` for binary/unary arithmetic and
    bitwise operators, unary `+`/`-`, `Number`, `isNaN`/`isFinite`, `parseInt`
    radix and `parseFloat`: `Number`/`parseInt` accept `0x`/`0b`/`0o` prefixes
    (no sign on prefixed `Number` strings),     exact `Infinity`/`+Infinity`/`-Infinity`/`NaN`, decimal overflow
    (`Number('1e999')` is `Infinity`), and reject Rust-only words (`inf`,
    `infinity`);
    `parseInt`/`parseFloat` trim JS whitespace (including BOM) and `parseInt`
    applies `ToInt32` to a non-number radix (`parseInt('10', '16')` is `16`).
    Relational operators convert with `ToPrimitive` (arrays join to strings,
    null/bool to numbers), `null`/bools/strings coerce in `*`, `/`, `%`, `**`,
    shifts and bitwise operators, and arrays stringify null elements as empty
    (`String([1,null,2])` is `"1,,2"`). Dynamic indexing accepts a string key
    (`let k='a'; o[k]`). `toFixed` rounds the exact binary value half-up like
    ECMAScript (`(1.25).toFixed(1)` is `"1.3"`, `(1.005).toFixed(2)` is
    `"1.00"`); `Math.round` matches ES edge cases (signed zero, values near
    `0.5`, integers `>= 2^52`); `Math.max`/`min` and `number_val` keep negative
    zero; `JSON.stringify` uses JS number formatting (`1e+21`, `1e-7`); string
    `trim*` also strips BOM; `-0` is preserved as a float value.
  - Number-to-string conversion (`String(x)`, string methods, `toFixed`) and
    `dnx js` output use JavaScript `Number::toString` rules: shortest
    round-trip digits, fixed notation for `1e-6 <= |x| < 1e21`, exponent
    notation otherwise (`1e+21`, `1e-7`), and `NaN`/`Infinity` spellings. So
    `0.1+0.2` prints `0.30000000000000004` like Node. The generic `dnx eval`
    float format stays Nix-compatible (`%g`).
- Differential checks against Node (`dnx js eval` vs `node -e`): arithmetic,
  loops, closures, switch, object fields, arrays, strings, templates, bitwise,
  ternaries, `Math`, `parseInt`, `JSON.stringify`, `push` and float printing
  match on 27 of 37 scripted cases (the `neg` row is a harness quoting issue;
  with `--` dnx returns `-14` like Node). Seven additional direct checks for
  array reads in `while`, object-field reads in loops, literal and computed
  `let`s in loops, `for…of` over strings, arrays, destructuring and an empty
  array also match Node. Twenty-three new differential cases covering
  `JSON.parse`/round-trip, string methods, array methods, `Object.*`,
  `Array.isArray`, `Number.*`, `String.fromCharCode`/`fromCodePoint`, extra
  `Math` functions and `Number.MAX_SAFE_INTEGER` all match Node (23/23).
  Fifteen direct checks for `padStart`/`padEnd`, `codePointAt`,
  `localeCompare`, `trimLeft`, `toFixed` (including `1.005`, `-0`, `1e21`) and
  number formatting (`1e21`, `1.5e21`, `1e-7`, `1.23e-6`, `String(1e20)`) also
  match Node; an out-of-range `codePointAt` returns the shared `null`/undefined
  value and prints as `null`, the documented representation caveat. Fourteen
  direct checks for `replace`/`replaceAll` (special `$` patterns, empty and
  overlapping patterns), radix `toString` (bases 2, 16, 36, negative and zero)
  and `flat` (default, explicit `Infinity`, depth 0) also match Node. After the
  coercion/formatting fixes, a 49-case edge suite matches Node on 46 (the
  remaining three are the documented `undefined`/`null` caveat, the `slice`
  null-vs-absent default, and a list display in the harness) and a further
  51-case suite (number parsing, `parseInt` radix/prefix, `toFixed` ties, signed
  zero, `Math.round`/`max`/`min`, comparisons, array stringification, dynamic
  key, JSON number formatting, BOM trim) matches 51/51. Later probes for
  constant string indexing, `charAt`/`at`/`charCodeAt`/`codePointAt` edge
  indexes, `lastIndexOf`, `split`/`repeat` bounds, `Math.hypot`/`imul`/`clz32`/
  `fround`, `Number.isSafeInteger`, `Array.of`/`from` and `Object.fromEntries`
  match Node except the documented `undefined`/`null` caveats, array/object
  display in the harness, and rejected `repeat` errors whose message differs
  while both sides error. Further probes for `log1p`/`expm1`/`sinh`/`cosh`/
  `tanh`/`asinh`/`acosh`/`atanh`, `Math.pow` special values, JS whitespace
  trimming (U+0085), variadic `concat`, `includes(NaN)` and `toPrecision`
  (35 cases, including ties, exponent boundaries, subnormals) now match Node;
  only the documented `undefined`/`null` cases (`join(null)`, out-of-range
  `.at` prints `null`), the `toPrecision(null)` shared-value caveat and the
  harness list display remain different.
  A later 209-case suite (UTF-16 string comparison, `Number` decimal overflow,
  array negative `fromIndex`, loose equality `ToPrimitive`, JSON escapes/parse
  edges, `Math.hypot`/signed zero/`fround`/`imul`/`clz32`, `Number.*` and
  global `isNaN`/`isFinite`, `parseInt`/`parseFloat` edges, string/array
  methods and statics, `Array.isArray` on array-like plain objects) matches
  Node on 208; the one difference is `join(null)` (shared `undefined`/`null`
  representation).
  A later probe suite added `toExponential`, `Object.is`/`hasOwn`/`assign`,
  large-integer radix `toString`, unary `~`, `Math.hypot` scaling, and switch
  default-in-the-middle/return handling. Its 169 checks (including the earlier
  lines) leave only documented/expected differences: try/catch unsupported,
  shared `undefined`/`null` output, expression-form updates refused, captured
  mutation refused, V8's rounded non-power-of-two radix string, and malformed
  JSON tests that Node itself rejects. A 193-case suite for exponential/fixed/
  precision formatting, Object statics, parseInt/parseFloat, string/array/math
  edges and JSON matched 185/193; the eight differences are two `Object.is`
  deep-equality approximations on fresh arrays/objects, three shared
  undefined/null out-of-range results, two `JSON.stringify` indent arguments
  (since implemented and verified in the next probe), and one malformed JSON
  control string. A 66-case syntax probe
  covered arity/defaults, hoisting, functions without return, closures, blocks
  and `if`/`switch` completion; new fixes were hoisting and call-arity padding,
  function implicit-return null, default-missing destructuring, switch default
  ordering and switch `return`. Remaining differences are documented
  `undefined`/`null` defaults, block/if/switch script completion values,
  captured-mutation refusal, engine depth limits for functions with several
  statements/calls in one expression, and TypeScript `eval` strings (TS is
  supported through `.ts` files, not `eval`).
  A later 18-case probe covered `JSON.stringify` indentation (nested objects,
  arrays, string/number/Infinity/NaN/negative space, ignored primitive
  replacers) and the `in` operator; all valid cases match Node except
  `'toString' in {}` (no prototype chain in the attrset model) and one expected
  spread refusal. `if` branch completion now also matches Node at top level.
  A 21-case probe for `toReversed`/`toSorted`/`with`/`toSpliced` matched Node,
  including stability, negative/fractional indices, omitted arguments and the
  `toSpliced()` copy rule; differences are only the refused comparator
  function, error text on an out-of-range `with` (both error), and an invalid
  probe expression using an unsupported callback method. A 26-case probe for
  URI encoding/decoding matched Node on all valid and round-trip cases; four
  malformed-input cases error on both sides with different error text. A
  81-case probe for `slice`/`substring`/`substr`, `padStart`/`padEnd`, `split`,
  `replace` dollar patterns, `indexOf`/`lastIndexOf` positions, `join`,
  `toPrecision`/`toExponential`/`toFixed`, `Math` signed zero and special
  values, `Array.from` strings/array-like objects, `Object.entries`/`values`/
  `fromEntries`, and number constants matched Node on 80; the one difference is
  the refused fractional-radix `toString`.   A 27-case probe for `??` and
  `||=`/`&&=`/`??=` (precedence, chained nullish values, short-circuit lazy
  right-hand sides, repeated assignments) matched Node 27/27; both operators
  were added in this pass. A 37-case probe for optional chaining (`?.` on
  properties, computed keys, calls, nested chains, missing properties, array
  and string methods, lazy skipped key/arguments) matched Node on 33; the four
  differences are function values stored in an object (`let o={f:()=>3}; o.f()`
  or `o?.f()`) hitting the existing engine error `readback incomplete: net not
  canonical`, which also fails without optional chaining. Optional chaining and
  tolerant missing-property reads were added in this pass.
  A 62-case probe covering templates, string/number methods, bitwise operators,
  `parseInt`/`parseFloat`/`Number`/`Boolean`/`isNaN`/`isFinite`, methods on
  arrays/objects, holes, spread and computed keys matched Node on 55; after
  adding array/object spread, computed object keys, array holes and a clean
  getter/setter refusal, it matched on 58. The remaining four differences are
  the shared `undefined`/`null` value (`str-at-oob`, `tpl-format`), structural
  equality of object/array records (`[] === []` is `true`; records are values,
  not references), `Array.from` with a map function (refused) and object key
  order (sorted, not insertion order). A 30-case spread/computed-key probe
  matched Node on all valid cases; two `[...nonIterable]` cases error on both
  sides with different error text. A 110-case probe covering number format,
  string/array/Math/Object/JSON/coercion edges had 85 exact matches; the other
  25 split into five harness output/escaping artifacts, two error-name text
  differences where both sides error, fourteen documented refusals (callback
  and mutating array methods, expression-form `sort`/`reverse`, object
  `toJSON`), three shared `undefined`/`null` results (`at` out of range,
  `JSON.stringify({a: undefined})`, `undefined + 1`) and one large-integer
  `parseInt` V8 rounding difference. Adding string/primitive
  `Object.keys`/`values`/`entries` and statement-level `sort()`/`reverse()`
  fixed those gaps; a follow-up 15-case probe confirmed matching values (12
  cases differ only by `dnx js eval` printing JSON strings raw) plus two
  expected refusals. A 32-case probe for statement-level property/index
  assignment (simple, computed, compound, logical, array extension, array
  `length`, `++`/`--`, string increments) matched Node on 29; the three
  differences are the documented shared `undefined`/`null` caveat
  (`a.length = 3` reads a missing slot as `null`), and the expected refusals
  for nested property assignment and captured-object mutation. A 26-case probe for Math/Number constants and
  `Number.isInteger`/`isSafeInteger`, `Object.hasOwn` on arrays,
  `Object.assign` from an array, JSON space strings and `Array.from` array-like
  objects matched Node on every supported case; tagged templates (`String.raw`)
  and `Set`/`new` are unsupported, and three probe strings with escaped quotes
  were rerun and matched.   A 19-case probe for statement-level array mutators
  (`pop`/`shift`/`unshift`/`splice`/`fill`, including negative indexes and
  repeated statements) and property `delete` (static, computed, missing key)
  matched Node on 17; the two differences are expected refusals: nested
  `delete o.a.x` and array `delete a[0]`. A 41-case probe for `Object` statics,
  `Array(...)`, `copyWithin` and remaining string/array methods matched Node
  on 26; after adding `Array(...)`, `Object.getOwnPropertyNames`, array-target
  `Object.assign` and statement-level `copyWithin`, all 26 supported cases
  match. The other 15 are documented refusals or unsupported constructs:
  `Object.getPrototypeOf`,
  `flatMap`, `match`, `normalize`, `reduceRight`, `findLast`, regexp literals,
  `JSON.parse` reviver (null/undefined now accepted), and clean method refusals for
  `toLocaleLowerCase`/`isWellFormed`/`toWellFormed`; `Object.freeze`/`seal`/
  `isFrozen`/`isSealed` were added in a later pass. Method calls that name a
  known unsupported JS method now fail at lowering with a `method ... is not
  supported` message instead of reaching the runtime and failing with a net
  readback error. A 76-case probe for `typeof`, string/array/number/JSON/object
  methods, operators, switch, do-while and closures matched Node on 70; after
  adding `typeof` for unbound identifiers and known globals and array replacers
  for `JSON.stringify`, the remaining six differences are two error-text
  differences where both sides error, a refused function replacer, a refused
  `break` in a loop, and a refused captured-variable mutation. A follow-up
  37-case probe for those two features plus `in` matched Node on 34; the three
  differences are the shared null/undefined `typeof` caveat and two `in` error
  texts where both sides error. A 61-case probe for `Object.freeze`/`seal`/
  `isFrozen`/`isSealed`, a `null` reviver, prototypes, number statics, strings,
  arrays, `Object` statics, JSON, `Math` and a `for…of` loop with a method call
  matched Node on 49 after adding `Object.freeze`/`seal`/`isFrozen`/`isSealed`
  (with statement rebinding and mutation guards), ignoring a `null`/`undefined`
  `JSON.parse` second argument, and inlining single-use primitive-call bindings
  inside loop bodies; a later pass that added `Object.defineProperty` brings
  the same probe to 51. The remaining ten differences are the expected
  error-text difference on a frozen `push` (both error), three
  `Object.getPrototypeOf` cases (unimplemented), regexp literals, `findLast`,
  the shared null/undefined `JSON.stringify(undefined)` and
  `JSON.stringify(fn)` output, `Math.random`, and spread call arguments. A follow-up 47-case
  probe for nested `for…of`, `break`/`continue`, `Object.defineProperty`/
  `defineProperties`/`getOwnPropertyDescriptor`/`preventExtensions`/
  `isExtensible`/`create`, `valueOf`, prototypes, labels, assignment chains,
  rest parameters, closure capture and shared/mutual recursion matched Node on
  33 after adding the data-descriptor statics, `Object.create(null)`, `valueOf`,
  in-place lowering for non-hoisted function declarations with closure capture,
  and chained assignment statements. The remaining 14 differences are expected
  refusals or unsupported constructs: nested `for…of` over a variable (unknown
  length), `break`/`continue` in loops, labels, rest parameters, object methods
  and accessors, `Object.create` with a prototype, `Object.getPrototypeOf`,
  and mutual recursion. Remaining measured differences: `fib(10)` and multi-argument/recursive or
  repeated switch calls in one expression hit `LO path depth exceeded (>384)`;
  nested loops and loops with a mutating `if` hang; loops with a mutating
  `switch` hang; `break` in loops and `continue` are refused; update
  expressions are only accepted as statements (including statement-level
  property/index assignment and update on a bound variable); mutation of a
  captured variable or captured object property is refused; nested property
  assignment is refused; mutually recursive hoisted functions are refused; `for…of` over
  an unknown-length iterable is refused; array callback methods
  (`map`/`filter`/`find`/`findIndex`/`some`/`every`/`reduce`/`forEach`) are
  refused because the engine path-depth limit breaks recursive IR loops over
  dynamic arrays, object methods and function fields stored in objects,
  `try`/`catch`, and `Date` are unsupported; object/array spread in call
  arguments (`f(...xs)`), nested/array/expression `delete`, labels and object
  getters/setters are refused or unsupported;
  `if`/`switch` statements as script completions return the shared null value.

## 7. Cross-Plan Compatibility & Architecture Alignment (2026-12-29)

1. **Single shared Δ-Net engine ([`PLAN_avm_pkg.md`](PLAN_avm_pkg.md) `§12` & [`../unfer/PLAN_ULTRAFINITIST_LIQUID_COMPILER.md`](../unfer/PLAN_ULTRAFINITIST_LIQUID_COMPILER.md) `UL7b`):**
   `crates/dnx-js` emits `dnx_ast::Ast` into `dnx-elab` → `dnx-core` → `dnx-read`
   (never duplicating a custom interaction-net reducer inside `australVM`),
   complementing `../unfer/logos` CoreIR/DeltaNet + `dnx-verify`
   (`PLAN_avm_pkg.md §12 M1–M3` **CLOSED / FROZEN**, `M4` built at 227 selftest
   rows). *(Verified 2026-12-30: `crates/dnx-js` — `oxc_* 0.56` +
   `dnx-{ast,core,elab,lang,prim,read}`, `src/{ir,lower,backend,runtime,lib}.rs`,
   52 tests in `tests/lower.rs` (measured 2026-12-30), and the `dnx js` CLI in
   `crates/dnx/src/main.rs` — is present on `` `../dnx/` `` `main` at
   `caea10d` (fast-forward merged from `origin/feat/dnx-verify`).)*
   The measured `dnx-core` cyclic-`Fix` / LO path-depth (>384) and mutating-branch
   limits recorded in §6 remain active engine boundaries.
2. **WASM/WASI-analogous `cap-std` split & isolation boundary ([`PLAN_umbrella_production.md`](PLAN_umbrella_production.md) & [`plan_lfi.md`](plan_lfi.md)):**
   `dnx-js` runs out-of-process inside the `dnx` CLI/evaluator and is **never
   linked** into `safestos/cranelift`, `safestos/adapter-rt` (`U10b`), or
   `safestos/pkg`. Its `dnx.effect` (`Ast::Perform`) boundary mirrors AustralVM's
   explicit capability discipline; any JS/TS-derived compute deployed into
   AustralVM runtime enters strictly as verified `.avm` **v3** cells
   (`lfi-verify` `LFI-4003` + `load_with_bti` `LFI-4002` + L3/L5 Non-Elision +
   `EX7d` root-only transitive `Grant { via }` & `allow_callbacks`) calling host
   `cap-std` verbs (`scripts/capstd-probe`). `U31`/`U32` remain descoped and all
   Bend-language plans remain paused.
3. **Linearity, guaranteed TCO, & verification ([`extended.md`](extended.md) `EX1`–`EX8` & read-only `` `../blood/` ``, `` `../rattle/` ``, `` `../Vx/` ``):**
   `dnx-js` enforces explicit `Era`/`Rep` linearity wrappers and refuses shared
   mutable aliasing (`LowerError::ImpureMutation`), while `dnx-core`'s cyclic
   `Fix` still hits LO path-depth / mutating-branch limits. By contrast,
   `australVM` achieves guaranteed TCO (`safestos/cranelift/src/cps.rs`
   `emit_return_call` + `self_tail_target`) via strict linear types + closed
   lexical borrow regions with zero implicit drop glue ([`extended.md`](extended.md)
   `§2.8b`), alongside `EX6` hardware bounds and implemented `EX7`–`EX8`
   hardening and incremental compilation. `` `../blood/` ``, `` `../rattle/` ``,
   and `` `../Vx/` `` stay strictly read-only architectural references.
4. **Symbolic rewriting & Android host separation ([`PLAN_egison.md`](PLAN_egison.md), [`../suzuri/PLAN_termux_avm_pkg.md`](../suzuri/PLAN_termux_avm_pkg.md), & [`../suzuri/composer.md`](../suzuri/composer.md)):**
   `dnx-js` never duplicates [`PLAN_egison.md`](PLAN_egison.md)'s native Austral
   Egison matcher/rewriter (`E0`–`E7`/`EX4b`) and is **never linked** into
   Suzuri's Android APKs (`app.suzuri` / `app.suzuri.composer`, preserving
   zero-blob `G8`, zero Typst `G11`, **N8** zero solver linkage, and the
   36–38 MB Tier-0 PSS envelope).
