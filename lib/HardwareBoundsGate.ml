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
  (* EX6b: the machine/host profiles the build was gated against (a module
     pragma, an explicit environment value, or the bridge default profile). *)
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
     `(name, first)`. Charged by nothing today; the gate refuses them by
     default unless a module declares `Liquid_Hw_Relaxed` or the allocation's
     function carries an `Allocation` bound. *)
  mutable dynamic_allocs: (string * int) list;
  (* EX6b unknown callees: calls through a function pointer, `(name, first)`.
     The callee is unknown at compile time, so the cross-call fold cannot bound
     its working set and refuses the module under a declared capacity. *)
  mutable fptr_calls: (string * int) list;
  (* EX6b loop trip counts: the product of the enclosing `for` loops whose
     bounds are constants (`Some 1` outside every loop), or `None` inside a
     `while` or a non-constant `for`. An allocation in a constant-trip loop is
     charged once per iteration because the arena never frees it; an
     allocation in an unknown-trip loop is charged at saturation and refused
     by the separate unbounded-loop scan (`E6051`). *)
  mutable loop_mult: int option;
  (* EX6b: `Liquid_Hw_Relaxed` opts the module out of the unknown-loop
     allocation bound: loops charge one iteration and E6051 is skipped. *)
  relaxed: bool;
  (* EX6b: the declared `Allocation` bound of the declaration being walked,
     when it has one. A dynamic-size allocation covered by the bound is charged
     in the placement plan at that bound, so E6009/E6010 see the bytes. *)
  mutable dynamic_bound: int option;
  (* EX6b loop bounds: the constants bound to temps before a `for` reads them. *)
  const_temps: (string, int64) Hashtbl.t;
  (* EX6b constant resolution: the module's `constant` initializers by name. *)
  consts: (string, mexpr) Hashtbl.t;
  (* EX6b union layouts: a union monomorph's widest case field count. *)
  unions: (Id.mono_id, int) Hashtbl.t;
}

let new_walk ?(allocators = []) ?(relaxed = false)
    ?(consts: (string, mexpr) Hashtbl.t = Hashtbl.create 4)
    ?(unions: (Id.mono_id, int) Hashtbl.t = Hashtbl.create 4) () =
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
    fptr_calls = [];
    loop_mult = Some 1;
    relaxed;
    dynamic_bound = None;
    const_temps = Hashtbl.create 16;
    consts;
    unions;
  }

(* The declaration's tiles, installed before its body is walked. A tile's
   elements are CPS variables, so the pointer itself places no word — reporting
   both would charge the buffer to memory it does not occupy. `allocators` is
   the module's allocator monomorphs, so a `Memory.allocateBuffer(n)` buffer and
   the CPS lowering's own tile set agree about what stays resident. *)
(* EX6b: the lowering promotes a recognized static tile only when sandbox
   lowering is off (`Compiler_cps.prepare_tiles`); under `AVM_LFI_SANDBOX` or
   `--lfi-sandbox` the allocation stays a heap block. The gate must use the
   same decision, or it would report registers and skip charges for a buffer
   the emitted code really allocates (including inside a `while` loop). *)
let body_tiles ?(allocators = []) (body: mstmt) : RegTile.tile list =
  if Compiler_cps.sandbox_lowering () then []
  else RegTile.tiles ~allocators body

let set_tiles ?(allocators = []) (w: walk) (body: mstmt) : unit =
  Hashtbl.reset w.tiles;
  Hashtbl.reset w.tile_temps;
  w.allocs <- [];
  w.dynamic_allocs <- [];
  w.fptr_calls <- [];
  w.loop_mult <- Some 1;
  w.dynamic_bound <- None;
  Hashtbl.reset w.const_temps;
  let tiles = body_tiles ~allocators body in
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

let place_param (w: walk) (MValueParameter (name, _ty)) ~(first: int) ~(last: int) : unit =
  place w ("param " ^ ident_string name) ~first ~last:(last + 1)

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

(* EX6b: a module-level `constant` is a compile-time value, so an allocation
   sized by one (`constant CAP: Index := 4; allocateBuffer(CAP)`) is static.
   The initializers are indexed by name; a constant may name another constant,
   so resolution is depth-bounded and stops on any non-literal shape. *)
let module_constants (MonoModule (_, decls) : mono_module) :
    (string, mexpr) Hashtbl.t =
  let consts = Hashtbl.create 16 in
  List.iter
    (function
      | MConstant (_, name, _ty, value) ->
          Hashtbl.replace consts (ident_string name) value
      | _ -> ())
    decls;
  consts

(* EX6b: record and union constructors lower to `__record_new`/`__union_new`,
   which allocate the constructed value in the module arena through `au_alloc`.
   Their byte sizes are the lowering's own: a record is `max(fields * 8, 8)`,
   and a union is `(max_fields + 1) * 8` from its monomorph layout (16 when the
   layout is not registered). *)
let union_fields_of_decls (MonoModule (_, decls) : mono_module) :
    (Id.mono_id, int) Hashtbl.t =
  let unions = Hashtbl.create 8 in
  List.iter
    (function
      | MUnionMonomorph (id, cases) ->
          let max_fields =
            List.fold_left
              (fun acc (MonoCase (_, slots)) -> max acc (List.length slots))
              0 cases
          in
          Hashtbl.replace unions id max_fields
      | _ -> ())
    decls;
  unions

let constructor_bytes ~(unions: (Id.mono_id, int) Hashtbl.t) (e: mexpr) :
    int option =
  match e with
  | MRecordConstructor (_, fields) -> Some (max (List.length fields * 8) 8)
  | MUnionConstructor (MonoNamedType id, _, _) -> (
      match Hashtbl.find_opt unions id with
      | Some max_fields -> Some ((max_fields + 1) * 8)
      | None -> Some 16)
  | MUnionConstructor (_, _, _) -> Some 16
  | _ -> None

(* EX6b local constant resolution: the frontend binds an integer literal to a
   temporary (`MLetTmp _t207, MIntConstant "0"`) before it is used, and a
   local `let` binding gets an `MInitialAssign` whose value may be constant.
   `temps` maps both to their known value. A mutated `var` is removed from the
   map, and a shadowing binding hides the outer entry for its scope. *)
(* EX6b constant arithmetic: the frontend turns `a + b`, `a - b`, `a * b`
   and `a / b` into calls to `Austral.Pervasive`'s `trapping*` methods. A
   constant expression over known values is still a compile-time constant, so
   `allocateBuffer(sizeof(Float64) * 2)` or `for i from 0 to n - 1` can be
   charged. Each operation is overflow-checked: a result that would wrap is
   not treated as a known constant. *)
(* Only `Austral.Pervasive`'s own trapping methods are arithmetic. A user
   function or method with a name that merely ends in `trappingAdd` (for
   example `faketrappingAdd`) returns what its body says, not the sum of its
   two arguments, so it must not be folded as a constant. *)
let const_arith_op (q: qident) : [ `Add | `Sub | `Mul | `Div ] option =
  if
    not
      (equal_module_name (source_module_name q)
         BuiltIn.pervasive_module_name)
  then None
  else
    match ident_string (original_name q) with
    | "trappingAdd" -> Some `Add
    | "trappingSubtract" -> Some `Sub
    | "trappingMultiply" -> Some `Mul
    | "trappingDivide" -> Some `Div
    | _ -> None

let checked_add64 a b =
  if (b > 0L && a > Int64.sub Int64.max_int b)
     || (b < 0L && a < Int64.add Int64.min_int b)
  then None
  else Some (Int64.add a b)

let checked_sub64 a b =
  if (b < 0L && a > Int64.add Int64.max_int b)
     || (b > 0L && a < Int64.sub Int64.min_int b)
  then None
  else Some (Int64.sub a b)

let checked_mul64 a b =
  if a = 0L || b = 0L then Some 0L
  else if b = -1L then
    if a = Int64.min_int then None else Some (Int64.neg a)
  else if b > 0L then
    if a > Int64.div Int64.max_int b || a < Int64.div Int64.min_int b
    then None
    else Some (Int64.mul a b)
  else
    if a < Int64.div Int64.max_int b || a > Int64.div Int64.min_int b
    then None
    else Some (Int64.mul a b)

let checked_div64 a b =
  if b = 0L || (a = Int64.min_int && b = -1L) then None
  else Some (Int64.div a b)

let rec const_bytes_in ?(depth = 8) (consts: (string, mexpr) Hashtbl.t)
    (temps: (string, int64) Hashtbl.t) (e: mexpr) : int64 option =
  if depth <= 0 then None
  else
    match e with
    | MIntConstant text -> Int64.of_string_opt (String.trim text)
    | MLocalVar (name, _) | MTemporary (name, _) ->
        Hashtbl.find_opt temps (ident_string name)
    | MConstVar (q, _) -> (
        match Hashtbl.find_opt consts (ident_string (original_name q)) with
        | Some value -> const_bytes_in ~depth:(depth - 1) consts temps value
        | None -> None)
    | MCast (inner, _) | MTypecast (inner, _) ->
        const_bytes_in ~depth consts temps inner
    | MSizeOf ty -> Some (Int64.of_int (mono_ty_bytes ty))
    | MNegation inner ->
        Option.map Int64.neg (const_bytes_in ~depth consts temps inner)
    | MConcreteFuncall (_, q, [ left; right ], _)
    | MConcreteMethodCall (_, q, [ left; right ], _) -> (
        match const_arith_op q,
              const_bytes_in ~depth:(depth - 1) consts temps left,
              const_bytes_in ~depth:(depth - 1) consts temps right with
        | Some `Add, Some a, Some b -> checked_add64 a b
        | Some `Sub, Some a, Some b -> checked_sub64 a b
        | Some `Mul, Some a, Some b -> checked_mul64 a b
        | Some `Div, Some a, Some b -> checked_div64 a b
        | _ -> None)
    | _ -> None

let hide_consts (temps: (string, int64) Hashtbl.t) (names: string list) =
  let saved =
    List.map (fun name -> (name, Hashtbl.find_opt temps name)) names
  in
  List.iter (Hashtbl.remove temps) names;
  saved

let restore_consts (temps: (string, int64) Hashtbl.t) saved =
  List.iter
    (fun (name, value) ->
      match value with
      | Some n -> Hashtbl.replace temps name n
      | None -> Hashtbl.remove temps name)
    saved

let checked_product (a: int64) (b: int64) : int option =
  if a <= 0L || b <= 0L then None
  else if a > Int64.div Int64.max_int b then Some max_int
  else
    let bytes = Int64.mul a b in
    if bytes > Int64.of_int max_int then Some max_int
    else Some (Int64.to_int bytes)

(* A negative constant size or count is not a zero-byte allocation: the
   lowering passes it to `au_calloc`, so it must be charged and refused, not
   dropped. Saturate it to the largest byte figure like an overflow. *)
let checked_allocation_product (a: int64) (b: int64) : int option =
  if a < 0L || b < 0L then Some max_int
  else checked_product a b

(* A one-argument allocation size (`au_realloc`'s total bytes): zero charges
   nothing, a negative figure saturates like a negative product, and a figure
   over OCaml's `max_int` saturates so the placement gate refuses it. *)
let checked_allocation_bytes (b: int64) : int option =
  if b < 0L then Some max_int
  else if b = 0L then None
  else if b > Int64.of_int max_int then Some max_int
  else Some (Int64.to_int b)

let checked_mul_int (a: int) (b: int) : int option =
  if a < 0 || b < 0 || (a > 0 && b > max_int / a) then None
  else Some (a * b)

(* The multiplier of a loop body against its enclosing loop. An empty
   constant range (`from 1 to 0`) executes no iteration, so its product is 0
   even inside an unknown outer loop (whose multiplier is `None`). *)
let loop_product (outer: int option) (iterations: int option) : int option =
  match outer, iterations with
  | Some 0, _ -> Some 0
  | _, Some 0 -> Some 0
  | Some mult, Some iterations -> checked_mul_int mult iterations
  | _ -> None

(* EX6b: a `for i from A to B` loop runs `B - A + 1` times (inclusive, as the
   lowering does); two constant bounds give that count, anything else is
   unknown. A `while` loop is always unknown. *)
let loop_iterations (consts: (string, mexpr) Hashtbl.t)
    (temps: (string, int64) Hashtbl.t) (from_value: mexpr)
    (to_value: mexpr) : int option =
  match const_bytes_in consts temps from_value,
        const_bytes_in consts temps to_value with
  | Some lo, Some hi ->
      if hi < lo then Some 0
      else
        (match checked_sub64 hi lo with
        | None -> None
        | Some diff ->
            if diff >= Int64.of_int (max_int - 1) then None
            else Some (Int64.to_int diff + 1))
  | _ -> None

let allocation_bytes (consts: (string, mexpr) Hashtbl.t)
    (temps: (string, int64) Hashtbl.t) (allocators: RegTile.allocators)
    (e: mexpr) : int option =
  match e with
  | MEmbed (_, code, [size; count]) when String.trim code = "au_calloc($1, $2)" -> (
      match const_bytes_in consts temps size, const_bytes_in consts temps count with
      | Some s, Some c -> checked_allocation_product s c
      | _ -> None)
  | MEmbed (_, code, [_ptr; total]) when String.trim code = "au_realloc($1, $2)" -> (
      match const_bytes_in consts temps total with
      | Some bytes -> checked_allocation_bytes bytes
      | None -> None)
  | MGenericFuncall (id, [count], _rt) -> (
      match List.assoc_opt id allocators, const_bytes_in consts temps count with
      | Some pointer_ty, Some c -> (
          match RegTile.element_of pointer_ty with
          | Some element ->
              let size = mono_ty_bytes element in
              if size <= 0 then None
              else checked_allocation_product (Int64.of_int size) c
          | None -> None)
      | _ -> None)
  | _ -> None

(* EX6b strict mode: an allocation call whose size (or count) is not a
   compile-time constant. It is the shape `allocateBuffer(count)` or
   `allocateExact((count * 3) + 16)` takes, and it cannot be charged against a
   declared capacity until the module bounds it. *)
let allocation_is_dynamic (consts: (string, mexpr) Hashtbl.t)
    (temps: (string, int64) Hashtbl.t) (allocators: RegTile.allocators)
    (e: mexpr) : bool =
  match e with
  | MEmbed (_, code, [size; count]) when String.trim code = "au_calloc($1, $2)" ->
      Option.is_none (const_bytes_in consts temps size)
      || Option.is_none (const_bytes_in consts temps count)
  | MEmbed (_, code, [_ptr; total]) when String.trim code = "au_realloc($1, $2)" ->
      Option.is_none (const_bytes_in consts temps total)
  | MGenericFuncall (id, [count], _rt) when List.mem_assoc id allocators ->
      Option.is_none (const_bytes_in consts temps count)
  | _ -> false

let charge_allocation_bytes (w: walk) ~(name: string) ~(first: int)
    (bytes: int) : unit =
  match w.loop_mult with
  | None -> w.allocs <- (name, max_int, first) :: w.allocs
  | Some mult -> (
      match checked_mul_int bytes mult with
      | Some 0 -> ()
      | Some total -> w.allocs <- (name, total, first) :: w.allocs
      | None ->
          (* The per-iteration byte count times the trip count overflows: the
             total is still a known oversized figure, so saturate to the
             largest byte count and let the placement gate refuse it (E6009)
             instead of charging one iteration. *)
          w.allocs <- (name, max_int, first) :: w.allocs)

let charge_allocation (w: walk) ~(name: string) ~(first: int) (e: mexpr) : unit =
  match allocation_bytes w.consts w.const_temps w.allocators e with
  | Some bytes -> charge_allocation_bytes w ~name ~first bytes
  | None -> (
      match constructor_bytes ~unions:w.unions e with
      | Some bytes -> charge_allocation_bytes w ~name ~first bytes
      | None ->
          if allocation_is_dynamic w.consts w.const_temps w.allocators e then begin
            match w.dynamic_bound with
            | Some bytes -> charge_allocation_bytes w ~name ~first bytes
            | None -> w.dynamic_allocs <- (name, first) :: w.dynamic_allocs
          end)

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
      let key = ident_string name in
      let saved = hide_consts w.const_temps [ key ] in
      let last = walk_stmt w body in
      restore_consts w.const_temps saved;
      if not (Hashtbl.mem w.tiles key) then
        place w ("local " ^ key) ~first:start ~last:(last + 1);
      last
  | MDestructure (bindings, value, body) ->
      let _ = walk_expr w value in
      let names = List.map (fun (MonoBinding { name; _ }) -> ident_string name) bindings in
      let saved = hide_consts w.const_temps names in
      let last = walk_stmt w body in
      restore_consts w.const_temps saved;
      List.iter
        (fun (MonoBinding { name; ty = _; rename = _ }) ->
          place w ("local " ^ ident_string name) ~first:start ~last:(last + 1))
        bindings;
      last
  | MAssign (left, right) -> max (walk_expr w left) (walk_expr w right)
  | MAssignVar (name, value) ->
      let key = ident_string (original_name name) in
      if not (Hashtbl.mem w.tiles key || Hashtbl.mem w.tile_temps key) then
        charge_allocation w ~name:("alloc " ^ key) ~first:start value;
      (* A reassigned variable is no longer a compile-time constant. *)
      Hashtbl.remove w.const_temps key;
      walk_expr ~skip_alloc:true w value
  | MInitialAssign (name, value) ->
      let key = ident_string (original_name name) in
      if not (Hashtbl.mem w.tiles key || Hashtbl.mem w.tile_temps key) then
        charge_allocation w ~name:("alloc " ^ key) ~first:start value;
      let last = walk_expr ~skip_alloc:true w value in
      (match const_bytes_in w.consts w.const_temps value with
      | Some n -> Hashtbl.replace w.const_temps key n
      | None -> Hashtbl.remove w.const_temps key);
      last
  | MIf (condition, then_branch, else_branch) ->
      let _ = walk_expr w condition in
      max (walk_stmt w then_branch) (walk_stmt w else_branch)
  | MCase (scrutinee, whens, _) ->
      let after = walk_expr w scrutinee in
      List.fold_left
        (fun acc (MTypedWhen (_, bindings, body)) ->
          let names =
            List.map (fun (MonoBinding { name; _ }) -> ident_string name) bindings
          in
          let saved = hide_consts w.const_temps names in
          let last = walk_stmt w body in
          restore_consts w.const_temps saved;
          List.iter
            (fun (MonoBinding { name; ty = _; rename = _ }) ->
              place w ("case " ^ ident_string name) ~first:start ~last:(last + 1))
            bindings;
          max acc last)
        after whens
  | MWhile (condition, body) ->
      (* The condition is re-evaluated on every iteration, so an allocation
         there is in the unknown-trip loop too, not outside it. *)
      let saved = w.loop_mult in
      (* A `while` inside a zero-trip constant loop never runs either, so the
         enclosing multiplier 0 is kept; otherwise its trip count is unknown. *)
      w.loop_mult <-
        (if w.relaxed then saved
         else match saved with Some 0 -> Some 0 | _ -> None);
      let _ = walk_expr w condition in
      (* A loop is the shape a lane stages a step through: its iteration is a
         step across the lane's seam, so the walk reports where it begins. *)
      w.loops <- start :: w.loops;
      let last = walk_stmt w body in
      w.loop_mult <- saved;
      last
  | MFor (index, from_value, to_value, body) ->
      let _ = walk_expr w from_value in
      let _ = walk_expr w to_value in
      w.loops <- start :: w.loops;
      let saved = w.loop_mult in
      if not w.relaxed then
        w.loop_mult <-
          loop_product w.loop_mult
            (loop_iterations w.consts w.const_temps from_value to_value);
      let index_key = ident_string index in
      let hidden = hide_consts w.const_temps [ index_key ] in
      let last = walk_stmt w body in
      restore_consts w.const_temps hidden;
      w.loop_mult <- saved;
      place w ("for " ^ index_key) ~first:start ~last:(last + 1);
      last
  | MBorrow { original = _; rename; region = _; orig_type = _; ref_type = _; body; mode = _ } ->
      let key = ident_string rename in
      let saved = hide_consts w.const_temps [ key ] in
      let last = walk_stmt w body in
      restore_consts w.const_temps saved;
      place w ("borrow " ^ key) ~first:start ~last:(last + 1);
      last
  | MBlock (first, second) ->
      let _ = walk_stmt w first in
      walk_stmt w second
  | MDiscarding value -> walk_expr w value
  | MReturn value -> walk_expr w value
  | MLetTmp (name, _ty, value) ->
      let key = ident_string name in
      (match const_bytes_in w.consts w.const_temps value with
      | Some n -> Hashtbl.replace w.const_temps key n
      | None -> Hashtbl.remove w.const_temps key);
      if not (Hashtbl.mem w.seen_temps key) then begin
        Hashtbl.add w.seen_temps key ();
        place w ("temp " ^ key) ~first:start ~last:(start + 1)
      end;
      if not (Hashtbl.mem w.tile_temps key) then
        charge_allocation w ~name:("alloc " ^ key) ~first:start value;
      walk_expr ~skip_alloc:true w value
  | MAssignTmp (name, value) ->
      Hashtbl.remove w.const_temps (ident_string name);
      walk_expr w value

and walk_expr ?(skip_alloc = false) (w: walk) (e: mexpr) : int =
  let start = bump w in
  (* Charge a statically-sized allocation at any expression position, not only
     in a binding: a returned or passed allocation still lives for the
     function's lifetime. Binding sites skip the root because they already
     charged it under the binding's name (and a static tile's allocation is not
     charged at all). *)
  if not skip_alloc then
    charge_allocation w ~name:"allocation" ~first:start e;
  match e with
  | MNilConstant | MBoolConstant _ | MIntConstant _ | MFloatConstant _
  | MStringConstant _ | MConstVar _ | MParamVar _ | MLocalVar _ | MTemporary _
  | MGenericFunVar _ | MConcreteFunVar _ | MSizeOf _ -> start
  | MConcreteFuncall (_, _, args, _)
  | MGenericFuncall (_, args, _)
  | MConcreteMethodCall (_, _, args, _)
  | MGenericMethodCall (_, _, args, _)
  | MEmbed (_, _, args) ->
      List.fold_left (fun acc arg -> max acc (walk_expr w arg)) start args
  | MFptrCall (id, args, _) ->
      (* An empty constant loop range (`from 1 to 0`) never runs, so its
         indirect call is not a call site that reaches the capacity check. *)
      if w.loop_mult <> Some 0 then
        w.fptr_calls <- (ident_string id, start) :: w.fptr_calls;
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

(* A concrete instance method is emitted under its instance-method id
   (`Compiler_cps.concrete_method_symbol`), so the summaries and the placement
   walk name it the same way. *)
let concrete_method_label (InsMethId n) = Printf.sprintf "concrete_method_%d" n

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
let plan_json ?(lane = "emit") ?(allocation_bounds = []) ?(relaxed = false)
    (MonoModule (module_name, decls) : mono_module) : string =
  let allocators = RegTile.allocators_of_decls decls in
  let consts = module_constants (MonoModule (module_name, decls)) in
  let unions = union_fields_of_decls (MonoModule (module_name, decls)) in
  let w = new_walk ~allocators ~relaxed ~consts ~unions () in
  let set_bound name =
    w.dynamic_bound <- List.assoc_opt name allocation_bounds
  in
  List.iter
    (fun decl ->
      match decl with
      | MFunction (_, name, params, _rt, body) ->
          let first = w.step + 1 in
          set_tiles ~allocators w body;
          set_bound (ident_string name);
          let last = walk_stmt w body in
          flush_allocations w ~last;
          List.iter (fun param -> place_param w param ~first ~last) params
      | MFunctionMonomorph (id, params, _rt, body) ->
          let first = w.step + 1 in
          set_tiles ~allocators w body;
          set_bound (mono_label id);
          let last = walk_stmt w body in
          flush_allocations w ~last;
          let name = mono_label id in
          List.iter
            (fun (MValueParameter (param, _)) ->
              place w ("param " ^ ident_string param ^ "@" ^ name) ~first ~last:(last + 1))
            params
      | MMethodMonomorph (id, params, _rt, body) ->
          let first = w.step + 1 in
          set_tiles ~allocators w body;
          set_bound (mono_label id);
          let last = walk_stmt w body in
          flush_allocations w ~last;
          let name = mono_label id in
          List.iter
            (fun (MValueParameter (param, _)) ->
              place w ("param " ^ ident_string param ^ "@" ^ name) ~first ~last:(last + 1))
            params
      | MConstant (_, name, _ty, value) ->
          set_bound "";
          let _ = walk_expr w value in
          let last = w.step in
          flush_allocations w ~last;
          place w ("constant " ^ ident_string name) ~first:1 ~last:(last + 1)
      | MConcreteInstance (_, _, _, methods) ->
          List.iter
            (fun (MConcreteMethod (id, _name, params, _rt, body)) ->
              let first = w.step + 1 in
              set_tiles ~allocators w body;
              let name = concrete_method_label id in
              set_bound name;
              let last = walk_stmt w body in
              flush_allocations w ~last;
              List.iter
                (fun (MValueParameter (param, _)) ->
                  place w ("param " ^ ident_string param ^ "@" ^ name)
                    ~first ~last:(last + 1))
                params)
            methods
      | MRecord _ | MRecordMonomorph _ | MUnion _ | MUnionMonomorph _
      | MForeignFunction _ -> ())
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
        | MConcreteInstance (_, _, _, methods) ->
            List.fold_left
              (fun deepest (MConcreteMethod (_, _, _, _, body)) ->
                max deepest (stmt_depth body))
              deepest methods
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
   `steps`/`depth` (`E6047`), and an allocation whose byte size is not a
   compile-time constant is refused (`E6048`) by default unless the module
   declares `Liquid_Hw_Relaxed` or the allocation's function carries an
   `Allocation` bound. *)

let alignment_up bytes granule =
  if granule <= 1 then bytes
  else
    let rem = bytes mod granule in
    if rem = 0 then bytes
    else if bytes > max_int - (granule - rem) then max_int
    else bytes + (granule - rem)

(* The module's dynamic-size allocations, at every expression position (a
   binding, a return, a call argument or a nested expression). A binding is
   named `alloc <name>`; any other shape is named `dynamic allocation`.
   `scan_expr ~skip_root` avoids recording a binding's own value twice. *)
let dynamic_allocations (MonoModule (module_name, decls) : mono_module) :
    (string * string) list =
  let allocators = RegTile.allocators_of_decls decls in
  let consts = module_constants (MonoModule (module_name, decls)) in
  let is_dynamic temps =
    allocation_is_dynamic consts temps allocators
  in
  let rec scan_expr ?(skip_root = false) temps acc (e: mexpr) : string list =
    let acc =
      if (not skip_root) && is_dynamic temps e then "dynamic allocation" :: acc
      else acc
    in
    match e with
    | MNilConstant | MBoolConstant _ | MIntConstant _ | MFloatConstant _
    | MStringConstant _ | MConstVar _ | MParamVar _ | MLocalVar _
    | MTemporary _ | MGenericFunVar _ | MConcreteFunVar _ | MSizeOf _ -> acc
    | MConcreteFuncall (_, _, args, _) | MGenericFuncall (_, args, _)
    | MConcreteMethodCall (_, _, args, _) | MGenericMethodCall (_, _, args, _)
    | MFptrCall (_, args, _) | MEmbed (_, _, args) ->
        List.fold_left (scan_expr temps) acc args
    | MCast (inner, _) | MNegation inner | MDeref inner | MTypecast (inner, _)
    | MSlotAccessor (inner, _, _) | MPointerSlotAccessor (inner, _, _) ->
        scan_expr temps acc inner
    | MComparison (_, left, right) | MConjunction (left, right)
    | MDisjunction (left, right) | MArrayIndex (left, right, _)
    | MSpanIndex (left, right, _) ->
        scan_expr temps (scan_expr temps acc left) right
    | MIfExpression (condition, then_value, else_value) ->
        scan_expr temps
          (scan_expr temps (scan_expr temps acc condition) then_value)
          else_value
    | MRecordConstructor (_, fields) | MUnionConstructor (_, _, fields) ->
        List.fold_left
          (fun acc (_, field) -> scan_expr temps acc field)
          acc fields
  and scan_stmt temps acc (s: mstmt) : string list =
    match s with
    | MSkip -> acc
    | MLet (name, _, body) ->
        let saved = hide_consts temps [ ident_string name ] in
        let acc = scan_stmt temps acc body in
        restore_consts temps saved;
        acc
    | MDestructure (bindings, value, body) ->
        let acc = scan_expr temps acc value in
        let names =
          List.map (fun (MonoBinding { name; _ }) -> ident_string name) bindings
        in
        let saved = hide_consts temps names in
        let acc = scan_stmt temps acc body in
        restore_consts temps saved;
        acc
    | MAssign (left, right) -> scan_expr temps (scan_expr temps acc left) right
    | MAssignVar (name, value) ->
        let label = "alloc " ^ ident_string (original_name name) in
        let root_dynamic = is_dynamic temps value in
        let acc = if root_dynamic then label :: acc else acc in
        Hashtbl.remove temps (ident_string (original_name name));
        scan_expr ~skip_root:root_dynamic temps acc value
    | MInitialAssign (name, value) ->
        let label = "alloc " ^ ident_string (original_name name) in
        let root_dynamic = is_dynamic temps value in
        let acc = if root_dynamic then label :: acc else acc in
        let acc = scan_expr ~skip_root:root_dynamic temps acc value in
        let key = ident_string (original_name name) in
        (match const_bytes_in consts temps value with
        | Some n -> Hashtbl.replace temps key n
        | None -> Hashtbl.remove temps key);
        acc
    | MIf (condition, then_branch, else_branch) ->
        scan_stmt temps
          (scan_stmt temps (scan_expr temps acc condition) then_branch)
          else_branch
    | MCase (scrutinee, whens, _) ->
        List.fold_left
          (fun acc (MTypedWhen (_, bindings, branch)) ->
            let names =
              List.map (fun (MonoBinding { name; _ }) -> ident_string name)
                bindings
            in
            let saved = hide_consts temps names in
            let acc = scan_stmt temps acc branch in
            restore_consts temps saved;
            acc)
          (scan_expr temps acc scrutinee) whens
    | MWhile (condition, body) ->
        scan_stmt temps (scan_expr temps acc condition) body
    | MFor (index, from_value, to_value, body) ->
        let acc = scan_expr temps (scan_expr temps acc from_value) to_value in
        (* An empty constant range (`from 1 to 0`) runs no iteration, so its
           body allocates nothing and must not raise E6048. *)
        if loop_iterations consts temps from_value to_value = Some 0 then acc
        else
          let saved = hide_consts temps [ ident_string index ] in
          let acc = scan_stmt temps acc body in
          restore_consts temps saved;
          acc
    | MBorrow { rename; body; _ } ->
        let saved = hide_consts temps [ ident_string rename ] in
        let acc = scan_stmt temps acc body in
        restore_consts temps saved;
        acc
    | MBlock (first, second) ->
        scan_stmt temps (scan_stmt temps acc first) second
    | MDiscarding value | MReturn value -> scan_expr temps acc value
    | MLetTmp (name, _ty, value) ->
        let label = "alloc " ^ ident_string name in
        let root_dynamic = is_dynamic temps value in
        let acc = if root_dynamic then label :: acc else acc in
        let acc = scan_expr ~skip_root:root_dynamic temps acc value in
        let key = ident_string name in
        (match const_bytes_in consts temps value with
        | Some n -> Hashtbl.replace temps key n
        | None -> Hashtbl.remove temps key);
        acc
    | MAssignTmp (name, value) ->
        Hashtbl.remove temps (ident_string name);
        scan_expr temps acc value
  in
  List.concat_map
    (fun decl ->
      match decl with
      | MFunction (_, name, _, _, body) ->
          let fn = ident_string name in
          let temps = Hashtbl.create 16 in
          List.rev_map (fun n -> (fn, n)) (List.rev (scan_stmt temps [] body))
      | MFunctionMonomorph (id, _, _, body) ->
          (* The allocator monomorphs' own bodies are the allocation primitive,
             not an allocation site in this module. *)
          if List.mem_assoc id allocators then []
          else
            let fn = mono_label id in
            let temps = Hashtbl.create 16 in
            List.rev_map (fun n -> (fn, n)) (List.rev (scan_stmt temps [] body))
      | MMethodMonomorph (id, _, _, body) ->
          let fn = mono_label id in
          let temps = Hashtbl.create 16 in
          List.rev_map (fun n -> (fn, n)) (List.rev (scan_stmt temps [] body))
      | MConstant (_, _, _, value) ->
          List.rev_map (fun n -> ("", n))
            (List.rev (scan_expr (Hashtbl.create 4) [] value))
      | MConcreteInstance (_, _, _, methods) ->
          List.concat_map
            (fun (MConcreteMethod (id, _, _, _, body)) ->
              let fn = concrete_method_label id in
              let temps = Hashtbl.create 16 in
              List.rev_map (fun n -> (fn, n)) (List.rev (scan_stmt temps [] body)))
            methods
      | MRecord _ | MRecordMonomorph _ | MUnion _ | MUnionMonomorph _
      | MForeignFunction _ -> [])
    decls

(* EX6b: allocation sites inside a loop whose trip count is not a static
   constant. The installed arena never frees, so every iteration adds a new
   block and the working set is unbounded; the scanner names each site for the
   `E6051` refusal. *)
let unbounded_loop_allocations (MonoModule (module_name, decls) : mono_module) :
    (string * string) list =
  let allocators = RegTile.allocators_of_decls decls in
  let consts = module_constants (MonoModule (module_name, decls)) in
  let unions = union_fields_of_decls (MonoModule (module_name, decls)) in
  let is_alloc temps e =
    allocation_bytes consts temps allocators e <> None
    || constructor_bytes ~unions e <> None
    || allocation_is_dynamic consts temps allocators e
  in
  let label_of temps e =
    if allocation_is_dynamic consts temps allocators e then "dynamic allocation"
    else "allocation"
  in
  (* A static tile is promoted to register variables by the lowering, so no
     heap block is allocated for it inside a loop either. The names of the
     tile's local and its allocation temporary are bound to the current
     declaration before it is scanned, the same way the placement walk skips
     a tile's charge. *)
  let tile_names : (string, unit) Hashtbl.t = Hashtbl.create 8 in
  let set_tiles body =
    Hashtbl.reset tile_names;
    List.iter
      (fun (tile: RegTile.tile) ->
        Hashtbl.replace tile_names tile.RegTile.t_name ();
        if tile.RegTile.t_tmp <> "" then
          Hashtbl.replace tile_names tile.RegTile.t_tmp ())
      (body_tiles ~allocators body)
  in
  (* EX6b: a call to a local callee that allocates is an allocation site of
     the caller too. The callee allocates when its body allocates directly or
     calls another local callee that does; the arena never frees, so a call
     inside an unknown-trip loop adds one block per iteration. *)
  let allocating : (string, unit) Hashtbl.t = Hashtbl.create 8 in
  let decl_names = Hashtbl.create 16 in
  let meth_names = Hashtbl.create 8 in
  let known = Hashtbl.create 32 in
  let foreign_ids = Hashtbl.create 8 in
  let call_bodies = ref [] in
  List.iter
    (function
      | MFunction (id, name, _, _, body) ->
          let label = ident_string name in
          Hashtbl.replace decl_names id label;
          Hashtbl.replace known label ();
          call_bodies := (label, body) :: !call_bodies
      | MForeignFunction (id, name, _, _, _, _) ->
          let label = ident_string name in
          Hashtbl.replace decl_names id label;
          Hashtbl.replace known label ();
          Hashtbl.replace foreign_ids id ()
      | MFunctionMonomorph (id, _, _, body) ->
          let label = mono_label id in
          Hashtbl.replace known label ();
          if not (List.mem_assoc id allocators) then
            call_bodies := (label, body) :: !call_bodies
      | MMethodMonomorph (id, _, _, body) ->
          let label = mono_label id in
          Hashtbl.replace known label ();
          call_bodies := (label, body) :: !call_bodies
      | MConcreteInstance (_, _, _, methods) ->
          List.iter
            (fun (MConcreteMethod (id, _, _, _, body)) ->
              let label = concrete_method_label id in
              Hashtbl.replace meth_names id label;
              Hashtbl.replace known label ();
              call_bodies := (label, body) :: !call_bodies)
            methods
      | _ -> ())
    decls;
  let call_bodies = List.rev !call_bodies in
  let resolve_concrete decl_id q =
    if Hashtbl.mem foreign_ids decl_id then None
    else
      match Hashtbl.find_opt decl_names decl_id with
      | Some name -> Some name
      | None ->
          if equal_module_name (source_module_name q) module_name then
            let name = ident_string (original_name q) in
            if Hashtbl.mem known name then Some name else None
          else None
  in
  let resolve_method meth_id q =
    match Hashtbl.find_opt meth_names meth_id with
    | Some name -> Some name
    | None ->
        if equal_module_name (source_module_name q) module_name then
          let name = ident_string (original_name q) in
          if Hashtbl.mem known name then Some name else None
        else None
  in
  let callee_label e =
    match e with
    | MConcreteFuncall (decl_id, q, _, _) -> resolve_concrete decl_id q
    | MConcreteMethodCall (meth_id, q, _, _) -> resolve_method meth_id q
    | MGenericFuncall (id, _, _) | MGenericMethodCall (_, id, _, _) ->
        let name = mono_label id in
        if Hashtbl.mem known name then Some name else None
    | _ -> None
  in
  let rec scan_expr ~(unknown: bool) ~(skip_root: bool)
      (temps: (string, int64) Hashtbl.t) acc (e: mexpr) : string list =
    let acc =
      if unknown && (not skip_root) && is_alloc temps e then
        label_of temps e :: acc
      else acc
    in
    match e with
    | MNilConstant | MBoolConstant _ | MIntConstant _ | MFloatConstant _
    | MStringConstant _ | MConstVar _ | MParamVar _ | MConcreteFunVar _
    | MLocalVar _ | MTemporary _ | MGenericFunVar _ | MSizeOf _ -> acc
    | MConcreteFuncall (_, _, args, _) | MGenericFuncall (_, args, _)
    | MConcreteMethodCall (_, _, args, _) | MGenericMethodCall (_, _, args, _)
    | MFptrCall (_, args, _) | MEmbed (_, _, args) ->
        let acc =
          if unknown then
            match callee_label e with
            | Some name when Hashtbl.mem allocating name ->
                ("call to " ^ name) :: acc
            | _ -> acc
          else acc
        in
        List.fold_left
          (fun acc arg -> scan_expr ~unknown ~skip_root:false temps acc arg)
          acc args
    | MCast (inner, _) | MNegation inner | MDeref inner | MTypecast (inner, _)
    | MSlotAccessor (inner, _, _) | MPointerSlotAccessor (inner, _, _) ->
        scan_expr ~unknown ~skip_root:false temps acc inner
    | MComparison (_, left, right) | MConjunction (left, right)
    | MDisjunction (left, right) | MArrayIndex (left, right, _)
    | MSpanIndex (left, right, _) ->
        scan_expr ~unknown ~skip_root:false temps
          (scan_expr ~unknown ~skip_root:false temps acc left) right
    | MIfExpression (condition, then_value, else_value) ->
        scan_expr ~unknown ~skip_root:false temps
          (scan_expr ~unknown ~skip_root:false temps
             (scan_expr ~unknown ~skip_root:false temps acc condition)
             then_value)
          else_value
    | MRecordConstructor (_, fields) | MUnionConstructor (_, _, fields) ->
        List.fold_left
          (fun acc (_, field) ->
            scan_expr ~unknown ~skip_root:false temps acc field)
          acc fields
  and scan_stmt ~(unknown: bool) (temps: (string, int64) Hashtbl.t) acc
      (s: mstmt) : string list =
    match s with
    | MSkip -> acc
    | MLet (name, _, body) ->
        let saved = hide_consts temps [ ident_string name ] in
        let acc = scan_stmt ~unknown temps acc body in
        restore_consts temps saved;
        acc
    | MDestructure (bindings, value, body) ->
        let acc = scan_expr ~unknown ~skip_root:false temps acc value in
        let names =
          List.map (fun (MonoBinding { name; _ }) -> ident_string name) bindings
        in
        let saved = hide_consts temps names in
        let acc = scan_stmt ~unknown temps acc body in
        restore_consts temps saved;
        acc
    | MAssign (left, right) ->
        scan_expr ~unknown ~skip_root:false temps
          (scan_expr ~unknown ~skip_root:false temps acc left) right
    | MAssignVar (name, value) ->
        let key = ident_string (original_name name) in
        let tile = Hashtbl.mem tile_names key in
        let root_alloc = (not tile) && is_alloc temps value in
        let lab = "alloc " ^ key in
        let acc = if unknown && root_alloc then lab :: acc else acc in
        Hashtbl.remove temps key;
        scan_expr ~unknown ~skip_root:(root_alloc || tile) temps acc value
    | MInitialAssign (name, value) ->
        let key = ident_string (original_name name) in
        let tile = Hashtbl.mem tile_names key in
        let root_alloc = (not tile) && is_alloc temps value in
        let lab = "alloc " ^ key in
        let acc = if unknown && root_alloc then lab :: acc else acc in
        let acc =
          scan_expr ~unknown ~skip_root:(root_alloc || tile) temps acc value
        in
        (match const_bytes_in consts temps value with
        | Some n -> Hashtbl.replace temps key n
        | None -> Hashtbl.remove temps key);
        acc
    | MIf (condition, then_branch, else_branch) ->
        scan_stmt ~unknown temps
          (scan_stmt ~unknown temps
             (scan_expr ~unknown ~skip_root:false temps acc condition)
             then_branch)
          else_branch
    | MCase (scrutinee, whens, _) ->
        List.fold_left
          (fun acc (MTypedWhen (_, bindings, branch)) ->
            let names =
              List.map (fun (MonoBinding { name; _ }) -> ident_string name)
                bindings
            in
            let saved = hide_consts temps names in
            let acc = scan_stmt ~unknown temps acc branch in
            restore_consts temps saved;
            acc)
          (scan_expr ~unknown ~skip_root:false temps acc scrutinee) whens
    | MWhile (condition, body) ->
        scan_stmt ~unknown:true temps
          (scan_expr ~unknown:true ~skip_root:false temps acc condition) body
    | MFor (index, from_value, to_value, body) ->
        let acc = scan_expr ~unknown ~skip_root:false temps acc from_value in
        let acc = scan_expr ~unknown ~skip_root:false temps acc to_value in
        let iterations = loop_iterations consts temps from_value to_value in
        (* An empty constant range (`from 1 to 0`) runs no iteration, so its
           body allocates and calls nothing, even inside an unknown loop or
           the allocating-callee fixed point. *)
        if iterations = Some 0 then acc
        else
          let loop_unknown = unknown || Option.is_none iterations in
          let saved = hide_consts temps [ ident_string index ] in
          let acc = scan_stmt ~unknown:loop_unknown temps acc body in
          restore_consts temps saved;
          acc
    | MBorrow { rename; body; _ } ->
        let saved = hide_consts temps [ ident_string rename ] in
        let acc = scan_stmt ~unknown temps acc body in
        restore_consts temps saved;
        acc
    | MBlock (first, second) ->
        scan_stmt ~unknown temps (scan_stmt ~unknown temps acc first) second
    | MDiscarding value | MReturn value ->
        scan_expr ~unknown ~skip_root:false temps acc value
    | MLetTmp (name, _ty, value) ->
        let key = ident_string name in
        let tile = Hashtbl.mem tile_names key in
        let root_alloc = (not tile) && is_alloc temps value in
        let lab = "alloc " ^ key in
        let acc = if unknown && root_alloc then lab :: acc else acc in
        let acc =
          scan_expr ~unknown ~skip_root:(root_alloc || tile) temps acc value
        in
        (match const_bytes_in consts temps value with
        | Some n -> Hashtbl.replace temps key n
        | None -> Hashtbl.remove temps key);
        acc
    | MAssignTmp (name, value) ->
        Hashtbl.remove temps (ident_string name);
        scan_expr ~unknown ~skip_root:false temps acc value
  in
  let scan_sites ~unknown body =
    set_tiles body;
    let temps = Hashtbl.create 16 in
    List.rev (scan_stmt ~unknown temps [] body)
  in
  (* Fixed point: a callee that allocates itself or calls one that does is an
     allocating callee. *)
  let changed = ref true in
  while !changed do
    changed := false;
    List.iter
      (fun (label, body) ->
        if
          (not (Hashtbl.mem allocating label))
          && scan_sites ~unknown:true body <> []
        then begin
          Hashtbl.replace allocating label ();
          changed := true
        end)
      call_bodies
  done;
  List.concat_map
    (fun decl ->
      match decl with
      | MFunction (_, name, _, _, body) ->
          set_tiles body;
          let fn = ident_string name in
          let temps = Hashtbl.create 16 in
          List.rev_map (fun n -> (fn, n))
            (List.rev (scan_stmt ~unknown:false temps [] body))
      | MFunctionMonomorph (id, _, _, body) ->
          if List.mem_assoc id allocators then []
          else begin
            set_tiles body;
            let fn = mono_label id in
            let temps = Hashtbl.create 16 in
            List.rev_map (fun n -> (fn, n))
              (List.rev (scan_stmt ~unknown:false temps [] body))
          end
      | MMethodMonomorph (id, _, _, body) ->
          set_tiles body;
          let fn = mono_label id in
          let temps = Hashtbl.create 16 in
          List.rev_map (fun n -> (fn, n))
            (List.rev (scan_stmt ~unknown:false temps [] body))
      | MConstant (_, _, _, value) ->
          Hashtbl.reset tile_names;
          List.rev_map (fun n -> ("", n))
            (List.rev
               (scan_expr ~unknown:false ~skip_root:false
                  (Hashtbl.create 4) [] value))
      | MConcreteInstance (_, _, _, methods) ->
          List.concat_map
            (fun (MConcreteMethod (id, _, _, _, body)) ->
              set_tiles body;
              let fn = concrete_method_label id in
              let temps = Hashtbl.create 16 in
              List.rev_map (fun n -> (fn, n))
                (List.rev (scan_stmt ~unknown:false temps [] body)))
            methods
      | MRecord _ | MRecordMonomorph _ | MUnion _ | MUnionMonomorph _
      | MForeignFunction _ -> [])
    decls

(* EX6b unknown callees: the calls through a function pointer in this module,
   each paired with the function that makes the call. *)
let indirect_calls (MonoModule (module_name, decls) : mono_module) :
    (string * string) list =
  let allocators = RegTile.allocators_of_decls decls in
  let consts = module_constants (MonoModule (module_name, decls)) in
  let w = new_walk ~allocators ~consts () in
  let collect fn_name =
    let found =
      List.rev_map
        (fun (name, _step) -> (fn_name, name))
        w.fptr_calls
    in
    w.fptr_calls <- [];
    found
  in
  List.concat_map
    (fun decl ->
      match decl with
      | MFunction (_, name, _, _, body) ->
          set_tiles ~allocators w body;
          ignore (walk_stmt w body);
          collect (ident_string name)
      | MFunctionMonomorph (id, _, _, body)
      | MMethodMonomorph (id, _, _, body) ->
          set_tiles ~allocators w body;
          ignore (walk_stmt w body);
          collect (mono_label id)
      | MConstant (_, _, _, value) ->
          w.fptr_calls <- [];
          ignore (walk_expr w value);
          collect ""
      | MConcreteInstance (_, _, _, methods) ->
          List.concat_map
            (fun (MConcreteMethod (id, _, _, _, body)) ->
              set_tiles ~allocators w body;
              ignore (walk_stmt w body);
              collect (concrete_method_label id))
            methods
      | MRecord _ | MRecordMonomorph _ | MUnion _ | MUnionMonomorph _
      | MForeignFunction _ -> [])
    decls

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

(* EX6b: a declared capacity contract for a function. A constant contract has
   `cc_depth = None`; a depth-parameterized one bounds the peak at its declared
   recursion depth. `cc_allocation` is the declared upper bound in bytes for
   each dynamic-size allocation inside the function, which is what lets a
   strict module charge a dynamic allocation instead of refusing it. *)
type capacity_contract = {
  cc_bytes: int;
  cc_depth: int option;
  cc_allocation: int option;
}

type cap_summary = {
  cs_name: string;
  cs_self_peak: int;
  (* EX6b: `(callee, held bytes, call multiplicity)`. A call inside a
     constant-bound `for` loop runs once per iteration, and the arena never
     frees, so the callee's footprint repeats with the loop's trip count. *)
  cs_calls: (string * int * int) list;
}

type cap_walk = {
  cw_allocators: RegTile.allocators;
  cw_known: (string, unit) Hashtbl.t;
  cw_module: module_name;
  cw_decl_names: (decl_id, string) Hashtbl.t;
  cw_meth_names: (ins_meth_id, string) Hashtbl.t;
  cw_tiles: (string, unit) Hashtbl.t;
  cw_tile_temps: (string, unit) Hashtbl.t;
  cw_granule: int;
  cw_dynamic_bound: int option;
  mutable cw_mult: int option;
  cw_relaxed: bool;
  cw_const_temps: (string, int64) Hashtbl.t;
  cw_consts: (string, mexpr) Hashtbl.t;
  cw_unions: (Id.mono_id, int) Hashtbl.t;
  cw_external_contracts: (string, unit) Hashtbl.t;
  mutable cw_live: int;
  mutable cw_peak: int;
  mutable cw_calls: (string * int * int) list;
}

let cap_add (a: int) (b: int) : int =
  if a > max_int - b then max_int else a + b

let cap_charge (cw: cap_walk) (value: mexpr) : unit =
  let charge bytes =
    let aligned = alignment_up bytes cw.cw_granule in
    let aligned =
      match cw.cw_mult with
      | None -> aligned
      | Some mult -> Option.value ~default:max_int (checked_mul_int aligned mult)
    in
    cw.cw_live <- cap_add cw.cw_live aligned;
    cw.cw_peak <- max cw.cw_peak cw.cw_live
  in
  match allocation_bytes cw.cw_consts cw.cw_const_temps cw.cw_allocators value with
  | Some bytes -> charge bytes
  | None -> (
      match constructor_bytes ~unions:cw.cw_unions value with
      | Some bytes -> charge bytes
      | None ->
          if allocation_is_dynamic cw.cw_consts cw.cw_const_temps cw.cw_allocators value then
            match cw.cw_dynamic_bound with
            | Some bytes -> charge bytes
            | None -> ())

let cap_record_call (cw: cap_walk) (name: string) : unit =
  let mult = Option.value cw.cw_mult ~default:max_int in
  (* A call inside a constant-bound loop whose range is empty (`from 1 to 0`)
     never runs. Recording it as an edge with multiplicity 0 would still make
     the callee look reachable, so a self-call there refused E6028 wrongly. *)
  if mult > 0 then cw.cw_calls <- (name, cw.cw_live, mult) :: cw.cw_calls

let external_contract_for (cw: cap_walk) (q: qident) : string option =
  let original = ident_string (original_name q) in
  let local = ident_string (local_name q) in
  List.find_opt
    (fun name -> Hashtbl.mem cw.cw_external_contracts name)
    [ original; local ]

let resolve_concrete_call (cw: cap_walk) (decl_id: decl_id) (q: qident) : string option =
  match Hashtbl.find_opt cw.cw_decl_names decl_id with
  | Some name -> Some name
  | None ->
      if
        equal_module_name (source_module_name q) cw.cw_module
      then
        let name = ident_string (original_name q) in
        if Hashtbl.mem cw.cw_known name then Some name else None
      else None

let rec cap_walk_stmt (cw: cap_walk) (s: mstmt) : unit =
  match s with
  | MSkip -> ()
  | MLet (name, _, body) ->
      let saved = hide_consts cw.cw_const_temps [ ident_string name ] in
      cap_walk_stmt cw body;
      restore_consts cw.cw_const_temps saved
  | MDestructure (bindings, value, body) ->
      cap_walk_expr cw value;
      let names =
        List.map (fun (MonoBinding { name; _ }) -> ident_string name) bindings
      in
      let saved = hide_consts cw.cw_const_temps names in
      cap_walk_stmt cw body;
      restore_consts cw.cw_const_temps saved
  | MAssign (left, right) ->
      cap_walk_expr cw left;
      cap_walk_expr cw right
  | MAssignVar (name, value) ->
      let key = ident_string (original_name name) in
      let skip =
        Hashtbl.mem cw.cw_tiles key || Hashtbl.mem cw.cw_tile_temps key
      in
      Hashtbl.remove cw.cw_const_temps key;
      cap_walk_expr ~skip_alloc:skip cw value
  | MInitialAssign (name, value) ->
      let key = ident_string (original_name name) in
      let skip =
        Hashtbl.mem cw.cw_tiles key || Hashtbl.mem cw.cw_tile_temps key
      in
      cap_walk_expr ~skip_alloc:skip cw value;
      (match const_bytes_in cw.cw_consts cw.cw_const_temps value with
      | Some n -> Hashtbl.replace cw.cw_const_temps key n
      | None -> Hashtbl.remove cw.cw_const_temps key)
  | MIf (condition, then_branch, else_branch) ->
      cap_walk_expr cw condition;
      (* Sibling branches execute one at a time: they join by `max`, not by
         adding each branch's allocations (a conditional allocation persists to
         function end only if its branch took it). Calls inside a branch keep
         the live count they saw; calls after the join see the larger side. *)
      let start_live = cw.cw_live and start_peak = cw.cw_peak in
      cap_walk_stmt cw then_branch;
      let then_live = cw.cw_live and then_peak = cw.cw_peak in
      cw.cw_live <- start_live;
      cw.cw_peak <- start_peak;
      cap_walk_stmt cw else_branch;
      cw.cw_live <- max then_live cw.cw_live;
      cw.cw_peak <- max then_peak cw.cw_peak
  | MCase (scrutinee, whens, _) ->
      cap_walk_expr cw scrutinee;
      let start_live = cw.cw_live and start_peak = cw.cw_peak in
      let best_live = ref start_live and best_peak = ref start_peak in
      List.iter
        (fun (MTypedWhen (_, bindings, branch)) ->
          cw.cw_live <- start_live;
          cw.cw_peak <- start_peak;
          let names =
            List.map (fun (MonoBinding { name; _ }) -> ident_string name)
              bindings
          in
          let saved = hide_consts cw.cw_const_temps names in
          cap_walk_stmt cw branch;
          restore_consts cw.cw_const_temps saved;
          best_live := max !best_live cw.cw_live;
          best_peak := max !best_peak cw.cw_peak)
        whens;
      cw.cw_live <- !best_live;
      cw.cw_peak <- !best_peak
  | MWhile (condition, body) ->
      let saved = cw.cw_mult in
      (* A `while` inside a zero-trip constant loop never runs either, so the
         enclosing multiplier 0 is kept; otherwise its trip count is unknown.
         A relaxed module charges one iteration. *)
      cw.cw_mult <-
        (if cw.cw_relaxed then saved
         else match saved with Some 0 -> Some 0 | _ -> None);
      cap_walk_expr cw condition;
      cap_walk_stmt cw body;
      cw.cw_mult <- saved
  | MFor (index, from_value, to_value, body) ->
      cap_walk_expr cw from_value;
      cap_walk_expr cw to_value;
      let saved = cw.cw_mult in
      if not cw.cw_relaxed then
        cw.cw_mult <-
          loop_product cw.cw_mult
            (loop_iterations cw.cw_consts cw.cw_const_temps from_value
               to_value);
      let before_calls = cw.cw_calls in
      let hidden = hide_consts cw.cw_const_temps [ ident_string index ] in
      cap_walk_stmt cw body;
      restore_consts cw.cw_const_temps hidden;
      (* A call inside the loop body sees the allocations of every earlier
         iteration too: the arena never frees them. The live count at the end
         of the body walk is the loop's full allocation total, an upper bound
         for every call site in the body. *)
      let rec split_new acc = function
        | xs when xs == before_calls -> (acc, xs)
        | x :: rest -> split_new (x :: acc) rest
        | [] -> (acc, [])
      in
      let new_calls, old_calls = split_new [] cw.cw_calls in
      let end_live = cw.cw_live in
      cw.cw_calls <-
        List.map
          (fun (name, live, mult) -> (name, max live end_live, mult))
          (List.rev new_calls)
        @ old_calls;
      cw.cw_mult <- saved
  | MBorrow { rename; body; _ } ->
      let saved = hide_consts cw.cw_const_temps [ ident_string rename ] in
      cap_walk_stmt cw body;
      restore_consts cw.cw_const_temps saved
  | MBlock (first, second) ->
      cap_walk_stmt cw first;
      cap_walk_stmt cw second
  | MDiscarding value | MReturn value -> cap_walk_expr cw value
  | MLetTmp (name, _ty, value) ->
      let key = ident_string name in
      (match const_bytes_in cw.cw_consts cw.cw_const_temps value with
      | Some n -> Hashtbl.replace cw.cw_const_temps key n
      | None -> Hashtbl.remove cw.cw_const_temps key);
      let skip = Hashtbl.mem cw.cw_tile_temps key in
      cap_walk_expr ~skip_alloc:skip cw value
  | MAssignTmp (name, value) ->
      Hashtbl.remove cw.cw_const_temps (ident_string name);
      cap_walk_expr cw value

and cap_walk_expr ?(skip_alloc = false) (cw: cap_walk) (e: mexpr) : unit =
  (* Charge an allocation at any expression position, not only in a binding:
     a returned or passed allocation still lives for the function's lifetime.
     The binding's own call sets `skip_alloc` for the allocation a static tile
     replaces. *)
  if not skip_alloc then cap_charge cw e;
  match e with
  | MNilConstant | MBoolConstant _ | MIntConstant _ | MFloatConstant _
  | MStringConstant _ | MConstVar _ | MParamVar _ | MLocalVar _ | MTemporary _
  | MGenericFunVar _ | MConcreteFunVar _ | MSizeOf _ -> ()
  | MConcreteFuncall (decl_id, q, args, _) ->
      List.iter (cap_walk_expr cw) args;
      (match resolve_concrete_call cw decl_id q with
      | Some name -> cap_record_call cw name
      | None ->
          (* An imported callee is not a local declaration. When the module
             declares a contract for it, record the call so the fold composes
             against that bound; an uncontracted imported call stays unknown
             and contributes nothing, as before. *)
          (if
             not
               (equal_module_name (source_module_name q)
                  BuiltIn.pervasive_module_name)
           then
             match external_contract_for cw q with
             | Some name -> cap_record_call cw name
             | None -> ()))
  | MGenericFuncall (id, args, _) ->
      List.iter (cap_walk_expr cw) args;
      if not (List.mem_assoc id cw.cw_allocators) then begin
        let name = mono_label id in
        if Hashtbl.mem cw.cw_known name then cap_record_call cw name
      end
  | MConcreteMethodCall (id, q, args, _) ->
      List.iter (cap_walk_expr cw) args;
      let name =
        match Hashtbl.find_opt cw.cw_meth_names id with
        | Some name -> Some name
        | None ->
            if equal_module_name (source_module_name q) cw.cw_module then
              let name = ident_string (original_name q) in
              if Hashtbl.mem cw.cw_known name then Some name
              else external_contract_for cw q
            else external_contract_for cw q
      in
      (match name with Some name -> cap_record_call cw name | None -> ())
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
      let start_live = cw.cw_live and start_peak = cw.cw_peak in
      cap_walk_expr cw then_value;
      let then_live = cw.cw_live and then_peak = cw.cw_peak in
      cw.cw_live <- start_live;
      cw.cw_peak <- start_peak;
      cap_walk_expr cw else_value;
      cw.cw_live <- max then_live cw.cw_live;
      cw.cw_peak <- max then_peak cw.cw_peak
  | MRecordConstructor (_, fields) | MUnionConstructor (_, _, fields) ->
      List.iter (fun (_, field) -> cap_walk_expr cw field) fields

(* EX6b: concrete calls whose declaration is not in this module — imported
   functions from another module. Their source names are what a capacity
   contract may name to bound them. *)
let external_call_scan (MonoModule (_, decls) : mono_module) :
    (string, unit) Hashtbl.t * (string * string) list =
  let local_ids = Hashtbl.create 16 in
  let local_meth_ids = Hashtbl.create 8 in
  let local_names = Hashtbl.create 16 in
  List.iter
    (function
      | MFunction (id, name, _, _, _) ->
          Hashtbl.replace local_ids id ();
          Hashtbl.replace local_names (ident_string name) ()
      | MForeignFunction (id, name, _, _, _, _) ->
          Hashtbl.replace local_ids id ();
          Hashtbl.replace local_names (ident_string name) ()
      | MFunctionMonomorph (id, _, _, _) | MMethodMonomorph (id, _, _, _) ->
          Hashtbl.replace local_names (mono_label id) ()
      | MConcreteInstance (_, _, _, methods) ->
          List.iter
            (fun (MConcreteMethod (id, name, _, _, _)) ->
              Hashtbl.replace local_meth_ids id ();
              Hashtbl.replace local_names (ident_string name) ())
            methods
      | _ -> ())
    decls;
  let names = Hashtbl.create 8 in
  let aliases = Hashtbl.create 8 in
  let note original local =
    Hashtbl.replace names local ();
    (* A local declaration owns its source name. If an imported callee has the
       same declaration name, only the import nickname can name the import. *)
    if local <> original && not (Hashtbl.mem local_names original) then begin
      Hashtbl.replace names original ();
      if not (Hashtbl.mem aliases (original, local)) then
        Hashtbl.replace aliases (original, local) ()
    end
  in
  let rec scan_expr (e: mexpr) : unit =
    match e with
    | MNilConstant | MBoolConstant _ | MIntConstant _ | MFloatConstant _
    | MStringConstant _ | MConstVar _ | MParamVar _ | MConcreteFunVar _
    | MLocalVar _ | MTemporary _ | MGenericFunVar _ | MSizeOf _ -> ()
    | MConcreteFuncall (decl_id, q, args, _) ->
        List.iter scan_expr args;
        if
          (not (Hashtbl.mem local_ids decl_id))
          && not
               (equal_module_name (source_module_name q)
                  BuiltIn.pervasive_module_name)
        then
          note (ident_string (original_name q)) (ident_string (local_name q))
    | MConcreteMethodCall (meth_id, q, args, _) ->
        List.iter scan_expr args;
        if
          (not (Hashtbl.mem local_meth_ids meth_id))
          && not
               (equal_module_name (source_module_name q)
                  BuiltIn.pervasive_module_name)
        then
          note (ident_string (original_name q)) (ident_string (local_name q))
    | MGenericFuncall (_, args, _) | MGenericMethodCall (_, _, args, _)
    | MFptrCall (_, args, _) | MEmbed (_, _, args) ->
        List.iter scan_expr args
    | MCast (inner, _) | MNegation inner | MDeref inner | MTypecast (inner, _)
    | MSlotAccessor (inner, _, _) | MPointerSlotAccessor (inner, _, _) ->
        scan_expr inner
    | MComparison (_, left, right) | MConjunction (left, right)
    | MDisjunction (left, right) | MArrayIndex (left, right, _)
    | MSpanIndex (left, right, _) ->
        scan_expr left;
        scan_expr right
    | MIfExpression (condition, then_value, else_value) ->
        scan_expr condition;
        scan_expr then_value;
        scan_expr else_value
    | MRecordConstructor (_, fields) | MUnionConstructor (_, _, fields) ->
        List.iter (fun (_, field) -> scan_expr field) fields
  and scan_stmt (s: mstmt) : unit =
    match s with
    | MSkip -> ()
    | MLet (_, _, body) -> scan_stmt body
    | MDestructure (_, value, body) ->
        scan_expr value;
        scan_stmt body
    | MAssign (left, right) ->
        scan_expr left;
        scan_expr right
    | MAssignVar (_, value) | MInitialAssign (_, value) -> scan_expr value
    | MIf (condition, then_branch, else_branch) ->
        scan_expr condition;
        scan_stmt then_branch;
        scan_stmt else_branch
    | MCase (scrutinee, whens, _) ->
        scan_expr scrutinee;
        List.iter (fun (MTypedWhen (_, _, branch)) -> scan_stmt branch) whens
    | MWhile (condition, body) ->
        scan_expr condition;
        scan_stmt body
    | MFor (_, from_value, to_value, body) ->
        scan_expr from_value;
        scan_expr to_value;
        scan_stmt body
    | MBorrow { body; _ } -> scan_stmt body
    | MBlock (first, second) ->
        scan_stmt first;
        scan_stmt second
    | MDiscarding value | MReturn value -> scan_expr value
    | MLetTmp (_, _, value) | MAssignTmp (_, value) -> scan_expr value
  in
  List.iter
    (function
      | MFunction (_, _, _, _, body) | MFunctionMonomorph (_, _, _, body)
      | MMethodMonomorph (_, _, _, body) -> scan_stmt body
      | MConstant (_, _, _, value) -> scan_expr value
      | MConcreteInstance (_, _, _, methods) ->
          List.iter
            (fun (MConcreteMethod (_, _, _, _, body)) -> scan_stmt body)
            methods
      | MRecord _ | MRecordMonomorph _ | MUnion _ | MUnionMonomorph _
      | MForeignFunction _ -> ())
    decls;
  (names, Hashtbl.fold (fun pair () acc -> pair :: acc) aliases [])

let external_call_names (mono : mono_module) : (string, unit) Hashtbl.t =
  fst (external_call_scan mono)

(* EX6b strict mode: foreign and imported concrete calls whose callee has no
   declared capacity contract. The fold cannot bound an unknown callee, so an
   explicit `Liquid_Hw_Strict` module refuses these calls instead of silently
   dropping them; `Austral.Pervasive` built-ins are not user callees. *)
let uncontracted_calls ~(contracts: (string * capacity_contract) list)
    (mono : mono_module) : (string * string) list =
  let consts = module_constants mono in
  let (MonoModule (_, decls)) = mono in
  let local_ids = Hashtbl.create 16 in
  let local_meth_ids = Hashtbl.create 8 in
  let local_names = Hashtbl.create 16 in
  let foreign = Hashtbl.create 8 in
  List.iter
    (function
      | MFunction (id, name, _, _, _) ->
          Hashtbl.replace local_ids id ();
          Hashtbl.replace local_names (ident_string name) ()
      | MForeignFunction (id, name, _, _, _, _) ->
          let label = ident_string name in
          Hashtbl.replace foreign id label;
          Hashtbl.replace local_names label ()
      | MFunctionMonomorph (id, _, _, _) | MMethodMonomorph (id, _, _, _) ->
          Hashtbl.replace local_names (mono_label id) ()
      | MConcreteInstance (_, _, _, methods) ->
          List.iter
            (fun (MConcreteMethod (id, name, _, _, _)) ->
              Hashtbl.replace local_meth_ids id ();
              Hashtbl.replace local_names (ident_string name) ())
            methods
      | _ -> ())
    decls;
  let seen = Hashtbl.create 8 in
  let found = ref [] in
  let note caller callee =
    if not (Hashtbl.mem seen (caller, callee)) then begin
      Hashtbl.replace seen (caller, callee) ();
      found := (caller, callee) :: !found
    end
  in
  let check_call caller decl_id q =
    match Hashtbl.find_opt foreign decl_id with
    | Some label ->
        if not (List.mem_assoc label contracts) then note caller label
    | None ->
        if not (Hashtbl.mem local_ids decl_id) then begin
          let original = ident_string (original_name q) in
          let local = ident_string (local_name q) in
          let contracted name = List.mem_assoc name contracts in
          let original_owned = original <> local && Hashtbl.mem local_names original in
          if not
               (equal_module_name (source_module_name q)
                  BuiltIn.pervasive_module_name)
          then
            if not
                 ((contracted original && not original_owned)
                 || contracted local)
            then
              note caller original
        end
  in
  let rec scan_expr caller (e: mexpr) : unit =
    match e with
    | MNilConstant | MBoolConstant _ | MIntConstant _ | MFloatConstant _
    | MStringConstant _ | MConstVar _ | MParamVar _ | MConcreteFunVar _
    | MLocalVar _ | MTemporary _ | MGenericFunVar _ | MSizeOf _ -> ()
    | MConcreteFuncall (decl_id, q, args, _) ->
        List.iter (scan_expr caller) args;
        check_call caller decl_id q
    | MConcreteMethodCall (meth_id, q, args, _) ->
        List.iter (scan_expr caller) args;
        if not (Hashtbl.mem local_meth_ids meth_id) then begin
          let original = ident_string (original_name q) in
          let local = ident_string (local_name q) in
          let contracted name = List.mem_assoc name contracts in
          let original_owned = original <> local && Hashtbl.mem local_names original in
          if not
               (equal_module_name (source_module_name q)
                  BuiltIn.pervasive_module_name)
          then
            if not
                 ((contracted original && not original_owned)
                 || contracted local)
            then
              note caller original
        end
    | MGenericFuncall (_, args, _) | MGenericMethodCall (_, _, args, _)
    | MEmbed (_, _, args) ->
        List.iter (scan_expr caller) args
    | MFptrCall (id, args, _) ->
        List.iter (scan_expr caller) args;
        note caller
          (Printf.sprintf "function pointer '%s'" (ident_string id))
    | MCast (inner, _) | MNegation inner | MDeref inner | MTypecast (inner, _)
    | MSlotAccessor (inner, _, _) | MPointerSlotAccessor (inner, _, _) ->
        scan_expr caller inner
    | MComparison (_, left, right) | MConjunction (left, right)
    | MDisjunction (left, right) | MArrayIndex (left, right, _)
    | MSpanIndex (left, right, _) ->
        scan_expr caller left;
        scan_expr caller right
    | MIfExpression (condition, then_value, else_value) ->
        scan_expr caller condition;
        scan_expr caller then_value;
        scan_expr caller else_value
    | MRecordConstructor (_, fields) | MUnionConstructor (_, _, fields) ->
        List.iter (fun (_, field) -> scan_expr caller field) fields
  and scan_stmt caller (temps: (string, int64) Hashtbl.t) (s: mstmt) : unit =
    match s with
    | MSkip -> ()
    | MLet (name, _, body) ->
        let saved = hide_consts temps [ ident_string name ] in
        scan_stmt caller temps body;
        restore_consts temps saved
    | MDestructure (bindings, value, body) ->
        scan_expr caller value;
        let names =
          List.map (fun (MonoBinding { name; _ }) -> ident_string name) bindings
        in
        let saved = hide_consts temps names in
        scan_stmt caller temps body;
        restore_consts temps saved
    | MAssign (left, right) ->
        scan_expr caller left;
        scan_expr caller right
    | MAssignVar (name, value) ->
        Hashtbl.remove temps (ident_string (original_name name));
        scan_expr caller value
    | MInitialAssign (name, value) ->
        scan_expr caller value;
        let key = ident_string (original_name name) in
        (match const_bytes_in consts temps value with
        | Some n -> Hashtbl.replace temps key n
        | None -> Hashtbl.remove temps key)
    | MIf (condition, then_branch, else_branch) ->
        scan_expr caller condition;
        scan_stmt caller temps then_branch;
        scan_stmt caller temps else_branch
    | MCase (scrutinee, whens, _) ->
        scan_expr caller scrutinee;
        List.iter
          (fun (MTypedWhen (_, bindings, branch)) ->
            let names =
              List.map (fun (MonoBinding { name; _ }) -> ident_string name)
                bindings
            in
            let saved = hide_consts temps names in
            scan_stmt caller temps branch;
            restore_consts temps saved)
          whens
    | MWhile (condition, body) ->
        scan_expr caller condition;
        scan_stmt caller temps body
    | MFor (index, from_value, to_value, body) ->
        scan_expr caller from_value;
        scan_expr caller to_value;
        (* An empty constant range (`from 1 to 0`) runs no iteration, so a call
           in its body is not an uncontracted call. *)
        if loop_iterations consts temps from_value to_value = Some 0 then ()
        else begin
          let saved = hide_consts temps [ ident_string index ] in
          scan_stmt caller temps body;
          restore_consts temps saved
        end
    | MBorrow { rename; body; _ } ->
        let saved = hide_consts temps [ ident_string rename ] in
        scan_stmt caller temps body;
        restore_consts temps saved
    | MBlock (first, second) ->
        scan_stmt caller temps first;
        scan_stmt caller temps second
    | MDiscarding value | MReturn value -> scan_expr caller value
    | MLetTmp (name, _ty, value) ->
        scan_expr caller value;
        let key = ident_string name in
        (match const_bytes_in consts temps value with
        | Some n -> Hashtbl.replace temps key n
        | None -> Hashtbl.remove temps key)
    | MAssignTmp (name, value) ->
        Hashtbl.remove temps (ident_string name);
        scan_expr caller value
  in
  List.iter
    (function
      | MFunction (_, name, _, _, body) ->
          scan_stmt (ident_string name) (Hashtbl.create 16) body
      | MFunctionMonomorph (id, _, _, body)
      | MMethodMonomorph (id, _, _, body) ->
          scan_stmt (mono_label id) (Hashtbl.create 16) body
      | MConstant (_, _, _, value) -> scan_expr "" value
      | MConcreteInstance (_, _, _, methods) ->
          List.iter
            (fun (MConcreteMethod (id, _, _, _, body)) ->
              scan_stmt (concrete_method_label id) (Hashtbl.create 16) body)
            methods
      | MRecord _ | MRecordMonomorph _ | MUnion _ | MUnionMonomorph _
      | MForeignFunction _ -> ())
    decls;
  List.rev !found

let call_summaries ?(relaxed = false) ~granule ~contracts
    (MonoModule (module_name, decls) : mono_module) : cap_summary list =
  let allocators = RegTile.allocators_of_decls decls in
  let consts = module_constants (MonoModule (module_name, decls)) in
  let unions = union_fields_of_decls (MonoModule (module_name, decls)) in
  let known = Hashtbl.create 16 in
  let decl_names = Hashtbl.create 16 in
  let meth_names = Hashtbl.create 16 in
  List.iter
    (function
      | MFunction (id, name, _, _, _) ->
          let label = ident_string name in
          Hashtbl.replace known label ();
          Hashtbl.replace decl_names id label
      | MForeignFunction (id, name, _, _, _, _) ->
          let label = ident_string name in
          Hashtbl.replace known label ();
          Hashtbl.replace decl_names id label
      | MFunctionMonomorph (id, _, _, _) | MMethodMonomorph (id, _, _, _) ->
          Hashtbl.replace known (mono_label id) ()
      | MConcreteInstance (_, _, _, methods) ->
          List.iter
            (fun (MConcreteMethod (id, _, _, _, _)) ->
              let label = concrete_method_label id in
              Hashtbl.replace meth_names id label;
              Hashtbl.replace known label ())
            methods
      | _ -> ())
    decls;
  let bodies =
    List.concat_map
      (function
        | MFunction (_, name, _, _, body) -> [ (ident_string name, body) ]
        | MFunctionMonomorph (id, _, _, body) -> [ (mono_label id, body) ]
        | MMethodMonomorph (id, _, _, body) -> [ (mono_label id, body) ]
        | MConcreteInstance (_, _, _, methods) ->
            List.map
              (fun (MConcreteMethod (id, _, _, _, body)) ->
                (concrete_method_label id, body))
              methods
        | _ -> [])
      decls
  in
  (* A foreign function has no body to walk, so its declared capacity
     contract is its whole summary: the declared byte bound is the cut point
     callers compose against. A foreign call with no contract stays unknown
     and contributes nothing, as before. *)
  let foreign_summaries =
    List.filter_map
      (function
        | MForeignFunction (_, name, _, _, _, _) ->
            let label = ident_string name in
            (match List.assoc_opt label contracts with
             | Some contract ->
                 Some { cs_name = label;
                        cs_self_peak = contract.cc_bytes;
                        cs_calls = [] }
             | None -> None)
        | _ -> None)
      decls
  in
  let external_contracts =
    let called = external_call_names (MonoModule (module_name, decls)) in
    let names = Hashtbl.create 8 in
    let summaries =
      List.filter_map
        (fun (name, contract) ->
          if Hashtbl.mem called name && not (Hashtbl.mem known name) then begin
            Hashtbl.replace names name ();
            Some { cs_name = name;
                   cs_self_peak = contract.cc_bytes;
                   cs_calls = [] }
          end else None)
        contracts
    in
    (names, summaries)
  in
  let external_contract_names, external_summaries = external_contracts in
  let make_cw dynamic_bound =
    { cw_allocators = allocators;
      cw_known = known;
      cw_module = module_name;
      cw_decl_names = decl_names;
      cw_meth_names = meth_names;
      cw_tiles = Hashtbl.create 8;
      cw_tile_temps = Hashtbl.create 8;
      cw_granule = granule;
      cw_dynamic_bound = dynamic_bound;
      cw_mult = Some 1;
      cw_relaxed = relaxed;
      cw_const_temps = Hashtbl.create 16;
      cw_consts = consts;
      cw_unions = unions;
      cw_external_contracts = external_contract_names;
      cw_live = 0;
      cw_peak = 0;
      cw_calls = [] }
  in
  List.map
    (fun (name, body) ->
      let dynamic_bound =
        match List.assoc_opt name contracts with
        | Some contract -> contract.cc_allocation
        | None -> None
      in
      let cw = make_cw dynamic_bound in
      let tiles = body_tiles ~allocators body in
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
  (* A module `constant` initializer runs at startup and can hold bytes across
     a call (for example an allocated buffer passed to a function). It is a
     separate root like a function body, so its call is composed against the
     callee's summary instead of being dropped from the fold. *)
  @ List.filter_map
      (function
        | MConstant (_, name, _, value) ->
            let cw = make_cw None in
            cap_walk_expr cw value;
            Some
              { cs_name = "constant " ^ ident_string name;
                cs_self_peak = cw.cw_peak;
                cs_calls = List.rev cw.cw_calls }
        | _ -> None)
      decls
  @ foreign_summaries
  @ external_summaries

(* EX7c: the static byte bound EX6 computes for one entry function, exposed
   for the differential oracle (`test/hw_bounds_diff/`). It uses the same
   summaries, contracts and call-composition recurrence as `fold_cross_call`,
   but returns the bound instead of a refusal list. A cycle of uncontracted
   functions is unbounded (max_int); a contracted function composes at its
   declared bound. The compiler's admission still uses `fold_cross_call`, not
   this helper, so the oracle can never replace the gate. *)
let static_peak_bytes ?(granule = 1)
    ?(contracts : (string * capacity_contract) list = []) ~entry
    (mono: mono_module) : int =
  let summaries = call_summaries ~granule ~contracts mono in
  let index = Hashtbl.create 16 in
  let nodes = ref [] in
  List.iter
    (fun s ->
      if not (Hashtbl.mem index s.cs_name) then begin
        Hashtbl.add index s.cs_name (List.length !nodes);
        nodes := s :: !nodes
      end)
    summaries;
  let nodes = Array.of_list (List.rev !nodes) in
  let count = Array.length nodes in
  if count = 0 then 0
  else begin
    let contract_of = Hashtbl.create 8 in
    List.iter (fun (name, c) -> Hashtbl.replace contract_of name c) contracts;
    let state = Array.make count 0 in
    let memo = Array.make count 0 in
    let sat_mul a b =
      if a <= 0 || b <= 0 then 0
      else if a > max_int / b then max_int
      else a * b
    in
    let sat_add a b =
      if a > max_int - b then max_int else a + b
    in
    let rec visit stack i =
      if state.(i) = 2 then memo.(i)
      else
        match List.assoc_opt nodes.(i).cs_name contracts with
        | Some c ->
            memo.(i) <- c.cc_bytes;
            state.(i) <- 2;
            c.cc_bytes
        | None ->
            if state.(i) = 1 || List.mem i stack then begin
              memo.(i) <- max_int;
              state.(i) <- 2;
              max_int
            end else begin
              state.(i) <- 1;
              let best = ref (min max_int nodes.(i).cs_self_peak) in
              List.iter
                (fun (callee, live, mult) ->
                  match Hashtbl.find_opt index callee with
                  | None -> ()
                  | Some j ->
                      let callee_total = visit (i :: stack) j in
                      let reach = sat_add live (sat_mul mult callee_total) in
                      if reach > !best then best := min max_int reach)
                nodes.(i).cs_calls;
              memo.(i) <- !best;
              state.(i) <- 2;
              !best
            end
    in
    let result = ref 0 in
    Array.iteri
      (fun i s ->
        ignore (visit [] i);
        if s.cs_name = entry then result := max !result memo.(i))
      nodes;
    !result
  end

let tarjan_sccs (count: int) (edges: (int * 'a) list array) : int list list =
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

let fold_cross_call ~capacity ~space ~contracts (summaries: cap_summary list) : refusal list =
  let contract_of = Hashtbl.create 8 in
  List.iter (fun (name, c) -> Hashtbl.replace contract_of name c) contracts;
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
          (fun (callee, live, mult) ->
            match Hashtbl.find_opt index callee with
            | Some j ->
                let sites =
                  Option.value (Hashtbl.find_opt per_callee j) ~default:[]
                in
                if not (List.mem (live, mult) sites) then
                  Hashtbl.replace per_callee j ((live, mult) :: sites)
            | None -> ())
          node.cs_calls;
        edges.(i) <-
          Hashtbl.fold (fun j sites acc -> (j, sites) :: acc) per_callee [])
      nodes;
    let sat_mul a b =
      if a <= 0L || b <= 0L then 0L
      else if a > Int64.div Int64.max_int b then Int64.max_int
      else Int64.mul a b
    in
    let sat_add a b =
      if a > Int64.sub Int64.max_int b then Int64.max_int else Int64.add a b
    in
    let site_reach ((live, mult): int * int) (callee_total: int64) : int64 =
      sat_add (Int64.of_int live) (sat_mul (Int64.of_int mult) callee_total)
    in
    (* Sums use int64 so a contract or capacity near OCaml's `max_int` cannot
       wrap a reach below its bound: two int values add up inside int64. *)
    let total = Array.make count 0L in
    let peak_edge = Array.make count None in
    let reported = Array.make count false in
    (* A contracted SCC's total is its declared contract, not its own peak;
       a caller that composes against it must name that bound, not the smaller
       self peak it was computed from. *)
    let contracted_terminal = Array.make count false in
    let capacity64 = Int64.of_int capacity in
    Array.iteri
      (fun i node ->
        if Int64.of_int node.cs_self_peak > capacity64 then
          reported.(i) <- true)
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
        List.iter
          (fun i ->
            let best = ref (Int64.of_int nodes.(i).cs_self_peak) in
            let best_edge = ref None in
            List.iter
              (fun (j, sites) ->
                if not (in_scc j) then
                  List.iter
                    (fun ((live, mult) as site) ->
                      let reach = site_reach site total.(j) in
                      if reach > !best then begin
                        best := reach;
                        best_edge := Some (j, live, mult)
                      end)
                    sites)
              edges.(i);
            total.(i) <- !best;
            peak_edge.(i) <- !best_edge)
          scc;
        (* An activation's footprint is its own peak and the bytes reachable
           through callees outside the group: the arena never frees, so bytes
           an allocating callee leaves behind grow with the recursion depth
           too. A cycle whose members allocate nothing themselves but call an
           allocating callee is therefore unbounded as well. *)
        let per_activation =
          List.fold_left
            (fun peak i -> max peak total.(i))
            0L scc
        in
        let all_contracted =
          List.for_all
            (fun i -> Hashtbl.mem contract_of nodes.(i).cs_name)
            scc
        in
        if all_contracted then begin
          let violations = ref [] in
          let bound_of i =
            Int64.of_int (Hashtbl.find contract_of nodes.(i).cs_name).cc_bytes
          in
          let depth_of i =
            (Hashtbl.find contract_of nodes.(i).cs_name).cc_depth
          in
          let depths = List.map depth_of scc in
          let uniform_depth =
            match depths with
            | [] -> Some None
            | d0 :: rest ->
                if List.for_all (fun d -> d = d0) rest then Some d0
                else None
          in
          (match uniform_depth with
          | None ->
              violations :=
                Printf.sprintf
                  "the recursive group %s declares disagreeing `Depth` values"
                  (String.concat ", "
                     (List.map (fun i -> nodes.(i).cs_name) scc))
                :: !violations
          | Some _ -> ());
          List.iter
            (fun i ->
              let name = nodes.(i).cs_name in
              let bound = bound_of i in
              if bound > capacity64 then
                violations :=
                  Printf.sprintf
                    "'%s' declares a %Ld byte capacity contract, over the %Ld byte \
                     capacity of memory space '%s'"
                    name bound capacity64 space
                  :: !violations;
              if Int64.of_int nodes.(i).cs_self_peak > bound then
                violations :=
                  Printf.sprintf
                    "'%s' declares a %Ld byte capacity contract, but its own peak \
                     is %d bytes"
                    name bound nodes.(i).cs_self_peak
                  :: !violations;
              List.iter
                (fun (j, sites) ->
                  if not (in_scc j) then
                    List.iter
                      (fun (site) ->
                        let callee = nodes.(j).cs_name in
                        let reach = site_reach site total.(j) in
                        if reach > bound then
                          violations :=
                            Printf.sprintf
                              "'%s' declares a %Ld byte capacity contract, but its call \
                               to '%s' reaches %Ld bytes"
                              name bound callee reach
                            :: !violations)
                      sites)
                edges.(i)
            )
            scc;
          (match uniform_depth with
          | Some None ->
              (* Constant bound: the recursion may only stay at the declared
                 footprint, so a recursive edge may hold no bytes across it. *)
              List.iter
                (fun i ->
                  let name = nodes.(i).cs_name in
                  let bound = bound_of i in
                  List.iter
                    (fun (j, sites) ->
                      if in_scc j then begin
                        let callee = nodes.(j).cs_name in
                        let callee_bound = bound_of j in
                        List.iter
                          (fun (live, mult) ->
                            let sum =
                              sat_add (Int64.of_int live)
                                (sat_mul (Int64.of_int mult) callee_bound)
                            in
                            if sum > bound then
                              violations :=
                                Printf.sprintf
                                  "'%s' declares a %Ld byte capacity contract, but \
                                   holds %d bytes across its call to '%s', whose \
                                   contract is %Ld bytes (sum %Ld)"
                                  name bound live callee callee_bound sum
                                :: !violations)
                          sites
                      end)
                    edges.(i))
                scc
          | Some (Some depth) ->
              (* Depth-parameterized bound: compute the peak reachable through
                 at most `depth` nested activations. The contracts bound the
                 result; they are not yet assumed while computing it, so a
                 group whose declared depth is too small refuses `E6049`.
                 The reach is the max-plus expression
                 (I ⊕ A ⊕ ... ⊕ A^{depth-1}) ⊗ v1 over the group's internal
                 call edges (A[i][j] = bytes held on i -> j, v1 = each
                 member's own reachable total). Binary exponentiation of
                 that max-plus sum takes O(|group|^3 log depth) steps;
                 iterating once per declared depth let a huge `Depth` stall
                 the gate. *)
              let members = scc in
              let nmem = List.length members in
              let slot = Hashtbl.create (max 4 nmem) in
              List.iteri (fun p i -> Hashtbl.replace slot i p) members;
              let base =
                Array.of_list (List.map (fun i -> total.(i)) members)
              in
              let neg = Int64.min_int in
              let add a b =
                if a = neg || b = neg then neg
                else if a > Int64.sub Int64.max_int b then Int64.max_int
                else Int64.add a b
              in
              let max_mat u v =
                Array.init nmem (fun p ->
                  Array.init nmem (fun q -> max u.(p).(q) v.(p).(q)))
              in
              let mul u v =
                let r = Array.make_matrix nmem nmem neg in
                for p = 0 to nmem - 1 do
                  for k = 0 to nmem - 1 do
                    let uk = u.(p).(k) in
                    if uk <> neg then
                      for q = 0 to nmem - 1 do
                        let vkq = v.(k).(q) in
                        if vkq <> neg then
                          let cand = add uk vkq in
                          if cand > r.(p).(q) then r.(p).(q) <- cand
                      done
                  done
                done;
                r
              in
              let a_mat = Array.make_matrix nmem nmem neg in
              List.iteri
                (fun p i ->
                  List.iter
                    (fun (j, sites) ->
                      match Hashtbl.find_opt slot j with
                      | Some q ->
                          List.iter
                            (fun (live, mult) ->
                              (* A call repeated by a constant loop keeps
                                 one callee footprint per iteration. The
                                 group's contract bounds that footprint, so
                                 `(mult - 1) * bound` is a safe addition. *)
                              let w =
                                sat_add (Int64.of_int live)
                                  (sat_mul (Int64.of_int (mult - 1))
                                     (bound_of j))
                              in
                              if w > a_mat.(p).(q) then a_mat.(p).(q) <- w)
                            sites
                      | None -> ())
                    edges.(i))
                members;
              let ident = Array.make_matrix nmem nmem neg in
              for p = 0 to nmem - 1 do ident.(p).(p) <- 0L done;
              let zero = Array.make_matrix nmem nmem neg in
              (* `res_sum` = I ⊕ ... ⊕ A^{used-1}; `block_sum`/`block_pow`
                 cover the current power-of-two block. *)
              let rec power_sum n res_sum res_pow blk_sum blk_pow =
                if n = 0 then res_sum
                else
                  let res_sum, res_pow =
                    if n land 1 = 1 then
                      (max_mat res_sum (mul res_pow blk_sum),
                       mul res_pow blk_pow)
                    else (res_sum, res_pow)
                  in
                  let blk_sum = max_mat blk_sum (mul blk_pow blk_sum) in
                  let blk_pow = mul blk_pow blk_pow in
                  power_sum (n lsr 1) res_sum res_pow blk_sum blk_pow
              in
              let total_mat =
                power_sum depth zero ident ident a_mat
              in
              let cur =
                Array.init nmem (fun p ->
                  let best = ref 0L in
                  for q = 0 to nmem - 1 do
                    let cand = add total_mat.(p).(q) base.(q) in
                    if cand > !best then best := cand
                  done;
                  !best)
              in
              List.iteri
                (fun p i ->
                  let bound = bound_of i in
                  if cur.(p) > bound then
                    violations :=
                      Printf.sprintf
                        "'%s' declares a %Ld byte capacity contract for depth %d, \
                         but its recursive working set reaches %Ld bytes"
                        nodes.(i).cs_name bound depth cur.(p)
                      :: !violations)
                members
          | None -> ());
          List.iter
            (fun i ->
              total.(i) <- bound_of i;
              peak_edge.(i) <- None)
            scc;
          if !violations = [] then
            List.iter (fun i -> contracted_terminal.(i) <- true) scc;
          if !violations <> [] then begin
            let detail = String.concat "; " (List.rev !violations) in
            let what =
              Printf.sprintf
                "a declared hardware capacity contract is not met: %s" detail
            in
            refusals := { r_code = "E6049"; r_what = what } :: !refusals;
            List.iter (fun i -> reported.(i) <- true) scc
          end
        end
        else if cyclic && per_activation > 0L then begin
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
              "%s and places up to %Ld bytes in memory space '%s' per activation; \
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
              if total.(i) > capacity64
                 && Int64.of_int nodes.(i).cs_self_peak <= capacity64
                 && not reported.(i)
              then begin
                let path_rev = ref [i] in
                let hops_rev = ref [] in
                let cur = ref i in
                let more = ref true in
                let already = ref false in
                while !more do
                  match peak_edge.(!cur) with
                  | Some (next, live, mult) ->
                      if reported.(next) then already := true;
                      hops_rev := (!cur, live, mult) :: !hops_rev;
                      path_rev := next :: !path_rev;
                      cur := next
                  | None -> more := false
                done;
                (if not !already then begin
                   let path =
                     List.rev_map (fun idx -> nodes.(idx).cs_name) !path_rev
                   in
                   let terminal = !cur in
                   let terminal_figure =
                     let tname = nodes.(terminal).cs_name in
                     if contracted_terminal.(terminal) then
                       match Hashtbl.find_opt contract_of tname with
                       | Some contract ->
                           Printf.sprintf
                             "'%s' is bounded by its %d byte capacity contract"
                             tname contract.cc_bytes
                       | None ->
                           Printf.sprintf "'%s' itself peaks at %d bytes"
                             tname nodes.(terminal).cs_self_peak
                     else
                       Printf.sprintf "'%s' itself peaks at %d bytes"
                         tname nodes.(terminal).cs_self_peak
                   in
                   let held =
                     List.rev_map
                       (fun (idx, live, mult) ->
                         if mult = 1 then
                           Printf.sprintf "'%s' holds %d bytes across its call"
                             nodes.(idx).cs_name live
                         else
                           Printf.sprintf
                             "'%s' holds %d bytes across %d calls"
                             nodes.(idx).cs_name live mult)
                       !hops_rev
                     @ [ terminal_figure ]
                   in
                   let what =
                     Printf.sprintf
                       "the working set along call path '%s' in memory space '%s' \
                        peaks at %Ld bytes, over its %Ld byte capacity: %s"
                       (String.concat " -> " path)
                       space total.(i) capacity64 (String.concat ", " held)
                   in
                   refusals := { r_code = "E6027"; r_what = what } :: !refusals
                 end);
                List.iter (fun idx -> if in_scc idx then reported.(idx) <- true) scc
              end)
            scc)
      (tarjan_sccs count edges);
    List.rev !refusals
  end

let pragma_marker (name: string) (pragmas: pragma list) : bool =
  List.exists
    (function
      | LiquidPragma (kind, value)
        when String.lowercase_ascii (String.trim kind) = name
             && String.trim value = "" -> true
      | _ -> false)
    pragmas

let strict_requested (pragmas: pragma list) : bool =
  pragma_marker "hw_strict" pragmas

(* EX6b: `Liquid_Hw_Strict` is the accepted spelling of the default refusal.
   `Liquid_Hw_Relaxed` opts a module out of it when its dynamic allocations
   cannot be bounded. Declaring both is a conflict (`E6001`). *)
let relaxed_requested (pragmas: pragma list) : bool =
  pragma_marker "hw_relaxed" pragmas

(* EX6b: the declared capacity contracts, one per function. A module may name
   the same function more than once with the same bound (a repeated claim is
   not a conflict), but two different bounds for one function refuse the build
   (`E6001`) the way conflicting lanes or SKUs do. A contract with a `Depth`
   turns the constant bound into a depth-parameterized one: `cc_bytes` is the
   peak allowed at that declared recursion depth. The gate validates the values
   itself, matching the pragma parser's rules (`Bytes >= 0`, `Depth >= 1`,
   `Allocation >= 1`), because `gate ~pragmas` can be called without the parser
   and a bad bound must be refused, not charged as zero bytes. *)
let declared_capacity_contracts (pragmas: pragma list) :
    ((string * capacity_contract) list * string option) =
  let invalid = ref None in
  let parse_value value =
    let reject () =
      if !invalid = None then
        invalid :=
          Some
            (Printf.sprintf
               "`%s` is not a valid capacity contract (Bytes must be >= 0, \
                Depth >= 1, Allocation >= 1)" value);
      None
    in
    match String.index_opt value '=' with
    | None -> reject ()
    | Some i ->
        let fn = String.trim (String.sub value 0 i) in
        let rest =
          String.trim
            (String.sub value (i + 1) (String.length value - i - 1))
        in
        if fn = "" then reject ()
        else
          let parts = String.split_on_char ';' rest in
          let bytes_text, option_parts =
            match parts with
            | [] -> ("", [])
            | first :: tail -> (String.trim first, tail)
          in
          let depth = ref None in
          let allocation = ref None in
          let options_ok = ref true in
          List.iter
            (fun part ->
              let part = String.trim part in
              match String.index_opt part '=' with
              | None -> options_ok := false
              | Some j ->
                  let key = String.trim (String.sub part 0 j) in
                  let text =
                    String.trim
                      (String.sub part (j + 1)
                         (String.length part - j - 1))
                  in
                  (match key, int_of_string_opt text with
                  | "depth", Some n when n >= 1 && !depth = None ->
                      depth := Some n
                  | "alloc", Some n when n >= 1 && !allocation = None ->
                      allocation := Some n
                  | _ -> options_ok := false))
            option_parts;
          match int_of_string_opt bytes_text, !options_ok with
          | Some bytes, true when bytes >= 0 ->
              Some
                (fn, { cc_bytes = bytes;
                       cc_depth = !depth;
                       cc_allocation = !allocation })
          | _ -> reject ()
  in
  let entries =
    List.filter_map
      (function
        | LiquidPragma (kind, value)
          when String.lowercase_ascii (String.trim kind) = "hw_requires" ->
            parse_value (String.trim value)
        | _ -> None)
      pragmas
  in
  match !invalid with
  | Some why -> ([], Some why)
  | None ->
    let seen = Hashtbl.create 8 in
    let order = ref [] in
    let conflict = ref None in
    List.iter
      (fun (fn, contract) ->
        match Hashtbl.find_opt seen fn with
        | Some old when old <> contract ->
            if !conflict = None then
              conflict :=
                Some
                  (if old.cc_bytes <> contract.cc_bytes then
                     Printf.sprintf "'%s' is declared both %d and %d bytes" fn
                       old.cc_bytes contract.cc_bytes
                   else if old.cc_depth <> contract.cc_depth then
                     let show = function
                       | None -> "no Depth"
                       | Some d -> Printf.sprintf "Depth %d" d
                     in
                     Printf.sprintf
                       "'%s' is declared with both %s and %s" fn
                       (show old.cc_depth) (show contract.cc_depth)
                   else
                     let show = function
                       | None -> "no allocation bound"
                       | Some a -> Printf.sprintf "allocation bound %d bytes" a
                     in
                     Printf.sprintf
                       "'%s' is declared with both %s and %s" fn
                       (show old.cc_allocation) (show contract.cc_allocation))
        | Some _ -> ()
        | None ->
            Hashtbl.add seen fn contract;
            order := (fn, contract) :: !order)
      entries;
    (List.rev !order, !conflict)

let mono_function_names (MonoModule (_, decls) : mono_module) :
    (string, unit) Hashtbl.t =
  let names = Hashtbl.create 16 in
  List.iter
    (function
      | MFunction (_, name, _, _, _) ->
          Hashtbl.replace names (ident_string name) ()
      | MFunctionMonomorph (id, _, _, _) | MMethodMonomorph (id, _, _, _) ->
          Hashtbl.replace names (mono_label id) ()
      | MForeignFunction (_, name, _, _, _, _) ->
          Hashtbl.replace names (ident_string name) ()
      | MConcreteInstance (_, _, _, methods) ->
          List.iter
            (fun (MConcreteMethod (_, name, _, _, _)) ->
              Hashtbl.replace names (ident_string name) ())
            methods
      | _ -> ())
    decls;
  names

(* A local concrete instance method has a summary label (`concrete_method_N`),
   but a contract names it by its source name. Map each source name to the
   labels it denotes, so the contract applies to the method's own summary. *)
let local_method_contract_aliases (MonoModule (_, decls) : mono_module) :
    (string * string) list =
  List.concat_map
    (function
      | MConcreteInstance (_, _, _, methods) ->
          List.map
            (fun (MConcreteMethod (id, name, _, _, _)) ->
              (ident_string name, concrete_method_label id))
            methods
      | _ -> [])
    decls

(* EX7c: the verdict-class taxonomy a ledger records for an admitted module.
   `relaxed` when the module opts out of strict dynamic allocation, `bounded`
   when any `Liquid_Hw_Requires` contract carries a `Depth`, and `proved`
   otherwise (an unbounded static admission). *)
let verdict_class (pragmas: pragma list) : string =
  if relaxed_requested pragmas then "relaxed"
  else
    match declared_capacity_contracts pragmas with
    | contracts, _
      when List.exists (fun (_, cc) -> cc.cc_depth <> None) contracts ->
        "bounded"
    | _ -> "proved"

let precheck_refusals ~(plan: string) ~(mono: mono_module)
    ~(machine_json: string option) ~(host_json: string option)
    ~(strict: bool) ~(relaxed: bool) ~(strict_marker: bool)
    ~(contracts: (string * capacity_contract) list) :
    refusal list =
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
     let allocation_bound_of fn =
       match List.assoc_opt fn contracts with
       | Some contract -> contract.cc_allocation
       | None -> None
     in
     let uncovered =
       List.filter_map
         (fun (fn, name) ->
           match allocation_bound_of fn with
           | Some _ -> None
           | None -> Some name)
         dynamic
     in
     if uncovered <> [] then
       refusals :=
         { r_code = "E6048";
           r_what =
             Printf.sprintf
               "dynamic-size allocation(s) (%s) have no statically known byte \
                size: a capacity check needs a constant size, a bounded \
                capacity contract (`Liquid_Hw_Requires(..., Allocation => ...)`), \
                or an explicit `Liquid_Hw_Relaxed` opt-out"
               (String.concat ", " uncovered) }
         :: !refusals);
  (if strict_marker then
     let unknown = uncontracted_calls ~contracts mono in
     if unknown <> [] then
       let described =
         List.map
           (fun (fn, name) ->
             if fn = "" then name
             else Printf.sprintf "'%s': %s" fn name)
           unknown
       in
       refusals :=
         { r_code = "E6052";
           r_what =
             Printf.sprintf
               "call(s) to function(s) with no declared capacity contract (%s) \
                are not bounded under `Liquid_Hw_Strict`: declare \
                `pragma Liquid_Hw_Requires(Function => ..., Bytes => ...)` for \
                the callee or call a local function"
               (String.concat ", " described) }
         :: !refusals);
  let loop_allocs = unbounded_loop_allocations mono in
  (if loop_allocs <> [] && not relaxed
      && (strict || Option.is_some machine_json) then
     let described =
       List.map
         (fun (fn, name) ->
           if fn = "" then name
           else Printf.sprintf "'%s': %s" fn name)
         loop_allocs
     in
     refusals :=
       { r_code = "E6051";
         r_what =
           Printf.sprintf
             "allocation(s) inside a loop whose trip count is not statically \
              known (%s) have no compile-time byte bound: the module arena \
              never frees, so each iteration adds another block; use a \
              `for` loop with constant bounds or allocate outside the loop"
             (String.concat ", " described) }
       :: !refusals);
  (match machine_json with
  | Some text -> (
      match machine_dram_limits text with
      | Some (capacity, granule) ->
          let indirect = indirect_calls mono in
          if indirect <> [] then
            let described =
              List.map
                (fun (fn, ptr) ->
                  let who =
                    if fn = "" then "a constant initializer"
                    else Printf.sprintf "'%s'" fn
                  in
                  Printf.sprintf "%s calls through function pointer '%s'" who
                    ptr)
                indirect
            in
            refusals :=
              { r_code = "E6050";
                r_what =
                  Printf.sprintf
                    "function-pointer call(s) (%s) have an unknown target, so \
                     the callee's working set cannot be folded against the \
                     declared %d-byte capacity: call a named function instead"
                    (String.concat ", " described) capacity }
              :: !refusals
          else
            let summaries = call_summaries ~relaxed ~granule ~contracts mono in
            List.iter
              (fun refusal -> refusals := refusal :: !refusals)
              (List.rev
                 (fold_cross_call ~capacity ~space:"cpu_dram" ~contracts
                    summaries))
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
  let contracts, base_contract_conflict = declared_capacity_contracts pragmas in
  let contract_conflict =
    match base_contract_conflict with
    | Some _ -> base_contract_conflict
    | None ->
        let _, imported_aliases = external_call_scan mono in
        List.find_map
          (fun (original, local) ->
            match
              List.assoc_opt original contracts,
              List.assoc_opt local contracts
            with
            | Some a, Some b when a <> b ->
                if a.cc_bytes <> b.cc_bytes then
                  Some
                    (Printf.sprintf
                       "'%s' is declared %d bytes and its import nickname \
                        '%s' is declared %d bytes"
                       original a.cc_bytes local b.cc_bytes)
                else
                  Some
                    (Printf.sprintf
                       "'%s' and its import nickname '%s' declare different \
                        optional bounds"
                       original local)
            | _ -> None)
          imported_aliases
  in
  let strict_marker = strict_requested pragmas in
  let relaxed_marker = relaxed_requested pragmas in
  let contract_unknown =
    match contract_conflict with
    | Some _ -> None
    | None ->
        let names = mono_function_names mono in
        let imported = external_call_names mono in
        List.find_opt
          (fun (fn, _) ->
            not (Hashtbl.mem names fn) && not (Hashtbl.mem imported fn))
          contracts
  in
  (* A contract naming a local instance method applies to that method's
     summary label, alongside any function contract that shares the name. *)
  let contracts =
    let aliases = local_method_contract_aliases mono in
    contracts
    @ List.concat_map
        (fun (fn, contract) ->
          List.filter_map
            (fun (name, label) ->
              if name = fn then Some (label, contract) else None)
            aliases)
        contracts
  in
  let resolved_module_sku =
    match sku_value with
    | None -> Ok None
    | Some value -> (
        match resolve_profile_value ~label:"Liquid_Sku" value with
        | Ok evidence -> Ok (Some evidence)
        | Error why -> Error why)
  in
  let lane = declared_lane ~profile () in
  let module_name = match mono with MonoModule (name, _) -> mod_name_string name in
  let unadmitted ?machine_profile ?host_profile code what =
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
        v_machine_profile = machine_profile;
        v_host_profile = host_profile }
  in
  let module_machine =
    match resolved_module_sku with Ok value -> value | Error _ -> None
  in
  let env_value var =
    match Sys.getenv_opt var with
    | Some value when String.trim value <> "" -> Some (String.trim value)
    | _ -> None
  in
  (* An explicit environment value that cannot be read or parsed is still a
     build input: record what was asked for and why it failed, so the verdict
     and ledger do not leave provenance blank when the gate refuses it. *)
  let env_profile_result var label =
    match env_value var with
    | None -> (None, None)
    | Some value -> (
        match resolve_profile_value ~label value with
        | Ok evidence -> (Some evidence, None)
        | Error why ->
            (Some { pe_name = "unreadable " ^ label;
                    pe_sha256 = sha256_hex value;
                    pe_provenance = why;
                    pe_json = value },
             Some why))
  in
  let machine_env_profile, machine_env_error =
    env_profile_result "AUSTRAL_HW_MACHINE" "AUSTRAL_HW_MACHINE"
  in
  let host_env_profile, host_env_error =
    env_profile_result "AUSTRAL_HW_HOST" "AUSTRAL_HW_HOST"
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
  | None when Option.is_some contract_conflict ->
      unadmitted "E6001"
        (Printf.sprintf
           "this module declares conflicting or invalid hardware capacity \
            contracts (%s): `pragma Liquid_Hw_Requires(Function => ..., Bytes \
            => ...)` names one bound per function, so it may not say two \
            different things"
           (Option.get contract_conflict))
  | None when Option.is_some contract_unknown ->
      let fn = fst (Option.get contract_unknown) in
      unadmitted "E6001"
        (Printf.sprintf
           "this module's `Liquid_Hw_Requires` contract names function `%s`, \
            which the module neither defines nor imports a call to" fn)
  | None when strict_marker && relaxed_marker ->
      unadmitted "E6001"
        "this module declares both `Liquid_Hw_Strict` and `Liquid_Hw_Relaxed`: \
         dynamic-size allocations are refused by default, so `Liquid_Hw_Relaxed` \
         is an explicit opt-out and cannot be combined with the strict marker"
  | None when Option.is_none module_machine && Option.is_some machine_env_error ->
      unadmitted ?machine_profile:machine_env_profile ?host_profile:host_env_profile
        "E6001"
        (Printf.sprintf
           "this build's `AUSTRAL_HW_MACHINE` profile could not be used: %s"
           (Option.get machine_env_error))
  | None when Option.is_some host_env_error ->
      unadmitted ?machine_profile:machine_env_profile ?host_profile:host_env_profile
        "E6001"
        (Printf.sprintf
           "this build's `AUSTRAL_HW_HOST` profile could not be used: %s"
           (Option.get host_env_error))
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
    let default_profile getter label =
      match getter () with
      | Some text -> (
          match profile_evidence_of_text ~label text with
          | Ok evidence -> Some evidence
          | Error _ -> None)
      | None -> None
    in
    (* An explicit SKU or environment value wins. When neither is given, the
       bridge's compiled-in default profile is what the gate checked against,
       so the verdict and ledger name that profile and its digest instead of
       leaving provenance blank, and the OCaml-side fold, E6050 and E6051 run
       against that same resolved profile rather than only an explicit one. *)
    let machine_explicit =
      match module_machine with
      | Some _ as evidence -> evidence
      | None -> machine_env_profile
    in
    let machine_profile =
      match machine_explicit with
      | Some _ -> machine_explicit
      | None when Option.is_none (env_value "AUSTRAL_HW_MACHINE") ->
          default_profile
            CamlCompiler_rust_bridge.hardware_default_machine_profile
            "bridge default machine profile"
      | None -> None
    in
    let host_profile =
      match host_env_profile with
      | Some _ -> host_env_profile
      | None when Option.is_none (env_value "AUSTRAL_HW_HOST") ->
          default_profile
            CamlCompiler_rust_bridge.hardware_default_host_profile
            "bridge default host profile"
      | None -> None
    in
    let allocation_bounds =
      List.filter_map
        (fun (name, contract) ->
          match contract.cc_allocation with
          | Some bytes -> Some (name, bytes)
          | None -> None)
        contracts
    in
    let plan = plan_json ~lane ~allocation_bounds ~relaxed:relaxed_marker mono in
    let machine_json = Option.map (fun p -> p.pe_json) machine_profile in
    let host_json = Option.map (fun p -> p.pe_json) host_profile in
    let extra_refusals =
      precheck_refusals ~plan ~mono ~machine_json ~host_json
        ~strict:(not relaxed_marker) ~relaxed:relaxed_marker
        ~strict_marker ~contracts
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
