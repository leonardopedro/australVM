(*
   Part of the Austral project, under the Apache License v2.0 with LLVM Exceptions.
   See LICENSE file for details.

   SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception

   EX4b: certified rewrite canonicalization before goals reach Why3.

   `lib/CertifiedRewrite.ml` admits a module's `pragma Certified_Rewrite(<rule>)`
   against the committed rule set. This module applies the admitted rules to
   LiquidConstraints goal bodies at the A1 integer-expression AST level, not by
   raw substring replacement: a rule matches a parsed expression, so whitespace,
   comments and identifiers are never corrupted. The committed liquid-scope
   rules carry the Tent2M ±1-commutator/Fock sign identities and the M = 8,
   order-6 Mehler/Bernoulli cross-multiplied constants.
*)

open Common

type expr =
  | Const of Z.t
  | Var of string
  | Pvar of string
  | Add of expr * expr
  | Sub of expr * expr
  | Mul of expr * expr
  | Div of expr * expr
  | Neg of expr

type rule = {
  name : string;
  lhs : expr;
  rhs : expr;
  scope : string;
}

type token = {
  kind : [ `Int | `Var | `Op | `Other ];
  text : string;
  start : int;
  stop : int;
}

let is_ident_start c =
  (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || c = '_'

let is_ident_char c =
  is_ident_start c || (c >= '0' && c <= '9') || c = '\''

let is_digit c = c >= '0' && c <= '9'

let tokenize (s : string) : token list =
  let n = String.length s in
  let out = ref [] in
  let add kind start stop =
    out := { kind; text = String.sub s start (stop - start); start; stop } :: !out
  in
  let rec skip_comment i =
    if i + 1 >= n then n
    else if s.[i] = '(' && s.[i + 1] = '*' then begin
      let rec go j depth =
        if j + 1 >= n then n
        else if s.[j] = '(' && s.[j + 1] = '*' then go (j + 2) (depth + 1)
        else if s.[j] = '*' && s.[j + 1] = ')' then
          if depth = 1 then j + 2 else go (j + 2) (depth - 1)
        else go (j + 1) depth
      in
      go (i + 2) 1
    end else i
  in
  let rec go i =
    if i >= n then ()
    else
      let c = s.[i] in
      if c = ' ' || c = '\t' || c = '\n' || c = '\r' then go (i + 1)
      else if c = '-' && i + 1 < n && s.[i + 1] = '-' then begin
        let j = ref (i + 2) in
        while !j < n && s.[!j] <> '\n' do incr j done;
        go !j
      end
      else if c = '(' && i + 1 < n && s.[i + 1] = '*' then
        go (skip_comment i)
      else if c = '"' then begin
        let j = ref (i + 1) in
        while !j < n && s.[!j] <> '"' do
          if s.[!j] = '\\' && !j + 1 < n then j := !j + 2 else incr j
        done;
        go (min n (!j + 1))
      end
      else if is_digit c then begin
        let j = ref (i + 1) in
        while !j < n && is_digit s.[!j] do incr j done;
        add `Int i !j;
        go !j
      end
      else if c = '$' && i + 1 < n && is_ident_start s.[i + 1] then begin
        let j = ref (i + 2) in
        while !j < n && is_ident_char s.[!j] do incr j done;
        add `Var i !j;
        go !j
      end
      else if is_ident_start c then begin
        let j = ref (i + 1) in
        while !j < n && is_ident_char s.[!j] do incr j done;
        add `Var i !j;
        go !j
      end
      else if c = '+' || c = '-' || c = '*' || c = '/' || c = '(' || c = ')' then begin
        add `Op i (i + 1);
        go (i + 1)
      end
      else begin
        add `Other i (i + 1);
        go (i + 1)
      end
  in
  go 0;
  List.rev !out

let token_array (s : string) : token array = Array.of_list (tokenize s)

let parse_expr_tokens (toks : token array) (start : int) : expr option * int =
  let n = Array.length toks in
  let is_op i v =
    i < n && toks.(i).kind = `Op && toks.(i).text = v
  in
  let rec primary i =
    if i >= n then (None, i)
    else
      match toks.(i).kind with
      | `Int -> (
          try (Some (Const (Z.of_string toks.(i).text)), i + 1)
          with Failure _ -> (None, i))
      | `Var ->
         let text = toks.(i).text in
         if String.length text > 0 && text.[0] = '$' then
           (Some (Pvar (String.sub text 1 (String.length text - 1))), i + 1)
         else (Some (Var text), i + 1)
      | `Op when toks.(i).text = "(" -> (
          let inner, j = add (i + 1) in
          match inner with
          | Some e when is_op j ")" -> (Some e, j + 1)
          | _ -> (None, i))
      | _ -> (None, i)
  and unary i =
    if is_op i "-" then
      let inner, j = unary (i + 1) in
      match inner with Some e -> (Some (Neg e), j) | None -> (None, i)
    else primary i
  and mul i =
    let left, j = unary i in
    match left with
    | None -> (None, j)
    | Some l ->
       let rec loop left j =
         if is_op j "*" || is_op j "/" then
           let right, k = unary (j + 1) in
           match right with
           | None -> (Some left, j)
           | Some r ->
              let node =
                if toks.(j).text = "*" then Mul (left, r) else Div (left, r)
              in
              loop node k
         else (Some left, j)
       in
       loop l j
  and add i =
    let left, j = mul i in
    match left with
    | None -> (None, j)
    | Some l ->
       let rec loop left j =
         if is_op j "+" || is_op j "-" then
           let right, k = mul (j + 1) in
           match right with
           | None -> (Some left, j)
           | Some r ->
              let node =
                if toks.(j).text = "+" then Add (left, r) else Sub (left, r)
              in
              loop node k
         else (Some left, j)
       in
       loop l j
  in
  add start

let parse_expr_string (s : string) : expr option =
  let toks = token_array s in
  let e, j = parse_expr_tokens toks 0 in
  match e with Some _ when j = Array.length toks -> e | _ -> None

let rec match_pattern (pat : expr) (e : expr) (bindings : (string * expr) list) :
  (string * expr) list option =
  match pat with
  | Pvar name -> (
      match List.assoc_opt name bindings with
      | Some bound -> if bound = e then Some bindings else None
      | None -> Some ((name, e) :: bindings))
  | Const a -> (match e with Const b when Z.equal a b -> Some bindings | _ -> None)
  | Var a -> (match e with Var b when a = b -> Some bindings | _ -> None)
  | Neg p -> (match e with Neg x -> match_pattern p x bindings | _ -> None)
  | Add (a, b) -> (
      match e with
      | Add (x, y) -> (
          match match_pattern a x bindings with
          | Some bs -> match_pattern b y bs
          | None -> None)
      | _ -> None)
  | Sub (a, b) -> (
      match e with
      | Sub (x, y) -> (
          match match_pattern a x bindings with
          | Some bs -> match_pattern b y bs
          | None -> None)
      | _ -> None)
  | Mul (a, b) -> (
      match e with
      | Mul (x, y) -> (
          match match_pattern a x bindings with
          | Some bs -> match_pattern b y bs
          | None -> None)
      | _ -> None)
  | Div (a, b) -> (
      match e with
      | Div (x, y) -> (
          match match_pattern a x bindings with
          | Some bs -> match_pattern b y bs
          | None -> None)
      | _ -> None)

let rec subst_expr (e : expr) (bindings : (string * expr) list) : expr =
  match e with
  | Pvar name -> (
      match List.assoc_opt name bindings with Some x -> x | None -> e)
  | Const _ | Var _ -> e
  | Neg x -> Neg (subst_expr x bindings)
  | Add (a, b) -> Add (subst_expr a bindings, subst_expr b bindings)
  | Sub (a, b) -> Sub (subst_expr a bindings, subst_expr b bindings)
  | Mul (a, b) -> Mul (subst_expr a bindings, subst_expr b bindings)
  | Div (a, b) -> Div (subst_expr a bindings, subst_expr b bindings)

let rec rewrite_expr (rules : rule list) (e : expr) : expr =
  let e =
    match e with
    | Neg x -> Neg (rewrite_expr rules x)
    | Add (a, b) -> Add (rewrite_expr rules a, rewrite_expr rules b)
    | Sub (a, b) -> Sub (rewrite_expr rules a, rewrite_expr rules b)
    | Mul (a, b) -> Mul (rewrite_expr rules a, rewrite_expr rules b)
    | Div (a, b) -> Div (rewrite_expr rules a, rewrite_expr rules b)
    | Const _ | Var _ | Pvar _ -> e
  in
  let rec fix current fuel =
    if fuel <= 0 then current
    else
      let rec try_rules = function
        | [] -> current
        | r :: rest -> (
            match match_pattern r.lhs current [] with
            | Some bindings ->
               let replaced = subst_expr r.rhs bindings in
               if replaced = current then try_rules rest
               else fix replaced (fuel - 1)
            | None -> try_rules rest)
      in
      try_rules rules
  in
  fix e 20

let precedence = function
  | Add _ | Sub _ -> 1
  | Mul _ | Div _ -> 2
  | Neg _ -> 3
  | Const _ | Var _ | Pvar _ -> 4

let rec render_expr (e : expr) (parent : int) (right : bool) : string =
  let p = precedence e in
  let body =
    match e with
    | Const z -> Z.to_string z
    | Var s -> s
    | Pvar s -> "$" ^ s
    | Neg x ->
       let inner = render_expr x 3 false in
       "-" ^ inner
    | Add (a, b) ->
       render_expr a 1 false ^ " + " ^ render_expr b 1 true
    | Sub (a, b) ->
       render_expr a 1 false ^ " - " ^ render_expr b 1 true
    | Mul (a, b) ->
       render_expr a 2 false ^ " * " ^ render_expr b 2 true
    | Div (a, b) ->
       render_expr a 2 false ^ " / " ^ render_expr b 2 true
  in
  let needs_parens =
    p < parent
    || (p = parent && right
        && match e with Sub _ | Div _ -> true | _ -> false)
  in
  if needs_parens then "(" ^ body ^ ")" else body

let render_expr_top (e : expr) : string = render_expr e 0 false

let is_atom_start (t : token) =
  t.kind = `Int || t.kind = `Var || (t.kind = `Op && t.text = "(")

let rewrite_body (rules : rule list) (body : string) : string =
  if rules = [] then body
  else
    let rec pass fuel text =
      if fuel <= 0 then text
      else
        let toks = token_array text in
        let n = Array.length toks in
        let edits = ref [] in
        let i = ref 0 in
        while !i < n do
          let t = toks.(!i) in
          let startable = t.kind = `Int || t.kind = `Var in
          let prev_blocks =
            !i > 0
            && (let p = toks.(!i - 1) in
                p.kind = `Var || p.kind = `Int
                || (p.kind = `Op && p.text = ")"))
          in
          if startable && not prev_blocks then begin
            let e, j = parse_expr_tokens toks !i in
            match e with
            | Some e when j > !i ->
               let next_blocks =
                 j < n && is_atom_start toks.(j)
               in
               if not next_blocks then begin
                 let rewritten = rewrite_expr rules e in
                 if rewritten <> e then begin
                   edits :=
                     (toks.(!i).start, toks.(j - 1).stop, render_expr_top rewritten)
                     :: !edits;
                   i := j
                 end else incr i
               end else incr i
            | _ -> incr i
          end else incr i
        done;
        if !edits = [] then text
        else begin
          let edits = List.rev !edits in
          let b = Buffer.create (String.length text + 16) in
          let cursor = ref 0 in
          List.iter
            (fun (start, stop, replacement) ->
              if start >= !cursor then begin
                Buffer.add_substring b text !cursor (start - !cursor);
                Buffer.add_string b replacement;
                cursor := stop
              end)
            edits;
          Buffer.add_substring b text !cursor (String.length text - !cursor);
          pass (fuel - 1) (Buffer.contents b)
        end
    in
    pass 20 body

let registry_path () : string =
  match Sys.getenv_opt "AUSTRALVM_CERTIFIED_REWRITES" with
  | Some p when String.trim p <> "" -> String.trim p
  | _ -> "stdlib/egison/rules/certified_rewrites.egison"

let parse_rule_file (path : string) : rule list =
  try
    let ic = open_in_bin path in
    let lines = ref [] in
    (try
       while true do lines := input_line ic :: !lines done
     with End_of_file -> close_in ic);
    let blocks = ref [] in
    let current = ref None in
    let flush () =
      match !current with
      | Some b -> blocks := b :: !blocks; current := None
      | None -> ()
    in
    List.iter
      (fun raw ->
        let line = String.trim raw in
        if line <> "" && line.[0] <> '#' then begin
          let word, rest =
            match String.index_opt line ' ' with
            | Some i ->
               (String.sub line 0 i,
                String.sub line (i + 1) (String.length line - i - 1))
            | None -> (line, "")
          in
          if word = "rewrite" || word = "@certified_rewrite" then begin
            flush ();
            let name = String.trim rest in
            if name <> "" then current := Some (name, [])
          end else
            match !current with
            | Some (name, fields) -> (
                match String.index_opt line ':' with
                | Some i ->
                   let key = String.trim (String.sub line 0 i) in
                   let value =
                     String.trim
                       (String.sub line (i + 1) (String.length line - i - 1))
                   in
                   current := Some (name, (key, value) :: fields)
                | None -> ())
            | None -> ()
        end)
      (List.rev !lines);
    flush ();
    List.filter_map
      (fun (name, fields) ->
        let lhs = List.assoc_opt "lhs" fields in
        let rhs = List.assoc_opt "rhs" fields in
        let scope =
          match List.assoc_opt "scope" fields with
          | Some s -> String.trim s
          | None -> "source"
        in
        match (lhs, rhs) with
        | Some l, Some r -> (
            match (parse_expr_string l, parse_expr_string r) with
            | Some lhs, Some rhs -> Some { name; lhs; rhs; scope }
            | _ -> None)
        | _ -> None)
      (List.rev !blocks)
  with Sys_error _ -> []

let declared_rules () : string list =
  List.filter_map
    (function
      | LiquidPragma (kind, rule)
        when String.lowercase_ascii (String.trim kind) = "certified_rewrite" ->
         Some (String.trim rule)
      | _ -> None)
    (Compiler_plugin.get_module_pragmas ())

let canonicalize_constraints (c : LiquidConstraints.t) : LiquidConstraints.t =
  let declared = declared_rules () in
  if declared = [] then c
  else
    let rules =
      parse_rule_file (registry_path ())
      |> List.filter (fun r -> List.mem r.name declared)
    in
    if rules = [] then c
    else
      let goals =
        List.map
          (fun (g : LiquidConstraints.goal) ->
            {
              g with
              gbody = rewrite_body rules g.gbody;
              gassumes = Option.map (rewrite_body rules) g.gassumes;
            })
          c.LiquidConstraints.goals
      in
      { c with LiquidConstraints.goals }
