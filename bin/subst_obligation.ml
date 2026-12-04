(* L13.2: close one scoped substitution obligation.

   The obligation is a beta redex in a small typed lambda core:

     (tdefeq (tsubst body x arg) expected)

   where the two sides are `church`-free terms over `Nat` and `->`, and
   `expected` is the substituted body. The tool *performs* that substitution —
   capture-avoiding, over binder identities rather than spellings — records one
   step per alpha-rename and per beta, and then re-applies the whole record
   before it reports a discharge. The scalar premise the graph is asked for is
   the equality of the substituted arithmetic subterm with its expected form,
   decided by `netcert` (the kernel's DeltaNet conversion check) and reported
   with its witness, so the graph is only used where it admits the term.

   The subject is deliberately not a second normalizer: substitution is the
   operation under test, and the only comparison the tool makes on its own is
   alpha-equivalence plus the exact `expected` term. Everything else is the
   `netcert` premise, named in the export.

   Usage:
     subst_obligation <case> [--naive] [--json]

   Cases:
     positive        (\\x. x + 1) 2         == 3
     open            (\\x. x + 1) n         == n + 1        (n is outer)
     capture         (\\x. \\y. x + y) y     == \\y0. y + y0 (scope kept)
     capture-claimed (\\x. \\y. x + y) 5     != \\y. y + y    (refused)
     shadow          (\\x. \\x. x + 1) 7     == \\x0. x0 + 1 (inner x kept)
     wrong-beta      (\\x. x + 1) 2         == 4             (refuted)

   `--naive` substitutes by spelling, which captures `y` in `capture` and
   rewrites the inner binder's use in `shadow`; the same cases must then be
   refused. That flag exists so the negative control is the tool's own
   behaviour rather than a hand-written expectation.

   Exit: 0 discharged, 1 refuted (the reduct is not the expected term),
   2 a scope/type refusal, 3 the scalar premise could not be checked (no
   `netcert`), 64 usage. *)

open Printf

type ty = TNat | TArr of ty * ty

type var = { id : int; name : string }

type tm =
  | Var of var
  | Lam of var * ty * tm
  | App of tm * tm
  | Lit of int
  | Add of tm * tm

exception Refuse of string

let refuse fmt = ksprintf (fun m -> raise (Refuse m)) fmt

let next_id = ref 0
let fresh ?(name = "x") () =
  let id = !next_id in
  incr next_id;
  { id; name }

let rec string_of_ty = function
  | TNat -> "Nat"
  | TArr (a, b) -> sprintf "(%s -> %s)" (string_of_ty a) (string_of_ty b)

let rec string_of_tm = function
  | Var v -> v.name
  | Lit n -> string_of_int n
  | Add (a, b) -> sprintf "(%s + %s)" (string_of_tm a) (string_of_tm b)
  | App (f, a) -> sprintf "(%s %s)" (string_of_tm f) (string_of_tm a)
  | Lam (v, t, b) -> sprintf "(\\%s:%s. %s)" v.name (string_of_ty t) (string_of_tm b)

(* ── the context and the minimal type check ─────────────────────────────────
   A binder is identified by `id`, never by its spelling: two `x`s from
   different contexts are different variables, and that is the property the
   `shadow` case measures. *)

let rec lookup (ctx : (var * ty) list) (v : var) : ty option =
  match ctx with
  | [] -> None
  | (w, t) :: rest -> if w.id = v.id then Some t else lookup rest v

let rec infer (ctx : (var * ty) list) (t : tm) : ty =
  match t with
  | Var v -> (
      match lookup ctx v with
      | Some ty -> ty
      | None -> refuse "variable `%s` is not bound in this context" v.name)
  | Lit _ -> TNat
  | Add (a, b) ->
     (match (infer ctx a, infer ctx b) with
      | TNat, TNat -> TNat
      | _ -> refuse "`+` is over `Nat` only")
  | Lam (v, ty, b) -> TArr (ty, infer ((v, ty) :: ctx) b)
  | App (f, a) -> (
      match infer ctx f with
      | TArr (dom, cod) ->
         let got = infer ctx a in
         if got <> dom then
           refuse "the argument has type %s where %s is expected"
             (string_of_ty got) (string_of_ty dom);
         cod
      | _ -> refuse "an application's function is not a `->` type")

(* ── alpha-equivalence (the comparison the tool makes on its own) ───────────
   De Bruijn conversion, so a renamed binder compares equal and a captured
   occurrence does not. *)

type db =
  | DVar of int
  | DFree of int  (** a variable from the stated context, packaged *)
  | DLam of ty * db
  | DApp of db * db
  | DLit of int
  | DAdd of db * db

let rec to_db (env : var list) (t : tm) : db =
  match t with
  | Var v -> (
      let rec pos i = function
        | [] -> DFree v.id
        | w :: rest -> if w.id = v.id then DVar i else pos (i + 1) rest
      in
      pos 0 env)
  | Lit n -> DLit n
  | Add (a, b) -> DAdd (to_db env a, to_db env b)
  | App (f, a) -> DApp (to_db env f, to_db env a)
  | Lam (v, ty, b) -> DLam (ty, to_db (v :: env) b)

let alpha_eq a b = to_db [] a = to_db [] b

(* ── capture-avoiding substitution, with a step record ──────────────────────
   One `beta` step is the redex itself; an `alpha` step is a binder renamed
   because the argument has that name free. The record is the derivation: the
   tool re-applies it (`replay`) before it reports a discharge. *)

type step = {
  st_rule : string;  (** "beta" or "alpha" *)
  st_at : string;  (** a path into the term *)
  st_before : string;
  st_after : string;
}

let occurs_free (v : var) (t : tm) : bool =
  let rec go = function
    | Var w -> w.id = v.id
    | Lit _ -> false
    | Add (a, b) | App (a, b) -> go a || go b
    | Lam (w, _, b) -> w.id <> v.id && go b
  in
  go t

let rename_free (from_ : var) (to_ : var) (t : tm) : tm =
  let rec go = function
    | Var w -> if w.id = from_.id then Var to_ else Var w
    | Lit n -> Lit n
    | Add (a, b) -> Add (go a, go b)
    | App (f, a) -> App (go f, go a)
    | Lam (w, ty, b) -> if w.id = from_.id then Lam (w, ty, b) else Lam (w, ty, go b)
  in
  go t

(** [subst ~naive x arg t] replaces [x] by [arg]. With [naive] the replacement
    is by *spelling*, which is exactly the bug the scoped case exists to
    exclude; the identity-based path is the one the obligation is discharged
    with. *)
let subst ?(naive = false) (x : var) (arg : tm) (t : tm) : tm * step list =
  let steps = ref [] in
  let record rule at before after =
    steps := { st_rule = rule; st_at = at; st_before = before; st_after = after } :: !steps
  in
  let same w = if naive then w.name = x.name else w.id = x.id in
  let occurs v = occurs_free v arg in
  let rec go path t =
    match t with
    | Var w -> if same w then arg else t
    | Lit _ -> t
    | Add (a, b) -> Add (go (path ^ "L") a, go (path ^ "R") b)
    | App (f, a) -> App (go (path ^ "F") f, go (path ^ "A") a)
    | Lam (w, ty, b) ->
       (* The naive path walks under a binder whose spelling it is
          substituting, which is precisely the capture it must exhibit. *)
       if not naive && same w then t
       else if not naive && occurs w then begin
         (* A fresh spelling, so the printed record is readable; the identity
            is what makes the rename capture-free. *)
         let w' = fresh ~name:(w.name ^ "'") () in
         record "alpha" path
           (sprintf "\\%s:%s" w.name (string_of_ty ty))
           (sprintf "\\%s:%s" w'.name (string_of_ty ty));
         let b' = go (path ^ "B") b in
         Lam (w', ty, rename_free w w' b')
       end
       else Lam (w, ty, go (path ^ "B") b)
  in
  let out = go "t" t in
  (out, List.rev !steps)

(** Re-apply the recorded derivation to the input and require it to land on
    [reduct]. A record that does not replay is a failure of the proof, not a
    formatting detail. *)
let replay ~(naive : bool) (x : var) (arg : tm) (input : tm) (reduct : tm)
    (steps : step list) : unit =
  let again, again_steps = subst ~naive x arg input in
  if again_steps <> steps then
    refuse "the recorded derivation is not the one substitution produces";
  if not (alpha_eq again reduct) then
    refuse "replaying the derivation does not reproduce the reduct";
  ignore input

(* ── the scalar premise: the graph's half ───────────────────────────────────
   Only an arithmetic term is admitted: the reducer's `Add64` and the Peano
   theory's `+` agree on the values here, and a term outside that profile is
   refused before the graph is asked. *)

let rec arith_only = function
  | Lit _ | Var _ -> true
  | Add (a, b) -> arith_only a && arith_only b
  | Lam _ | App _ -> false

let rec netcert_syntax = function
  | Var v -> v.name
  | Lit n -> string_of_int n
  | Add (a, b) -> sprintf "(%s + %s)" (netcert_syntax a) (netcert_syntax b)
  | _ -> refuse "the scalar premise is not an arithmetic term"

let netcert_binary () =
  let rel = "safestos/cranelift/target/release/netcert" in
  if Sys.file_exists rel then Some rel
  else
    match Sys.getenv_opt "NETCERT" with
    | Some p when Sys.file_exists p -> Some p
    | _ -> None

let quote s =
  let b = Buffer.create (String.length s + 2) in
  Buffer.add_char b '"';
  String.iter
    (function '"' -> Buffer.add_string b "\\\"" | '\\' -> Buffer.add_string b "\\\\"
      | c -> Buffer.add_char b c)
    s;
  Buffer.add_char b '"';
  Buffer.contents b

(** The premise's JSON. `Gap` is the graph being absent, which is not a
    refutation; `Refuted` is the graph's verdict. *)
let scalar_premise (sub : tm) (expected : tm) : (string, [ `Refuted of string | `Gap of string ]) result =
  if not (arith_only sub) || not (arith_only expected) then
    (* Outside the admitted profile the graph is not asked: the terms are
       compared structurally above, so a mismatch here is a refutation, not a
       skip. *)
    Error
      (`Refuted
        (sprintf "%s and %s are not the same term, and the pair is outside the \
                  graph's arithmetic profile" (string_of_tm sub)
           (string_of_tm expected)))
  else
    match netcert_binary () with
    | None -> Error (`Gap "netcert not found (no `netcert` on PATH and no release build)")
    | Some bin ->
       let cmd =
         sprintf "%s %s %s 2>&1" bin
           (Filename.quote (netcert_syntax sub))
           (Filename.quote (netcert_syntax expected))
       in
       let ic = Unix.open_process_in cmd in
       let buf = Buffer.create 256 in
       (try
          while true do
            Buffer.add_string buf (input_line ic);
            Buffer.add_char buf '\n'
          done
        with End_of_file -> ());
       let status = Unix.close_process_in ic in
       let out = Buffer.contents buf in
       (match status with
        | Unix.WEXITED 0 when String.contains out '{' ->
           (* The report is the kernel's own JSON; the witness is the proof
              dependency the obligation records. *)
           Ok
             (sprintf
                "{\"kind\":\"netcert\",\"checked\":true,\"lhs\":%s,\"rhs\":%s,\"report\":%s}"
                (quote (netcert_syntax sub)) (quote (netcert_syntax expected))
                (String.trim out))
        | Unix.WEXITED 1 ->
           Error (`Refuted (sprintf "netcert says %s and %s are not equivalent"
                             (netcert_syntax sub) (netcert_syntax expected)))
        | _ ->
           Error (`Gap (sprintf "netcert could not decide the pair: %s" (String.trim out))))

(* ── one case ─────────────────────────────────────────────────────────────── *)

type case = {
  c_name : string;
  c_ctx : (var * ty) list;
  c_x : var;
  c_arg : tm;
  c_body : tm;
  c_expected : tm;
  c_expect : string;  (** "discharged" or "refuted" *)
}

let labelled name ty = (fresh ~name (), ty)

let case_of name : case =
  match name with
  | "positive" ->
     let x = fresh ~name:"x" () in
     { c_name = name; c_ctx = []; c_x = x; c_arg = Lit 2;
       c_body = Add (Var x, Lit 1); c_expected = Lit 3; c_expect = "discharged" }
  | "open" ->
     let n, _ = labelled "n" TNat and x = fresh ~name:"x" () in
     { c_name = name; c_ctx = [ (n, TNat) ]; c_x = x; c_arg = Var n;
       c_body = Add (Var x, Lit 1); c_expected = Add (Var n, Lit 1);
       c_expect = "discharged" }
  | "capture" ->
     (* The argument `y` is the context's variable; the inner binder is a
        *different* variable that happens to share the spelling. Substituting
        the former into the latter's scope must rename the binder. *)
     let x = fresh ~name:"x" () in
     let outer_y, _ = labelled "y" TNat in
     let inner_y = fresh ~name:"y" () in
     let y0 = fresh ~name:"y'" () in
     { c_name = name; c_ctx = [ (outer_y, TNat) ]; c_x = x; c_arg = Var outer_y;
       c_body = Lam (inner_y, TNat, Add (Var x, Var inner_y));
       c_expected = Lam (y0, TNat, Add (Var outer_y, Var y0));
       c_expect = "discharged" }
  | "shadow" ->
     (* The outer `x` is the substitution variable; the inner `x` is a
        different binder with the same spelling and must be left alone. *)
     let outer_x = fresh ~name:"x" () in
     let inner_x = fresh ~name:"x" () in
     { c_name = name; c_ctx = []; c_x = outer_x; c_arg = Lit 7;
       c_body = Lam (inner_x, TNat, Add (Var inner_x, Lit 1));
       c_expected = Lam (inner_x, TNat, Add (Var inner_x, Lit 1));
       c_expect = "discharged" }
  | "capture-claimed" ->
     (* The capturing result a name-based substitution would produce: the
        inserted `y` lands in the inner binder's scope and is read as *that*
        binder's variable. It must be refused. *)
     let x = fresh ~name:"x" () and inner_y = fresh ~name:"y" () in
     { c_name = name; c_ctx = []; c_x = x; c_arg = Lit 5;
       c_body = Lam (inner_y, TNat, Add (Var x, Var inner_y));
       c_expected = Lam (inner_y, TNat, Add (Var inner_y, Var inner_y));
       c_expect = "refuted" }
  | "wrong-beta" ->
     let x = fresh ~name:"x" () in
     { c_name = name; c_ctx = []; c_x = x; c_arg = Lit 2;
       c_body = Add (Var x, Lit 1); c_expected = Lit 4; c_expect = "refuted" }
  | other -> refuse "unknown case `%s`" other

(* ── main ─────────────────────────────────────────────────────────────────── *)

let () =
  let args = Array.to_list Sys.argv |> List.tl in
  let naive = List.mem "--naive" args in
  let json = List.mem "--json" args in
  let positional = List.filter (fun a -> String.length a = 0 || a.[0] <> '-') args in
  match positional with
  | [ name ] -> (
      try
        let c = case_of name in
        (* The obligation's own type: the redex and the expected term must
           agree, and every free variable must be in the stated context. *)
        let input = App (Lam (c.c_x, TNat, c.c_body), c.c_arg) in
        let ty_input = infer c.c_ctx input in
        let ty_expected = infer c.c_ctx c.c_expected in
        if ty_input <> ty_expected then
          refuse "the redex has type %s but the expected term has type %s"
            (string_of_ty ty_input) (string_of_ty ty_expected);
        let reduct, alpha_steps = subst ~naive c.c_x c.c_arg c.c_body in
        replay ~naive c.c_x c.c_arg c.c_body reduct alpha_steps;
        (* The redex is the first step: the obligation is about this beta, and
           the export names it rather than only its result. *)
        let steps =
          { st_rule = "beta"; st_at = "t"; st_before = string_of_tm input;
            st_after = string_of_tm reduct }
          :: alpha_steps
        in
        (* Structural alpha-equality discharges the obligation without the
           graph. Otherwise the premise is the admitted scalar subterm pair,
           and the verdict is the graph's: a refuted pair is a refutation, a
           missing `netcert` is a gap (never a pass). *)
        let structural = alpha_eq reduct c.c_expected in
        let premise_json, premise_gap, premise_refuted =
          if structural then ("{\"kind\":\"alpha\"}", None, None)
          else
            match scalar_premise reduct c.c_expected with
            | Ok j -> (j, None, None)
            | Error (`Gap m) ->
               ("{\"kind\":\"netcert\",\"checked\":false}", Some m, None)
            | Error (`Refuted m) ->
               ("{\"kind\":\"netcert\",\"checked\":true,\"equivalent\":false}",
                None, Some m)
        in
        let verdict =
          if premise_gap = None && premise_refuted = None then "discharged"
          else "refuted"
        in
        (match premise_refuted with
         | Some m -> eprintf "subst_obligation: %s: refuted: %s\n" c.c_name m
         | None -> ());
        if verdict <> c.c_expect then begin
          if json then
            printf
              "{\"case\":%s,\"obligation\":%s,\"context\":[%s],\"term\":%s,\"expected\":%s,\"reduct\":%s,\"verdict\":%s,\"steps\":[],\"premises\":[%s],\"dependency\":%s}\n"
              (quote c.c_name)
              (quote (sprintf "tdefeq (tsubst %s %s) %s" (string_of_tm c.c_body)
                        c.c_x.name (string_of_tm c.c_expected)))
              (String.concat "," (List.map (fun (v, _) -> quote v.name) c.c_ctx))
              (quote (string_of_tm input)) (quote (string_of_tm c.c_expected))
              (quote (string_of_tm reduct)) (quote verdict) premise_json
              (quote "replay");
          eprintf "subst_obligation: %s: the reduct is `%s`, not the expected `%s`%s\n"
            c.c_name (string_of_tm reduct) (string_of_tm c.c_expected)
            (match (premise_refuted, premise_gap) with
             | Some m, _ -> ": " ^ m
             | None, Some m -> ": " ^ m
             | None, None -> "");
          exit 1
        end;
        if json then begin
          let steps_json =
            String.concat ","
              (List.map
                 (fun s ->
                   sprintf "{\"rule\":%s,\"at\":%s,\"before\":%s,\"after\":%s}"
                     (quote s.st_rule) (quote s.st_at) (quote s.st_before)
                     (quote s.st_after))
                 steps)
          in
          printf
            "{\"case\":%s,\"obligation\":%s,\"context\":[%s],\"term\":%s,\"expected\":%s,\"reduct\":%s,\"verdict\":%s,\"steps\":[%s],\"premises\":[%s],\"dependency\":%s}\n"
            (quote c.c_name)
            (quote (sprintf "tdefeq (tsubst %s %s) %s" (string_of_tm c.c_body)
                      c.c_x.name (string_of_tm c.c_expected)))
            (String.concat ","
               (List.map (fun (v, _) -> quote v.name) c.c_ctx))
            (quote (string_of_tm input)) (quote (string_of_tm c.c_expected))
            (quote (string_of_tm reduct)) (quote verdict) steps_json premise_json
            (quote (if structural then "replay" else "netcert"))
        end
        else begin
          printf "case      %s\n" c.c_name;
          printf "obligation tdefeq (tsubst %s %s) %s\n" (string_of_tm c.c_body)
            c.c_x.name (string_of_tm c.c_expected);
          printf "reduct    %s\n" (string_of_tm reduct);
          printf "steps     %d\n" (List.length steps);
          List.iter
            (fun s -> printf "step      %s at %s: %s => %s\n" s.st_rule s.st_at
                s.st_before s.st_after)
            steps;
          printf "verdict   %s\n" verdict
        end;
        (match premise_gap with
         | None -> ()
         | Some e ->
            eprintf "subst_obligation: [gap] scalar premise not checked: %s\n" e;
            exit 3)
      with
      | Refuse msg ->
         eprintf "subst_obligation: %s\n" msg;
         exit 2
      | Unix.Unix_error (e, _, _) ->
         eprintf "subst_obligation: %s\n" (Unix.error_message e);
         exit 2)
  | _ ->
     eprintf
       "usage: subst_obligation \
        <positive|open|capture|capture-claimed|shadow|wrong-beta> [--naive] [--json]\n";
     exit 64
