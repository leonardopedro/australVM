(*
   Part of the Austral project, under the Apache License v2.0 with LLVM Exceptions.
   See LICENSE file for details.

   SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
*)

(* avm-pkg spec task 2.1 (docs/pkg_manager_plan.md §3.1): the package
   totality pass. Package modules must be structurally terminating so a
   derivation cannot diverge inside the hermetic runner. This is an
   independent pass over the typed AST — spec §6.2 forbids touching the
   linear type checker (lib/Linear/) — and it only runs when the compiler
   is invoked with `--pkg-totality`, so ordinary compilation is untouched.

   v1 rules (PLAN_avm_pkg.md §5.1: sound over-approximations of the
   spec's three rules):

   1. No unbounded loop. `for` loops are bounded by construction. A
      `while` is admitted only as a counting loop with a literal upper
      bound — `while v < N` whose body increments `v` by a positive
      constant and ends by recomputing the guard (see the rule 1 section
      below) — because that is the induction-variable form whose bound
      this pass can prove. Every other `while` is rejected.

   2. No recursion *within the module*, with one exception: a function's
      direct self-call is admitted when it is *structurally descending*
      (see the rule 2 section below). Mutual recursion, a method
      self-call, and calls without evidence of descent are rejected.
      Cross-module recursion is impossible (Austral's module import graph
      is acyclic, so a function can only call functions in
      already-compiled modules or in its own module), which makes
      intra-module acyclicity sufficient for whole-program termination of
      the pure computation.

   3. No unmediated side effects or unprovable control flow: foreign
      function declarations and their import/export pragmas, the
      `Unsafe_Module` pragma, `@embed` expressions, function-pointer calls
      (`TFptrCall`), and dynamic method dispatch (`TVarMethodCall`) are
      all rejected because their targets/effects cannot be bounded here.

   Violations raise a normal compilation error (`Error.err`) naming the
   module, the construct, and the rule it broke. *)

open Identifier
open Common
open Id
open Stages.Tast
open Reporter
open Error

(* A call-graph node. Functions and instance methods share one namespace by
   tagging the underlying integer ids. *)
type node =
  | FunctionNode of int
  | MethodNode of int

let node_key (n: node): string =
  match n with
  | FunctionNode id -> "function#" ^ (string_of_int id)
  | MethodNode id -> "method#" ^ (string_of_int id)

let function_node (id: decl_id): node =
  match id with
  | Id.DeclId n -> FunctionNode n

let method_node (id: ins_meth_id): node =
  match id with
  | Id.InsMethId n -> MethodNode n

let violation (module_name: module_name) (rule: string) (detail: string): 'a =
  err ("Package totality violation in module `"
       ^ (mod_name_string module_name)
       ^ "` (" ^ rule ^ "): " ^ detail)

(* ── rule 1: bounded `while` ─────────────────────────────────────────

   The compiler lifts `while e do s end` to

       let t = e;
       while t do (s; t := e) end

   (`lib/LiftControlPass.ml`), so the guard is the *last* statement of the
   loop body and `TWhile`'s condition is only the spilled temporary. A
   package loop is admitted when that body is a counting loop:

   * the guard is `v < N` or `v <= N`, with `N` an integer literal or a
     variable of `v`'s type;
   * `v` has a fixed-width integer type whose range contains `N + step`
     (a literal bound); a variable bound needs the strict `<` and a step of
     exactly 1, because then the last iteration has `v < N <= max`, so
     `v + 1` cannot wrap whatever `N` is — with `<=` a bound at the type's
     maximum would wrap before the guard fails;
   * exactly one statement on the body's spine assigns `v`, and its value is
     `Austral.Pervasive::trappingAdd(v, k)` for a positive integer literal
     `k` — the shape `v := v + k` types to;
   * no other statement on the spine assigns `v`, binds a name `v`, or
     performs a store (`TAssign`), which could write `v` through a borrow;
     a variable bound is likewise not reassigned in the body, or the guard
     could be widened while the loop runs.

   Then `v` strictly increases every iteration, cannot wrap before the
   guard fails, and the loop stops when `v` reaches the bound: a variant
   toward a bound, not a guess. Everything else — a variable bound with
   `<=` or a step other than 1, a decrementing loop, a step not written as
   `v + k`, an increment inside a branch — stays rejected, and the message
   says which part failed. *)

(* Types are compared structurally through their sexp form: the same printed
   name can be a different instantiation, and a false "equal" would accept a
   descent or a bound that does not hold. *)
let same_type (a: Type.ty) (b: Type.ty): bool =
  Type.sexp_of_ty a = Type.sexp_of_ty b

let rec strip_casts (e: texpr): texpr =
  match e with
  | TCast (inner, _) -> strip_casts inner
  | _ -> e

let var_reference (e: texpr): (identifier * Type.ty) option =
  match strip_casts e with
  | TLocalVar (name, ty)
  | TTemporary (name, ty) ->
     Some (name, ty)
  | _ ->
     None

(* A value parameter is read as `TParamVar`, not `TLocalVar`: a bound supplied
   by the caller is the common shape of a variable-bound loop, so it has to be
   recognised here. *)
let bound_reference (e: texpr): (identifier * Type.ty) option =
  match strip_casts e with
  | TLocalVar (name, ty)
  | TTemporary (name, ty)
  | TParamVar (name, ty) ->
     Some (name, ty)
  | _ ->
     None

let integer_literal (e: texpr): Z.t option =
  match strip_casts e with
  | TIntConstant text ->
     (try Some (Z.of_string text) with _ -> None)
  | _ ->
     None

(* The largest value of a fixed-width integer type. `WidthByteSize` and
   `WidthIndex` depend on the machine, so a bound written in one of them is
   not statically known here. *)
let integer_max (ty: Type.ty): Z.t option =
  match ty with
  | Type.Integer (signedness, width) ->
     let bits =
       match width with
       | Type.Width8 -> Some 8
       | Type.Width16 -> Some 16
       | Type.Width32 -> Some 32
       | Type.Width64 -> Some 64
       | Type.WidthByteSize
       | Type.WidthIndex ->
          None
     in
     (match bits with
      | None -> None
      | Some b ->
         let two_to_b = Z.shift_left Z.one b in
         (match signedness with
          | Type.Unsigned -> Some (Z.pred two_to_b)
          | Type.Signed -> Some (Z.pred (Z.shift_left Z.one (b - 1)))))
  | _ ->
     None

(* The statements of a block, in order (`TBlock` is a pair, so a body is a
   right-nested tree of them). *)
let rec block_spine (s: tstmt) (acc: tstmt list): tstmt list =
  match s with
  | TBlock (_, a, b) -> block_spine a (block_spine b acc)
  | _ -> s :: acc

(* Does this statement assign (or re-declare) the local `name`? Conservative
   on purpose: a nested binding with the same name counts, because then the
   assignment no longer provably targets the induction variable. *)
let rec assigns_name (name: string) (s: tstmt): bool =
  let in_body = assigns_name name in
  match s with
  | TSkip _ ->
     false
  | TLet (_, _, n, _, body) ->
     ident_string n = name || in_body body
  | TDestructure (_, _, bindings, _, body) ->
     List.exists
       (fun (TypedBinding { name = bound; rename; _ }) ->
         ident_string bound = name || ident_string rename = name)
       bindings
     || in_body body
  | TAssign (_, _, _) ->
     false (* a store, not a rebinding: `has_store` handles it *)
  | TAssignVar (_, qid, _) ->
     ident_string (original_name qid) = name
  | TInitialAssign (qid, _) ->
     ident_string (original_name qid) = name
  | TIf (_, _, t, f) ->
     in_body t || in_body f
  | TCase (_, _, whens, _) ->
     List.exists (fun (TypedWhen (_, _, body)) -> in_body body) whens
  | TWhile (_, _, body) ->
     in_body body
  | TFor (_, n, _, _, body) ->
     ident_string n = name || in_body body
  | TBorrow { rename; body; _ } ->
     ident_string rename = name || in_body body
  | TBlock (_, a, b) ->
     in_body a || in_body b
  | TDiscarding _
  | TReturn _ ->
     false
  | TLetTmp (n, _, _) ->
     ident_string n = name
  | TAssignTmp (n, _) ->
     ident_string n = name

(* Any store at all: through a borrow, a store can reach a value the loop's
   variant depends on, and this pass does not track that aliasing. *)
let rec has_store (s: tstmt): bool =
  match s with
  | TAssign (_, _, _) ->
     true
  | TSkip _
  | TDiscarding _
  | TReturn _
  | TLetTmp _
  | TAssignTmp _
  | TAssignVar _
  | TInitialAssign _ ->
     false
  | TLet (_, _, _, _, body)
  | TDestructure (_, _, _, _, body)
  | TWhile (_, _, body)
  | TFor (_, _, _, _, body)
  | TBorrow { body; _ } ->
     has_store body
  | TIf (_, _, t, f) ->
     has_store t || has_store f
  | TCase (_, _, whens, _) ->
     List.exists (fun (TypedWhen (_, _, body)) -> has_store body) whens
  | TBlock (_, a, b) ->
     has_store a || has_store b

let bounded_while_violation (module_name: module_name) (detail: string): 'a =
  violation module_name "rule 1"
    ("`while` loop is not bounded: " ^ detail
     ^ " — a package `while` is admitted only as a counting loop ("
     ^ "`while v < N` whose body increments `v` by a positive constant "
     ^ "and ends by recomputing the guard; `N` may be a variable only "
     ^ "with a strict `<` and a step of 1)")

let check_bounded_while
      (module_name: module_name) (cond: texpr) (body: tstmt): unit =
  let reject (detail: string) = bounded_while_violation module_name detail in
  let items = Array.of_list (block_spine body []) in
  let count = Array.length items in
  if count = 0 then
    reject "the loop body is empty, so the guard is never recomputed";
  (* The guard is the last item when the loop's condition is the spilled
     temporary the parser produced; a directly-compared condition is the
     guard itself. *)
  let (guard, rest_count) =
    match cond, items.(count - 1) with
    | TTemporary (t, _), TAssignTmp (t2, g) when ident_string t = ident_string t2 ->
       (g, count - 1)
    | TComparison _, _ ->
       (cond, count)
    | _ ->
       reject
         "the loop body does not end by recomputing its guard from a comparison"
  in
  let (vname, vty, bound) =
    match guard with
    | TComparison ((LessThan | LessThanOrEqual as op), lhs, rhs) ->
       let (name, ty) =
         match var_reference lhs with
         | Some pair -> pair
         | None -> reject "the guard's left side is not a variable"
       in
       let bound =
         match integer_literal rhs with
         | Some n -> `Literal n
         | None ->
            (match bound_reference rhs with
             | Some (bname, bty) when same_type bty ty ->
                `Variable (bname, op)
             | Some _ ->
                reject
                  "the guard's upper bound has a different type than the induction variable"
             | None ->
                reject
                  "the guard's upper bound is neither an integer literal nor a variable")
       in
       (name, ty, bound)
    | _ ->
       reject "the guard is not a comparison `v < N` or `v <= N`"
  in
  (match bound with
   | `Literal n when Z.sign n < 0 -> reject "the guard's upper bound is negative"
   | _ -> ());
  let max_value =
    match integer_max vty with
    | Some m -> m
    | None ->
       reject
         "the induction variable is not a fixed-width integer (a machine-dependent width cannot bound a loop)"
  in
  let v = ident_string vname in
  (* Exactly one assignment to `v` on the spine, and nothing else that could
     rebind it. *)
  let increments = ref [] in
  for k = 0 to rest_count - 1 do
    match items.(k) with
    | TAssignVar (_, qid, _) when ident_string (original_name qid) = v ->
       increments := k :: !increments
    | TAssignTmp (n, _) when ident_string n = v ->
       increments := k :: !increments
    | _ -> ()
  done;
  let increment_index =
    match !increments with
    | [k] -> k
    | [] -> reject "the body never assigns the induction variable on its spine"
    | _ -> reject "the body assigns the induction variable more than once on its spine"
  in
  for k = 0 to rest_count - 1 do
    if k <> increment_index && (assigns_name v items.(k) || has_store items.(k)) then
      reject
        (Printf.sprintf
           "statement %d of the body can rebind or write `%s` besides the one increment"
           (k + 1) v)
  done;
  if has_store items.(increment_index) then
    reject "the increment is a store, not `v := v + k`";
  (* The assigned value must be `trappingAdd(v, k)` with k a positive literal.
     `v := v + k` types to a temporary holding that call, assigned next. *)
  let rhs =
    match items.(increment_index) with
    | TAssignVar (_, _, rhs)
    | TAssignTmp (_, rhs) ->
       rhs
    | _ ->
       reject "the induction variable's assignment has no value"
  in
  let rhs =
    match strip_casts rhs with
    | TTemporary (u, _) when increment_index > 0 ->
       (match items.(increment_index - 1) with
        | TLetTmp (bound_name, _, init) when ident_string bound_name = ident_string u ->
           init
        | _ -> rhs)
    | _ -> rhs
  in
  let step_call (qid: qident) (args: texpr list): Z.t =
    if mod_name_string (source_module_name qid) <> "Austral.Pervasive"
       || ident_string (original_name qid) <> "trappingAdd" then
      reject "the increment is not `v + k` (it is not `trappingAdd`)";
    match args with
    | [base; amount] ->
       (match var_reference base with
        | Some (n, ty) when ident_string n = v && same_type ty vty -> ()
        | _ ->
           reject
             "the increment's first operand is not the induction variable");
       (match integer_literal amount with
        | Some k when Z.sign k > 0 -> k
        | Some _ -> reject "the increment is not positive"
        | None -> reject "the increment is not an integer literal")
    | _ ->
       reject "the increment is not a two-operand `v + k`"
  in
  let step =
    match strip_casts rhs with
    | TFuncall (_, qid, args, _, _) ->
       step_call qid args
    | TMethodCall (_, qid, _, args, _, _) ->
       step_call qid args
    | _ ->
       reject "the increment is not `v := v + k`"
  in
  (match bound with
   | `Literal n ->
      if not (Z.leq (Z.add n step) max_value) then
        reject
          (Printf.sprintf
             "the bound plus the step (%s + %s) exceeds the type's maximum, so the increment could wrap before the guard fails"
             (Z.to_string n) (Z.to_string step))
   | `Variable (bname, op) ->
      if op <> LessThan then
        reject
          "a variable upper bound is admitted only with a strict `<` (with `<=` a bound at the type's maximum would wrap)";
      if not (Z.equal step Z.one) then
        reject "a variable upper bound is admitted only with a step of exactly 1";
      let b = ident_string bname in
      if b = v then
        reject "the guard compares the induction variable with itself";
      for k = 0 to rest_count - 1 do
        if assigns_name b items.(k) then
          reject
            (Printf.sprintf
               "the guard's upper bound `%s` is reassigned in the loop body, so it does not bound the iterations"
               b)
      done)

(* Pragma rule: package modules cannot perform unmediated I/O. Liquid
   contracts are pure specifications and are allowed. *)
let check_pragma (module_name: module_name) (fn_name: identifier) (p: pragma): unit =
  match p with
  | ForeignImportPragma _ ->
     violation module_name "rule 3"
       ("function `" ^ (ident_string fn_name)
        ^ "` has a Foreign_Import pragma: package modules may not perform unmediated I/O")
  | ForeignExportPragma _ ->
     violation module_name "rule 3"
       ("function `" ^ (ident_string fn_name)
        ^ "` has a ForeignExport pragma: package modules may not perform unmediated I/O")
  | UnsafeModulePragma ->
     violation module_name "rule 3"
       ("function `" ^ (ident_string fn_name)
        ^ "` carries the Unsafe_Module pragma: package modules must be safe")
  | RustOwnershipPragma _ ->
     violation module_name "rule 3"
       ("function `" ^ (ident_string fn_name)
        ^ "` is an `extern rust` foreign import: package modules may not perform unmediated I/O")
  | HandleOwnershipPragma _ ->
     violation module_name "rule 3"
       ("function `" ^ (ident_string fn_name)
        ^ "` imports an owned-value handle: package modules may not perform unmediated I/O")
  | LiquidPragma _ ->
     ()

(* Collect the call-graph edges of one expression, rejecting the constructs
   of rule 3 on sight. *)
let rec expr_edges (module_name: module_name) (e: texpr): node list =
  match e with
  | TNilConstant
  | TBoolConstant _
  | TIntConstant _
  | TFloatConstant _
  | TStringConstant _
  | TConstVar _
  | TParamVar _
  | TLocalVar _
  | TFunVar _
  | TTemporary _
  | TSizeOf _ ->
     []
  | TFuncall (id, _, args, _, _) ->
     (function_node id) :: (List.concat_map (expr_edges module_name) args)
  | TMethodCall (id, _, _, args, _, _) ->
     (method_node id) :: (List.concat_map (expr_edges module_name) args)
  | TVarMethodCall _ ->
     violation module_name "rule 3"
       "dynamic method dispatch (method call on a type-class-constrained type parameter) has an unknown target and cannot be proven to terminate"
  | TFptrCall _ ->
     violation module_name "rule 3"
       "calling through a function pointer has an unknown target and cannot be proven to terminate"
  | TCast (e, _)
  | TDeref e
  | TSlotAccessor (e, _, _)
  | TPointerSlotAccessor (e, _, _)
  | TNegation e ->
     expr_edges module_name e
  | TComparison (_, lhs, rhs)
  | TConjunction (lhs, rhs)
  | TDisjunction (lhs, rhs)
  | TArrayIndex (lhs, rhs, _)
  | TSpanIndex (lhs, rhs, _) ->
     (expr_edges module_name lhs) @ (expr_edges module_name rhs)
  | TIfExpression (c, t, f) ->
     (expr_edges module_name c) @ (expr_edges module_name t) @ (expr_edges module_name f)
  | TRecordConstructor (_, fields)
  | TUnionConstructor (_, _, fields) ->
     List.concat_map (fun (_, v) -> expr_edges module_name v) fields
  | TEmbed (_, _, _) ->
     violation module_name "rule 3"
       "`@embed` performs unmediated foreign code execution: package modules may not embed code"

(* Collect the call-graph edges of one statement, rejecting `while` (rule 1)
   on sight. *)
let rec stmt_edges (module_name: module_name) (s: tstmt): node list =
  match s with
  | TSkip _ ->
     []
  | TLet (_, _, _, _, body) ->
     stmt_edges module_name body
  | TDestructure (_, _, _, e, body) ->
     (expr_edges module_name e) @ (stmt_edges module_name body)
  | TAssign (_, lhs, rhs) ->
     (expr_edges module_name lhs) @ (expr_edges module_name rhs)
  | TAssignVar (_, _, e)
  | TInitialAssign (_, e) ->
     expr_edges module_name e
  | TIf (_, c, t, f) ->
     (expr_edges module_name c) @ (stmt_edges module_name t) @ (stmt_edges module_name f)
  | TCase (_, e, whens, _) ->
     (expr_edges module_name e)
     @ (List.concat_map (fun (TypedWhen (_, _, body)) -> stmt_edges module_name body) whens)
  | TWhile (_, cond, body) ->
     check_bounded_while module_name cond body;
     (expr_edges module_name cond) @ (stmt_edges module_name body)
  | TFor (_, _, lo, hi, body) ->
     (expr_edges module_name lo) @ (expr_edges module_name hi) @ (stmt_edges module_name body)
  | TBorrow { body; _ } ->
     stmt_edges module_name body
  | TBlock (_, a, b) ->
     (stmt_edges module_name a) @ (stmt_edges module_name b)
  | TDiscarding (_, e)
  | TReturn (_, e) ->
     expr_edges module_name e
  | TLetTmp (_, _, e)
  | TAssignTmp (_, e) ->
     expr_edges module_name e

(* ── rule 2: structural descent ───────────────────────────────────────

   Under the componentwise rule, for every parameter position k the argument is
   either that parameter itself or a case-bound field of it, and at least
   one position is a strict subterm. A value is a finite tree, so such a
   call hands the next invocation a strictly smaller tuple in the
   componentwise-subterm order, and a chain of them cannot be infinite.

   Two things make the check conservative rather than merely clever:

   * the only evidence of "smaller" is a `case`/`destructure` binding
     whose type is *equal* to the parameter's type at that position — the
     inductive occurrence — bound to an immutable slot, so a later
     assignment cannot make the value bigger again;
   * integer identity casts preserve provenance. A constructor, a method
     result or a width-changing cast supplies no evidence of descent.

   A parameter that is passed unchanged is only `≤`; a call whose
   arguments are all `≤` and none `<` is rejected. A two-parameter worker
   can also tail-call on a strict first subterm with a modular Int64 update
   to its accumulator. Every call in such a worker decreases the first
   measure: an integer parameter has no recursive fields, so a call using
   the componentwise rule must decrease the first position too. Instance
   methods are not admitted: their dispatch slot is implicit, so the
   position of the argument vector is not the parameter vector. *)

type descent_origin =
  | OriginParam (* the parameter at this position, unchanged *)
  | OriginSubterm (* a case-bound field strictly below it *)

type descent_env = (string * (int * descent_origin) option) list

let descent_lookup_name (env: descent_env) (key: string): (int * descent_origin) option =
  match List.assoc_opt key env with
  | Some fact -> fact
  | None -> None

let descent_lookup (env: descent_env) (name: identifier): (int * descent_origin) option =
  descent_lookup_name env (ident_string name)

type descent_ctx =
  { dc_module: module_name;
    dc_self: decl_id;
    dc_name: string;
    dc_params: (int * string * Type.ty) list }

let param_type (ctx: descent_ctx) (i: int): Type.ty option =
  match List.find_opt (fun (j, _, _) -> j = i) ctx.dc_params with
  | Some (_, _, ty) -> Some ty
  | None -> None

let param_name (ctx: descent_ctx) (i: int): string =
  match List.find_opt (fun (j, _, _) -> j = i) ctx.dc_params with
  | Some (_, name, _) -> name
  | None -> "#" ^ string_of_int i

let param_index (ctx: descent_ctx) (name: identifier): int option =
  match List.find_opt (fun (_, n, _) -> n = ident_string name) ctx.dc_params with
  | Some (i, _, _) -> Some i
  | None -> None

(* What a value expression is known to be, in the current scope: the
   parameter at position i, or a strict subterm of it. Parameters are
   `TParamVar`; a local/temporary is whatever its nearest binding said
   (`None` after a shadowing declaration, so a fact never leaks past a
   name that now means something else). *)
let rec expr_origin (ctx: descent_ctx) (env: descent_env) (e: texpr)
  : (int * descent_origin) option =
  match e with
  | TCast (inner, (Type.Integer _ as ty)) when same_type (TastUtil.get_type inner) ty ->
     (* Call typing can coerce an unchanged integer argument to its own type. *)
     expr_origin ctx env inner
  | TParamVar (name, _) ->
     (match param_index ctx name with
      | Some i -> Some (i, OriginParam)
      | None -> None)
  | TLocalVar (name, _)
  | TTemporary (name, _) ->
     descent_lookup env name
  | _ ->
     None

(* The visible facts of an environment: nearest binding per name, with
   shadowed names (`None`) removed. *)
let env_facts (env: descent_env): (string * (int * descent_origin)) list =
  let seen: (string, unit) Hashtbl.t = Hashtbl.create 16 in
  List.filter_map
    (fun (name, fact) ->
      if Hashtbl.mem seen name then
        None
      else begin
        Hashtbl.add seen name ();
        match fact with
        | Some f -> Some (name, f)
        | None -> None
      end)
    env

(* Facts that hold after two paths agree: a fact survives only when both
   environments still assert exactly it. Used wherever control flow joins
   (`if`, `case`, the body of a loop or borrow) so a branch that assigns a
   temporary cannot leave a stale "this is a subterm" fact behind. *)
let env_join (a: descent_env) (b: descent_env): descent_env =
  List.filter_map
    (fun (name, fact) ->
      if descent_lookup_name b name = Some fact then Some (name, Some fact) else None)
    (env_facts a)

let descent_failure (ctx: descent_ctx) (detail: string): 'a =
  violation ctx.dc_module "rule 2"
    ("recursive call to `" ^ ctx.dc_name ^ "` is not structurally descending: "
     ^ detail
     ^ " — expected componentwise descent, or a tail call on a strict first subterm with an Int64 modular accumulator")

(* Rule 2 over one function body: walk every expression, reject any
   construct the walkers did not learn about above, and check each direct
   self-call. `stmt_edges` has already rejected `while`, `@embed` and the
   unprovable targets, so those arms are unreachable here and kept only to
   make the match total. *)
let check_self_recursion (ctx: descent_ctx) (body: tstmt): unit =
  (* For this two-argument worker the first parameter is a fixed measure.
     The accumulator can change at a direct tail call on its strict subterm.
     The regular expression walk below still checks calls inside the update. *)
  let word = Type.Integer (Type.Signed, Type.Width64) in
  let rec word_update = function
    | TCast (inner, ty) when ty = word && TastUtil.get_type inner = word -> word_update inner
    | TMethodCall (_, q, _, [_; _], ty, _) when ty = word ->
       equal_module_name (source_module_name q) BuiltIn.pervasive_module_name &&
       List.mem (ident_string (original_name q)) ["modularAdd"; "modularSubtract"]
    | _ -> false
  in
  let descends_with_accumulator env rest update =
    match ctx.dc_params with
    | [(_, _, Type.NamedType _); (_, _, ty)] when ty = word ->
       expr_origin ctx env rest = Some (0, OriginSubterm) && word_update update
    | _ -> false
  in
  let rec expr (env: descent_env) (e: texpr): unit =
    match e with
    | TNilConstant
    | TBoolConstant _
    | TIntConstant _
    | TFloatConstant _
    | TStringConstant _
    | TConstVar _
    | TParamVar _
    | TLocalVar _
    | TFunVar _
    | TTemporary _
    | TSizeOf _ ->
       ()
    | TFuncall (id, _, args, _, _) ->
       if id = ctx.dc_self then call env args;
       List.iter (expr env) args
    | TMethodCall (_, _, _, args, _, _) ->
       List.iter (expr env) args
    | TVarMethodCall { args; _ } ->
       List.iter (expr env) args
    | TFptrCall (_, args, _) ->
       List.iter (expr env) args
    | TCast (e, _)
    | TDeref e
    | TSlotAccessor (e, _, _)
    | TPointerSlotAccessor (e, _, _)
    | TNegation e ->
       expr env e
    | TComparison (_, lhs, rhs)
    | TConjunction (lhs, rhs)
    | TDisjunction (lhs, rhs)
    | TArrayIndex (lhs, rhs, _)
    | TSpanIndex (lhs, rhs, _) ->
       expr env lhs;
       expr env rhs
    | TIfExpression (c, t, f) ->
       expr env c;
       expr env t;
       expr env f
    | TRecordConstructor (_, fields)
    | TUnionConstructor (_, _, fields) ->
       List.iter (fun (_, v) -> expr env v) fields
    | TEmbed _ ->
       ()
  and call (env: descent_env) (args: texpr list): unit =
    let expected = List.length ctx.dc_params in
    if List.length args <> expected then
      descent_failure ctx
        (Printf.sprintf "it passes %d argument(s) to a function with %d parameter(s)"
           (List.length args) expected)
    else begin
      let strict = ref false in
      List.iteri
        (fun k arg ->
          match expr_origin ctx env arg with
          | Some (j, OriginParam) when j = k -> ()
          | Some (j, OriginSubterm) when j = k -> strict := true
          | _ ->
             descent_failure ctx
               (Printf.sprintf
                  "argument %d is not parameter `%s` itself or a case-bound subterm of it (parameter %d)"
                  (k + 1) (param_name ctx k) (k + 1)))
        args;
      if not !strict then
        descent_failure ctx
          "no argument is a case-bound subterm of its own parameter, so the call can repeat unchanged"
    end
  and bindings_env
        (env: descent_env) (scrutinee: (int * descent_origin) option)
        (bindings: typed_binding list): descent_env =
    (* A `case` field is a strict subterm when its type is the inductive
       occurrence of the parameter the scrutinee belongs to. Every binding
       shadows its own names with `None`, so an outer fact cannot survive a
       name that now means a different value. *)
    let env' =
      List.fold_left
        (fun acc (TypedBinding { name; ty; rename }) ->
          let fact =
            match scrutinee with
            | Some (i, _) ->
               (match param_type ctx i with
                | Some pty when same_type ty pty -> Some (i, OriginSubterm)
                | _ -> None)
            | None -> None
          in
          (ident_string rename, fact) :: (ident_string name, None) :: acc)
        env bindings
    in
    env'
  (* The statement walk *threads* the environment, because the parser
     spills a case scrutinee (and an `if` condition) into a temporary:
     `case xs of` becomes `TBlock (TLetTmp (_t, xs), TCase (_t, ...))`. A
     temporary bound to a parameter or a subterm carries the fact; an
     assignment replaces it, and a fresh declaration shadows it. *)
  and stmt (env: descent_env) (s: tstmt): descent_env =
    match s with
    | TSkip _ ->
       env
    | TLet (_, _, name, _, body) ->
       (* A declaration, not an initialiser: from here the name is a new
          (uninitialised) variable, never an inherited subterm. *)
       ignore (stmt ((ident_string name, None) :: env) body);
       env
    | TDestructure (_, _, bindings, e, body) ->
       expr env e;
       let branch = bindings_env env (expr_origin ctx env e) bindings in
       env_join env (stmt branch body)
    | TAssign (_, lhs, rhs) ->
       expr env lhs;
       expr env rhs;
       env
    | TAssignVar (_, name, e) ->
       expr env e;
       (* A mutable variable may now hold anything. *)
       (ident_string (original_name name), None) :: env
    | TInitialAssign (name, e) ->
       expr env e;
       (ident_string (original_name name), None) :: env
    | TLetTmp (name, _, e) ->
       expr env e;
       (ident_string name, expr_origin ctx env e) :: env
    | TAssignTmp (name, e) ->
       expr env e;
       (ident_string name, expr_origin ctx env e) :: env
    | TReturn (_, TFuncall (id, _, [rest; update], _, _))
      when id = ctx.dc_self && descends_with_accumulator env rest update ->
       expr env rest;
       expr env update;
       env
    | TDiscarding (_, e)
    | TReturn (_, e) ->
       expr env e;
       env
    | TIf (_, c, t, f) ->
       expr env c;
       env_join (stmt env t) (stmt env f)
    | TCase (_, scrutinee, whens, _) ->
       expr env scrutinee;
       let origin = expr_origin ctx env scrutinee in
       List.fold_left
         (fun acc (TypedWhen (_, bindings, body)) ->
           env_join acc (stmt (bindings_env env origin bindings) body))
         env whens
    | TWhile (_, cond, body) ->
       (* The loop's bound was established by `stmt_edges` before this walk;
          here only the calls inside it matter. *)
       expr env cond;
       env_join env (stmt env body)
    | TFor (_, var, lo, hi, body) ->
       expr env lo;
       expr env hi;
       (* The body may run zero or more times, so only facts both before and
          after it agrees on survive. *)
       env_join env (stmt ((ident_string var, None) :: env) body)
    | TBorrow { rename; body; _ } ->
       env_join env (stmt ((ident_string rename, None) :: env) body)
    | TBlock (_, a, b) ->
       stmt (stmt env a) b
  in
  ignore (stmt [] body)

(* The definitions of this module: functions and instance methods, with
   human-readable names for error messages. *)
let module_defs (decls: typed_decl list): (node * string) list =
  List.concat_map
    (fun decl ->
      match decl with
      | TFunction (id, _, name, _, _, _, _, _, _) ->
         [(function_node id, ident_string name)]
      | TInstance (_, _, _, _, _, methods, _) ->
         List.map
           (fun (TypedMethodDef (mid, name, _, _, _)) ->
             (method_node mid, ident_string name))
           methods
      | _ ->
         [])
    decls

let node_name (defs: (node * string) list) (n: node): string =
  match List.assoc_opt n defs with
  | Some name -> name
  | None -> node_key n

(* Rule 2: reject any cycle in the intra-module call graph. Classic
   three-colour DFS; on a back edge the current path is reported as the
   offending cycle. External targets (functions from other modules) are
   not nodes of this graph and are ignored. A self-edge is dropped for a
   node in `descending` — a function whose own self-calls each proved
   structurally descending — so the check below sees only the cycles that
   descent did not discharge. *)
let check_acyclic
      (module_name: module_name)
      ~(descending: node -> bool)
      (defs: (node * string) list)
      (edges: (node * node list) list): unit =
  let edge_of (n: node): node list =
    match List.assoc_opt n edges with
    | Some targets ->
       List.filter (fun t -> not (t = n && descending n)) targets
    | None -> []
  in
  let defined (n: node): bool = List.mem_assoc n defs in
  (* Black: fully explored. Gray (on_path): on the current DFS path —
     re-entering a gray node is exactly a call cycle. *)
  let visited: (node, unit) Hashtbl.t = Hashtbl.create 64 in
  let on_path: (node, unit) Hashtbl.t = Hashtbl.create 64 in
  let rec dfs (stack: node list) (n: node): unit =
    if Hashtbl.mem on_path n then begin
      (* Back edge onto the active call path. `stack` is newest-first;
         reversed it is the call order, so the cycle runs from n's first
         occurrence down to the most recent caller and back to n. *)
      let rec drop_to x = function
        | [] -> []
        | y :: rest -> if x = y then (y :: rest) else drop_to x rest
      in
      let cycle_path = (drop_to n (List.rev stack)) @ [n] in
      let names = String.concat " -> " (List.map (node_name defs) cycle_path) in
      violation module_name "rule 2"
        ("recursive call cycle: " ^ names
         ^ " — mutual recursion is rejected in package modules; direct self-calls require structural descent")
    end
    else if Hashtbl.mem visited n then
      ()
    else begin
      Hashtbl.add on_path n ();
      List.iter
        (fun target -> if defined target then dfs (n :: stack) target)
        (edge_of n);
      Hashtbl.remove on_path n;
      Hashtbl.add visited n ()
    end
  in
  List.iter (fun (n, _) -> dfs [] n) defs

(* Entry point: check one compiled module against the package totality
   rules. Raises a compilation error on the first violation. *)
let check_module (m: typed_module): unit =
  let (TypedModule (module_name, decls)) = m in
  with_frame "Package totality"
    (fun _ ->
      (* Rules 3 (pragmas + foreign declarations) in one pass over decls. *)
      List.iter
        (fun decl ->
          match decl with
          | TForeignFunction (_, _, name, _, _, _, _, _) ->
             violation module_name "rule 3"
               ("foreign function `" ^ ident_string name
                ^ "`: package modules may not declare foreign functions (all I/O must take an explicit capability reference)")
          | TFunction (_, _, name, _, _, _, body, _, pragmas) ->
             List.iter (check_pragma module_name name) pragmas;
             ignore (stmt_edges module_name body)
          | TInstance (_, _, _, _, _, methods, _) ->
             List.iter
               (fun (TypedMethodDef (_, _name, _, _, body)) ->
                 ignore (stmt_edges module_name body))
               methods
          | _ ->
             ())
        decls;
      (* Rule 2's one exception: a function whose direct self-calls all
         descend keeps no self edge. Every self-call is checked here, so a
         function with one growing call is still a violation. *)
      let descending: (node, unit) Hashtbl.t = Hashtbl.create 16 in
      List.iter
        (fun decl ->
          match decl with
          | TFunction (id, _, name, _, params, _, body, _, _) ->
             let params =
               List.mapi
                 (fun i (Type.ValueParameter (pname, pty)) ->
                   (i, ident_string pname, pty))
                 params
             in
             check_self_recursion
               { dc_module = module_name;
                 dc_self = id;
                 dc_name = ident_string name;
                 dc_params = params }
               body;
             Hashtbl.replace descending (function_node id) ()
          | _ ->
             ())
        decls;
      (* Rules 1 and 2: build the intra-module call graph (the walks above
         rejected `while`, `@embed`, foreign calls on sight) and reject any
         remaining recursion. *)
      let defs = module_defs decls in
      let edges =
        List.concat_map
          (fun decl ->
            match decl with
            | TFunction (id, _, _, _, _, _, body, _, _) ->
               [(function_node id, stmt_edges module_name body)]
            | TInstance (_, _, _, _, _, methods, _) ->
               List.map
                 (fun (TypedMethodDef (mid, _, _, _, body)) ->
                   (method_node mid, stmt_edges module_name body))
                 methods
            | _ ->
               [])
          decls
      in
      check_acyclic module_name
        ~descending:(fun n -> Hashtbl.mem descending n)
        defs edges)
