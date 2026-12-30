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
(* EX8d: the per-module function counts of a bundle, for a caller that wants
   to cache each module's CodeObj separately. Written only when the caller
   names a manifest path in AUSTRAL_CPS_BUNDLE_MANIFEST. *)
let bundled_manifest : (string * int) list ref = ref []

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
      (match Sys.getenv_opt "AUSTRAL_CPS_BUNDLE_MANIFEST" with
       | Some manifest_path when String.trim manifest_path <> "" ->
           let oc = open_out_bin manifest_path in
           (try
              Printf.fprintf oc "austral.cps-bundle-manifest/1\n%d\n"
                (List.length !bundled_manifest);
              List.iter
                (fun (name, count) -> Printf.fprintf oc "%s\t%d\n" name count)
                !bundled_manifest;
              close_out oc
            with exn ->
              (try close_out oc with _ -> ());
              raise exn)
       | _ -> ());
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

(* EX8b: facet-split module cache.
   
   `Interface` is the early cutoff boundary: its digest covers the `.aui`
   source plus the module-level pragmas that export contracts
   (`Liquid_Hw_Requires`, profile declarations), not the private `.aum` body.
   Every other facet is keyed on its own source, the observed upstream
   `Interface` presences (`Absent` / `Present digest`, framed and tagged) and
   the active flag/posture fields. Editing a private body keeps the interface
   digest stable, so downstream modules hit all five dependent facets. *)
let source_texts (source: module_source) =
  match source with
  | TwoFileModuleSource { int_code; body_code; _ } -> (Some int_code, body_code)
  | BodyModuleSource { body_code; _ } -> (None, body_code)

let split_lines text = String.split_on_char '\n' text

let starts_with ~prefix s =
  String.length s >= String.length prefix
  && String.sub s 0 (String.length prefix) = prefix

let token_after_prefix line prefix =
  let rest = String.sub line (String.length prefix)
      (String.length line - String.length prefix) |> String.trim in
  let buf = Buffer.create 32 in
  (try
     String.iter (fun c ->
       if c = ' ' || c = '\t' || c = '\r' || c = ';' || c = '(' then raise Exit
       else Buffer.add_char buf c) rest
   with Exit -> ());
  Buffer.contents buf

let module_name_of_source (source: module_source) : string =
  let (int_opt, body) = source_texts source in
  let from_lines lines =
    List.find_map
      (fun line ->
        let line = String.trim line in
        if starts_with ~prefix:"module body " line then
          Some (token_after_prefix line "module body ")
        else if starts_with ~prefix:"module " line
             && not (starts_with ~prefix:"module body" line)
        then Some (token_after_prefix line "module ")
        else None)
      lines
  in
  match from_lines (split_lines body) with
  | Some name when name <> "" -> name
  | _ ->
      (match int_opt with
       | Some int_code ->
           (match from_lines (split_lines int_code) with
            | Some name -> name
            | None -> "<unknown>")
       | None -> "<unknown>")

let imported_modules_of_source (source: module_source) : string list =
  let (int_opt, body) = source_texts source in
  let collect lines =
    List.filter_map
      (fun line ->
        let line = String.trim line in
        if starts_with ~prefix:"import " line then
          let name = token_after_prefix line "import " in
          if name = "" then None else Some name
        else None)
      lines
  in
  let names =
    (match int_opt with Some t -> collect (split_lines t) | None -> [])
    @ collect (split_lines body)
  in
  List.sort_uniq String.compare names

let contains_substring needle hay =
  let n = String.length needle and h = String.length hay in
  let rec loop i =
    if i + n > h then false
    else if String.sub hay i n = needle then true
    else loop (i + 1)
  in
  loop 0

let exported_contract_lines (source: module_source) : string list =
  let (int_opt, body) = source_texts source in
  let body_lines = split_lines body in
  let keep line =
    let t = String.trim line in
    starts_with ~prefix:"pragma " t
    || contains_substring "Liquid_Hw_Requires" t
  in
  (match int_opt with Some t -> split_lines t | None -> [])
  @ List.filter keep body_lines

let interface_digest_of_source (source: module_source) : string =
  let (int_opt, body) = source_texts source in
  let core =
    match int_opt with
    | Some int_code -> int_code
    | None -> body
  in
  EnvInventory.digest_fields
    [ ("schema", "austral.module-interface/1");
      ("module", module_name_of_source source);
      ("interface", core);
      ("contracts", String.concat "\n" (exported_contract_lines source)) ]

let source_fingerprint (source: module_source) : string =
  match source with
  | TwoFileModuleSource { int_code; body_code; _ } ->
      EnvInventory.digest_fields
        [ ("schema", "austral.module-source/1");
          ("variant", "two-file");
          ("interface", int_code);
          ("body", body_code) ]
  | BodyModuleSource { body_code; _ } ->
      EnvInventory.digest_fields
        [ ("schema", "austral.module-source/1");
          ("variant", "body-only");
          ("body", body_code) ]

let env_value_or_none name =
  match Sys.getenv_opt name with
  | Some v -> EnvInventory.frame_option name (Some v)
  | None -> EnvInventory.frame_option name None

(* Prelude construction is itself cached by the prelude snapshot; it must not
   populate the module facet store, so commands such as `cache prune --dry-run`
   do not mutate the cache before dispatch. *)
let facet_cache_enabled = ref true

let touch_module_facets (source: module_source) : unit =
  if not !facet_cache_enabled then () else
  let name = module_name_of_source source in
  let iface_digest = interface_digest_of_source source in
  IncrementalCache.register_module_interface ~module_name:name ~digest:iface_digest;
  let imports = imported_modules_of_source source in
  let upstream_fields =
    List.map
      (fun m ->
        IncrementalCache.presence_field
          ("upstream:" ^ m)
          (IncrementalCache.module_interface_presence m))
      imports
  in
  let import_presence_digest =
    EnvInventory.digest_fields
      [ ("schema", "austral.upstream/1");
        ("imports", String.concat "," imports);
        ("presence",
         String.concat "|"
           (List.map (fun m -> m ^ "=" ^
             IncrementalCache.presence_digest
               (IncrementalCache.module_interface_presence m)) imports)) ]
  in
  let source_d = source_fingerprint source in
  let flag_fields =
    [ ("liquid_required", string_of_bool !liquid_required);
      ("pkg_totality", string_of_bool !pkg_totality);
      ("egison_specialize", string_of_bool !egison_specialize);
      ("use_cps_jit", string_of_bool !use_cps_jit);
      ("cps_sandbox", string_of_bool !Compiler_cps.sandbox_enabled); ]
  in
  match StageId.key ~extra:[ ("facet", "module"); ("module", name) ] () with
  | Error msg ->
      let key = "stage-unknown:" ^ name in
      List.iter
        (fun facet ->
          IncrementalCache.mark_untracked_read ~facet ~key ~reason:msg)
        IncrementalCache.all_facets
  | Ok stage ->
      let base_fields =
        [ ("schema", "austral.facet/1");
          ("stage", stage);
          ("module", name);
          ("imports", import_presence_digest) ]
        @ upstream_fields @ flag_fields
      in
      let run facet extra compute =
        let fields = ("facet", IncrementalCache.facet_name facet) :: base_fields @ extra in
        let key = EnvInventory.digest_fields fields in
        IncrementalCache.cached_facet ~facet ~key ~compute
      in
      let iface_payload =
        run IncrementalCache.Interface
          [ ("interface", iface_digest) ]
          (fun () -> iface_digest)
      in
      let body_payload =
        run IncrementalCache.BodyCheck
          [ ("source", source_d); ("interface", iface_payload) ]
          (fun () ->
             EnvInventory.digest_fields
               [ ("payload", "bodycheck");
                 ("source", source_d);
                 ("interface", iface_payload) ])
      in
      let liquid_payload =
        run IncrementalCache.Liquid
          [ ("bodycheck", body_payload);
            ("liquid_required", string_of_bool !liquid_required) ]
          (fun () ->
             EnvInventory.digest_fields
               [ ("payload", "liquid");
                 ("bodycheck", body_payload);
                 ("liquid_required", string_of_bool !liquid_required) ])
      in
      let mono_payload =
        run IncrementalCache.Mono
          [ ("bodycheck", body_payload);
            ("egison_specialize", string_of_bool !egison_specialize) ]
          (fun () ->
             EnvInventory.digest_fields
               [ ("payload", "mono");
                 ("bodycheck", body_payload);
                 ("egison_specialize", string_of_bool !egison_specialize) ])
      in
      let hw_payload =
        run IncrementalCache.HwCert
          [ ("mono", mono_payload);
            ("machine", env_value_or_none "AUSTRAL_HW_MACHINE");
            ("host", env_value_or_none "AUSTRAL_HW_HOST");
            ("lane", env_value_or_none "AUSTRAL_HW_LANE") ]
          (fun () ->
             EnvInventory.digest_fields
               [ ("payload", "hwcert");
                 ("mono", mono_payload);
                 ("machine", env_value_or_none "AUSTRAL_HW_MACHINE");
                 ("host", env_value_or_none "AUSTRAL_HW_HOST");
                 ("lane", env_value_or_none "AUSTRAL_HW_LANE") ])
      in
      ignore hw_payload;
      ignore liquid_payload;
      ignore
        (run IncrementalCache.Cps
           [ ("mono", mono_payload);
             ("cps_sandbox", string_of_bool !Compiler_cps.sandbox_enabled);
             ("egison_specialize", string_of_bool !egison_specialize);
             ("use_cps_jit", string_of_bool !use_cps_jit) ]
           (fun () ->
              EnvInventory.digest_fields
                [ ("payload", "cps");
                  ("mono", mono_payload);
                  ("cps_sandbox", string_of_bool !Compiler_cps.sandbox_enabled);
                  ("egison_specialize", string_of_bool !egison_specialize);
                  ("use_cps_jit", string_of_bool !use_cps_jit) ]))

let module_cache_stats () = IncrementalCache.stats_string ()

(* EX8d: per-module CodeObj reuse. The key binds the lowered CPS product to
   the compiler stage, the Cranelift bridge image, the target triple, the LFI
   codegen flags and the module's own observed inputs. A hit only skips the
   lowering (`Compiler_cps.compile_module_cps`); the caller still runs
   `Admission.admit` (HW certificate + LRAT) and `admit_cps` (`Cps_audit`),
   and the Rust JIT/loader still runs trust, signature, lfi-verify, BTI and
   Cedar checks before execution. *)
let rec ancestor_dirs dir remaining =
  if remaining <= 0 then []
  else
    let parent = Filename.dirname dir in
    dir :: (if parent = dir then [] else ancestor_dirs parent (remaining - 1))

let bridge_image_digest () : (string, string) result =
  let cwd = try Sys.getcwd () with Sys_error _ -> "." in
  let exe_dir = Filename.dirname Sys.executable_name in
  let roots =
    (ancestor_dirs cwd 12) @ (ancestor_dirs exe_dir 12)
  in
  let candidates =
    List.concat_map
      (fun dir ->
        [ Filename.concat dir "libaustral_cranelift_bridge.so";
          Filename.concat dir "safestos/cranelift/target/release/libaustral_cranelift_bridge.so" ])
      roots
  in
  let candidates =
    List.sort_uniq String.compare candidates
  in
  match List.find_opt Sys.file_exists candidates with
  | None -> Error "StageUnknown: Cranelift bridge image not found"
  | Some path ->
      (try
         let ic = open_in_bin path in
         let n = in_channel_length ic in
         let bytes = really_input_string ic n in
         close_in ic;
         if n <= 0 then Error ("StageUnknown: Cranelift bridge image is empty: " ^ path)
         else Ok (StageId.digest_bytes bytes)
       with Sys_error msg ->
         Error ("StageUnknown: cannot read Cranelift bridge image: " ^ msg))

let target_triple () =
  match Sys.getenv_opt "AVM_TARGET_TRIPLE" with
  | Some t when String.trim t <> "" -> String.trim t
  | _ -> Printf.sprintf "%s-word%d" Sys.os_type Sys.word_size

let codeobj_key (source: module_source) : (string, string) result =
  match StageId.key ~extra:[ ("facet", "codeobj") ] () with
  | Error _ as e -> e
  | Ok stage ->
      (match bridge_image_digest () with
       | Error _ as e -> e
       | Ok bridge ->
           let imports = imported_modules_of_source source in
           let presence =
             String.concat "|"
               (List.map
                  (fun m -> m ^ "=" ^
                    IncrementalCache.presence_digest
                      (IncrementalCache.module_interface_presence m))
                  imports)
           in
           Ok
             (EnvInventory.digest_fields
                [ ("schema", "austral.codeobj/1");
                  ("stage", stage);
                  ("cranelift_stage", bridge);
                  ("target_triple", target_triple ());
                  ("module", module_name_of_source source);
                  ("source", source_fingerprint source);
                  ("interface", interface_digest_of_source source);
                  ("upstream", presence);
                  ("bti", env_value_or_none "AVM_LFI_BTI");
                  ("pinned_reg", env_value_or_none "AVM_LFI_PINNED_REG");
                  ("cps_sandbox", string_of_bool !Compiler_cps.sandbox_enabled);
                  ("egison_specialize", string_of_bool !egison_specialize) ]))

let lower_cps_cached ~(source: module_source) ~(admitted: AdmittedModule.t)
    ~(mono: mono_module) : (CpsGen.function_def list * string) =
  let direct () =
    let (funcs, module_name) =
      Compiler_cps.compile_module_cps ~admitted mono in
    admit_cps ~module_name funcs;
    (funcs, module_name)
  in
  match codeobj_key source with
  | Error msg ->
      IncrementalCache.mark_untracked_read ~facet:IncrementalCache.CodeObj
        ~key:("stage-unknown:" ^ module_name_of_source source) ~reason:msg;
      direct ()
  | Ok key ->
      let payload =
        IncrementalCache.cached_facet ~facet:IncrementalCache.CodeObj ~key
          ~compute:(fun () ->
             let (funcs, module_name) =
               Compiler_cps.compile_module_cps ~admitted mono in
             Marshal.to_string (module_name, funcs) [ Marshal.No_sharing ])
      in
      let (module_name, funcs) =
        try Marshal.from_string payload 0
        with _ ->
          let (funcs, module_name) =
            Compiler_cps.compile_module_cps ~admitted mono in
          (module_name, funcs)
      in
      (* Admission invariant: a CodeObj cache hit never skips the CPS audit. *)
      admit_cps ~module_name funcs;
      (funcs, module_name)

(* UL4b: a module is emitted only with a hardware certificate.

   `HardwareBoundsGate` builds the placement plan from the monomorphic AST (the
   only stage that knows what the lowering places) and the Rust pass gates it
   against the declared SKU, returning a DIMACS/LRAT certificate. A refusal is
   not a warning: there is no source and no certificate, so the build stops
   here. `AUSTRAL_HW_MACHINE`/`AUSTRAL_HW_HOST` select the profiles (a JSON path
   or the JSON itself); `AUSTRAL_HW_CERT_DIR` is where the pair is written.

   The lane is the module's own: `pragma Liquid_Profile(<lane>)` says where its
   lowering runs (`AUSTRAL_HW_LANE` is the fallback for an unannotated tree). *)
(* EX7b: the gate wrapper now returns the admission seal. `Admission.admit`
   runs `CertifiedRewrite.check` and `HardwareBoundsGate.gate` (and the
   in-process LRAT re-check) and mints the abstract `AdmittedModule.t` that
   `Compiler_cps.compile_module_cps` requires. *)
let gate_hardware_bounds (prepared: prepared_module) : AdmittedModule.t =
  Admission.admit
    ~name:(mod_name_string prepared.prepared_name)
    ~pragmas:prepared.prepared_pragmas
    ~mono:prepared.prepared_mono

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
      touch_module_facets source;
      let mono: mono_module = prepared.prepared_mono in
      (fun () ->
          (* E7.1 / EX4 and UL4b: a declared rewrite and the hardware
             certificate are both checked by `Admission.admit`, which mints
             the `AdmittedModule.t` the lowering below requires (EX7b). *)
          let admitted = gate_hardware_bounds prepared in
          (* Phase 7: CPS JIT Integration Path *)
          if !use_cps_jit then begin
            if !emit_cps_only then begin
              (* Fail closed: this branch never falls back to the C backend. An
                 unsupported lowering or an empty function list must leave no
                 artifact, because a caller of this mode has no other output to
                 run. *)
              (try
                 let (funcs, module_name) =
                   match !emit_adapters_path with
                   | None -> lower_cps_cached ~source ~admitted ~mono
                   | Some _ ->
                       let (funcs, module_name) =
                         Compiler_cps.compile_module_cps ~admitted mono in
                       admit_cps ~module_name funcs;
                       (funcs, module_name)
                 in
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
                   bundled_manifest :=
                     !bundled_manifest @ [ (module_name, List.length funcs) ];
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
              let (funcs, module_name) =
                match !emit_adapters_path with
                | None -> lower_cps_cached ~source ~admitted ~mono
                | Some _ ->
                    let (funcs, module_name) =
                      Compiler_cps.compile_module_cps ~admitted mono in
                    admit_cps ~module_name funcs;
                    (funcs, module_name)
              in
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
  (* Pre-register every module's interface digest (early cutoff boundary) so a
     caller's key observes `Present digest` even for a module listed later in
     the invocation, and across warm-process runs. *)
  List.iter
    (fun source ->
      IncrementalCache.register_module_interface
        ~module_name:(module_name_of_source source)
        ~digest:(interface_digest_of_source source))
    modules;
  match modules with
  | m::rest -> compile_multiple (compile_mod c m) rest
  | [] -> c

(* Hot-swap: recompile all module sources via the CPS-JIT path and replace
   the running JIT module. The C codegen output is discarded — only the
   JIT function table is updated. Returns true on success. *)
(* Forward hook for the EX8a prelude snapshot (defined below, after the
   compiler pipeline). The hook lets the hot-swap path reuse the cached
   prelude without creating a definition-order cycle. *)
let prelude_snapshot_hook : (use_store:bool -> unit -> compiler option) ref =
  ref (fun ~use_store:_ () -> None)

(* EX8d: warm per-module Env/Interface/Cps state across --jit-server
   hot-swaps. A prefix key binds the stage, the accumulated module inputs and
   the module's own source, interface and import presences. A hit skips the
   parse/typecheck/mono/lowering chain and reuses the checked env state, the
   lowered CPS functions and the module name. The bridge still audits and
   swaps the whole function table, so no admission gate is skipped. *)
let swap_warm_prefix : (string, env * CpsGen.function_def list * string) Hashtbl.t =
  Hashtbl.create 8

let swap_prepare_count = ref 0
let swap_warm_hits = ref 0

let swap_cache_stats () =
  Printf.sprintf "swap-prepared=%d swap-warm=%d"
    !swap_prepare_count !swap_warm_hits

let reset_swap_cache_stats () =
  swap_prepare_count := 0;
  swap_warm_hits := 0

let swap_module_input_key (source: module_source) : string =
  let imports = imported_modules_of_source source in
  let presence =
    String.concat "|"
      (List.map
         (fun m -> m ^ "=" ^
           IncrementalCache.presence_digest
             (IncrementalCache.module_interface_presence m))
         imports)
  in
  EnvInventory.digest_fields
    [ ("schema", "austral.swap-module/1");
      ("module", module_name_of_source source);
      ("source", source_fingerprint source);
      ("interface", interface_digest_of_source source);
      ("imports", String.concat "," imports);
      ("presence", presence);
      ("liquid_required", string_of_bool !liquid_required);
      ("pkg_totality", string_of_bool !pkg_totality);
      ("egison_specialize", string_of_bool !egison_specialize);
      ("use_cps_jit", string_of_bool !use_cps_jit);
      ("cps_sandbox", string_of_bool !Compiler_cps.sandbox_enabled) ]

let swap_prefix_key (stage_key: string) (prev: string) (source: module_source) : string =
  EnvInventory.digest_fields
    [ ("schema", "austral.swap-prefix/1");
      ("stage", stage_key);
      ("prev", prev);
      ("module", swap_module_input_key source) ]

let rec cps_jit_swap_modules (mods: module_source list): bool =
  if not !use_cps_jit then begin
    Printf.eprintf "CPS JIT: swap requires --use-cps-jit\n%!";
    false
  end else
  try
    (* EX8a: start from the cached prelude snapshot (Env + code) when it is
       available; otherwise compile Pervasive + Memory from source as before. *)
    let prelude_snapshot = !prelude_snapshot_hook ~use_store:true () in
    let env, code =
      match prelude_snapshot with
      | Some (Compiler (cached_env, cached_code)) ->
          (ref cached_env, ref cached_code)
      | None -> (ref empty_env, ref prelude_c)
    in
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
    (match prelude_snapshot with
     | Some _ -> ()
     | None ->
         compile_mod_to_env (make_source pervasive_interface_source pervasive_body_source);
         compile_mod_to_env (make_source memory_interface_source memory_body_source));
    let all_funcs = ref [] in
    let swap_module_name = ref "" in
    let stage_key =
      match StageId.key ~extra:[ ("facet", "swap-warm") ] () with
      | Ok key -> Some key
      | Error _ -> None
    in
    let prev_key = ref "root" in
    List.iter (fun source ->
      let prefix_key =
        match stage_key with
        | Some stage -> Some (swap_prefix_key stage !prev_key source)
        | None -> None
      in
      let warm =
        match prefix_key with
        | Some key -> Hashtbl.find_opt swap_warm_prefix key
        | None -> None
      in
      match warm with
      | Some (warm_env, funcs, module_name) ->
          incr swap_warm_hits;
          env := warm_env;
          IncrementalCache.register_module_interface
            ~module_name:(module_name_of_source source)
            ~digest:(interface_digest_of_source source);
          swap_module_name := module_name;
          all_funcs := !all_funcs @ funcs;
          (match prefix_key with Some key -> prev_key := key | None -> ())
      | None ->
          incr swap_prepare_count;
          let (new_env, name, combined, int_file_id, body_file_id, pragmas) =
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
          touch_module_facets source;
          (* EX7b: the hot-swap path must run the same admission gates as a cold
             compile and mint its own token; skipping it would let a swapped
             module reach CPS without a certificate. *)
          let admitted =
            Admission.admit ~name:(mod_name_string name) ~pragmas ~mono in
          let (funcs, module_name) =
            lower_cps_cached ~source ~admitted ~mono in
          (match prefix_key with
           | Some key ->
               Hashtbl.replace swap_warm_prefix key (!env, funcs, module_name);
               prev_key := key
           | None -> ());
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

(* EX8a: prelude snapshot cache. The checked `Env` + C code of
   `Austral.Pervasive` and `Austral.Memory` is a pure product of the compiler
   executable's bytes (`StageId`) and the audited environment posture; caching
   it lets a cold startup and a hot-swap skip rebuilding stdlib from source.
   The snapshot never replaces static admission for user modules, and an
   unreadable/empty executable is `StageUnknown` (cache skipped, fail closed).
   `AUSTRAL_STD_STORE=0` disables the store for the uncached control. *)
let last_prelude_cache_status : string ref = ref "disabled"

let prelude_snapshot_schema = "austral.prelude-snapshot/1"

let prelude_cache_key () : (string, string) result =
  StageId.key
    ~extra:[ ("facet", "prelude");
             ("modules", "Austral.Pervasive+Austral.Memory") ]
    ()

let prelude_compiler_uncached () : compiler =
  let previous = !facet_cache_enabled in
  facet_cache_enabled := false;
  Fun.protect
    ~finally:(fun () -> facet_cache_enabled := previous)
    (fun () ->
      with_frame "Compile built-in modules"
        (fun _ ->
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
          c))

let load_prelude_snapshot ~use_store () : compiler option =
  if not use_store then begin
    last_prelude_cache_status := "disabled";
    None
  end else
    match IncrementalCache.store_root ~env_name:"AUSTRAL_STD_STORE" () with
    | Ok None ->
        last_prelude_cache_status := "disabled";
        None
    | Error msg ->
        last_prelude_cache_status := "gap:" ^ msg;
        None
    | Ok (Some root) ->
        (match prelude_cache_key () with
         | Error msg ->
             last_prelude_cache_status := "gap:" ^ msg;
             None
         | Ok key ->
             let mode = IncrementalCache.verify_mode () in
             (match IncrementalCache.load_entry
                      ~schema:prelude_snapshot_schema ~key root with
              | IncrementalCache.Corrupt msg ->
                  if mode = IncrementalCache.Verify then
                    raise (IncrementalCache.Conflict
                      ("cache verify=full: prelude snapshot is corrupt: " ^ msg))
                  else begin
                    last_prelude_cache_status := "invalid";
                    None
                  end
              | IncrementalCache.Absent -> None
              | IncrementalCache.Valid raw ->
                  (try
                     let (schema, stored_key, snap_env, snap_code, counters) =
                       Marshal.from_string raw 0
                     in
                     if schema = prelude_snapshot_schema && stored_key = key then begin
                       (match mode with
                        | IncrementalCache.Dirty ->
                            last_prelude_cache_status := "dirty";
                            None
                        | IncrementalCache.Verify ->
                            let (Compiler (fresh_env, fresh_code)) =
                              prelude_compiler_uncached ()
                            in
                            let env_same =
                              Marshal.to_string fresh_env [ Marshal.No_sharing ]
                              = Marshal.to_string snap_env [ Marshal.No_sharing ]
                            in
                            if not env_same || fresh_code <> snap_code then begin
                              (try
                                 Sys.remove
                                   (IncrementalCache.entry_path root key)
                               with _ -> ());
                              raise (IncrementalCache.Conflict
                                "cache verify=full: prelude snapshot differs from a fresh build")
                            end;
                            CounterSnapshot.restore counters;
                            last_prelude_cache_status := "hit";
                            Some (Compiler (snap_env, snap_code))
                        | IncrementalCache.Remember ->
                            CounterSnapshot.restore counters;
                            last_prelude_cache_status := "hit";
                            Some (Compiler (snap_env, snap_code)))
                     end else if mode = IncrementalCache.Verify then begin
                       (try
                          Sys.remove (IncrementalCache.entry_path root key)
                        with _ -> ());
                       raise (IncrementalCache.Conflict
                         "cache verify=full: prelude snapshot header mismatch")
                     end
                     else begin
                       last_prelude_cache_status := "invalid";
                       None
                     end
                   with
                   | IncrementalCache.Conflict _ as exn -> raise exn
                   | _ ->
                       if mode = IncrementalCache.Verify then
                         raise (IncrementalCache.Conflict
                           "cache verify=full: prelude snapshot is unreadable")
                       else begin
                         last_prelude_cache_status := "invalid";
                         None
                       end)))

let () = prelude_snapshot_hook := load_prelude_snapshot

let store_prelude_snapshot (c: compiler) : unit =
  match IncrementalCache.store_root ~env_name:"AUSTRAL_STD_STORE" () with
  | Ok None -> last_prelude_cache_status := "disabled"
  | Error msg -> last_prelude_cache_status := "gap:" ^ msg
  | Ok (Some root) ->
      (match prelude_cache_key () with
       | Error msg -> last_prelude_cache_status := "gap:" ^ msg
       | Ok key ->
           let (Compiler (snap_env, snap_code)) = c in
           let counters = CounterSnapshot.snapshot () in
           let raw =
             Marshal.to_string
               (prelude_snapshot_schema, key, snap_env, snap_code, counters)
               [ Marshal.No_sharing ]
           in
           (try
              IncrementalCache.write_entry
                ~schema:prelude_snapshot_schema ~key ~payload:raw root;
              last_prelude_cache_status :=
                (if IncrementalCache.verify_mode () = IncrementalCache.Dirty
                 then "dirty-rebuilt" else "miss")
            with _ -> last_prelude_cache_status := "store-error"))

let build_prelude ~use_store () : compiler =
  (* S36: install the WhyML-derived compiler passes (idempotent). This must
     run on a cache hit too, because the pass registry is process state. *)
  Why3_plugin.install ();
  match load_prelude_snapshot ~use_store () with
  | Some c -> c
  | None ->
      let c = prelude_compiler_uncached () in
      if use_store then store_prelude_snapshot c;
      c

let empty_compiler: compiler = build_prelude ~use_store:true ()
