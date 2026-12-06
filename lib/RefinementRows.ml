(* RefinementRows.ml — UL5's row producers (P1 and P2 now; P4/P5 as they land).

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

type literal_env = (string * int64) list

(* The CPS spills both endpoints into temporaries (`let _t141 = 10; ... while
   (i <= _t141)`), and the induction variable itself is a let-bound alias
   (`let i = _t140`), so a literal is whatever a chain of such bindings ends at.
   A name bound to anything else — a parameter, a call — is *not* a literal and
   is dropped, which is what makes a runtime bound produce no row. *)
let resolve (env: literal_env) (e: CpsGen.cps_expr) : int64 option =
  match e with
  | CpsGen.IntLit n -> Some n
  | CpsGen.Var name -> List.assoc_opt name env
  | _ -> None

let bind (env: literal_env) (name: string) (value: CpsGen.cps_expr) : literal_env =
  match resolve env value with
  | Some n -> (name, n) :: List.remove_assoc name env
  | None -> List.remove_assoc name env

(* Threads the literals a function has bound so far: `Block (first, second)` walks
   `first` and then `second` under what `first` established, which is how
   `one = 0; one = 1` ends with `one` equal to 1. *)
let rec walk (step_max: int option) (label: string)
    (env: literal_env) (acc: Yojson.Basic.t list ref) (s: CpsGen.cps_stmt) : literal_env =
  match s with
  | CpsGen.Skip | CpsGen.Store (_, _) | CpsGen.Discard _ | CpsGen.Return _ -> env
  | CpsGen.Assign (name, value) -> bind env name value
  | CpsGen.Let (name, value, body) ->
      walk step_max label (bind env name value) acc body
  | CpsGen.Block (first, second) ->
      walk step_max label (walk step_max label env acc first) acc second
  | CpsGen.If (_, then_branch, else_branch) ->
      ignore (walk step_max label env acc then_branch);
      ignore (walk step_max label env acc else_branch);
      env
  | CpsGen.Match (_, cases, default) ->
      List.iter (fun (_, branch) -> ignore (walk step_max label env acc branch)) cases;
      ignore (walk step_max label env acc default);
      env
  | CpsGen.While (condition, body) -> (
      let counted =
        match condition with
        | CpsGen.CmpLte (induction, bound) -> (
            match resolve env induction, resolve env bound with
            | Some lo, Some hi -> Some (induction, lo, hi, Int64.succ (Int64.sub hi lo))
            | _ -> None)
        | CpsGen.CmpLt (induction, bound) -> (
            match resolve env induction, resolve env bound with
            | Some lo, Some hi -> Some (induction, lo, hi, Int64.sub hi lo)
            | _ -> None)
        | _ -> None
      in
      (match counted with
       | Some (induction, lo, hi, raw) ->
           (* A loop whose bound is already passed runs zero times: the count is a
              number, and it cannot be negative. *)
           let iterations = if Int64.compare raw 0L < 0 then 0L else raw in
           let name =
             match induction with CpsGen.Var name -> name | _ -> "<induction>"
           in
           let int64_to_int n =
             if Int64.compare n (Int64.of_int max_int) > 0 then max_int
             else Int64.to_int n
           in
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
             :: !acc;
           let body_env =
             match induction with CpsGen.Var name -> List.remove_assoc name env | _ -> env
           in
           ignore (walk step_max label body_env acc body);
           env
       | None ->
           ignore (walk step_max label env acc body);
           env))

let loop_rows ?step_max ?module_name (funcs: CpsGen.function_def list)
  : Yojson.Basic.t list =
  let acc = ref [] in
  List.iter
    (fun (f: CpsGen.function_def) ->
      let label =
        match module_name with
        | Some m -> m ^ "." ^ f.CpsGen.name
        | None -> f.CpsGen.name
      in
      ignore (walk step_max label [] acc f.CpsGen.body))
    funcs;
  List.rev !acc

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

let rec releases (acc: (string * string) list ref) (s: CpsGen.cps_stmt) : unit =
  match s with
  | CpsGen.Discard (CpsGen.App (free, [ CpsGen.Var value ])) when is_release_symbol free ->
      acc := (value, free) :: !acc
  | CpsGen.Block (first, second) ->
      releases acc first;
      releases acc second
  | CpsGen.Let (_, _, body) -> releases acc body
  | CpsGen.While (_, body) -> releases acc body
  | CpsGen.If (_, then_branch, else_branch) ->
      releases acc then_branch;
      releases acc else_branch
  | CpsGen.Match (_, cases, default) ->
      List.iter (fun (_, branch) -> releases acc branch) cases;
      releases acc default
  | CpsGen.Skip | CpsGen.Assign _ | CpsGen.Store _ | CpsGen.Discard _ | CpsGen.Return _ -> ()

(* One row per (function, released value), in the order the lowering emits them.
   A value released at two sites is reported with `edges = 2` and `settled:
   false`: a settled row has one edge, so the script refuses that row instead of
   pairing one consumption with two releases. A value with no release produces
   no row — it is not a settled row's counterexample but simply not this
   clause's subject. *)
let release_rows ?module_name (funcs: CpsGen.function_def list)
  : Yojson.Basic.t list =
  List.concat_map
    (fun (f: CpsGen.function_def) ->
      let label =
        match module_name with
        | Some m -> m ^ "." ^ f.CpsGen.name
        | None -> f.CpsGen.name
      in
      let sites = ref [] in
      releases sites f.CpsGen.body;
      let sites = List.rev !sites in
      let values =
        List.fold_left
          (fun acc (value, _) -> if List.mem value acc then acc else acc @ [ value ])
          [] sites
      in
      List.map
        (fun value ->
          let symbols =
            List.filter_map
              (fun (v, symbol) -> if String.equal v value then Some symbol else None)
              sites
          in
          let edges = List.length symbols in
          `Assoc
            [ ("clause", `String "P2");
              ("value", `String (label ^ " " ^ value));
              ("release", `String (List.hd symbols));
              ("edges", `Int edges);
              ("settled", `Bool (edges = 1)) ])
        values)
    funcs

(* One rows document: the placement plan's rows plus these. The merge is over
   JSON rather than over the plan, so this module needs no dependency on
   `HardwareBoundsGate` (which lives above this library) and the caller decides
   which plan the rows describe. `releases` is optional so a caller that reports
   only loops (the `LoopRows` instance) cannot silently claim a P2 row. *)
let merge ?releases (plan_rows: Yojson.Basic.t) (loops: Yojson.Basic.t list)
  : Yojson.Basic.t =
  match plan_rows with
  | `Assoc fields ->
      let fields = ("loops", `List loops) :: List.remove_assoc "loops" fields in
      let fields =
        match releases with
        | Some rows -> ("releases", `List rows) :: List.remove_assoc "releases" fields
        | None -> List.remove_assoc "releases" fields
      in
      `Assoc fields
  | other -> other
