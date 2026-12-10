(*
   Part of the Austral project, under the Apache License v2.0 with LLVM Exceptions.
   See LICENSE file for details.

   SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception

   UL1: the ultrafinitist profile gate. A module that declares

       pragma Liquid_Profile(Ultrafinitist);

   states that its refinement obligations are meant to live inside
   `U-SMK_{D,M,R,B}` (`docs/ULTRAFINITIST_LIQUID_COMPILER.md` §1), which is a
   *finite-carrier* profile: every carrier is a finite Cartesian or rational
   product space at an explicit horizon, and every decision procedure the plan
   relies on (A3's `decideGram`, the `2M` tent algebra of A4) is polynomial over
   that carrier. Two shapes are outside it, and they are exactly the two the
   decidability split names:

   1. **An unbounded carrier.** `List[T]` — the TRL sort of `docs/LIQUID.md`
      §2.1, and, in this language, any declared type that reaches itself through
      its own slots. A recursive carrier has no horizon: its length is not a
      function of `(D, M, R, B)`, so a formula over it is a statement about an
      arbitrarily long object and not about a finite one. A fixed extent is
      admissible: `Span[T, N]`, a record of spans, a scalar.

   2. **An unrestricted product.** `x * y` with *both* factors unknown. With one
      literal factor the term is a fixed scaling and stays inside the fragment;
      with two, the term ranges over a Diophantine set, which is the shape whose
      decision problem is undecidable (N1) — `U-SMK` decides Gram/PSD/rank
      queries and bounded-horizon arithmetic, not that.

   What this gate is **not**: it does not re-run `TotalityCheck`'s T1–T5 (they
   are checked for every contracted declaration already), and it says nothing
   about loops. Iteration and its budget are P1 ledger rows (`UL5`), and
   rejecting every `while` here would refuse the SIRK/PCNL kernels the profile
   exists for. The scope is the refinement language, which is where the two
   named shapes are written down.

   A module that does not declare the profile is left alone — the same posture
   `TotalityCheck` takes toward a function with no `Liquid_*` pragma: the gate
   never rejects code that did not opt in.

   The declaration is read from the *module's* pragmas, which is why
   {!Compiler_plugin.get_module_pragmas} threads them here: the typed AST
   carries per-declaration pragmas only, and the profile is a statement about
   the module.
*)

open Stages.Tast

(** The profile this gate enforces. Lower case, because a pragma's value is
    compared after trimming and case folding (the same normalization
    `HardwareBoundsGate` applies to a lane name). *)
let profile_name = "ultrafinitist"

(** The code every refusal from this gate carries. It is a type-level refusal
    of the module, not of a hardware SKU, so it is numbered beside the other
    lane/profile refusals rather than among `E6009`–`E6033`. *)
let refusal_code = "E6040"

let normalize (s : string) : string = String.lowercase_ascii (String.trim s)

(** Does this module declare the ultrafinitist profile?

    Any `Liquid_Profile(<value>)` whose value folds to {!profile_name} counts.
    A malformed or unknown profile is not this gate's business: `E6001`
    refuses a name that is neither a lane nor a profile, before the liquid pass
    runs, so this predicate only has to recognise its own name. *)
let declared (pragmas : Common.pragma list) : bool =
  List.exists
    (fun pragma ->
      match pragma with
      | Common.LiquidPragma (kind, value) ->
         normalize kind = "profile" && normalize value = profile_name
      | _ -> false)
    pragmas

(* ── carriers ───────────────────────────────────────────────────────────── *)

let decl_name (n : Identifier.identifier) : string = Identifier.ident_string n

let qident_name (q : Identifier.qident) : string =
  Identifier.qident_to_sident q |> Identifier.sident_name |> decl_name

(* ── the module's recursive types: the list-shaped carriers ─────────────── *)

(** Every type name a type mentions, however deeply applied. *)
let rec named_types (acc : string list) (t : Type.ty) : string list =
  match t with
  | Type.NamedType (q, args, _) ->
     List.fold_left named_types (qident_name q :: acc) args
  | Type.ReadRef (a, b) | Type.WriteRef (a, b) | Type.Span (a, b)
  | Type.SpanMut (a, b) ->
     List.fold_left named_types acc [ a; b ]
  | Type.FnPtr (args, result) ->
     List.fold_left named_types (named_types acc result) args
  | _ -> acc

(** The type names a declaration's slots mention.

    [TRecord]/[TUnion] are the only two forms that can hold a slot, and a
    recursive carrier has to go through one of them — a type alias is expanded
    at typing, so there is no third shape to look for. *)
let slot_types (decl : typed_decl) : string * Type.ty list =
  match decl with
  | TRecord (_, _, name, _, _, slots, _) ->
     (decl_name name, List.map (fun (Type.TypedSlot (_, t)) -> t) slots)
  | TUnion (_, _, name, _, _, cases, _) ->
     ( decl_name name,
       List.concat_map
         (fun (Stages.Linked.LCase (_, _, slots)) ->
           List.map (fun (Type.TypedSlot (_, t)) -> t) slots)
         cases )
  | _ -> ("", [])

(** The declared type names that can reach themselves, directly or through
    other declared types. This is the structural reading of "unbounded": a
    carrier whose extent is itself a carrier of the same type has no horizon,
    whatever the author called it. *)
let recursive_types (m : typed_module) : string list =
  let (TypedModule (_, decls)) = m in
  let graph : (string, string list) Hashtbl.t = Hashtbl.create 16 in
  List.iter
    (fun decl ->
      let name, types = slot_types decl in
      if name <> "" then
        let edges =
          List.concat_map (fun t -> named_types [] t) types
          |> List.sort_uniq String.compare
        in
        Hashtbl.replace graph name edges)
    decls;
  let reaches start : bool =
    let seen : (string, unit) Hashtbl.t = Hashtbl.create 16 in
    let rec go name =
      if name = start then true
      else if Hashtbl.mem seen name then false
      else begin
        Hashtbl.replace seen name ();
        match Hashtbl.find_opt graph name with
        | None -> false
        | Some succs -> List.exists go succs
      end
    in
    match Hashtbl.find_opt graph start with
    | None -> false
    | Some succs -> List.exists go succs
  in
  Hashtbl.fold (fun name _ acc -> if reaches name then name :: acc else acc) graph []
  |> List.sort String.compare

(* ── the two refusals ───────────────────────────────────────────────────── *)

(** An unbounded carrier inside a TRL type: the `List[T]` sort, or an
    application of one of the module's recursive types. Returns the carrier's
    spelling, so the diagnostic can name it. *)
let rec unbounded_carrier (recursive : string list) (ty : LiquidTypes.ty) : string option =
  match ty with
  | LiquidTypes.TySort (LiquidTypes.SList inner) ->
     Some ("List[" ^ LiquidTypes.string_of_sort inner ^ "]")
  | LiquidTypes.TySort _ -> None
  | LiquidTypes.TyApp (name, args, _) ->
     if List.mem name recursive then Some name
     else
       List.fold_left
         (fun found arg ->
           match found with
           | Some _ -> found
           | None ->
              (match arg with
               | LiquidTypes.TyArgTy ty -> unbounded_carrier recursive ty
               | LiquidTypes.TyArgIndex _ -> None))
         None args

(* The value an unknown term was written as, for the diagnostic. *)
let rendered (t : LiquidTypes.term) : string = LiquidTypes.string_of_term t

(** An unrestricted product: both factors unknown. A literal factor is a fixed
    scaling and is admitted; `TNeg`/parenthesised literals are folded first so
    `-1 * n` and `(2) * n` are not mistaken for products of unknowns. *)
let rec is_literal (t : LiquidTypes.term) : bool =
  match t with
  | LiquidTypes.TInt _ | LiquidTypes.TReal _ -> true
  | LiquidTypes.TNeg (inner, _) -> is_literal inner
  | _ -> false

let rec unrestricted_product (t : LiquidTypes.term) : (string * string) option =
  match t with
  | LiquidTypes.TMul (a, b, _) ->
     if is_literal a || is_literal b then
       (* A scaling: recurse into the unknown factor, because `2 * (x * y)` is
          still a product of two unknowns inside the scaling. *)
       (match unrestricted_product (if is_literal a then b else a) with
        | Some found -> Some found
        | None -> None)
     else Some (rendered a, rendered b)
  | LiquidTypes.TAdd (a, b, _) | LiquidTypes.TSub (a, b, _) ->
     (match unrestricted_product a with
      | Some found -> Some found
      | None -> unrestricted_product b)
  | LiquidTypes.TNeg (inner, _) -> unrestricted_product inner
  | LiquidTypes.TIf (c, a, b, _) ->
     (match unrestricted_product c with
      | Some found -> Some found
      | None ->
         (match unrestricted_product a with
          | Some found -> Some found
          | None -> unrestricted_product b))
  | LiquidTypes.TCall (_, args, _) ->
     List.fold_left
       (fun found arg ->
         match found with
         | Some _ -> found
         | None -> unrestricted_product arg)
       None args
  | LiquidTypes.TInt _ | LiquidTypes.TReal _ | LiquidTypes.TBool _
  | LiquidTypes.TVar _ -> None

(** The first condition in a formula that leaves the finite-carrier profile. *)
let rec refusal_of_formula (decl : string) (recursive : string list)
    (f : LiquidTypes.formula) : string option =
  let carrier ty =
    match unbounded_carrier recursive ty with
    | None -> None
    | Some written ->
       Some
         (Printf.sprintf
            "%s UF1 (A1): `%s` refines through `%s`, whose carrier is \
             unbounded. `U-SMK_{D,M,R,B}` is a finite-carrier profile — a \
             recursive (list-shaped) type has no horizon, so no `decideGram` \
             or `2M` tent obligation can be stated over it. A fixed extent is \
             admissible: `Span[T, N]`, a record of spans, or a scalar"
            refusal_code decl written)
  in
  let product (t : LiquidTypes.term) =
    match unrestricted_product t with
    | None -> None
    | Some (a, b) ->
       Some
         (Printf.sprintf
            "%s UF2 (A3/N1): `%s` multiplies two unknown values (`%s` * `%s`). \
             An unrestricted `Int * Int` ranges over a Diophantine set, which \
             is the undecidable shape the profile excludes; scale by a literal \
             instead (`2 * n`), which stays a fixed scaling"
            refusal_code decl a b)
  in
  let rec term (t : LiquidTypes.term) : string option =
    match product t with
    | Some msg -> Some msg
    | None ->
       (match t with
        | LiquidTypes.TAdd (a, b, _) | LiquidTypes.TSub (a, b, _)
        | LiquidTypes.TMul (a, b, _) ->
           (match term a with Some msg -> Some msg | None -> term b)
        | LiquidTypes.TNeg (a, _) -> term a
        | LiquidTypes.TIf (c, a, b, _) ->
           (match term c with
            | Some msg -> Some msg
            | None -> (match term a with Some msg -> Some msg | None -> term b))
        | LiquidTypes.TCall (_, args, _) ->
           List.fold_left
             (fun found arg -> match found with Some _ -> found | None -> term arg)
             None args
        | _ -> None)
  in
  match f with
  | LiquidTypes.FTrue _ | LiquidTypes.FFalse _ -> None
  | LiquidTypes.FNot (g, _) -> refusal_of_formula decl recursive g
  | LiquidTypes.FAnd (a, b, _) | LiquidTypes.FOr (a, b, _)
  | LiquidTypes.FImplies (a, b, _) ->
     (match refusal_of_formula decl recursive a with
      | Some msg -> Some msg
      | None -> refusal_of_formula decl recursive b)
  | LiquidTypes.FRel (_, a, b, _) ->
     (match term a with Some msg -> Some msg | None -> term b)
  | LiquidTypes.FType (e, ty, _) ->
     (match carrier ty with Some msg -> Some msg | None -> term e)

(** The first refusal across a declaration's own contracts, in pragma order. *)
let refusal_of_pragmas ~(is_known_type : string -> bool) (recursive : string list)
    (decl : string) (pragmas : Common.pragma list) : string option =
  let rec go = function
    | [] -> None
    | pragma :: rest ->
       (match pragma with
        | Common.LiquidPragma (kind_name, src) ->
           (* A malformed contract is `LiquidCheck.check_module`'s diagnostic,
              not this gate's: it runs first, so reaching here with an
              unparsable string cannot happen on a build that got this far.
              Checking the parse defensively keeps the gate callable on its
              own. *)
           (match LiquidTypes.contract_kind_of_string kind_name with
            | None -> go rest
            | Some kind ->
               (try
                  let contract =
                    LiquidParse.parse_contract ~is_known_type kind src
                  in
                  match contract.LiquidTypes.formula with
                  | None -> go rest
                  | Some f ->
                     (match refusal_of_formula decl recursive f with
                      | Some msg -> Some msg
                      | None -> go rest)
                with Failure _ -> go rest))
        | _ -> go rest)
  in
  go pragmas

(* ── entry point ────────────────────────────────────────────────────────── *)

(** The profile a module declares, or `None` when it declared none. Exposed so
    a test can state the inertness control without compiling anything. *)
let declared_of (pragmas : Common.pragma list) : string option =
  if declared pragmas then Some profile_name else None

(** Check a typed module against the profile its own pragmas declare. `None` is
    "no refusal" — either the module is outside the profile (nothing opt-in is
    ever rejected) or every contract it wrote stays inside the finite carrier. *)
let check ~(pragmas : Common.pragma list) (m : typed_module) : string option =
  if not (declared pragmas) then None
  else
    let (TypedModule (_, decls)) = m in
    let recursive = recursive_types m in
    let is_known_type name = List.mem name (LiquidTypes.declared_type_names m) in
    let rec go = function
      | [] -> None
      | decl :: rest ->
         let name, pragmas_of_decl =
           match decl with
           | TFunction (_, _, name, _, _, _, _, _, pragmas) ->
              (decl_name name, pragmas)
           | TForeignFunction (_, _, name, _, _, _, _, pragmas) ->
              (decl_name name, pragmas)
           | _ -> ("", [])
         in
         if name = "" then go rest
         else
           (match
              refusal_of_pragmas ~is_known_type recursive name pragmas_of_decl
            with
            | Some msg -> Some msg
            | None -> go rest)
    in
    go decls
