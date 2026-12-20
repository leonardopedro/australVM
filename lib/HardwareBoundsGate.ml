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

   Stage seams: a lane is a claim about loops, so the walk reports the step
   numbers of the loops it lowered as steps (`MFor`/`MWhile`) and the lane it was
   declared in (`AUSTRAL_HW_LANE`, default `emit`). The hops of that lane's path
   are *not* restated here — they come from `logos::austral_codegen::hardware`
   through `prob_kernel::buildgate::lane_seams`, so this side and the kernel's
   own emitter cannot disagree about what a SIRK/PCNL step crosses. A lane with
   no step loop claims no seam, and `emit`/`standalone` claim none at all.

   Certificate: after admission the DIMACS/LRAT pair is re-checked by
   {!LratBvCheck} in this process. The hardware gate is the writer; a build does
   not take its writer's word for the proof. *)

open Id
open Stages.Mtast
open MonoType
open Identifier
open Common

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

(* EX6b: the selected profile, with the digest of the exact JSON bytes the gate
   consumed. `pe_json` is what the module's `Liquid_Sku` pragma selected; it is
   not written to the ledger. *)
type profile_evidence = {
  pe_name: string;
  pe_sha256: string;
  pe_provenance: string;
  pe_json: string;
}

type verdict = {
  v_module: string;
  v_lane: string;
  v_admitted: bool;
  v_goals: int;
  v_refusals: refusal list;
  v_sha256: string option;
  v_dimacs: string option;
  v_lrat: string option;
  (* Set only when the pair re-checked in-process; a module that places nothing
     has no certificate and none to check. *)
  v_lrat_checked: LratBvCheck.checked option;
  (* EX6b: the machine/host profiles the build was gated against, when the
     profile came from a module pragma or an explicit environment value. *)
  v_machine_profile: profile_evidence option;
  v_host_profile: profile_evidence option;
}

type walk = {
  mutable step: int;
  mutable nodes: int;
  mutable out: placement list; (* reversed *)
  mutable loops: int list; (* step numbers of the loops, reversed *)
  mutable regs: RegTile.tile list; (* reversed *)
  seen_temps: (string, unit) Hashtbl.t;
  (* The static tiles of the declaration being walked: {!RegTile} is the same
     recognizer the lowering uses, so a name in here is a tile the emitted CPS
     really does keep in registers. *)
  tiles: (string, RegTile.tile) Hashtbl.t;
  (* The temporary each tile's allocation was bound to: the lowering declines
     that allocation, so it must not also be charged as a heap placement. *)
  tile_temps: (string, unit) Hashtbl.t;
  (* The module's allocator monomorphs (`RegTile.allocators_of_decls`). *)
  allocators: RegTile.allocators;
  (* EX6: statically-sized heap allocations in the declaration being walked,
     `(name, bytes, first)`; flushed with the declaration's end because the
     arena owns them until the function returns. *)
  mutable allocs: (string * int * int) list;
  (* EX6b strict mode: allocations whose byte size is not a static constant,
     `(name, first)`. Charged by nothing today; a module that claims
     `Liquid_Hw_Strict` refuses them instead of leaving them unbounded. *)
  mutable dynamic_allocs: (string * int) list;
}

let new_walk ?(allocators = []) () =
  {
    step = 0;
    nodes = 0;
    out = [];
    loops = [];
    regs = [];
    seen_temps = Hashtbl.create 16;
    tiles = Hashtbl.create 8;
    tile_temps = Hashtbl.create 8;
    allocators;
    allocs = [];
    dynamic_allocs = [];
  }

(* The declaration's tiles, installed before its body is walked. A tile's
   elements are CPS variables, so the pointer itself places no word — reporting
   both would charge the buffer to memory it does not occupy. `allocators` is
   the module's allocator monomorphs, so a `Memory.allocateBuffer(n)` buffer and
   the CPS lowering's own tile set agree about what stays resident. *)
let set_tiles ?(allocators = []) (w: walk) (body: mstmt) : unit =
  Hashtbl.reset w.tiles;
  Hashtbl.reset w.tile_temps;
  w.allocs <- [];
  w.dynamic_allocs <- [];
  let tiles = RegTile.tiles ~allocators body in
  List.iter
    (fun (tile: RegTile.tile) ->
      Hashtbl.replace w.tiles tile.RegTile.t_name tile;
      if tile.RegTile.t_tmp <> "" then
        Hashtbl.replace w.tile_temps tile.RegTile.t_tmp ())
    tiles;
  w.regs <- List.rev_append tiles w.regs

let bump (w: walk) : int =
  w.step <- w.step + 1;
  w.nodes <- w.nodes + 1;
  w.step

let place (w: walk) (name: string) ~(first: int) ~(last: int) : unit =
  w.out <- { p_name = name; p_bytes = word_bytes; p_first = first; p_last = last } :: w.out

let place_param (w: walk) (MValueParameter (name, _ty)) ~(last: int) : unit =
  place w ("param " ^ ident_string name) ~first:1 ~last:(last + 1)

(* EX6 (../Vx working-set adaptation): a heap allocation with a statically
   known byte size is a placement in the host's `cpu_dram`, charged to the
   same capacity/peak gate as a local (E6009/E6010). The byte sizes mirror
   `Compiler_cps.size_of_mono_ty` (0 means the layout is not modelled, and an
   allocation sized 0 is not charged). *)
let mono_ty_bytes = function
  | MonoUnit | MonoRegionTy _ | MonoRegionTyVar _ -> 0
  | MonoBoolean | MonoInteger (_, Width8) -> 1
  | MonoInteger (_, Width16) -> 2
  | MonoInteger (_, Width32) | MonoSingleFloat -> 4
  | MonoInteger (_, (Width64 | WidthByteSize | WidthIndex))
  | MonoDoubleFloat | MonoPointer _ | MonoAddress _ -> 8
  | MonoNamedType _ | MonoReadRef _ | MonoWriteRef _ | MonoSpan _
  | MonoSpanMut _ | MonoFnPtr _ -> 0

let rec const_bytes (e: mexpr) : int64 option =
  match e with
  | MIntConstant text -> Int64.of_string_opt (String.trim text)
  | MCast (inner, _) | MTypecast (inner, _) -> const_bytes inner
  | MSizeOf ty -> Some (Int64.of_int (mono_ty_bytes ty))
  | MNegation inner -> Option.map Int64.neg (const_bytes inner)
  | _ -> None

let checked_product (a: int64) (b: int64) : int option =
  if a <= 0L || b <= 0L || a > Int64.div Int64.max_int b then None
  else
    let bytes = Int64.mul a b in
    if bytes > Int64.of_int max_int then None else Some (Int64.to_int bytes)

let allocation_bytes (allocators: RegTile.allocators) (e: mexpr) : int option =
  match e with
  | MEmbed (_, code, [size; count]) when String.trim code = "au_calloc($1, $2)" -> (
      match const_bytes size, const_bytes count with
      | Some s, Some c -> checked_product s c
      | _ -> None)
  | MGenericFuncall (id, [count], _rt) -> (
      match List.assoc_opt id allocators, const_bytes count with
      | Some pointer_ty, Some c -> (
          match RegTile.element_of pointer_ty with
          | Some element ->
              let size = mono_ty_bytes element in
              if size <= 0 then None
              else checked_product (Int64.of_int size) c
          | None -> None)
      | _ -> None)
  | _ -> None

(* EX6b strict mode: an allocation call whose size (or count) is not a
   compile-time constant. It is the shape `allocateBuffer(count)` or
   `allocateExact((count * 3) + 16)` takes, and it cannot be charged against a
   declared capacity until the module bounds it. *)
let allocation_is_dynamic (allocators: RegTile.allocators) (e: mexpr) : bool =
  match e with
  | MEmbed (_, code, [size; count]) when String.trim code = "au_calloc($1, $2)" ->
      Option.is_none (const_bytes size) || Option.is_none (const_bytes count)
  | MGenericFuncall (id, [count], _rt) when List.mem_assoc id allocators ->
      Option.is_none (const_bytes count)
  | _ -> false

let charge_allocation (w: walk) ~(name: string) ~(first: int) (e: mexpr) : unit =
  match allocation_bytes w.allocators e with
  | Some bytes -> w.allocs <- (name, bytes, first) :: w.allocs
  | None ->
      if allocation_is_dynamic w.allocators e then
        w.dynamic_allocs <- (name, first) :: w.dynamic_allocs

let flush_allocations (w: walk) ~(last: int) : unit =
  List.iter
    (fun (name, bytes, first) ->
      let p_last = max (last + 1) (first + 1) in
      w.out <- { p_name = name; p_bytes = bytes; p_first = first; p_last } :: w.out)
    (List.rev w.allocs);
  w.allocs <- []

let rec walk_stmt (w: walk) (s: mstmt) : int =
  let start = bump w in
  match s with
  | MSkip -> start
  | MLet (name, _ty, body) ->
      let last = walk_stmt w body in
      let key = ident_string name in
      if not (Hashtbl.mem w.tiles key) then
        place w ("local " ^ key) ~first:start ~last:(last + 1);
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
  | MAssignVar (name, value) | MInitialAssign (name, value) ->
      let key = ident_string (original_name name) in
      if not (Hashtbl.mem w.tiles key || Hashtbl.mem w.tile_temps key) then
        charge_allocation w ~name:("alloc " ^ key) ~first:start value;
      walk_expr w value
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
      (* A loop is the shape a lane stages a step through: its iteration is a
         step across the lane's seam, so the walk reports where it begins. *)
      w.loops <- start :: w.loops;
      walk_stmt w body
  | MFor (index, from_value, to_value, body) ->
      let _ = walk_expr w from_value in
      let _ = walk_expr w to_value in
      w.loops <- start :: w.loops;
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
      if not (Hashtbl.mem w.tile_temps key) then
        charge_allocation w ~name:("alloc " ^ key) ~first:start value;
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

(* A register array, in the shape `prob_kernel::hwprofile::RegArray` reads: a
   native dtype, a static length, and the constant indices the program uses.
   Every field comes from {!RegTile}, the recognizer the CPS lowering obeys, so
   the claim is the lowering's own behaviour rather than a second reading of
   the same AST. *)
let json_of_tile (t: RegTile.tile) : Yojson.Basic.t =
  `Assoc
    [ ("name", `String ("reg " ^ t.RegTile.t_name));
      ("dtype", `String t.RegTile.t_dtype);
      ("len", `Int t.RegTile.t_len);
      ("indices", `List (List.map (fun index -> `Int index) t.RegTile.t_indices)) ]

let json_of_placement (p: placement) : Yojson.Basic.t =
  `Assoc
    [ ("name", `String p.p_name);
      ("lane", `String "emit");
      ("space", `String "cpu_dram");
      ("scope", `String "host");
      ("bytes", `Int p.p_bytes);
      ("first", `Int p.p_first);
      ("last", `Int p.p_last) ]

(* ── P6's other two figures ─────────────────────────────────────────────────
   The arena is not the only bound a pass has: N10 says the compiler stays
   inside the same `StepMax` it enforces on the programs it admits, and its own
   recursion is what a `StackMax` bounds. Both figures are properties of the
   declaration before the lowering, so they are read here, from the AST the walk
   itself recurses into — `steps` is the walk's own node count (the plan's
   `arena_bytes / ARENA_PER_NODE`), and `depth` is the deepest nesting of the
   declaration's statement/expression tree. *)
let rec expr_depth (e: mexpr) : int =
  match e with
  | MNilConstant | MBoolConstant _ | MIntConstant _ | MFloatConstant _
  | MStringConstant _ | MConstVar _ | MParamVar _ | MGenericFunVar _
  | MConcreteFunVar _ | MLocalVar _ | MTemporary _ | MSizeOf _ ->
      1
  | MDeref inner | MCast (inner, _) | MNegation inner | MTypecast (inner, _) ->
      1 + expr_depth inner
  | MArrayIndex (base, index, _) | MSpanIndex (base, index, _) ->
      1 + max (expr_depth base) (expr_depth index)
  | MComparison (_, left, right) | MConjunction (left, right)
  | MDisjunction (left, right) ->
      1 + max (expr_depth left) (expr_depth right)
  | MIfExpression (condition, then_value, else_value) ->
      1 + max (expr_depth condition) (max (expr_depth then_value) (expr_depth else_value))
  | MRecordConstructor (_, fields) | MUnionConstructor (_, _, fields) ->
      1 + List.fold_left (fun n (_, field) -> max n (expr_depth field)) 0 fields
  | MConcreteFuncall (_, _, args, _) | MGenericFuncall (_, args, _)
  | MConcreteMethodCall (_, _, args, _) | MGenericMethodCall (_, _, args, _)
  | MFptrCall (_, args, _) | MEmbed (_, _, args) ->
      1 + List.fold_left (fun n arg -> max n (expr_depth arg)) 0 args
  | MSlotAccessor (inner, _, _) | MPointerSlotAccessor (inner, _, _) ->
      1 + expr_depth inner

let rec stmt_depth (s: mstmt) : int =
  match s with
  | MSkip -> 1
  | MReturn value | MDiscarding value | MAssignTmp (_, value) -> 1 + expr_depth value
  | MAssign (left, right) -> 1 + max (expr_depth left) (expr_depth right)
  | MAssignVar (_, value) | MInitialAssign (_, value) | MLetTmp (_, _, value) ->
      1 + expr_depth value
  | MLet (_, _, body) -> 1 + stmt_depth body
  | MDestructure (_, value, body) -> 1 + max (expr_depth value) (stmt_depth body)
  | MBlock (first, second) -> 1 + max (stmt_depth first) (stmt_depth second)
  | MIf (condition, then_branch, else_branch) ->
      1 + max (expr_depth condition) (max (stmt_depth then_branch) (stmt_depth else_branch))
  | MWhile (condition, body) -> 1 + max (expr_depth condition) (stmt_depth body)
  | MFor (_, from_value, to_value, body) ->
      1 + max (expr_depth from_value) (max (expr_depth to_value) (stmt_depth body))
  | MCase (scrutinee, whens, _default) ->
      1 + max (expr_depth scrutinee)
            (List.fold_left
               (fun n (MTypedWhen (_, _, branch)) -> max n (stmt_depth branch))
               0 whens)
  | MBorrow { body; _ } -> 1 + stmt_depth body

(* The placement plan the Rust pass reads: the placements this walk found, the
   lane the build declared, and the step numbers of its loops. `seams` is empty
   on purpose — the plan claims *which* loops are steps, the lane's hops are
   derived from `logos` by the bridge, so a path is never written twice.
   `registers` lists the static tiles the lowering keeps as CPS variables
   ({!RegTile}); an empty list is the claim "no array stays resident", which is
   what a body with no recognized tile really does. *)
let plan_json ?(lane = "emit") (MonoModule (module_name, decls) : mono_module) : string =
  let allocators = RegTile.allocators_of_decls decls in
  let w = new_walk ~allocators () in
  List.iter
    (fun decl ->
      match decl with
      | MFunction (_, _name, params, _rt, body) ->
          set_tiles ~allocators w body;
          let last = walk_stmt w body in
          flush_allocations w ~last;
          List.iter (fun param -> place_param w param ~last) params
      | MFunctionMonomorph (id, params, _rt, body) ->
          set_tiles ~allocators w body;
          let last = walk_stmt w body in
          flush_allocations w ~last;
          let name = mono_label id in
          List.iter
            (fun (MValueParameter (param, _)) ->
              place w ("param " ^ ident_string param ^ "@" ^ name) ~first:1 ~last:(last + 1))
            params
      | MMethodMonomorph (id, params, _rt, body) ->
          set_tiles ~allocators w body;
          let last = walk_stmt w body in
          flush_allocations w ~last;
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
  let step_loops = List.rev_map (fun step -> `Int step) w.loops in
  (* P6's step and stack figures, taken from the same declarations the walk
     visited: the walk's node count, and the deepest declaration's nesting. *)
  let steps = w.nodes in
  let depth =
    List.fold_left
      (fun deepest decl ->
        match decl with
        | MFunction (_, _, _, _, body) | MFunctionMonomorph (_, _, _, body)
        | MMethodMonomorph (_, _, _, body) ->
            max deepest (stmt_depth body)
        | _ -> deepest)
      0 decls
  in
  Yojson.Basic.to_string
    (`Assoc
      [ ("module", `String (mod_name_string module_name));
        ("lane", `String lane);
        ("step_loops", `List step_loops);
        ("placements", `List placements);
        ("seams", `List []);
        ("registers", `List (List.rev_map json_of_tile w.regs));
        ("arena_bytes", `Int (w.nodes * arena_per_node));
        ("steps", `Int steps);
        ("depth", `Int depth) ])

(* ── EX6b: cross-call peaks, host ceilings, strict dynamic sizes ─────────
   The per-function walk above charges one module-wide placement stream. This
   slice adds the interprocedural half `../Vx/docs/cross_call_capacity_implementation_plan.md`
   describes: each function exports its own peak and the bytes still resident
   at each call; the summaries fold bottom-up over the call graph (sequential
   calls compose by max, bytes held across a call compose by +), an allocating
   SCC refuses `E6028`, and a path over capacity refuses `E6027`. The host
   profile's declared `step_max`/`stack_max` are charged against the plan's own
   `steps`/`depth` (`E6047`), and a module that declares `Liquid_Hw_Strict`
   refuses an allocation whose byte size is not a compile-time constant
   (`E6048`) instead of leaving it uncharged. *)

let alignment_up bytes granule =
  if granule <= 1 then bytes
  else
    let rem = bytes mod granule in
    if rem = 0 then bytes else bytes + (granule - rem)

(* The module-wide dynamic-size allocations, named with the first statement
   step that reaches them. `set_tiles` resets the per-declaration list, so the
   list is collected after each declaration's walk. *)
let dynamic_allocations (MonoModule (_, decls) : mono_module) : string list =
  let allocators = RegTile.allocators_of_decls decls in
  let w = new_walk ~allocators () in
  let collect () =
    let found = List.rev_map (fun (name, _step) -> name) w.dynamic_allocs in
    w.dynamic_allocs <- [];
    found
  in
  let out =
    List.concat_map
      (fun decl ->
        match decl with
        | MFunction (_, _, _, _, body) | MFunctionMonomorph (_, _, _, body)
        | MMethodMonomorph (_, _, _, body) ->
            set_tiles ~allocators w body;
            ignore (walk_stmt w body);
            collect ()
        | MConstant (_, _, _, value) ->
            w.dynamic_allocs <- [];
            ignore (walk_expr w value);
            collect ()
        | MRecord _ | MRecordMonomorph _ | MUnion _ | MUnionMonomorph _
        | MForeignFunction _ | MConcreteInstance _ -> [])
      decls
  in
  out

let profile_member key (json: Yojson.Basic.t) =
  match json with `Assoc fields -> List.assoc_opt key fields | _ -> None

(* The `cpu_dram` capacity and granule from a machine profile's JSON. `None`
   when the profile has no such space, so the cross-call fold only runs when
   the SKU actually declares a bound. *)
let machine_dram_limits (text: string) : (int * int) option =
  try
    let json = Yojson.Basic.from_string text in
    match profile_member "spaces" json with
    | Some (`List spaces) ->
        List.find_map
          (fun item ->
            match item with
            | `Assoc fields ->
                let str key =
                  match List.assoc_opt key fields with
                  | Some (`String s) -> Some s
                  | _ -> None
                in
                let positive key =
                  match List.assoc_opt key fields with
                  | Some (`Int n) when n > 0 -> Some n
                  | _ -> None
                in
                (match str "space", positive "capacity" with
                | Some "cpu_dram", Some capacity ->
                    let granule = Option.value ~default:1 (positive "granule") in
                    Some (capacity, granule)
                | _ -> None)
            | _ -> None)
          spaces
    | _ -> None
  with _ -> None

let host_ceilings (text: string) : int option * int option =
  try
    let json = Yojson.Basic.from_string text in
    let nonneg key =
      match profile_member key json with
      | Some (`Int n) when n >= 0 -> Some n
      | _ -> None
    in
    (nonneg "step_max", nonneg "stack_max")
  with _ -> (None, None)

type cap_summary = {
  cs_name: string;
  cs_self_peak: int;
  cs_calls: (string * int) list;
}

type cap_walk = {
  cw_allocators: RegTile.allocators;
  cw_known: (string, unit) Hashtbl.t;
  cw_decl_names: (decl_id, string) Hashtbl.t;
  cw_tiles: (string, unit) Hashtbl.t;
  cw_tile_temps: (string, unit) Hashtbl.t;
  cw_granule: int;
  mutable cw_live: int;
  mutable cw_peak: int;
  mutable cw_calls: (string * int) list;
}

let cap_charge (cw: cap_walk) (value: mexpr) : unit =
  match allocation_bytes cw.cw_allocators value with
  | Some bytes ->
      let aligned = alignment_up bytes cw.cw_granule in
      cw.cw_live <- cw.cw_live + aligned;
      cw.cw_peak <- max cw.cw_peak cw.cw_live
  | None -> ()

let cap_record_call (cw: cap_walk) (name: string) : unit =
  cw.cw_calls <- (name, cw.cw_live) :: cw.cw_calls

let resolve_concrete_call (cw: cap_walk) (decl_id: decl_id) (q: qident) : string option =
  match Hashtbl.find_opt cw.cw_decl_names decl_id with
  | Some name -> Some name
  | None ->
      let name = ident_string (original_name q) in
      if Hashtbl.mem cw.cw_known name then Some name else None

let rec cap_walk_stmt (cw: cap_walk) (s: mstmt) : unit =
  match s with
  | MSkip -> ()
  | MLet (_, _, body) -> cap_walk_stmt cw body
  | MDestructure (_, value, body) ->
      cap_walk_expr cw value;
      cap_walk_stmt cw body
  | MAssign (left, right) ->
      cap_walk_expr cw left;
      cap_walk_expr cw right
  | MAssignVar (name, value) | MInitialAssign (name, value) ->
      let key = ident_string (original_name name) in
      if not (Hashtbl.mem cw.cw_tiles key || Hashtbl.mem cw.cw_tile_temps key) then
        cap_charge cw value;
      cap_walk_expr cw value
  | MIf (condition, then_branch, else_branch) ->
      cap_walk_expr cw condition;
      cap_walk_stmt cw then_branch;
      cap_walk_stmt cw else_branch
  | MCase (scrutinee, whens, _) ->
      cap_walk_expr cw scrutinee;
      List.iter (fun (MTypedWhen (_, _, branch)) -> cap_walk_stmt cw branch) whens
  | MWhile (condition, body) ->
      cap_walk_expr cw condition;
      cap_walk_stmt cw body
  | MFor (_, from_value, to_value, body) ->
      cap_walk_expr cw from_value;
      cap_walk_expr cw to_value;
      cap_walk_stmt cw body
  | MBorrow { body; _ } -> cap_walk_stmt cw body
  | MBlock (first, second) ->
      cap_walk_stmt cw first;
      cap_walk_stmt cw second
  | MDiscarding value | MReturn value -> cap_walk_expr cw value
  | MLetTmp (name, _ty, value) ->
      let key = ident_string name in
      if not (Hashtbl.mem cw.cw_tile_temps key) then cap_charge cw value;
      cap_walk_expr cw value
  | MAssignTmp (_, value) -> cap_walk_expr cw value

and cap_walk_expr (cw: cap_walk) (e: mexpr) : unit =
  match e with
  | MNilConstant | MBoolConstant _ | MIntConstant _ | MFloatConstant _
  | MStringConstant _ | MConstVar _ | MParamVar _ | MLocalVar _ | MTemporary _
  | MGenericFunVar _ | MConcreteFunVar _ | MSizeOf _ -> ()
  | MConcreteFuncall (decl_id, q, args, _) ->
      List.iter (cap_walk_expr cw) args;
      (match resolve_concrete_call cw decl_id q with
      | Some name -> cap_record_call cw name
      | None -> ())
  | MGenericFuncall (id, args, _) ->
      List.iter (cap_walk_expr cw) args;
      if not (List.mem_assoc id cw.cw_allocators) then begin
        let name = mono_label id in
        if Hashtbl.mem cw.cw_known name then cap_record_call cw name
      end
  | MConcreteMethodCall (_, q, args, _) ->
      List.iter (cap_walk_expr cw) args;
      let name = ident_string (original_name q) in
      if Hashtbl.mem cw.cw_known name then cap_record_call cw name
  | MGenericMethodCall (_, id, args, _) ->
      List.iter (cap_walk_expr cw) args;
      let name = mono_label id in
      if Hashtbl.mem cw.cw_known name then cap_record_call cw name
  | MFptrCall (_, args, _) | MEmbed (_, _, args) ->
      List.iter (cap_walk_expr cw) args
  | MCast (inner, _) | MNegation inner | MDeref inner | MTypecast (inner, _)
  | MSlotAccessor (inner, _, _) | MPointerSlotAccessor (inner, _, _) ->
      cap_walk_expr cw inner
  | MComparison (_, left, right) | MConjunction (left, right)
  | MDisjunction (left, right) | MArrayIndex (left, right, _)
  | MSpanIndex (left, right, _) ->
      cap_walk_expr cw left;
      cap_walk_expr cw right
  | MIfExpression (condition, then_value, else_value) ->
      cap_walk_expr cw condition;
      cap_walk_expr cw then_value;
      cap_walk_expr cw else_value
  | MRecordConstructor (_, fields) | MUnionConstructor (_, _, fields) ->
      List.iter (fun (_, field) -> cap_walk_expr cw field) fields

let call_summaries ~granule (MonoModule (_, decls) : mono_module) : cap_summary list =
  let allocators = RegTile.allocators_of_decls decls in
  let known = Hashtbl.create 16 in
  let decl_names = Hashtbl.create 16 in
  List.iter
    (function
      | MFunction (id, name, _, _, _) ->
          let label = ident_string name in
          Hashtbl.replace known label ();
          Hashtbl.replace decl_names id label
      | MFunctionMonomorph (id, _, _, _) | MMethodMonomorph (id, _, _, _) ->
          Hashtbl.replace known (mono_label id) ()
      | _ -> ())
    decls;
  let bodies =
    List.filter_map
      (function
        | MFunction (_, name, _, _, body) -> Some (ident_string name, body)
        | MFunctionMonomorph (id, _, _, body) -> Some (mono_label id, body)
        | MMethodMonomorph (id, _, _, body) -> Some (mono_label id, body)
        | _ -> None)
      decls
  in
  List.map
    (fun (name, body) ->
      let cw =
        { cw_allocators = allocators;
          cw_known = known;
          cw_decl_names = decl_names;
          cw_tiles = Hashtbl.create 8;
          cw_tile_temps = Hashtbl.create 8;
          cw_granule = granule;
          cw_live = 0;
          cw_peak = 0;
          cw_calls = [] }
      in
      let tiles = RegTile.tiles ~allocators body in
      List.iter
        (fun (tile: RegTile.tile) ->
          if tile.RegTile.t_name <> "" then
            Hashtbl.replace cw.cw_tiles tile.RegTile.t_name ();
          if tile.RegTile.t_tmp <> "" then
            Hashtbl.replace cw.cw_tile_temps tile.RegTile.t_tmp ())
        tiles;
      cap_walk_stmt cw body;
      { cs_name = name;
        cs_self_peak = cw.cw_peak;
        cs_calls = List.rev cw.cw_calls })
    bodies

let tarjan_sccs (count: int) (edges: (int * int) list array) : int list list =
  let index = Array.make count (-1) in
  let low = Array.make count 0 in
  let onstack = Array.make count false in
  let stack = ref [] in
  let next = ref 0 in
  let out = ref [] in
  let rec strong v =
    index.(v) <- !next;
    low.(v) <- !next;
    incr next;
    stack := v :: !stack;
    onstack.(v) <- true;
    List.iter
      (fun (w, _) ->
        if index.(w) = -1 then begin
          strong w;
          low.(v) <- min low.(v) low.(w)
        end
        else if onstack.(w) then low.(v) <- min low.(v) index.(w))
      edges.(v);
    if low.(v) = index.(v) then begin
      let comp = ref [] in
      let more = ref true in
      while !more do
        match !stack with
        | w :: rest ->
            stack := rest;
            onstack.(w) <- false;
            comp := w :: !comp;
            if w = v then more := false
        | [] -> more := false
      done;
      out := !comp :: !out
    end
  in
  for v = 0 to count - 1 do
    if index.(v) = -1 then strong v
  done;
  List.rev !out

let fold_cross_call ~capacity ~space (summaries: cap_summary list) : refusal list =
  let index = Hashtbl.create 16 in
  let nodes_rev = ref [] in
  List.iter
    (fun summary ->
      if not (Hashtbl.mem index summary.cs_name) then begin
        Hashtbl.add index summary.cs_name (List.length !nodes_rev);
        nodes_rev := summary :: !nodes_rev
      end)
    summaries;
  let nodes = Array.of_list (List.rev !nodes_rev) in
  let count = Array.length nodes in
  if count = 0 then []
  else begin
    let edges = Array.make count [] in
    Array.iteri
      (fun i node ->
        let per_callee = Hashtbl.create 4 in
        List.iter
          (fun (callee, live) ->
            match Hashtbl.find_opt index callee with
            | Some j -> (
                match Hashtbl.find_opt per_callee j with
                | Some old when old >= live -> ()
                | _ -> Hashtbl.replace per_callee j live)
            | None -> ())
          node.cs_calls;
        edges.(i) <-
          Hashtbl.fold (fun j live acc -> (j, live) :: acc) per_callee [])
      nodes;
    let total = Array.make count 0 in
    let peak_edge = Array.make count None in
    let reported = Array.make count false in
    Array.iteri
      (fun i node -> if node.cs_self_peak > capacity then reported.(i) <- true)
      nodes;
    let refusals = ref [] in
    List.iter
      (fun scc ->
        let in_scc i = List.mem i scc in
        let cyclic =
          List.length scc > 1
          || List.exists
               (fun i -> List.exists (fun (j, _) -> j = i) edges.(i))
               scc
        in
        let per_activation =
          List.fold_left
            (fun peak i -> max peak nodes.(i).cs_self_peak)
            0 scc
        in
        List.iter
          (fun i ->
            let best = ref nodes.(i).cs_self_peak in
            let best_edge = ref None in
            List.iter
              (fun (j, live) ->
                if not (in_scc j) then begin
                  let reach = live + total.(j) in
                  if reach > !best then begin
                    best := reach;
                    best_edge := Some (j, live)
                  end
                end)
              edges.(i);
            total.(i) <- !best;
            peak_edge.(i) <- !best_edge)
          scc;
        if cyclic && per_activation > 0 then begin
          let names =
            List.map (fun i -> nodes.(i).cs_name) scc |> List.sort String.compare
          in
          let cycle =
            match names with
            | [one] -> Printf.sprintf "'%s' calls itself" one
            | _ ->
                Printf.sprintf "the cycle '%s' recurses"
                  (String.concat " -> " names)
          in
          let what =
            Printf.sprintf
              "%s and places up to %d bytes in memory space '%s' per activation; \
               the recursion depth is not known at compile time, so its working \
               set is unbounded"
              cycle per_activation space
          in
          refusals := { r_code = "E6028"; r_what = what } :: !refusals;
          List.iter (fun i -> reported.(i) <- true) scc
        end
        else
          List.iter
            (fun i ->
              if total.(i) > capacity && nodes.(i).cs_self_peak <= capacity
                 && not reported.(i)
              then begin
                let path_rev = ref [i] in
                let hops_rev = ref [] in
                let cur = ref i in
                let more = ref true in
                let already = ref false in
                while !more do
                  match peak_edge.(!cur) with
                  | Some (next, live) ->
                      if reported.(next) then already := true;
                      hops_rev := (!cur, live) :: !hops_rev;
                      path_rev := next :: !path_rev;
                      cur := next
                  | None -> more := false
                done;
                (if not !already then begin
                   let path =
                     List.rev_map (fun idx -> nodes.(idx).cs_name) !path_rev
                   in
                   let terminal = !cur in
                   let held =
                     List.rev_map
                       (fun (idx, live) ->
                         Printf.sprintf "'%s' holds %d bytes across its call"
                           nodes.(idx).cs_name live)
                       !hops_rev
                     @ [ Printf.sprintf "'%s' itself peaks at %d bytes"
                           nodes.(terminal).cs_name
                           nodes.(terminal).cs_self_peak ]
                   in
                   let what =
                     Printf.sprintf
                       "the working set along call path '%s' in memory space '%s' \
                        peaks at %d bytes, over its %d byte capacity: %s"
                       (String.concat " -> " path)
                       space total.(i) capacity (String.concat ", " held)
                   in
                   refusals := { r_code = "E6027"; r_what = what } :: !refusals
                 end);
                List.iter (fun idx -> if in_scc idx then reported.(idx) <- true) scc
              end)
            scc)
      (tarjan_sccs count edges);
    List.rev !refusals
  end

let strict_requested (pragmas: pragma list) : bool =
  List.exists
    (function
      | LiquidPragma (kind, value)
        when String.lowercase_ascii (String.trim kind) = "hw_strict"
             && String.trim value = "" -> true
      | _ -> false)
    pragmas

let precheck_refusals ~(plan: string) ~(mono: mono_module)
    ~(machine_json: string option) ~(host_json: string option)
    ~(strict: bool) : refusal list =
  let plan_json = try Some (Yojson.Basic.from_string plan) with _ -> None in
  let plan_int key =
    match plan_json with
    | Some json -> (
        match profile_member key json with Some (`Int n) -> n | _ -> 0)
    | None -> 0
  in
  let refusals = ref [] in
  (match host_json with
  | Some text ->
      let step_max, stack_max = host_ceilings text in
      let steps = plan_int "steps" and depth = plan_int "depth" in
      (match step_max with
      | Some budget when steps > budget ->
          refusals :=
            { r_code = "E6047";
              r_what =
                Printf.sprintf
                  "the gate's own walk took %d step(s), over the host profile's \
                   StepMax of %d"
                  steps budget }
            :: !refusals
      | _ -> ());
      (match stack_max with
      | Some budget when depth > budget ->
          refusals :=
            { r_code = "E6047";
              r_what =
                Printf.sprintf
                  "the deepest declaration is %d deep, over the host profile's \
                   StackMax of %d"
                  depth budget }
            :: !refusals
      | _ -> ())
  | None -> ());
  (if strict then
     let dynamic = dynamic_allocations mono in
     if dynamic <> [] then
       refusals :=
         { r_code = "E6048";
           r_what =
             Printf.sprintf
               "`Liquid_Hw_Strict` refuses dynamic-size allocation(s) (%s): a \
                capacity check needs a statically known byte size or a bounded \
                capacity contract"
               (String.concat ", " dynamic) }
         :: !refusals);
  (match machine_json with
  | Some text -> (
      match machine_dram_limits text with
      | Some (capacity, granule) ->
          let summaries = call_summaries ~granule mono in
          List.iter
            (fun refusal -> refusals := refusal :: !refusals)
            (List.rev (fold_cross_call ~capacity ~space:"cpu_dram" summaries))
      | None -> ())
  | None -> ());
  List.rev !refusals

(* ── UL5's refinement rows ─────────────────────────────────────────────────
   `docs/UL5_REFINEMENT.md` §8 says the relation reaches MM0 as a *ledger*: one
   row per (figure, pass), whose arithmetic `mm0/refinement_ledger.mm0` states
   and `scripts/refinement-ledger-rows` turns into an instance mm0-c re-checks.

   This is the P3/P6 producer: it reports what this walk already computed — the
   static tiles with their byte spans and per-buffer ceilings (the span extent,
   for UL6's transfer plan), and the compiler arena the plan charges — rather
   than a second reading of the AST. The rows are read back out of
   {!plan_json}, so the certificate and the plan cannot disagree about a tile.

   `compiler_arena` is the host's declared `CompilerArena`, the ceiling
   `prob_kernel`'s fleet profile gives the compiler itself. It is a parameter
   and not a constant because it is a *host* figure: with no arena there is no
   P6 claim to make, and the row says `null` instead of inventing one. *)

(* The accelerator dtypes a tile can carry ({!RegTile.dtype_of_mono_ty} is the
   recognizer; this is the byte width the same dtype has in the plan). *)
let dtype_bytes = function
  | "f64" -> 8
  | "f32" -> 4
  | "f16" | "bf16" -> 2
  | "i8" | "i4" | "fp4" -> 1
  | _ -> 1

let refinement_rows_json ?compiler_arena ?step_max ?stack_max (mono: mono_module)
    : Yojson.Basic.t =
  let plan = Yojson.Basic.from_string (plan_json mono) in
  let placement key = match plan with `Assoc fields -> List.assoc_opt key fields | _ -> None in
  let ints = function `List items -> List.filter_map (function `Int n -> Some n | _ -> None) items | _ -> [] in
  let spans =
    match placement "registers" with
    | Some (`List tiles) ->
        List.concat_map
          (fun tile ->
            match tile with
            | `Assoc fields ->
                let str k = match List.assoc_opt k fields with Some (`String s) -> s | _ -> "" in
                let int k = match List.assoc_opt k fields with Some (`Int n) -> n | _ -> 0 in
                let name = str "name" and dtype = str "dtype" in
                let len = int "len" in
                let size = dtype_bytes dtype in
                let extent = len * size in
                let indices =
                  match List.assoc_opt "indices" fields with Some v -> ints v | None -> []
                in
                List.map
                  (fun index ->
                    `Assoc
                      [ ("clause", `String "P3");
                        ("tile", `String name);
                        ("dtype", `String dtype);
                        ("index", `Int index);
                        ("size", `Int size);
                        ("off", `Int (index * size));
                        ("extent", `Int extent) ])
                  indices
            | _ -> [])
          tiles
    | _ -> []
  in
  let ceilings =
    let seen = Hashtbl.create 8 in
    List.filter_map
      (fun span ->
        match span with
        | `Assoc fields -> (
            match List.assoc_opt "tile" fields, List.assoc_opt "extent" fields with
            | Some (`String tile), Some (`Int extent) when not (Hashtbl.mem seen tile) ->
                Hashtbl.add seen tile ();
                Some
                  (`Assoc
                    [ ("clause", `String "P3");
                      ("buffer", `String tile);
                      ("ceiling", `Int extent) ])
            | _ -> None)
        | _ -> None)
      spans
  in
  let lane = match placement "lane" with Some (`String l) -> l | _ -> "emit" in
  let arena = match placement "arena_bytes" with Some (`Int n) -> n | _ -> 0 in
  let steps = match placement "steps" with Some (`Int n) -> n | _ -> 0 in
  let depth = match placement "depth" with Some (`Int n) -> n | _ -> 0 in
  (* The monomorphic tree's own loop count. The CPS walk in `RefinementRows`
     counts the `While`s the lowering emitted, so it cannot notice a `for`/`while`
     the lowering never emitted: that build reports one fewer subject and every
     figure it states still adds up. This walk is over the tree before the
     lowering, so it is the denominator a short CPS walk has to match. *)
  let mono_loops =
    match placement "step_loops" with Some (`List loops) -> `Int (List.length loops) | _ -> `Int 0
  in
  `Assoc
    ([ ("module", (match placement "module" with Some v -> v | None -> `String ""));
       ("lane", `String lane);
       ("mono_loops", mono_loops);
       ("spans", `List spans) ]
     @ (if ceilings = [] then [] else [ ("ceilings", `List ceilings) ])
     @ [ ( "arena",
           `Assoc
             [ ("clause", `String "P6");
               ("pass", `String lane);
               ("bytes", `Int arena);
               ( "cap",
                 match compiler_arena with Some cap -> `Int cap | None -> `Null );
               ("steps", `Int steps);
               (* `step_max`/`stack_max` are host figures like the arena; absent
                  means the host declared none, and the row says `null` rather
                  than inventing a budget. *)
               ("step_max", match step_max with Some b -> `Int b | None -> `Null);
               ("depth", `Int depth);
               ("stack_max", match stack_max with Some b -> `Int b | None -> `Null) ] ) ])

(* The host's declared P6 ceilings. All three are host figures, so an absent
   one leaves `null` rather than a default: `scripts/refinement-ledger-rows`
   then refuses to state that half instead of checking a budget nobody set. *)
let declared_ceilings () : int option * int option * int option =
  let read name =
    match Sys.getenv_opt name with
    | Some text -> int_of_string_opt (String.trim text)
    | None -> None
  in
  (read "AUSTRAL_COMPILER_ARENA", read "AUSTRAL_STEP_MAX", read "AUSTRAL_STACK_MAX")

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

let verdict_of_json ?machine_profile ?host_profile (json: Yojson.Basic.t) : verdict =
  let certificate =
    match json with
    | `Assoc fields -> ( match List.assoc_opt "certificate" fields with Some c -> Some c | None -> None)
    | _ -> None
  in
  { v_module = Option.value ~default:"Module" (string_member "module" json);
    v_lane = Option.value ~default:"emit" (string_member "lane" json);
    v_admitted = bool_member "admitted" json;
    v_goals = int_member "goals" json;
    v_refusals = refusals_of json;
    v_sha256 = Option.bind certificate (string_member "sha256");
    v_dimacs = Option.bind certificate (string_member "dimacs");
    v_lrat = Option.bind certificate (string_member "lrat");
    v_lrat_checked = None;
    v_machine_profile = machine_profile;
    v_host_profile = host_profile }

(** The lane this build declares. `emit` is the Austral backend itself and
    crosses no seam; a SIRK/PCNL build says so here, and a name that is not a
    lane refuses the build rather than silently dropping the seam claim (which
    would admit a module whose path was never checked). *)
let lanes = [ "emit"; "standalone"; "sirk"; "pcnl" ]

(** UL1: the *profiles* a module may declare with the same pragma. A profile is
    not a lowering lane: it says which axiom profile the module's refinement
    obligations claim (`docs/ULTRAFINITIST_LIQUID_COMPILER.md` §1,
    `lib/liquid/UltrafinitistGate.ml`), where a lane says where its lowering
    runs. Keeping them apart is what lets a SIRK module be both
    `Liquid_Profile(Sirk)` and `Liquid_Profile(Ultrafinitist)` without one
    silently overwriting the other. *)
let profiles = [ "ultrafinitist" ]

(** UL1: the lanes a module declares for itself. `pragma
    Liquid_Profile(<lane>)` is a statement about the module — where its lowering
    runs — so it belongs beside the module's other claims, not in the shell of
    whoever invokes the compiler. The pragma may appear more than once only if
    every occurrence names the same lane; two different lanes are a conflict,
    not a last-one-wins. *)
let declared_profiles (pragmas: pragma list) : string list =
  List.filter_map
    (function
      | LiquidPragma (kind, lane)
        when String.lowercase_ascii (String.trim kind) = "profile" ->
          Some (String.lowercase_ascii (String.trim lane))
      | _ -> None)
    pragmas

(* EX6b: the machine SKU a module declares for itself. The value is a profile
   JSON path or the JSON text itself; the gate resolves it, so the profile name
   and provenance digest in the ledger describe the exact bytes the Rust pass
   read. *)
let declared_skus (pragmas: pragma list) : string list =
  List.filter_map
    (function
      | LiquidPragma (kind, value)
        when String.lowercase_ascii (String.trim kind) = "sku" ->
          Some (String.trim value)
      | _ -> None)
    pragmas

(** A module that names one lane, plus the conflict text when it names more. *)
let profile_lane (profiles: string list) : (string option * string option) =
  match profiles with
  | [] -> (None, None)
  | first :: rest ->
      if List.for_all (( = ) first) rest then (Some first, None)
      else (None, Some (String.concat "`, `" profiles))

let sha256_hex (text: string) : string =
  Digestif.SHA256.(to_hex (digest_string text))

let one_line (text: string) : string =
  String.map (fun c -> if c = '\n' || c = '\r' then ' ' else c) text

let read_profile_text ~(label: string) (value: string) : (string, string) result =
  let value = String.trim value in
  if value = "" then Error (label ^ " is empty")
  else if value.[0] = '{' then Ok value
  else
    try
      let ic = open_in_bin value in
      let n = in_channel_length ic in
      let text = really_input_string ic n in
      close_in ic;
      Ok text
    with Sys_error e ->
      Error (Printf.sprintf "%s=%s could not be read: %s" label value e)

let profile_evidence_of_text ~(label: string) (text: string) :
    (profile_evidence, string) result =
  try
    match Yojson.Basic.from_string text with
    | `Assoc fields ->
        let name =
          match List.assoc_opt "name" fields with
          | Some (`String s) when String.trim s <> "" -> String.trim s
          | _ -> failwith (label ^ " has no profile name")
        in
        let provenance =
          match List.assoc_opt "provenance" fields with
          | Some (`Assoc _ as p) -> Yojson.Basic.to_string p
          | Some (`String s) when String.trim s <> "" -> s
          | _ ->
              "per-space (the profile sha256 pins the declared provenance)"
        in
        Ok
          { pe_name = name;
            pe_sha256 = sha256_hex text;
            pe_provenance = one_line provenance;
            pe_json = text }
    | _ -> Error (label ^ " is not a JSON object")
  with
  | Yojson.Json_error e ->
      Error (Printf.sprintf "%s is not valid JSON: %s" label e)
  | Failure e -> Error e

let resolve_profile_value ~(label: string) (value: string) :
    (profile_evidence, string) result =
  match read_profile_text ~label value with
  | Error e -> Error e
  | Ok text -> profile_evidence_of_text ~label text

let with_env_override (var: string) (value: string) (f: unit -> 'a) : 'a =
  let old = Sys.getenv_opt var in
  Unix.putenv var value;
  Fun.protect
    ~finally:(fun () ->
      match old with Some v -> Unix.putenv var v | None -> Unix.putenv var "")
    f

(** The declared names, split into lanes and profiles. Only the lane half can
    conflict, because there is exactly one lowering lane to be in; two lanes
    are a contradiction, and a lane plus a profile is not. *)
let lanes_of (names : string list) : string list =
  List.filter (fun name -> List.mem name lanes) names

(** The first declared name that is neither a lane nor a profile, or `None`.
    `E6001` refuses it rather than dropping it silently. *)
let unknown_name (names : string list) : string option =
  List.find_opt
    (fun name -> (not (List.mem name lanes)) && not (List.mem name profiles))
    names

(** The lane this build is executed in: the module's own declaration when it has
    one, else `AUSTRAL_HW_LANE` (which stays for a tree that has not been
    annotated yet, and for the gate's own controls), else `emit`. *)
let declared_lane ?(profile : string option = None) () : string =
  match profile with
  | Some lane -> lane
  | None -> (
      match Sys.getenv_opt "AUSTRAL_HW_LANE" with
      | None -> "emit"
      | Some value ->
          let value = String.lowercase_ascii (String.trim value) in
          if value = "" then "emit" else value)

(** Where the DIMACS/LRAT pair is written. The certificate is a build artifact,
    so it is always written: a proof that only ever existed in the writer's
    memory is not one this process could check. `AUSTRAL_HW_CERT_DIR` overrides
    the default, which is a temporary directory *per process*: the suite runs
    several compilers at once, and a shared `<module>.cnf` would have one
    process reading the file another is truncating. *)
(* The default directory is scratch this process owns: the pair is checked here,
   before the verdict is returned, and what outlives the process is the hash and
   the verdict, not the files. Leaving it behind cost `/tmp` ~91 MB per compiler
   process (measured 2026-12-06: 1228 `austral-hw-certs-*` directories, 48 GB),
   which is what a full `make test` was filling the disk with. So the process
   removes its own directory on exit. `AUSTRAL_HW_CERT_DIR` is the caller's
   directory, kept for inspection, and is left exactly as it is. *)
let remove_certificate_dir dir : unit =
  (try
     Sys.readdir dir
     |> Array.iter (fun name ->
            try Sys.remove (Filename.concat dir name) with _ -> ());
     Unix.rmdir dir
   with _ -> ())

let certificate_dir () : string =
  match Sys.getenv_opt "AUSTRAL_HW_CERT_DIR" with
  | Some dir when String.trim dir <> "" -> dir
  | _ ->
      let dir =
        Filename.concat (Filename.get_temp_dir_name ())
          (Printf.sprintf "austral-hw-certs-%d" (Unix.getpid ()))
      in
      at_exit (fun () -> remove_certificate_dir dir);
      dir

(** Re-check the pair this process just wrote. An admitted build whose proof
    does not re-check is refused: the certificate is the admission, so a
    certificate that does not hold leaves nothing to admit. *)
let verify_certificate (verdict: verdict) : verdict =
  match verdict.v_dimacs, verdict.v_lrat with
  | Some dimacs, Some lrat -> (
      match LratBvCheck.verify_files ~dimacs ~lrat with
      | Ok checked -> { verdict with v_lrat_checked = Some checked }
      | Error why ->
          { verdict with
            v_admitted = false;
            v_refusals =
              verdict.v_refusals
              @ [ { r_code = "E6034";
                    r_what =
                      Printf.sprintf "%s: the certificate does not re-check: %s"
                        verdict.v_module why } ] })
  | _ -> verdict

(** Gate a monomorphic module. `None` means the bridge did not answer — which is
    a refusal, not a pass: the caller has no certificate to link. `outdir`
    receives `<module>.cnf` and `<module>.lrat`. *)
let gate ?(outdir = "") ?(pragmas : pragma list = []) (mono: mono_module)
    : verdict option =
  (* UL1: a declared name is either a lowering lane or a profile, and only the
     lane half can conflict — a module may claim `Sirk` and the ultrafinitist
     profile at once, but not two lanes. A name that is neither is still
     refused (`E6001`) rather than silently dropped. *)
  let declared = declared_profiles pragmas in
  let profile, conflict = profile_lane (lanes_of declared) in
  let unknown = unknown_name declared in
  let sku_value, sku_conflict = profile_lane (declared_skus pragmas) in
  let resolved_module_sku =
    match sku_value with
    | None -> Ok None
    | Some value -> (
        match resolve_profile_value ~label:"Liquid_Sku" value with
        | Ok evidence -> Ok (Some evidence)
        | Error why -> Error why)
  in
  let lane = declared_lane ~profile () in
  let unadmitted code what =
    let module_name = match mono with MonoModule (name, _) -> mod_name_string name in
    Some
      { v_module = module_name;
        v_lane = lane;
        v_admitted = false;
        v_goals = 0;
        v_refusals = [ { r_code = code; r_what = what } ];
        v_sha256 = None;
        v_dimacs = None;
        v_lrat = None;
        v_lrat_checked = None;
        v_machine_profile = None;
        v_host_profile = None }
  in
  match conflict with
  | Some declared ->
      unadmitted "E6001"
        (Printf.sprintf
           "this module declares conflicting hardware lanes (`%s`): \
            `pragma Liquid_Profile(<lane>)` names where the module's lowering \
            runs, so it may not say two different things"
           declared)
  | None when Option.is_some unknown ->
      unadmitted "E6001"
        (Printf.sprintf
           "`%s` is not a lowering lane; `pragma Liquid_Profile(<lane>)` and \
            AUSTRAL_HW_LANE declare `emit` (the default), `standalone`, `sirk` \
            or `pcnl`, and the profile the same pragma may name is \
            `ultrafinitist`"
           (Option.get unknown))
  | None when not (List.mem lane lanes) ->
      unadmitted "E6001"
        (Printf.sprintf
           "`%s` is not a lowering lane; `pragma Liquid_Profile(<lane>)` and \
            AUSTRAL_HW_LANE declare `emit` (the default), `standalone`, `sirk` \
            or `pcnl`" lane)
  | None when Option.is_some sku_conflict ->
      unadmitted "E6001"
        (Printf.sprintf
           "this module declares conflicting hardware SKUs (`%s`): \
            `pragma Liquid_Sku(<profile>)` names one target profile, so it may \
            not say two different things"
           (Option.get sku_conflict))
  | None when Result.is_error resolved_module_sku ->
      unadmitted "E6001"
        (Printf.sprintf
           "this module's `Liquid_Sku` profile could not be used: %s"
           (match resolved_module_sku with Error why -> why | Ok _ -> ""))
  | None ->
    (* UL5's producer hook: `AUSTRAL_REFINEMENT_ROWS` names the file the rows go
       to, `AUSTRAL_COMPILER_ARENA` the host's declared ceiling. Both are build
       inputs rather than defaults — a row with an invented arena would be a
       claim nobody made, so an absent ceiling leaves `cap: null` and
       `scripts/refinement-ledger-rows` refuses to state P6 from it. *)
    (match Sys.getenv_opt "AUSTRAL_REFINEMENT_ROWS" with
     | Some path when String.trim path <> "" -> (
         let (arena, step_max, stack_max) = declared_ceilings () in
         try
           let oc = open_out (String.trim path) in
           output_string oc
             (Yojson.Basic.to_string
                (refinement_rows_json ?compiler_arena:arena ?step_max ?stack_max mono));
           close_out oc
         with _ -> ())
     | _ -> ());
    let outdir = if outdir = "" then certificate_dir () else outdir in
    let module_machine =
      match resolved_module_sku with Ok value -> value | Error _ -> None
    in
    let env_profile var label =
      match Sys.getenv_opt var with
      | Some value when String.trim value <> "" -> (
          match resolve_profile_value ~label value with
          | Ok evidence -> Some evidence
          | Error _ -> None)
      | _ -> None
    in
    let machine_profile =
      match module_machine with
      | Some _ as evidence -> evidence
      | None -> env_profile "AUSTRAL_HW_MACHINE" "AUSTRAL_HW_MACHINE"
    in
    let host_profile = env_profile "AUSTRAL_HW_HOST" "AUSTRAL_HW_HOST" in
    let plan = plan_json ~lane mono in
    let machine_json = Option.map (fun p -> p.pe_json) machine_profile in
    let host_json = Option.map (fun p -> p.pe_json) host_profile in
    let extra_refusals =
      precheck_refusals ~plan ~mono ~machine_json ~host_json
        ~strict:(strict_requested pragmas)
    in
    let answer () =
      CamlCompiler_rust_bridge.hardware_gate plan outdir
    in
    let answer =
      match module_machine with
      | Some evidence -> with_env_override "AUSTRAL_HW_MACHINE" evidence.pe_json answer
      | None -> answer ()
    in
    match answer with
    | None -> None
    | Some json -> (
        try
          let verdict =
            verify_certificate
              (verdict_of_json ?machine_profile ?host_profile
                 (Yojson.Basic.from_string json))
          in
          let verdict =
            if extra_refusals = [] then verdict
            else
              { verdict with
                v_admitted = false;
                v_refusals = verdict.v_refusals @ extra_refusals;
                v_sha256 = None;
                v_dimacs = None;
                v_lrat = None;
                v_lrat_checked = None }
          in
          Some verdict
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
