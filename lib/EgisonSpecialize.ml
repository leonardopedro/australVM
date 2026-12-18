(*
   Part of the Austral project, under the Apache License v2.0 with LLVM Exceptions.
   See LICENSE file for details.

   SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
*)
(* PLAN_egison.md E6: worker/wrapper specialization of the generated rule
   modules' trivial field-accessor helpers at their call sites.

   The rule modules under `stdlib/egison/rules/` are emitted by
   `scripts/egison-gen`. Their `rowLeft`/`rowRight`/`streamRowLeft`/
   `streamRowRight`/`streamReach` helpers are one-expression field reads on a
   borrowed cursor, but the cursor's record fields are private to the rule
   module, so a caller cannot write the read itself. Specializing the call
   site replaces the call with the helper's own typed field read, which was
   already typechecked and linearity-checked in the rule module. Only those
   generated modules' helpers are candidates; every other function is left
   alone, and the pass is opt-in (`--egison-specialize`), so the default
   lowering is unchanged. *)

open Stages.Tast
open Identifier
open Id
open Type
open TypeBindings
open Env
open EnvTypes

(* A helper is a single return of a field read through a pointer/reference
   parameter: `return cursor->slot;`, typed as
   `TReturn (_, TDeref (TPointerSlotAccessor (TParamVar cursor, slot, ty)))`. *)
let accessor_of_body (body: tstmt) (param: identifier): (identifier * ty) option =
  let rec go stmt scoped_rename =
    match stmt with
    | TReturn (_, TDeref (TPointerSlotAccessor (TParamVar (name, _), slot, ref_ty))) ->
       if equal_identifier name param then Some (slot, ref_ty) else None
    | TReturn (_, TDeref (TPointerSlotAccessor (TLocalVar (name, _), slot, ref_ty))) ->
       (match scoped_rename with
        | Some rename when equal_identifier name rename -> Some (slot, ref_ty)
        | _ -> None)
    | TReturn (_, TPointerSlotAccessor (TParamVar (name, _), slot, ref_ty)) ->
       if equal_identifier name param then Some (slot, ref_ty) else None
    | TReturn (_, TPointerSlotAccessor (TLocalVar (name, _), slot, ref_ty)) ->
       (match scoped_rename with
        | Some rename when equal_identifier name rename -> Some (slot, ref_ty)
        | _ -> None)
    | TBorrow { original; rename; body; _ } ->
       if equal_identifier original param then
         go body (Some rename)
       else
         None
    | TBlock (_, _, rest) -> go rest scoped_rename
    | _ -> None
  in
  go body None

(* Is this a function declaration from a generated rule module? *)
let is_generated_rule_function (env: env) (decl_id: decl_id): bool =
  match Env.get_decl_by_id env decl_id with
  | Some (Function { mod_id; _ }) ->
     let module_name = mod_name_string (Env.module_name_from_id env mod_id) in
     let prefix = "Egison.Rules." in
     String.length module_name >= String.length prefix
     && String.sub module_name 0 (String.length prefix) = prefix
  | _ -> false

(* Look up the one-parameter, trivial-field-read shape for a callee. *)
let accessor_of_decl (env: env) (decl_id: decl_id):
    (identifier list * identifier * ty) option =
  if not (is_generated_rule_function env decl_id) then
    None
  else
    match Env.get_decl_by_id env decl_id with
    | Some (Function { typarams; value_params; body; _ }) ->
       (* Region parameters are erased by monomorphization; only a single
          value parameter is a candidate, and the body must be the plain field
          read. Type parameters are substituted from the call's bindings. *)
       let has_only_regions =
         List.for_all
           (fun tp -> TypeParameter.typaram_universe tp = RegionUniverse)
           (TypeParameters.typarams_as_list typarams)
       in
       (match (has_only_regions, value_params, body) with
        | (true,
           [ValueParameter (name, _ty)],
           Some body) ->
           (match accessor_of_body body name with
            | Some (slot, ref_ty) -> Some ([name], slot, ref_ty)
            | None -> None)
        | _ -> None)
    | _ -> None

let rec specialize_expr (env: env) (expr: texpr): texpr =
  let recurse = specialize_expr env in
  match expr with
  | TFuncall (decl_id, qname, [arg], rt, substs) ->
     (* Inline a generated accessor helper when its shape matches. *)
     (match accessor_of_decl env decl_id with
      | Some (_params, slot, ref_ty) ->
         let ref_ty = replace_variables substs ref_ty in
         TDeref (TPointerSlotAccessor (recurse arg, slot, ref_ty))
      | None ->
         TFuncall (decl_id, qname, [recurse arg], rt, substs))
  | TFuncall (decl_id, qname, args, rt, bindings) ->
     TFuncall (decl_id, qname, List.map recurse args, rt, bindings)
  | TDeref inner -> TDeref (recurse inner)
  | TPointerSlotAccessor (base, slot, ty) ->
     TPointerSlotAccessor (recurse base, slot, ty)
  | TSlotAccessor (base, slot, ty) -> TSlotAccessor (recurse base, slot, ty)
  | TCast (inner, ty) -> TCast (recurse inner, ty)
  | TNegation inner -> TNegation (recurse inner)
  | TConjunction (a, b) -> TConjunction (recurse a, recurse b)
  | TDisjunction (a, b) -> TDisjunction (recurse a, recurse b)
  | TComparison (op, a, b) -> TComparison (op, recurse a, recurse b)
  | TIfExpression (c, t, f) -> TIfExpression (recurse c, recurse t, recurse f)
  | TArrayIndex (a, b, ty) -> TArrayIndex (recurse a, recurse b, ty)
  | TSpanIndex (a, b, ty) -> TSpanIndex (recurse a, recurse b, ty)
  | TRecordConstructor (ty, fields) ->
     TRecordConstructor (ty, List.map (fun (n, v) -> (n, recurse v)) fields)
  | TUnionConstructor (ty, case, fields) ->
     TUnionConstructor (ty, case, List.map (fun (n, v) -> (n, recurse v)) fields)
  | TMethodCall (id, name, typarams, args, rt, bindings) ->
     TMethodCall (id, name, typarams, List.map recurse args, rt, bindings)
  | TVarMethodCall r ->
     TVarMethodCall { r with args = List.map recurse r.args }
  | TFptrCall (id, args, ty) -> TFptrCall (id, List.map recurse args, ty)
  | TEmbed (ty, s, args) -> TEmbed (ty, s, List.map recurse args)
  | TSizeOf _ | TConstVar _ | TParamVar _ | TLocalVar _ | TFunVar _
  | TNilConstant | TBoolConstant _ | TIntConstant _ | TFloatConstant _
  | TStringConstant _ | TTemporary _ -> expr

let rec specialize_stmt (env: env) (stmt: tstmt): tstmt =
  match stmt with
  | TSkip _ | TReturn _ -> specialize_stmt_leaf env stmt
  | TLet (span, mut, name, ty, next) ->
     TLet (span, mut, name, ty, specialize_stmt env next)
  | TDestructure (span, mut, bindings, expr, next) ->
     TDestructure (span, mut, bindings, specialize_expr env expr,
                   specialize_stmt env next)
  | TAssign (span, lhs, rhs) ->
     TAssign (span, specialize_expr env lhs, specialize_expr env rhs)
  | TAssignVar (span, name, rhs) ->
     TAssignVar (span, name, specialize_expr env rhs)
  | TInitialAssign (name, rhs) ->
     TInitialAssign (name, specialize_expr env rhs)
  | TIf (span, cond, t, f) ->
     TIf (span, specialize_expr env cond, specialize_stmt env t,
          specialize_stmt env f)
  | TCase (span, scrutinee, whens, ref) ->
     TCase (span, specialize_expr env scrutinee,
            List.map (fun (TypedWhen (name, bindings, body)) ->
                TypedWhen (name, bindings, specialize_stmt env body)) whens,
            ref)
  | TWhile (span, cond, body) ->
     TWhile (span, specialize_expr env cond, specialize_stmt env body)
  | TFor (span, name, init, final, body) ->
     TFor (span, name, specialize_expr env init, specialize_expr env final,
           specialize_stmt env body)
  | TBorrow r ->
     TBorrow { r with body = specialize_stmt env r.body }
  | TBlock (span, first, rest) ->
     TBlock (span, specialize_stmt env first, specialize_stmt env rest)
  | TDiscarding (span, expr) ->
     TDiscarding (span, specialize_expr env expr)
  | TLetTmp (name, ty, expr) -> TLetTmp (name, ty, specialize_expr env expr)
  | TAssignTmp (name, expr) -> TAssignTmp (name, specialize_expr env expr)

and specialize_stmt_leaf (env: env) (stmt: tstmt): tstmt =
  match stmt with
  | TReturn (span, expr) -> TReturn (span, specialize_expr env expr)
  | TSkip _ -> stmt
  | _ -> specialize_stmt env stmt

let specialize_decl (env: env) (decl: typed_decl): typed_decl =
  match decl with
  | TFunction (id, vis, name, typarams, params, rt, body, docstring, pragmas) ->
     TFunction (id, vis, name, typarams, params, rt,
                specialize_stmt env body, docstring, pragmas)
  | TInstance (id, vis, name, typarams, argument, methods, docstring) ->
     TInstance
       (id, vis, name, typarams, argument,
        List.map
          (fun (TypedMethodDef (mid, mname, params, rt, body)) ->
             TypedMethodDef (mid, mname, params, rt, specialize_stmt env body))
          methods,
        docstring)
  | _ -> decl

let run (env: env) (TypedModule (name, decls)): typed_module =
  TypedModule (name, List.map (specialize_decl env) decls)
