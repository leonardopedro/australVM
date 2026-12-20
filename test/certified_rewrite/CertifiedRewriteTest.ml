(*
   Part of the Austral project, under the Apache License v2.0 with LLVM Exceptions.
   See LICENSE file for details.

   SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception

   E7.1 / extended.md EX4, driven through the real compiler: a module may name a
   certified rewrite with `pragma Certified_Rewrite(<rule>)`, and the build
   admits it only when the name is in the committed rule set
   (`stdlib/egison/rules/certified_rewrites.egison`, the file the proof script
   reads) *and* the `egison.certified_rewrites` edge that anchors that set is
   still declared in `mm0/trusted_edges.json`.

   The cases are about refusals, because that is the half a rewrite feature can
   get wrong silently: an unregistered rule, a rule set that cannot be read, a
   ledger that no longer declares the anchoring edge, and a malformed pragma
   must each stop the build. The admitted cases are the shipped rule set as it
   stands and a module with no pragma, so "refused" cannot mean "refuses
   everything".
*)

open OUnit2

let contains ~(needle : string) (hay : string) : bool =
  let n = String.length needle and h = String.length hay in
  let rec at i =
    if i + n > h then false
    else if String.sub hay i n = needle then true
    else at (i + 1)
  in
  n = 0 || at 0

let read_file path =
  let ic = open_in_bin path in
  let n = in_channel_length ic in
  let s = really_input_string ic n in
  close_in ic;
  s

let write_file path contents =
  let oc = open_out_bin path in
  output_string oc contents;
  close_out oc

let compiler () =
  match Sys.getenv_opt "AUSTRAL_BIN" with
  | Some p -> p
  | None ->
     let rec search dir hops =
       let candidate = Filename.concat dir "bin/austral.exe" in
       if Sys.file_exists candidate then candidate
       else if hops = 0 then
         failwith
           "certified_rewrite: no bin/austral.exe above the test executable; \
            build the compiler (dune build bin/) or set AUSTRAL_BIN"
       else search (Filename.dirname dir) (hops - 1)
     in
     search (Filename.dirname Sys.executable_name) 4

(* The checkout's own files are read through a path, not through the compiler's
   discovery: a test that depends on the working directory would pass in one
   place and refuse in another. Search upward for `mm0/trusted_edges.json`,
   which only the checkout has. *)
let rec find_root dir =
  if Sys.file_exists (Filename.concat dir "mm0/trusted_edges.json") then dir
  else
    let parent = Filename.dirname dir in
    if parent = dir then
      failwith "certified_rewrite: cannot locate the checkout root"
    else find_root parent

let root = lazy (find_root (Sys.getcwd ()))

let shipped_rules () =
  Filename.concat (Lazy.force root)
    "stdlib/egison/rules/certified_rewrites.egison"

let shipped_edges () = Filename.concat (Lazy.force root) "mm0/trusted_edges.json"

let workdir () =
  Filename.concat (Filename.dirname Sys.executable_name)
    "certified-rewrite-scratch"

let with_scratch () =
  let dir = workdir () in
  (try Unix.mkdir dir 0o755 with _ -> ());
  dir

(* Every fixture gets its own file. The suite's arguments are evaluated when the
   list is built, so a shared name would leave only the last fixture on disk and
   each case would silently be testing that one. *)
let counter = ref 0

let fresh prefix =
  incr counter;
  with_scratch () |> ignore;
  Filename.concat (workdir ())
    (Printf.sprintf "%s-%d-%d" prefix (Unix.getpid ()) !counter)

let rules_file ?(rules = []) () : string =
  let path = fresh "rules.egison" in
  let blocks =
    rules
    |> List.map (fun rule ->
           Printf.sprintf
             "@certified_rewrite %s\n  lhs: 0 - 1\n  rhs: -1\n  site: scratch.aum\n"
             rule)
    |> String.concat "\n"
  in
  write_file path
    (Printf.sprintf
       "# scratch rule set for the certified-rewrite test\n%s" blocks);
  path

let edges_file ?(ids = [ "egison.certified_rewrites" ]) () : string =
  let path = fresh "edges.json" in
  let ids_json =
    ids
    |> List.map (fun id ->
           Printf.sprintf
             "{\"id\": \"%s\", \"kind\": \"driver\", \"statement\": \"scratch edge\", \
              \"producers\": [], \"artifact\": \"-\", \"consumer\": \"-\", \
              \"checker\": \"-\", \"checked\": \"-\", \"unchecked\": \"-\"}"
             id)
    |> String.concat ", "
  in
  write_file path
    (Printf.sprintf
       "{\"schema\": 1, \"what\": \"scratch edge ledger\", \"edges\": [%s]}\n"
       ids_json);
  path

let compile ?(rules = "") ?(edges = "") ~(name : string) (source : string) :
  int * string =
  with_scratch () |> ignore;
  let src = Filename.concat (workdir ()) (name ^ ".aum") in
  let err = Filename.concat (workdir ()) (name ^ ".err") in
  let out = Filename.concat (workdir ()) (name ^ ".c") in
  write_file src source;
  let env =
    Printf.sprintf "AUSTRALVM_CERTIFIED_REWRITES=%s AUSTRALVM_TRUSTED_EDGES=%s "
      (Filename.quote rules) (Filename.quote edges)
  in
  let cmd =
    Printf.sprintf "%s%s compile --target-type=c --no-entrypoint --output=%s %s 2>%s"
      env (Filename.quote (compiler ())) (Filename.quote out) (Filename.quote src)
      (Filename.quote err)
  in
  let rc = Sys.command cmd in
  let stderr = try read_file err with _ -> "" in
  (rc, stderr)

let source ~(pragmas : string) : string =
  Printf.sprintf
    {|%s
module body RewriteDecl is
    function atLeast(n: Int64): Int64 is
        return n;
    end;

    function main(): ExitCode is
        atLeast(1);
        return ExitSuccess();
    end;
end module body.
|}
    pragmas

let admits name source ?rules ?edges () =
  name >:: fun _ ->
  let rc, err = compile ?rules ?edges ~name source in
  assert_bool
    (Printf.sprintf "%s should compile, but exited %d:\n%s" name rc err)
    (rc = 0)

let refuses name source ?rules ?edges ~needles () =
  name >:: fun _ ->
  let rc, err = compile ?rules ?edges ~name source in
  assert_bool
    (Printf.sprintf "%s should be refused, but exited 0:\n%s" name err)
    (rc <> 0);
  List.iter
    (fun needle ->
      assert_bool
        (Printf.sprintf "%s: stderr does not contain %S:\n%s" name needle err)
        (contains ~needle err))
    needles

(* No pragma: the rule set is not consulted at all, so an empty one admits the
   module. This is the control that keeps "refused" from meaning "refuses every
   module". *)
let baseline =
  "a module without the pragma is unaffected" >::: [
    admits "no_pragma"
      (source ~pragmas:"pragma Liquid_Profile(Emit);")
      ~rules:(rules_file ()) ~edges:(edges_file ()) ();
  ]

(* The committed rule set as it stands: its one rule is admitted, any other name
   is refused by name. *)
let shipped_rules =
  "the committed rule set admits its own rule and no other" >::: [
    admits "shipped_rule"
      (source ~pragmas:"pragma Certified_Rewrite(fock_not_found_literal);")
      ~rules:(shipped_rules ()) ~edges:(shipped_edges ()) ();
    refuses "not_registered"
      (source ~pragmas:"pragma Certified_Rewrite(not_a_registered_rule);")
      ~rules:(rules_file ~rules:[ "fock_not_found_literal" ] ())
      ~edges:(edges_file ())
      ~needles:
        [ "E6041"; "not_a_registered_rule"; "does not hold";
          "Rules in the set: fock_not_found_literal" ]
      ();
  ]

(* The anchoring edge is part of the admission: a ledger that no longer declares
   `egison.certified_rewrites` refuses, even when the rule itself is listed. *)
let anchoring_edge =
  "the rule set is admitted only while its edge is declared" >::: [
    refuses "edge_missing"
      (source ~pragmas:"pragma Certified_Rewrite(tent2m_commutator);")
      ~rules:(rules_file ~rules:[ "tent2m_commutator" ] ())
      ~edges:(edges_file ~ids:[ "some.other.edge" ] ())
      ~needles:[ "E6041"; "egison.certified_rewrites"; "does not declare" ]
      ();
  ]

(* Fail closed on the files themselves: a rule set or ledger the build cannot
   read is not an empty one, and a malformed pragma is a parse refusal rather
   than a silently empty claim. *)
let files_and_syntax =
  "unreadable evidence and a malformed pragma refuse" >::: [
    refuses "rules_missing"
      (source ~pragmas:"pragma Certified_Rewrite(tent2m_commutator);")
      ~rules:(fresh "no-rules.egison") ~edges:(edges_file ())
      ~needles:[ "E6042"; "could not be read" ] ();
    refuses "edges_missing"
      (source ~pragmas:"pragma Certified_Rewrite(tent2m_commutator);")
      ~rules:(rules_file ~rules:[ "tent2m_commutator" ] ())
      ~edges:(fresh "no-edges.json")
      ~needles:[ "E6042"; "proof-edge ledger" ] ();
    refuses "malformed_pragma"
      (source ~pragmas:"pragma Certified_Rewrite;")
      ~rules:(rules_file ()) ~edges:(edges_file ())
      ~needles:[ "Certified_Rewrite" ] ();
  ]

let suite =
  "certified_rewrite" >::: [
    baseline; shipped_rules; anchoring_edge; files_and_syntax;
  ]

let () = run_test_tt_main suite
