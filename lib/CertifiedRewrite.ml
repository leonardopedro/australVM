(* CertifiedRewrite.ml — E7.1 / extended.md EX4, module-level admission.

   `pragma Certified_Rewrite(<rule>)` says this module's goals may be
   canonicalized with a named rule before they reach `LiquidWhy3`. A rewrite
   changes the goal, so an unproved rule changes what gets proved: the pragma is
   a *claim* that the rule's soundness is recorded, and this module refuses the
   build unless the name resolves to a rule the project has already proved.

   There is exactly one registry, the committed rule set that the proof script
   reads: `stdlib/egison/rules/certified_rewrites.egison`
   (`scripts/egison-certified-rewrites`), override `AUSTRALVM_CERTIFIED_REWRITES`.
   A rule is in that file only with a `logos iso` equivalence witness, and the
   whole set is anchored by the `egison.certified_rewrites` edge in
   `mm0/trusted_edges.json`; this module checks that the edge is still declared,
   so the admission cannot outlive the evidence it names. There is deliberately
   no second registry here: the rule file is the source of truth, and the
   compiler only reads it.

   Missing is not the same as empty: with no rule file, the only module that
   compiles is one that declares no `Certified_Rewrite`. *)

open Common
open Error

let registry_env = "AUSTRALVM_CERTIFIED_REWRITES"
let edges_env = "AUSTRALVM_TRUSTED_EDGES"
let pragma_kind = "Certified_Rewrite"
let edge_id = "egison.certified_rewrites"
let unregistered_code = "E6041"
let unreadable_code = "E6042"

(** The rule names a module declares, in source order. *)
let declared_rules (pragmas : pragma list) : string list =
  List.filter_map
    (function
      | LiquidPragma (kind, rule)
        when String.lowercase_ascii (String.trim kind)
             = String.lowercase_ascii pragma_kind ->
        Some (String.trim rule)
      | _ -> None)
    pragmas

let rec find_up (start : string) (relative : string) (hops : int) :
  string option =
  if hops = 0 then None
  else
    let candidate = Filename.concat start relative in
    if Sys.file_exists candidate then Some candidate
    else
      let parent = Filename.dirname start in
      if parent = start then None else find_up parent relative (hops - 1)

let relative_registry = "stdlib/egison/rules/certified_rewrites.egison"

let registry_path () : string option =
  match Sys.getenv_opt registry_env with
  | Some path when String.trim path <> "" -> Some (String.trim path)
  | _ -> (
      match find_up (Sys.getcwd ()) relative_registry 8 with
      | Some path -> Some path
      | None -> find_up (Filename.dirname Sys.executable_name) relative_registry 8)

(** The rule names a rule file declares. The grammar is the proof script's:
    a line that opens a block is `rewrite <name>` or `@certified_rewrite
    <name>`; every other line belongs to that block. Only the names matter
    here — whether each block carries `lhs`/`rhs`/`site` and whether the proof
    holds is `scripts/egison-certified-rewrites`'s question, and the compiler
    does not re-decide it. *)
let rules_of_file (path : string) : (string list, string) result =
  try
    let channel = open_in_bin path in
    let names = ref [] in
    (try
       while true do
         let line = String.trim (input_line channel) in
         if line <> "" && line.[0] <> '#' then begin
           let word, rest =
             match String.index_opt line ' ' with
             | Some i -> (String.sub line 0 i, String.sub line (i + 1) (String.length line - i - 1))
             | None -> (line, "")
           in
           if word = "rewrite" || word = "@certified_rewrite" then
             let name = String.trim rest in
             if name <> "" then names := name :: !names
         end
       done
     with End_of_file -> close_in channel);
    Ok (List.rev !names)
  with Sys_error message -> Error message

(** The edge ids the proof ledger declares, plus the path read. The ledger is
    found above the rule file (`mm0/trusted_edges.json`), so the two travel
    together in a checkout. *)
let edges_path (registry : string) : string =
  match Sys.getenv_opt edges_env with
  | Some value when String.trim value <> "" -> String.trim value
  | _ -> (
      let start = Filename.dirname registry in
      match find_up start "mm0/trusted_edges.json" 8 with
      | Some path -> path
      | None -> Filename.concat start "trusted_edges.json")

let edge_ids (registry : string) : (string * string list, string) result =
  let path = edges_path registry in
  try
    let json = Yojson.Basic.from_file path in
    let ids =
      match Yojson.Basic.Util.member "edges" json with
      | `List edges ->
        List.filter_map
          (fun edge ->
             match Yojson.Basic.Util.member "id" edge with
             | `String id when String.trim id <> "" -> Some (String.trim id)
             | _ -> None)
          edges
      | _ -> []
    in
    Ok (path, ids)
  with
  | Sys_error message -> Error (Printf.sprintf "%s: %s" path message)
  | Yojson.Json_error message -> Error (Printf.sprintf "%s: %s" path message)

let refuse (code : string) (text : string list) : 'a =
  austral_raise GenericError
    (ErrorText.Text
       (Printf.sprintf
          "%s: this module declares a certified rewrite the build cannot \
           justify, so no goal is simplified and nothing is emitted.  "
          code)
     :: List.concat_map (fun line -> [ ErrorText.Text line ]) text
     @ [ ErrorText.Break ])

let check (pragmas : pragma list) : unit =
  match declared_rules pragmas with
  | [] -> ()
  | rules ->
    let registry =
      match registry_path () with
      | Some path -> path
      | None ->
        refuse unregistered_code [
          Printf.sprintf
            "`pragma Certified_Rewrite(%s)` requires the proved rule set, and \
             `stdlib/egison/rules/certified_rewrites.egison` was not found \
             (override: AUSTRALVM_CERTIFIED_REWRITES)."
            (String.concat "`, `" rules);
          "A rule joins that file only after `scripts/egison-certified-rewrites` \
           proves it with a `logos iso` witness." ]
    in
    (match rules_of_file registry with
     | Error message ->
       refuse unreadable_code [
         Printf.sprintf "The certified-rewrite rule set `%s` could not be read: %s."
           registry message;
         "An unreadable rule set is not an empty one: the build refuses rather \
          than guessing which rules it held." ]
     | Ok registered ->
       let unknown =
         List.filter (fun rule -> not (List.mem rule registered)) rules
       in
       if unknown <> [] then
         refuse unregistered_code [
           Printf.sprintf
             "`pragma Certified_Rewrite(%s)` names %s the committed rule set \
              `%s` does not hold."
             (String.concat "`, `" unknown)
             (if List.length unknown = 1 then "a rule" else "rules")
             registry;
           "A rewrite changes the goal, so an unproved rule would change what \
            gets proved. `scripts/egison-certified-rewrites check` is what puts \
            a rule there, with its witness.";
           Printf.sprintf "Rules in the set: %s."
             (if registered = [] then "none"
              else String.concat ", " registered) ];
       let (edges_file, edges) =
         match edge_ids registry with
         | Ok (path, ids) -> (path, ids)
         | Error message ->
           refuse unreadable_code [
             Printf.sprintf
               "The proof-edge ledger `%s` could not be read: %s." (edges_path registry)
               message;
             "The rule set is anchored by an edge there, so the ledger is part \
              of the admission, not a comment." ]
       in
       if not (List.mem edge_id edges) then
         refuse unregistered_code [
           Printf.sprintf
             "The rule set is anchored by edge `%s`, which `%s` does not declare."
             edge_id edges_file;
           "The edge is what keeps a rule from being trusted twice: a rewrite's \
            admission is a declared, checked edge, not a new category." ])
