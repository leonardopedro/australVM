(* L13.1: reflect one admitted index contract into the open arithmetic pair the
   Logos reducer and the MM0 Peano theory both interpret. The subject is the
   compiler's typed pragma, resolved with [LiquidIndex]'s binder identities —
   not the contract text — so a renamed parameter or a swapped operand changes
   the reflected subject instead of passing for the old one.

   Output is one tab-separated line per fact, so the replay script reads the
   reflection rather than re-deriving it:
     binder  <id>  <name>  <bound>   the natural index and the stated cap
     lhs     <canonical>   <logos>   the typed term and its Logos spelling
     rhs     <canonical>   <logos>
     max     <lhs> <rhs>             largest value under the cap (Int64 embedding)
     profile natural-add
     verdict <convertible | different: … | unknown: …>

   Exit 0 convertible, 4 a different pair, 5 unknown (budget exhausted),
   3 outside the admitted fragment, 1 a compiler error, 2 usage. *)

open Identifier
open Stages.Tast

exception Outside of string

let int64 = Type.Integer (Type.Signed, Type.Width64)

(** The cap the first natural-number fixture states. A bound above it is not
    this profile: the whole point of the cap is that the reducer's modular
    `Add64` and the Peano theory's `+` agree on every input it admits. *)
let profile_cap = 1024

let param_name (Type.ValueParameter (n, ty)) = (ident_string n, ty)

let ordered_bound = function
  | LiquidTypes.FRel (LiquidTypes.RLe, LiquidTypes.TVar (name, _, _),
                      LiquidTypes.TInt (z, _), _) ->
      Some (name, z)
  | _ -> None

let equality = function
  | LiquidTypes.FRel (LiquidTypes.REq, a, b, _) -> Some (a, b)
  | _ -> None

(** One `Requires` formula of the shape `n <= cap && lhs == rhs`, in either
    conjunct order. Anything else is outside the fragment, not a goal to
    interpret charitably. *)
let split_contract = function
  | LiquidTypes.FAnd (a, b, _) -> (
      match (ordered_bound a, equality b) with
      | Some (n, cap), Some (lhs, rhs) -> (n, cap, lhs, rhs)
      | _ -> (
          match (ordered_bound b, equality a) with
          | Some (n, cap), Some (lhs, rhs) -> (n, cap, lhs, rhs)
          | _ ->
              raise
                (Outside
                   "expected `n <= <cap> && <lhs> == <rhs>` (a bound and one equality)")))
  | _ ->
      raise
        (Outside "expected `n <= <cap> && <lhs> == <rhs>` (a bound and one equality)")

let rec render (names : (int * string) list) (t : LiquidIndex.t) : string =
  match t.LiquidIndex.node with
  | LiquidIndex.Lit n -> string_of_int n
  | LiquidIndex.Var id -> (
      match List.assoc_opt id names with
      | Some name -> name
      | None -> raise (Outside (Printf.sprintf "no source name for binder %d" id)))
  | LiquidIndex.Add (a, b) ->
      Printf.sprintf "(%s + %s)" (render names a) (render names b)
  | _ -> raise (Outside "the reflected pair left the natural-addition profile")

let rec maximum ~bound (t : LiquidIndex.t) : int =
  match t.LiquidIndex.node with
  | LiquidIndex.Lit n -> n
  | LiquidIndex.Var _ -> bound
  | LiquidIndex.Add (a, b) -> maximum ~bound a + maximum ~bound b
  | _ -> raise (Outside "the reflected pair left the natural-addition profile")

let reflect (TypedModule (_, decls)) entry =
  match decls with
  | [TFunction (_, Common.VisPublic, name, typarams, params, _, _, _, pragmas)]
    when equal_identifier name (make_ident entry)
         && TypeParameters.typarams_size typarams = 0 ->
      let params = List.map param_name params in
      let env = ref LiquidIndex.empty and names = ref [] in
      List.iter
        (fun (n, ty) ->
          if ty = int64 then begin
            let env', id = LiquidIndex.bind !env ~name:n ~sort:LiquidTypes.SNat in
            env := env';
            names := (id, n) :: !names
          end)
        params;
      let names = List.rev !names in
      let contract =
        List.find_map
          (function
            | Common.LiquidPragma (kind, src)
              when LiquidTypes.contract_kind_of_string kind = Some LiquidTypes.KRequires ->
                Some src
            | _ -> None)
          pragmas
      in
      let src =
        match contract with
        | Some src -> src
        | None -> raise (Outside "expected one Liquid_Requires contract")
      in
      let parsed = LiquidParse.parse_contract_exn "Requires" src in
      let formula =
        match parsed.LiquidTypes.formula with
        | Some f -> f
        | None -> raise (Outside "the contract carries no formula")
      in
      let bound_name, cap, lhs, rhs = split_contract formula in
      if Z.sign cap < 0 then raise (Outside "the bound is negative (an index is natural)");
      if not (Z.fits_int cap) then raise (Outside "the bound does not fit the host integer");
      let cap = Z.to_int cap in
      if cap > profile_cap then
        raise
          (Outside
             (Printf.sprintf "the bound %d exceeds this profile's cap %d" cap profile_cap));
      (match List.find_map (fun (id, n) -> if n = bound_name then Some id else None) names with
       | Some _ -> ()
       | None ->
           raise
             (Outside
                (Printf.sprintf "the bound names `%s`, which is not an Int64 parameter"
                   bound_name)));
      let lhs, rhs =
        try (LiquidIndex.contract_term !env lhs, LiquidIndex.contract_term !env rhs)
        with LiquidIndex.Contract_term why -> raise (Outside why)
      in
      (!env, bound_name, cap, names, lhs, rhs)
  | _ ->
      raise
        (Outside
           "expected one public function (no type parameters) with a Requires contract")

let () =
  let budget = ref LiquidIndex.default_budget in
  let rec scan = function
    | [] -> []
    | "--max-steps" :: n :: rest ->
        let steps =
          try int_of_string n with Failure _ -> prerr_endline "bad --max-steps"; exit 2
        in
        budget := { LiquidIndex.default_budget with max_steps = steps };
        scan rest
    | a :: rest -> a :: scan rest
  in
  match scan (Array.to_list Sys.argv) with
  | [_; "view"; aui; aum; entry] -> (
      try
        let builtins = Compiler.cenv Compiler.empty_compiler in
        let source = Compiler.TwoFileModuleSource {
          int_filename = aui; int_code = In_channel.with_open_bin aui In_channel.input_all;
          body_filename = aum; body_code = In_channel.with_open_bin aum In_channel.input_all;
        } in
        let _, p = Compiler.prepare_module ~after_typing:Totality.check_module builtins source in
        let env, bound_name, cap, names, lhs, rhs = reflect p.prepared_typed entry in
        let status = LiquidIndex.convert ~budget:!budget env lhs rhs in
        let binder_id =
          match List.find_map (fun (id, n) -> if n = bound_name then Some id else None) names with
          | Some id -> id
          | None -> -1
        in
        Printf.printf "binder\t%d\t%s\t%d\n" binder_id bound_name cap;
        Printf.printf "lhs\t%s\t%s\n" (LiquidIndex.canonical lhs) (render names lhs);
        Printf.printf "rhs\t%s\t%s\n" (LiquidIndex.canonical rhs) (render names rhs);
        Printf.printf "max\t%d\t%d\n" (maximum ~bound:cap lhs) (maximum ~bound:cap rhs);
        Printf.printf "profile\tnatural-add\n";
        Printf.printf "verdict\t%s\n" (LiquidIndex.string_of_status status);
        match status with
        | LiquidIndex.Convertible -> exit 0
        | LiquidIndex.Different _ -> exit 4
        | LiquidIndex.Unknown _ -> exit 5
      with
      | Outside message -> prerr_endline message; exit 3
      | LiquidIndex.Contract_term message -> prerr_endline message; exit 3
      | Failure message -> prerr_endline message; exit 3
      | Error.Austral_error error ->
          prerr_endline (Error.render_error_to_plain error); exit 1)
  | _ ->
      prerr_endline
        "usage: deltanet_reflect_conversion view [--max-steps N] MODULE.aui MODULE.aum ENTRY";
      exit 2
