(* RefinementRows.ml — UL5's row producers (P1 now; P2/P4/P5 as they land).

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

(* One rows document: the placement plan's rows plus these. The merge is over
   JSON rather than over the plan, so this module needs no dependency on
   `HardwareBoundsGate` (which lives above this library) and the caller decides
   which plan the rows describe. *)
let merge (plan_rows: Yojson.Basic.t) (loops: Yojson.Basic.t list) : Yojson.Basic.t =
  match plan_rows with
  | `Assoc fields -> `Assoc (("loops", `List loops) :: List.remove_assoc "loops" fields)
  | other -> other
