(* extended.md EX7a controls:
   - an unlisted environment read in `lib/` fails the drift test;
   - two distinct field splits that concatenate identically hash differently;
   - a tagged `None` and `Some ""` are distinct cache-key inputs. *)

open OUnit2

let rec find_root dir hops =
  if hops = 0 then None
  else if Sys.file_exists (Filename.concat dir "lib/liquid/LiquidWhy3.ml") then
    Some dir
  else
    let parent = Filename.dirname dir in
    if parent = dir then None else find_root parent (hops - 1)

let source_root () =
  let candidates =
    (match Sys.getenv_opt "DUNE_SOURCEROOT" with
     | Some d when d <> "" -> [ d ]
     | _ -> [])
    @ [ Sys.getcwd (); Filename.dirname Sys.executable_name ]
  in
  match List.find_map (fun d -> find_root d 8) candidates with
  | Some root -> root
  | None -> failwith "EnvDriftTest: cannot find the source root (lib/liquid)"

let lib_files () =
  let root = source_root () in
  let collect dir =
    let names =
      try Sys.readdir dir |> Array.to_list
      with Sys_error _ -> []
    in
    List.filter_map
      (fun name ->
        if Filename.check_suffix name ".ml" then
          Some (Filename.concat dir name)
        else None)
      names
  in
  collect (Filename.concat root "lib")
  @ collect (Filename.concat root "lib/liquid")

let env_literal_re = Str.regexp "\"\\(AUSTRAL\\|AUSTRALVM\\|AVM\\|WHY3\\|UNFER\\|EGISON\\|CPS\\)_[A-Z0-9_]+\""

let env_literals_in path =
  let ic = open_in path in
  let n = in_channel_length ic in
  let text = really_input_string ic n in
  close_in ic;
  let found = ref [] in
  let pos = ref 0 in
  (try
     while true do
       let p = Str.search_forward env_literal_re text !pos in
       let m = Str.matched_string text in
       found := String.sub m 1 (String.length m - 2) :: !found;
       pos := p + String.length m
     done
   with Not_found -> ());
  !found

let test_every_env_literal_is_inventoried _ =
  let files = lib_files () in
  assert_bool "no lib/*.ml files found — wrong deps?" (files <> []);
  let unlisted = ref [] in
  List.iter
    (fun path ->
      List.iter
        (fun name ->
          if not (EnvInventory.known name) then
            unlisted := (path, name) :: !unlisted)
        (env_literals_in path))
    files;
  assert_bool
    ("env variables read in lib/ are not in EnvInventory: "
     ^ String.concat ", "
         (List.map (fun (p, n) -> n ^ " (" ^ p ^ ")") !unlisted))
    (!unlisted = [])

let test_a_field_split_cannot_collide _ =
  let a =
    EnvInventory.digest_fields [ ("a", "bc") ]
  in
  let b =
    EnvInventory.digest_fields [ ("ab", "c") ]
  in
  assert_bool "two distinct field splits hashed alike" (a <> b);
  assert_bool "the framing itself is not injective"
    (EnvInventory.frame "a" "bc" <> EnvInventory.frame "ab" "c")

let test_option_tags_are_distinct _ =
  assert_bool "None and Some \"\" encoded identically"
    (EnvInventory.frame_option "x" None
     <> EnvInventory.frame_option "x" (Some ""));
  assert_bool "a None tag collided with a value"
    (EnvInventory.frame_option "x" None
     <> EnvInventory.frame_option "x" (Some "none"))

let suite =
  "EX7a env drift" >::: [
    "every env literal is inventoried"
      >:: test_every_env_literal_is_inventoried;
    "a field split cannot collide" >:: test_a_field_split_cannot_collide;
    "option tags are distinct" >:: test_option_tags_are_distinct;
  ]

let () = run_test_tt_main suite
