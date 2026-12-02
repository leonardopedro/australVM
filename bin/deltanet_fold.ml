(* Translate the equations of a typed structural fold on a constructor
   spine. Only parameter reads can supply elements or the initial seed. *)
open Identifier
open Type
open Stages.Tast

exception Outside of string
let reject msg = raise (Outside msg)
let word = Integer (Signed, Width64)

let parameter_positions params =
  let positions = List.mapi (fun i (ValueParameter (name, _)) -> name, i) params in
  let module Names = IdentifierSet.IdentifierSet in
  if Names.cardinal (Names.of_list (List.map fst positions)) <> List.length params then
    reject "duplicate parameter name in the positional context";
  positions

let rec uncast_word = function
  | TCast (e, ty) when ty = word && TastUtil.get_type e = word -> uncast_word e
  | e -> e

let reads_param name ty e =
  match uncast_word e with
  | TParamVar (id, t) -> equal_identifier id name && equal_ty ty t
  | _ -> false

let local name ty = function
  | TLocalVar (id, t) -> equal_identifier id name && equal_ty ty t
  | _ -> false

type order = Fold_right | Fold_left

type fold = {
  empty : identifier;
  cons : identifier;
  head_field : identifier;
  tail_field : identifier;
  step : string;
  order : order;
}

let fold_cases operation self xs list_ty seed body =
  let arms = match body with
    | TBlock (_, TLetTmp (tmp, ty, read), TCase (_, TTemporary (use, t), arms, CasePlain))
      when equal_identifier tmp use && equal_ty ty list_ty && equal_ty t list_ty
           && reads_param xs list_ty read -> arms
    | _ -> reject "expected a case on the list parameter"
  in
  match List.partition (fun (TypedWhen (_, bindings, _)) -> bindings = []) arms with
  | [TypedWhen (empty, [], TReturn (_, base))],
    [TypedWhen (cons, fields, TReturn (_, result))]
    when reads_param seed word base ->
      let head_field, head, tail_field, tail =
        match List.partition (fun (TypedBinding f) -> f.ty = word) fields with
        | [TypedBinding h], [TypedBinding t] when equal_ty t.ty list_ty ->
            h.name, h.rename, t.name, t.rename
        | _ -> reject "expected one Int64 head and one recursive tail field"
      in
      let on_tail = function
        | TFuncall (id, _, [rest; z], ty, _) ->
            Id.equal_decl_id self id && ty = word && local tail list_ty rest && reads_param seed word z
        | _ -> false
      in
      let step, order, is_acc = match result with
        | TFuncall (id, _, [rest; update], ty, _)
          when Id.equal_decl_id self id && ty = word && local tail list_ty rest ->
            uncast_word update, Fold_left, reads_param seed word
        | _ -> result, Fold_right, on_tail
      in
      let meth, a, b = match step with
        | TMethodCall (meth, _, _, [a; b], ty, _) when ty = word -> meth, a, b
        | _ -> reject "expected a binary Int64 fold step"
      in
      let op = match operation meth with
        | Some op -> op
        | None -> reject "expected a resolved Int64 modular addition or subtraction"
      in
      let operands =
        if local head word a && is_acc b then "h, a"
        else if is_acc a && local head word b then "a, h"
        else reject "expected the head and the fold accumulator as step operands"
      in
      { empty; cons; head_field; tail_field; step = Printf.sprintf "%s(%s)" op operands; order }
  | _ -> reject "expected empty returning the seed and cons returning a binary fold step"

let lower operation entry (TypedModule (module_name, decls)) =
  let entry_name = make_ident entry in
  let is_entry = function
    | TFunction (_, Common.VisPublic, name, _, _, _, _, _, _) -> equal_identifier name entry_name
    | _ -> false
  in
  let public, rest = List.partition is_entry decls in
  let unions, workers = List.partition (function TUnion _ -> true | _ -> false) rest in
  match public, unions, workers with
  | [TFunction (_, _, _, ep, params, rt,
                TReturn (_, TFuncall (target, _, [spine; initial], call_ty, _)), _, [])],
    [TUnion (_, _, union_name, up, FreeUniverse, [_; _], _)],
    [TFunction (self, Common.VisPrivate, _, wp,
                [ValueParameter (xs, (NamedType (list_name, [], FreeUniverse) as list_ty));
                 ValueParameter (seed, seed_ty)], worker_rt, body, _, [])]
    when List.for_all (fun (ValueParameter (_, ty)) -> ty = word) params
         && List.for_all (fun ty -> ty = word) [rt; call_ty; seed_ty; worker_rt]
         && List.for_all (fun ps -> TypeParameters.typarams_size ps = 0) [ep; up; wp]
         && equal_module_name (source_module_name list_name) module_name
         && equal_identifier (original_name list_name) union_name
         && Id.equal_decl_id self target ->
      let fold = fold_cases operation self xs list_ty seed body in
      let names = List.map (fun (p, i) -> p, Printf.sprintf "arg%d" i) (parameter_positions params) in
      let signature = String.concat ", " (List.map (fun (_, n) -> n ^ ": Int64") names) in
      let unused = Hashtbl.of_seq (List.to_seq names) in
      let input e = match uncast_word e with
        | TParamVar (id, ty) when ty = word ->
            (match Hashtbl.find_opt unused id with
             | Some n -> Hashtbl.remove unused id; n
             | None -> reject "the Logos fold input requires each Int64 parameter exactly once")
        | _ -> reject "expected a public Int64 parameter for an element or seed"
      in
      let rec cells rev_heads = function
        | TUnionConstructor (ty, name, []) when equal_ty ty list_ty && equal_identifier name fold.empty ->
            (match fold.order with Fold_right -> List.rev rev_heads | Fold_left -> rev_heads)
        | TUnionConstructor (ty, name, fields) when equal_ty ty list_ty && equal_identifier name fold.cons ->
            (match List.assoc_opt fold.head_field fields, List.assoc_opt fold.tail_field fields with
             | Some h, Some t when List.length fields = 2 ->
                 cells (input h :: rev_heads) t
             | _ -> reject "constructor fields differ from the fold bindings")
        | _ -> reject "expected a finite constructor spine of the worker's union"
      in
      let seed_arg = input initial in
      let heads = cells [] spine in
      let list_arg = String.concat "" (List.map (Printf.sprintf "Tag101(%s, ") heads)
                     ^ "Tag100" ^ String.make (List.length heads) ')' in
      if Hashtbl.length unused <> 0 then reject "the Logos fold input has an unused parameter";
      Printf.sprintf
        "module body Fold is\n    function step(h: Int64, a: Int64): Int64 is return %s; end;\n    function main(%s): Int64 is return fold(step, %s, %s); end;\nend module body."
        fold.step signature seed_arg list_arg
  | _ -> reject "expected one public Int64 entry calling a private fold over a local binary union"
