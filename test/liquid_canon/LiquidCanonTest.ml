(*
   Part of the Austral project, under the Apache License v2.0 with LLVM Exceptions.
   See LICENSE file for details.

   SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception

   EX4b: the certified rewrite rules are applied to parsed A1 expressions, and
   the liquid-scope Tent2M/Fock/Mehler rules canonicalize goals before Why3.
*)

open OUnit2

let rec find_root (dir : string) : string =
  if Sys.file_exists (Filename.concat dir "stdlib/egison/rules/certified_rewrites.egison")
  then dir
  else
    let parent = Filename.dirname dir in
    if parent = dir then failwith "LiquidCanonTest: cannot locate the project root"
    else find_root parent

let rule_file () =
  Filename.concat (find_root (Sys.getcwd ()))
    "stdlib/egison/rules/certified_rewrites.egison"

let rules () =
  LiquidCanon.parse_rule_file (rule_file ())

let named names =
  let all = rules () in
  List.filter (fun r -> List.mem r.LiquidCanon.name names) all

let goal gbody =
  {
    LiquidConstraints.gname = "g_test";
    grule = "EX4b test";
    gbinder = "";
    gassumes = None;
    gbody;
    gsyms = [];
  }

let test_ast_rewrite_fock_and_mehler (_ : OUnit2.test_ctxt) =
  let rs =
    named
      [ "fock_not_found_literal"; "tent2m_commutator_cancel";
        "tent2m_fock_zero_minus_one"; "tent2m_mehler_numerator";
        "tent2m_mehler_scale" ]
  in
  assert_equal 5 (List.length rs);
  assert_equal "-1 = -1" (LiquidCanon.rewrite_body rs "0 - 1 = -1");
  assert_equal "(-1) <= 0" (LiquidCanon.rewrite_body rs "(0 - 1) <= 0");
  assert_equal "262144 <= 470596" (LiquidCanon.rewrite_body rs "262144 <= 117649 * 4");
  assert_equal "262144 <= 262144" (LiquidCanon.rewrite_body rs "1 * 262144 <= 262144");
  assert_equal "0 < 0" (LiquidCanon.rewrite_body rs "1 - 1 < 0");
  (* A function application argument is not detached from its head. *)
  assert_equal "atLeast n = -1" (LiquidCanon.rewrite_body rs "atLeast n = 0 - 1");
  assert_equal "atLeast n = n" (LiquidCanon.rewrite_body rs "atLeast n = n")

let test_ast_rewrite_ignores_comments_and_identifiers (_ : OUnit2.test_ctxt) =
  let rs = named [ "fock_not_found_literal" ] in
  let source =
    "-- comment 0 - 1 stays untouched\nlet x := 10 - 1;\nreturn (0 - 1);"
  in
  let expected =
    "-- comment 0 - 1 stays untouched\nlet x := 10 - 1;\nreturn (-1);"
  in
  assert_equal expected (LiquidCanon.rewrite_body rs source)

let test_canonicalize_constraints_reads_pragma (_ : OUnit2.test_ctxt) =
  let c =
    LiquidConstraints.with_goals
      (LiquidConstraints.empty_module ~module_name:"LiquidCanonTest")
      [ goal "262144 <= 117649 * 4 /\\ 0 - 1 < 0" ]
  in
  (* No pragma: the goal is left byte-for-byte alone. *)
  Compiler_plugin.set_module_pragmas [];
  let untouched = LiquidCanon.canonicalize_constraints c in
  assert_equal
    "262144 <= 117649 * 4 /\\ 0 - 1 < 0"
    (List.hd untouched.LiquidConstraints.goals).LiquidConstraints.gbody;
  (* Declared rule: both the Mehler scale and the Fock sign fire. *)
  Compiler_plugin.set_module_pragmas
    [ Common.LiquidPragma ("Certified_Rewrite", "tent2m_mehler_scale");
      Common.LiquidPragma ("Certified_Rewrite", "tent2m_fock_zero_minus_one") ];
  let rewritten = LiquidCanon.canonicalize_constraints c in
  assert_equal
    "262144 <= 470596 /\\ -1 < 0"
    (List.hd rewritten.LiquidConstraints.goals).LiquidConstraints.gbody;
  Compiler_plugin.set_module_pragmas []

let suite =
  "liquid_canon" >::: [
    "rewrites parsed A1 expressions" >:: test_ast_rewrite_fock_and_mehler;
    "ignores comments, identifiers and larger literals"
    >:: test_ast_rewrite_ignores_comments_and_identifiers;
    "canonicalizes goals only for declared rules"
    >:: test_canonicalize_constraints_reads_pragma;
  ]

let () = run_test_tt_main suite
