(*
   Part of the Austral project, under the Apache License v2.0 with LLVM Exceptions.
   See LICENSE file for details.

   SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception

   UL1 acceptance, driven through the real compiler: a module declares its
   hardware lane with `pragma Liquid_Profile(<lane>)` instead of the build
   environment carrying `AUSTRAL_HW_LANE`.

   Every case is about what a user sees. A declared lane reaches the gate (the
   `HW GATE:` line names it); a lane the vocabulary does not know is `E6001`
   rather than a silent fallback to `emit`; a module that names two different
   lanes is refused instead of one of them winning; and the environment stays
   the fallback for a tree that has not been annotated yet — with the module's
   own declaration winning when both are present, because the module is what
   the claim is about.

   The certificate startup cost is a couple of seconds per compiler run
   (Pervasive, Memory, then the module), so the cases are small and share the
   same fixture shape.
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

(* `AUSTRAL_BIN` first (the CLI passes it), else the `bin/` beside the test
   executable. The dependency in `dune` makes `dune runtest` build it. *)
let compiler () =
  match Sys.getenv_opt "AUSTRAL_BIN" with
  | Some p -> p
  | None ->
     let rec search dir hops =
       let candidate = Filename.concat dir "bin/austral.exe" in
       if Sys.file_exists candidate then candidate
       else if hops = 0 then
         failwith
           "hw_lane_pragma: no bin/austral.exe above the test executable; \
            build the compiler (dune build bin/) or set AUSTRAL_BIN"
       else search (Filename.dirname dir) (hops - 1)
     in
     search (Filename.dirname Sys.executable_name) 4

let workdir () = Filename.concat (Filename.dirname Sys.executable_name) "hw-lane-scratch"

let compile ?(env = "") ~(name : string) (source : string) : int * string =
  let dir = workdir () in
  (try Unix.mkdir dir 0o755 with _ -> ());
  let src = Filename.concat dir (name ^ ".aum") in
  let err = Filename.concat dir (name ^ ".err") in
  write_file src source;
  let out = Filename.concat dir (name ^ ".c") in
  let cmd =
    Printf.sprintf "%s%s compile --target-type=c --no-entrypoint --output=%s %s 2>%s"
      env (Filename.quote (compiler ())) (Filename.quote out) (Filename.quote src)
      (Filename.quote err)
  in
  let rc = Sys.command cmd in
  let stderr = try read_file err with _ -> "" in
  (rc, stderr)

(* One fixture, parameterised by its module-level pragmas: a `while` loop so a
   SIRK/PCNL lane has a step loop to claim a seam on, and so the lane name that
   reaches the gate is visible in the `HW GATE:` line. *)
let source ~(pragmas : string) : string =
  Printf.sprintf
    {|%s
module body LaneDecl is
    function CountDown(n: Int64): Int64 is
        var i: Int64 := n;
        var steps: Int64 := 0;
        while i > 0 do
            steps := steps + 1;
            i := i - 1;
        end while;
        return steps;
    end;

    function main(): ExitCode is
        CountDown(3);
        return ExitSuccess();
    end;
end module body.
|}
    pragmas

(* The cases below are about the pragma, so the environment must not decide
   them: a developer shell or CI image that exports a lane would otherwise
   turn the undeclared control into a different test. *)
let isolated = "env -u AUSTRAL_HW_LANE "

let admits name source ~lane =
  name >:: fun _ ->
  let rc, err = compile ~env:isolated ~name source in
  assert_bool
    (Printf.sprintf "%s should compile, but exited %d:\n%s" name rc err)
    (rc = 0);
  let needle = Printf.sprintf "HW GATE: LaneDecl admitted in the %s lane" lane in
  assert_bool
    (Printf.sprintf "%s: stderr does not contain %S:\n%s" name needle err)
    (contains ~needle err)

let refuses name source ~needles =
  name >:: fun _ ->
  let rc, err = compile ~env:isolated ~name source in
  assert_bool
    (Printf.sprintf "%s should be refused, but exited 0:\n%s" name err)
    (rc <> 0);
  List.iter
    (fun needle ->
      assert_bool
        (Printf.sprintf "%s: stderr does not contain %S:\n%s" name needle err)
        (contains ~needle err))
    needles

(* The pragma is the declaration: it reaches the gate by name, in both the bare
   and the quoted spelling. *)
let declared =
  "declared lane reaches the gate" >::: [
    admits "declared_sirk" (source ~pragmas:"pragma Liquid_Profile(Sirk);")
      ~lane:"sirk";
    admits "declared_quoted" (source ~pragmas:"pragma Liquid_Profile(\"Sirk\");")
      ~lane:"sirk";
    admits "declared_emit" (source ~pragmas:"pragma Liquid_Profile(Emit);")
      ~lane:"emit";
    (* The control: the same module with no declaration is the `emit` lane,
       which is what the environment used to decide for every module. *)
    admits "undeclared_is_emit" (source ~pragmas:"") ~lane:"emit";
  ]

(* A module-level declaration beats the environment, and a lane nobody declared
   in is still refused rather than silently dropped. *)
let precedence =
  "declaration, environment and the vocabulary" >::: [
    ("the module's lane wins over the environment" >:: fun _ ->
     let module_name = "env_conflict" in
     let dir = workdir () in
     (try Unix.mkdir dir 0o755 with _ -> ());
     let src = Filename.concat dir (module_name ^ ".aum") in
     let out = Filename.concat dir (module_name ^ ".c") in
     let err = Filename.concat dir (module_name ^ ".err") in
     write_file src (source ~pragmas:"pragma Liquid_Profile(Sirk);");
     let cmd =
       Printf.sprintf
         "AUSTRAL_HW_LANE=pcnl %s compile --target-type=c --no-entrypoint \
          --output=%s %s 2>%s"
         (Filename.quote (compiler ())) (Filename.quote out) (Filename.quote src)
         (Filename.quote err)
     in
     let rc = Sys.command cmd in
     let stderr = try read_file err with _ -> "" in
     assert_bool
       (Printf.sprintf "should compile in the declared lane, exited %d:\n%s" rc
          stderr)
       (rc = 0);
     assert_bool
       (Printf.sprintf "the pragma did not win over AUSTRAL_HW_LANE:\n%s" stderr)
       (contains ~needle:"HW GATE: LaneDecl admitted in the sirk lane" stderr));
    ("the environment is still the fallback" >:: fun _ ->
     let dir = workdir () in
     (try Unix.mkdir dir 0o755 with _ -> ());
     let src = Filename.concat dir "env_fallback.aum" in
     let out = Filename.concat dir "env_fallback.c" in
     let err = Filename.concat dir "env_fallback.err" in
     write_file src (source ~pragmas:"");
     let cmd =
       Printf.sprintf
         "AUSTRAL_HW_LANE=pcnl %s compile --target-type=c --no-entrypoint \
          --output=%s %s 2>%s"
         (Filename.quote (compiler ())) (Filename.quote out) (Filename.quote src)
         (Filename.quote err)
     in
     ignore (Sys.command cmd);
     let stderr = try read_file err with _ -> "" in
     assert_bool
       (Printf.sprintf "AUSTRAL_HW_LANE=pcnl did not reach the gate:\n%s" stderr)
       (contains ~needle:"in the pcnl lane" stderr));
    refuses "unknown_lane"
      (source ~pragmas:"pragma Liquid_Profile(Bogus);")
      ~needles:[ "E6001"; "`bogus` is not a lowering lane" ];
    refuses "conflicting_lanes"
      (source
         ~pragmas:"pragma Liquid_Profile(Sirk);\npragma Liquid_Profile(Pcnl);")
      ~needles:[ "E6001"; "conflicting hardware lanes"; "`sirk`, `pcnl`" ];
    refuses "malformed_pragma" (source ~pragmas:"pragma Liquid_Profile;")
      ~needles:[ "Liquid_Profile" ];
  ]

let suite =
  "hw_lane_pragma" >::: [ declared; precedence ]

let () = run_test_tt_main suite
