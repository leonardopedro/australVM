(*
   Part of the Austral project, under the Apache License v2.0 with LLVM Exceptions.
   See LICENSE file for details.

   SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
*)

(* The linearity ledger (docs/memsafe.md §3).

   LinearityCheck already refuses illegal programs. What it cannot give an
   auditor is a *handful of facts* a frozen verifier can re-check: its decision
   procedure is 700 lines of OCaml inside the compiler, which is the untrusted
   party in the memsafe design. So every point where the checker commits to a
   decision - "this value is acquired", "this is the one consumption", "this
   borrow starts/ends" - also records a row here.

   Two properties make the trace checkable rather than decorative:

   - Rows are tagged with the branch path they were recorded on. The checker
     walks *both* arms of an `if` from the same table, so a flat event stream
     would show a variable consumed twice; per-path timelines do not. Resolving
     rows to one timeline per maximal path is what turns the tree the checker
     really walks into the lines an automaton can accept.
   - Only linear-ish types are recorded, so the timelines quantify over exactly
     the resources whose conservation is the claim.

   Recording is off unless `--emit-linearity-ledger` was passed, so ordinary
   compilation does no work here and cannot be affected by a bug in this
   module. *)

type event =
  | Acquire
  | Consume
  | Reacquire
  | BorrowRead
  | BorrowWrite
  | Reborrow
  | Unborrow
  | Drop

let event_token (e: event): string =
  match e with
  | Acquire -> "acquire"
  | Consume -> "consume"
  | Reacquire -> "reacquire"
  | BorrowRead -> "borrow_read"
  | BorrowWrite -> "borrow_write"
  | Reborrow -> "reborrow"
  | Unborrow -> "unborrow"
  | Drop -> "drop"

(* The constructor names of docs/memsafe.mm0. Kept here so the emitter never
   invents a name the theory does not declare (scripts/verify-invariants
   cross-checks the artifact against the theory, same as it does for the
   Lean-side certificates). *)
let event_rule (e: event): string =
  match e with
  | Acquire -> "e_acq"
  | Consume -> "e_cons"
  | Reacquire -> "e_reacq"
  | BorrowRead -> "e_bor"
  | BorrowWrite -> "e_bw"
  | Reborrow -> "e_reb"
  | Unborrow -> "e_unbor"
  | Drop -> "e_drop"

type row = {
    var: string;
    ty: string;
    depth: int;
    event: event;
    path: (int * int) list;  (* innermost branch first: [(id, arm), ...] *)
  }

type timeline = {
    t_var: string;
    t_ty: string;
    t_path: (int * int) list;
    t_events: event list;
  }

(* ── recording state ───────────────────────────────────────────────────── *)

let enabled = ref false
let path: (int * int) list ref = ref []
let branch_ids = ref 0
let current: (string * string * row list ref) option ref = ref None
(* How many times the checker saw a variable used in the function being
   checked, by any type — including the ones the timeline ledger does not
   record. UL5's P2 pairs a release edge with its *source* consumption, and the
   released value is often a Free type (the checked-adapter union), so the
   count cannot come from the linear timelines alone. Keyed by function. *)
let uses: ((string * string), int) Hashtbl.t = Hashtbl.create 8
let current_uses: (string, int) Hashtbl.t = Hashtbl.create 8
(* Completed functions, most recent first. Reversed on export. *)
let completed: (string * string * row list) list ref = ref []

let set_enabled (b: bool): unit =
  enabled := b;
  if not b then begin
    path := [];
    current := None;
    completed := [];
    Hashtbl.reset uses;
    Hashtbl.reset current_uses
  end

let is_enabled (): bool = !enabled

let clear (): unit =
  path := [];
  branch_ids := 0;
  current := None;
  completed := [];
  Hashtbl.reset uses;
  Hashtbl.reset current_uses

(* Move the open function's use counts into the by-function table. Called when
   the function closes, whichever hook closes it. *)
let flush_uses (): unit =
  match !current with
  | Some (name, _, _) ->
      Hashtbl.iter
        (fun var n -> Hashtbl.replace uses (name, var) n)
        current_uses
  | None -> ()

let begin_function ~(name: string) ~(kind: string): unit =
  if !enabled then begin
    flush_uses ();
    (match !current with
     | Some (n, k, rows) -> completed := (n, k, List.rev !rows) :: !completed
     | None -> ());
    Hashtbl.reset current_uses
  end;
  path := [];
  current := Some (name, kind, ref [])

let end_function (): unit =
  if not !enabled then () else
  match !current with
  | Some (n, k, rows) ->
     flush_uses ();
     completed := (n, k, List.rev !rows) :: !completed;
     Hashtbl.reset current_uses;
     current := None
  | None -> ()

let next_branch (): int =
  let id = !branch_ids in
  branch_ids := id + 1;
  id

let with_arm (id: int) (arm: int) (f: unit -> 'a): 'a =
  if not !enabled then f ()
  else begin
    let saved = !path in
    path := (id, arm) :: saved;
    Fun.protect ~finally:(fun () -> path := saved) f
  end

let record ~(var: string) ~(ty: string) ~(depth: int) (event: event): unit =
  if not !enabled then () else
  match !current with
  | Some (_, _, rows) ->
     rows := { var; ty; depth; event; path = !path } :: !rows
  | None -> ()

(** Count [n] uses of [var] in the function being checked. Called by
    {!LinearityCheck} for every variable of the table, whatever its universe,
    because P2's released values are not always linear. *)
let note_use ~(var: string) ~(n: int): unit =
  if !enabled && n > 0 then
    Hashtbl.replace current_uses var
      (Option.value (Hashtbl.find_opt current_uses var) ~default:0 + n)

(** The use count recorded for a variable, `None` when the checker never saw it
    used in that function. *)
let uses_of ~(function_name: string) ~(var: string): int option =
  Hashtbl.find_opt uses (function_name, var)

(* ── path arithmetic ───────────────────────────────────────────────────── *)

(* `path` lists are innermost-first, so scope comparison (an event is on an
   execution path when its branch path is an outer prefix of it) works on the
   reversed lists. *)
let scope (outer: (int * int) list) (inner: (int * int) list): bool =
  let rec go a b =
    match a, b with
    | [], _ -> true
    | _ :: _, [] -> false
    | x :: a', y :: b' -> x = y && go a' b'
  in
  go (List.rev outer) (List.rev inner)

let path_label (p: (int * int) list): string =
  match p with
  | [] -> "entry"
  | _ ->
     String.concat "/"
       (List.rev_map (fun (id, arm) -> Printf.sprintf "b%d.a%d" id arm) p)

(* ── resolution ────────────────────────────────────────────────────────── *)

let timelines (rows: row list): timeline list =
  let add_unique (p: (int * int) list) (acc: (int * int) list list) =
    if List.exists (fun q -> q = p) acc then acc else acc @ [p]
  in
  let paths = List.fold_left (fun acc r -> add_unique r.path acc) [] rows in
  let maximal =
    List.filter
      (fun p -> not (List.exists (fun q -> q <> p && scope p q) paths))
      paths
  in
  let maximal =
    List.sort (fun a b -> String.compare (path_label a) (path_label b)) maximal
  in
  (* Variable order: first appearance in the function, so a timeline list is
     diffable across runs. *)
  let vars =
    List.fold_left
      (fun acc r -> if List.mem r.var acc then acc else acc @ [r.var])
      [] rows
  in
  List.concat_map
    (fun p ->
      List.filter_map
        (fun v ->
          let scoped =
            List.filter (fun r -> r.var = v && scope r.path p) rows
          in
          match scoped with
          | [] -> None
          | first :: _ ->
             Some {
                 t_var = v;
                 t_ty = first.ty;
                 t_path = p;
                 t_events = List.map (fun r -> r.event) scoped;
               })
        vars)
    maximal

(* ── JSON export ───────────────────────────────────────────────────────── *)

(** The functions checked since the last {!clear}, each with its rows. The P2
    pairing reads {!consumed_variables}; this is the raw form a caller (or a
    failure message) needs to see what the checker actually recorded. *)
let completed_functions (): (string * string * row list) list = List.rev !completed

(** The `(function, variable, uses)` triples P2's source half needs: how often
    the checker saw the variable used, and — for the linear types the timeline
    ledger records — whether every path consumes it exactly once, as the last
    event. The two are kept together because the released value is often a
    Free type (the checked-adapter union), which has no timeline at all: the
    count is then the whole source answer, and the automaton's per-path
    uniqueness is checked where it exists. A variable with a timeline whose
    path ends owned is *not* listed: that is a discipline the automaton
    rejects, not a consumption an edge may be paired with. *)
let consumed_variables (): (string * string * int) list =
  let consumes_once_on_a_path (t: timeline): bool =
    match List.rev t.t_events with
    | (Consume | Drop) :: rest ->
        not
          (List.exists
             (function Consume | Drop -> true | _ -> false)
             rest)
    | _ -> false
  in
  List.concat_map
    (fun (name, _kind, rows) ->
      let tls = timelines rows in
      let vars =
        let from_timelines =
          List.map (fun (t: timeline) -> t.t_var) tls
        in
        Hashtbl.fold
          (fun (fn, var) _ acc ->
            if String.equal fn name && not (List.mem var acc) then
              acc @ [ var ]
            else acc)
          uses from_timelines
      in
      List.filter_map
        (fun var ->
          let mine =
            List.filter (fun (t: timeline) -> String.equal t.t_var var) tls
          in
          match Hashtbl.find_opt uses (name, var) with
          | Some n when n > 0 && List.for_all consumes_once_on_a_path mine ->
              Some (name, var, n)
          | _ -> None)
        vars)
    (List.rev !completed)

let timeline_json (t: timeline): Yojson.Safe.t =
  `Assoc [
      ("var", `String t.t_var);
      ("ty", `String t.t_ty);
      ("path", `String (path_label t.t_path));
      ("events", `List (List.map (fun e -> `String (event_token e)) t.t_events));
    ]

let module_json ~(name: string)
    (functions: (string * string * row list) list): Yojson.Safe.t =
  `Assoc [
      ("name", `String name);
      ("functions",
       `List
         (List.map
            (fun (fn, kind, rows) ->
              `Assoc [
                  ("name", `String fn);
                  ("kind", `String kind);
                  ("timelines",
                   `List (List.map timeline_json (timelines rows)));
                ])
            functions));
    ]

let to_json_string ~(name: string)
    ~(functions: (string * string * row list) list): string =
  (* The same wrapper a ledger file has: one module, so a test or self-test
     can compare this string against a written file directly. *)
  Yojson.Safe.pretty_to_string
    (`Assoc [("modules", `List [module_json ~name functions])])

let write_json ~(path: string) ~(name: string): unit =
  let existing: Yojson.Safe.t list =
    if Sys.file_exists path then
      try
        match Yojson.Safe.from_file path with
        | `Assoc fields ->
           (match List.assoc_opt "modules" fields with
            | Some (`List items) -> items
            | _ -> [])
        | _ -> []
      with Yojson.Json_error _ -> []
    else
      []
  in
  let ours = module_json ~name (List.rev !completed) in
  let others =
    List.filter
      (fun j ->
        match Yojson.Safe.Util.member "name" j with
        | `String n -> n <> name
        | _ -> false)
      existing
  in
  let modules =
    List.sort
      (fun a b ->
        let n j =
          match Yojson.Safe.Util.member "name" j with
          | `String s -> s
          | _ -> ""
        in
        String.compare (n a) (n b))
      (ours :: others)
  in
  let oc = open_out path in
  output_string oc (Yojson.Safe.pretty_to_string (`Assoc [("modules", `List modules)]));
  close_out oc
