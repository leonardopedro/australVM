(*
   Part of the Austral project, under the Apache License v2.0 with LLVM Exceptions.
   See LICENSE file for details.

   SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception

   PLAN_liquid_types.md L2: the `liquid` compiler pass. L1 installed this tenant
   as a no-op because nothing could parse a contract yet; L2 makes it real, but
   deliberately stops short of *enforcing* anything — L4 generates constraints,
   L5 discharges them through Why3, and L6 infers qualifiers. What this pass
   does today is the part that is already decidable and is normative in
   `docs/LIQUID.md` §2.2–§2.3:

     - the contract string parses as a TRL formula (or is empty, for the two
       marker pragmas);
     - the integer literal range of §2.2 holds;
     - the v1 restrictions hold (no `forall`/`exists`/binders);
     - WF1: every free variable is a parameter, `result`, or a total-fragment
       constant — the set the caller supplies as `~bound`;
     - WF2, partially: no variable is used without a declared sort.

   A rejected contract is reported with its span into the pragma string, and
   names the declaration it came from, so a failure points at the offending
   characters rather than at the module.
*)
open Stages.Tast

let rejection (decl : string) (sp : LiquidTypes.span) (msg : string) : string =
  Printf.sprintf
    "liquid contract error on %s at %d-%d: %s"
    decl sp.LiquidTypes.start sp.LiquidTypes.stop msg

(** Parse one contract string, turning the parser's `Failure` into a rejection
    message. The parser reports through [failwith] with the span already
    formatted into the message, so the span is recovered here rather than
    re-derived. *)
(** Is this name a declared type in the module being checked?

    The parser needs it to decide whether a bracketed argument in a type
    annotation is a type or an index term — `Vector[T, n]` and `Vector[n]` are
    the same token stream up to the comma, and nothing in the grammar alone can
    tell them apart. Resolving against the module's own declarations is what
    makes the syntax mean what it looks like, and it is scope-sensitive for the
    same reason WF1 is. *)

(* Defined in `LiquidTypes` so the L11a closure audit can resolve type
   arguments through the same function instead of a second copy. *)
let declared_type_names = LiquidTypes.declared_type_names

let parse_or_reject ~(is_known_type : string -> bool) (decl : string)
    (kind : LiquidTypes.contract_kind) (src : string)
  : (LiquidTypes.contract, string) result =
  try Ok (LiquidParse.parse_contract ~is_known_type kind src) with
  | Failure msg -> Error (Printf.sprintf "on %s: %s" decl msg)

(** Check one declaration's pragmas. Returns [None] when the declaration is
    clean, or the rejection message otherwise. *)
let check_decl ~(bound : string list) ~(is_known_type : string -> bool) (name : string)
    (pragmas : Common.pragma list) : string option =
  let fail sp msg = Some (rejection name sp msg) in
  let rec go = function
    | [] -> None
    | p :: rest ->
       (match p with
        | Common.LiquidPragma (kind_name, src)
          when LiquidFamily.is_index_pragma kind_name ->
           (* L12.1's two pragmas carry an index declaration, not a formula:
              `contract_kind_of_string` does not know them, and the family
              checker is the one that reads their argument. *)
           (match LiquidFamily.check_pragma kind_name src with
            | Ok () -> go rest
            | Error e -> fail (LiquidTypes.span_of_string src) e)
        | Common.LiquidPragma (kind_name, src) ->
           (match LiquidTypes.contract_kind_of_string kind_name with
            | None ->
               (* Not one of the six kinds: the pragma stage already rejects
                  unknown Liquid_* names, so this is unreachable from source. *)
               fail (LiquidTypes.span_of_string src)
                 (Printf.sprintf "unknown Liquid pragma kind %S" kind_name)
            | Some kind ->
               (match parse_or_reject ~is_known_type name kind src with
                | Error e -> Some e
                | Ok contract ->
                   (match contract.LiquidTypes.formula with
                    | None -> go rest
                    | Some f ->
                       (* WF1 only. WF2 is deliberately **not** checked here:
                          it needs each variable's sort, and a sort is only
                          known at the declaration site — which is L4, where
                          parameter types are in hand. Enforcing it at L2 would
                          reject every contract that mentions a variable at
                          all, including the spec's own §3 example
                          `result >= 0 || result == -code`, because the parser
                          cannot yet tell a parameter from a constant. WF3 is
                          L3's totality gate. *)
                       let free = LiquidTypes.check_wf1 f ~bound in
                       if free <> [] then
                         fail (LiquidTypes.span_of_string src)
                           (Printf.sprintf
                              "WF1 (§2.3): not a parameter, `result`, or a total-fragment constant: %s"
                              (String.concat ", " free))
                       else go rest)))
        | _ -> go rest)
  in
  go pragmas

(** The pass itself: every function-like declaration in the module. The caller
    supplies the names in scope; [check_module] uses WF1's structural half
    (parameters plus `result`) and defers constant lookup, which is WF3 and
    needs the module's constant table. *)
let check_module ~(bound : string list) (m : typed_module) : string option =
  let is_known_type (n : string) = List.mem n (declared_type_names m) in
  let (TypedModule (_, decls)) = m in
  let param_names (params : Type.value_parameter list) =
    List.filter_map
      (fun (p : Type.value_parameter) ->
        match p with
        | Type.ValueParameter (n, _) -> Some (Identifier.ident_string n))
      params
  in
  let rec go = function
    | [] -> None
    | d :: rest ->
       (match d with
        | TFunction (_, _, name, _, params, _, _, _, pragmas) ->
           (* WF1: *this* declaration's parameters, and `result`, and nothing
               else (§2.2). Not seeded with the module's other parameters.
               An `Liquid_Indexed` declaration also introduces its index name
               (`Requires "xs : List[n]"`), which is the binder the pragma
               declares — the family checker holds it to a natural index. *)
           let here =
             "result"
             :: param_names params
             @ LiquidFamily.index_names_of_pragmas pragmas
           in
           (match
                check_decl ~bound:here ~is_known_type (Identifier.ident_string name)
                  pragmas
              with
            | Some e -> Some e
            | None -> go rest)
        | TForeignFunction (_, _, name, params, _, _, _, pragmas) ->
           (* A foreign declaration's own parameters are in scope for its
              contracts, exactly as a defined function's are — L7 puts
              buffer/length and handle contracts on `uk_*` bindings, and
              `len` is one of those parameters. *)
           let here = bound @ ("result" :: param_names params) in
           (match
                check_decl ~bound:here ~is_known_type (Identifier.ident_string name)
                  pragmas
              with
            | Some e -> Some e
            | None -> go rest)
        | _ -> go rest)
  in
  go decls

(** L3: the totality gate, run on every function that carries a contract. A
    function with no `Liquid_*` pragma is outside the fragment and is left
    unchecked — the gate never rejects code that did not opt in.

    T5 (§4.1) needs one input from here that the body alone does not carry:
    *which* parameters this declaration's contracts name. `refined_params`
    computes it from the same parsed pragmas, so the gate and the VC generator
    cannot disagree about what "refined" means.

    The call graph is built once for the module, over both the `decl_id` and
    `mono_id` namespaces (see `TotalityCheck` on why both are needed), and the
    foreign `decl_id`s are collected for T4. *)
let decl_key (id: Id.decl_id): int =
  match id with
  | Id.DeclId i -> i

(** T5 (§4.1): the parameters a declaration's *own* contracts refine.

    "Refined" is deliberately read as "named by a contract", not as "has a
    non-`true` refinement in Γ": Γ is L4's, and at the gate there is no Γ yet.
    Naming a parameter in a contract is exactly the condition under which the
    emitted `Requires ⇒ Ensures` goal would be about that binding, so it is the
    right conservative test — it can only over-reject, and a contract that
    mentions a parameter it then overwrites is a contract the author did not
    mean.

    A contract that does not parse contributes nothing here: `check_module` has
    already rejected it, and `totality` runs after that pass. *)
let refined_params (params : Type.value_parameter list)
    (pragmas : Common.pragma list) : string list =
  let names =
    List.filter_map
      (fun (p : Type.value_parameter) ->
        match p with
        | Type.ValueParameter (n, _) -> Some (Identifier.ident_string n))
      params
  in
  let free =
    List.concat_map
      (fun p ->
        match p with
        | Common.LiquidPragma (kind_name, src) ->
           (match LiquidTypes.contract_kind_of_string kind_name with
            | None -> []
            | Some kind ->
               (try
                  let c =
                    LiquidParse.parse_contract
                      ~is_known_type:(fun _ -> false) kind src
                  in
                  match c.LiquidTypes.formula with
                  | Some f -> LiquidTypes.free_vars f
                  | None -> []
                with Failure _ -> []))
        | _ -> [])
      pragmas
  in
  List.filter (fun n -> List.mem n free) names

(* L11e: a marked direct-descent definition is exempted from T1's *self*
   edge only. Passing a body-local copy of the graph keeps the exemption from
   hiding a mutual cycle: every other edge is still visible to L3. *)
let totality_graph_for ~(id : Id.decl_id) ~(graph : (int, int list) Hashtbl.t) :
    (int, int list) Hashtbl.t =
  let k = decl_key id in
  let g = Hashtbl.copy graph in
  let succs = match Hashtbl.find_opt g k with None -> [] | Some l -> l in
  Hashtbl.replace g k (List.filter (fun n -> n <> k) succs);
  g

let totality (m : typed_module) : string option =
  let (TypedModule (_, decls)) = m in
  let names : (int, string) Hashtbl.t = Hashtbl.create 16 in
  let foreign : (int, unit) Hashtbl.t = Hashtbl.create 16 in
  let graph : (int, int list) Hashtbl.t = Hashtbl.create 16 in
  List.iter
    (fun d ->
      match d with
      | TFunction (id, _, name, _, _, _, body, _, _) ->
         Hashtbl.replace names (decl_key id) (Identifier.ident_string name);
         Hashtbl.replace graph (decl_key id)
           (List.map decl_key (TotalityCheck.calls_in_stmt [] body))
      | TForeignFunction (id, _, _, _, _, _, _, _) ->
         Hashtbl.replace foreign (decl_key id) ()
      | _ -> ())
    decls;
  (* Report the first contracted function that is not total. *)
  let rec go = function
    | [] -> None
    | d :: rest ->
       (match d with
        | TFunction (id, _, name, _, params, _, body, _, pragmas) ->
           let contracted =
             List.exists
               (fun p ->
                 match p with
                 | Common.LiquidPragma _ -> true
                 | _ -> false)
               pragmas
           in
           if not contracted then go rest
           else
             let graph' =
               if LiquidDescent.is_marked pragmas then
                 totality_graph_for ~id ~graph
               else graph
             in
             let r =
               TotalityCheck.check_function
                 ~name:(Identifier.ident_string name)
                 ~entry:id ~body ~graph:graph' ~foreign ~names
                 ~refined:(refined_params params pragmas)
             in
             (* Continue to the next contracted declaration when this one is
                total. Returning the check result directly stopped after the
                first contracted function, so a cycle whose first member was
                clean was never seen. *)
             (match r with Some msg -> Some msg | None -> go rest)
        | _ -> go rest)
  in
  go decls

(** L4: emit the module's `.mlw` when `AUSTRAL_LIQUID_DUMP` names a directory.
    This is how the goldens under `lib/liquid/golden/` are produced
    (`docs/LIQUID.md` §8.1) and how L5's driver will be exercised without
    committing a Why3 engine to the test suite. Opt-in: unset, the pass writes
    nothing. *)
let dump (m : typed_module) =
  match Sys.getenv_opt "AUSTRAL_LIQUID_DUMP" with
  | None -> ()
  | Some dir ->
     (match LiquidConstraints.generate m with
      | None -> ()
      | Some c ->
         let path = Filename.concat dir (c.LiquidConstraints.module_name ^ ".mlw") in
         let oc = open_out path in
         output_string oc (LiquidConstraints.to_mlw c);
         close_out oc)

(** L11d.1: write the pilot's structured evidence when [AUSTRAL_LIQUID_EVIDENCE]
    names a path. Same convention as the `.mlw` dump above: off unless asked
    for, and a no-op for a module that is not the audited wrapper. The evidence
    is re-derived here rather than threaded through [check], which keeps the
    pass inert when nobody asks and keeps the file's contents a function of the
    source alone.

    L11d.2: the Why3 lane's verdict is passed in, not recomputed, and appears
    in the dump only when the lane was asked for — a stored L11d.1 subject must
    not move because a prover happens to be installed. *)
let dump_evidence ?(why3 : LiquidWhy3.outcome option = None) (m : typed_module) :
    unit =
  match Sys.getenv_opt "AUSTRAL_LIQUID_EVIDENCE" with
  | None -> ()
  | Some path -> (
      match LiquidSplitPilot.evidence_of_module m with
      | None -> ()
      | Some e ->
         let oc = open_out path in
         output_string oc (LiquidSplitPilot.render_evidence ~why3:why3 e);
         close_out oc)

(** L11d.2: the split lane, opt-in through [AUSTRAL_LIQUID_SPLIT_VERIFY]. The
    `.mlw` is written where [AUSTRAL_LIQUID_SPLIT_DUMP] says, and the same
    directory is where the prover is pointed. [None] means the lane was not
    asked for — distinct from [NoEngine], which is "asked, and the engine is
    missing". *)
let split_why3 (m : typed_module) : LiquidWhy3.outcome option =
  match
    (Sys.getenv_opt "AUSTRAL_LIQUID_SPLIT_DUMP",
     Sys.getenv_opt "AUSTRAL_LIQUID_SPLIT_VERIFY")
  with
  | None, None -> None
  | _ -> (
      match LiquidSplitPilot.evidence_of_module m with
      | None -> None
      | Some e ->
         ignore (LiquidSplitPilot.dump_split_vcs e);
         LiquidSplitPilot.discharge_split_why3 e)

(** The `typed_pass` registered as the `liquid` tenant. Uses the
    self-referential scope: a contract may only mention its own parameters and
    `result`. WF3 — that every applied function symbol is total-fragment
    admissible — is L3's totality gate, not this pass's job. *)
let check (m : typed_module) : Compiler_plugin.verdict =
  let (TypedModule (_, _decls)) = m in
  (* L11e: a separate carve-out from L3, not a relaxation of it. It runs
     first so a marked function that fails its own fragment gets the L11e
     diagnostic rather than L3's generic T1, and the evidence dump is written
     off the same typed tree the checker saw. *)
  let descent_rejection = LiquidDescent.check m in
  LiquidDescent.dump_evidence m;
  (* L12.1: the indexed-family fragment. It runs before the contract and
     totality passes so a module that declared a family gets the family
     diagnostic, and the evidence dump is written off the same typed tree the
     checker saw. Inert for a module with no `Liquid_Family` pragma. *)
  let family_rejection = LiquidFamily.check_module m in
  LiquidFamily.dump_evidence m;
  match descent_rejection with
  | Some msg -> Compiler_plugin.VerdictReject msg
  | None ->
  (match family_rejection with
   | Some msg -> Compiler_plugin.VerdictReject msg
   | None ->
  (* WF1's scope is per-declaration, exactly as `check_module` builds it below:
     `result` plus *this* function's own parameters. It used to be seeded with
     every parameter of every function in the module, which made the free-variable
     test unable to reject any name that happened to be some other function's
     parameter — so a contract could reach across declarations. Invented names
     were still caught, which is why the existing single-function test passed.
     The comment here claimed to be "deliberately permissive" while the docstring
     above promised the opposite; the docstring was the intent. *)
  (* L11a (WF3) runs before anything is emitted: an index function whose
     closure is not total must not reach a `.mlw`, or the solver would be fed
     assumptions about code the fragment never admitted. *)
  (* L11c's pilot: for the module that declares the audited range wrapper, it
     checks call-site preconditions and the facts a checked split hands its
     branch. Inert — and therefore harmless — for every other module. Runs
     next to L11a, before anything is emitted, for the same reason: nothing
     the fragment did not admit should reach a `.mlw`. *)
  match LiquidSplitPilot.check_module m with
  | Some msg -> Compiler_plugin.VerdictReject msg
  | None ->
  let why3_split = split_why3 m in
  dump_evidence ~why3:why3_split m;
  match LiquidIndexClosure.audit_module m with
  | Some msg -> Compiler_plugin.VerdictReject msg
  | None ->
  dump m;
  (* L5/D18: hand the module to the Why3 driver when asked. `--liquid-required`
     is itself a request, so a required manifest cannot skip the prover just
     because AUSTRAL_LIQUID_VERIFY is absent. The default build stays
     prover-free. *)
  let prove_verdict =
    if !Compiler_plugin.liquid_required || Sys.getenv_opt "AUSTRAL_LIQUID_VERIFY" <> None
    then LiquidWhy3.verify m
    else None
  in
  (* L11d.2: the split lane's verdict is reported but never upgrades the MM0
     artifact — they are different claims over different vocabularies. Only a
     refusal/unknown is a compiler verdict here; a missing engine is the
     structured skip `LiquidWhy3.verdict` already words. *)
  let split_verdict =
    match why3_split with
    | None -> None
    | Some o ->
       Some (LiquidWhy3.verdict ~where_:"the L11d.2 split VCs" o)
  in
  (* L11d.2: the split lane's verdict is reported but never upgrades the MM0
     artifact — they are different claims over different vocabularies. Only a
     refusal/unknown is a compiler verdict here; a missing engine is the
     structured skip `LiquidWhy3.verdict` already words. *)
  let split_verdict =
    match why3_split with
    | None -> None
    | Some o ->
       Some (LiquidWhy3.verdict ~where_:"the L11d.2 split VCs" o)
  in
  (* L11d.2: the split lane's verdict is reported but never upgrades the MM0
     artifact — they are different claims over different vocabularies. Only a
     refusal/unknown is a compiler verdict here; a missing engine is the
     structured skip `LiquidWhy3.verdict` already words. *)
  let split_verdict =
    match why3_split with
    | None -> None
    | Some o ->
       Some (LiquidWhy3.verdict ~where_:"the L11d.2 split VCs" o)
  in
  (* L11d.2: the split lane's verdict is reported but never upgrades the MM0
     artifact — they are different claims over different vocabularies. Only a
     refusal/unknown is a compiler verdict here; a missing engine is the
     structured skip `LiquidWhy3.verdict` already words. *)
  let split_verdict =
    match why3_split with
    | None -> None
    | Some o ->
       Some (LiquidWhy3.verdict ~where_:"the L11d.2 split VCs" o)
  in
  match check_module ~bound:[ "result" ] m with
  | Some msg -> Compiler_plugin.VerdictReject msg
  | None ->
     match totality m with
     | Some msg -> Compiler_plugin.VerdictReject msg
     | None ->
        (* A prover refusal outranks everything the syntactic pass found: the
           contract was parsed, total, and then *disproved*. *)
        let verdicts =
          List.filter_map (fun v -> v) [ prove_verdict; split_verdict ]
        in
        (match
           List.find_opt
             (function Compiler_plugin.VerdictReject _ -> true | _ -> false)
             verdicts
         with
         | Some v -> v
         | None -> Compiler_plugin.VerdictOk))
