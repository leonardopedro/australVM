(* The in-process LRAT checker the hardware build gate re-verifies with.

   `lib/LratBvCheck.ml` has to agree with `prob_kernel::lrat` on the two answers
   that matter: a RUP refutation checks, and everything short of one does not.
   The acceptance side is also exercised end to end — every module a test
   compiles goes through `HardwareBoundsGate.gate`, which re-checks the pair it
   wrote — so the cases here are mostly the refusals, which a green build would
   otherwise never take. *)

open OUnit2

(* `(x)`, `(¬x ∨ y)`, `(¬y)` is unsatisfiable; the refutation derives the empty
   clause by plain unit propagation. *)
let tiny_dimacs =
  "p cnf 2 3\n\
   1 0\n\
   -1 2 0\n\
   -2 0\n"

let tiny_lrat =
  "4 2 0 1 2 0\n\
   5 0 1 4 3 0\n"

let no_empty_lrat = "4 2 0 1 2 0\n"

let rat_lrat =
  "4 2 0 1 2 0\n\
   5 0 -2 1 4 3 0\n"

let satisfied_hint_lrat =
  "4 2 0 1 2 0\n\
   5 0 2 1 4 3 0\n"

let check dimacs lrat = LratBvCheck.check dimacs lrat

let test_a_rup_refutation_checks _ =
  match check tiny_dimacs tiny_lrat with
  | Error why -> assert_failure why
  | Ok checked ->
      assert_equal 5 checked.LratBvCheck.empty_clause_id;
      assert_equal 2 checked.LratBvCheck.additions;
      assert_equal 3 checked.LratBvCheck.clauses;
      assert_equal 0 checked.LratBvCheck.deletions

let test_a_proof_without_the_empty_clause_is_rejected _ =
  match check tiny_dimacs no_empty_lrat with
  | Ok _ -> assert_failure "a proof that stops short of the conflict was accepted"
  | Error why -> assert_bool why (String.length why > 0)

let test_a_rat_hint_is_refused_rather_than_ignored _ =
  match check tiny_dimacs rat_lrat with
  | Ok _ -> assert_failure "a RAT hint was accepted by a RUP-only checker"
  | Error why ->
      assert_bool why
        (try
           ignore (Str.search_forward (Str.regexp "RAT") why 0);
           true
         with Not_found -> false)

let test_a_satisfied_hint_is_rejected _ =
  match check tiny_dimacs satisfied_hint_lrat with
  | Ok _ -> assert_failure "a non-RUP step was accepted"
  | Error _ -> ()

(* The CNF is the other half of the pair: a clause the proof needs, removed,
   leaves the refutation checking nothing. *)
let test_a_tampered_cnf_is_rejected _ =
  let dimacs = "p cnf 2 2\n1 0\n-1 2 0\n" in
  match check dimacs tiny_lrat with
  | Ok _ -> assert_failure "a refutation of a different CNF was accepted"
  | Error _ -> ()

let test_a_truncated_cnf_header_is_rejected _ =
  match check "p cnf 2 5\n1 0\n" tiny_lrat with
  | Ok _ -> assert_failure "a CNF with the wrong clause count was accepted"
  | Error _ -> ()

let test_a_missing_file_is_an_error_not_a_pass _ =
  match LratBvCheck.verify_files ~dimacs:"/nonexistent/x.cnf" ~lrat:"/nonexistent/x.lrat" with
  | Ok _ -> assert_failure "a missing certificate read as verified"
  | Error _ -> ()

let suite =
  "LratBvCheck"
  >::: [
         "a_rup_refutation_checks" >:: test_a_rup_refutation_checks;
         "a_proof_without_the_empty_clause_is_rejected"
         >:: test_a_proof_without_the_empty_clause_is_rejected;
         "a_rat_hint_is_refused_rather_than_ignored"
         >:: test_a_rat_hint_is_refused_rather_than_ignored;
         "a_satisfied_hint_is_rejected" >:: test_a_satisfied_hint_is_rejected;
         "a_tampered_cnf_is_rejected" >:: test_a_tampered_cnf_is_rejected;
         "a_truncated_cnf_header_is_rejected"
         >:: test_a_truncated_cnf_header_is_rejected;
         "a_missing_file_is_an_error_not_a_pass"
         >:: test_a_missing_file_is_an_error_not_a_pass;
       ]

let () = run_test_tt_main suite
