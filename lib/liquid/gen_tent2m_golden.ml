(* Build-time only: dune runs this (see lib/liquid/dune) to turn
   `golden/tent2m-goals.txt` into the module `Tent2mGolden`.

   The golden is *generated* rather than read at run time because a test-time
   path read is not a declared dependency: dune stages only what a stanza
   depends on, so on a clean `_build` the golden would be absent while it sits
   in the source tree — the failure the test would then report is a missing
   file, not the figure drift it exists to see. Generating a module that the
   library the test already links provides makes the golden a compile
   dependency, so the only way this test fails is on the goal set itself.

   The input is `id<TAB>body` per line, exactly as
   `cargo run -p prob_kernel --example tent2m_goals` prints it, with `#` lines
   as comments. A line that is not that shape is a hard error: silently
   dropping a goal is what a parity pin cannot afford. *)

let read_lines path =
  let ic = open_in path in
  let rec go acc =
    match input_line ic with
    | line -> go (line :: acc)
    | exception End_of_file ->
        close_in ic;
        List.rev acc
  in
  go []

let is_blank_or_comment line =
  let s = String.trim line in
  s = "" || s.[0] = '#'

let split_goal ~path line =
  match String.index_opt line '\t' with
  | Some i ->
      let id = String.trim (String.sub line 0 i) in
      let body =
        String.trim
          (String.sub line (i + 1) (String.length line - i - 1))
      in
      if id = "" || body = "" then begin
        Printf.eprintf "%s: empty id or body in: %s\n" path line;
        exit 1
      end;
      id ^ "\t" ^ body
  | None ->
      Printf.eprintf "%s: not `id<TAB>body`: %s\n" path line;
      exit 1

let () =
  let path = Sys.argv.(1) in
  let goals =
    List.filter (fun l -> not (is_blank_or_comment l)) (read_lines path)
    |> List.map (split_goal ~path)
  in
  if goals = [] then begin
    Printf.eprintf "%s: no goals\n" path;
    exit 1
  end;
  print_string
    "(* Generated from lib/liquid/golden/tent2m-goals.txt by dune; do not edit.\n\
    \   Regenerate by running `cargo run -p prob_kernel --example \
     tent2m_goals`\n\
    \   and replacing the goal lines in the golden file. *)\n";
  print_string "let goals : string list =\n  [\n";
  List.iter (fun goal -> Printf.printf "    \"%s\";\n" (String.escaped goal)) goals;
  print_string "  ]\n"
