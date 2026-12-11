(* RefinementRows.ml — UL5's row producers (P1, P2 and P4 here; P5's bounds come
   from the Liquid leg, so its rows are shaped here and read there).

   `docs/UL5_REFINEMENT.md` §8 fixes the shape: MM0 has no induction, so the
   relation's universal statements cannot be the theorems; a build reports
   *rows* and `mm0/refinement_ledger.mm0` checks their arithmetic. `P3` and `P6`
   come from the placement plan (`HardwareBoundsGate.refinement_rows_json`);
   this module is where the rows that need the lowered code live.

   P1's row is `(measure, iterations, StepMax)`. The mono stage has no `MFor` —
   the frontend lifts `for i from A to B do s end` to a `while` whose guard is a
   spilled temporary, and `Totality` rule 1 reads the bound back out of the loop
   body. The CPS stage is different and simpler: the lowering keeps the
   comparison (`CpsLoopLowering`'s suite pins `CmpLte`, the inclusive endpoint)
   and the induction variable's literal initial value is a `Let`/`Assign` in the
   same function, so the count is a number when both endpoints are literals:

       for i from A to B   ==>   iterations = B - A + 1   (CmpLte, inclusive)
       for i from A to B   ==>   iterations = B - A       (CmpLt)

   A loop with a non-literal endpoint produces **no row**, deliberately: its
   bound is a runtime value, and a producer that rounded it up to the type's
   range would be certifying a claim nobody made. `StepMax` is the host's
   budget, a parameter for the same reason the compiler arena is — without one
   the row says `null` and `scripts/refinement-ledger-rows` refuses P1. *)

(* ── Completeness: what a row set is missing is itself a claim ────────────

   A producer that walks a function and reports what it found cannot tell a
   module with one loop from a module with two where the walk skipped a branch:
   both produce one row, and the row's own arithmetic holds. So every producer
   here reports a **denominator** as well — the subjects a plain traversal of
   the same tree found — and refuses to return rows that do not add up
   (`merge` re-checks that the rows it is handed match the denominator its
   producer declared). The denominator travels into the rows document as
   `coverage`, so a build that emits fewer rows than it accounted for is
   refused by `scripts/refinement-ledger-rows` too, not only at the call site
   that produced it.

   The two traversals are deliberately separate: the `count_*` walks below know
   only the statement shape, while the producers know literals, release suffixes
   and labels. A branch the producer forgets to descend into is then a mismatch,
   which is exactly the failure this catches.

   Each clause's denominator comes from one of those independent walks, never
   from the row list it accounts for:

   - P1: `count_loops` is `visited`, so `uncountable` is that walk's figure
     minus the rows, not the producer's own counter minus its own rows.
   - P2: `count_discards` is `sites`, so the release sites are what a walk
     that knows only the statement shape sees — a call the producer's suffix
     test matched is a site here too, and a materialised `Discard` it skipped
     (or invented) is refused before a row is stated.
   - P4: `population` reads the *build*, so a row is one function of the pass
     and a function the stripped build dropped is a short denominator of rows,
     not a smaller total only the downstream byte equality would notice.
   - P5: the denominator is the number of `§6` range goals the Liquid leg
     states (`~declared`), not the declarations the rows are shaped from, so a
     declaration the leg never stated cannot be reported as a row. *)

(* The producer's own denominator and rows. `rows` is what the ledger states;
   `coverage` is the arithmetic that says it is all of them. *)
type produced = { rows: Yojson.Basic.t list; coverage: Yojson.Basic.t }

exception Incomplete of string

(* What a loop endpoint resolves to. `Lit` is a number and gets the literal
   row; `Sym` is a name the lowering never assigned a literal — a parameter, or
   a temporary standing for one — and gets a *symbolic* row (`iterations = n`,
   `measure = n + 1`). Reaching this through the alias chain is what makes the
   symbolic form the source's own bound rather than a CPS temporary: `_t141`
   alone would name a variable nobody can read. *)
type bound = Lit of int64 | Sym of string

type literal_env = (string * bound) list

(* The CPS spills both endpoints into temporaries (`let _t141 = 10; ... while
   (i <= _t141)`), and the induction variable itself is a let-bound alias
   (`let i = _t140`), so a literal is whatever a chain of such bindings ends at.
   A name bound to a call is dropped (no bound at all): its value is a runtime
   result, and this walk does not model it. *)
let resolve_bound (env: literal_env) (e: CpsGen.cps_expr) : bound option =
  match e with
  | CpsGen.IntLit n -> Some (Lit n)
  | CpsGen.Var name -> (
      match List.assoc_opt name env with
      | Some b -> Some b
      | None -> Some (Sym name))
  | _ -> None

let resolve (env: literal_env) (e: CpsGen.cps_expr) : int64 option =
  match resolve_bound env e with Some (Lit n) -> Some n | _ -> None

let bind (env: literal_env) (name: string) (value: CpsGen.cps_expr) : literal_env =
  match resolve_bound env value with
  | Some b -> (name, b) :: List.remove_assoc name env
  | None -> List.remove_assoc name env

(* The independent traversal: statement shape only, no literal environment and
   no release-symbol test. It exists to disagree with the producers, so it
   deliberately knows nothing about what makes a row. *)
let rec count_loops (s: CpsGen.cps_stmt) : int =
  match s with
  | CpsGen.While (_, body) -> 1 + count_loops body
  | CpsGen.Block (first, second) -> count_loops first + count_loops second
  | CpsGen.If (_, then_branch, else_branch) ->
      count_loops then_branch + count_loops else_branch
  | CpsGen.Match (_, cases, default) ->
      List.fold_left
        (fun n (_, branch) -> n + count_loops branch)
        (count_loops default) cases
  | CpsGen.Let (_, _, body) -> count_loops body
  | CpsGen.Skip | CpsGen.Assign _ | CpsGen.Store _ | CpsGen.Discard _
  | CpsGen.Return _ -> 0

let rec count_discards (s: CpsGen.cps_stmt) : int =
  match s with
  | CpsGen.Discard _ -> 1
  | CpsGen.Block (first, second) -> count_discards first + count_discards second
  | CpsGen.If (_, then_branch, else_branch) ->
      count_discards then_branch + count_discards else_branch
  | CpsGen.Match (_, cases, default) ->
      List.fold_left
        (fun n (_, branch) -> n + count_discards branch)
        (count_discards default) cases
  | CpsGen.Let (_, _, body) -> count_discards body
  | CpsGen.While (_, body) -> count_discards body
  | CpsGen.Skip | CpsGen.Assign _ | CpsGen.Return _ | CpsGen.Store _ -> 0

let count_loops_of (funcs: CpsGen.function_def list) : int =
  List.fold_left (fun n (f: CpsGen.function_def) -> n + count_loops f.CpsGen.body) 0 funcs

let count_discards_of (funcs: CpsGen.function_def list) : int =
  List.fold_left
    (fun n (f: CpsGen.function_def) -> n + count_discards f.CpsGen.body) 0 funcs

(* P4's population: the functions a pass's artifact carries, in build order.
   Read from the build's function list, not from the rows — `serialize_functions`
   writes every function it is handed, so a build with n functions has n
   subjects, and two builds that disagree about their population are not the
   same build to compare. A pass with nothing to serialize is the empty list,
   which is a population of zero rather than an absent denominator. *)
let population (funcs: CpsGen.function_def list) : string list =
  List.map (fun (f: CpsGen.function_def) -> f.CpsGen.name) funcs

(* What a walk is expected to have visited, for the message a mismatch produces. *)
let incomplete what seen expected : 'a =
  raise
    (Incomplete
       (Printf.sprintf
          "the %s walk visited %d of the %d the statement tree has: the rows \
           would be missing subjects it never descended into" what seen expected))

(* Threads the literals a function has bound so far: `Block (first, second)` walks
   `first` and then `second` under what `first` established, which is how
   `one = 0; one = 1` ends with `one` equal to 1. *)
let rec walk (step_max: int option) (label: string)
    (env: literal_env) (acc: Yojson.Basic.t list ref)
    (seen_loops: int ref) (seen_discards: int ref) (s: CpsGen.cps_stmt) : literal_env =
  match s with
  | CpsGen.Skip | CpsGen.Store (_, _) | CpsGen.Return _ -> env
  | CpsGen.Discard _ ->
      incr seen_discards;
      env
  | CpsGen.Assign (name, value) -> bind env name value
  | CpsGen.Let (name, value, body) ->
      walk step_max label (bind env name value) acc seen_loops seen_discards body
  | CpsGen.Block (first, second) ->
      walk step_max label
        (walk step_max label env acc seen_loops seen_discards first)
        acc seen_loops seen_discards second
  | CpsGen.If (_, then_branch, else_branch) ->
      ignore (walk step_max label env acc seen_loops seen_discards then_branch);
      ignore (walk step_max label env acc seen_loops seen_discards else_branch);
      env
  | CpsGen.Match (_, cases, default) ->
      List.iter
        (fun (_, branch) ->
          ignore (walk step_max label env acc seen_loops seen_discards branch))
        cases;
      ignore (walk step_max label env acc seen_loops seen_discards default);
      env
  | CpsGen.While (condition, body) ->
      incr seen_loops;
      (
      let counted =
        match condition with
        | CpsGen.CmpLte (induction, bound) -> (
            match resolve env induction, resolve_bound env bound with
            | Some lo, Some (Lit hi) ->
                Some (induction, lo, `Lit hi, Int64.succ (Int64.sub hi lo))
            | Some lo, Some (Sym name) ->
                (* `for i from A to n` runs `n - A + 1`: one symbol, one offset,
                   and the offset is what the row states. *)
                Some (induction, lo, `Sym name, Int64.succ (Int64.neg lo))
            | _ -> None)
        | CpsGen.CmpLt (induction, bound) -> (
            match resolve env induction, resolve_bound env bound with
            | Some lo, Some (Lit hi) ->
                Some (induction, lo, `Lit hi, Int64.sub hi lo)
            | Some lo, Some (Sym name) ->
                Some (induction, lo, `Sym name, Int64.neg lo)
            | _ -> None)
        | _ -> None
      in
      let name =
        match counted with
        | Some (CpsGen.Var n, _, _, _) -> n
        | _ -> "<induction>"
      in
      let int64_to_int n =
        if Int64.compare n (Int64.of_int max_int) > 0 then max_int
        else Int64.to_int n
      in
      (match counted with
       | Some (_, lo, `Lit hi, raw) ->
           (* A loop whose bound is already passed runs zero times: the count is a
              number, and it cannot be negative. *)
           let iterations = if Int64.compare raw 0L < 0 then 0L else raw in
           acc :=
             `Assoc
               [ ("clause", `String "P1");
                 ("loop", `String (label ^ " " ^ name));
                 ("from", `Int (int64_to_int lo));
                 ("to", `Int (int64_to_int hi));
                 ("iterations", `Int (int64_to_int iterations));
                 (* One iteration spends one unit of the measure, so the measure is
                    one more than the count — the premise
                    `p1_the_iterations_are_within_measure` takes. *)
                 ("measure", `Int (int64_to_int (Int64.succ iterations)));
                 ( "step_max",
                   match step_max with Some budget -> `Int budget | None -> `Null )
               ]
             :: !acc
       | Some (_, lo, `Sym symbol, offset) when Int64.compare offset 0L >= 0 ->
           (* A runtime bound states a *symbolic* count rather than no row: the
              form is `iterations = n + k`, `measure = n + k + 1` in the same
              symbol, so the measure premise is still an identity of the form,
              and `scripts/refinement-ledger-rows` re-checks the offset
              relation. Only nonnegative forms are stated: `n - 3` is negative
              for small `n`, and the loop would then run zero times, which is
              not the form this row claims. `step_max` is absent on purpose —
              comparing a symbolic measure with a constant is the numeric
              check, so a symbolic row does not claim it. *)
           let sym = Int64.to_int offset in
           acc :=
             `Assoc
               [ ("clause", `String "P1");
                 ("loop", `String (label ^ " " ^ name));
                 ("from", `Int (int64_to_int lo));
                 ("to", `String symbol);
                 ( "iterations",
                   `Assoc [ ("var", `String symbol); ("offset", `Int sym) ] );
                 ( "measure",
                   `Assoc
                     [ ("var", `String symbol); ("offset", `Int (sym + 1)) ] );
                 ("symbolic", `Bool true) ]
             :: !acc
       | _ -> ());
      (match counted with
       | Some (CpsGen.Var _ as induction, _, _, _) ->
           let body_env = List.remove_assoc name env in
           ignore (walk step_max label body_env acc seen_loops seen_discards body);
           ignore induction;
           env
       | Some _ | None ->
           ignore (walk step_max label env acc seen_loops seen_discards body);
           env))

let loop_rows ?step_max ?module_name (funcs: CpsGen.function_def list)
  : produced =
  let acc = ref [] and seen_loops = ref 0 and seen_discards = ref 0 in
  List.iter
    (fun (f: CpsGen.function_def) ->
      let label =
        match module_name with
        | Some m -> m ^ "." ^ f.CpsGen.name
        | None -> f.CpsGen.name
      in
      ignore (walk step_max label [] acc seen_loops seen_discards f.CpsGen.body))
    funcs;
  let visited = count_loops_of funcs in
  if !seen_loops <> visited then incomplete "loop" !seen_loops visited;
  let rows = List.rev !acc in
  let produced = List.length rows in
  let symbolic =
    List.fold_left
      (fun n row ->
        match row with
        | `Assoc fields when List.mem_assoc "symbolic" fields -> n + 1
        | _ -> n)
      0 rows
  in
  (* A loop whose endpoints resolve to no form at all (a call's result, or a
     symbolic start) has no row *by design*; the denominator says how many the
     independent walk saw, so the shortfall is a stated figure rather than an
     absent one — and the producer's own counter cannot make it agree with
     itself, because `visited` is not its. `symbolic` is the part of `rows`
     whose count is a form rather than a number, stated separately so the
     numeric rows are still countable. *)
  { rows;
    coverage =
      `Assoc
        [ ( "loops",
            `Assoc
              [ ("visited", `Int visited);
                ("rows", `Int produced);
                ("uncountable", `Int (visited - produced));
                ("symbolic", `Int symbolic) ] ) ] }

(* ── P2: the target edge count ────────────────────────────────────────────

   P2's row is the *target* half of the pairing: how many release edges the
   lowering emitted for one live value. The lowering writes a release as
   `Discard (App (free, [Var value]))` — `Compiler_cps`'s two release sites (the
   `match` on a checked-adapter union and the caller-side release after a
   cross-module call) — so the edge is a statement in the CPS and counting it
   costs a walk, not a second reading of the types. The source half (`uses`) is
   `linearity_certificate.mm0`'s timeline; this module reports the target's.

   The release symbols are the two the frontend derives: a checked adapter's
   `<symbol>__free` (`Compiler_cps.checked_option_of`) and an imported handle's
   `<target>__dispose` (`TypingPass.handle_dispose_symbol`). The suffix is what
   tells a release from every other discarded single-argument call (`log(x);`
   as a statement is `Discard (App ("log", [Var "x"]))` too), so the walk
   matches the suffix rather than the shape alone. *)

let is_release_symbol (name: string): bool =
  let ends_with suffix =
    let n = String.length name and m = String.length suffix in
    n >= m && String.sub name (n - m) m = suffix
  in
  ends_with "__free" || ends_with "__dispose"

let rec releases ?(sites: int ref option) (acc: (string * string) list ref)
    (s: CpsGen.cps_stmt) : unit =
  let bump () = match sites with Some r -> incr r | None -> () in
  match s with
  | CpsGen.Discard (CpsGen.App (free, [ CpsGen.Var value ])) when is_release_symbol free ->
      bump ();
      acc := (value, free) :: !acc
  | CpsGen.Discard _ ->
      bump ()
  | CpsGen.Block (first, second) ->
      releases ?sites acc first;
      releases ?sites acc second
  | CpsGen.Let (_, _, body) -> releases ?sites acc body
  | CpsGen.While (_, body) -> releases ?sites acc body
  | CpsGen.If (_, then_branch, else_branch) ->
      releases ?sites acc then_branch;
      releases ?sites acc else_branch
  | CpsGen.Match (_, cases, default) ->
      List.iter (fun (_, branch) -> releases ?sites acc branch) cases;
      releases ?sites acc default
  | CpsGen.Skip | CpsGen.Assign _ | CpsGen.Store _ | CpsGen.Return _ -> ()

(* One row per (function, released value), in the order the lowering emits them.
   A value released at two sites is reported with `edges = 2` and `settled:
   false`: a settled row has one edge, so the script refuses that row instead of
   pairing one consumption with two releases. A value with no release produces
   no row — it is not a settled row's counterexample but simply not this
   clause's subject. *)
let release_rows ?module_name
    ?(consumed: (string * string * int) list option)
    (funcs: CpsGen.function_def list) : produced =
  let sites = ref 0 in
  let rows =
  List.concat_map
    (fun (f: CpsGen.function_def) ->
      let label =
        match module_name with
        | Some m -> m ^ "." ^ f.CpsGen.name
        | None -> f.CpsGen.name
      in
      let found = ref [] in
      releases ~sites found f.CpsGen.body;
      let found = List.rev !found in
      let values =
        List.fold_left
          (fun acc (value, _) -> if List.mem value acc then acc else acc @ [ value ])
          [] found
      in
      List.map
        (fun value ->
          let symbols =
            List.filter_map
              (fun (v, symbol) -> if String.equal v value then Some symbol else None)
              found
          in
          let edges = List.length symbols in
          (* The source half, when the caller has one: `Compiler_cps` records
             the source variable each release edge frees, and the linearity
             ledger's timelines are the certificate that says that variable is
             consumed exactly once. Both halves are stated on the row, and a
             release without a source consumption — or a variable the ledger
             never saw — is refused here rather than shipped as a pairing
             nobody checked. *)
          let origin, source =
            match consumed with
            | None -> (None, [])
            | Some set -> (
                match
                  Compiler_cps.release_origin
                    ~function_name:f.CpsGen.name ~value
                with
                | None ->
                    raise
                      (Incomplete
                         (Printf.sprintf
                            "the lowering releases %s.%s but recorded no source \
                             variable for it: the target edge has no source half \
                             to pair with" label value))
                | Some var ->
                    (match
                       List.find_opt
                         (fun (fn, v, _) ->
                           String.equal fn f.CpsGen.name
                           && String.equal v var)
                         set
                     with
                     | None ->
                         raise
                           (Incomplete
                              (Printf.sprintf
                                 "the source ledger records no single consumption \
                                  of %s in %s, yet the lowering releases %s.%s: \
                                  the two halves of P2 disagree" var
                                 f.CpsGen.name label value))
                     | Some (_, _, uses) ->
                         (Some uses,
                          [ ("origin", `String var); ("uses", `Int uses) ])))
          in
          (* A settled row is one source consumption *and* one target edge:
             `edges = 1` alone would pair a release with no consumption. When
             no source half was requested the row keeps the target-only
             meaning it had (an unpaired edge is not a settled one, but this
             producer is not the one alleging the pairing). *)
          let settled =
            edges = 1
            && (match origin with Some uses -> uses = 1 | None -> true)
          in
          `Assoc
            ([ ("clause", `String "P2");
               ("value", `String (label ^ " " ^ value));
               ("release", `String (List.hd symbols));
               ("edges", `Int edges);
               ("settled", `Bool settled) ]
             @ source))
        values)
    funcs
  in
  let expected = count_discards_of funcs in
  if !sites <> expected then incomplete "release" !sites expected;
  let sites = expected in
  let produced = List.length rows in
  if produced > sites then
    raise
      (Incomplete
         (Printf.sprintf
            "the release rows name %d value(s) but the lowering emits %d release \
             site(s): a row was invented rather than measured" produced sites));
  let coverage =
    [ ("sites", `Int sites); ("rows", `Int produced) ]
    @ (match consumed with Some _ -> [ ("sources", `Int produced) ] | None -> [])
  in
  { rows; coverage = `Assoc [ ("releases", `Assoc coverage) ] }

(* ── P4: the erasure measurement, per pass and per function ───────────────

   P4's row is `(bytes, ghost_bytes)`: the bytes the build emits for one
   function, and the bytes the same build emits for it with the TRL-U
   annotations stripped. The statement is
   `bytes(compile s) = bytes(compile ⌊s⌋)` (§6.4), so the figures are two
   *serializations*, not two readings of the types: `CpsGen.serialize_functions`
   is the artifact the JIT decodes, so a row reporting its length is reporting
   what would run. `LiquidErasureTest` measures the same claim on whole builds;
   this is the same measurement taken per pass and per function, which is what
   lets the ledger's `p4_two_erased_passes_compose` telescope across a pass
   sequence instead of forcing a whole-program re-measurement.

   `pass` names the stage the two figures are taken at. Only a stage with a
   serialized artifact can have a row — the CPS is the layer where a type-level
   annotation would have to become a runtime value to survive — so a caller
   with no stripped build reports no row rather than an invented figure.

   The row set is per *function*, not per pass: one row per subject of the
   pass's population. A whole-pass row states one pair of totals, so a function
   the stripped build dropped only makes `ghost_bytes` smaller — an arithmetic
   mismatch the script would report as an annotation reaching codegen, which is
   not what happened. With a row per function, the dropped function is a short
   denominator at the row level: `population` sees two subjects annotated and
   one stripped, and the producer refuses before any figure is stated. *)

(* The build's total artifact. *)
let cps_bytes ~module_name (funcs: CpsGen.function_def list) : int =
  String.length (CpsGen.serialize_functions ~module_name funcs)

(* One function's share of that artifact: what a single-function build has over
   the empty one, so the header (magic, module name, function count) is counted
   once in the totals and not into every row. The rows then have to add back up
   to the build's figure, which is checked below. *)
let function_bytes ~module_name (f: CpsGen.function_def) : int =
  String.length (CpsGen.serialize_functions ~module_name [ f ])
  - String.length (CpsGen.serialize_functions ~module_name [])

let erasure_rows ~(module_name: string) ~(pass: string)
    ~(annotated: CpsGen.function_def list) ~(stripped: CpsGen.function_def list)
  : produced =
  (* One row per function of the pass, by construction: the measurement is the
     pair of per-function serializations. The denominator is `population`'s
     figure — read from the builds, not from the rows — so a function present in
     one build and not the other is refused here, and the two builds are only
     compared when they measure the same population (the totals of an empty
     build would be equal for the trivial reason, which is not a measurement). *)
  let annotated_population = population annotated in
  let stripped_population = population stripped in
  if annotated_population <> stripped_population then
    raise
      (Incomplete
         (Printf.sprintf
            "the %s pass has %d function(s) annotated [%s] but %d stripped \
             [%s]: the two figures do not measure the same population"
            pass (List.length annotated_population)
            (String.concat ", " annotated_population)
            (List.length stripped_population)
            (String.concat ", " stripped_population)));
  let measured =
    List.map2
      (fun (a: CpsGen.function_def) (s: CpsGen.function_def) ->
        (a, function_bytes ~module_name a, function_bytes ~module_name s))
      annotated stripped
  in
  let rows =
    List.map
      (fun ((a: CpsGen.function_def), bytes, ghost_bytes) ->
        `Assoc
          [ ("clause", `String "P4");
            ("value", `String (module_name ^ "." ^ a.CpsGen.name));
            ("pass", `String pass);
            ("bytes", `Int bytes);
            ("ghost_bytes", `Int ghost_bytes) ])
      measured
  in
  (* The rows have to account for the whole artifact: the header plus every
     function's share is the build's figure, so a function the serialization
     carries but the row set does not is refused rather than left out of the
     sum. *)
  let header = String.length (CpsGen.serialize_functions ~module_name []) in
  let summed pick =
    List.fold_left (fun n row -> n + pick row) 0 measured
  in
  let bytes = summed (fun (_, b, _) -> b) in
  let ghost_bytes = summed (fun (_, _, g) -> g) in
  if bytes + header <> cps_bytes ~module_name annotated
     || ghost_bytes + header <> cps_bytes ~module_name stripped then
    raise
      (Incomplete
         (Printf.sprintf
            "the %s pass's rows account for %d of the %d bytes it emits (%d \
             stripped of %d): a function the serialization carries has no row"
            pass bytes (cps_bytes ~module_name annotated) ghost_bytes
            (cps_bytes ~module_name stripped)));
  { rows;
    coverage =
      (if rows = [] then `Assoc []
       else
         `Assoc
           [ ( "erasures",
               `Assoc
                 [ ("pass", `String pass);
                   ("functions", `Int (List.length annotated_population));
                   ("rows", `Int (List.length rows)) ] ) ]) }

(* ── P5: the declared enclosure ───────────────────────────────────────────

   P5's row is `(lo, hi)`: the bounds the trusted edge declared for a value
   (§6.5). They are not computed here and must not be: the Liquid leg already
   states them as integer goals (`min(T) ≤ e ≤ max(T)`, `LiquidConstraints` $§6$),
   so the rows are those declarations read as data. `lo`/`hi` arrive as `Z.t`
   because a 64-bit type's bounds do not fit an OCaml `int`, and a bound that
   was rounded to fit would be a bound nobody declared. `origin` names where the
   declaration came from — `proved` for a range goal the Why3 leg discharges as
   an integer, `trusted:<edge>` for an enclosure inherited from a bridge edge
   such as `au_f64_add` — so the condition §6.5 puts on the row is written down
   in the row instead of assumed. *)

(* A bound as a decimal string: `Int64`'s lower bound is `-2^63`, which is not
   an OCaml `int`, and a bound rounded to fit would be a bound nobody declared.
   `Yojson.Basic` has no `Intlit`, so the row writes the exact decimal and
   `scripts/refinement-ledger-rows` parses it (Python's integers are
   unbounded); `mm0/rows/README.md` says so. *)
let z_json (z: Z.t) : Yojson.Basic.t = `String (Z.to_string z)

let enclosure_rows ~(origin: string) ~(declared: int)
    (ranges: (string * Z.t * Z.t) list) : produced =
  let rows =
    List.map
      (fun (label, lo, hi) ->
        `Assoc
          [ ("clause", `String "P5");
            ("value", `String label);
            ("lo", z_json lo);
            ("hi", z_json hi);
            ("origin", `String origin) ])
      ranges
  in
  (* The denominator is `declared` — the number of `§6` range goals the Liquid
     leg states, counted on the goal list rather than on the declarations these
     rows are shaped from — so a row for a declaration the leg never stated is
     refused here, and one it stated but no row reports is refused by `merge`.
     It is not `List.length rows`, which would agree with itself by
     construction. *)
  if List.length rows <> declared then
    raise
      (Incomplete
         (Printf.sprintf
            "the enclosure rows report %d value(s) but the Liquid leg states %d \
             \xc2\xa76 range goal(s): the row set and its denominator are not \
             the same set of declarations"
            (List.length rows) declared));
  { rows = rows;
    coverage =
      (if rows = [] then `Assoc []
       else `Assoc [ ("enclosures", `Assoc [ ("rows", `Int declared) ]) ]) }

(* One rows document: the placement plan's rows plus these. The merge is over
   JSON rather than over the plan, so this module needs no dependency on
   `HardwareBoundsGate` (which lives above this library) and the caller decides
   which plan the rows describe. Each producer's list is optional so a caller
   that reports only loops (the `LoopRows` instance) cannot silently claim a P2
   or P4 row by carrying an empty one. *)
(* The producer-side completeness check. A `produced` value pairs its rows with
   the denominator that says they are all of them; anything that filters,
   truncates or re-derives one without the other is refused here, before the
   document is written, instead of shipping a shorter row set that still adds
   up row by row. *)
let check_produced (what: string) (p: produced) : (string * Yojson.Basic.t) list =
  let emitted = List.length p.rows in
  match p.coverage with
  | `Assoc groups ->
      List.iter
        (fun (key, entry) ->
          match entry with
          | `Assoc fields -> (
              match List.assoc_opt "rows" fields with
              | Some (`Int counted) when counted = emitted -> ()
              | Some (`Int counted) ->
                  raise
                    (Incomplete
                       (Printf.sprintf
                          "the %s producer reports %d %s row(s) but handed over %d: \
                           a row set that is not all of them cannot be stated"
                          what counted key emitted))
              | _ ->
                  raise
                    (Incomplete
                       (Printf.sprintf "the %s producer's %s coverage has no row count"
                          what key)))
          | _ ->
              raise
                (Incomplete
                   (Printf.sprintf "the %s producer's %s coverage is not an object"
                      what key)))
        groups;
      groups
  | _ -> raise (Incomplete (Printf.sprintf "the %s producer reported no coverage" what))

(* P1's third denominator. `count_loops_of` is independent of the producing
   walk, but both walk the *CPS*: a lowering that never emitted a `for`/`while`
   gives the row set and its denominator the same shortfall, so the arithmetic
   closes while the build is missing a loop. The placement plan walks the
   monomorphic tree before the lowering (`HardwareBoundsGate`), so its loop
   count is the tree's own — and the two must agree. A plan that states no
   figure cannot anchor anything, so it is refused rather than left unchecked. *)
let loop_anchor (plan_rows: Yojson.Basic.t) : int =
  match plan_rows with
  | `Assoc fields -> (
      match List.assoc_opt "mono_loops" fields with
      | Some (`Int n) -> n
      | _ ->
          raise
            (Incomplete
               "the placement plan states no monomorphic loop count: the loop \
                denominator would be the CPS walk's own figure, which a \
                lowering that dropped a loop shortens together with the rows"))
  | _ ->
      raise
        (Incomplete
           "the placement rows are not an object, so they carry no monomorphic \
            loop count to anchor P1's denominator")

let merge ?releases ?erasures ?enclosures (plan_rows: Yojson.Basic.t)
    (loops: produced) : Yojson.Basic.t =
  let anchor = loop_anchor plan_rows in
  let groups = ref (check_produced "loop" loops) in
  (* The CPS walk and the monomorphic tree must have seen the same loops. This
     is the check the producer cannot make for itself: its rows and its own
     denominator move together, so only a walk from before the lowering can tell
     a module with one loop from a module whose second one was never emitted. *)
  (match List.assoc_opt "loops" !groups with
   | Some (`Assoc coverage) -> (
       match List.assoc_opt "visited" coverage with
       | Some (`Int visited) when visited = anchor -> ()
       | Some (`Int visited) ->
           raise
             (Incomplete
                (Printf.sprintf
                   "the loop walk visited %d loop(s) of the %d the monomorphic \
                    tree has: a lowering that dropped one shortens the rows and \
                    their denominator together, so the row set cannot be stated"
                   visited anchor))
       | _ ->
           raise
             (Incomplete
                "the loop producer's coverage carries no integer `visited` to \
                 anchor against the monomorphic tree"))
   | _ ->
       raise
         (Incomplete
            "the loop producer's coverage carries no `loops` denominator to \
             anchor against the monomorphic tree"));
  let put key value fields =
    match value with
    | Some p ->
        let groups' = check_produced key p in
        (* A producer that found no subject states that in its own coverage
           (when it has any); the document must not carry an empty row list for
           it, or `scripts/refinement-ledger-rows` reads the key as a reported
           group whose coverage is missing. *)
        if p.rows = [] then List.remove_assoc key fields
        else begin
          groups := groups' @ !groups;
          (key, `List p.rows) :: List.remove_assoc key fields
        end
    | None -> List.remove_assoc key fields
  in
  match plan_rows with
  | `Assoc fields ->
      let fields =
        ("loops", `List loops.rows) :: List.remove_assoc "loops" fields
      in
      let fields = put "releases" releases fields in
      let fields = put "erasures" erasures fields in
      let fields = put "enclosures" enclosures fields in
      (* The denominators travel with the rows, one entry per clause that
         produced any: a reader can then re-do this arithmetic without the
         producer, and `scripts/refinement-ledger-rows` does. P1's carries the
         monomorphic tree's figure as `mono`, so the *other* walk that anchored
         it is read back rather than trusted. *)
      let groups =
        List.map
          (fun (key, entry) ->
            match key, entry with
            | "loops", `Assoc coverage ->
                ("loops", `Assoc (coverage @ [ ("mono", `Int anchor) ]))
            | _ -> (key, entry))
          !groups
      in
      `Assoc
        (("coverage", `Assoc groups)
         :: List.remove_assoc "coverage" (List.remove_assoc "mono_loops" fields))
  | other -> other
