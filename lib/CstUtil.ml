(*
   Part of the Austral project, under the Apache License v2.0 with LLVM Exceptions.
   See LICENSE file for details.

   SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
*)
open Identifier
open Common
open Cst
open Error
open ErrorText

module Errors = struct
  let pragma_argument_error ~pragma_name ~argument =
    let text = Text ("Invalid " ^ pragma_name ^ " pragma.") :: match argument with
    | Some argument -> [Break; Text "This pragma takes exactly one argument, "; Code argument]
    | None -> [Break; Text "This pragma takes no arguments."]
    in
    austral_raise DeclarationError text

  let rust_ownership_args () =
    austral_raise DeclarationError [
      Text "Invalid Rust_Ownership pragma.";
      Break;
      Text "This pragma takes exactly two named string arguments: ";
      Code "Params";
      Text " (a comma-separated list of ownership annotations, one per parameter, or the empty string when the function takes no parameters) and ";
      Code "Return";
      Text " (the return value's ownership annotation)."
    ]

  let handle_ownership_args () =
    austral_raise DeclarationError [
      Text "Invalid Handle_Ownership pragma.";
      Break;
      Text "This pragma takes four named string arguments (plus an optional ";
      Code "Use";
      Text "): ";
      Code "Type";
      Text " (the object type name the handle registry compares against; spelled ";
      Code "Object";
      Text " because ";
      Code "Type";
      Text " is a keyword), ";
      Code "Constructor";
      Text " and ";
      Code "Destructor";
      Text " (the provider symbols the generated wrappers call) and ";
      Code "Params";
      Text " (the constructor's arity in 64-bit words), and ";
      Code "Use";
      Text " (the provider's reader, ";
      Code "*mut c_void -> i64";
      Text ", which the generated ";
      Code "__use";
      Text " wrapper calls to hand one word back to the module)."
    ]

  let unknown_pragma name =
    austral_raise DeclarationError [
      Text "Unknown pragma ";
      Code name
    ]
end

let make_module_body (name: module_name) (imports: concrete_import_list list) (pragmas: pragma list) (defs: concrete_def list) (docstring: docstring) =
  let is_unsafe_module p =
    match p with
    | UnsafeModulePragma -> true
    | _ -> false
  in
  let kind_from_pragmas pragmas =
    if (List.exists is_unsafe_module pragmas) then
      UnsafeModule
    else
      SafeModule
  in
  let kind = kind_from_pragmas pragmas
  in
  ConcreteModuleBody (name, kind, docstring, imports, defs, pragmas)

let concrete_decl_name = function
  | ConcreteConstantDecl (_, n, _, _) -> Some n
  | ConcreteOpaqueTypeDecl (_, n, _, _, _) -> Some n
  | ConcreteRecordDecl (ConcreteRecord (_, n, _, _, _, _)) -> Some n
  | ConcreteUnionDecl (ConcreteUnion (_, n, _, _, _, _)) -> Some n
  | ConcreteFunctionDecl (_, n, _, _, _, _, _) -> Some n
  | ConcreteTypeClassDecl (ConcreteTypeClass (_, n, _, _, _)) -> Some n
  | ConcreteInstanceDecl _ -> None

let def_name = function
  | ConcreteConstantDef (_, n, _, _, _) -> Some n
  | ConcreteRecordDef (ConcreteRecord (_, n, _, _, _, _)) -> Some n
  | ConcreteUnionDef (ConcreteUnion (_, n, _, _, _, _)) -> Some n
  | ConcreteFunctionDef (_, n, _, _, _, _, _, _) -> Some n
  | ConcreteTypeClassDef (ConcreteTypeClass (_, n, _, _, _)) -> Some n
  | ConcreteInstanceDef _ -> None

let get_concrete_decl (ConcreteModuleInterface (_, _, _, decls)) name =
  let pred decl =
    match concrete_decl_name decl with
    | (Some name') ->
       name = name'
    | None ->
       false
  in
  List.find_opt pred decls

let get_concrete_def (ConcreteModuleBody (_, _, _, _, defs, _)) name =
  let pred def =
    match def_name def with
    | (Some name') ->
       name = name'
    | None ->
       false
  in
  List.find_opt pred defs

let has_instance_decl (ConcreteModuleInterface (_, _, _, decls)) (name: identifier) (typarams: concrete_type_param list) (ty: typespec): bool =
  let pred = function
    | ConcreteInstanceDecl (_, name', typarams', ty', _) ->
       (name = name') && (typarams = typarams') && (ty = ty')
    | _ ->
       false
  in
  List.exists pred decls

let get_instance_def (ConcreteModuleBody (_, _, _, _, defs, _)) (name: identifier) (typarams: concrete_type_param list) (ty: typespec): concrete_instance option =
  let filter = function
    | ConcreteInstanceDef ci -> Some ci
    | _ -> None
  and pred (ConcreteInstance (_, name', typarams', ty', _, _)) =
    (name = name') && (typarams = typarams') && (ty = ty')
  in
  List.find_opt pred (List.filter_map filter defs)

let make_pragma name args =
  let s = ident_string name in
  if s = "Foreign_Import" then
    let raise_err () =
      Errors.pragma_argument_error
        ~pragma_name:"Foreign_Import"
        ~argument:(Some "External_Name")
    in
    match args with
    | ConcreteNamedArgs [(a, CStringConstant (_, f))] ->
       if equal_identifier a (make_ident "External_Name") then
         ForeignImportPragma f
       else
         raise_err ()
    | _ ->
       raise_err ()
  else
    if s = "Foreign_Export" then
      let raise_err () =
        Errors.pragma_argument_error
          ~pragma_name:"Foreign_Export"
          ~argument:(Some "External_Name")
      in
      match args with
      | ConcreteNamedArgs [(a, CStringConstant (_, f))] ->
         if equal_identifier a (make_ident "External_Name") then
           ForeignExportPragma f
         else
           raise_err ()
      | _ ->
         raise_err ()
  else
    if s = "Rust_Ownership" then
      (* PLAN_valen §4, tier 1: ownership annotations for `rs_*` foreign
         imports. Two named string arguments, in either order. The
         vocabulary is validated against the function's signature in
         TypingPass, where the parameters are in scope; here we only
         establish the shape. *)
      let split_owners (s: string): string list =
        if String.trim s = "" then
          []
        else
          List.map String.trim (String.split_on_char ',' s)
      in
      (match args with
       | ConcreteNamedArgs [(a1, CStringConstant (_, p)); (a2, CStringConstant (_, r))]
         when equal_identifier a1 (make_ident "Params")
              && equal_identifier a2 (make_ident "Return") ->
          RustOwnershipPragma (split_owners p, String.trim r)
       | ConcreteNamedArgs [(a2, CStringConstant (_, r)); (a1, CStringConstant (_, p))]
         when equal_identifier a1 (make_ident "Params")
              && equal_identifier a2 (make_ident "Return") ->
          RustOwnershipPragma (split_owners p, String.trim r)
       | _ ->
          Errors.rust_ownership_args ())
    else
      if s = "Unsafe_Module" then
      let raise_err () =
        Errors.pragma_argument_error
          ~pragma_name:"Unsafe_Module"
          ~argument:None
      in
        match args with
        | ConcretePositionalArgs [] ->
           UnsafeModulePragma
        | _ ->
           raise_err ()
      else
        (* Liquid contract pragmas (PLAN_liquid_types.md L1, docs/LIQUID.md §3).
           The kind is the substring after "Liquid_". Contract-carrying pragmas
           take exactly one named argument, Contract => "<string>"; the marker
           pragmas (Liquid_Measure, Liquid_Fold) take none. *)
        if s = "Handle_Ownership" then
          (* U13: the fields are named string constants in any order (`Use` is
             optional). A repeated or missing field is refused here rather than
             silently taking the last one: the descriptor it produces names the
             wrapper symbols, so a typo must not compile into a different
             handle. *)
          let raise_err () = Errors.handle_ownership_args () in
          let fields =
            match args with
            | ConcreteNamedArgs args ->
               List.map (fun (a, v) ->
                   match v with
                   | CStringConstant (_, str) -> (ident_string a, str)
                   | _ -> raise_err ()) args
            | _ -> raise_err ()
          in
          let known =
            ["Object"; "Constructor"; "Destructor"; "Params"; "Use"; "Write"]
          in
          List.iter (fun (k, _) -> if not (List.mem k known) then raise_err ()) fields;
          if List.length fields < 4 || List.length fields > 6 then raise_err ();
          let field name =
            match List.assoc_opt name fields with
            | Some v -> v
            | None -> raise_err ()
          in
          let params =
            match int_of_string_opt (String.trim (field "Params")) with
            | Some n when n >= 0 -> n
            | _ -> raise_err ()
          in
          HandleOwnershipPragma
            (field "Object", field "Constructor", field "Destructor", params,
             List.assoc_opt "Use" fields, List.assoc_opt "Write" fields)
        else if s = "Certified_Rewrite" then (
          (* E7.1 / EX4: one positional argument, a rule name bare or quoted.
             The *admission* is not decided here — `lib/CertifiedRewrite.ml`
             checks the name against the committed
             `stdlib/egison/rules/certified_rewrites.egison` and the proof edge
             it cites, because that is the file the proof is recorded in.
             Parsing only carries the claim. *)
          let raise_err () =
            Errors.pragma_argument_error
              ~pragma_name:s
              ~argument:(Some "Rule")
          in
          match args with
          | ConcretePositionalArgs [ CVariable (_, rule) ] ->
             LiquidPragma (s, ident_string rule)
          | ConcretePositionalArgs [ CStringConstant (_, rule) ] ->
             LiquidPragma (s, rule)
          | _ -> raise_err ())
        else
        let liquid_kind = String.sub s 7 (String.length s - 7) in
        let is_liquid = String.length s > 7 && String.sub s 0 7 = "Liquid_" in
        if not is_liquid then
          Errors.unknown_pragma s
        else
          let liquid_with_contract () =
            let raise_err () =
              Errors.pragma_argument_error
                ~pragma_name:s
                ~argument:(Some "Contract")
            in
            match args with
            | ConcreteNamedArgs [(a, CStringConstant (_, c))] ->
               if equal_identifier a (make_ident "Contract") then
                 LiquidPragma (liquid_kind, c)
               else
                 raise_err ()
            | _ ->
               raise_err ()
          and liquid_marker () =
            let raise_err () =
              Errors.pragma_argument_error
                ~pragma_name:s
                ~argument:None
            in
            match args with
            | ConcretePositionalArgs [] ->
               LiquidPragma (liquid_kind, "")
            | _ ->
               raise_err ()
          and liquid_with_profile argument =
            (* UL1: the module's hardware lane, declared where it is true of
               the module rather than in the environment of whoever runs the
               compiler. One positional argument, a bare lane name
               (`Liquid_Profile(Sirk)`) or the same name quoted. The
               vocabulary is checked by the gate — the one place that knows
               what a lane means — so a misspelling is an `E6001` at the
               build rather than a parse error here.

               EX6b: `Liquid_Sku(<profile>)` has the same shape and names the
               machine SKU the module claims to be certified against. The
               gate resolves it as a JSON path or JSON text. *)
            let raise_err () =
              Errors.pragma_argument_error
                ~pragma_name:s
                ~argument:(Some argument)
            in
            match args with
            | ConcretePositionalArgs [ CVariable (_, value) ] ->
               LiquidPragma (liquid_kind, ident_string value)
            | ConcretePositionalArgs [ CStringConstant (_, value) ] ->
               LiquidPragma (liquid_kind, value)
            | _ ->
               raise_err ()
          and liquid_with_index () =
            let raise_err () =
              Errors.pragma_argument_error
                ~pragma_name:s
                ~argument:(Some "Index")
            in
            match args with
            | ConcreteNamedArgs [(a, CStringConstant (_, c))] ->
               if equal_identifier a (make_ident "Index") then
                 LiquidPragma (liquid_kind, c)
               else
                 raise_err ()
            | _ ->
               raise_err ()
          and liquid_with_capacity_contract () =
            (* EX6b: a declared working-set capacity contract for a function,
               the cut point a recursive group needs. It takes the named string
               arguments `Function => "<name>"`, `Bytes => "<n>"` and the
               optional `Depth => "<d>"` and `Allocation => "<m>"`; the gate
               carries them as `name=bytes` with optional `;depth=d` and
               `;alloc=m` suffixes and checks the function's own peak and its
               recursive call's held bytes against the bound. A `Depth` turns a
               constant bound into a depth-parameterized one: the recursion may
               grow per activation, and `Bytes` is the peak reachable at that
               declared depth. An `Allocation` bound (positive bytes) charges each
               dynamic-size allocation in the function as `m` bytes. *)
            let raise_err () =
              Errors.pragma_argument_error
                ~pragma_name:s
                ~argument:(Some "Function")
            in
            let fields =
              match args with
              | ConcreteNamedArgs args ->
                 List.map
                   (fun (a, v) ->
                     match v with
                     | CStringConstant (_, str) -> (ident_string a, str)
                     | _ -> raise_err ())
                   args
              | _ -> raise_err ()
            in
            let known = [ "Function"; "Bytes"; "Depth"; "Allocation" ] in
            let seen = Hashtbl.create 4 in
            List.iter
              (fun (k, _) ->
                if not (List.mem k known) then raise_err ();
                if Hashtbl.mem seen k then raise_err ();
                Hashtbl.add seen k ())
              fields;
            if List.length fields < 2 || List.length fields > 4 then
              raise_err ();
            let field name =
              match List.assoc_opt name fields with
              | Some v -> v
              | None -> raise_err ()
            in
            let fn = String.trim (field "Function") in
            let bytes_text = String.trim (field "Bytes") in
            if fn = "" || String.contains fn '=' || String.contains fn ';' then
              raise_err ();
            let depth_suffix =
              match List.assoc_opt "Depth" fields with
              | None -> ""
              | Some text ->
                  (match int_of_string_opt (String.trim text) with
                  | Some d when d >= 1 -> ";depth=" ^ string_of_int d
                  | _ -> raise_err ())
            in
            let allocation_suffix =
              match List.assoc_opt "Allocation" fields with
              | None -> ""
              | Some text ->
                                      (match int_of_string_opt (String.trim text) with
                  | Some a when a >= 1 -> ";alloc=" ^ string_of_int a
                  | _ -> raise_err ())
            in
            (match int_of_string_opt bytes_text with
            | Some n when n >= 0 ->
               LiquidPragma
                 (liquid_kind,
                  fn ^ "=" ^ string_of_int n ^ depth_suffix
                  ^ allocation_suffix)
            | _ -> raise_err ())
          in
          (match liquid_kind with
           | "Requires" | "Ensures" | "Invariant" | "Trusted" ->
              liquid_with_contract ()
           | "Family" | "Indexed" | "Eq" | "Assume" | "Law" | "Rule" ->
              liquid_with_index ()
           | "Measure" | "Fold" | "Descent" | "Hw_Strict"
           | "Hw_Relaxed" ->
              liquid_marker ()
           | "Hw_Requires" ->
              liquid_with_capacity_contract ()
           | "Profile" ->
              liquid_with_profile "Lane"
           | "Sku" ->
              liquid_with_profile "Sku"
           | _ ->
              Errors.unknown_pragma s)

let mod_int_name (inter: concrete_module_interface): module_name =
  let (ConcreteModuleInterface (name, _, _, _)) = inter in
  name

let mod_body_name (body: concrete_module_body): module_name =
  let (ConcreteModuleBody (name, _, _, _, _, _)) = body in
  name

let rec typespec_string (ts: typespec): string =
  match ts with
  | TypeSpecifier (name, args) ->
     (match args with
      | [] -> (ident_string name)
      | args -> (ident_string name) ^ "[" ^ (String.concat ", " (List.map typespec_string args)) ^ "]")
  | ConcreteReadRef (ty, reg) ->
     "&[" ^ (typespec_string ty) ^ ", " ^ (typespec_string reg) ^ "]"
  | ConcreteWriteRef (ty, reg) ->
     "&![" ^ (typespec_string ty) ^ ", " ^ (typespec_string reg) ^ "]"
  | ConcreteSpan (ty, reg) ->
     "Span[" ^ (typespec_string ty) ^ ", " ^ (typespec_string reg) ^ "]"
  | ConcreteSpanWrite (ty, reg) ->
     "Span![" ^ (typespec_string ty) ^ ", " ^ (typespec_string reg) ^ "]"

let decl_replace_docstring_and_pragmas (decl: concrete_decl) (docstring: docstring) (pragmas: pragma list): concrete_decl =
  let _ = pragmas in
  match decl with
  | ConcreteConstantDecl (span, name, ty, _) ->
     ConcreteConstantDecl (span, name, ty, docstring)
  | ConcreteOpaqueTypeDecl (span, name, typarams, universe, _) ->
     ConcreteOpaqueTypeDecl (span, name, typarams, universe, docstring)
  | ConcreteRecordDecl (ConcreteRecord (span, name, typarams, universe, slots, _)) ->
     ConcreteRecordDecl (ConcreteRecord (span, name, typarams, universe, slots, docstring))
  | ConcreteUnionDecl (ConcreteUnion (span, name, typarams, universe, cases, _)) ->
     ConcreteUnionDecl (ConcreteUnion (span, name, typarams, universe, cases, docstring))
  | ConcreteFunctionDecl (span, name, typarams, params, rt, _, _previous_pragmas) ->
     ConcreteFunctionDecl (span, name, typarams, params, rt, docstring, pragmas)
  | ConcreteTypeClassDecl (ConcreteTypeClass (span, name, typarams, methods, _)) ->
     ConcreteTypeClassDecl (ConcreteTypeClass (span, name, typarams, methods, docstring))
  | ConcreteInstanceDecl (span, name, methods, ty, _) ->
     ConcreteInstanceDecl (span, name, methods, ty, docstring)

let def_replace_docstring_and_pragmas (decl: concrete_def) (docstring: docstring) (pragmas: pragma list): concrete_def =
  match decl with
  | ConcreteConstantDef (span, name, ty, expr, _) ->
     ConcreteConstantDef (span, name, ty, expr, docstring)
  | ConcreteRecordDef (ConcreteRecord (span, name, typarams, universe, slots, _)) ->
     ConcreteRecordDef (ConcreteRecord (span, name, typarams, universe, slots, docstring))
  | ConcreteUnionDef (ConcreteUnion (span, name, typarams, universe, cases, _)) ->
     ConcreteUnionDef (ConcreteUnion (span, name, typarams, universe, cases, docstring))
  | ConcreteFunctionDef (span, name, typarams, params, ty, body, _, _) ->
     ConcreteFunctionDef (span, name, typarams, params, ty, body, docstring, pragmas)
  | ConcreteTypeClassDef (ConcreteTypeClass (span, name, typarams, methods, _)) ->
     ConcreteTypeClassDef (ConcreteTypeClass (span, name, typarams, methods, docstring))
  | ConcreteInstanceDef (ConcreteInstance (span, name, typarams, ty, methods, _)) ->
     ConcreteInstanceDef (ConcreteInstance (span, name, typarams, ty, methods, docstring))
