(* Build-time only: dune runs this (see lib/liquid/dune) to turn a goal golden
   into the OCaml module of that name — `Tent2mGolden` from
   `golden/tent2m-goals.txt`, `CrtGolden` from `golden/crt-goals.txt`.

   The golden is *generated* rather than read at run time because a test-time
   path read is not a declared dependency: dune stages only what a stanza
   depends on, so on a clean `_build` the golden would be absent while it sits
   in the source tree — the failure the test would then report is a missing
   file, not the figure drift it exists to see. Generating a module that the
   library the test already links provides makes the golden a compile
   dependency, so the only way a parity test fails is on the goal set itself.

   Two goldens, one generator: the input shape is the same in both cases
   (`id<TAB>body` per line, exactly as the sibling `unfer` examples print it,
   with `#` lines as comments), so the only thing that differs is the module
   name and the file. A second copy of this walker would be a second place for
   a silently-dropped goal to hide.

   Usage: gen_goal_golden <ModuleName> <golden path>. A line that is not
   `id<TAB>body` is a hard error: silently dropping a goal is what a parity pin
   cannot afford. *)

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
  if Array.length Sys.argv <> 3 then begin
    Printf.eprintf "usage: %s <ModuleName> <golden path>\n" Sys.argv.(0);
    exit 2
  end;
  let module_name = Sys.argv.(1) in
  let path = Sys.argv.(2) in
  let goals =
    List.filter (fun l -> not (is_blank_or_comment l)) (read_lines path)
    |> List.map (split_goal ~path)
  in
  if goals = [] then begin
    Printf.eprintf "%s: no goals\n" path;
    exit 1
  end;
  Printf.printf
    "(* %s, generated from %s by dune; do not edit.\n\
    \   Regenerate by running scripts/regen-goal-golden (see the script's\n\
    \   header for the sibling `unfer` example it invokes). *)\n"
    module_name path;
  print_string "let goals : string list =\n  [\n";
  List.iter (fun goal -> Printf.printf "    \"%s\";\n" (String.escaped goal)) goals;
  print_string "  ]\n"
