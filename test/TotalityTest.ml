(*
   Part of the Austral project, under the Apache License v2.0 with LLVM Exceptions.
   See LICENSE file for details.

   SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
*)

(* Unit tests for the avm-pkg package totality pass (lib/Totality.ml).

   The pass runs over the *typed* AST, so the tests hand-build typed
   modules: enough to pin every rule of the v1 checker (fold-only iteration,
   intra-module cycle rejection, foreign/embed/fptr rejection) plus one
   module that must be accepted because every one of its constructs is
   provably bounded. *)

open OUnit2
open Identifier
open Common
open Id
open Stages.Tast
open Error
open TestUtil

let sid = make_ident
let modname = make_mod_name "PkgTest"

let qid name =
  make_qident (modname, sid name, sid name)

let unit_ty = Type.Unit
let bindings = TypeBindings.empty_bindings
let empty_typarams = TypeParameters.empty_typarams

let fn (id: decl_id) (name: string) (body: tstmt): typed_decl =
  TFunction (id, VisPrivate, sid name, empty_typarams, [], unit_ty, body, Docstring "", [])

let fn_with_params
      (id: decl_id) (name: string) (params: Type.value_parameter list)
      (body: tstmt): typed_decl =
  TFunction (id, VisPrivate, sid name, empty_typarams, params, unit_ty, body,
             Docstring "", [])

(* Any named type will do for the descent tests: the check compares a case
   binding's type with the parameter's type structurally, and never needs
   the declaration itself. *)
let list_ty =
  Type.NamedType
    (make_qident (make_mod_name "List", sid "List", sid "List"), [],
     Type.FreeUniverse)

let int_ty = Type.Integer (Type.Signed, Type.Width64)

let binding (name: string) (ty: Type.ty): typed_binding =
  TypedBinding { name = sid name; ty; rename = sid name }

let call (id: decl_id) (name: string): texpr =
  TFuncall (id, qid name, [], unit_ty, bindings)

let module_of (decls: typed_decl list): typed_module =
  TypedModule (modname, decls)

let expect_rejection (m: typed_module) (what: string): unit =
  try
    Totality.check_module m;
    assert_failure (what ^ " must be rejected by the totality pass")
  with
  | Austral_error _ ->
     ()

(* ── rule 1: fold-based iteration only ─────────────────────────────── *)

(* A `while` is rejected whatever its guard or its body: the counting-loop
   admission the pass used to carry is withdrawn (owner decision 2026-12-06),
   because termination by a mutable variant is a runtime fuel budget, not a
   structural measure. The two shapes below are exactly the ones that used to
   be *accepted*, which is what makes these regression tests rather than a
   restatement of `TBoolConstant true`. *)

let test_while_rejected _ =
  let id = fresh_decl_id () in
  let body = TWhile (simplespan "w", TBoolConstant true, TSkip (simplespan "s")) in
  expect_rejection (module_of [fn id "build" body]) "a `while` loop"

(* `i := i + k` as the compiler types it: a `trappingAdd` call whose result
   is spilled into a temporary, then assigned to `i`. The guard is the last
   statement of the loop body, because the compiler lifts
   `while e do s end` to `let t = e; while t do s; t := e end`. *)
let trapping_add (var: string) (amount: string) (ty: Type.ty): texpr =
  TMethodCall
    (fresh_ins_meth_id (),
     make_qident
       (make_mod_name "Austral.Pervasive", sid "trappingAdd", sid "trappingAdd"),
     empty_typarams,
     [TCast (TLocalVar (sid var, ty), ty); TCast (TIntConstant amount, ty)],
     ty, bindings)

(* The withdrawn literal-bound counting loop: `i` starts below a literal
   bound, steps by a positive constant without a branch, and recomputes the
   guard last. It was the admitted shape; it is now a rejection. *)
let counting_loop
      ?(ty: Type.ty = int_ty) ?(bound = "10") ?(step = "1")
      (rest: tstmt list): tstmt =
  let tmp = sid "_t" and spill = sid "_u" in
  let body =
    List.fold_right
      (fun s acc -> TBlock (simplespan "b", s, acc))
      rest
      (TAssignTmp (tmp, TComparison (LessThan, TLocalVar (sid "i", ty), TIntConstant bound)))
  in
  TWhile (simplespan "w", TTemporary (tmp, Type.Boolean),
          TBlock (simplespan "b",
                  TLetTmp (spill, ty, trapping_add "i" step ty),
                  TBlock (simplespan "b",
                          TAssignVar (simplespan "a", qid "i", TTemporary (spill, ty)),
                          body)))

let loop_function (body: tstmt): typed_module =
  module_of [fn (fresh_decl_id ()) "count" body]

let test_counting_loop_rejected _ =
  expect_rejection (loop_function (counting_loop []))
    "a counting `while` loop (the withdrawn admitted shape)"

(* The withdrawn variable-bound counting loop: `while i < n`, `i := i + 1`. *)
let variable_bound_loop (rest: tstmt list): tstmt =
  let tmp = sid "_t" and spill = sid "_u" in
  let body =
    List.fold_right
      (fun s acc -> TBlock (simplespan "b", s, acc))
      rest
      (TAssignTmp
         (tmp, TComparison (LessThan, TLocalVar (sid "i", int_ty),
                            TParamVar (sid "n", int_ty))))
  in
  TWhile (simplespan "w", TTemporary (tmp, Type.Boolean),
          TBlock (simplespan "b",
                  TLetTmp (spill, int_ty, trapping_add "i" "1" int_ty),
                  TBlock (simplespan "b",
                          TAssignVar (simplespan "a", qid "i", TTemporary (spill, int_ty)),
                          body)))

let loop_function_with_bound (body: tstmt): typed_module =
  module_of
    [fn_with_params (fresh_decl_id ()) "count"
       [Type.ValueParameter (sid "n", int_ty)] body]

let test_variable_bound_loop_rejected _ =
  expect_rejection
    (loop_function_with_bound (variable_bound_loop []))
    "a variable-bound counting `while` loop (also withdrawn)"

(* ── rule 2: recursion ─────────────────────────────────────────────── *)

let test_self_recursion_rejected _ =
  let id = fresh_decl_id () in
  let body = TReturn (simplespan "r", call id "count") in
  expect_rejection (module_of [fn id "count" body])
    "direct self-recursion with no parameter to descend on"

(* ── rule 2, the exception: structural descent ─────────────────────── *)

let test_structural_descent_accepted _ =
  (* fold(xs) = case xs { Cons(head, rest) -> fold(rest); Nil -> 0 }:
     `rest` is the case-bound field whose type is the parameter's type, so
     position 0 strictly decreases. *)
  let id = fresh_decl_id () in
  let xs = sid "xs" and rest = sid "rest" in
  let cons_body =
    TReturn (simplespan "r",
             TFuncall (id, qid "fold", [TLocalVar (rest, list_ty)], unit_ty, bindings))
  in
  let nil_body = TReturn (simplespan "n", TIntConstant "0") in
  let body =
    TCase (simplespan "c", TParamVar (xs, list_ty),
           [TypedWhen (sid "Cons", [binding "head" int_ty; binding "rest" list_ty],
                       cons_body);
            TypedWhen (sid "Nil", [], nil_body)],
           CasePlain)
  in
  Totality.check_module
    (module_of [fn_with_params id "fold" [Type.ValueParameter (xs, list_ty)] body])

let test_structural_descent_with_an_unchanged_parameter_accepted _ =
  (* fold(xs, acc) = case xs { Cons(_, rest) -> fold(rest, acc); ... }:
     position 0 decreases and position 1 is the same parameter. *)
  let id = fresh_decl_id () in
  let xs = sid "xs" and acc = sid "acc" and rest = sid "rest" in
  let cons_body seed_arg =
    TReturn (simplespan "r",
             TFuncall (id, qid "fold",
                       [TLocalVar (rest, list_ty); seed_arg],
                       unit_ty, bindings))
  in
  let fixture seed_arg =
    let body =
      TCase (simplespan "c", TParamVar (xs, list_ty),
             [TypedWhen (sid "Cons", [binding "rest" list_ty], cons_body seed_arg);
              TypedWhen (sid "Nil", [], TReturn (simplespan "n", TParamVar (acc, int_ty)))],
             CasePlain)
    in
    module_of [fn_with_params id "fold"
                 [Type.ValueParameter (xs, list_ty); Type.ValueParameter (acc, int_ty)] body]
  in
  let unchanged = TParamVar (acc, int_ty) in
  Totality.check_module (fixture unchanged);
  Totality.check_module (fixture (TCast (unchanged, int_ty)));
  let narrowed = TCast (unchanged, Type.Integer (Type.Signed, Type.Width32)) in
  expect_rejection (fixture (TCast (narrowed, int_ty))) "narrowing then widening the seed"

let test_self_call_on_the_same_parameter_rejected _ =
  (* The recursion exists but never shrinks: `xs` is passed through. *)
  let id = fresh_decl_id () in
  let xs = sid "xs" in
  let body =
    TCase (simplespan "c", TParamVar (xs, list_ty),
           [TypedWhen (sid "Cons", [binding "rest" list_ty],
                       TReturn (simplespan "r",
                                TFuncall (id, qid "loop", [TParamVar (xs, list_ty)],
                                          unit_ty, bindings)));
            TypedWhen (sid "Nil", [], TSkip (simplespan "s"))],
           CasePlain)
  in
  expect_rejection
    (module_of [fn_with_params id "loop" [Type.ValueParameter (xs, list_ty)] body])
    "a self-call that passes the parameter unchanged"

let test_self_call_that_grows_an_argument_rejected _ =
  (* A self-call is not enough: the argument must be the *case-bound*
     subterm, not a freshly built constructor. *)
  let id = fresh_decl_id () in
  let xs = sid "xs" and rest = sid "rest" in
  let bigger =
    TUnionConstructor (list_ty, sid "Cons",
                       [(sid "head", TIntConstant "0");
                        (sid "rest", TLocalVar (rest, list_ty))])
  in
  let body =
    TCase (simplespan "c", TParamVar (xs, list_ty),
           [TypedWhen (sid "Cons", [binding "rest" list_ty],
                       TReturn (simplespan "r",
                                TFuncall (id, qid "fold", [bigger], unit_ty, bindings)));
            TypedWhen (sid "Nil", [], TSkip (simplespan "s"))],
           CasePlain)
  in
  expect_rejection
    (module_of [fn_with_params id "fold" [Type.ValueParameter (xs, list_ty)] body])
    "a self-call whose argument is a constructor around the subterm"

let test_second_parameter_growth_rejected _ =
  (* Position 0 descends, but position 1 is a constructor: the vector is
     not componentwise `≤`, so termination is not established. *)
  let id = fresh_decl_id () in
  let xs = sid "xs" and acc = sid "acc" and rest = sid "rest" in
  let grown_acc =
    TUnionConstructor (int_ty, sid "More", [(sid "value", TParamVar (acc, int_ty))])
  in
  let body =
    TCase (simplespan "c", TParamVar (xs, list_ty),
           [TypedWhen (sid "Cons", [binding "rest" list_ty],
                       TReturn (simplespan "r",
                                TFuncall (id, qid "fold",
                                          [TLocalVar (rest, list_ty); grown_acc],
                                          unit_ty, bindings)));
            TypedWhen (sid "Nil", [], TSkip (simplespan "s"))],
           CasePlain)
  in
  expect_rejection
    (module_of [fn_with_params id "fold"
                  [Type.ValueParameter (xs, list_ty); Type.ValueParameter (acc, int_ty)]
                  body])
    "a self-call that grows its second parameter while shrinking the first"

let test_descent_fact_does_not_survive_a_shadowing_declaration _ =
  (* `let rest: List := ...` introduces a *new* variable under the case
     binding's name; the old fact must not leak past it. *)
  let id = fresh_decl_id () in
  let xs = sid "xs" and rest = sid "rest" in
  let body =
    TCase (simplespan "c", TParamVar (xs, list_ty),
           [TypedWhen
              (sid "Cons", [binding "rest" list_ty],
               TLet (simplespan "l", Immutable, rest, list_ty,
                     TReturn (simplespan "r",
                              TFuncall (id, qid "fold", [TLocalVar (rest, list_ty)],
                                        unit_ty, bindings))));
            TypedWhen (sid "Nil", [], TSkip (simplespan "s"))],
           CasePlain)
  in
  expect_rejection
    (module_of [fn_with_params id "fold" [Type.ValueParameter (xs, list_ty)] body])
    "a self-call on a name shadowed by a fresh declaration"

let test_parser_temporary_spill_accepted _ =
  (* The parser rewrites `case xs of` as `let _t = xs; case _t of`, so the
     scrutinee is a temporary. The fact has to follow the spill. *)
  let id = fresh_decl_id () in
  let xs = sid "xs" and tmp = sid "_t0" and rest = sid "rest" in
  let body =
    TBlock (simplespan "b",
            TLetTmp (tmp, list_ty, TParamVar (xs, list_ty)),
            TCase (simplespan "c", TTemporary (tmp, list_ty),
                   [TypedWhen (sid "Cons", [binding "rest" list_ty],
                               TReturn (simplespan "r",
                                        TFuncall (id, qid "fold",
                                                  [TLocalVar (rest, list_ty)],
                                                  unit_ty, bindings)));
                    TypedWhen (sid "Nil", [], TSkip (simplespan "s"))],
                   CasePlain))
  in
  Totality.check_module
    (module_of [fn_with_params id "fold" [Type.ValueParameter (xs, list_ty)] body])

let test_branch_reassignment_drops_the_descent_fact _ =
  (* One branch stores a bigger list into the case binding's temporary, so
     after the join the value is no longer known to be a subterm. *)
  let id = fresh_decl_id () in
  let xs = sid "xs" and rest = sid "rest" in
  let bigger =
    TUnionConstructor (list_ty, sid "Cons",
                       [(sid "head", TIntConstant "0");
                        (sid "rest", TLocalVar (rest, list_ty))])
  in
  let body =
    TCase (simplespan "c", TParamVar (xs, list_ty),
           [TypedWhen
              (sid "Cons", [binding "rest" list_ty],
               TBlock (simplespan "b",
                       TIf (simplespan "i", TBoolConstant true,
                            TAssignTmp (rest, bigger),
                            TSkip (simplespan "s")),
                       TReturn (simplespan "r",
                                TFuncall (id, qid "fold",
                                          [TLocalVar (rest, list_ty)],
                                          unit_ty, bindings))));
            TypedWhen (sid "Nil", [], TSkip (simplespan "s"))],
           CasePlain)
  in
  expect_rejection
    (module_of [fn_with_params id "fold" [Type.ValueParameter (xs, list_ty)] body])
    "a self-call whose subterm may have been overwritten by a branch"

let test_branch_without_assignment_keeps_the_descent_fact _ =
  let id = fresh_decl_id () in
  let xs = sid "xs" and rest = sid "rest" in
  let body =
    TCase (simplespan "c", TParamVar (xs, list_ty),
           [TypedWhen
              (sid "Cons", [binding "rest" list_ty],
               TBlock (simplespan "b",
                       TIf (simplespan "i", TBoolConstant true,
                            TSkip (simplespan "s"),
                            TSkip (simplespan "s2")),
                       TReturn (simplespan "r",
                                TFuncall (id, qid "fold",
                                          [TLocalVar (rest, list_ty)],
                                          unit_ty, bindings))));
            TypedWhen (sid "Nil", [], TSkip (simplespan "s"))],
           CasePlain)
  in
  Totality.check_module
    (module_of [fn_with_params id "fold" [Type.ValueParameter (xs, list_ty)] body])

let test_method_self_recursion_rejected _ =
  (* Methods keep the strict rule: their dispatch slot is implicit, so an
     argument vector is not the parameter vector. *)
  let mid = fresh_ins_meth_id () in
  let body =
    TReturn (simplespan "r",
             TMethodCall (mid, qid "step", empty_typarams, [], unit_ty, bindings))
  in
  let instance =
    TInstance (fresh_decl_id (), VisPrivate, qid "Counter", empty_typarams,
               unit_ty,
               [TypedMethodDef (mid, sid "step", [], unit_ty, body)],
               Docstring "")
  in
  expect_rejection (module_of [instance]) "an instance method that calls itself"

let test_mutual_recursion_rejected _ =
  let a = fresh_decl_id ()
  and b = fresh_decl_id () in
  let body_a = TReturn (simplespan "a", call b "even") in
  let body_b = TReturn (simplespan "b", call a "odd") in
  expect_rejection
    (module_of [fn a "odd" body_a; fn b "even" body_b])
    "mutual recursion between two functions"

let test_acyclic_call_chain_accepted _ =
  (* main -> helper, helper -> leaf: a DAG, no cycle. *)
  let main_id = fresh_decl_id ()
  and helper_id = fresh_decl_id ()
  and leaf_id = fresh_decl_id () in
  let leaf_body = TReturn (simplespan "l", TIntConstant "1") in
  let helper_body = TBlock (simplespan "b",
                            TLet (simplespan "l", Immutable, sid "x", unit_ty,
                                  TSkip (simplespan "s")),
                            TReturn (simplespan "r", call leaf_id "leaf")) in
  let main_body = TReturn (simplespan "m", call helper_id "helper") in
  (* Must not raise. *)
  Totality.check_module
    (module_of [fn leaf_id "leaf" leaf_body;
                fn helper_id "helper" helper_body;
                fn main_id "main" main_body])

(* ── rule 3: unmediated effects and unprovable targets ─────────────── *)

let test_foreign_function_rejected _ =
  let id = fresh_decl_id () in
  let decl =
    TForeignFunction (id, VisPrivate, sid "puts", [], unit_ty, "puts", Docstring "", [])
  in
  expect_rejection (module_of [decl]) "a foreign function declaration"

let test_foreign_import_pragma_rejected _ =
  let id = fresh_decl_id () in
  let decl =
    TFunction (id, VisPrivate, sid "putchar", empty_typarams, [], unit_ty,
               TReturn (simplespan "r", TIntConstant "0"), Docstring "",
               [ForeignImportPragma "putchar"])
  in
  expect_rejection (module_of [decl]) "a Foreign_Import pragma"

let test_embed_rejected _ =
  let id = fresh_decl_id () in
  let body = TReturn (simplespan "r", TEmbed (unit_ty, "return 0;", [])) in
  expect_rejection (module_of [fn id "build" body]) "an @embed expression"

let test_fptr_call_rejected _ =
  let id = fresh_decl_id () in
  let body = TReturn (simplespan "r", TFptrCall (sid "f", [], unit_ty)) in
  expect_rejection (module_of [fn id "run" body]) "a function-pointer call"

(* ── the accepting side: everything bounded must pass ──────────────── *)

let test_bounded_module_accepted _ =
  let leaf = fresh_decl_id ()
  and main = fresh_decl_id () in
  let leaf_body = TReturn (simplespan "l", TIntConstant "1") in
  (* A `for` loop (bounded by construction) around a call and an `if`. *)
  let loop_body =
    TIf (simplespan "i", TBoolConstant true,
         TDiscarding (simplespan "d", call leaf "leaf"),
         TSkip (simplespan "s"))
  in
  let main_body =
    TBlock (simplespan "b",
            TFor (simplespan "f", sid "i", TIntConstant "0", TIntConstant "10", loop_body),
            TReturn (simplespan "r", TBoolConstant true))
  in
  (* Must not raise. *)
  Totality.check_module
    (module_of [fn leaf "leaf" leaf_body; fn main "main" main_body])

(* ── scope: the pass only fires on the constructs above ────────────── *)

let test_non_package_constructs_untouched _ =
  (* Constants, records, and case statements carry no unbounded construct;
     a module of pure data + a case dispatch must pass. *)
  let id = fresh_decl_id () in
  let body =
    TCase (simplespan "c", TIntConstant "1",
           [TypedWhen (sid "Some", [], TSkip (simplespan "s"))],
           CasePlain)
  in
  Totality.check_module
    (module_of [TConstant (fresh_decl_id (), VisPrivate, sid "answer",
                           Type.Integer (Type.Signed, Type.Width64), TIntConstant "42", Docstring "");
                fn id "pick" body])

let suite =
  "Totality" >::: [
      "while loop rejected" >:: test_while_rejected;
      "counting loop rejected" >:: test_counting_loop_rejected;
      "variable-bound counting loop rejected" >:: test_variable_bound_loop_rejected;
      "self recursion rejected" >:: test_self_recursion_rejected;
      "structural descent accepted" >:: test_structural_descent_accepted;
      "structural descent with unchanged parameter accepted"
      >:: test_structural_descent_with_an_unchanged_parameter_accepted;
      "self call on the same parameter rejected"
      >:: test_self_call_on_the_same_parameter_rejected;
      "self call that grows an argument rejected"
      >:: test_self_call_that_grows_an_argument_rejected;
      "second parameter growth rejected" >:: test_second_parameter_growth_rejected;
      "descent fact does not survive shadowing"
      >:: test_descent_fact_does_not_survive_a_shadowing_declaration;
      "parser temporary spill accepted" >:: test_parser_temporary_spill_accepted;
      "branch reassignment drops the descent fact"
      >:: test_branch_reassignment_drops_the_descent_fact;
      "branch without assignment keeps the descent fact"
      >:: test_branch_without_assignment_keeps_the_descent_fact;
      "method self recursion rejected" >:: test_method_self_recursion_rejected;
      "mutual recursion rejected" >:: test_mutual_recursion_rejected;
      "acyclic call chain accepted" >:: test_acyclic_call_chain_accepted;
      "foreign function rejected" >:: test_foreign_function_rejected;
      "foreign import pragma rejected" >:: test_foreign_import_pragma_rejected;
      "embed rejected" >:: test_embed_rejected;
      "function pointer call rejected" >:: test_fptr_call_rejected;
      "bounded module accepted" >:: test_bounded_module_accepted;
      "pure data + case accepted" >:: test_non_package_constructs_untouched;
    ]

let _ = run_test_tt_main suite
