(*
   Part of the Austral project, under the Apache License v2.0 with LLVM Exceptions.
   See LICENSE file for details.

   SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception

   UL5's falsification table (`docs/UL5_REFINEMENT.md` §9), as executable cases.

   A refinement relation that no program can break is not a claim, so §9 names
   one program per clause that must make that clause fail. This file is the
   table's executable form: each case compiles a program the relation's clause
   forbids and requires the *named* refusal, so a relaxation of a check shows up
   here as an accepted program rather than as a quietly stronger claim.

   The clauses whose refusal is a compile-time check are here. The ones whose
   "counterexample" is not a source program say so in §9 itself and are not
   duplicated as tests:

     P4  an annotation that lowers to a word — the erasure tests are the
         measurement (`LiquidErasureTest`), and there is no source program that
         may be *refused*: P4 is a promise that new annotations join the ghost
         class, checked by the byte comparison, not by a diagnostic.
     P5  an `Int64` sum past `2^62`, and an enclosure the `au_f64_*` edge does
         not support — P5's counterexamples are goals the Why3 leg must fail to
         prove (`whyml::hw_emit` refuses the wrapping budget by name), not
         modules the frontend refuses.
     P6  a lowering over `CompilerArena` — already `E6009`
         (`prob_kernel/tests/build_gate_validation.rs`, `a CompilerArena of 8
         bytes refuses it`).
     E6033  a tile with one dynamic index — already refused
         (`CpsLoopLoweringTest.test_a_dynamic_index_is_not_a_tile`).
*)

open OUnit2

let prepare_source aum =
  let env = Compiler.cenv Compiler.empty_compiler in
  let source = Compiler.BodyModuleSource { body_filename = "Counterexample.aum"; body_code = aum } in
  Compiler.prepare_module env source

(* P1's check is the package totality pass, which runs after typing (it needs
   the typed AST to see what a loop body does), so the case has to call it:
   `prepare_module` alone admits every `while` the parser accepts. *)
let prepare_and_check_totality aum =
  match prepare_source aum with
  | (_, prepared) -> Totality.check_module prepared.Compiler.prepared_typed
  | exception Error.Austral_error e -> raise (Error.Austral_error e)

let module_of functions =
  "module body Counterexample is\n"
  ^ String.concat "" (List.map (fun body -> "    " ^ body ^ "\n") functions)
  ^ "end module body.\n"

let contains ~needle haystack =
  let re = Str.regexp_string needle in
  try ignore (Str.search_forward re haystack 0); true with Not_found -> false

(* A program the relation forbids must be refused before lowering, and the
   refusal must be the *named* one: an unrelated failure (a parse error, say)
   would make this suite pass while the clause it pins is unenforced. *)
let expect_refusal ?(prelude = "") ~clause ~contains:needles functions =
  let aum = prelude ^ module_of functions in
  match prepare_source aum with
  | _ ->
     assert_failure
       (Printf.sprintf "%s: the counterexample was accepted:\n%s" clause aum)
  | exception Error.Austral_error e ->
     let text = Error.render_error_to_plain e in
     List.iter
       (fun needle ->
         assert_bool
           (Printf.sprintf "%s: the refusal does not mention %S, it says:\n%s"
              clause needle text)
           (contains ~needle text))
       needles

(* ── P1: a loop whose measure does not decrease ───────────────────────────
   `while` has no measure at all in the source, and the totality pass refuses
   it before lowering (rule 1). A program that needs a `while` is outside the
   relation's fragment, so the refusal is the clause's counterexample: if it
   were admitted, P1 would have to bound an unbounded loop. *)
let p1_unbounded_loop =
  [ "function spin(): Unit is\n\
    \        var i: Int32 := 0;\n\
    \        while i < 10 do\n\
    \            i := i;\n\
    \        end while;\n\
    \        return nil;\n\
     end;" ]

let test_p1_a_while_is_refused _ =
  let aum = module_of p1_unbounded_loop in
  match prepare_and_check_totality aum with
  | _ -> assert_failure ("P1: a `while` was accepted:\n" ^ aum)
  | exception Error.Austral_error e ->
     let text = Error.render_error_to_plain e in
     (* Both halves are pinned: the diagnostic names the construct and states
        rule 1 (iteration is a structural fold or a bounded `for`), not merely
        that some check fired. *) 
     assert_bool
       ("P1: refused, but not as rule 1 (a bounded `while`):\n" ^ text)
       (contains ~needle:"`while` loop" text
        && contains ~needle:"iterate by fold only" text)

(* ── P2: a value consumed twice (the double-free shape) ───────────────────
   The ledger's `Consumed -> Consumed` transition is `error_already_consumed`.
   A linear record keeps this free of `Memory`, so the case tests P2's rule and
   not the buffer protocol. *)
let p2_double_consumption =
  [ "record R: Linear is\n\
    \        x: Int32;\n\
    \    end;\n\n\
    \    function doubleFree(): Unit is\n\
    \        let r: R := R(x => 32);\n\
    \        let { x as first: Int32 } := r;\n\
    \        let { x as second: Int32 } := r;\n\
    \        return nil;\n\
     end;" ]

let test_p2_a_value_consumed_twice_is_refused _ =
  expect_refusal ~clause:"P2 (double consumption)"
    ~contains:[ "already been consumed" ] p2_double_consumption

(* ── P2: a release placed after the return that should have been the last
   use ────────────────────────────────────────────────────────────────────
   The value is consumed by the releasing destructuring and then used again by
   the `return`: the same transition, on the path a program actually takes when
   a release is written after the point the relation says the value left. *)
let p2_release_after_return =
  [ "record R: Linear is\n\
    \        x: Int32;\n\
    \    end;\n\n\
    \    function releaseThenReturn(r: R): R is\n\
    \        let { x: Int32 } := r;\n\
    \        return r;\n\
     end;" ]

let test_p2_a_release_before_the_return_is_refused _ =
  expect_refusal ~clause:"P2 (release, then return)"
    ~contains:[ "already been consumed" ] p2_release_after_return

(* ── P3: two halves of one buffer written through the same borrow ─────────
   `spanWrite` needs a mutable borrow, and the two spans below are alive at the
   same time: the compiler refuses the second borrow (the reborrow rule), which
   is what makes the split law's disjointness statable at all. If this were
   admitted, two writes could reach one byte range. *)
let p3_one_borrow_two_halves =
  [ "generic [R: Region]\n\
    \    function twoHalves(ref: &![Pointer[Float64], R]): Unit is\n\
    \        let l: Span![Float64, R] := spanWrite(ref, 0, 1);\n\
    \        let r: Span![Float64, R] := spanWrite(ref, 1, 2);\n\
    \        return nil;\n\
     end;" ]

(* The refusal is the linear consumption of the borrow itself: a `&![T, R]`
   is used once, so the second half cannot be built from the same one. It is
   refused where the second `spanWrite` uses `ref`, and names `ref` — not just
   "some error" — so the case would go red if the span were aliased instead. *)
let test_p3_one_borrow_cannot_yield_two_write_halves _ =
  expect_refusal
    ~prelude:
      "pragma Unsafe_Module;\n\nimport Austral.Memory (\n    Pointer,\n    Address,\n    spanWrite\n);\n\n"
    ~clause:"P3 (two halves, one borrow)"
    ~contains:[ "already been consumed"; "`ref`" ]
    p3_one_borrow_two_halves

let suite =
  "RefinementCounterexamples" >::: [
    "P1: a `while` whose measure does not decrease is refused"
    >:: test_p1_a_while_is_refused;
    "P2: a value consumed twice is refused"
    >:: test_p2_a_value_consumed_twice_is_refused;
    "P2: a release before the return that also consumes is refused"
    >:: test_p2_a_release_before_the_return_is_refused;
    "P3: one borrow cannot yield two write halves"
    >:: test_p3_one_borrow_cannot_yield_two_write_halves;
  ]

let () = run_test_tt_main suite
