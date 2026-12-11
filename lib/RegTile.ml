(* RegTile.ml — E6033's register arrays, recognized once.

   `E6033` says a `REG`-placed array needs a native dtype, a static length and
   compile-time-constant in-range indices, and that a tile which does not fit is
   refused rather than spilled. That obligation is only meaningful if the
   compiler's placement claim is *true of its own lowering*: the OCaml walk used
   to report `"registers": []` — "no array stays resident" — because the CPS
   lowering staged every buffer through memory, so any `reg` claim would have
   described a placement the lowering does not make.

   This module is the one predicate that both sides use. A *static tile* is a
   buffer the function allocates itself with a literal length and then touches
   only at literal indices:

     let t: Address[F64] := @embed(Address[F64], "au_calloc($1, $2)",
                                   sizeof(F64), 4);
     t[0] := 1.0;
     ...
     let s: F64 := t[2];

   The anchor has two shapes. The first is the in-function embed above. The
   second is a *call*: `var t := allocateBuffer(4)` lowers to
   `t = monomorph_(Id.MonoId n)(4)`, and the `au_calloc` sits in that
   monomorph's body. The mono id is opaque, so the
   callee is identified by its shape — one `MReturn`, the `au_calloc` embed,
   and the embed's count its own parameter ({!allocators_of_decls}). A
   fixed-size allocator, a wrapper returning something else, or one with two
   returns is not an allocator and grants nothing.

   The recognizer refuses anything it cannot see through, and a refusal is
   silent rather than an error: an unrecognized buffer is a memory placement,
   exactly as before, and makes no register claim. A refusal *must* also be
   complete — if a single use of the buffer is not a constant index (a dynamic
   index, a store to the pointer itself, a `Span` construction, a call that
   hands the pointer out), the whole tile is refused, because the lowering can
   only keep it in registers when every access is static.

   [Compiler_cps] turns a recognized tile into `length` CPS variables, so the
   elements are machine words in the calling convention and nothing is
   allocated; [HardwareBoundsGate] reports the very same description as a
   `registers` entry. Sharing the recognizer is what keeps the certificate and
   the emitted code from drifting apart. *)

open MonoType
open Stages.Mtast
open Identifier

(* The register-resident element types a SKU can declare. `hwprofile`'s
   `DType` is the accelerator vocabulary (`f16`, `bf16`, `f32`, `f64`, `i8`,
   `i4`, `fp4`), so an element type outside it has no declarable native dtype
   and is not a tile. Widening this list is a change to what a certificate can
   claim, so it belongs here next to its reason — not in a caller. *)
let dtype_of_mono_ty (ty: mono_ty) : (string * int) option =
  match ty with
  | MonoDoubleFloat -> Some ("f64", 8)
  | MonoSingleFloat -> Some ("f32", 4)
  | MonoInteger (_, Width8) -> Some ("i8", 1)
  | _ -> None

type tile = {
  (* The local that names the pointer. *)
  t_name : string;
  (* The `MLetTmp` the allocation was bound to. *)
  t_tmp : string;
  (* The native dtype, spelled as the machine profiles spell it. *)
  t_dtype : string;
  t_len : int;
  (* Bytes per element. *)
  t_size : int;
  (* The constant indices the program uses, ascending and unique. *)
  t_indices : int list;
}

let element_of (ty: mono_ty) : mono_ty option =
  match ty with
  | MonoPointer element | MonoAddress element | MonoSpan (element, _) | MonoSpanMut (element, _) ->
      Some element
  | _ -> None

(* `au_calloc($1, $2)` with a literal count, as the anchor for a tile. The
   embed's result type carries the element type; the count is the one thing the
   footprint needs and the only thing a caller can make dynamic. *)
(* The *call* anchor: a buffer from `Memory.allocateBuffer(count)` is the same
   shape one step removed — the call's result type carries the element type
   and the argument carries the count, but the `au_calloc` sits in the callee.
   The mono id is opaque (`Id.MonoId n`), so the identity is the callee's own
   shape: a function monomorph whose single `MReturn` is an `au_calloc` embed
   whose count argument names one of its own parameters. A fixed-size allocator,
   a wrapper that returns something else, or a function with two returns is not
   the allocator and grants nothing. `allocators_of_decls` is that table. *)
type allocators = (Id.mono_id * mono_ty) list

let rec returns (s: mstmt) : mexpr list =
  match s with
  | MReturn value -> [ value ]
  | MBlock (first, second) -> returns first @ returns second
  | MIf (_, then_branch, else_branch) -> returns then_branch @ returns else_branch
  | MWhile (_, body) | MFor (_, _, _, body) | MBorrow { body; _ } -> returns body
  | MLet (_, _, body) | MDestructure (_, _, body) -> returns body
  | MCase (_, whens, _) ->
      List.concat_map (fun (MTypedWhen (_, _, branch)) -> returns branch) whens
  | MSkip | MAssign _ | MAssignVar _ | MInitialAssign _ | MDiscarding _
  | MLetTmp _ | MAssignTmp _ ->
      []

(* The allocation a monomorphized allocator performs: one return, the
   `au_calloc` embed, and its count is the function's own parameter. *)
let allocator_result (params: mvalue_parameter list) (body: mstmt) : mono_ty option =
  let names =
    List.map (fun (MValueParameter (id, _)) -> ident_string id) params
  in
  let count_is_a_parameter (e: mexpr) : bool =
    match e with
    | MLocalVar (q, _) | MTemporary (q, _) | MParamVar (q, _) ->
        List.mem (ident_string q) names
    | _ -> false
  in
  match returns body with
  | [ MEmbed (ty, code, [ _size; count ]) ]
    when String.trim code = "au_calloc($1, $2)" && count_is_a_parameter count -> (
      match element_of ty with Some _ -> Some ty | None -> None)
  | _ -> None

let allocators_of_decls (decls: mdecl list) : allocators =
  List.filter_map
    (function
      | MFunctionMonomorph (id, params, _rt, body) ->
          Option.map (fun ty -> (id, ty)) (allocator_result params body)
      | _ -> None)
    decls

(* A literal count, through the casts the frontend writes around an index
   (`allocateBuffer(4)` monomorphizes the argument with an `Index` cast). *)
let rec literal_int (e: mexpr) : int option =
  match e with
  | MIntConstant text -> int_of_string_opt (String.trim text)
  | MCast (inner, _) | MTypecast (inner, _) -> literal_int inner
  | _ -> None

let tile_alloc ?(allocators = []) (expr: mexpr) : (mono_ty * int) option =
  match expr with
  | MEmbed (ty, code, [ _size; count ]) when String.trim code = "au_calloc($1, $2)" -> (
      match literal_int count with
      | Some len when len > 0 -> Some (ty, len)
      | _ -> None)
  | MGenericFuncall (id, [ count ], _rt) when List.mem_assoc id allocators -> (
      (* The element type is the allocator's: `Memory.allocateBuffer[T]` returns
         `Address[T]`, and the embed's type is that `T`. The call's own result
         type is the same type, but taking it from the callee means a call whose
         declared type is a lie grants nothing. *)
      match literal_int count, List.assoc_opt id allocators with
      | Some len, Some ty when len > 0 -> Some (ty, len)
      | _ -> None)
  | _ -> None

(* An index the lowering can resolve at compile time. *)
let constant_index (expr: mexpr) : int option =
  match expr with
  | MIntConstant text -> int_of_string_opt (String.trim text)
  | _ -> None

(* A local's uses arrive as a bare `identifier`; an assignment target as a
   `qident`. Both are matched by the name the lowering binds. *)
let binds (name: string) (id: identifier) : bool = ident_string id = name

let binds_q (name: string) (q: qident) : bool = ident_string (original_name q) = name

(* Every use of `name` in `body`, resolved to an index when it is one.

   A path expression is desugared into a borrow of the variable, so an index
   arrives as `MArrayIndex` over the borrow's *temporary* and the buffer's own
   name is one `MBorrow` up. The renames in scope are tracked here so a write
   (`t[0] := v`) counts as a use of `t`, which is what the recognizer needs in
   order to refuse — or accept — the whole tile. *)
type occurrence = Static of int | Other

let occurrences (name: string) (body: mstmt) : occurrence list =
  let found = ref [] in
  let note o = found := o :: !found in
  let renames : (string * string) list ref = ref [] in
  let rec resolve (n: string) (depth: int) : string =
    if depth > 8 then n
    else
      match List.assoc_opt n !renames with
      | Some origin -> resolve origin (depth + 1)
      | None -> n
  in
  let names (q: string) : bool = resolve q 0 = name in
  let rec expr_iter (e: mexpr) : unit =
    match e with
    | MLocalVar (q, _) -> if names (ident_string q) then note Other
    | MTemporary (q, _) -> if names (ident_string q) then note Other
    | MArrayIndex (base, idx, _) | MSpanIndex (base, idx, _) -> (
        (* The base is consumed here, so a tile access is classified once and
           never also counted as a bare use of the pointer. *)
        note_base base idx
        )
    | MDeref (MLocalVar (q, _)) -> if names (ident_string q) then note (Static 0)
    | MNilConstant | MBoolConstant _ | MIntConstant _ | MFloatConstant _
    | MStringConstant _ | MConstVar _ | MParamVar _ | MGenericFunVar _
    | MConcreteFunVar _ | MSizeOf _ -> ()
    | MDeref inner | MCast (inner, _) | MNegation inner | MTypecast (inner, _) ->
        expr_iter inner
    | MConcreteFuncall (_, _, args, _)
    | MGenericFuncall (_, args, _)
    | MConcreteMethodCall (_, _, args, _)
    | MGenericMethodCall (_, _, args, _)
    | MFptrCall (_, args, _)
    | MEmbed (_, _, args) -> List.iter expr_iter args
    | MComparison (_, left, right) | MConjunction (left, right)
    | MDisjunction (left, right) ->
        expr_iter left;
        expr_iter right
    | MIfExpression (condition, then_value, else_value) ->
        expr_iter condition;
        expr_iter then_value;
        expr_iter else_value
    | MRecordConstructor (_, fields) | MUnionConstructor (_, _, fields) ->
        List.iter (fun (_, field) -> expr_iter field) fields
    | MSlotAccessor (inner, _, _) | MPointerSlotAccessor (inner, _, _) ->
        expr_iter inner
  and note_base (base: mexpr) (idx: mexpr) : unit =
    match base with
    | MLocalVar (q, _) when names (ident_string q) -> (
        match constant_index idx with
        | Some k -> note (Static k)
        | None -> note Other)
    | _ -> expr_iter base;
    expr_iter idx
  and stmt_iter (s: mstmt) : unit =
    match s with
    | MSkip -> ()
    | MLet (_, _, body) -> stmt_iter body
    | MDestructure (_, value, body) ->
        expr_iter value;
        stmt_iter body
    | MAssign (left, right) ->
        expr_iter left;
        expr_iter right
    | MAssignVar (q, value) | MInitialAssign (q, value) ->
        if names (ident_string (original_name q)) then note Other;
        expr_iter value
    | MIf (condition, then_branch, else_branch) ->
        expr_iter condition;
        stmt_iter then_branch;
        stmt_iter else_branch
    | MCase (scrutinee, whens, _) ->
        expr_iter scrutinee;
        List.iter (fun (MTypedWhen (_, _, branch)) -> stmt_iter branch) whens
    | MWhile (condition, branch) ->
        expr_iter condition;
        stmt_iter branch
    | MFor (_, from_value, to_value, branch) ->
        expr_iter from_value;
        expr_iter to_value;
        stmt_iter branch
    | MBorrow { original; rename; body; _ } ->
        (* `&t` lowers to a temporary bound to `t`'s value, so uses inside the
           body name the temporary. *)
        let saved = !renames in
        renames := (ident_string rename, ident_string original) :: saved;
        stmt_iter body;
        renames := saved
    | MBlock (first, second) ->
        stmt_iter first;
        stmt_iter second
    | MDiscarding value -> expr_iter value
    | MReturn value -> expr_iter value
    | MLetTmp (_, _, value) -> expr_iter value
    | MAssignTmp (_, value) -> expr_iter value
  in
  stmt_iter body;
  List.rev !found

(* The first statement of a chain, which is where a `let`'s initialiser sits. *)
let rec first_stmt (s: mstmt) : mstmt =
  match s with MBlock (first, _) -> first_stmt first | other -> other

(* The chain after that first statement. The `x := tmp` that binds the
   allocation is the tile's construction, not a use of it, so the use scan
   starts after it — counting it would refuse every tile. *)
let drop_first (s: mstmt) : mstmt = match s with MBlock (_, rest) -> rest | _ -> MSkip

(* The allocation a `let`/`var` binding is initialised from. A `let` hoists
   its initialiser into a temporary (`x := tmp`, `tmp := @embed(...)`); a `var`
   keeps the embed in the initial assignment itself, so both shapes are the
   same anchor. The second component is the temporary the lowering must
   decline, or the tile's own name when there is none. *)
let anchor_of ?(allocators = []) (allocs: (string, mono_ty * int) Hashtbl.t) (name: identifier)
    (rhs: mexpr) : ((mono_ty * int) * string) option =
  match rhs with
  | MTemporary (tmp, _) -> (
      match Hashtbl.find_opt allocs (ident_string tmp) with
      | Some entry -> Some (entry, ident_string tmp)
      | None -> None)
  | _ ->
      Option.map
        (fun entry -> (entry, ident_string name))
        (tile_alloc ~allocators rhs)

let tile_of_let ?(allocators = []) (allocs: (string, mono_ty * int) Hashtbl.t)
    (name: identifier) (body: mstmt) : tile option =
  match first_stmt body with
  | MInitialAssign (q, rhs) when binds_q (ident_string name) q -> (
      match anchor_of ~allocators allocs name rhs with
      | None -> None
      | Some ((pointer_ty, len), tmp_name) -> (
          match element_of pointer_ty with
          | None -> None
          | Some element -> (
              match dtype_of_mono_ty element with
              | None -> None
              | Some (dtype, size) ->
                  (* Every use must be a static index inside the tile. One
                     dynamic index, one escape, and the buffer stays in
                     memory — the lowering keeps the whole thing or nothing. *)
                  let uses = occurrences (ident_string name) (drop_first body) in
                  let indices =
                    List.fold_left
                      (fun acc use ->
                        match use with
                        | Other -> None
                        | Static k -> (
                            match acc with
                            | None -> None
                            | Some acc -> if k >= 0 && k < len then Some (k :: acc) else None))
                      (Some []) uses
                  in
                  match indices with
                  | None -> None
                  | Some indices ->
                      Some
                        {
                          t_name = ident_string name;
                          t_tmp = tmp_name;
                          t_dtype = dtype;
                          t_len = len;
                          t_size = size;
                          t_indices = List.sort_uniq compare indices;
                        })))
  | _ -> None

(* Every static tile a function body allocates, in binding order. *)
let tiles ?(allocators = []) (body: mstmt) : tile list =
  let allocs : (string, mono_ty * int) Hashtbl.t = Hashtbl.create 8 in
  let found = ref [] in
  let rec stmt_iter (s: mstmt) : unit =
    (match s with
    | MLetTmp (tmp, _, value) -> (
        match tile_alloc ~allocators value with
        | Some entry -> Hashtbl.replace allocs (ident_string tmp) entry
        | None -> ())
    | MLet (name, _, body) -> (
        match tile_of_let ~allocators allocs name body with
        | Some tile -> found := tile :: !found
        | None -> ())
    | _ -> ());
    match s with
    | MSkip | MAssign _ | MAssignVar _ | MInitialAssign _ | MDiscarding _
    | MReturn _ | MLetTmp _ | MAssignTmp _ ->
        ()
    | MLet (_, _, body) | MDestructure (_, _, body) -> stmt_iter body
    | MWhile (_, branch) | MFor (_, _, _, branch) -> stmt_iter branch
    | MIf (_, then_branch, else_branch) ->
        stmt_iter then_branch;
        stmt_iter else_branch
    | MCase (_, whens, _) ->
        List.iter (fun (MTypedWhen (_, _, branch)) -> stmt_iter branch) whens
    | MBorrow { body; _ } -> stmt_iter body
    | MBlock (first, second) ->
        stmt_iter first;
        stmt_iter second
  in
  stmt_iter body;
  List.rev !found
