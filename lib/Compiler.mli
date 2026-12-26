(*
   Part of the Austral project, under the Apache License v2.0 with LLVM Exceptions.
   See LICENSE file for details.

   SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
*)
open Identifier

type compiler

val empty_compiler : compiler

(** EX8a: build or load the cached prelude (`Austral.Pervasive` + `Austral.Memory`).
    `use_store:false` forces the uncached build. *)
val build_prelude : use_store:bool -> unit -> compiler

(** EX8a: `hit`, `miss`, `disabled`, `invalid`, `store-error`, or `gap:<why>`. *)
val last_prelude_cache_status : string ref

val compiler_code : compiler -> string

(** The environment after the builtins and any compiled modules. *)
val cenv : compiler -> Env.env

type module_source =
  | TwoFileModuleSource of {
      int_filename: string;
      int_code: string;
      body_filename: string;
      body_code: string
    }
  | BodyModuleSource of {
      body_filename: string;
      body_code: string
    }

(** A module that passed the ordinary checked frontend (parse/combine, return
    check, desugaring, extraction, typing, plugins, linearity, body extraction
    and monomorphization). Used by non-C backends so they consume the same
    checked program as the C/CPS paths. *)
type prepared_module = {
  prepared_env : Env.env;
  prepared_name : module_name;
  prepared_typed : Stages.Tast.typed_module;
  prepared_mono : Stages.Mtast.mono_module;
  (** The module-level pragmas the body declared — UL1's
      [pragma Liquid_Profile(<lane>)] among them. Kept because no later stage
      has a slot for a declaration that is true of the module rather than of a
      definition inside it. *)
  prepared_pragmas : Common.pragma list;
}

(** Run the shared checked-frontend stages once. [after_typing] runs between
    linearity checking and body extraction (opt-in passes only). *)
val prepare_module :
  ?after_typing:(Stages.Tast.typed_module -> unit) ->
  Env.env -> module_source ->
  Env.env * prepared_module

val compile_mod : compiler -> module_source -> compiler

(** EX8b: measured facet hit/miss/run-only counters for this process. *)
val module_cache_stats : unit -> string

val compile_multiple : compiler -> module_source list -> compiler

val compile_entrypoint : compiler -> module_name -> identifier -> compiler

val post_compile : compiler -> compiler

val use_cps_jit : bool ref
val jit_server_mode : bool ref
val emit_cps_path : string option ref

(** U07: emit the CPS artifact without initializing the bridge or compiling it.
    No C output and no JIT fallback: an empty or failed lowering raises. *)
val emit_cps_only : bool ref
(** U17: accumulate every module's functions into one CPS artifact. The caller
    must invoke {!flush_cps_bundle} after the whole source list is lowered. *)
val emit_cps_bundle : bool ref
val flush_cps_bundle : unit -> unit

(** U11: where to write the canonical adapter descriptors the CPS lowering
    requires, in the form `umbrella/src/interface.rs` parses. *)
val emit_adapters_path : string option ref

(** avm-pkg: run the package totality pass on every compiled module. *)
val pkg_totality : bool ref

(** PLAN_egison.md E6: specialize the generated Egison rule modules' trivial
    field accessors at call sites. Off by default. *)
val egison_specialize : bool ref

(** avm-pkg: export each compiled module's `Derivation` constants to this
    plan JSON path (merging with an existing file). *)
val emit_derivations_path : string option ref

(** memsafe: export the linearity ledger — the checker's linear-resource and
    borrow decisions — to this JSON path, merging with an existing file
    (docs/memsafe.md §3). *)
val emit_linearity_ledger_path : string option ref

(** D18: require liquid verification. A missing/inconclusive prover is a
    compile error rather than a structured skip. *)
val liquid_required : bool ref

(** Hash table of compiled JIT function pointers keyed by function name. *)
val jit_functions : (string, int64) Hashtbl.t

(** Hot-swap: recompile the given module sources via CPS-JIT and replace
    the running JIT module. Returns true on success. *)
val cps_jit_swap_modules : module_source list -> bool

(** EX8d: measured warm-swap counters (modules prepared vs reused). *)
val swap_cache_stats : unit -> string
val reset_swap_cache_stats : unit -> unit
