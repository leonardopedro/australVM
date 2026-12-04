(* HardwareBoundsGate.ml — UL4b in the compiler.

   An Austral module is emitted only when the placement plan the lowering
   actually implies certifies against the declared SKU. The plan is built here,
   from the monomorphic AST: the compiler is the only thing that knows what it
   places. The gate itself (`prob_kernel::buildgate::gate_build`) is the Rust
   pass behind `CamlCompiler_rust_bridge.hardware_gate`, and it returns a
   DIMACS/LRAT certificate whose hash this module reports.

   What is placed, and why every value is one word: the CPS lowering is
   word-oriented (every value is an `i64` at this level, buffers are an address
   plus a length), so a parameter, a `let`, a destructured binding and a
   temporary are each one machine word. Live intervals are half-open
   `[first, last)` in this walk's step numbering, so two sequential `let`s do not
   overlap and an enclosing binding does. The pass's own arena is charged per
   visited node (`ARENA_PER_NODE` in `logos`), which is what keeps the compiler
   from being exempt from the hardware it targets (N10).

   Not claimed here: stage seams. A SIRK/PCNL step loop's seam path is derived
   by the in-kernel emitter (`prob_kernel::buildgate::HardwareBoundsGate::
   emit_for`), which is where a lane is declared; a module gated from this side
   places its buffers and makes no seam claim it cannot back. *)

open Id
open Stages.Mtast
open Identifier

(* Bytes per lowered value: the CPS level is word-oriented. *)
let word_bytes = 8

(* Compiler working set charged per visited node; the same bound the in-kernel
   footprint walk charges (`logos::austral_codegen::hardware::ARENA_PER_NODE`). *)
let arena_per_node = 96

type placement = {
  p_name: string;
  p_bytes: int;
  p_first: int;
  p_last: int;
}

type refusal = {
  r_code: string;
  r_what: string;
}

type verdict = {
  v_module: string;
  v_admitted: bool;
  v_goals: int;
  v_refusals: refusal list;
  v_sha256: string option;
  v_dimacs: string option;
  v_lrat: string option;
}

type walk = {
  mutable step: int;
  mutable nodes: int;
  mutable out: placement list; (* reversed *)
  seen_temps: (string, unit) Hashtbl.t;
}

let new_walk () =
  { step = 0; nodes = 0; out = []; seen_temps = Hashtbl.create 16 }

let bump (w: walk) : int =
  w.step <- w.step + 1;
  w.nodes <- w.nodes + 1;
  w.step

let place (w: walk) (name: string) ~(first: int) ~(last: int) : unit =
  w.out <- { p_name = name; p_bytes = word_bytes; p_first = first; p_last = last } :: w.out

let place_param (w: walk) (MValueParameter (name, _ty)) ~(last: int) : unit =
  place w ("param " ^ ident_string name) ~first:1 ~last:(last + 1)

let rec walk_stmt (w: walk) (s: mstmt) : int =
  let start = bump w in
  match s with
  | MSkip -> start
  | MLet (name, _ty, body) ->
      let last = walk_stmt w body in
      place w ("local " ^ ident_string name) ~first:start ~last:(last + 1);
      last
  | MDestructure (bindings, value, body) ->
      let _ = walk_expr w value in
      let last = walk_stmt w body in
      List.iter
        (fun (MonoBinding { name; ty = _; rename = _ }) ->
          place w ("local " ^ ident_string name) ~first:start ~last:(last + 1))
        bindings;
      last
  | MAssign (left, right) -> max (walk_expr w left) (walk_expr w right)
  | MAssignVar (_, value) | MInitialAssign (_, value) -> walk_expr w value
  | MIf (condition, then_branch, else_branch) ->
      let _ = walk_expr w condition in
      max (walk_stmt w then_branch) (walk_stmt w else_branch)
  | MCase (scrutinee, whens, _) ->
      let after = walk_expr w scrutinee in
      List.fold_left
        (fun acc (MTypedWhen (_, bindings, body)) ->
          List.iter
            (fun (MonoBinding { name; ty = _; rename = _ }) ->
              place w ("case " ^ ident_string name) ~first:start ~last:(after + 1))
            bindings;
          max acc (walk_stmt w body))
        after whens
  | MWhile (condition, body) ->
      let _ = walk_expr w condition in
      walk_stmt w body
  | MFor (index, from_value, to_value, body) ->
      let _ = walk_expr w from_value in
      let _ = walk_expr w to_value in
      let last = walk_stmt w body in
      place w ("for " ^ ident_string index) ~first:start ~last:(last + 1);
      last
  | MBorrow { original = _; rename; region = _; orig_type = _; ref_type = _; body; mode = _ } ->
      let last = walk_stmt w body in
      place w ("borrow " ^ ident_string rename) ~first:start ~last:(last + 1);
      last
  | MBlock (first, second) ->
      let _ = walk_stmt w first in
      walk_stmt w second
  | MDiscarding value -> walk_expr w value
  | MReturn value -> walk_expr w value
  | MLetTmp (name, _ty, value) ->
      let key = ident_string name in
      if not (Hashtbl.mem w.seen_temps key) then begin
        Hashtbl.add w.seen_temps key ();
        place w ("temp " ^ key) ~first:start ~last:(start + 1)
      end;
      walk_expr w value
  | MAssignTmp (_, value) -> walk_expr w value

and walk_expr (w: walk) (e: mexpr) : int =
  let start = bump w in
  match e with
  | MNilConstant | MBoolConstant _ | MIntConstant _ | MFloatConstant _
  | MStringConstant _ | MConstVar _ | MParamVar _ | MLocalVar _ | MTemporary _
  | MGenericFunVar _ | MConcreteFunVar _ | MSizeOf _ -> start
  | MConcreteFuncall (_, _, args, _)
  | MGenericFuncall (_, args, _)
  | MConcreteMethodCall (_, _, args, _)
  | MGenericMethodCall (_, _, args, _)
  | MFptrCall (_, args, _)
  | MEmbed (_, _, args) ->
      List.fold_left (fun acc arg -> max acc (walk_expr w arg)) start args
  | MCast (inner, _) | MNegation inner | MDeref inner | MTypecast (inner, _) ->
      walk_expr w inner
  | MComparison (_, left, right)
  | MConjunction (left, right)
  | MDisjunction (left, right)
  | MArrayIndex (left, right, _)
  | MSpanIndex (left, right, _) ->
      max (walk_expr w left) (walk_expr w right)
  | MIfExpression (condition, then_value, else_value) ->
      let _ = walk_expr w condition in
      max (walk_expr w then_value) (walk_expr w else_value)
  | MRecordConstructor (_, fields) | MUnionConstructor (_, _, fields) ->
      List.fold_left (fun acc (_, field) -> max acc (walk_expr w field)) start fields
  | MSlotAccessor (inner, _, _) | MPointerSlotAccessor (inner, _, _) ->
      walk_expr w inner

let mono_label (MonoId n) = Printf.sprintf "mono#%d" n

let json_of_placement (p: placement) : Yojson.Basic.t =
  `Assoc
    [ ("name", `String p.p_name);
      ("lane", `String "emit");
      ("space", `String "cpu_dram");
      ("scope", `String "host");
      ("bytes", `Int p.p_bytes);
      ("first", `Int p.p_first);
      ("last", `Int p.p_last) ]

(* The placement plan the Rust pass reads. Empty `seams`/`registers` are a claim
   of "nothing crosses a seam and no array stays resident" — true of this
   lowering, which stages values through the CPS calling convention. *)
let plan_json (MonoModule (module_name, decls) : mono_module) : string =
  let w = new_walk () in
  List.iter
    (fun decl ->
      match decl with
      | MFunction (_, _name, params, _rt, body) ->
          let last = walk_stmt w body in
          List.iter (fun param -> place_param w param ~last) params
      | MFunctionMonomorph (id, params, _rt, body) ->
          let last = walk_stmt w body in
          let name = mono_label id in
          List.iter
            (fun (MValueParameter (param, _)) ->
              place w ("param " ^ ident_string param ^ "@" ^ name) ~first:1 ~last:(last + 1))
            params
      | MMethodMonomorph (id, params, _rt, body) ->
          let last = walk_stmt w body in
          let name = mono_label id in
          List.iter
            (fun (MValueParameter (param, _)) ->
              place w ("param " ^ ident_string param ^ "@" ^ name) ~first:1 ~last:(last + 1))
            params
      | MConstant (_, name, _ty, value) ->
          let _ = walk_expr w value in
          let last = w.step in
          place w ("constant " ^ ident_string name) ~first:1 ~last:(last + 1)
      | MRecord _ | MRecordMonomorph _ | MUnion _ | MUnionMonomorph _
      | MForeignFunction _ | MConcreteInstance _ -> ())
    decls;
  let placements = List.rev_map json_of_placement w.out in
  Yojson.Basic.to_string
    (`Assoc
      [ ("module", `String (mod_name_string module_name));
        ("placements", `List placements);
        ("seams", `List []);
        ("registers", `List []);
        ("arena_bytes", `Int (w.nodes * arena_per_node)) ])

let string_member key (json: Yojson.Basic.t) : string option =
  match json with
  | `Assoc fields -> (
      match List.assoc_opt key fields with Some (`String s) -> Some s | _ -> None)
  | _ -> None

let int_member key (json: Yojson.Basic.t) : int =
  match json with
  | `Assoc fields -> (
      match List.assoc_opt key fields with Some (`Int n) -> n | _ -> 0)
  | _ -> 0

let bool_member key (json: Yojson.Basic.t) : bool =
  match json with
  | `Assoc fields -> (
      match List.assoc_opt key fields with Some (`Bool b) -> b | _ -> false)
  | _ -> false

let refusals_of (json: Yojson.Basic.t) : refusal list =
  match json with
  | `Assoc fields -> (
      match List.assoc_opt "refusals" fields with
      | Some (`List items) ->
          List.map
            (fun item ->
              { r_code = Option.value ~default:"E6034" (string_member "code" item);
                r_what = Option.value ~default:"(no detail)" (string_member "what" item) })
            items
      | _ -> [])
  | _ -> []

let verdict_of_json (json: Yojson.Basic.t) : verdict =
  let certificate =
    match json with
    | `Assoc fields -> ( match List.assoc_opt "certificate" fields with Some c -> Some c | None -> None)
    | _ -> None
  in
  { v_module = Option.value ~default:"Module" (string_member "module" json);
    v_admitted = bool_member "admitted" json;
    v_goals = int_member "goals" json;
    v_refusals = refusals_of json;
    v_sha256 = Option.bind certificate (string_member "sha256");
    v_dimacs = Option.bind certificate (string_member "dimacs");
    v_lrat = Option.bind certificate (string_member "lrat") }

(** Gate a monomorphic module. `None` means the bridge did not answer — which is
    a refusal, not a pass: the caller has no certificate to link. `outdir`, when
    non-empty, receives `<module>.cnf` and `<module>.lrat`. *)
let gate ?(outdir = "") (mono: mono_module) : verdict option =
  match CamlCompiler_rust_bridge.hardware_gate (plan_json mono) outdir with
  | None -> None
  | Some json -> (
      try Some (verdict_of_json (Yojson.Basic.from_string json))
      with _ -> None)

(** The refusal text a compiler can print: the codes and what each one refused. *)
let describe (verdict: verdict) : string =
  let buffer = Buffer.create 128 in
  Buffer.add_string buffer
    (Printf.sprintf "the hardware build gate refused module %s (%d goal(s) derived):"
       verdict.v_module verdict.v_goals);
  List.iter
    (fun refusal ->
      Buffer.add_string buffer (Printf.sprintf "\n  %s %s" refusal.r_code refusal.r_what))
    verdict.v_refusals;
  Buffer.contents buffer
