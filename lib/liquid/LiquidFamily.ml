(*
   Part of the Austral project, under the Apache License v2.0 with LLVM Exceptions.
   See LICENSE file for details.

   SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception

   PLAN_liquid_types.md L12.1: one immutable positive family with **explicit**
   index sorts, checked against its constructors and at its call sites.

   The fragment is opt-in through two pragmas, both read from the typed tree:

   - `pragma Liquid_Family(Index => "Int64 Nat")` on the family's measure
     function (e.g. `length`) declares that the measure's parameter is an
     immutable positive union indexed by `Nat`, whose one element slot has type
     `Int64`. The union must have exactly one constructor with no recursive
     field and one with exactly one recursive field plus one element field.
     The measure must read the constructors: `0` on the base case and
     `1 + length(tail)` on the step case. That is what ties the type-level
     length to the constructors rather than to a naming convention.

   - `pragma Liquid_Indexed(Index => "xs n")` on a function declares that its
     result carries the index of parameter `xs`, and that `n` names that index
     in the declaration's contracts (`Requires "xs : List[n]"`,
     `Ensures "result : List[n]"`). Typed annotations are checked against the
     declared family arity, and their index terms are elaborated by the
     existing `LiquidIndex` layer with resolved binder ids, so shadowing is
     visible as a different binder.

   The checker itself is deliberately small and structural: it does not add a
   second reducer. `case` arms get branch-local index bindings (the step
   constructor's tail index), a self-call on the constructor's own subterm is
   read as an induction hypothesis, and every `return` is compared with the
   expected index by `LiquidIndex.convert`. Anything it cannot read is a
   refusal, never a skip: a module that names a family has asked for this
   check.

   L12.2 adds dependent application (`Liquid_Indexed` with one bind per family
   parameter, a declared result index, call-site substitution), the explicit
   equality `Liquid_Eq` and the labelled abbreviation `Liquid_Assume`.

   L12.3 adds one inductive law: `Liquid_Law` states it, each constructor
   branch checks its own instance, the structural self-call is the induction
   hypothesis, and `Liquid_Rule` is an additional rewrite rule the derivation
   may apply. The derivation (goal, hypothesis, steps) is recorded in the
   evidence and replayed before the branch is accepted. A rule is *stated*, not
   proved; the evidence labels it.
*)

open Stages.Tast

module LI = LiquidIndex
module LT = LiquidTypes

exception Refuse of string

let refuse fmt = Printf.ksprintf (fun m -> raise (Refuse m)) fmt

let ident_name (n : Identifier.identifier) : string = Identifier.ident_string n

let qname (q : Identifier.qident) : string =
  Identifier.ident_string (Identifier.original_name q)

let decl_id (Id.DeclId n) = n

(* ── pragma strings ─────────────────────────────────────────────────────── *)

let words (s : string) : string list =
  String.split_on_char ' ' (String.trim s) |> List.filter (fun w -> w <> "")

let is_index_pragma = function
  | "Family" | "Indexed" | "Eq" | "Assume" | "Law" | "Rule" -> true
  | _ -> false

(** Split an explicit equality at its single `=`. A second `=` is not an
    orientation, it is a typo, and is refused rather than read one way. *)
let split_eq (s : string) : (string * string) option =
  match String.index_opt s '=' with
  | None -> None
  | Some i ->
     let lhs = String.sub s 0 i in
     let rhs = String.sub s (i + 1) (String.length s - i - 1) in
     if String.contains rhs '=' then None
     else Some (String.trim lhs, String.trim rhs)

let all_of_pragma (kind : string) (pragmas : Common.pragma list) : string list =
  List.filter_map
    (function
      | Common.LiquidPragma (k, src) when k = kind -> Some src
      | _ -> None)
    pragmas

let is_ident (s : string) : bool =
  s <> ""
  && (match s.[0] with 'a' .. 'z' | 'A' .. 'Z' | '_' -> true | _ -> false)
  && String.for_all
       (function 'a' .. 'z' | 'A' .. 'Z' | '0' .. '9' | '_' -> true | _ -> false)
       s

(** Every index name a declaration introduces: the `Liquid_Indexed` binders and
    the names an `Liquid_Assume` abbreviates. They are what `LiquidCheck`'s
    WF1 scope has to admit. Unvalidated on purpose: the declaration-level
    check reports the malformed pragma. *)
let index_names_of_pragmas (pragmas : Common.pragma list) : string list =
  List.concat_map
    (fun src ->
      String.split_on_char ',' src
      |> List.filter_map (fun part ->
             match words (String.trim part) with
             | [ _; index ] -> Some index
             | _ -> None))
    (all_of_pragma "Indexed" pragmas)
  @ List.filter_map
      (fun src ->
        match split_eq src with
        | Some (name, _) when is_ident name -> Some name
        | _ -> None)
      (all_of_pragma "Assume" pragmas)

let family_pragma (pragmas : Common.pragma list) : string option =
  List.find_map
    (function
      | Common.LiquidPragma ("Family", src) -> Some src
      | _ -> None)
    pragmas

let index_pragma (pragmas : Common.pragma list) : string option =
  List.find_map
    (function
      | Common.LiquidPragma ("Indexed", src) -> Some src
      | _ -> None)
    pragmas

let primitive_names =
  [ "Int8"; "Int16"; "Int32"; "Int64"; "Nat8"; "Nat16"; "Nat32"; "Nat64";
    "Bool"; "Float64" ]

(** Validate one pragma's argument string. This runs in `LiquidCheck` for every
    declaration, so a malformed declaration is a located pragma error. *)
let check_pragma (kind : string) (src : string) : (unit, string) result =
  match (kind, words src) with
  | "Family", [ elem; index ] ->
     if not (List.mem elem primitive_names) then
       Error
         (Printf.sprintf
            "L12.1: `%s` is not a primitive element type (known: %s)" elem
            (String.concat ", " primitive_names))
     else if index <> "Nat" then
       Error
         (Printf.sprintf
            "L12.1: `%s` is not an index sort this fragment reads (index sorts:\
             Nat)"
            index)
     else Ok ()
  | "Family", _ ->
     Error
       "L12.1: `Liquid_Family(Index => \"<element> <index>\")` takes exactly \
        two words"
  | "Indexed", _ ->
     let is_name s =
       s <> ""
       && (match s.[0] with 'a' .. 'z' | 'A' .. 'Z' | '_' -> true | _ -> false)
     in
     let pairs =
       String.split_on_char ',' src |> List.map (fun part -> words part)
     in
     if
       List.for_all
         (function [ param; index ] -> is_name param && is_name index | _ -> false)
         pairs
     then Ok ()
     else
       Error
         "L12.1: `Liquid_Indexed(Index => \"<parameter> <index-name>[, ...]\")` \
          names one identifier pair per bind"
  | "Eq", _ -> (
      match split_eq src with
      | Some (lhs, rhs) when lhs <> "" && rhs <> "" -> Ok ()
      | _ ->
         Error
           "L12.2: `Liquid_Eq(Index => \"<lhs> = <rhs>\")` takes one equality \
            with two non-empty sides")
  | "Assume", _ -> (
      match split_eq src with
      | Some (lhs, rhs) when rhs <> "" ->
         let is_name s =
           s <> ""
           && (match s.[0] with
               | 'a' .. 'z' | 'A' .. 'Z' | '_' -> true
               | _ -> false)
           && String.for_all
                (function
                  | 'a' .. 'z' | 'A' .. 'Z' | '0' .. '9' | '_' -> true
                  | _ -> false)
                s
         in
         if is_name lhs then Ok ()
         else
           Error
             "L12.2: `Liquid_Assume(Index => \"<name> = <term>\")` abbreviates \
              a name; an equality written the other way round has no \
              orientation this checker reads"
      | _ ->
         Error
           "L12.2: `Liquid_Assume(Index => \"<name> = <term>\")` takes one \
            equality with a name on the left")
  | "Law", _ -> (
      match split_eq src with
      | Some (lhs, rhs) when lhs <> "" && rhs <> "" -> Ok ()
      | _ ->
         Error
           "L12.3: `Liquid_Law(Index => \"<lhs> = <rhs>\")` takes one equality \
            with two non-empty sides")
  | "Rule", _ -> (
      match split_eq src with
      | Some (lhs, rhs) when lhs <> "" && rhs <> "" -> Ok ()
      | _ ->
         Error
           "L12.3: `Liquid_Rule(Index => \"<lhs> = <rhs>\")` takes one equality \
            with two non-empty sides")
  | _ -> Ok ()

(* ── typed-tree helpers ──────────────────────────────────────────────────── *)

let ty_name (t : Type.ty) : string option =
  match t with Type.NamedType (q, _, _) -> Some (qname q) | _ -> None

let primitive_of_ty (t : Type.ty) : string option =
  match t with
  | Type.Integer (Type.Signed, Type.Width8) -> Some "Int8"
  | Type.Integer (Type.Signed, Type.Width16) -> Some "Int16"
  | Type.Integer (Type.Signed, Type.Width32) -> Some "Int32"
  | Type.Integer (Type.Signed, Type.Width64) -> Some "Int64"
  | Type.Integer (Type.Unsigned, Type.Width8) -> Some "Nat8"
  | Type.Integer (Type.Unsigned, Type.Width16) -> Some "Nat16"
  | Type.Integer (Type.Unsigned, Type.Width32) -> Some "Nat32"
  | Type.Integer (Type.Unsigned, Type.Width64) -> Some "Nat64"
  | Type.Boolean -> Some "Bool"
  | Type.DoubleFloat | Type.SingleFloat -> Some "Float64"
  | _ -> None

let ty_is_family (name : string) (t : Type.ty) : bool = ty_name t = Some name

(** Typing hoists a `case` scrutinee (and an `if` condition) into a generated
    temporary, so `case xs of` types as
    `TBlock (TLetTmp (_t, xs), TCase (_t, ...))`; the statement walk follows
    that shape and so does the measure reader. *)
let rec spine_case (s : tstmt) : (texpr * typed_when list) option =
  match s with
  | TCase (_, e, whens, _) -> Some (e, whens)
  | TBlock (_, a, b) -> (
      match spine_case b with Some _ as r -> r | None -> spine_case a)
  | TLet (_, _, _, _, b) | TDestructure (_, _, _, _, b) -> spine_case b
  | _ -> None

let rec spine_return (s : tstmt) : texpr option =
  match s with
  | TReturn (_, e) -> Some e
  | TBlock (_, a, b) -> (
      match spine_return b with Some _ as r -> r | None -> spine_return a)
  | TLet (_, _, _, _, b) | TDestructure (_, _, _, _, b) -> spine_return b
  | _ -> None

let rec strip_cast (e : texpr) : texpr =
  match e with TCast (e', _) -> strip_cast e' | _ -> e

let int_literal (e : texpr) : int option =
  match strip_cast e with TIntConstant s -> int_of_string_opt s | _ -> None

let var_name (e : texpr) : string option =
  match strip_cast e with
  | TParamVar (n, _) | TLocalVar (n, _) | TTemporary (n, _) ->
     Some (ident_name n)
  | _ -> None

(** Every constructor binder a `case` arm introduces, anywhere in the body.
    A declaration-level contract that names one of these is using a branch
    binding outside the branch it belongs to. *)
let branch_binders (body : tstmt) : string list =
  let acc = ref [] in
  let bind (TypedBinding { name; rename; _ }) =
    acc := ident_name name :: ident_name rename :: !acc
  in
  let rec stmt (s : tstmt) =
    match s with
    | TSkip _ | TReturn _ | TInitialAssign _ | TLetTmp _ | TAssignTmp _
    | TAssign _ | TAssignVar _ | TDiscarding _ -> ()
    | TLet (_, _, _, _, b) -> stmt b
    | TDestructure (_, _, bs, _, b) ->
       List.iter bind bs;
       stmt b
    | TIf (_, _, a, b) -> stmt a; stmt b
    | TWhile (_, _, b) | TFor (_, _, _, _, b) -> stmt b
    | TBorrow { body; _ } -> stmt body
    | TBlock (_, a, b) -> stmt a; stmt b
    | TCase (_, _, whens, _) ->
       List.iter
         (fun (TypedWhen (_, bs, b)) ->
           List.iter bind bs;
           stmt b)
         whens
  in
  stmt body;
  !acc

(* ── recognition ─────────────────────────────────────────────────────────── *)

type fam = {
  f_name : string;
  f_measure : string;
  f_measure_id : int;
  f_union_id : int;
  f_elem : string;              (** the declared primitive element type *)
  f_base : string;
  f_step : string;
  f_recs : string list;         (** the step case's recursive slots, in field order *)
  f_payload : string;           (** the step case's element slot *)
}

let find_union (decls : typed_decl list) (name : string) :
    (int * Stages.Linked.linked_case list) option =
  List.find_map
    (function
      | TUnion (id, _, n, _, _, cases, _) when ident_name n = name ->
         Some (decl_id id, cases)
      | _ -> None)
    decls

let find_function (decls : typed_decl list) (name : string) :
    (int * Type.value_parameter list * Type.ty * tstmt *
     Common.pragma list) option =
  List.find_map
    (function
      | TFunction (id, _, n, _, params, rt, body, _, pragmas)
        when ident_name n = name ->
         Some (decl_id id, params, rt, body, pragmas)
      | _ -> None)
    decls

let recognize (decls : typed_decl list) : fam option =
  let measure =
    List.find_map
      (function
        | TFunction (id, _, n, _, params, _, _, _, pragmas) -> (
            match family_pragma pragmas with
            | Some src -> Some (decl_id id, ident_name n, params, src)
            | None -> None)
        | _ -> None)
      decls
  in
  match measure with
  | None -> None
  | Some (mid, measure, params, src) -> (
      match words src with
      | [ elem; _index ] -> (
          match params with
          | [ Type.ValueParameter (_, pty) ] -> (
              match ty_name pty with
              | None ->
                 refuse
                   "L12.1: the `Liquid_Family` measure `%s` must take one \
                    parameter of a union type"
                   measure
              | Some fam_name -> (
                  match find_union decls fam_name with
                  | None ->
                     refuse
                       "L12.1: `%s` measures `%s`, but this module declares no \
                        union of that name"
                       measure fam_name
                  | Some (uid, cases) ->
                      let slots_of (Stages.Linked.LCase (_, _, slots)) = slots in
                      let is_rec c =
                        List.exists
                          (fun (Type.TypedSlot (_, t)) -> ty_is_family fam_name t)
                          (slots_of c)
                      in
                      let payloads c =
                        List.filter
                          (fun (Type.TypedSlot (_, t)) ->
                            not (ty_is_family fam_name t))
                          (slots_of c)
                      in
                      let recs c =
                        List.filter
                          (fun (Type.TypedSlot (_, t)) ->
                            ty_is_family fam_name t)
                          (slots_of c)
                      in
                      let bases = List.filter (fun c -> not (is_rec c)) cases in
                      let steps = List.filter is_rec cases in
                      match (bases, steps) with
                      | [ base ], [ step ] -> (
                          let (Stages.Linked.LCase (_, bname, _)) = base in
                          let (Stages.Linked.LCase (_, sname, _)) = step in
                          match (payloads step, recs step) with
                          | [ Type.TypedSlot (pname, pty) ], (_ :: _ as rs) ->
                             (match primitive_of_ty pty with
                              | Some prim when prim = elem -> ()
                              | Some prim ->
                                 refuse
                                   "L12.1: `%s` declares element type `%s`, but \
                                    the `%s` constructor's `%s` slot is `%s`; \
                                    wrong element width for this family"
                                   measure elem (ident_name sname)
                                   (ident_name pname) prim
                              | None ->
                                 refuse
                                   "L12.1: `%s` declares a primitive element \
                                    type `%s`, but the `%s` constructor's `%s` \
                                    slot is not a primitive width"
                                   measure elem (ident_name sname)
                                   (ident_name pname));
                             Some
                               { f_name = fam_name; f_measure = measure;
                                 f_measure_id = mid; f_union_id = uid;
                                 f_elem = elem; f_base = ident_name bname;
                                 f_step = ident_name sname;
                                 f_recs =
                                   List.map
                                     (fun (Type.TypedSlot (r, _)) ->
                                       ident_name r)
                                     rs;
                                 f_payload = ident_name pname }
                          | _ ->
                             refuse
                               "L12.1: the `%s` constructor of `%s` must carry \
                                exactly one element slot and at least one \
                                recursive slot (`%s`); the initial family is a \
                                cons over one payload"
                               (ident_name sname) fam_name fam_name)
                      | [], _ ->
                         refuse
                           "L12.1: `%s` has no base constructor (one with no \
                            recursive field), so its index has no zero"
                           fam_name
                      | _, [] ->
                         refuse
                           "L12.1: `%s` has no step constructor (one with a \
                            field of its own type), so its index has no \
                            successor"
                           fam_name
                      | _ ->
                         refuse
                           "L12.1: `%s` has %d constructor(s) without and %d \
                            with a recursive field; the initial family has one \
                            of each"
                           fam_name (List.length bases) (List.length steps)))
          | _ ->
             refuse
               "L12.1: the `Liquid_Family` measure `%s` must take exactly one \
                family parameter"
               measure)
      | _ -> None)

(** The family table the annotation check reads. The declared family joins the
    builtins; a closed table with an explicitly declared addition, not "any
    type with a Nat argument". *)
let family_record (f : fam) : LI.family =
  { LI.name = f.f_name; params = [ LI.KNat ] }

(* ── the measure ─────────────────────────────────────────────────────────── *)

(** The type-level length is tied to the constructors here: the base arm must
    return literal `0`, and the step arm must return `1 + <measure>(<the case's
    own recursive binder>)`. A measure that reads something else is not this
    family's index, and the honest answer is a refusal rather than an
    assumption. *)
let check_measure (decls : typed_decl list) (f : fam) : unit =
  match find_function decls f.f_measure with
  | None ->
     refuse "L12.1: `%s` is declared as a measure but has no body" f.f_measure
  | Some (_, _, _, body, _) ->
     let whens =
       match spine_case body with
       | Some (_, whens) -> whens
       | None ->
          refuse
            "L12.1: `%s` must be a `case` on its family parameter so the \
             length is read from the constructors"
            f.f_measure
     in
     let arms =
       List.map
         (fun (TypedWhen (c, bindings, b)) -> (ident_name c, bindings, b))
         whens
     in
     (match List.find_opt (fun (c, _, _) -> c = f.f_base) arms with
      | Some (_, _, body) -> (
          match spine_return body with
          | Some e when int_literal e = Some 0 -> ()
          | Some _ ->
             refuse
               "L12.1: `%s`'s `%s` arm must return `0`; the base constructor \
                has index zero"
               f.f_measure f.f_base
          | None ->
             refuse "L12.1: `%s`'s `%s` arm never returns" f.f_measure f.f_base)
      | None -> refuse "L12.1: `%s` has no `%s` arm" f.f_measure f.f_base);
     match List.find_opt (fun (c, _, _) -> c = f.f_step) arms with
     | None -> refuse "L12.1: `%s` has no `%s` arm" f.f_measure f.f_step
     | Some (_, bindings, body) -> (
         (* `1` needs an `Int64` annotation to type, so the step arm usually
            binds it first (`let one: Int64 := 1;`). Only the spine to the
            return counts: a literal bound inside a nested branch is not the
            arm's one. *)
         let rec spine_ones (s : tstmt) : string list =
           match s with
           | TReturn _ -> []
           | TBlock (_, a, b) -> spine_ones a @ spine_ones b
           | TLet (_, _, _, _, b) -> spine_ones b
           | TInitialAssign (q, e) when int_literal e = Some 1 ->
              [ ident_name (Identifier.original_name q) ]
           | _ -> []
         in
         let ones = spine_ones body in
         let is_one e =
           int_literal e = Some 1
           || match var_name e with Some v -> List.mem v ones | None -> false
         in
         let tails =
           List.filter_map
             (fun (TypedBinding { ty; rename; _ }) ->
               if ty_is_family f.f_name ty then Some (ident_name rename)
               else None)
             bindings
         in
         let expected =
           match tails with
           | [ t ] -> Printf.sprintf "1 + %s(%s)" f.f_measure t
           | ts ->
              Printf.sprintf "1 + (%s)"
                (String.concat " + "
                   (List.map (fun t -> Printf.sprintf "%s(%s)" f.f_measure t) ts))
         in
         (* `trappingAdd` is flattened in either association, so a two-slot
            constructor's measure may be written `1 + (size(l) + size(r))` or
            `(1 + size(l)) + size(r)`; both are the same right-nested sum. *)
         let rec summands (e : texpr) : texpr list =
           match strip_cast e with
           | TMethodCall (_, q, _, [ a; b ], _, _) when qname q = "trappingAdd"
             ->
              summands a @ summands b
           | other -> [ other ]
         in
         match (tails, spine_return body) with
         | [], _ ->
            refuse
              "L12.1: the `%s` arm of `%s` binds no field of `%s`'s type"
              f.f_step f.f_measure f.f_name
         | _, None ->
            refuse "L12.1: `%s`'s `%s` arm never returns" f.f_measure f.f_step
         | ts, Some ret -> (
             let measured =
               match summands ret with
               | one :: rest when is_one one ->
                  let seen = ref [] in
                  let ok =
                    List.for_all
                      (fun e ->
                        match strip_cast e with
                        | TFuncall (_, fn, [ arg ], _, _)
                          when qname fn = f.f_measure -> (
                            match var_name arg with
                            | Some v
                              when List.mem v ts && not (List.mem v !seen) ->
                               seen := v :: !seen;
                               true
                            | _ -> false)
                        | _ -> false)
                      rest
                  in
                  ok && List.sort compare !seen = List.sort compare ts
               | _ -> false
             in
             if not measured then
               refuse
                 "L12.1: `%s`'s `%s` arm must return `%s` over the \
                  constructor's own recursive slot(s); anything else is not \
                  this family's length"
                 f.f_measure f.f_step expected))

(* ── the indexed functions ───────────────────────────────────────────────── *)

type bind = {
  b_param : string;  (** the family parameter this bind indexes *)
  b_index : string;  (** the index name it introduces *)
  b_pos : int;       (** its position in the declaration's parameters *)
}

(** An explicit equality `name = term`: the trusted abbreviation L12.2 admits
    for a non-definitional equality. Its term is already resolved to the
    declaration's index ids, so unfolding it is [LI.subst_var]. *)
type assume = { a_name : string; a_id : int; a_term : LI.t }

type indexed = {
  i_name : string;
  i_binds : bind list;
  i_params : Type.value_parameter list;
  i_ret_ty : Type.ty;
  i_id : int;
  mutable i_ids : (string * int) list;  (** every index name -> its id *)
  mutable i_assumes : assume list;
  mutable i_result : LI.t;  (** the declared result index, abbreviations unfolded *)
}

let position_of (name : string) (names : string list) : int option =
  let rec go i = function
    | [] -> None
    | x :: _ when x = name -> Some i
    | _ :: rest -> go (i + 1) rest
  in
  go 0 names

(** `Liquid_Indexed(Index => "xs n, ys m")`: one pair per family parameter the
    declaration indexes. Several binds are what makes the declared result
    index dependent on more than one argument. *)
let parse_binds ~(name : string) ~(params : Type.value_parameter list)
    (src : string) : bind list =
  let param_names =
    List.map (fun (Type.ValueParameter (n, _)) -> ident_name n) params
  in
  let binds =
    String.split_on_char ',' src
    |> List.map (fun part ->
           match words (String.trim part) with
           | [ p; i ] -> (p, i)
           | _ ->
              refuse
                "L12.2: `%s`'s `Liquid_Indexed` names a pair \"<parameter> \
                 <index-name>\" per bind"
                name)
  in
  List.iter
    (fun (p, i) ->
      if position_of p param_names = None then
        refuse
          "L12.2: `%s` declares the index of parameter `%s`, but it has no \
           such parameter"
          name p;
      if List.mem i param_names then
        refuse
          "L12.2: `%s` uses `%s` as an index name, but that is one of its \
           value parameters; an index term cannot capture a value binder"
          name i)
    binds;
  let names = List.map snd binds in
  List.iter
    (fun (_, i) ->
      if List.filter (fun j -> j = i) names |> List.length > 1 then
        refuse "L12.2: `%s` declares the index name `%s` twice" name i)
    binds;
  List.map
    (fun (p, i) ->
      { b_param = p; b_index = i;
        b_pos = (match position_of p param_names with Some n -> n | None -> 0) })
    binds

let indexed_of_pragmas ~(name : string) ~(id : int)
    ~(params : Type.value_parameter list) ~(rt : Type.ty)
    (pragmas : Common.pragma list) : indexed option =
  match index_pragma pragmas with
  | None -> None
  | Some src ->
     let binds = parse_binds ~name ~params src in
     Some
       { i_name = name; i_binds = binds; i_params = params; i_ret_ty = rt;
         i_id = id; i_ids = []; i_assumes = []; i_result = LI.lit 0 }

let indexed_functions (decls : typed_decl list) : indexed list =
  List.filter_map
    (function
      | TFunction (id, _, n, _, params, rt, _, _, pragmas) ->
         indexed_of_pragmas ~name:(ident_name n) ~id:(decl_id id) ~params ~rt
           pragmas
      | _ -> None)
    decls

(* ── the walk ────────────────────────────────────────────────────────────── *)

(** A rewrite rule as stated: two *normalized* patterns over the rule's own
    binder ids. Every `Var` in a pattern is a pattern variable (a rule has no
    other kind), so matching binds it. A rule is stated before it is used: it
    is a pragma on the declaration whose proof may apply it, and a rule no
    branch uses is refused. *)
type rule = {
  ru_src : string;  (** the stated text, which labels its steps *)
  ru_lhs : LI.t;
  ru_rhs : LI.t;
  ru_text : string;  (** canonical `lhs = rhs` for the evidence *)
  ru_cited : string option;
  (** the `mm0/pairing/full2.mm0` theorem this rule is an instance of, if any *)
  mutable ru_uses : int;
}

(** The law: two index terms over the declaration's binder ids, and the binder
    the proof inducts on. *)
type law = { la_lhs : LI.t; la_rhs : LI.t; la_ind : int }

type law_step = {
  st_side : string;  (** "lhs" or "rhs" *)
  st_rule : string;  (** "IH" or the rule's stated text *)
  st_dir : string;  (** "->" or "<-" *)
  st_before : string;  (** canonical term before the step *)
  st_after : string;  (** canonical term after the step *)
  st_after_t : LI.t;
}

(** One constructor branch's derivation: the obligation after the branch's
    fact, the induction hypothesis when the branch has the structural
    self-call, and the steps that close it. [replay_branch] re-applies the
    steps, so the record is a derivation rather than a transcript. *)
type law_branch = {
  lb_case : string;
  lb_lhs : LI.t;
  lb_rhs : LI.t;
  lb_ihs : (string * LI.t * LI.t) list;
  (** the induction hypotheses the step branch states, one per recursive
      slot (labelled `IH` for a single slot, `IH:<slot>` otherwise) *)
  lb_steps : law_step list;  (** oldest first *)
}

type ctx = {
  fam : fam;
  indexed : indexed list;
  decls : typed_decl list;
  is_known_type : string -> bool;
  mutable env : LI.env;
  mutable values : (string * string) list;
  mutable bindings : (string * LI.t) list;
  mutable facts : (int * LI.t) list;
  mutable dropped : (string * (int * LI.t)) list;
  mutable shadowed : string list;
  mutable fn : string;
  mutable param : string;
  mutable param_pos : int;
  mutable param_id : int;
  mutable params : string list;
  mutable index_ids : (string * int) list;
  mutable branch : string list;
  mutable rec_targets : (string * LI.t) list;
  mutable law : law option;
  mutable rules : rule list;
  mutable law_cases : int;  (** `case`s on the inducted parameter *)
  mutable law_branches : law_branch list;  (** newest first *)
  mutable returned : bool;
  mutable returns : int;
  mutable self_calls : int;
  mutable calls : int;
}

let resolve_value (ctx : ctx) (n : string) : string =
  let rec go n =
    match List.assoc_opt n ctx.values with
    | Some m when m <> n -> go m
    | _ -> n
  in
  go n

let lookup_binding (ctx : ctx) (n : string) : LI.t option =
  List.assoc_opt (resolve_value ctx n) ctx.bindings

(** Branch-local equalities are applied left to right; a fact is never kept
    after its arm ends (that is the scope rule this checker enforces). *)
let rec rewrite (facts : (int * LI.t) list) (t : LI.t) : LI.t =
  match facts with
  | [] -> t
  | (id, r) :: rest -> rewrite rest (LI.subst_var id r t)

let rewrite_ctx (ctx : ctx) (t : LI.t) : LI.t = rewrite ctx.facts t

(** Simultaneous substitution over resolved ids. Sequential [LI.subst_var]
    calls are *not* the same thing: replacing `m` with `n` and then `n` with a
    term would rewrite the replacement too. An index term has no inner
    binders, so a single pass is capture-free. *)
let rec subst_all (subs : (int * LI.t) list) (t : LI.t) : LI.t =
  match t.LI.node with
  | LI.Var id -> ( match List.assoc_opt id subs with Some r -> r | None -> t)
  | LI.Lit _ -> t
  | LI.Add (a, b) -> { t with LI.node = LI.Add (subst_all subs a, subst_all subs b) }
  | LI.NatSub (a, b) ->
     { t with LI.node = LI.NatSub (subst_all subs a, subst_all subs b) }
  | LI.Mod (a, b) -> { t with LI.node = LI.Mod (subst_all subs a, subst_all subs b) }
  | LI.Def (f, args) -> { t with LI.node = LI.Def (f, List.map (subst_all subs) args) }
  | LI.Machine (w, o, a, b) ->
     { t with LI.node = LI.Machine (w, o, subst_all subs a, subst_all subs b) }

let lit (n : int) : LI.t = LI.lit n

(** The index of a constructor's recursive fields: one plus their sum, built
    right-nested so a single-slot family keeps the `1 + t` shape a one-slot
    measure states. *)
let sum_indices (ts : LI.t list) : LI.t =
  match ts with
  | [] -> lit 0
  | t :: rest -> List.fold_left (fun acc t -> LI.add acc t) t rest

(** The index of an expression, or the reason it has none. This is the one
    place the family fragment reads syntax; `LiquidIndex.contract_term` reads
    the declaration-level terms, so there is no second normalizer. *)
let rec index_expr (ctx : ctx) (e : texpr) : (LI.t, string) result =
  match e with
  | TIntConstant s -> (
      match int_of_string_opt s with
      | Some n when n >= 0 -> Ok (lit n)
      | Some _ ->
         Error
           (Printf.sprintf
              "`%s` uses the negative literal `%s` where a natural index is \
               required"
              ctx.fn s)
      | None ->
         Error (Printf.sprintf "`%s` uses the literal `%s` as an index" ctx.fn s))
  | TTemporary (n, _) | TParamVar (n, _) | TLocalVar (n, _) -> (
      match lookup_binding ctx (ident_name n) with
      | Some t -> Ok t
      | None ->
         Error
           (Printf.sprintf
              "`%s` has no index in scope in `%s`; only the family parameter, \
               a `case` binder and a value bound from them are index-bearing"
              (ident_name n) ctx.fn))
  | TDeref e' | TCast (e', _) -> index_expr ctx e'
  | TMethodCall (_, q, _, [ a; b ], _, _) when qname q = "trappingAdd" -> (
      match (index_expr ctx a, index_expr ctx b) with
      | Ok x, Ok y -> Ok (LI.add x y)
      | Error m, _ | _, Error m -> Error m)
  | TMethodCall (_, q, _, [ a; b ], _, _) when qname q = "trappingSubtract" -> (
      match (index_expr ctx a, index_expr ctx b) with
      | Ok x, Ok y -> Ok (LI.nat_sub x y)
      | Error m, _ | _, Error m -> Error m)
  | TUnionConstructor (ty, c, fields) when ty_name ty = Some ctx.fam.f_name -> (
      let cname = ident_name c in
      if cname = ctx.fam.f_base then Ok (lit 0)
      else if cname = ctx.fam.f_step then
        let rec fields_of acc = function
          | [] -> Ok (List.rev acc)
          | r :: rest -> (
              match List.find_opt (fun (n, _) -> ident_name n = r) fields with
              | None ->
                 Error
                   (Printf.sprintf
                      "`%s` builds `%s` without its `%s` field; the step \
                       constructor's index is one plus the sum of its \
                       recursive fields' indices"
                      ctx.fn ctx.fam.f_step r)
              | Some (_, e') -> (
                  match index_expr ctx e' with
                  | Ok t -> fields_of (t :: acc) rest
                  | Error m -> Error m))
        in
        (match fields_of [] ctx.fam.f_recs with
         | Error m -> Error m
         | Ok ts -> Ok (LI.add (lit 1) (sum_indices ts)))
      else
        Error
          (Printf.sprintf "`%s` builds `%s`, which is not a constructor of `%s`"
             ctx.fn cname ctx.fam.f_name))
  (* L12.2 dependent application: the callee's declared result index is a term
     over its own bind ids, and the call site substitutes each actual's index
     for the bind at that parameter position. Substitution is over resolved
     ids, so a caller-side local with the same name cannot capture it. *)
  | TFuncall (_, f, args, _, _) -> (
      let fname = qname f in
      match List.find_opt (fun (i : indexed) -> i.i_name = fname) ctx.indexed with
      | None ->
         Error
           (Printf.sprintf
              "`%s` calls `%s` in an index position; only an `Liquid_Indexed` \
               function's result has a checked index"
              ctx.fn fname)
      | Some callee ->
         if List.length args <> List.length callee.i_params then
           Error
             (Printf.sprintf
                "`%s` calls `%s` with %d argument(s), but the declaration takes \
                 %d; a dependent call is substituted positionally"
                ctx.fn fname (List.length args) (List.length callee.i_params))
         else
           let rec actuals acc = function
             | [] -> Ok acc
             | (b : bind) :: rest -> (
                 match List.nth_opt args b.b_pos with
                 | None ->
                    Error
                      (Printf.sprintf
                         "`%s` cannot bind `%s`'s index: the call has no \
                          argument at position %d"
                         ctx.fn b.b_param b.b_pos)
                 | Some arg -> (
                     match index_expr ctx arg with
                     | Error m -> Error m
                     | Ok t ->
                        actuals
                          (( List.assoc b.b_index callee.i_ids,
                             t )
                          :: acc)
                          rest))
           in
           (match actuals [] callee.i_binds with
            | Error m -> Error m
            | Ok subs ->
               ctx.calls <- ctx.calls + 1;
               Ok (subst_all subs callee.i_result)))
  | _ ->
     Error
       (Printf.sprintf
          "`%s` uses an expression outside the family fragment (only \
           constructors, literals and index arithmetic are read)"
          ctx.fn)

let index_of_expr (ctx : ctx) (e : texpr) : LI.t =
  match index_expr ctx e with
  | Ok t -> t
  | Error m -> refuse "L12.1: %s" m

(** Every self-call in an expression must consume a proper subterm: the
    constructor binder this branch refined the parameter with. A shadowing
    binding changes the resolved index, which is why it is reported as such
    rather than as an ordinary index mismatch. *)
let check_self_call (ctx : ctx) (args : texpr list) : unit =
  ctx.self_calls <- ctx.self_calls + 1;
  match ctx.rec_targets with
  | [] ->
     refuse
       "L12.1: `%s` calls itself outside the `%s` constructor branch; a \
        recursive call is only read as that branch's induction hypothesis"
       ctx.fn ctx.fam.f_step
  | targets -> (
      let tail = String.concat "/" (List.map fst targets) in
      (* The induction hypothesis is stated for the case subject's own
         position: a dependent self-call may pass other arguments freely, but
         the subject's argument must be the constructor's subterm. *)
      match List.nth_opt args ctx.param_pos with
      | None ->
         refuse
           "L12.1: `%s` calls itself with %d argument(s); the case subject `%s` \
            is at position %d, so the call has no induction-hypothesis argument"
           ctx.fn (List.length args) ctx.param ctx.param_pos
      | Some arg ->
         let idx = match index_expr ctx arg with Ok t -> Some t | Error _ -> None in
         let same =
           match idx with
           | Some t ->
              List.exists
                (fun (_, mvar) -> LI.convert ctx.env t mvar = LI.Convertible)
                targets
           | None -> false
         in
         if not same then
           (match var_name arg with
            | Some v when List.mem v ctx.shadowed ->
               refuse
                 "L12.1: `%s`'s recursive call passes `%s`, a local binding \
                  that shadows the family binder in this branch; the family \
                  check resolves binders, so this is not the constructor's own \
                  subterm"
                 ctx.fn v
            | Some v ->
               refuse
                 "L12.1: `%s`'s recursive call passes `%s`, but the proper \
                  subterm of this branch is `%s`; an index induction hypothesis \
                  is only stated for the constructor's own field"
                 ctx.fn v tail
            | None ->
               refuse
                 "L12.1: `%s`'s recursive call passes a rebuilt value; no \
                  index induction hypothesis applies"
                 ctx.fn))

(** [check_expr] visits every expression the walk binds or returns so that a
    self-call cannot hide inside a constructor argument or a `let`
    initialiser. *)
let rec check_expr (ctx : ctx) (e : texpr) : unit =
  match e with
  | TFuncall (_, f, args, _, _) ->
     if qname f = ctx.fn then check_self_call ctx args
     else List.iter (check_expr ctx) args
  | TMethodCall (_, _, _, args, _, _) | TEmbed (_, _, args) ->
     List.iter (check_expr ctx) args
  | TVarMethodCall { args; _ } -> List.iter (check_expr ctx) args
  | TUnionConstructor (_, _, fields) | TRecordConstructor (_, fields) ->
     List.iter (fun (_, e') -> check_expr ctx e') fields
  | TCast (e', _) | TDeref e' | TNegation e'
  | TSlotAccessor (e', _, _) | TPointerSlotAccessor (e', _, _) ->
     check_expr ctx e'
  | TComparison (_, a, b) | TConjunction (a, b) | TDisjunction (a, b)
  | TArrayIndex (a, b, _) | TSpanIndex (a, b, _) ->
     check_expr ctx a;
     check_expr ctx b
  | TIfExpression (a, b, c) ->
     check_expr ctx a;
     check_expr ctx b;
     check_expr ctx c
  | _ -> ()

(* ── L12.3: one inductive law and the rewrite rules it may use ───────────── *)

let normalize_in (env : LI.env) (t : LI.t) : LI.t =
  (* An exhausted normalizer leaves the term as-is; [convert] reports the same
     exhaustion as [Unknown], which no branch accepts. *)
  try LI.normalize env t with LI.Exhausted _ -> t

let rec match_pattern ~(schematic : bool) (subs : (int * LI.t) list ref)
    (pat : LI.t) (t : LI.t) : bool =
  match (pat.node, t.node) with
  | LI.Var i, LI.Var j when not schematic ->
     (* A ground equation (the induction hypothesis) matches its own binders
        only; binding here is how an `n + m = m + n` hypothesis would match the
        goal's own addition. *)
     i = j
  | LI.Var _, _ when not schematic -> false
  | LI.Var id, _ -> (
      (* A schematic pattern binds its variables. *)
      match List.assoc_opt id !subs with
      | Some prev -> LI.canonical prev = LI.canonical t
      | None ->
         subs := (id, t) :: !subs;
         true)
  | LI.Lit x, LI.Lit y -> x = y
  | LI.Add (a, b), LI.Add (c, d)
  | LI.NatSub (a, b), LI.NatSub (c, d)
  | LI.Mod (a, b), LI.Mod (c, d) ->
     match_pattern ~schematic subs a c && match_pattern ~schematic subs b d
  | LI.Machine (w, o, a, b), LI.Machine (w', o', c, d) ->
     w = w' && o = o'
     && match_pattern ~schematic subs a c
     && match_pattern ~schematic subs b d
  | LI.Def (f, xs), LI.Def (g, ys) ->
     f = g
     && List.length xs = List.length ys
     && List.for_all2 (match_pattern ~schematic subs) xs ys
  | _ -> false

let instantiate (subs : (int * LI.t) list) (t : LI.t) : LI.t = subst_all subs t

(** One rewrite at the first (top-down, left-to-right) matching subterm. *)
let rec rewrite_once ~(schematic : bool) ~(pat : LI.t) ~(rep : LI.t) (t : LI.t) :
    LI.t option =
  let subs = ref [] in
  if match_pattern ~schematic subs pat t then Some (instantiate !subs rep)
  else
    match t.node with
    | LI.Add (a, b) -> (
        match rewrite_once ~schematic ~pat ~rep a with
        | Some a' -> Some { t with LI.node = LI.Add (a', b) }
        | None ->
           (match rewrite_once ~schematic ~pat ~rep b with
            | Some b' -> Some { t with LI.node = LI.Add (a, b') }
            | None -> None))
    | LI.NatSub (a, b) -> (
        match rewrite_once ~schematic ~pat ~rep a with
        | Some a' -> Some { t with LI.node = LI.NatSub (a', b) }
        | None ->
           (match rewrite_once ~schematic ~pat ~rep b with
            | Some b' -> Some { t with LI.node = LI.NatSub (a, b') }
            | None -> None))
    | LI.Mod (a, b) -> (
        match rewrite_once ~schematic ~pat ~rep a with
        | Some a' -> Some { t with LI.node = LI.Mod (a', b) }
        | None ->
           (match rewrite_once ~schematic ~pat ~rep b with
            | Some b' -> Some { t with LI.node = LI.Mod (a, b') }
            | None -> None))
    | LI.Machine (w, o, a, b) -> (
        match rewrite_once ~schematic ~pat ~rep a with
        | Some a' -> Some { t with LI.node = LI.Machine (w, o, a', b) }
        | None ->
           (match rewrite_once ~schematic ~pat ~rep b with
            | Some b' -> Some { t with LI.node = LI.Machine (w, o, a, b') }
            | None -> None))
    | LI.Def (f, args) ->
       let rec go acc = function
         | [] -> None
         | x :: rest -> (
             match rewrite_once ~schematic ~pat ~rep x with
             | Some x' -> Some { t with LI.node = LI.Def (f, List.rev_append acc (x' :: rest)) }
             | None -> go (x :: acc) rest)
       in
       go [] args
    | LI.Lit _ | LI.Var _ -> None

(** [schematic] says whether the equation's `Var`s are pattern variables (a
    stated rule) or the declaration's own binders (the induction hypothesis).
    Without the distinction an `n + m = m + n` hypothesis would match any
    addition, including the goal itself. *)
let equations (rules : rule list) ~(ihs : (string * LI.t * LI.t) list) :
    (string * LI.t * LI.t * bool) list =
  List.map (fun (label, a, b) -> (label, a, b, false)) ihs
  @ List.map (fun r -> ("rule:" ^ r.ru_src, r.ru_lhs, r.ru_rhs, true)) rules

(** Close [lhs = rhs] with the induction hypothesis and the declared rules.
    One step is a single rule application (either orientation) at the first
    matching subterm; steps are tried forward on both sides before backward,
    and a step that revisits a goal is skipped, so the derivation is finite and
    deterministic. Anything that does not close is a refusal, never a
    "probably". *)
let close_goal ~(env : LI.env) ~(rules : rule list)
    ~(ihs : (string * LI.t * LI.t) list) (lhs : LI.t) (rhs : LI.t) :
    (law_step list, string) result =
  let eqs = equations rules ~ihs in
  let lhs = ref (normalize_in env lhs) and rhs = ref (normalize_in env rhs) in
  let goal_id l r = LI.canonical l ^ " = " ^ LI.canonical r in
  let seen = ref [ goal_id !lhs !rhs ] in
  let steps = ref [] in
  let budget = ref 24 in
  let rec loop () : (law_step list, string) result =
    if LI.convert env !lhs !rhs = LI.Convertible then Ok (List.rev !steps)
    else if !budget = 0 then
      Error
        (Printf.sprintf "%s is not closed by the stated rules within the step \
                         budget (residual: %s)"
           (goal_id !lhs !rhs)
           (match LI.convert env !lhs !rhs with
            | LI.Different why -> why
            | LI.Unknown why -> "conversion unknown: " ^ why
            | LI.Convertible -> ""))
    else
      (* Forward orientations on both sides before any backward one. The
         backward half exists because a rule may be stated in the direction
         that avoids a second rule; trying it last keeps the derivation a
         reader can follow (the induction hypothesis first, then one rule). *)
      let sides =
        [ ("lhs", (fun () -> !lhs), fun t -> lhs := t);
          ("rhs", (fun () -> !rhs), fun t -> rhs := t) ]
      in
      let rec dir_loop = function
        | [] ->
           Error
             (Printf.sprintf
                "no stated rule or induction hypothesis applies to the \
                 residual goal `%s`"
                (goal_id !lhs !rhs))
        | dir :: dirs ->
           let rec side_loop = function
             | [] -> dir_loop dirs
             | (side, get, set) :: rest_sides ->
                let rec eq_loop = function
                  | [] -> side_loop rest_sides
                  | (label, a, b, schematic) :: rest ->
                     let pat, rep = if dir = "->" then (a, b) else (b, a) in
                     (match rewrite_once ~schematic ~pat ~rep (get ()) with
                      | None -> eq_loop rest
                      | Some raw ->
                         let t' = normalize_in env raw in
                         let before = get () in
                         let next =
                           if side = "lhs" then goal_id t' !rhs
                           else goal_id !lhs t'
                         in
                         if List.mem next !seen then eq_loop rest
                         else begin
                           seen := next :: !seen;
                           decr budget;
                           steps :=
                             { st_side = side; st_rule = label; st_dir = dir;
                               st_before = LI.canonical before;
                               st_after = LI.canonical t'; st_after_t = t' }
                             :: !steps;
                           set t';
                           loop ()
                         end)
                in
                eq_loop eqs
           in
           side_loop sides
      in
      dir_loop [ "->"; "<-" ]
  in
  loop ()

(** Re-apply a recorded derivation from its own goal. Each step must name a
    stated equation, must apply at the recorded side, and must produce the
    recorded term; the final pair must convert. A record that does not replay
    is a failure of the proof, not a formatting detail. *)
let replay_branch ~(env : LI.env) ~(rules : rule list) (b : law_branch) :
    (unit, string) result =
  let eqs = equations rules ~ihs:b.lb_ihs in
  let lhs = ref b.lb_lhs and rhs = ref b.lb_rhs in
  let rec go n = function
    | [] ->
       if LI.convert env !lhs !rhs = LI.Convertible then Ok ()
       else
         Error
           (Printf.sprintf "the replay ends at `%s = %s`, which does not convert"
              (LI.canonical !lhs) (LI.canonical !rhs))
    | (s : law_step) :: rest -> (
        match List.find_opt (fun (label, _, _, _) -> label = s.st_rule) eqs with
        | None ->
           Error
             (Printf.sprintf "step %d names `%s`, which the declaration does \
                              not state"
                n s.st_rule)
        | Some (_, a, b', schematic) ->
           let pat, rep = if s.st_dir = "->" then (a, b') else (b', a) in
           let current = if s.st_side = "lhs" then !lhs else !rhs in
           (match rewrite_once ~schematic ~pat ~rep current with
            | None ->
               Error
                 (Printf.sprintf
                    "step %d (`%s` %s) does not apply to `%s`" n s.st_rule
                    s.st_dir (LI.canonical current))
            | Some raw ->
               let t' = normalize_in env raw in
               if LI.canonical t' <> s.st_after then
                 Error
                   (Printf.sprintf
                      "step %d (`%s` %s) produces `%s`, but the record says \
                       `%s`"
                      n s.st_rule s.st_dir (LI.canonical t') s.st_after)
               else begin
                 if s.st_side = "lhs" then lhs := t' else rhs := t';
                 go (n + 1) rest
               end))
  in
  go 1 b.lb_steps

(** The source name of an index binder, for a diagnostic. Elaboration keeps
    ids and not names, which is what makes identity stable; a message for a
    person quotes the name the declaration wrote ([n]), never the module-wide
    id ([v1]), because the id moves with unrelated declarations. *)
let index_name (ctx : ctx) (id : int) : string option =
  List.find_map
    (fun (name, i) -> if i = id then Some name else None)
    ctx.index_ids


let reject_index (ctx : ctx) (what : string) (expected : LI.t)
    (actual : LI.t) : unit =
  let expected = rewrite_ctx ctx expected and actual = rewrite_ctx ctx actual in
  match LI.convert ctx.env actual expected with
  | LI.Convertible -> ()
  | _ -> (
      let dropped =
        List.find_map
          (fun (label, (id, r)) ->
            let e' = rewrite [ (id, r) ] expected in
            if LI.convert ctx.env (rewrite [ (id, r) ] actual) e' = LI.Convertible
            then Some label
            else None)
          ctx.dropped
      in
      match dropped with
      | Some label ->
         refuse
           "L12.1: `%s`'s %s needs the index equality `%s = %s`, which is only \
            justified inside %s; a branch equality does not survive its \
            `case`, so this check is outside its scope"
           ctx.fn what
             (LI.render_with (index_name ctx) expected)
             (LI.render_with (index_name ctx) actual)
             label
      | None ->
         refuse
           "L12.1: `%s`'s %s has index `%s`, but the declared index is `%s`; \
            the family check has no prover and an unknown obligation is not an \
            acceptance"
           ctx.fn what (LI.canonical actual) (LI.canonical expected))

(** The declaration-level annotations. An index term naming a binder that is
    only in scope inside a constructor branch is refused here: the pragma is
    declaration-level, so the branch binder is not in scope. *)
let parsed_contracts (ctx : ctx) (pragmas : Common.pragma list) :
    (LT.contract_kind * LT.formula) list =
  List.filter_map
    (fun p ->
      match p with
      | Common.LiquidPragma (kind, src) when kind = "Requires" || kind = "Ensures"
        ->
         let ckind = if kind = "Requires" then LT.KRequires else LT.KEnsures in
         (try
            let c =
              LiquidParse.parse_contract ~is_known_type:ctx.is_known_type ckind
                src
            in
            match c.LT.formula with
            | Some f -> Some (ckind, f)
            | None -> None
          with Failure msg ->
            refuse "L12.1: `%s`'s `Liquid_%s` does not parse: %s" ctx.fn kind msg)
      | _ -> None)
    pragmas

(** One index term's free names, checked against the three things a name can be
    here: an index binder of this declaration, a value parameter (which an
    index may not read — that is the ghost measurement of a value that may move),
    or a constructor binder (which is only in scope inside its branch). *)
let check_index_term ~(fn : string) ~(where : string)
    ~(ids : (string * int) list) ~(params : string list)
    ~(branch : string list) (t : LT.term) : unit =
  List.iter
    (fun v ->
      if List.mem_assoc v ids then ()
      else if List.mem v params then
        refuse
          "L12.1: `%s`'s `%s` names `%s`, a value parameter; an index term \
           cannot capture a runtime value, so a ghost measurement of a value \
           that may have moved is not read here"
          fn where v
      else if List.mem v branch then
        refuse
          "L12.1: `%s`'s `%s` names `%s`, a constructor binder; that binding is \
           only in scope inside its `case` branch, so a declaration-level \
           contract cannot use the branch's index equality"
          fn where v
      else
        refuse
          "L12.1: `%s`'s `%s` names `%s`, which is not in scope; the index \
           binders here are %s"
          fn where v
          (match ids with
           | [] -> "none"
           | _ -> String.concat ", " (List.map fst ids)))
    (LT.free_vars_term [] t)

let check_index_vars (ctx : ctx) (what : string) (t : LT.term) : unit =
  check_index_term ~fn:ctx.fn ~where:what ~ids:ctx.index_ids ~params:ctx.params
    ~branch:ctx.branch t

let check_family_ty (ctx : ctx) (what : string) (ty : LT.ty) : unit =
  match LI.family_of_ty ~families:[ family_record ctx.fam ] ty with
  | Error d -> refuse "L12.1: `%s`'s `%s`: %s" ctx.fn what (LI.string_of_diag d)
  | Ok (_, args) ->
     List.iter
       (function
         | LT.TyArgTy _ -> ()
         | LT.TyArgIndex i -> (
             check_index_vars ctx what i;
             try ignore (LI.contract_term ctx.env i)
             with LI.Contract_term why ->
               refuse "L12.1: `%s`'s `%s`: %s" ctx.fn what why))
       args

let check_formula (ctx : ctx) (f : LT.formula) : unit =
  let rec go = function
    | LT.FTrue _ | LT.FFalse _ -> ()
    | LT.FNot (g, _) -> go g
    | LT.FAnd (a, b, _) | LT.FOr (a, b, _) | LT.FImplies (a, b, _) ->
       go a;
       go b
    | LT.FRel (_, a, b, _) ->
       List.iter (check_index_vars ctx "relation") [ a; b ]
    | LT.FType (e, ty, _) -> (
        match e with
        | LT.TVar (v, _, _) when v = "result" || List.mem v ctx.params ->
           check_family_ty ctx "annotation" ty
        | LT.TVar (v, _, _) when List.mem v ctx.branch ->
           refuse
             "L12.1: `%s` annotates `%s`, a constructor binder; that binding is \
              only in scope inside its `case` branch"
             ctx.fn v
        | LT.TVar (v, _, _) ->
           refuse
             "L12.1: `%s` annotates `%s`, which is neither `result` nor one of \
              its parameters"
             ctx.fn v
        | _ ->
           refuse
             "L12.1: `%s`'s contract annotates an expression, not a \
              declaration binder"
             ctx.fn)
  in
  go f

(** Bind every family parameter to its (module-wide) index id. The declared
    result index is already elaborated in [analyze], so nothing is allocated
    here: two declarations must not share an id, or a call-site substitution
    could collide with the caller's own binder. *)
let set_params (ctx : ctx) (i : indexed) : unit =
  List.iter
    (fun (b : bind) ->
      match
        List.find_opt
          (fun (Type.ValueParameter (n, _)) -> ident_name n = b.b_param)
          i.i_params
      with
      | Some (Type.ValueParameter (_, ty))
        when ty_name ty = Some ctx.fam.f_name -> ()
      | Some (Type.ValueParameter (_, ty)) ->
         refuse
           "L12.1: `%s` declares parameter `%s` as a family parameter, but it \
            is not a `%s`"
           i.i_name b.b_param
           (match ty_name ty with Some n -> n | None -> ctx.fam.f_name)
      | None -> ())
    i.i_binds;
  if ty_name i.i_ret_ty <> Some ctx.fam.f_name then
    refuse
      "L12.1: `%s` declares a preserved `%s` index, but returns `%s`"
      i.i_name ctx.fam.f_name
      (match ty_name i.i_ret_ty with
       | Some n -> n
       | None -> "a value that is not a family");
  ctx.index_ids <- i.i_ids;
  ctx.param <-
    (match i.i_binds with b :: _ -> b.b_param | [] -> assert false);
  ctx.param_pos <-
    (match i.i_binds with b :: _ -> b.b_pos | [] -> 0);
  ctx.param_id <-
    (match i.i_binds with
     | b :: _ -> ( match List.assoc_opt b.b_index i.i_ids with Some id -> id | None -> 0)
     | [] -> 0);
  ctx.bindings <-
    List.map
      (fun (b : bind) ->
        ( b.b_param,
          LI.var
            (match List.assoc_opt b.b_index i.i_ids with Some id -> id | None -> 0) ))
      i.i_binds

let shadow (ctx : ctx) (name : string) : unit =
  if List.mem_assoc name ctx.bindings then ctx.shadowed <- name :: ctx.shadowed

let bind_value (ctx : ctx) (name : string) (e : texpr) : unit =
  shadow ctx name;
  match index_expr ctx e with
  | Ok t -> ctx.bindings <- (name, t) :: ctx.bindings
  | Error _ -> ()

(** One constructor branch's law obligation. The branch's own fact
    (`n = 0` in the base arm, `n = 1 + t` in the step arm) instantiates the
    law, and the structural self-call states the induction hypothesis
    (`n := t`). Both are read from the branch, never assumed: a step branch
    with no self-call has no hypothesis, and a step branch that closes without
    using it is refused, so the induction is load-bearing rather than
    decorative. *)
let check_law_branch (ctx : ctx) (l : law) ~(case : string)
    ~(had_self_call : bool) : law_branch =
  let lhs = normalize_in ctx.env (rewrite_ctx ctx l.la_lhs) in
  let rhs = normalize_in ctx.env (rewrite_ctx ctx l.la_rhs) in
  let single = List.length ctx.rec_targets = 1 in
  let ihs =
    List.map
      (fun (slot, tail) ->
        ( (if single then "IH" else "IH:" ^ slot),
          normalize_in ctx.env (LI.subst_var l.la_ind tail l.la_lhs),
          normalize_in ctx.env (LI.subst_var l.la_ind tail l.la_rhs) ))
      ctx.rec_targets
  in
  (match (ihs, had_self_call) with
   | (_ :: _), false ->
      refuse
        "L12.3: `%s`'s `%s` branch has no structural self-call, so the \
         induction hypothesis the law's step case needs is not stated"
        ctx.fn case
   | _ -> ());
  match close_goal ~env:ctx.env ~rules:ctx.rules ~ihs lhs rhs with
  | Error why ->
     refuse "L12.3: `%s`'s `%s` branch does not prove the law `%s = %s`: %s"
       ctx.fn case (LI.canonical l.la_lhs) (LI.canonical l.la_rhs) why
  | Ok steps ->
     (if
        ihs <> []
        && not
             (List.exists
                (fun s -> List.exists (fun (l, _, _) -> l = s.st_rule) ihs)
                steps)
      then
        refuse
          "L12.3: `%s`'s `%s` branch closes without the induction hypothesis, \
           so the stated law is not proved by induction on it"
          ctx.fn case);
     let b =
       { lb_case = case; lb_lhs = lhs; lb_rhs = rhs; lb_ihs = ihs;
         lb_steps = steps }
     in
     (match replay_branch ~env:ctx.env ~rules:ctx.rules b with
      | Ok () -> ()
      | Error why ->
         refuse
           "L12.3: `%s`'s recorded derivation for the `%s` branch does not \
            replay: %s"
           ctx.fn case why);
     List.iter
       (fun (s : law_step) ->
         match List.find_opt (fun r -> "rule:" ^ r.ru_src = s.st_rule) ctx.rules with
         | Some r -> r.ru_uses <- r.ru_uses + 1
         | None -> ())
       steps;
     b

let rec walk (ctx : ctx) ~(expected : LI.t) (s : tstmt) : unit =
  match s with
  | TSkip _ -> ()
  | TLet (_, _, name, _, b) ->
     shadow ctx (ident_name name);
     walk ctx ~expected b
  | TDestructure (_, _, _, e, b) ->
     check_expr ctx e;
     walk ctx ~expected b
  | TBlock (_, a, b) ->
     walk ctx ~expected a;
     walk ctx ~expected b
  | TLetTmp (id, _, e) ->
     check_expr ctx e;
     shadow ctx (ident_name id);
     ctx.values <-
       (ident_name id, (match var_name e with Some v -> resolve_value ctx v | None -> ident_name id))
       :: ctx.values;
     (match index_expr ctx e with
      | Ok t -> ctx.bindings <- (ident_name id, t) :: ctx.bindings
      | Error _ -> ())
  | TAssignTmp (id, e) ->
     check_expr ctx e;
     shadow ctx (ident_name id);
     (match index_expr ctx e with
      | Ok t -> ctx.bindings <- (ident_name id, t) :: ctx.bindings
      | Error _ -> ())
  | TInitialAssign (q, e) -> bind_value ctx (ident_name (Identifier.original_name q)) e
  | TReturn (_, e) ->
     check_expr ctx e;
     let actual = index_of_expr ctx e in
     ctx.returned <- true;
     ctx.returns <- ctx.returns + 1;
     reject_index ctx "return" expected actual
  | TIf (_, c, t, f) ->
     check_expr ctx c;
     walk ctx ~expected t;
     walk ctx ~expected f
  | TCase (_, scrutinee, whens, _) ->
     let subject =
       match var_name scrutinee with
       | Some n -> resolve_value ctx n
       | None ->
          refuse
            "L12.1: `%s` matches an expression the family checker cannot \
             resolve to its parameter"
            ctx.fn
     in
     if subject <> ctx.param then
       refuse
         "L12.1: `%s` matches `%s`, which is not its family parameter `%s`; an \
          index is preserved by matching the parameter's own constructors"
         ctx.fn subject ctx.param;
     List.iter
       (fun (TypedWhen (c, bindings, body)) ->
         let saved_bindings = ctx.bindings in
         let saved_facts = ctx.facts in
         let saved_shadowed = ctx.shadowed in
         let saved_targets = ctx.rec_targets in
         let cname = ident_name c in
         let label =
           Printf.sprintf "the `%s` branch of `%s`" cname ctx.fn
         in
         ctx.shadowed <- [];
         let calls_before = ctx.self_calls in
         (if cname = ctx.fam.f_base then begin
            ctx.rec_targets <- [];
            ctx.facts <- (ctx.param_id, lit 0) :: ctx.facts
          end
          else if cname = ctx.fam.f_step then
            let slots =
              List.filter_map
                (fun (TypedBinding { name; ty; rename }) ->
                  if ty_is_family ctx.fam.f_name ty then
                    Some (ident_name name, ident_name rename)
                  else None)
                bindings
            in
            (match slots with
             | [] ->
                refuse
                  "L12.1: the `%s` arm of `%s` binds no `%s` field; its \
                   successors have no subterm index"
                  ctx.fam.f_step ctx.fn ctx.fam.f_name
             | slots ->
                let targets =
                  List.map
                    (fun (slot, rename) ->
                      let env, m =
                        LI.bind ctx.env ~name:(rename ^ "_index") ~sort:LT.SNat
                      in
                      ctx.env <- env;
                      let mvar = LI.var m in
                      ctx.bindings <-
                        (rename, mvar) :: (slot, mvar) :: ctx.bindings;
                      ctx.values <-
                        (rename, rename) :: (slot, slot) :: ctx.values;
                      (rename, mvar))
                    slots
                in
                let sum = sum_indices (List.map snd targets) in
                ctx.facts <-
                  (ctx.param_id, LI.add (lit 1) sum) :: ctx.facts;
                ctx.rec_targets <- targets)
          else
            refuse
              "L12.1: `%s` matches the constructor `%s` of `%s`, which is \
               neither its base nor its step constructor"
              ctx.fn cname ctx.fam.f_name);
         walk ctx ~expected body;
         (match ctx.law with
          | Some l when subject = ctx.param ->
             ctx.law_cases <- ctx.law_cases + 1;
             ctx.law_branches <-
               check_law_branch ctx l ~case:cname
                 ~had_self_call:(ctx.self_calls > calls_before)
               :: ctx.law_branches
          | _ -> ());
         ctx.dropped <-
           List.map (fun f -> (label, f)) ctx.facts @ ctx.dropped;
         ctx.bindings <- saved_bindings;
         ctx.facts <- saved_facts;
         ctx.shadowed <- saved_shadowed;
         ctx.rec_targets <- saved_targets)
       whens
  | TBorrow _ ->
     refuse
       "L12.1: `%s` uses a borrow; the family fragment is over immutable values"
       ctx.fn
  | _ ->
     refuse
       "L12.1: `%s` uses a statement outside the family fragment (loops, \
        assignment and foreign calls are not part of it)"
       ctx.fn

let check_indexed (ctx : ctx) (i : indexed) ~(body : tstmt)
    ~(pragmas : Common.pragma list) ~(params : string list)
    ~(branch : string list) : unit =
  ctx.fn <- i.i_name;
  set_params ctx i;
  ctx.params <- params;
  ctx.branch <- branch;
  let contracts = parsed_contracts ctx pragmas in
  List.iter (fun (_, f) -> check_formula ctx f) contracts;
  walk ctx ~expected:i.i_result body;
  (* L12.3: the law must have been checked once per branch, and every rule the
     declaration stated must have been used. An induction that never happens
     and a rule nobody applies are both statements without a derivation. *)
  (match ctx.law with
   | None -> ()
   | Some _ ->
      if ctx.law_cases = 0 then
        refuse
          "L12.3: `%s` states a law but never `case`s on its family parameter \
           `%s`; the law has no constructor branches to check"
          i.i_name ctx.param;
      if List.length ctx.law_branches <> 2 then
        refuse
          "L12.3: `%s` states a law but its `case` produced %d branch(es); the \
           law is checked once per constructor, so both are needed"
          i.i_name (List.length ctx.law_branches));
  List.iter
    (fun (r : rule) ->
      if r.ru_uses = 0 then
        refuse
          "L12.3: `%s` states the rule `%s` but no branch uses it; a rule \
           that changes no step is not stated before a use"
          i.i_name r.ru_src)
    ctx.rules;
  if not ctx.returned then
    refuse
      "L12.1: `%s` is declared indexed but never returns a value; there is no \
       index to check"
      i.i_name

(* ── declaration elaboration (L12.2) ──────────────────────────────────────── *)

(** An env whose entries carry the ids this module allocated, so
    [LI.contract_term] resolves a name to *that* binder instead of allocating a
    fresh one. Two declarations never share an id, which is what makes a
    call-site substitution capture-free. *)
let env_of_ids ~(next_id : int) (ids : (string * int) list) : LI.env =
  let entries =
    List.map (fun (name, id) -> { LI.name; id; sort = LT.SNat; width = None }) ids
  in
  (* [next_id] is the module's allocation counter, so a branch binder
     allocated through this env can never collide with a declared index id. *)
  { LI.empty with LI.frames = [ entries ]; LI.next_id = next_id }

let parse_term (what : string) (fn : string) (src : string) : LT.term =
  try LiquidParse.parse_term_source src
  with Failure msg ->
    refuse "L12.2: `%s`'s %s does not parse: %s" fn what msg

(** The `Ensures "result : …"` annotation's type, when the declaration has
    one. Only the `result` binder counts; other `Ensures` formulas are checked
    for well-formedness elsewhere and do not define the result index. *)
let ensures_result_ty ~(is_known_type : string -> bool) ~(fn : string)
    (pragmas : Common.pragma list) : LT.ty option =
  List.find_map
    (fun p ->
      match p with
      | Common.LiquidPragma ("Ensures", src) -> (
          try
            let c = LiquidParse.parse_contract ~is_known_type LT.KEnsures src in
            match c.LT.formula with
            | Some (LT.FType (LT.TVar ("result", _, _), ty, _)) -> Some ty
            | _ -> None
          with Failure msg ->
            refuse "L12.1: `%s`'s `Liquid_Ensures` does not parse: %s" fn msg)
      | _ -> None)
    pragmas

(* ── cited index laws (L12.3) ───────────────────────────────────────────────
   A stated rule may reuse arithmetic instead of only asserting it: each entry
   is a `pub theorem` of `mm0/pairing/full2.mm0`, the audited Peano theory whose
   proof file `mm0-c` re-checks. `scripts/check-index-law-citations` holds this
   table to that artifact — the theorem must exist, be `pub`, and carry the
   statement written here — so the citation cannot drift into a neighbour.
   `mm0` is the artifact's spelling; `source` is the index fragment's, which is
   what the checker parses and matches against a stated rule. A rule that
   matches no entry is still legal, and is labelled `stated` rather than
   `cited`: the distinction is the trust the evidence reports, not an
   admission rule. *)
let cited_index_laws = [
  ( "mm0/pairing/full2.mm0#logos_index_shift",
    "teq (tadd (ts tz) (tadd v_a v_b)) (tadd v_a (tadd (ts tz) v_b))",
    "1 + (a + b) = a + (1 + b)" );
  ( "mm0/pairing/full2.mm0#logos_cnl_addcom",
    "teq (tadd v_a v_b) (tadd v_b v_a)",
    "a + b = b + a" );
  ( "mm0/pairing/full2.mm0#logos_cnl_addS1",
    "teq (tadd (ts v_a) v_b) (ts (tadd v_a v_b))",
    "(a + 1) + b = 1 + (a + b)" );
]

(* ── entry points ────────────────────────────────────────────────────────── *)

type law_report = {
  lr_law : string;  (** canonical `lhs = rhs` *)
  lr_ind : string;  (** the index name inducted on *)
  lr_param : string;  (** the value parameter it measures *)
  lr_branches : law_branch list;  (** oldest first *)
}

type function_report = {
  r_name : string;
  r_binders : string;  (** `xs:n,ys:m` *)
  r_result : string;  (** canonical declared result index *)
  r_assumes : (string * string) list;  (** name, canonical term *)
  r_law : law_report option;
  r_rules : (string * string option * int) list;
  (** canonical rule, its citing theorem, its uses *)
  r_returns : int;
  r_self_calls : int;
  r_calls : int;
}

type summary = {
  s_module : string;
  s_fam : fam;
  s_functions : function_report list;
}

let analyze (m : typed_module) : (summary option, string) result =
  let (TypedModule (mod_name, decls)) = m in
  try
    match recognize decls with
    | None -> Ok None
    | Some fam ->
       (* The fragment is one family per module, and a foreign declaration has
          no body to check: both are refusals rather than silent skips, since
          a module that names a family has asked for the check. *)
       List.iter
         (fun d ->
           match d with
           | TFunction (_, _, n, _, _, _, _, _, pragmas)
             when family_pragma pragmas <> None && ident_name n <> fam.f_measure
             ->
              refuse
                "L12.1: `%s` declares a second family; this fragment checks one \
                 family with one measure per module"
                (ident_name n)
           | TForeignFunction (_, _, n, _, _, _, _, pragmas)
             when family_pragma pragmas <> None || index_pragma pragmas <> None
                  || all_of_pragma "Eq" pragmas <> []
                  || all_of_pragma "Assume" pragmas <> []
                  || all_of_pragma "Law" pragmas <> []
                  || all_of_pragma "Rule" pragmas <> []
             ->
              refuse
                "L12.1: `%s` is a foreign function; `Liquid_Family`, \
                 `Liquid_Indexed`, `Liquid_Eq`, `Liquid_Assume`, \
                 `Liquid_Law` and `Liquid_Rule` describe an Austral \
                 definition"
                (ident_name n)
           | TFunction (_, _, n, _, _, _, _, _, pragmas)
             when index_pragma pragmas = None
                  && (all_of_pragma "Eq" pragmas <> []
                      || all_of_pragma "Assume" pragmas <> [])
             ->
              (* The motive of an equality is the declared result index, so an
                 equality on a declaration without one has nothing to
                 transport and is refused instead of ignored. *)
              refuse
                "L12.2: `%s` declares an index equality but no \
                 `Liquid_Indexed` binder; the equality has no motive to \
                 transport"
                (ident_name n)
           | TFunction (_, _, n, _, _, _, _, _, pragmas)
             when index_pragma pragmas = None
                  && (all_of_pragma "Law" pragmas <> []
                      || all_of_pragma "Rule" pragmas <> []) ->
              (* A law is stated over the declaration's index binders, and a
                 rule rewrites those indices; without `Liquid_Indexed` the
                 names have no binder to be a statement about. *)
              refuse
                "L12.3: `%s` declares a law but no `Liquid_Indexed` binder; a \
                 law is stated over the declaration's index binders"
                (ident_name n)
           | _ -> ())
         decls;
       check_measure decls fam;
       let indexed = indexed_functions decls in
       if indexed = [] then
         refuse
           "L12.1: `%s` declares a family but no function opts in with \
            `Liquid_Indexed`; the family's index is not tied to any call site"
           fam.f_name;
       let is_known_type n = List.mem n (LT.declared_type_names m) in
       (* One id space for the whole module: a substitution at a call site is
          then capture-free by construction, and a same-named local in the
          caller is a different binder. *)
       let next = ref 0 in
       let alloc () =
         let id = !next in
         incr next;
         id
       in
       let check_one (i : indexed) : function_report =
         let (_, params, _rt, body, pragmas) =
           match find_function decls i.i_name with
           | Some f -> f
           | None ->
              refuse "L12.1: `%s` is declared indexed but has no body" i.i_name
         in
         let param_names =
           List.map
             (fun (Type.ValueParameter (n, _)) -> ident_name n)
             params
         in
         let branch = branch_binders body in
         (* The pragma's orientation and shape are validated before anything is
            elaborated, so a reversed equality reads as an orientation error
            rather than as a missing binder. *)
         List.iter
           (function
             | Common.LiquidPragma ("Assume", src) -> (
                 match check_pragma "Assume" src with
                 | Ok () -> ()
                 | Error e -> refuse "%s" e)
             | _ -> ())
           pragmas;
         let assume_srcs =
           List.filter_map
             (function
               | Common.LiquidPragma ("Assume", src) -> (
                   match split_eq src with
                   | Some (n, term) -> Some (n, term)
                   | None -> None)
               | _ -> None)
             pragmas
         in
         List.iter
           (fun (n, _) ->
             if List.exists (fun (b : bind) -> b.b_index = n) i.i_binds then
               refuse
                 "L12.2: `%s` declares `%s` both as an index binder and as an \
                  equality assumption"
                 i.i_name n;
             if List.mem n param_names then
               refuse
                 "L12.2: `%s`'s equality assumption for `%s` captures a value \
                  parameter; an index term cannot name a runtime value"
                 i.i_name n)
           assume_srcs;
         let bind_ids = List.map (fun b -> (b.b_index, alloc ())) i.i_binds in
         let assume_ids = List.map (fun (n, _) -> (n, alloc ())) assume_srcs in
         (* A rule's pattern variables get ids from the same module-wide
            space, so a pattern can never be the same binder as a declared
            index by accident. They are allocated before the declaration's env
            is built, which is what keeps a branch binder above them. *)
         let rule_srcs = all_of_pragma "Rule" pragmas in
         let rule_names =
           List.map
             (fun src ->
               match split_eq src with
               | None -> assert false
               | Some (lhs, rhs) ->
                  let names =
                    List.sort_uniq compare
                      (LT.free_vars_term [] (parse_term "rule" i.i_name lhs)
                       @ LT.free_vars_term [] (parse_term "rule" i.i_name rhs))
                  in
                  (src, List.map (fun n -> (n, alloc ())) names))
             rule_srcs
         in
         i.i_ids <- bind_ids @ assume_ids;
         let env = env_of_ids ~next_id:!next i.i_ids in
         let check_term where t =
           check_index_term ~fn:i.i_name ~where ~ids:i.i_ids
             ~params:param_names ~branch t
         in
         let elab what (t : LT.term) : LI.t =
           check_term what t;
           try LI.contract_term env t
           with LI.Contract_term why ->
             refuse "L12.2: `%s`'s %s: %s" i.i_name what why
         in
         let make_term what (src : string) : LI.t =
           elab what (parse_term what i.i_name src)
         in
         let assumes =
           List.map
             (fun ((n, src), (_, id)) ->
               let what = Printf.sprintf "equality of `%s`" n in
               { a_name = n; a_id = id;
                 a_term = make_term what src })
             (List.combine assume_srcs assume_ids)
         in
         i.i_assumes <- assumes;
         (* L12.3's rules. Each is schematic over its own pattern variables and
            must be *stated* to be used: a rule the conversion already decides
            changes nothing, so it is refused rather than carried along. A
            rule with no law has no derivation to take part in. *)
         if rule_srcs <> [] && all_of_pragma "Law" pragmas = [] then
           refuse
             "L12.3: `%s` states a rewrite rule but no `Liquid_Law`; a rule is \
              stated for the derivation that uses it"
             i.i_name;
         (* The citation table, elaborated once per declaration: a rule is an
            instance of a theorem when its two sides match the theorem's,
            under the same schematic matcher the derivation uses. An equality
            is symmetric, so either orientation is the same theorem. *)
         let citations =
           (* Only a declaration that states a rule needs the table; building it
              allocates the citation's own binder ids, which a declaration
              without rules should not pay for. *)
           if rule_srcs = [] then [] else
           List.map
             (fun (name, _mm0, src) ->
               match split_eq src with
               | None -> assert false
               | Some (lhs, rhs) ->
                  let lt = parse_term "citation" i.i_name lhs in
                  let rt = parse_term "citation" i.i_name rhs in
                  let names =
                    List.sort_uniq compare
                      (LT.free_vars_term [] lt @ LT.free_vars_term [] rt)
                  in
                  let ids = List.map (fun n -> (n, alloc ())) names in
                  let cenv = env_of_ids ~next_id:!next ids in
                  let elab t =
                    try LI.contract_term cenv t
                    with LI.Contract_term why ->
                      refuse
                        "L12.3: the citation `%s` does not elaborate: %s"
                        name why
                  in
                  (name, elab lt, elab rt))
             cited_index_laws
         in
         let cites a b =
           List.find_map
             (fun (name, cl, cr) ->
               (* One shared binding set across the two sides: a citation's
                  variables must mean the same term on both sides of the rule. *)
               let one (lhs, rhs) =
                 let shared = ref [] in
                 let ms p q = match_pattern ~schematic:true shared p q in
                 ms lhs a && ms rhs b
               in
               if one (cl, cr) || one (cr, cl) then Some name else None)
             citations
         in
         let rules =
           List.map
             (fun (src, ids) ->
               match split_eq src with
               | None -> assert false
               | Some (lhs, rhs) ->
                  let renv = env_of_ids ~next_id:!next ids in
                  let elab t =
                    try LI.contract_term renv t
                    with LI.Contract_term why ->
                      refuse "L12.3: `%s`'s rule `%s` does not elaborate: %s"
                        i.i_name src why
                  in
                  let a = normalize_in env (elab (parse_term "rule" i.i_name lhs)) in
                  let b = normalize_in env (elab (parse_term "rule" i.i_name rhs)) in
                  (match LI.convert renv a b with
                   | LI.Convertible ->
                      refuse
                        "L12.3: `%s`'s rule `%s` is already decided by the \
                         definitional conversion; a rule that changes nothing \
                         is not stated before a use"
                        i.i_name src
                   | LI.Unknown why ->
                      refuse
                        "L12.3: `%s`'s rule `%s` exceeded the conversion budget \
                         (%s); unknown is not a rule"
                        i.i_name src why
                   | LI.Different _ -> ());
                  { ru_src = src; ru_lhs = a; ru_rhs = b;
                    ru_text = LI.canonical a ^ " = " ^ LI.canonical b;
                    ru_cited = cites a b;
                    ru_uses = 0 })
             rule_names
         in
         (* L12.3's law. It is stated over the declaration's index binders,
            must concern the binder the `case` inducts on, and must not be a
            definitional equality: one of those needs no induction and is
            L12.2's `Liquid_Eq`. *)
         let law =
           match all_of_pragma "Law" pragmas with
           | [] -> None
           | [ src ] -> (
               match split_eq src with
               | None -> assert false
               | Some (lhs, rhs) ->
                  let l = make_term "law" lhs in
                  let r = make_term "law" rhs in
                  let ind =
                    match i.i_binds with
                    | b :: _ -> (
                        match List.assoc_opt b.b_index i.i_ids with
                        | Some id -> id
                        | None -> 0)
                    | [] -> 0
                  in
                  if not (LI.occurs ind l || LI.occurs ind r) then
                    refuse
                      "L12.3: `%s`'s law `%s = %s` does not mention `%s`, the \
                       binder its `case` inducts on; a law about another index \
                       is not this induction"
                      i.i_name (LI.canonical l) (LI.canonical r)
                      (match i.i_binds with b :: _ -> b.b_index | [] -> "?");
                  (match LI.convert env l r with
                   | LI.Convertible ->
                      refuse
                        "L12.3: `%s`'s law `%s = %s` is already decided by the \
                         definitional conversion, so there is nothing to prove \
                         by induction; a definitional equality is L12.2's \
                         `Liquid_Eq`"
                        i.i_name (LI.canonical l) (LI.canonical r)
                   | LI.Unknown why ->
                      refuse
                        "L12.3: `%s`'s law `%s = %s` exceeded the conversion \
                         budget (%s); unknown is not a statement this proof \
                         can carry"
                        i.i_name (LI.canonical l) (LI.canonical r) why
                   | LI.Different _ -> ());
                  Some { la_lhs = l; la_rhs = r; la_ind = ind })
           | many ->
              refuse
                "L12.3: `%s` states %d laws; one declaration proves one law, \
                 because a second statement would have no derivation of its \
                 own"
                i.i_name (List.length many)
         in
         (* The checked half of L12.2's equality: `Eq` is decided by the
            shared conversion, so a pair that needs symbolic arithmetic is
            refused rather than assumed. *)
         List.iter
           (fun src ->
             match split_eq src with
             | None -> ()
             | Some (lhs, rhs) -> (
                 let l = make_term "equality" lhs in
                 let r = make_term "equality" rhs in
                 let mentions t =
                   List.exists (fun (_, id) -> LI.occurs id t) i.i_ids
                 in
                 if not (mentions l || mentions r) then
                   refuse
                     "L12.2: `%s`'s `Liquid_Eq` is `%s = %s`, which mentions \
                      none of its index binders; an equality outside the \
                      indices is not part of this transport"
                     i.i_name (LI.canonical l) (LI.canonical r);
                 match LI.convert env l r with
                 | LI.Convertible -> ()
                 | LI.Different _ ->
                    refuse
                      "L12.2: `%s`'s equality `%s = %s` is not definitional; a \
                       symbolic arithmetic identity is a proof rule or a \
                       lemma, not a definitional equality — state it as \
                       `Liquid_Assume` if it is to be trusted"
                      i.i_name (LI.canonical l) (LI.canonical r)
                 | LI.Unknown _ ->
                    refuse
                      "L12.2: `%s`'s equality `%s = %s` exceeded the conversion \
                       budget; unknown is not checked"
                      i.i_name (LI.canonical l) (LI.canonical r)))
           (all_of_pragma "Eq" pragmas);
         (* The declared result index. A single bind defaults to its own index;
            several binders make the index dependent and it must be written. *)
         let declared =
           match ensures_result_ty ~is_known_type ~fn:i.i_name pragmas with
           | Some ty -> (
               match LI.family_of_ty ~families:[ family_record fam ] ty with
               | Error d ->
                  refuse "L12.1: `%s`'s `annotation`: %s" i.i_name
                    (LI.string_of_diag d)
               | Ok (_, args) -> (
                   match
                     List.find_map
                       (function
                         | LT.TyArgIndex t -> Some t
                         | LT.TyArgTy _ -> None)
                       args
                   with
                   | Some t -> elab "annotation" t
                   | None ->
                      refuse
                        "L12.2: `%s`'s `Ensures` annotates `result` with a `%s` \
                         that carries no index"
                        i.i_name fam.f_name))
           | None -> (
               match i.i_binds with
               | [ b ] -> LI.var (List.assoc b.b_index i.i_ids)
               | _ ->
                  refuse
                    "L12.2: `%s` declares %d index binders, so its result index \
                     must be written explicitly (`Ensures \"result : %s[...]\"`)"
                    i.i_name (List.length i.i_binds) fam.f_name)
         in
         (* Unfold exactly the abbreviations the declared index mentions. An
            abbreviation nothing uses is refused: an equality that changes
            nothing is a decoration, not a transport. *)
         let used = List.map (fun a -> (a, ref 0)) assumes in
         let rec fix fuel t =
           if fuel = 0 then t
           else
             let changed = ref false in
             let t' =
               List.fold_left
                 (fun acc ((a : assume), count) ->
                   if LI.occurs a.a_id acc then begin
                     incr count;
                     changed := true;
                     LI.subst_var a.a_id a.a_term acc
                   end
                   else acc)
                 t used
             in
             if !changed then fix (fuel - 1) t' else t'
         in
         let result = fix (4 * (List.length assumes + 1)) declared in
         List.iter
           (fun ((a : assume), count) ->
             if !count = 0 then
               refuse
                 "L12.2: `%s` declares the equality `%s = %s` but its result \
                  index does not mention `%s`; an explicit equality that \
                  changes nothing is refused"
                 i.i_name a.a_name (LI.canonical a.a_term) a.a_name)
           used;
         i.i_result <- result;
         let ctx =
           { fam; indexed; decls; is_known_type; env;
             values = []; bindings = []; facts = []; dropped = [];
             shadowed = []; fn = ""; param = ""; param_pos = 0; param_id = 0;
             params = []; index_ids = []; branch = []; rec_targets = [];
             law; rules; law_cases = 0; law_branches = [];
             returned = false;
             returns = 0; self_calls = 0; calls = 0 }
         in
         check_indexed ctx i ~body ~pragmas ~params:param_names ~branch;
         { r_name = i.i_name;
           r_binders =
             String.concat ","
               (List.map (fun (b : bind) -> b.b_param ^ ":" ^ b.b_index)
                  i.i_binds);
           r_result = LI.canonical result;
           r_assumes = List.map (fun a -> (a.a_name, LI.canonical a.a_term)) assumes;
           r_law =
             (match law with
              | None -> None
              | Some l ->
                 Some
                   { lr_law = LI.canonical l.la_lhs ^ " = " ^ LI.canonical l.la_rhs;
                     lr_ind =
                       (match i.i_binds with b :: _ -> b.b_index | [] -> "?");
                     lr_param =
                       (match i.i_binds with b :: _ -> b.b_param | [] -> "?");
                     lr_branches = List.rev ctx.law_branches });
           r_rules = List.map (fun r -> (r.ru_text, r.ru_cited, r.ru_uses)) rules;
           r_returns = ctx.returns;
           r_self_calls = ctx.self_calls;
           r_calls = ctx.calls }
       in
       let functions = List.map check_one indexed in
       Ok
         (Some
            { s_module = Identifier.mod_name_string mod_name;
              s_fam = fam; s_functions = functions })
  with Refuse msg -> Error msg

let check_module (m : typed_module) : string option =
  match analyze m with Ok _ -> None | Error msg -> Some msg

(** Deterministic evidence, in the same line-oriented convention as the split
    and descent pilots. Every number is an observation of the checker; none of
    it is a proof. *)
let evidence (m : typed_module) : string =
  match analyze m with
  | Ok (Some s) ->
     let f = s.s_fam in
     let b = Buffer.create 512 in
     let line fmt =
       Printf.ksprintf (fun x -> Buffer.add_string b (x ^ "\n")) fmt
     in
     line "# liquid family evidence (L12.1)";
     line "module: %s" s.s_module;
     line "family: %s element=%s index=Nat measure=%s" f.f_name f.f_elem
       f.f_measure;
     line "constructor: %s index=0 [checked]" f.f_base;
     (match f.f_recs with
      | [ r ] ->
         line "constructor: %s index=1+%s payload=%s recursive=%s [checked]"
           f.f_step r f.f_payload r
      | rs ->
         line "constructor: %s index=1+(%s) payload=%s recursive=%s [checked]"
           f.f_step (String.concat "+" rs) f.f_payload (String.concat "," rs));
     line "measure: %s %s => 0 [checked]" f.f_measure f.f_base;
     (match f.f_recs with
      | [ r ] ->
         line "measure: %s %s => 1+%s(%s) [checked]" f.f_measure f.f_step
           f.f_measure r
      | rs ->
         line "measure: %s %s => 1+(%s) [checked]" f.f_measure f.f_step
           (String.concat " + "
              (List.map (fun r -> f.f_measure ^ "(" ^ r ^ ")") rs)));
     List.iter
       (fun (r : function_report) ->
         line
           "indexed: %s binders=%s result=%s returns=%d self-calls=%d \
            indexed-calls=%d [checked: preserves]"
           r.r_name r.r_binders r.r_result r.r_returns r.r_self_calls
           r.r_calls;
         List.iter
           (fun (name, term) ->
             line "assume: %s %s = %s [trusted: unfolds in the result index]"
               r.r_name name term)
           r.r_assumes;
         (* L12.3. The branches and the steps are the derivation the checker
            replayed; the rule lines say which stated rules took part. *)
         (match r.r_law with
          | None -> ()
          | Some l ->
             line "law: %s %s [induction on %s over %s]" r.r_name l.lr_law
               l.lr_ind l.lr_param;
             List.iter
               (fun (b : law_branch) ->
                 line
                   "law-branch: %s case=%s goal=%s = %s ih=%s steps=%d \
                    verdict=convertible"
                   r.r_name b.lb_case (LI.canonical b.lb_lhs)
                   (LI.canonical b.lb_rhs)
                   (match b.lb_ihs with
                    | [] -> "none"
                    | [ (_, a, c) ] ->
                       LI.canonical a ^ " = " ^ LI.canonical c
                    | ihs ->
                       String.concat ","
                         (List.map
                            (fun (label, a, c) ->
                              label ^ ":" ^ LI.canonical a ^ " = "
                              ^ LI.canonical c)
                            ihs))
                   (List.length b.lb_steps);
                 List.iter
                   (fun (s : law_step) ->
                     line "law-step: %s case=%s %s %s %s %s => %s" r.r_name
                       b.lb_case s.st_side s.st_rule s.st_dir s.st_before
                       s.st_after)
                   b.lb_steps)
               l.lr_branches);
         List.iter
           (fun (text, cited, uses) ->
             line "law-rule: %s %s [%s, %d use]" r.r_name text
               (match cited with
                | Some name -> "cited " ^ name
                | None -> "stated")
               uses)
           r.r_rules)
       s.s_functions;
     Buffer.contents b
  | _ -> ""

let dump_evidence (m : typed_module) : unit =
  match Sys.getenv_opt "AUSTRAL_LIQUID_FAMILY_EVIDENCE" with
  | None -> ()
  | Some path ->
     let ev = evidence m in
     if ev <> "" then begin
       let oc = open_out path in
       output_string oc ev;
       close_out oc
     end
