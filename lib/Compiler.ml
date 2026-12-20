(*
   Part of the Austral project, under the Apache License v2.0 with LLVM Exceptions.
   See LICENSE file for details.

   SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
*)
open Identifier
open Id
open Env
open BuiltIn
open BuiltInModules
open ParserInterface
open CombiningPass
open ExtractionPass
open TypingPass
open BodyExtractionPass
open CodeGen
open CRenderer
open CRepr
open Cst
open CstUtil
open Stages.Tast
open Error
open Stages
open Linked
open Mtast
open Monomorphize
open ReturnCheck
open LinearityCheck
open Reporter
open Entrypoint
open ExportInstantiation

module Errors = struct
  (** A registered compiler plugin rejected the module. PLAN_liquid_types.md
      L1 makes this reachable from the hot-swap path as well as the cold
      compile path, so the message names the plugin seam explicitly. *)
  let plugin_rejected msg =
    austral_raise DeclarationError [
      ErrorText.Text "Module rejected by a compiler plugin: ";
      ErrorText.Text msg
    ]
end
open HtmlError

(* Phase 7: CPS JIT Integration *)
let use_cps_jit = ref false
let jit_server_mode = ref false
let emit_cps_path = ref (None: string option)

(* U07: write the CPS artifact and adapter descriptors, then stop. No bridge
   initialization, no JIT compile and no target code: the artifact is the whole
   product of this mode, so an unresolved symbol is a fact about the caller's
   environment, not a lowering failure. CLI: `--emit-cps-only`. *)
let emit_cps_only = ref false
(* U17: bundle every module of one invocation into a single CPS artifact. The
   compiler lowers one module at a time and each lowering would truncate the
   artifact, so the functions are accumulated here and written once, after the
   whole source list has been lowered. CLI: `--emit-cps-bundle`. *)
let emit_cps_bundle = ref false
let bundled_functions : CpsGen.function_def list ref = ref []
let bundled_module_name = ref ""

(* Write the accumulated bundle. Called once per compile invocation, after
   every module has been lowered; a compile that raised never gets here, so a
   failed module cannot leave a partial artifact. *)
let flush_cps_bundle (): unit =
  if !emit_cps_bundle then begin
    match !emit_cps_path with
    | None -> ()
    | Some path ->
      let funcs = !bundled_functions in
      if funcs = [] then
        austral_raise GenericError [
          ErrorText.Text
            "The CPS lowering produced no functions, so a bundled compile-only \
             artifact would be empty. No CPS artifact was written." ];
      let module_name = !bundled_module_name in
      let binary = CpsGen.serialize_functions ~module_name funcs in
      Compiler_cps.write_cps_binary funcs module_name path;
      Printf.eprintf "CPS JIT: Generated %d functions (%d bytes)\n%!"
        (List.length funcs) (String.length binary);
      Printf.eprintf "CPS JIT: Emitted CPS binary to %s\n%!" path
  end
(* U11: the adapter descriptors the CPS lowering requires, in the canonical
   text form `umbrella/src/interface.rs` parses. *)
let emit_adapters_path = ref (None: string option)
(* A failed CPS JIT compile cannot run: the module's calls would be aborted at
   invocation. Raised out of the CPS branch so the catch-all below (which falls
   back to the C backend and is meant for lowering that cannot be attempted at
   all) does not turn it into a warning and a successful exit — a build that
   says "Compilation error" and then exits 0 is the false pass this exists to
   remove. *)
exception Jit_compile_failed of string

(* PLAN_lfi.md L2.1: the CPS admission gate's refusal. It is a distinct
   exception so the JIT path's catch-all (which falls back to the C backend)
   cannot turn a policy rejection into a successful build. *)
exception Lfi_rejected of string

(* Admit or raise. The gate lives in `austral_cps_gen` so the artifact writer
   enforces it too; this wrapper keeps the diagnostics and the exit path in
   one place. *)
let admit_cps ~(module_name: string) (funcs: CpsGen.function_def list): unit =
  match Cps_audit.check ~module_name funcs with
  | Ok _ -> ()
  | Error msg -> raise (Lfi_rejected msg)

(* avm-pkg (PLAN_avm_pkg.md): package-module totality gate + derivation
   JSON export. Both are opt-in per invocation — `--pkg-totality` and
   `--emit-derivations <path>` — so ordinary compilation is untouched. *)
let pkg_totality = ref false
(* PLAN_egison.md E6: opt-in worker/wrapper specialization of the generated
   rule modules' field accessors. Off by default; `--egison-specialize`. *)
let egison_specialize = ref false
let emit_derivations_path = ref (None: string option)
(* memsafe (docs/memsafe.md §3): `--emit-linearity-ledger <path>` turns on the
   linearity ledger and writes it as JSON. Off by default; when off the
   checker's hooks are no-ops and no ledger state is allocated. *)
let emit_linearity_ledger_path = ref (None: string option)
(* D18: `--liquid-required` makes the module manifest's required posture a
   compiler input instead of an environment variable the caller may forget.
   The ref is owned by `Compiler_plugin` so the liquid library can read it
   without a dependency cycle on this module. *)
let liquid_required = Compiler_plugin.liquid_required
let jit_functions : (string, int64) Hashtbl.t = Hashtbl.create 16

(* The binary most recently swapped into the JIT (set only on a successful
   swap). If a later swap produces byte-identical bytes, the JIT already
   holds exactly those functions and the whole Rust-side rebuild is skipped.
   Serialization is deterministic (ordered list, no map iteration), so byte
   equality is a sound no-change test; if it ever were not, the fast path
   simply would not fire — never incorrect, only slower. *)
let last_swapped_binary : string option ref = ref None

let append_import_to_interface (ci: concrete_module_interface) (import: concrete_import_list): concrete_module_interface =
  let (ConcreteModuleInterface (mn, docstring, imports, decls)) = ci in
  if equal_module_name mn pervasive_module_name then
    ci
  else
    ConcreteModuleInterface (mn, docstring, import :: imports, decls)

let append_import_to_body (cb: concrete_module_body) (import: concrete_import_list): concrete_module_body =
  let (ConcreteModuleBody (mn, kind, docstring, imports, decls, pragmas)) = cb in
  if equal_module_name mn pervasive_module_name then
    cb
  else
    ConcreteModuleBody (mn, kind, docstring, import :: imports, decls, pragmas)

type compiler = Compiler of env * string

(******************************************************************************)
(* SAFESTOS: Typed Eval Interface for Runtime Compilation                    *)
(******************************************************************************)

(* Parse a single expression or declaration into C source code *)
let _parse_and_compile_c (_source: string) : string option =
  None

(* Compile a module with @cell attribute *)
let _compile_cell_module (_source: string) : (string * string) option =
  None

(** Extract the env from the compiler. *)
let cenv (Compiler (m, _)): env = m

let compiler_code (Compiler (_, c)): string = c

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

let parse_and_combine (env: env) (source: module_source): (env * module_name * Combined.combined_module * file_id option * file_id * Common.pragma list) =
  match source with
  | TwoFileModuleSource { int_filename; int_code; body_filename; body_code } ->
     let (env, int_file_id) = add_file env { path = int_filename; contents = int_code } in
     let (env, body_file_id) = add_file env { path = body_filename; contents = body_code } in
     let ci: concrete_module_interface = parse_module_int int_code int_filename in
     let name: module_name = mod_int_name ci in
     adorn_error_with_module_name name
       (fun _ ->
         let cb: concrete_module_body = parse_module_body body_code body_filename in
         let ci: concrete_module_interface = append_import_to_interface ci pervasive_imports
         and cb: concrete_module_body = append_import_to_body cb pervasive_imports in
         let (ConcreteModuleBody (_, _, _, _, defs, pragmas)) = cb in
         let _ = defs in
         let combined: Combined.combined_module = combine env ci cb in
         (env, name, combined, Some int_file_id, body_file_id, pragmas))
  | BodyModuleSource { body_filename; body_code } ->
     let (env, body_file_id) = add_file env { path = body_filename; contents = body_code } in
     let cb: concrete_module_body = parse_module_body body_code body_filename in
     let name: module_name = mod_body_name cb in
     adorn_error_with_module_name name
       (fun _ ->
         let cb: concrete_module_body = append_import_to_body cb pervasive_imports in
         let (ConcreteModuleBody (_, _, _, _, defs, pragmas)) = cb in
         let _ = defs in
         let combined: Combined.combined_module = body_as_combined env cb in
         (env, name, combined, None, body_file_id, pragmas))

(** A module that passed the ordinary frontend: its environment, name, typed
    AST and monomorphic AST. Backends that need the checked program (the GPU
    target) consume this instead of re-running the stages or reaching into the
    C/CPS pipelines. The C, CPS and hot-swap paths keep using the same stages
    through {!prepare_module}, so the checks are shared rather than copied. *)
type prepared_module = {
  prepared_env: env;
  prepared_name: module_name;
  prepared_typed: typed_module;
  prepared_mono: mono_module;
  (* The module-level pragmas the body declared (UL1's lane among them). They
     are kept here because no later stage has a slot for them: the monomorphic
     AST is decls only, and a module-level declaration is true of the module,
     not of a definition inside it. *)
  prepared_pragmas: Common.pragma list;
}

(** Run the parse/combine, return check, desugaring, extraction, typing,
    plugin, linearity and body-extraction stages once and return the checked
    module. [after_typing] runs between linearity checking and body extraction
    for opt-in passes (`--pkg-totality`, derivations). It does not compile or
    execute anything. *)
let prepare_module ?(after_typing = fun (_: typed_module) -> ())
    (env: env) (source: module_source)
    : env * prepared_module =
  let (env, name, combined, int_file_id, body_file_id, pragmas) =
    parse_and_combine env source in
  adorn_error_with_module_name name
    (fun _ ->
      let _ = check_ends_in_return combined in
      let combined: SmallCombined.combined_module = DesugaringPass.desugar combined in
      let (env, linked): (env * linked_module) = extract env combined int_file_id body_file_id in
      let typed: typed_module = augment_module env linked in
      (* UL1: the module's own pragmas reach the typed passes. The profile
         declaration (`pragma Liquid_Profile(Ultrafinitist)`) is a statement
         about the module, and the typed AST carries per-declaration pragmas
         only, so the liquid pass would otherwise see no profile at all. *)
      Compiler_plugin.set_module_pragmas pragmas;
      (* S36 WhyML plugin seam: every registered compiler pass runs on the
         typed module after typing and before codegen. A VerdictReject
         aborts compilation — the machine-verified authorization gate
         (Why3-extracted) refuses modules whose uk_* imports are not
         granted. *)
      (match Compiler_plugin.run_on_typed typed with
       | Compiler_plugin.VerdictReject msg ->
          (* `austral_raise` never returns — it raises the Austral_error. *)
          austral_raise TypeError [ErrorText.Text msg]
       | Compiler_plugin.VerdictOk -> ());
      (* memsafe: a ledger is per module, so the checker starts from an
         empty one and the export replaces this module's entry. *)
      (match !emit_linearity_ledger_path with
       | Some _ -> LinearityLedger.clear (); LinearityLedger.set_enabled true
       | None -> ());
      let _ = check_module_linearity typed in
      let typed: typed_module =
        if !egison_specialize then EgisonSpecialize.run env typed else typed
      in
      (match !emit_linearity_ledger_path with
       | Some path ->
          LinearityLedger.write_json ~path ~name:(mod_name_string name);
          LinearityLedger.set_enabled false
       | None -> ());
      after_typing typed;
      let env: env = extract_bodies env typed in
      let (env, mono): (env * mono_module) = monomorphize env typed in
      (env, { prepared_env = env;
              prepared_name = name;
              prepared_typed = typed;
              prepared_mono = mono;
              prepared_pragmas = pragmas }))

(* UL4b: a module is emitted only with a hardware certificate.

   `HardwareBoundsGate` builds the placement plan from the monomorphic AST (the
   only stage that knows what the lowering places) and the Rust pass gates it
   against the declared SKU, returning a DIMACS/LRAT certificate. A refusal is
   not a warning: there is no source and no certificate, so the build stops
   here. `AUSTRAL_HW_MACHINE`/`AUSTRAL_HW_HOST` select the profiles (a JSON path
   or the JSON itself); `AUSTRAL_HW_CERT_DIR` is where the pair is written.

   The lane is the module's own: `pragma Liquid_Profile(<lane>)` says where its
   lowering runs (`AUSTRAL_HW_LANE` is the fallback for an unannotated tree). *)
let gate_hardware_bounds (prepared: prepared_module) : unit =
  match
    HardwareBoundsGate.gate ~pragmas:prepared.prepared_pragmas
      prepared.prepared_mono
  with
  | None ->
    let reason =
      match CamlCompiler_rust_bridge.last_jit_error () with
      | Some message -> message
      | None -> "the Rust bridge is unavailable"
    in
    austral_raise GenericError [
      ErrorText.Text "The hardware build gate did not answer, so this module has no \
                      UL4b certificate: ";
      ErrorText.Text reason;
      ErrorText.Break;
      ErrorText.Text "No module was emitted. A build is admitted only with a \
                      certificate; a tree without the bridge cannot produce one." ]
  | Some verdict when verdict.HardwareBoundsGate.v_admitted ->
    (* EX2b: a contract-free module still gets a hardware-gate ledger; a
       contracted module already wrote its Liquid ledger and this is a no-op. *)
    let profile_fields = function
      | None -> None
      | Some (p: HardwareBoundsGate.profile_evidence) ->
          Some (p.pe_name, p.pe_sha256, p.pe_provenance)
    in
    LiquidWhy3.write_hardware_ledger
      ?machine_profile:(profile_fields verdict.HardwareBoundsGate.v_machine_profile)
      ?host_profile:(profile_fields verdict.HardwareBoundsGate.v_host_profile)
      ~module_name:verdict.HardwareBoundsGate.v_module
      ~goals:verdict.HardwareBoundsGate.v_goals
      ~lane:verdict.HardwareBoundsGate.v_lane
      ~sha256:verdict.HardwareBoundsGate.v_sha256 ();
    if verdict.HardwareBoundsGate.v_goals > 0 then begin
      let certificate =
        match verdict.HardwareBoundsGate.v_sha256 with
        | Some sha -> Printf.sprintf "sha256 %s" sha
        | None -> "no certificate (the module places nothing)"
      in
      let artifacts =
        match verdict.HardwareBoundsGate.v_lrat with
        | Some path -> Printf.sprintf ", LRAT %s" path
        | None -> ""
      in
      (* The pair is checked here, not by the writer: this process re-derives
         the refutation from the two files it just wrote. *)
      let rechecked =
        match verdict.HardwareBoundsGate.v_lrat_checked with
        | Some checked -> ", " ^ LratBvCheck.describe checked
        | None -> ""
      in
      Printf.eprintf "HW GATE: %s admitted in the %s lane (%d goal(s), %s%s%s)\n%!"
        verdict.HardwareBoundsGate.v_module
        verdict.HardwareBoundsGate.v_lane
        verdict.HardwareBoundsGate.v_goals certificate artifacts rechecked
    end
  | Some verdict ->
    austral_raise GenericError [
      ErrorText.Text "The hardware build gate refused this module, so no source and \
                      no certificate exist for it: ";
      ErrorText.Text (HardwareBoundsGate.describe verdict);
      ErrorText.Break;
      ErrorText.Text "The declared SKU does not meet the bound this lowering \
                      claims; nothing is emitted and nothing is certified." ]

let rec compile_mod (c: compiler) (source: module_source): compiler =
  with_frame "Compile module"
    (fun _ ->
      let env: env = cenv c in
      (* avm-pkg spec task 2.1: when compiling package modules, run
         the totality pass (rejects unbounded constructs — see
         lib/Totality.ml) and export the module's derivations to the
         plan JSON `avm-pkg` consumes (see lib/DerivAst.ml). *)
      let after_typing (typed: typed_module) =
        if !pkg_totality then
          Totality.check_module typed;
        (match !emit_derivations_path with
         | Some path ->
            DerivAst.write_json path
              (DerivAst.module_derivations ~totality:!pkg_totality typed)
         | None -> ())
      in
      let (env, prepared) = prepare_module ~after_typing env source in
      let mono: mono_module = prepared.prepared_mono in
      (fun () ->
          (* E7.1 / EX4: a declared rewrite is admitted only when the registry
             holds the rule and a proof edge. This runs before the hardware
             gate: a goal the build may not simplify is refused before this
             process spends time certifying a lowering it will not use. *)
          CertifiedRewrite.check prepared.prepared_pragmas;
          (* UL4b: no certificate, no emission. *)
          gate_hardware_bounds prepared;
          (* Phase 7: CPS JIT Integration Path *)
          if !use_cps_jit then begin
            if !emit_cps_only then begin
              (* Fail closed: this branch never falls back to the C backend. An
                 unsupported lowering or an empty function list must leave no
                 artifact, because a caller of this mode has no other output to
                 run. *)
              (try
                 let (funcs, module_name) = Compiler_cps.compile_module_cps mono in
                 (match !emit_adapters_path with
                  | Some path ->
                     (match Compiler_cps.write_adapter_descriptors path with
                      | Ok () ->
                         Printf.eprintf "CPS JIT: Emitted adapter descriptors to %s\n%!" path
                      | Error msg ->
                         austral_raise GenericError [
                           ErrorText.Text "The compile-only artifact's adapter \
                                           descriptors could not be written: ";
                           ErrorText.Text msg;
                           ErrorText.Break;
                           ErrorText.Text "No CPS artifact was written." ])
                  | None -> ());
                 if funcs = [] then
                   austral_raise GenericError [
                     ErrorText.Text "The CPS lowering produced no functions for this \
                                     module, so a compile-only artifact would be \
                                     empty. No CPS artifact was written." ];
                 let path =
                   match !emit_cps_path with
                   | Some p -> p
                   | None ->
                      austral_raise GenericError [
                        ErrorText.Text "--emit-cps-only requires --emit-cps=<path>." ]
                 in
                 (if Sys.getenv_opt "CPS_DEBUG" <> None then
                    Compiler_cps.debug_print_cps_functions funcs);
                 if !emit_cps_bundle then begin
                   (* The artifact is written once, after every module has been
                      lowered: a per-module write would truncate the previous
                      module's functions. *)
                   bundled_functions := !bundled_functions @ funcs;
                   bundled_module_name := module_name;
                   Printf.eprintf "CPS JIT: module %s\n%!" module_name
                 end else begin
                   let binary = CpsGen.serialize_functions ~module_name funcs in
                   Compiler_cps.write_cps_binary funcs module_name path;
                   Printf.eprintf "CPS JIT: module %s\n%!" module_name;
                   Printf.eprintf "CPS JIT: Generated %d functions (%d bytes)\n%!"
                     (List.length funcs) (String.length binary)
                 end;
                 (* U07: the structured typed-export list. The CPS binary has
                    parameter names but no parameter types; the monomorphic
                    module still does, and these are the wire types the binary
                    actually encodes. *)
                 List.iter (fun (name, params, ret) ->
                   Printf.eprintf "CPS JIT: export\t%s\t%s\t%s\n%!"
                     name (String.concat "," params) ret)
                   (Compiler_cps.typed_exports mono);
                 if not !emit_cps_bundle then
                   Printf.eprintf "CPS JIT: Emitted CPS binary to %s\n%!" path;
                 Compiler (env, compiler_code c)
               with
               | Austral_error _ as exn -> raise exn
               | exn ->
                  austral_raise GenericError [
                    ErrorText.Text "The CPS lowering failed in compile-only mode, so \
                                    no runnable artifact exists: ";
                    ErrorText.Text (Printexc.to_string exn);
                    ErrorText.Break;
                    ErrorText.Text "No CPS artifact was written and the C backend \
                                    was not used as a fallback." ])
            end else begin
            try
              let (funcs, module_name) = Compiler_cps.compile_module_cps mono in
              (match !emit_adapters_path with
               | Some path ->
                  (match Compiler_cps.write_adapter_descriptors path with
                   | Ok () ->
                      Printf.eprintf "CPS JIT: Emitted adapter descriptors to %s\n%!" path
                   | Error msg ->
                      Printf.eprintf "CPS JIT: adapter descriptor error: %s\n%!" msg;
                      exit 1)
               | None -> ());
              (if Sys.getenv_opt "CPS_DEBUG" <> None then
                 Compiler_cps.debug_print_cps_functions funcs);
              if List.length funcs > 0 then begin
                admit_cps ~module_name funcs;
                let binary = CpsGen.serialize_functions ~module_name funcs in
                (match !emit_cps_path with
                 | Some path ->
                    Compiler_cps.write_cps_binary funcs module_name path;
                    Printf.eprintf "CPS JIT: Emitted CPS binary to %s\n%!" path
                 | None -> ());
                Printf.eprintf "CPS JIT: Generated %d functions (%d bytes)\n%!"
                  (List.length funcs) (String.length binary);

                (* Ensure bridge is initialized *)
                if not (CamlCompiler_rust_bridge.initialize ()) then
                  Printf.eprintf "CPS JIT: Warning — Rust bridge failed to initialize\n%!";

                (* Compile binary — always compiles all functions into JIT module *)
                let (_fn_ptr, jit_err) = CamlCompiler_rust_bridge.compile_binary binary in
                (match jit_err with
                 | Some msg ->
                    Printf.eprintf "CPS JIT: Compilation error: %s\n%!" msg;
                    (* `CPS_JIT_ADVISORY=1` marks a caller that wants the CPS
                       artifact and compiles it itself, loading whatever the
                       front-end's process cannot see yet (the umbrella builds
                       the adapter wrappers *after* this run and compiles the
                       emitted CPS against them). Every other caller gets a
                       hard error: a module whose JIT compile failed cannot
                       run, and printing "Compilation error" while exiting 0
                       is exactly the false pass this refuses. *)
                    if Sys.getenv_opt "CPS_JIT_ADVISORY" = None then
                      raise (Jit_compile_failed msg)
                 | None -> ());

                (* Save all compiled function pointers for re-lookup *)
                let names = CamlCompiler_rust_bridge.list_function_names () in
                List.iter (fun name ->
                  let ptr = CamlCompiler_rust_bridge.lookup_function name in
                  if ptr <> Int64.zero then
                    Hashtbl.replace jit_functions name ptr
                ) names;
                Printf.eprintf "CPS JIT: %d functions compiled\n%!" (Hashtbl.length jit_functions);

                (* Always also emit C backend output for linking *)
                let unit: c_unit = gen_module env mono in
                let unit_code: string = render_unit unit in
                let code: string = (compiler_code c) ^ "\n" ^ unit_code in
                Compiler (env, code)
              end else begin
                Printf.eprintf "CPS JIT: No compilable functions — using C backend\n%!";
                let unit: c_unit = gen_module env mono in
                let unit_code: string = render_unit unit in
                let code: string = (compiler_code c) ^ "\n" ^ unit_code in
                Compiler (env, code)
              end
            with
            | Jit_compile_failed msg ->
               austral_raise GenericError [
                 ErrorText.Text "The CPS JIT could not compile this module, so none \
                                 of its functions can run: ";
                 ErrorText.Text msg;
                 ErrorText.Break;
                 ErrorText.Text "No C output was written for this module. An \
                                 unresolved symbol means it is not in the JIT's \
                                 symbol table: an `rs_*` import needs the generated \
                                 adapter wrapper loaded first, a `uk_*`/`uz_*` call \
                                 needs the kernel registered in the bridge build, \
                                 `au_*` names are the bridge's own primitives, and \
                                 an `__sandbox_*` intrinsic needs an arena installed \
                                 before compilation (`set_sandbox_region` or \
                                 `AVM_SANDBOX_BASE`+`AVM_SANDBOX_LIMIT`)."
               ]
            | Lfi_rejected msg ->
              (* A policy refusal is not a lowering failure: no C fallback,
                 because the C backend is not subject to the CPS gate. *)
              austral_raise GenericError [
                ErrorText.Text "The CPS admission gate refused this module, so \
                                it was not compiled: ";
                ErrorText.Text msg;
                ErrorText.Break;
                ErrorText.Text "Nothing from this module may run until the \
                                deployment admits the call, or the module stops \
                                making it."
              ]
            | exn ->
              Printf.eprintf "CPS JIT: Unhandled exception (%s) — falling back to C\n%!"
                (Printexc.to_string exn);
              let unit: c_unit = gen_module env mono in
              let unit_code: string = render_unit unit in
              let code: string = (compiler_code c) ^ "\n" ^ unit_code in
              Compiler (env, code)
            end

          end
          else begin
            (* Original C codegen path *)
            let unit: c_unit = gen_module env mono in
            let unit_code: string = render_unit unit in
            let code: string = (compiler_code c) ^ "\n" ^ unit_code in
            Compiler (env, code)
          end) ())

let rec compile_multiple c modules =
  match modules with
  | m::rest -> compile_multiple (compile_mod c m) rest
  | [] -> c

(* Hot-swap: recompile all module sources via the CPS-JIT path and replace
   the running JIT module. The C codegen output is discarded — only the
   JIT function table is updated. Returns true on success. *)
let rec cps_jit_swap_modules (mods: module_source list): bool =
  if not !use_cps_jit then begin
    Printf.eprintf "CPS JIT: swap requires --use-cps-jit\n%!";
    false
  end else
  try
    (* Build env starting from empty_env with Pervasive + Memory modules *)
    let env = ref empty_env in
    let code = ref prelude_c in
    let compile_mod_to_env (source: module_source) =
      let (new_env, _name, combined, int_file_id, body_file_id, _pragmas) =
        parse_and_combine !env source in
      env := new_env;
      let _ = check_ends_in_return combined in
      let combined = DesugaringPass.desugar combined in
      let (new_env, linked) = extract !env combined int_file_id body_file_id in
      env := new_env;
      let typed = augment_module !env linked in
      (* S36 WhyML plugin seam (same gate as compile_mod). *)
      (match Compiler_plugin.run_on_typed typed with
       | Compiler_plugin.VerdictReject msg ->
          austral_raise TypeError [ErrorText.Text msg]
       | Compiler_plugin.VerdictOk -> ());
      let _ = check_module_linearity typed in
      let new_env = extract_bodies !env typed in
      env := new_env;
      let (new_env, mono) = monomorphize !env typed in
      env := new_env;
      let unit: c_unit = gen_module !env mono in
      let unit_code = render_unit unit in
      code := !code ^ "\n" ^ unit_code
    in
    let make_source is bs = TwoFileModuleSource { int_filename = ""; int_code = is; body_filename = ""; body_code = bs } in
    compile_mod_to_env (make_source pervasive_interface_source pervasive_body_source);
    compile_mod_to_env (make_source memory_interface_source memory_body_source);
    let all_funcs = ref [] in
    let swap_module_name = ref "" in
    List.iter (fun source ->
      let (new_env, _name, combined, int_file_id, body_file_id, _pragmas) =
        parse_and_combine !env source in
      env := new_env;
      let _ = check_ends_in_return combined in
      let combined = DesugaringPass.desugar combined in
      let (new_env, linked) = extract !env combined int_file_id body_file_id in
      env := new_env;
      let typed = augment_module !env linked in
      (* S36 plugin seam: the hot-swap path must re-verify every registered
         pass, exactly as `compile_mod` and `compile_mod_to_env` do. A swapped
         module reaches the JIT without passing through those two, so skipping
         the gate here would let a module rejected on a cold compile be
         accepted on a hot swap. *)
      (match Compiler_plugin.run_on_typed typed with
       | Compiler_plugin.VerdictReject msg ->
          Errors.plugin_rejected msg
       | Compiler_plugin.VerdictOk -> ());
      let _ = check_module_linearity typed in
      let new_env = extract_bodies !env typed in
      env := new_env;
      let (new_env, mono) = monomorphize !env typed in
      env := new_env;
      let (funcs, module_name) = Compiler_cps.compile_module_cps mono in
      swap_module_name := module_name;
      all_funcs := !all_funcs @ funcs
    ) mods;
    if List.length !all_funcs > 0 then begin
      admit_cps ~module_name:!swap_module_name !all_funcs;
      let binary = CpsGen.serialize_functions ~module_name:!swap_module_name !all_funcs in
      if Some binary = !last_swapped_binary then begin
        (* Identical function set: the JIT already holds these exact bytes
           and the function table has not changed — nothing to do. Reporting
           it keeps the "swap" round trip honest without a wasted rebuild. *)
        Printf.eprintf "CPS JIT: Swap no-change (%d functions, %d bytes — \
                        already in the JIT)\n%!"
          (List.length !all_funcs) (String.length binary);
        true
      end else begin
        Printf.eprintf "CPS JIT: Swap compiled %d functions (%d bytes)\n%!"
          (List.length !all_funcs) (String.length binary);

        let (_fn_ptr, jit_err) = CamlCompiler_rust_bridge.swap_binary binary in
        (match jit_err with
         | Some msg -> Printf.eprintf "CPS JIT: Swap error: %s\n%!" msg; false
         | None ->
             last_swapped_binary := Some binary;
             (* Update jit_functions hashtable *)
             Hashtbl.clear jit_functions;
             let names = CamlCompiler_rust_bridge.list_function_names () in
             List.iter (fun name ->
               let ptr = CamlCompiler_rust_bridge.lookup_function name in
               if ptr <> Int64.zero then
                 Hashtbl.replace jit_functions name ptr
             ) names;
             Printf.eprintf "CPS JIT: Swap complete — %d functions ready\n%!"
               (Hashtbl.length jit_functions);
             true)
      end
    end else begin
      Printf.eprintf "CPS JIT: No CPS functions to swap\n%!";
      false
    end
  with exn ->
    Printf.eprintf "CPS JIT: Swap failed: %s\n%!"
      (match exn with
       | Austral_error error -> render_error_to_plain error
       | _ -> Printexc.to_string exn);
    false

let compile_entrypoint c mn i =
  let qi = make_qident (mn, i, i) in
  let (Compiler (m, code)) = c in
  let entry_code: string = entrypoint_code m qi in
  Compiler (m, code ^ "\n" ^ entry_code)

let fake_mod_source (is: string) (bs: string): module_source =
  TwoFileModuleSource { int_filename = ""; int_code = is; body_filename = ""; body_code = bs }

let dump_and_die _: 'a =
  print_endline "Compiler call tree printed to calltree.html";
  Reporter.dump ();
  exit (-1)

let post_compile (compiler: compiler): compiler =
  let env: env = cenv compiler in
  let (env, decls): env * mdecl list = monomorphize_wrappers env in
  let unit: c_unit = gen_module env (MonoModule (make_mod_name "Austral.Wrappers", decls)) in
  let unit_code: string = render_unit unit in
  let wrappers: c_unit = CUnit ("Wrappers", all_wrappers env) in
  let wrapper_code: string = render_unit wrappers in
  let code: string = (compiler_code compiler) ^ "\n" ^ unit_code ^ "\n" ^ wrapper_code in
  Compiler (env, code)

let empty_compiler: compiler =
  with_frame "Compile built-in modules"
    (fun _ ->
      (* S36: install the WhyML-derived compiler passes (idempotent). *)
      Why3_plugin.install ();
      (* We have to compile the Austral.Pervasive module, followed by
         Austral.Memory, since the latter uses declarations from the former. *)
      let env: env = empty_env in
      (* Start with the C prelude. *)
      let c = Compiler (env, prelude_c) in
      let c =
        (* Handle errors during the compilation of the Austral,Pervasive
           module. Otherwise, a typo in the source code of this module will cause a
           fatal error due to an exception stack overflow (unsure why this
           happens). *)
        try
          compile_mod c (fake_mod_source pervasive_interface_source pervasive_body_source)
        with Austral_error error ->
          Printf.eprintf "%s" (render_error_to_plain error);
          html_error_dump error;
          dump_and_die ()
      in
      let c =
        try
          compile_mod c (fake_mod_source memory_interface_source memory_body_source)
        with Austral_error error ->
          Printf.eprintf "%s" (render_error_to_plain error);
          html_error_dump error;
          dump_and_die ()
      in
      c)
