(* LratBvCheck.ml — the UL4b certificate, re-checked by the compiler itself.

   `prob_kernel::bvcert` turns the obligations a placement plan implies into a
   refutation: a DIMACS CNF plus an LRAT derivation. `HardwareBoundsGate` reads
   the two files the gate wrote and checks them *here*, in this process, so the
   compiler never takes its own writer's word for the proof and never needs an
   external checker to be installed.

   The semantics are `prob_kernel::lrat`'s, and deliberately only its RUP
   fragment: every added clause must be derivable by reverse unit propagation
   from the hints it names, deletions are honoured, and the proof must end by
   deriving the empty clause. A negative hint asks for a RAT step, which this
   checker does not implement — it is refused, never ignored, because a hint
   shape a checker cannot read must not read as a pass.

   What this is not: it does not check the plan (that is the bridge's gate), it
   does not check that the CNF is *the* formula the plan implies, and it does
   not re-hash the file. It checks one thing: the LRAT text is a refutation of
   the DIMACS text next to it. *)

type checked = {
  clauses: int;
  additions: int;
  deletions: int;
  empty_clause_id: int;
}

exception Bad of string

let bad fmt = Printf.ksprintf (fun message -> raise (Bad message)) fmt

(* The DIMACS/LRAT files are ASCII with ' '/'\t'/'\r' separators; a split on
   those is enough and keeps this module free of an extra library dependency. *)
let words (line: string) : string list =
  let out = ref [] in
  let start = ref (-1) in
  let flush at =
    if !start >= 0 then begin
      out := String.sub line !start (at - !start) :: !out;
      start := -1
    end
  in
  String.iteri
    (fun i c ->
      match c with
      | ' ' | '\t' | '\r' -> flush i
      | _ -> if !start < 0 then start := i)
    line;
  flush (String.length line);
  List.rev !out

let parse_int (token: string) (what: string) (line: int) : int =
  match int_of_string_opt token with
  | Some value -> value
  | None -> bad "LRAT parse error at line %d: `%s` in the %s field is not an integer" line token what

(* `p cnf <vars> <clauses>`, then one clause per line ending in 0. A clause may
   span lines, so the literals are accumulated until the terminating 0. *)
let parse_dimacs (text: string) : int * int array list =
  let num_vars = ref None in
  let declared = ref None in
  let clauses = ref [] in
  let current = ref [] in
  let line_no = ref 0 in
  String.split_on_char '\n' text
  |> List.iter (fun raw ->
         incr line_no;
         let line = String.trim raw in
         if line = "" || (String.length line > 0 && line.[0] = 'c') then ()
         else if String.length line >= 6 && String.sub line 0 6 = "p cnf " then begin
           match words (String.sub line 6 (String.length line - 6)) with
           | vars :: count :: _ ->
               num_vars := int_of_string_opt vars;
               declared := int_of_string_opt count;
               if !num_vars = None || !declared = None then
                 bad "LRAT parse error at line %d: malformed `p cnf` header" !line_no
           | _ -> bad "LRAT parse error at line %d: malformed `p cnf` header" !line_no
         end
         else
           List.iter
             (fun token ->
               match int_of_string_opt token with
               | None -> bad "LRAT parse error at line %d: `%s` is not a literal" !line_no token
               | Some 0 ->
                   clauses := Array.of_list (List.rev !current) :: !clauses;
                   current := []
               | Some lit -> current := lit :: !current)
             (words line));
  if !current <> [] then bad "LRAT parse error: unterminated clause (no trailing 0)";
  let num_vars =
    match !num_vars with Some vars -> vars | None -> bad "LRAT parse error: no `p cnf` header"
  in
  let clauses = List.rev !clauses in
  (match !declared with
  | Some declared when declared <> List.length clauses ->
      bad "the `p cnf` header declares %d clauses but the file holds %d" declared
        (List.length clauses)
  | _ -> ());
  List.iteri
    (fun index clause ->
      Array.iter
        (fun lit ->
          if abs lit > num_vars then
            bad "clause %d uses literal %d, but the formula declares %d variables"
              (index + 1) lit num_vars)
        clause)
    clauses;
  (num_vars, clauses)

type step =
  | Add of int * int array * int list
  | Delete of int list

(* `<id> <lits> 0 <hints> 0`, `d <ids> 0`, `c …` comments. *)
let parse_lrat (text: string) : step list =
  let steps = ref [] in
  let line_no = ref 0 in
  String.split_on_char '\n' text
  |> List.iter (fun raw ->
         incr line_no;
         let line = String.trim raw in
         if line = "" || (String.length line > 0 && line.[0] = 'c') then ()
         else
           match words line with
           | [] -> ()
           | "d" :: rest ->
               let ids =
                 List.filter_map
                   (fun token ->
                     let id = parse_int token "deletion" !line_no in
                     if id = 0 then None
                     else if id < 0 then
                       bad "LRAT parse error at line %d: a deletion names a negative clause id"
                         !line_no
                     else Some id)
                   rest
               in
               steps := Delete ids :: !steps
           | head :: rest ->
               let id = parse_int head "clause id" !line_no in
               if id <= 0 then bad "LRAT parse error at line %d: clause ids are positive" !line_no;
               let literals, rest =
                 let rec take acc = function
                   | [] -> (List.rev acc, [])
                   | token :: rest ->
                       let lit = parse_int token "clause" !line_no in
                       if lit = 0 then (List.rev acc, rest) else take (lit :: acc) rest
                 in
                 take [] rest
               in
               let hints =
                 let rec take acc = function
                   | [] -> List.rev acc
                   | token :: rest ->
                       let hint = parse_int token "hint" !line_no in
                       if hint = 0 then List.rev acc else take (hint :: acc) rest
                 in
                 take [] rest
               in
               steps := Add (id, Array.of_list literals, hints) :: !steps);
  List.rev !steps

exception Conflict

(* Reverse unit propagation: negate the clause, then walk the hints in order —
   each must be unit (propagate it) or falsified (a conflict, which is the
   goal). A satisfied hint is not a RUP step. *)
let rup (db: int array option array) (num_vars: int) (id: int) (clause: int array)
    (hints: int list) : unit =
  let assign = Hashtbl.create 64 in
  let tautology = ref false in
  Array.iter
    (fun lit ->
      if lit = 0 then bad "a clause holds an embedded 0";
      if abs lit > num_vars then
        bad "clause %d uses literal %d, but the formula declares %d variables" id lit num_vars;
      let var = abs lit and value = lit < 0 in
      match Hashtbl.find_opt assign var with
      | Some prev when prev <> value -> tautology := true
      | _ -> Hashtbl.replace assign var value)
    clause;
  if not !tautology then begin
    let found = ref false in
    (try
       List.iter
         (fun hint ->
           if hint <= 0 then
             bad "hint -%d asks for a RAT step; this checker implements RUP only"
               (abs hint);
           let hint_clause =
             if hint >= 1 && hint <= Array.length db then db.(hint - 1)
             else None
           in
           match hint_clause with
           | None -> bad "hint names clause %d, which is not in the database" hint
           | Some hint_clause ->
               let unassigned = ref [] and satisfied = ref false in
               Array.iter
                 (fun lit ->
                   if not !satisfied then
                     match Hashtbl.find_opt assign (abs lit) with
                     | Some value -> if value = (lit > 0) then satisfied := true
                     | None -> unassigned := lit :: !unassigned)
                 hint_clause;
               if !satisfied then
                 bad "hint clause %d is neither unit nor falsified, so the step is not RUP"
                   hint;
               (match !unassigned with
               | [] ->
                   found := true;
                   raise Conflict
               | [lit] -> Hashtbl.replace assign (abs lit) (lit > 0)
               | _ ->
                   bad "hint clause %d is neither unit nor falsified, so the step is not RUP"
                     hint))
         hints
     with Conflict -> ());
    if not !found then
      bad "unit propagation over clause %d's hints found no conflict, so it is not RUP" id
  end

let grow (db: int array option array ref) (id: int) : unit =
  let old = !db in
  if id > Array.length old then begin
    let next = Array.make (max id (2 * Array.length old)) None in
    Array.blit old 0 next 0 (Array.length old);
    db := next
  end

(* Check an LRAT derivation against a CNF. `Error` is the first thing that does
   not hold, with the clause it is about — the same posture as the Rust
   checker's error enum, so a refusal reads the same from either side. *)
let check (dimacs_text: string) (lrat_text: string) : (checked, string) result =
  try
    let num_vars, clauses = parse_dimacs dimacs_text in
    let steps = parse_lrat lrat_text in
    let db = ref (Array.of_list (List.map (fun clause -> Some clause) clauses)) in
    let additions = ref 0 and deletions = ref 0 in
    let empty_clause_id = ref 0 and last_add_was_empty = ref false in
    List.iter
      (function
        | Add (id, clause, hints) ->
            if id = 0 || (id <= Array.length !db && (!db).(id - 1) <> None) then
              bad "clause id %d is added twice" id;
            Array.iter
              (fun lit ->
                if abs lit > num_vars then
                  bad "clause %d uses literal %d, but the formula declares %d variables" id
                    lit num_vars)
              clause;
            rup !db num_vars id clause hints;
            grow db id;
            (!db).(id - 1) <- Some clause;
            incr additions;
            last_add_was_empty := Array.length clause = 0;
            if Array.length clause = 0 then empty_clause_id := id
        | Delete ids ->
            List.iter
              (fun id ->
                if id >= 1 && id <= Array.length !db && (!db).(id - 1) <> None then begin
                  (!db).(id - 1) <- None;
                  incr deletions
                end
                else bad "deletion of unknown clause %d" id)
              ids;
            last_add_was_empty := false)
      steps;
    if not !last_add_was_empty then
      bad "the proof does not end by deriving the empty clause";
    Ok
      {
        clauses = List.length clauses;
        additions = !additions;
        deletions = !deletions;
        empty_clause_id = !empty_clause_id;
      }
  with Bad message -> Error message

let read_file (path: string) : (string, string) result =
  try Ok (In_channel.with_open_bin path In_channel.input_all)
  with Sys_error message -> Error message

(* The entry point the gate uses: the two paths it wrote, and nothing else. *)
let verify_files ~(dimacs: string) ~(lrat: string) : (checked, string) result =
  match read_file dimacs with
  | Error message -> Error (Printf.sprintf "the certificate %s could not be read: %s" dimacs message)
  | Ok dimacs_text -> (
      match read_file lrat with
      | Error message -> Error (Printf.sprintf "the proof %s could not be read: %s" lrat message)
      | Ok lrat_text -> check dimacs_text lrat_text)

(* The text a refusal quotes: what was checked, and that it *was* checked. *)
let describe (checked: checked) : string =
  Printf.sprintf
    "the DIMACS/LRAT pair re-checks in-process (empty clause %d after %d clauses, %d additions, %d deletions)"
    checked.empty_clause_id checked.clauses checked.additions checked.deletions
