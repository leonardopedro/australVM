(* CamlCompiler_rust_bridge.ml
   High-level OCaml API to Rust/Cranelift bridge
   
   This module provides the complete pipeline:
   1. Compile Austral MAST to CPS IR (binary)
   2. Pass to Rust bridge for Cranelift compilation
   3. Get back native function pointer
*)

open Stages.Mtast
open MonoType
open Identifier

external c_compile_to_function : bytes -> int -> int64 = "ocaml_compile_to_function"
external c_initialize_bridge : unit -> int64 = "ocaml_initialize_bridge"
external c_bridge_ready : unit -> int64 = "ocaml_bridge_ready"
external c_execute_function : int64 -> int64 = "ocaml_execute_function"
external c_execute_function_1 : int64 -> int64 -> int64 = "ocaml_execute_function_1"
external c_execute_function_2 : int64 -> int64 -> int64 -> int64 = "ocaml_execute_function_2"
external c_last_error : unit -> string option = "ocaml_cranelift_last_error"
external c_austral_unf : string -> string option = "ocaml_austral_unf"
external c_austral_defeq : string -> string -> string option = "ocaml_austral_defeq"
external c_hardware_gate : string -> string -> string option = "ocaml_hardware_gate"
external c_hardware_default_machine_profile : unit -> string option = "ocaml_hardware_default_machine_profile"
external c_hardware_default_host_profile : unit -> string option = "ocaml_hardware_default_host_profile"
external c_lookup_function : string -> int64 = "ocaml_lookup_function"
external c_list_function_names : unit -> string = "ocaml_list_function_names"
external c_set_allow_all : unit -> unit = "ocaml_set_allow_all"
external c_set_link_time_imports : bool -> unit = "ocaml_set_link_time_imports"
external c_load_auth_manifest : string -> int64 = "ocaml_load_auth_manifest"
external c_swap_binary : bytes -> int -> int64 = "ocaml_swap_binary"

let set_allow_all () : unit = c_set_allow_all ()

(* Code generation (``--target-type=c``) emits a cell that is linked later,
   so a symbol the JIT cannot resolve is a cross-cell import, not a compile
   failure. Turning this on binds such imports to a trap thunk; JIT
   execution targets leave it off and keep the hard failure. *)
let set_link_time_imports (on: bool) : unit = c_set_link_time_imports on

let load_auth_manifest (manifest: string) : bool =
  c_load_auth_manifest manifest = 1L
external c_cedar_load_policy : string -> int64 = "ocaml_cedar_load_policy"
external c_cedar_check_runtime : string -> string -> string -> int64 = "ocaml_cedar_check_runtime"
external c_set_cell_jit_ptr : int64 -> int64 -> unit = "ocaml_set_cell_jit_ptr"
external c_cell_swap : int64 -> int64 -> int = "ocaml_cell_swap"
external c_scheduler_dispatch : unit -> unit = "ocaml_scheduler_dispatch"
external c_au_alloc : int64 -> int64 = "ocaml_au_alloc"
external c_install_arena : int64 -> int64 = "ocaml_install_arena"
external c_arena_used : unit -> int64 = "ocaml_arena_used"

(* EX7c: install a fresh active arena for a module run and read the bytes
   handed out so far. Used only by the differential oracle; admission is
   always the static gate. *)
let install_arena (size: int) : int64 = c_install_arena (Int64.of_int size)
let arena_used () : int = Int64.to_int (c_arena_used ())
external c_load : int64 -> int64 = "ocaml_load"
external c_store : int64 -> int64 -> unit = "ocaml_store"

let bridge_initialized = ref false

let initialize () : bool =
  if !bridge_initialized then
    true
  else
    let result = c_initialize_bridge () in
    bridge_initialized := (result = 1L);
    !bridge_initialized

let is_ready () : bool =
  c_bridge_ready () = 1L

let last_jit_error () : string option =
  c_last_error ()

let compile_binary (binary: string) : (int64 * string option) =
  if not (is_ready ()) && not (initialize ()) then
    (Int64.zero, Some "JIT bridge not initialized")
  else
    let binary_bytes = Bytes.of_string binary in
    let ptr = c_compile_to_function binary_bytes (Bytes.length binary_bytes) in
    if ptr = Int64.zero then
      (Int64.zero, last_jit_error ())
    else
      (ptr, None)

let swap_binary (binary: string) : (int64 * string option) =
  if not (is_ready ()) && not (initialize ()) then
    (Int64.zero, Some "JIT bridge not initialized")
  else
    let binary_bytes = Bytes.of_string binary in
    let ptr = c_swap_binary binary_bytes (Bytes.length binary_bytes) in
    if ptr = Int64.zero then
      (Int64.zero, last_jit_error ())
    else
      (ptr, None)

let execute_function (ptr: int64) : int64 =
  c_execute_function ptr

let execute_function_1 (ptr: int64) (arg1: int64) : int64 =
  c_execute_function_1 ptr arg1

let execute_function_2 (ptr: int64) (arg1: int64) (arg2: int64) : int64 =
  c_execute_function_2 ptr arg1 arg2

let compile_mast (_module_name: module_name) (decls: mdecl list) : int64 option =
  (* Never fall back to a "demo" pointer: a module with no compilable
     functions or a failed compile must read as None (the failure is
     recorded on the bridge's last-error channel via `last_jit_error`), so
     the caller can never execute the wrong code silently. *)
  if not (is_ready ()) && not (initialize ()) then None
  else
    match CpsGen.compile_module _module_name decls with
    | None -> None
    | Some cps_bytes ->
        let ptr = c_compile_to_function cps_bytes (Bytes.length cps_bytes) in
        if ptr = Int64.zero then None else Some ptr

let compile_function (name: string) (params: (string * mono_ty) list) (body: mstmt) : int64 option =
  if not (is_ready ()) && not (initialize ()) then None
  else
    match CpsGen.compile_function_expr name params body with
    | None -> None
    | Some cps_bytes ->
        let ptr = c_compile_to_function cps_bytes (Bytes.length cps_bytes) in
        if ptr = Int64.zero then None else Some ptr

let compile_constant (name: string) (value: int64) : int64 option =
  let body = MReturn (MIntConstant (Int64.to_string value)) in
  compile_function name [] body

let lookup_function (name: string) : int64 =
  c_lookup_function name

let list_function_names () : string list =
  let json = c_list_function_names () in
  try
    match Yojson.Basic.from_string json with
    | `List items -> List.filter_map (function
        | `String s -> Some s
        | _ -> None) items
    | _ -> []
  with _ -> []

let cedar_load_policy (policy: string) : bool =
  c_cedar_load_policy policy = 1L

let cedar_check (p: string) (a: string) (r: string) : bool =
  c_cedar_check_runtime p a r = 1L

let set_cell_jit_ptr (desc: int64) (jit: int64) : unit =
  c_set_cell_jit_ptr desc jit

let cell_swap (old_id: int64) (new_desc: int64) : int =
  c_cell_swap old_id new_desc

let scheduler_dispatch () : unit =
  c_scheduler_dispatch ()

let au_alloc (size: int64) : int64 =
  c_au_alloc size

let load (ptr: int64) : int64 =
  c_load ptr

let store (ptr: int64) (value: int64) : unit =
  c_store ptr value

(** Austral→deltanet UNF translation (S36-cycle kernel call): run an Austral
    source fragment through the kernel's `uk_austral_unf` symbol and return
    the `AustralReport` JSON (`{"value": "5", "unf_hash": ...}`), or None
    when the kernel/bridge is unavailable. This is the "call the kernel
    from the compiler" direction the Deltanet_plugin pass uses. *)
let austral_unf_json (src: string) : string option =
  c_austral_unf src

(** Conversion check between two Austral source fragments (S36-cycle kernel
    call): run both through the kernel's `uk_austral_defeq` symbol and return
    the `AustralDefeqReport` JSON
    (`{"equivalent": true, "unf_hash_a": ..., "witness": [[a,b],...]}`), or
    None when the kernel/bridge is unavailable. The report carries the
    isomorphism witness π when the two unique normal forms are isomorphic —
    the certificate Deltanet_plugin's conversion gate acts on. *)
let austral_defeq_json (src_a: string) (src_b: string) : string option =
  c_austral_defeq src_a src_b

(** UL4b: the hardware build gate. `json` is the `PlacementPlan` the compiler
    built from its own lowering (`HardwareBoundsGate.plan_json`); `outdir`, when
    non-empty, receives the DIMACS/LRAT certificate next to the module. `None`
    means the bridge did not answer, which is a refusal. *)
let hardware_gate (plan_json: string) (outdir: string) : string option =
  c_hardware_gate plan_json outdir

(** The default machine and host profiles compiled into the bridge, as raw
    JSON text, or None when the bridge cannot answer. The OCaml gate reads them
    to record which profiles a build without an explicit SKU was checked
    against. *)
let hardware_default_machine_profile () : string option =
  c_hardware_default_machine_profile ()

let hardware_default_host_profile () : string option =
  c_hardware_default_host_profile ()
