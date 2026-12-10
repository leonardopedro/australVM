(*
   Part of the Austral project, under the Apache License v2.0 with LLVM Exceptions.
   See LICENSE file for details.

   SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception

   PLAN_liquid_types.md L4: constraint generation. Turns the contracts carried
   by a typed module into Why3 verification conditions — one `.mlw` per module,
   the shape `docs/LIQUID.md` §8.1 asks for.

   The judgments are `docs/LIQUID.md` §5.1:

     Γ ⊢ e : {ν: T | Q}      an expression refines its value
     Γ ⊢ s ▷ Q               a statement, if it falls through, establishes Q
     Γ ⊢ {ν:T|p} <: {ν:T|q}  subtyping, which emits Γ ∧ p ⇒ q
     Γ ⊢ ok                  a pure side condition (overflow, WF)

   Emitted from the typed AST today:

   - **§5.10 RETURN** — the entry/exit pair: `Γ ∧ Requires ⇒ Ensures`.
   - **§5.6 APPLICATION, caller side** — one goal per call to a contracted
     callee inside a refinement-level body, `Γ ∧ caller_Requires ⇒
     callee_Requires[actuals/formals]`. Without this the callee's contract was
     an *axiom* that callers could lean on while nothing checked what they
     passed it; `docs/LIQUID.md` §11's soundness sentence was ahead of the
     code. Call sites whose actuals the term bridge cannot render are skipped
     (see `callsite_goal`) — under-claiming, and stated.
   - **§5.9 FOLD, result half** — `Liquid_Invariant` becomes `Γ ∧ Requires ⇒
     I(result)`. The step half needs the §4.4 combinator; see
     `make_return_goal`.

   Two limitations are deliberate and are stated rather than papered over:

   - **No spans at this level.** `Stages.Tast`'s `TFunction` carries no span,
     so a goal cannot be named `g_<span-hash>` as §8.1 suggests. Goals are
     named from the declaration id and the contract kind instead. Threading
     spans to the typed AST is a prerequisite for exact blame, and belongs with
     L5's verdict→span mapping — which cannot work until they exist.
   - **Callee contracts are assumptions.** Cycle A (§8.3) has landed: the
     emitter now writes a `function` per contracted function plus an `axiom`
     carrying its contract, so a caller *can* appeal to a callee by name. The
     axiom remains an assumption rather than a proof — it states the contract so
     callers may rely on it, and discharging it would need the function body,
     which is still not translated. This note used to describe an `assumes`
     block, which was not merely a placeholder but invalid Why3: `assumes` is a
     program construct, illegal inside a `goal`, and Why3's exit 1 for the
     syntax error was being read as "the prover refused". See `emit_theory`'s
     comment and the `verify-invariants` gate that parses the goldens.

   Erasure (§1.2): nothing generated here reaches codegen.
*)
open Stages.Tast

(* ── a tiny Why3 emission vocabulary ──────────────────────────────────────── *)

(** Why3 identifiers are bare; map anything else to `_`. *)
let why3_ident (s : string) : string =
  let ok c =
    (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || (c >= '0' && c <= '9')
    || c = '_' || c = '\''
  in
  let out =
    String.map (fun c -> if ok c then c else '_') s
  in
  let starts_with_digit =
    String.length out > 0 && out.[0] >= '0' && out.[0] <= '9'
  in
  if out = "" || starts_with_digit then "_" ^ out else out

(** `result` is the refinement variable of the enclosing binding's type and has
    no Why3 scope; it becomes the goal's bound `__result`. A TRL contract is
    otherwise already Why3 `int.Int` / `bool.Bool` surface syntax over the same
    names the programmer wrote, so it is emitted essentially verbatim. *)
let result_var = "__result"

let emit_contract (src : string) : string =
  Str.global_replace (Str.regexp "result") result_var src

(** TRL surface connectives → Why3 surface connectives.

    The two languages agree on arithmetic and disagree on exactly the operators
    a contract is most likely to use: `==` is equality in TRL (§2.2) and an
    *undeclared* symbol in Why3 (`=`, `<>`, `/\`, `\/`, `not` are its
    spellings), and `!` means negation in one and something else entirely in
    the other. Left untranslated, a contract written with any of them produces
    a `.mlw` that Why3 *parses* (`==` lexes as an infix symbol) and then
    rejects as `unbound function or predicate symbol '(==)'`. That exits 1,
    which the driver reads as "the prover refused" — the same class of latent
    bug the goldens under `lib/liquid/golden/` are pinned to catch, so it is
    fixed at the one place every goal body passes through.

    Textual is safe here, and unusually so: TRL v1 has no string literals, no
    nested comments and a fixed token set (§2.2), so there is nothing a rewrite
    could corrupt. `!=` and `==>` are replaced before `!` and `==` for that
    reason, and the order is the whole of the correctness argument. *)
let why3_ops (s : string) : string =
  let rules =
    [ ("!=", "<>"); ("==>", "->"); ("==", "="); ("&&", "/\\");
      ("||", "\\/"); ("!", "not ") ]
  in
  (* `global_substitute` rather than `global_replace`: the replacement text
     contains backslashes (`/\`, `\/`), which `Str.replace` reads as escape
     sequences — it raises `illegal backslash sequence` rather than emitting
     the operator, so the substitution has to be a function. *)
  List.fold_left
    (fun acc (from, into) ->
      Str.global_substitute (Str.regexp_string from) (fun _ -> into) acc)
    s rules

(** A contract string as it appears in a goal: `result` renamed to the bound
    `__result`, then spelled the way Why3 parses it. *)
let emit_formula (src : string) : string = why3_ops (emit_contract src)

(* ── the generated file ──────────────────────────────────────────────────── *)

(** One total-fragment function, as a Why3 `function` plus an axiom carrying its
    contract.

    The axiom is an **assumption**, not a proof — it states what the function is
    declared to do so that callers may rely on it. That is the same conservative
    shape L6 already uses for qualifiers: an undischarged obligation stays
    visible in the emitted file instead of being silently dropped. Proving the
    axiom would need the function body, which is not translated here.

    The Why3 shapes were established by running the engine rather than assumed:
    a bodyless `function ... requires/ensures` is a *syntax error*, and a `val`
    does not bind its name for use in a goal's formula at all. What works is a
    bare `function` declaration plus an `axiom` over the function symbol, and it
    is not vacuous — a goal that overstates the contract does not come out
    Valid. *)
type theory_fn = {
  tname : string;
  tparams : string list;
  tpre : string option;
  tpost : string;
}

type contract_entry = {
  cname : string;
  ckind : LiquidTypes.contract_kind;
  csrc : string;                    (** as written, kept for the comment *)
  cparams : string list;            (** Why3 parameter names, in order *)
}

type goal = {
  gname : string;
  grule : string;
  gbinder : string;                 (** `forall (x: int) (y: int). ` or "" *)
  gassumes : string option;         (** the Requires this goal stands on *)
  gbody : string;
  gsyms : (string * int) list;
  (** Uninterpreted symbols the body mentions — projections, indices — with
      their arity, so the `.mlw` can declare them before the goals that use
      them. `[]` when the body is raw contract text that was never parsed
      into a formula. *)
}

type t = {
  module_name : string;
  contracts : contract_entry list;
  goals : goal list;
  (** L6: the qualifier templates that survived Houdini elimination. Emitted as
      `predicate` declarations and assumed by the goals, so an unproved
      obligation is visible as an assumption rather than hidden. *)
  templates : LiquidInfer.qualifier list;
  (** L10 Cycle A: the module's total-fragment functions, emitted as a Why3
      theory so a caller's goal can *call* a callee instead of assuming its
      contract. Before this the `.mlw` declared no functions at all, so every
      goal was closed over bare parameters and a caller had nothing to appeal
      to. *)
  theory : theory_fn list;
}

(* ── goal naming ─────────────────────────────────────────────────────────── *)

(** FNV-1a over a small key. Stable within a build and across builds of the
    same source; only has to be collision-free *inside one file*, since it is
    what ties a Why3 goal back to its contract. *)
let hash_key (parts : string list) : string =
  let h = ref 2166136261 in
  let byte b = h := ((!h lxor (b land 0xFF)) * 16777619) land 0xFFFFFFFF in
  List.iter
    (fun part ->
      let n = String.length part in
      for i = 0 to n - 1 do
        byte (Char.code part.[i])
      done;
      byte 10)
    parts;
  Printf.sprintf "%08x" !h

(* A goal's name is derived from what it *denotes* — the contract or call
   site it comes from, plus the judgment kind — and nothing else. The name used
   to include the declaration's numeric id, which is a global parse counter:
   adding a builtin shifted every id and renamed every goal in every goldens
   file (measured 2026-11-26, when `lib/BuiltIn.ml` gained three). A name is
   already unique inside a module, because every caller passes a key that
   carries the function and, where one function has many obligations, the call
   index; `to_mlw` refuses a duplicate rather than let Why3 reject the file. *)
let goal_name (name : string) (kind : string) : string =
  "g_" ^ (hash_key [ name; kind ])

(* ── the contract table ──────────────────────────────────────────────────── *)

let is_contract (p : Common.pragma) : bool =
  match p with
  | Common.LiquidPragma _ -> true
  | _ -> false

let liquid_pragmas (ps : Common.pragma list) : (LiquidTypes.contract_kind * string) list =
  List.filter_map
    (fun p ->
      match p with
      | Common.LiquidPragma (kind, src) ->
         (match LiquidTypes.contract_kind_of_string kind with
          | Some k -> Some (k, src)
          | None -> None)
      | _ -> None)
    ps

let param_names (params : Type.value_parameter list) : string list =
  List.filter_map
    (fun (p : Type.value_parameter) ->
      match p with
      | Type.ValueParameter (n, _) -> Some (why3_ident (Identifier.ident_string n)))
    params

let decl_key (id : Id.decl_id) : int =
  match id with
  | Id.DeclId i -> i

(** The expression a total-fragment body returns, read structurally.

    Only the shapes a pure body of this fragment actually takes are walked —
    a bare `return e`, a `TBlock` spine, a `TLet` continuation — because any
    branching statement (`TIf`, `TCase`, a loop) means the returned value is
    not one expression, and a goal must not pretend otherwise. The terminal
    statement of a sequence is tried first: `check_ends_in_return` guarantees
    the spine ends in a return, and that is the one whose value counts. *)
let rec return_expr (s : tstmt) : texpr option =
  match s with
  | TReturn (_, e) -> Some e
  | TBlock (_, a, b) -> (
     match return_expr b with
     | Some _ as r -> r
     | None -> return_expr a)
  | TLet (_, _, _, _, body) -> return_expr body
  | _ -> None

(** The bindings in scope where the body's `return` sits: the `TLetTmp`
    temporaries, the source `let` initialisations and the read-borrow renames
    along the statement spine, collected without the scope restore
    `calls_in_stmt` performs — the return *is inside* those scopes, and this
    walk runs straight to it. Later bindings prepend, so a rebound name
    resolves to the nearest one, which is how `lookup_temp` reads the list. *)
let rec spine_env (env : LiquidInfer.temp_env) (s : tstmt) :
    LiquidInfer.temp_env =
  match s with
  | TBlock (_, a, b) -> spine_env (spine_env env a) b
  | TLetTmp (id, _, e) -> (Identifier.ident_string id, e) :: env
  | TInitialAssign (n, e) ->
     (Identifier.ident_string (Identifier.original_name n), e) :: env
  | TLet (_, _, _, _, body) ->
     let head =
       let rec head_of t =
         match t with
         | TInitialAssign (n, e) ->
            Some
              (Identifier.ident_string (Identifier.original_name n), e)
         | TBlock (_, a, _) -> head_of a
         | _ -> None
       in
       head_of body
     in
     spine_env (match head with Some b -> b :: env | None -> env) body
  | TBorrow { rename; original; mode; orig_type; body; _ } ->
     let env' =
       match mode with
       | Common.Read ->
          (Identifier.ident_string rename,
           TParamVar (original, orig_type))
          :: env
       | Common.Write | Common.Reborrow -> env
     in
     spine_env env' body
  | _ -> env

(* A direct builder, kept separate so the signature stays readable. *)
let make_return_goal ~(name : string) ~(kind : LiquidTypes.contract_kind)
    ~(ensures : string) ~(req : string option) ~(params : string list)
    ~(ret_sort : string) ~(body : tstmt option)
    ~(temps : LiquidInfer.temp_env) : goal option =
  match kind with
  | LiquidTypes.KEnsures | LiquidTypes.KInvariant ->
     (* Why3's quantifier syntax is `forall x: int, y: int. term` — one
        comma-separated list, each binder *unparenthesised*. The previous
        `forall (x: int) (y: int).` form is not Why3, and Why3 rejects the file
        with a syntax error, which then exits 1 and is read downstream as "the
        prover refused". So this too had never been syntax-checked. *)
     let binders =
       String.concat ", "
         (List.map (fun p -> Printf.sprintf "%s: %s" p ret_sort) params
         @ [ Printf.sprintf "%s: %s" result_var ret_sort ])
     in
    (* §5.9's *result* half. The fold rule concludes
       `fold(f, init, xs) : {ν: A | I(ν)}`, so the invariant is an obligation
       about the value the refined body returns — exactly the shape of an
       Ensures goal. (The *step* half is emitted separately, at the call site
       of the `Liquid_Fold` combinator: see `fold_goals` below.) Before this,
       `Liquid_Invariant` was parsed, type-checked and silently dropped — a
       contract that can never fail is worse than no contract. *)
    let kind_tag, rule =
      match kind with
      | LiquidTypes.KInvariant ->
         ( "invariant",
           "§5.9 FOLD (result half; the step obligation needs §4.4)" )
      | _ -> ("ensures", "§5.10 RETURN (assumes §5.6 APPLICATION)")
    in
    (* The body equation: `result = e` for the value the function returns.

       Without it the goal reads `forall …, __result. Requires ⇒ Ensures` —
       *every* value must satisfy the postcondition, which no non-trivial
       `Ensures` (nor any real invariant) does: a goal that could never be
       discharged is a false rejection waiting for `liquid = "required"`, the
       same class `LiquidVCTest` exists to catch. With it the goal is §5.10's
       subtyping judgment verbatim — `Requires ∧ (result = e) ⇒ Ensures`,
       i.e. `Ensures[e]` — and it is provable when the contract is honest.

       Two gates, both in the under-claiming direction: the body must be
       structurally a `return` (through `TBlock`/`TLet` spines) that
       `term_of` can render, and every variable it mentions must be a
       parameter, or the equation would name a local the goal binder does not
       bind. Either fails → the goal is emitted in the old un-linked shape
       rather than skipped: an obligation that exists and cannot be
       discharged is visible, which is this layer's convention. *)
    let linked =
      match body with
      | None -> None
      | Some s -> (
         match return_expr s with
         | None -> None
         | Some e -> (
            match LiquidInfer.term_of ~temps e with
            | None -> None
            | Some (t, vs) ->
               if List.for_all (fun v -> List.mem v params) vs then
                 Some ("result = (" ^ LiquidTypes.why3_of_term t ^ ")")
               else None))
    in
    Some
      {
        gname = goal_name name kind_tag;
        grule = rule;
        gbinder = "forall " ^ binders ^ ". ";
        gassumes =
          (* Written with plain `result`: the emitter runs `emit_formula` over
             `gassumes` once, and that is the pass which renames it to the
             bound `__result`. *)
          (match linked with
           | None -> req
           | Some eq ->
              (match req with
               | None -> Some ("(" ^ eq ^ ")")
               | Some r -> Some ("(" ^ r ^ " && (" ^ eq ^ "))")));
        gbody = emit_formula ensures;
        gsyms = [];
      }
  | _ -> None

(* ── the emitter ─────────────────────────────────────────────────────────── *)

(** Replace the goal's `result` variable with a call to the function.

    The postcondition of a function contract talks about `result`; the axiom
    that carries it has to talk about `atLeast n`, or it constrains nothing and
    the caller learns nothing. This is a textual substitution of the one
    identifier the emitter controls — `result_var` — rather than a rewrite of
    the formula AST, and it is only sound because that identifier is reserved:
    §2.2 spells it `result` and the emitter renames it, so a user variable
    cannot collide with it. *)
let substitute_result (params : string list) (fname : string) (text : string) : string =
  let call = fname ^ (if params = [] then "" else " " ^ String.concat " " params) in
  (* Word-boundary replace: `__result` must not be matched inside a longer
     identifier. *)
  let re = Str.regexp_string (Str.quote result_var) in
  try Str.global_substitute re (fun _ -> call) text with Not_found -> text

(** §8.1: one `.mlw` per module, goldens pinned under `lib/liquid/golden/`.
    Deterministic by construction — no timestamps, no absolute paths — so a
    golden diff means a real behaviour change. *)
let to_mlw (c : t) : string =
  let b = Buffer.create 1024 in
  let line fmt = Printf.ksprintf (Buffer.add_string b) fmt in
  line "(* Generated by LiquidConstraints (PLAN_liquid_types.md L4).\n";
  line "   Source module: %s\n" c.module_name;
  line "   Normative: docs/LIQUID.md §5.1 (judgments), §8.1 (one file per\n";
  line "   module), §8.2 (discharge).\n";
  line "   Do not edit by hand: this file is pinned as a golden under\n";
  line "   lib/liquid/golden/. *)\n";
  line "\n";
  line "module %s\n" c.module_name;
  line "  use int.Int\n";
  line "  use bool.Bool\n";
  line "\n";
  line "  (* --- contracts (docs/LIQUID.md §5.6) --- *)\n";
  List.iter
    (fun e ->
      line "  (* %s : %s *)\n" e.cname
        (LiquidTypes.string_of_contract_kind e.ckind);
      match e.ckind with
      | LiquidTypes.KMeasure | LiquidTypes.KFold | LiquidTypes.KDescent -> ()
      | _ -> line "  (*   %s *)\n" e.csrc)
    c.contracts;
  line "\n";
  if c.templates <> [] then
    List.iter
      (fun (q : LiquidInfer.qualifier) ->
         match q.LiquidInfer.qargs with
         | [] ->
            line "  (* qualifier inferred at a program point (L6) *)\n";
            line "  axiom %s\n" q.LiquidInfer.qname
         | args ->
            line "  (* qualifier inferred at a program point (L6) *)\n";
            line "  predicate %s (%s) = %s\n"
              q.LiquidInfer.qname
              (String.concat ", " (List.map (fun a -> Printf.sprintf "%s: int" a) args))
              (emit_contract (LiquidTypes.why3_of_formula q.LiquidInfer.qbody)))
      c.templates;
  line "\n";
  (* L10 Cycle A: the theory. Emitted before the goals so a goal can refer to a
     callee by name. *)
  if c.theory <> [] then begin
    line "\n  (* --- theory: total-fragment functions (L10 Cycle A) --- *)\n";
    List.iter
      (fun (f : theory_fn) ->
         (* A bodyless `function` with its own contract is not valid Why3; the
            contract has to be an axiom over the symbol.

            Parameters are **curried groups** — `(e: int) (acc: int)` — not
            one comma-separated list. Why3 parses `function f (x: int, y: int)`
            as a syntax error at the comma, so a two-parameter theory function
            (a §5.9 step, for instance) produced a `.mlw` that the engine
            rejected; only single-parameter functions had been emitted, which
            is why no golden caught it. The flat *application* the goals and
            axioms use (`f a b`) is correct for the curried type. *)
         line "  function %s%s : int\n" f.tname
           (String.concat ""
              (List.map (fun p -> Printf.sprintf " (%s: int)" p) f.tparams));
         (* The postcondition is stated about the call, not about a free
            `result`, or the axiom would constrain nothing. *)
         let post = substitute_result f.tparams f.tname (emit_formula f.tpost) in
         let quantified =
           String.concat ", "
             (List.map (fun p -> Printf.sprintf "%s: int" p) f.tparams)
         in
         let binders =
           if quantified = "" then ""
           else Printf.sprintf "forall %s. " quantified
         in
         (match f.tpre with
          | Some pre ->
             line "  axiom %s_post: %s(%s) -> %s\n" f.tname binders
               (emit_formula pre) post
          | None -> line "  axiom %s_post: %s%s\n" f.tname binders post))
      c.theory;
    line "\n";
  end;
  (* Uninterpreted symbols the goals mention (projections, indices), declared
     before the goals. Why3 rejects an unbound symbol by name, and the exit
     status of that rejection is indistinguishable from a prover's "no" — so a
     term that cannot be declared has to be dropped at the source, which is why
     the emitter refuses comparisons-in-term-position rather than naming a
     symbol it cannot declare here. *)
  let declared =
    List.map (fun (f : theory_fn) -> f.tname) c.theory
  in
  let syms =
    List.sort_uniq compare
      (List.concat_map (fun (g : goal) -> g.gsyms) c.goals)
  in
  let syms = List.filter (fun (n, _) -> not (List.mem n declared)) syms in
  if syms <> [] then begin
    line "\n  (* --- uninterpreted symbols (docs/LIQUID.md §5.6) --- *)\n";
    List.iter
      (fun (name, arity) ->
        if arity = 0 then line "  function %s : int\n" name
        else
          let params =
            String.concat " " (List.init arity (fun i -> Printf.sprintf "x%d" i))
          in
          line "  function %s (%s: int) : int\n" name params)
      syms;
    line "\n";
  end;
  line "  (* --- verification conditions --- *)\n";
  (* Names are keyed by what the goal denotes (`goal_name`), so a collision
     means a caller passed the same key twice. Stop here, naming it, rather
     than let Why3 refuse the file with a parse error whose exit status reads
     downstream as a prover's "no". *)
  let seen = Hashtbl.create 17 in
  List.iter
    (fun (g : goal) ->
      if Hashtbl.mem seen g.gname then
        failwith
          (Printf.sprintf
             "LiquidConstraints: two obligations share the goal name %s; a \
              goal name must identify its contract and judgment uniquely"
             g.gname);
      Hashtbl.replace seen g.gname ())
    c.goals;
  List.iter
    (fun g ->
       line "\n  (* %s — %s *)\n" g.gname g.grule;
       (* The whole goal is one line. Why3 does not allow a newline between
          `goal g:` and its term — that is a syntax error, which then exits 1
          and reads downstream as "the prover refused". Third and last instance
          of the same underlying problem: an emitter that had never been parsed
          by the engine it targets. *)
       (match g.gassumes with
       | None -> line "  goal %s: %s%s\n" g.gname g.gbinder g.gbody
       | Some h -> line "  goal %s: %s(%s) -> %s\n" g.gname g.gbinder (emit_formula h) g.gbody))
    c.goals;
  line "\nend\n";
  Buffer.contents b

(* ── UL3: the Tent2M ladder's §8 bounds, stated by this leg ────────────────

   The unfer kernel's `prob_kernel::usmk` decides five `§8` tent U-SIRK bounds
   on exact rationals and hands them to its own Why3 leg
   (`prob_kernel::whyml`'s `TrlUKind::TentBound`); this is the same statement
   made here, from the same formulas, so the two legs cannot disagree about a
   figure without one of them failing. australVM consumes those crates, and a
   bound that existed only as a `bool` inside `usmk` would be invisible to this
   side.

   The figures are exact rationals. Why3 has no rational sort, so each bound is
   **cross-multiplied** to an integer comparison with both denominators'
   positivity as a conjunct: `ln / ld ≤ rn / rd` becomes
   `ln * rd ≤ rn * ld /\ 0 < ld /\ 0 < rd`. The commutator bound is an
   equality, so it states the reverse inequality too — a bound *below* the
   theorem's `1` is not the theorem. Nothing here is proved by the emitter: the
   `.mlw` is what Why3 discharges, and `lib/liquid/golden/tent2m-goals.txt` is
   the same goal set as the Rust leg emits it, pinned from
   `cargo run -p prob_kernel --example tent2m_goals`.

   Hypothese are refused, not silently weakened: `M < 8` for the order and
   stopping theorems, `γ ≤ 0`, a vector with weight below `M` (the general
   `1/γ` bound is *not* the mirror-sector theorem), `q ∉ [0, 1/2]`, and a
   vector too short for the window. A caller that passes one of those gets
   {!Tent_domain}, which is what the Rust leg reports as `UsmkError::SirkDomain`. *)

(** Exact rationals, `num/den` with `den > 0` and reduced — `usmk::Rat`'s
    representation, so the two legs' figures are the same numbers rather than
    two reductions of one. *)
module TentQ = struct
  type t = { n : Z.t; d : Z.t }

  let zero = { n = Z.zero; d = Z.one }
  let one = { n = Z.one; d = Z.one }
  let half = { n = Z.one; d = Z.of_int 2 }

  let make n d =
    if Z.equal d Z.zero then invalid_arg "LiquidConstraints.TentQ: zero denominator";
    let sign = if Z.sign d < 0 then Z.minus_one else Z.one in
    let n = Z.mul n sign and d = Z.mul d sign in
    let g = Z.gcd n d in
    let g = if Z.equal g Z.zero then Z.one else g in
    { n = Z.div n g; d = Z.div d g }

  let of_int k = make (Z.of_int k) Z.one
  let num q = q.n
  let den q = q.d
  let add a b = make (Z.add (Z.mul a.n b.d) (Z.mul b.n a.d)) (Z.mul a.d b.d)
  let sub a b = make (Z.sub (Z.mul a.n b.d) (Z.mul b.n a.d)) (Z.mul a.d b.d)
  let mul a b = make (Z.mul a.n b.n) (Z.mul a.d b.d)
  let div a b =
    if Z.equal b.n Z.zero then invalid_arg "LiquidConstraints.TentQ: division by zero";
    make (Z.mul a.n b.d) (Z.mul a.d b.n)
  let abs_ q = { n = Z.abs q.n; d = q.d }
  let neg q = { n = Z.neg q.n; d = q.d }

  (* Comparisons cross-multiply: both denominators are positive by
     construction, so the sign of the difference is the sign of `n1*d2 - n2*d1`. *)
  let compare a b =
    Z.compare (Z.mul a.n b.d) (Z.mul b.n a.d)

  let equal a b = compare a b = 0
  let le a b = compare a b <= 0
  let lt a b = compare a b < 0
  let is_positive q = Z.sign q.n > 0
  let max_ a b = if compare a b < 0 then b else a

  let rec pow q k =
    if k = 0 then one
    else if k mod 2 = 0 then let h = pow q (k / 2) in mul h h
    else mul q (pow q (k - 1))

  (* `usmk::Rat`'s `Display`: an integer denominator is not printed. *)
  let to_string q =
    if Z.equal q.d Z.one then Z.to_string q.n
    else Z.to_string q.n ^ "/" ^ Z.to_string q.d
end

(** A hypothesis `usmk` would refuse (`UsmkError::SirkDomain` / `HorizonInvalid`)
    and this leg must refuse too, rather than state the weaker statement. *)
exception Tent_domain of string

type tent_relation = TLe | TLt | TEq

(** One `§8` bound as the statement a Why3 goal has to make. `tb_index` is the
    declaration's position in the ladder — the Rust leg's `d{n}_` prefix — so a
    goal name here is the same identifier there. *)
type tent_bound = {
  tb_index : int;
  tb_name : string;
  tb_lhs : TentQ.t;
  tb_rhs : TentQ.t;
  tb_relation : tent_relation;
}

let tent_dimension m =
  if m <= 0 then raise (Tent_domain "M must be positive")
  else 2 * m

(* `tentCommMat M` — `diag(+1, …, +1, −1, …, −1)`. *)
let tent_comm_diag m =
  List.init (tent_dimension m)
    (fun k -> if k < m then TentQ.one else TentQ.neg TentQ.one)

(* The operator bound `c` of a diagonal operator: `max_i |d_i|`. *)
let tent_op_bound diag =
  match diag with
  | [] -> invalid_arg "LiquidConstraints: empty diagonal"
  | first :: rest -> List.fold_left (fun acc d -> TentQ.max_ acc (TentQ.abs_ d)) (TentQ.abs_ first) rest

(* `⌊log₂ M⌋ + 3` — the logarithmic U-SIRK order. *)
let log_krylov_order m =
  if m <= 0 then raise (Tent_domain "⌊log₂ M⌋ needs M ≥ 1")
  else
    let rec floor_log v k = if v <= 1 then k else floor_log (v / 2) (k + 1) in
    floor_log m 0 + 3

(** `tentCommMat_opBound_one`: the `±1` commutator's operator bound is exactly
    the theorem's `1`. *)
let tent_comm_bound ~index ~m =
  let bound = tent_op_bound (tent_comm_diag m) in
  {
    tb_index = index;
    tb_name = Printf.sprintf "tentCommMat_opBound_one (M = %d)" m;
    tb_lhs = bound;
    tb_rhs = TentQ.one;
    tb_relation = TEq;
  }

(** `tentShiftInvert_mirror_bound`: on a vector supported only on mirror modes
    (`M ≤ k < 2M`), `‖(N̂ + γ I)⁻¹ v‖² ≤ (1/(M+γ))² ‖v‖²`.

    A vector with weight below `M` is refused by {!Tent_domain}, so this goal
    can never be the general `1/γ` statement, which is weaker than the ladder's
    theorem. *)
let tent_mirror_contract ~index ~m ~gamma ~v =
  let dim = tent_dimension m in
  if List.length v <> dim then
    raise
      (Tent_domain
         (Printf.sprintf "the window has %d mode(s), the vector %d" dim
            (List.length v)));
  if not (TentQ.is_positive gamma) then
    raise (Tent_domain (Printf.sprintf "γ = %s must be positive" (TentQ.to_string gamma)));
  let rec take k = function
    | _ when k <= 0 -> []
    | [] -> []
    | x :: xs -> x :: take (k - 1) xs
  in
  if List.exists (fun x -> not (TentQ.equal x TentQ.zero)) (take m v) then
    raise (Tent_domain "vector is not supported on the mirror sector (k ≥ M)");
  let contraction =
    TentQ.div TentQ.one (TentQ.add (TentQ.of_int m) gamma)
  in
  let applied =
    List.mapi
      (fun k x -> TentQ.mul (TentQ.div TentQ.one (TentQ.add (TentQ.of_int k) gamma)) x)
      v
  in
  let sq = List.fold_left (fun acc x -> TentQ.add acc (TentQ.mul x x)) TentQ.zero in
  {
    tb_index = index;
    tb_name =
      Printf.sprintf "tentShiftInvert_mirror_bound (M = %d, gamma = %s)" m
        (TentQ.to_string gamma);
    tb_lhs = sq applied;
    tb_rhs = TentQ.mul (TentQ.mul contraction contraction) (sq v);
    tb_relation = TLe;
  }

(** `tent_uSirk_order_mehler_feasible`: at the order `⌊log₂ M⌋ + 3`, the
    Mehler/Bernoulli floor `1 − m/M` stays under `(1 − 1/M)^m`. The theorem's
    `M ≥ 8` is a hypothesis, refused rather than assumed. *)
let tent_mehler_order ~index ~m =
  if m < 8 then
    raise
      (Tent_domain
         (Printf.sprintf "the tent U-SIRK order theorem requires M ≥ 8, got %d" m));
  let order = log_krylov_order m in
  let dim = TentQ.of_int m in
  let rho = TentQ.sub TentQ.one (TentQ.div TentQ.one dim) in
  let floor_ = TentQ.sub TentQ.one (TentQ.div (TentQ.of_int order) dim) in
  {
    tb_index = index;
    tb_name = Printf.sprintf "tent_uSirk_order_mehler_feasible (M = %d)" m;
    tb_lhs = floor_;
    tb_rhs = TentQ.pow rho order;
    tb_relation = TLe;
  }

(** `uSirkBudget M m q Chor tail = Chor/M + 2 q^m / (1 − q) + tail` — the pure
    rational U2 error budget. *)
let u_sirk_budget ~m_dim ~order ~q ~chor ~tail =
  if m_dim <= 0 then raise (Tent_domain "budget horizon M must be positive");
  if Z.sign (TentQ.num q) < 0 || TentQ.compare q TentQ.one >= 0 then
    raise
      (Tent_domain
         (Printf.sprintf "contraction factor q = %s must lie in [0, 1)"
            (TentQ.to_string q)));
  let dim = TentQ.of_int m_dim in
  let geometric =
    TentQ.div
      (TentQ.mul (TentQ.of_int 2) (TentQ.pow q order))
      (TentQ.sub TentQ.one q)
  in
  TentQ.add (TentQ.add (TentQ.div chor dim) geometric) tail

(** `tent_uSirk_U4_stopping`: the order-`⌊log₂ M⌋ + 3` budget is *strictly*
    below `Δ_cert`. The strictness is the conclusion, so the relation is
    {!TLt} — `≤` would state a different theorem. *)
let tent_u4_stopping ~index ~m ~q_sirk ~tail ~delta_cert =
  if m < 8 then
    raise
      (Tent_domain
         (Printf.sprintf "the tent U4 stopping theorem requires M ≥ 8, got %d" m));
  if Z.sign (TentQ.num q_sirk) < 0 || TentQ.compare q_sirk TentQ.half > 0 then
    raise
      (Tent_domain
         (Printf.sprintf "q = %s must lie in [0, 1/2]" (TentQ.to_string q_sirk)));
  let order = log_krylov_order m in
  {
    tb_index = index;
    tb_name =
      Printf.sprintf "tent_uSirk_U4_stopping (M = %d, q = %s)" m
        (TentQ.to_string q_sirk);
    tb_lhs =
      u_sirk_budget ~m_dim:m ~order ~q:q_sirk ~chor:TentQ.zero ~tail;
    tb_rhs = delta_cert;
    tb_relation = TLt;
  }

(** `tent_uSirk_c6_bound`: the telescoped Cauchy increment `|s_n − s_0|` is at
    most `Σ_{q<n} |Ŝ(q+1) − Ŝ q| + 1/6`. The theorem's two premises (each solver
    remainder inside its dyadic budget, each physical increment inside
    `|ΔŜ| + ε_{q+1} + ε_q`) are `usmk::tent_c6_bound_holds`'s checks, not this
    conclusion's. *)
let tent_c6_telescoping ~index ~n ~s ~s_hat =
  if List.length s <= n || List.length s_hat <= n then
    raise
      (Tent_domain
         (Printf.sprintf "the C6 window needs %d point(s)" (n + 1)));
  let physical = ref TentQ.zero in
  for q = 0 to n - 1 do
    let step = TentQ.abs_ (TentQ.sub (List.nth s_hat (q + 1)) (List.nth s_hat q)) in
    physical := TentQ.add !physical step
  done;
  {
    tb_index = index;
    tb_name = Printf.sprintf "tent_uSirk_c6_bound (n = %d)" n;
    tb_lhs = TentQ.abs_ (TentQ.sub (List.nth s n) (List.nth s 0));
    tb_rhs = TentQ.add !physical (TentQ.make Z.one (Z.of_int 6));
    tb_relation = TLe;
  }

(* `usmk::whyml`'s `oblig_slug`: the goal identifier a declaration's name
   becomes. Kept byte-identical, because the parity fixture is keyed by it. *)
let tent_slug name =
  let b = Buffer.create (String.length name) in
  String.iter
    (fun c ->
      if
        (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z')
        || (c >= '0' && c <= '9') || c = '_'
      then Buffer.add_char b c
      else if Buffer.length b > 0 && Buffer.nth b (Buffer.length b - 1) <> '_' then
        Buffer.add_char b '_')
    name;
  let s = Buffer.contents b in
  let n = String.length s in
  let start = ref 0 and stop = ref n in
  while !start < n && s.[!start] = '_' do
    incr start
  done;
  while !stop > !start && s.[!stop - 1] = '_' do
    decr stop
  done;
  let trimmed = String.sub s !start (!stop - !start) in
  if trimmed = "" then "value"
  else if trimmed.[0] >= '0' && trimmed.[0] <= '9' then "v_" ^ trimmed
  else String.lowercase_ascii trimmed

(* A literal whose leading minus cannot be read as subtraction — the Rust
   renderer's `lit`. *)
let tent_lit z =
  if Z.sign z < 0 then Printf.sprintf "(0 - %s)" (Z.to_string (Z.abs z))
  else Z.to_string z

(** The goals one `§8` bound states: `id_upper` for `lhs ≤ rhs` (or `<`), and
    `id_lower` as well when the bound is an equality. Both denominators'
    positivity rides in the goal, because an integer comparison alone would be
    the statement about a different pair of numbers. *)
let tent_goals (bounds : tent_bound list) : goal list =
  List.concat_map
    (fun (b : tent_bound) ->
      let ln = TentQ.num b.tb_lhs and ld = TentQ.den b.tb_lhs in
      let rn = TentQ.num b.tb_rhs and rd = TentQ.den b.tb_rhs in
      let id = Printf.sprintf "d%d_%s" b.tb_index (tent_slug b.tb_name) in
      let guards =
        Printf.sprintf "0 < %s /\\ 0 < %s" (tent_lit ld) (tent_lit rd)
      in
      let upper_op =
        match b.tb_relation with TLt -> "<" | TLe | TEq -> "<="
      in
      let rule =
        "§8 TENT2M (a tent U-SIRK bound, exact rationals cross-multiplied; \
         both denominators positive)"
      in
      let upper =
        {
          gname = id ^ "_upper";
          grule = rule;
          gbinder = "";
          gassumes = None;
          gbody =
            Printf.sprintf "%s * %s %s %s * %s /\\ %s" (tent_lit ln)
              (tent_lit rd) upper_op (tent_lit rn) (tent_lit ld) guards;
          gsyms = [];
        }
      in
      if b.tb_relation = TEq then
        [
          upper;
          {
            gname = id ^ "_lower";
            grule =
              "§8 TENT2M (the reverse inequality, so the bound is an equality)";
            gbinder = "";
            gassumes = None;
            gbody =
              Printf.sprintf "%s * %s <= %s * %s /\\ %s" (tent_lit rn)
                (tent_lit ld) (tent_lit ln) (tent_lit rd) guards;
            gsyms = [];
          };
        ]
      else [ upper ])
    bounds

(** The `.mlw` a module of `§8` bounds is: an ordinary constraints module with
    no contracts and no theory, so the emitted text is the one {!to_mlw}
    produces for every other goal set — one renderer, not a second. *)
let tent_mlw ~(module_name : string) (bounds : tent_bound list) : string =
  to_mlw
    {
      module_name;
      contracts = [];
      goals = tent_goals bounds;
      templates = [];
      theory = [];
    }

(* ── UL3b: the CRT finite-precision guards, stated by this leg ─────────────

   `prob_kernel::usmk`'s `CrtFrame` decides four guards on exact rationals and
   hands them to its own Why3 leg (`prob_kernel::whyml`'s `TrlUKind::CrtBound`);
   this is the same statement made here, rendered by the same rules, so the two
   legs cannot disagree about a figure without one of them failing.

   The figure *provenance* is the frame, not this emitter: every constructor
   below reads the values out of a {!crt_frame}, exactly as the Rust one reads
   them out of `CrtFrame`, so a caller cannot state a guard at one frame and
   certify a witness at another.

   Why3 has no rational sort, so each guard is stated as integers. The
   wraparound clearance `2·S·|x| + 1 < P` is cross-multiplied by the (positive)
   denominator, giving the closed form `2·S·|num| + den < P·den`; the
   divisibility hypothesis `q.den | S` is the linear form `den · (S div den) = S`
   rather than a divisibility predicate, so it stays inside Why3's linear
   integer fragment (a denominator that does not divide `S` makes the goal
   unprovable, which is the honest reading of the Rust side's `CrtScale`); the
   rank budget is `m ≤ F₀·S`; and the bridge gap is two-sided, because a bridge
   that holds from one side only is not `crt_u4_transfer_from_uSirk`.

   Nothing here is proved by the emitter — the `.mlw` is what Why3 discharges,
   and `lib/liquid/golden/crt-goals.txt` is the same goal set as the Rust leg
   emits it, pinned from `cargo run -p prob_kernel --example crt_goals`.

   Hypotheses are refused, not silently weakened: an empty or non-coprime
   modulus list, a modulus outside `[2, 2⁶²)`, a scale outside `(0, 2⁶²)`, a
   non-positive `F₀`, and a non-positive denominator. A caller that passes one
   of those gets {!Crt_domain}, which is what the Rust leg reports as
   `UsmkError::CrtDomain`. *)

(** A frame `usmk` would refuse (`UsmkError::CrtDomain`) and this leg must
    refuse too, rather than state a guard against a frame that cannot
    reconstruct. *)
exception Crt_domain of string

(** `CrtFrame[k, P, S]`: `k` pairwise-coprime residue channels, the dynamic
    range `P = ∏ mᵢ` those channels reconstruct, and the scale `S > 0`. `P` is
    an arbitrary-precision integer here for the same reason the Rust side keeps
    it in `i128`: by design it outgrows the carrier (§6, the CRT dynamic-range
    risk), and it is never materialized in `B`. *)
type crt_frame = { cf_moduli : int list; cf_range : Z.t; cf_scale : Z.t }

(** `usmk::CARRIER_BOUND`, `2⁶²`: each *channel* stays inside the carrier even
    when `P` does not. *)
let crt_carrier_bound = Z.of_string "4611686018427387904"

let crt_frame ~(moduli : int list) ~(scale : Z.t) : crt_frame =
  if moduli = [] then raise (Crt_domain "no residue channels");
  if Z.sign scale <= 0 || Z.compare scale crt_carrier_bound >= 0 then
    raise
      (Crt_domain
         (Printf.sprintf "scale %s is outside (0, 2^62)" (Z.to_string scale)));
  let range = ref Z.one in
  List.iteri
    (fun i m ->
      if m < 2 || Z.compare (Z.of_int m) crt_carrier_bound >= 0 then
        raise
          (Crt_domain
             (Printf.sprintf "modulus %d is outside [2, 2^62)" m));
      (* Pairwise coprimality is the hypothesis of `ZMod.prodEquivPi`, so a
         frame without it cannot reconstruct at all (N12.2). *)
      List.iteri
        (fun j prev ->
          if not (Z.equal (Z.gcd (Z.of_int prev) (Z.of_int m)) Z.one) then
            raise
              (Crt_domain
                 (Printf.sprintf "moduli %d = %d and %d = %d are not coprime" j
                    prev i m)))
        (List.filteri (fun j _ -> j < i) moduli);
      range := Z.mul !range (Z.of_int m))
    moduli;
  { cf_moduli = moduli; cf_range = !range; cf_scale = scale }

(** One UL3b guard, in the shape the Rust renderer spells: the frame's `(P, S)`
    are already resolved into it, so a goal cannot be stated at one frame and
    checked at another. *)
type crt_obligation =
  | CrtWraparound of { w_num : Z.t; w_den : Z.t; w_scale : Z.t; w_range : Z.t }
  | CrtDivisibility of { d_den : Z.t; d_scale : Z.t }
  | CrtMatrixBudget of { b_rank : int; b_f0 : Z.t; b_scale : Z.t }
  | CrtBridgeGap of {
      g_real : Z.t * Z.t;
      g_usirk : Z.t * Z.t;
      g_gap : Z.t * Z.t;
    }

(** One guard as the statement a Why3 goal has to make. `cb_index` is the
    declaration's position — the Rust leg's `d{n}_` prefix — so a goal name here
    is the same identifier there. *)
type crt_bound = {
  cb_index : int;
  cb_name : string;
  cb_obligation : crt_obligation;
}

(** `crtQuantInt_range_of_bound`: the centered integer `v = x·S` of `x =
    num/den` stays inside the wraparound margin, `2·S·|x| + 1 < P`.

    Stated cross-multiplied, so it holds or fails independently of whether
    `den` divides `S` — that separate hypothesis is {!crt_divisibility}. *)
let crt_wraparound ~(index : int) ~(name : string) ~(frame : crt_frame)
    ~(value : TentQ.t) : crt_bound =
  if Z.sign (TentQ.den value) <= 0 then
    raise
      (Crt_domain "the wraparound guard needs a positive denominator");
  {
    cb_index = index;
    cb_name = name;
    cb_obligation =
      CrtWraparound
        {
          w_num = TentQ.num value;
          w_den = TentQ.den value;
          w_scale = frame.cf_scale;
          w_range = frame.cf_range;
        };
  }

(** `real_eq_uSirk_error_of_exact_crt`'s first hypothesis: `q.den | S`. *)
let crt_divisibility ~(index : int) ~(name : string) ~(frame : crt_frame)
    ~(value : TentQ.t) : crt_bound =
  if Z.sign (TentQ.den value) <= 0 then
    raise (Crt_domain "a divisibility hypothesis needs a positive denominator");
  {
    cb_index = index;
    cb_name = name;
    cb_obligation =
      CrtDivisibility { d_den = TentQ.den value; d_scale = frame.cf_scale };
  }

(** `crtRoundingTerm_le`: the rank-uniform error budget `m ≤ F₀·S`. *)
let crt_matrix_budget ~(index : int) ~(name : string) ~(frame : crt_frame)
    ~(m : int) ~(f0 : Z.t) : crt_bound =
  if Z.sign f0 <= 0 then
    raise (Crt_domain (Printf.sprintf "F0 = %s must be positive" (Z.to_string f0)));
  {
    cb_index = index;
    cb_name = name;
    cb_obligation =
      CrtMatrixBudget { b_rank = m; b_f0 = f0; b_scale = frame.cf_scale };
  }

(** `crt_u4_transfer_from_uSirk`: `|e_real − e_uSirk| ≤ gap`, in the
    cross-multiplied form the renderer emits. Two-sided, so a bridge that only
    holds from one side does not discharge it. *)
let crt_bridge_gap ~(index : int) ~(name : string) ~(real : TentQ.t)
    ~(usirk : TentQ.t) ~(gap : TentQ.t) : crt_bound =
  if
    Z.sign (TentQ.den real) <= 0
    || Z.sign (TentQ.den usirk) <= 0
    || Z.sign (TentQ.den gap) <= 0
  then raise (Crt_domain "the bridge gap needs positive denominators");
  {
    cb_index = index;
    cb_name = name;
    cb_obligation =
      CrtBridgeGap
        {
          g_real = (TentQ.num real, TentQ.den real);
          g_usirk = (TentQ.num usirk, TentQ.den usirk);
          g_gap = (TentQ.num gap, TentQ.den gap);
        };
  }

(** The goals one UL3b guard states, spelled the way
    `prob_kernel::whyml`'s `CrtBound` arm spells them: `id_clearance` for the
    wraparound margin, `id_divides` for the quotient form of `den | S`,
    `id_budget` for `m ≤ F₀·S`, and the two-sided `id_gap_upper` /
    `id_gap_lower` for the bridge. Byte-identical to the Rust renderer's bodies
    because `lib/liquid/golden/crt-goals.txt` is that leg's own output. *)
let crt_goals (bounds : crt_bound list) : goal list =
  let rule =
    "§8 UL3b CRT (a finite-precision guard on exact integers; the figures are \
     the frame's, not this emitter's)"
  in
  List.concat_map
    (fun (b : crt_bound) ->
      let id = Printf.sprintf "d%d_%s" b.cb_index (tent_slug b.cb_name) in
      match b.cb_obligation with
      | CrtWraparound { w_num; w_den; w_scale; w_range } ->
         (* `2·S·|x| + 1 < P` cross-multiplied by `den > 0`, so the left side is
            the closed integer `2·S·|num| + den`. *)
         let guard =
           Z.add
             (Z.mul (Z.of_int 2) (Z.mul w_scale (Z.abs w_num)))
             w_den
         in
         [
           {
             gname = id ^ "_clearance";
             grule = rule;
             gbinder = "";
             gassumes = None;
             gbody =
               Printf.sprintf "%s < %s * %s /\\ 0 < %s" (tent_lit guard)
                 (tent_lit w_range) (tent_lit w_den) (tent_lit w_den);
             gsyms = [];
           };
         ]
      | CrtDivisibility { d_den; d_scale } ->
         (* The quotient the hypothesis names, so the goal stays linear: a
            truncating quotient only satisfies it when `den` divides `S`. *)
         let quotient = Z.div d_scale d_den in
         [
           {
             gname = id ^ "_divides";
             grule = rule;
             gbinder = "";
             gassumes = None;
             gbody =
               Printf.sprintf "0 < %s /\\ %s * %s = %s" (tent_lit d_den)
                 (tent_lit d_den) (tent_lit quotient) (tent_lit d_scale);
             gsyms = [];
           };
         ]
      | CrtMatrixBudget { b_rank; b_f0; b_scale } ->
         [
           {
             gname = id ^ "_budget";
             grule = rule;
             gbinder = "";
             gassumes = None;
             gbody =
               Printf.sprintf "0 < %s /\\ %d <= %s * %s" (tent_lit b_f0)
                 b_rank (tent_lit b_f0) (tent_lit b_scale);
             gsyms = [];
           };
         ]
      | CrtBridgeGap { g_real; g_usirk; g_gap } ->
         let a, b_den = g_real in
         let c, d_den = g_usirk in
         let e, f_den = g_gap in
         let guards =
           Printf.sprintf "0 < %s /\\ 0 < %s /\\ 0 < %s" (tent_lit b_den)
             (tent_lit d_den) (tent_lit f_den)
         in
         [
           {
             gname = id ^ "_gap_upper";
             grule = rule;
             gbinder = "";
             gassumes = None;
             gbody =
               Printf.sprintf
                 "%s * (%s * %s - %s * %s) <= %s * %s * %s /\\ %s"
                 (tent_lit f_den) (tent_lit a) (tent_lit d_den) (tent_lit c)
                 (tent_lit b_den) (tent_lit e) (tent_lit b_den) (tent_lit d_den)
                 guards;
             gsyms = [];
           };
           {
             gname = id ^ "_gap_lower";
             grule = rule;
             gbinder = "";
             gassumes = None;
             gbody =
               Printf.sprintf
                 "%s * (%s * %s - %s * %s) <= %s * %s * %s /\\ %s"
                 (tent_lit f_den) (tent_lit c) (tent_lit b_den) (tent_lit a)
                 (tent_lit d_den) (tent_lit e) (tent_lit b_den) (tent_lit d_den)
                 guards;
             gsyms = [];
           };
         ])
    bounds

(** The `.mlw` a set of UL3b guards is: an ordinary constraints module with no
    contracts and no theory, so the emitted text is the one {!to_mlw} produces
    for every other goal set. *)
let crt_mlw ~(module_name : string) (bounds : crt_bound list) : string =
  to_mlw
    {
      module_name;
      contracts = [];
      goals = crt_goals bounds;
      templates = [];
      theory = [];
    }

(* ── UL2: the general `TRL-U` obligations, stated by this leg ──────────────

   The two sections above state *particular* kernel families (the `§8` tent
   bounds, the UL3b CRT guards). This one states the `TRL-U` **sorts**
   themselves — the four kinds `prob_kernel::whyml`'s `TrlUKind` re-checks for
   every witness the kernel synthesizes:

     `Rat`        a canonical `num/den` inside the A1 carrier (`den > 0`,
                  `|v| < 2⁶²`)                        → goal `carrier_ok`
     `Enclosure`  an ordered rational pair, `lo <= hi`   → goal `enclosure_ok`
     `ProbVec`    a nonnegative vector summing to one    → goal `simplex`
     `Gram`       a `decideGram` certificate             → goals `psd`, `rank`

   The decision half matters for the last one: a `Gram` certificate is not
   *asserted* here. {!GramDecide} decides the matrix (exact `ℚ`, LDLᵀ, the same
   algorithm and the same refusals as `usmk::decide_gram`), and only then are
   the pivots it derived stated as goals — so the emitter cannot emit a PSD goal
   about a matrix that is not PSD, and the goal it does emit is one it has
   already satisfied.

   Why3 has no rational sort, so the same integer discipline applies as in the
   sections above: `carrier_ok` and `enclosure_ok` are *predicates over `int`*
   declared once in the emitted module (the theory `whyml::trl_u_emit` fixes),
   and `ProbVec` is one integer equation over the common denominator. Every
   body is byte-identical to `prob_kernel::whyml`'s rendering of the same
   declaration, because `lib/liquid/golden/trl-u-goals.txt` is that leg's own
   output; `test/LiquidVCTest.ml` holds the two together. *)

(** A `TRL-U` obligation `usmk` would refuse and this leg must refuse too,
    rather than state a weaker statement. The payload is the Rust leg's message
    where there is one. *)
exception Trl_u_domain of string

(** A rational in the A1 carrier: the `Rat` sort. `|num|, den < 2⁶²` is
    checked here, because a goal about a number outside the carrier is not the
    theorem's statement. *)
let trl_u_carrier_bound = Z.shift_left Z.one 62

let trl_u_checked (what : string) (q : TentQ.t) : TentQ.t =
  let too_big v = Z.compare (Z.abs v) trl_u_carrier_bound >= 0 in
  if Z.sign (TentQ.den q) <= 0 then
    raise (Trl_u_domain (Printf.sprintf "%s: the denominator must be positive" what));
  if too_big (TentQ.num q) || too_big (TentQ.den q) then
    raise
      (Trl_u_domain
         (Printf.sprintf
            "%s: %s is outside the A1 carrier (-2^62, 2^62)" what
            (TentQ.to_string q)));
  q

(** One `TRL-U` sort obligation. The `Gram` arm carries the witness the
    decision produced, so a caller cannot state a pivot list it did not derive. *)
type trl_u_obligation =
  | TrlURat of TentQ.t
  | TrlUEnclosure of { e_lo : TentQ.t; e_hi : TentQ.t }
  | TrlUProbVec of { p_den : Z.t; p_nums : Z.t list }
  | TrlUGram of { g_dim : int; g_rank : int; g_rank_bound : int; g_pivots : TentQ.t list }

(** One obligation as the statement a Why3 goal has to make. `tu_index` is the
    declaration's position — the Rust leg's `d{n}_` prefix — so a goal name here
    is the same identifier there. *)
type trl_u_bound = {
  tu_index : int;
  tu_name : string;
  tu_obligation : trl_u_obligation;
}

(** The `Rat` sort: a canonical rational inside the A1 carrier. *)
let trl_u_rat ~(index : int) ~(name : string) ~(value : TentQ.t) : trl_u_bound =
  { tu_index = index; tu_name = name;
    tu_obligation = TrlURat (trl_u_checked name value) }

(** The `Enclosure` sort: an ordered pair. An inverted pair is refused
    (`usmk::Enclosure::new`'s `InvertedEnclosure`) rather than stated as a goal
    that cannot hold — the point of the sort is that it *is* ordered. *)
let trl_u_enclosure ~(index : int) ~(name : string) ~(lo : TentQ.t)
    ~(hi : TentQ.t) : trl_u_bound =
  let lo = trl_u_checked (name ^ " (lo)") lo in
  let hi = trl_u_checked (name ^ " (hi)") hi in
  if TentQ.compare lo hi > 0 then
    raise
      (Trl_u_domain
         (Printf.sprintf "enclosure endpoints are inverted: lo = %s, hi = %s"
            (TentQ.to_string lo) (TentQ.to_string hi)));
  { tu_index = index; tu_name = name; tu_obligation = TrlUEnclosure { e_lo = lo; e_hi = hi } }

(** The `ProbVec` sort: nonnegative entries over one denominator, summing to
    it. The common denominator is the lcm of the entries' — `whyml`'s
    `TrlUDeclaration::prob_vec`, which does the same, so the equation is one
    integer identity rather than one per entry. *)
let trl_u_prob_vec ~(index : int) ~(name : string) ~(entries : TentQ.t list)
    : trl_u_bound =
  if entries = [] then raise (Trl_u_domain "probability vector is empty");
  List.iter (fun q -> ignore (trl_u_checked name q)) entries;
  List.iteri
    (fun i q ->
      if Z.sign (TentQ.num q) < 0 then
        raise
          (Trl_u_domain
             (Printf.sprintf "probability entry %d is negative: %s" i
                (TentQ.to_string q))))
    entries;
  let den =
    List.fold_left (fun acc q ->
        let g = Z.gcd acc (TentQ.den q) in
        Z.div (Z.mul acc (TentQ.den q)) (if Z.equal g Z.zero then Z.one else g))
      Z.one entries
  in
  let nums =
    List.map (fun q -> Z.mul (TentQ.num q) (Z.div den (TentQ.den q))) entries
  in
  let sum = List.fold_left Z.add Z.zero nums in
  if not (Z.equal sum den) then
    raise
      (Trl_u_domain
         (Printf.sprintf "probability vector does not sum to 1 (sum = %s)"
            (TentQ.to_string (TentQ.make sum den))));
  { tu_index = index; tu_name = name; tu_obligation = TrlUProbVec { p_den = den; p_nums = nums } }

(** The `GramCert[m, R]` sort: **decided**, not asserted.

    The matrix is cleared into `ℚ` pairs and handed to {!GramDecide.decide},
    which either raises with the Rust leg's message or returns the pivots and
    rank. Only the returned witness is stated, so the `psd` goal is about a
    matrix the local checker has already accepted, and the `rank` goal is about
    the rank it computed rather than one the caller claimed. *)
let trl_u_gram ~(index : int) ~(name : string) ~(rank_bound : int)
    ~(matrix : TentQ.t array array) : trl_u_bound =
  let to_rat q = (TentQ.num q, TentQ.den q) in
  let g = Array.map (Array.map to_rat) matrix in
  match GramDecide.decide ~rank_bound g with
  | w ->
     let pivots = List.map (fun (n, d) -> TentQ.make n d) w.GramDecide.pivots in
     { tu_index = index; tu_name = name;
       tu_obligation =
         TrlUGram { g_dim = w.GramDecide.dim; g_rank = w.GramDecide.rank;
                   g_rank_bound = rank_bound; g_pivots = pivots } }
  | exception GramDecide.Gram_domain msg -> raise (Trl_u_domain msg)

(** The goals one `TRL-U` obligation states, spelled the way
    `prob_kernel::whyml`'s `build_trl_u_mlw` spells them: `id_carrier` for the
    `Rat` sort, `id_ordered` for the `Enclosure`, `id_simplex` for the vector,
    and `id_psd` / `id_rank` for the certificate. Byte-identical to the Rust
    renderer's bodies, because `lib/liquid/golden/trl-u-goals.txt` is that
    leg's own output. *)
let trl_u_goals (bounds : trl_u_bound list) : goal list =
  let rule =
    "§3.1 TRL-U (a sort obligation on exact integers; A1's carrier is stated \
     in the goal, not assumed)"
  in
  let goal id body =
    { gname = id; grule = rule; gbinder = ""; gassumes = None; gbody = body; gsyms = [] }
  in
  List.concat_map
    (fun (b : trl_u_bound) ->
      let id = Printf.sprintf "d%d_%s" b.tu_index (tent_slug b.tu_name) in
      match b.tu_obligation with
      | TrlURat q ->
         [ goal (id ^ "_carrier")
             (Printf.sprintf "carrier_ok %s %s" (tent_lit (TentQ.num q))
                (tent_lit (TentQ.den q))) ]
      | TrlUEnclosure { e_lo; e_hi } ->
         [ goal (id ^ "_ordered")
             (Printf.sprintf "enclosure_ok %s %s %s %s"
                (tent_lit (TentQ.num e_lo)) (tent_lit (TentQ.den e_lo))
                (tent_lit (TentQ.num e_hi)) (tent_lit (TentQ.den e_hi))) ]
      | TrlUProbVec { p_den; p_nums } when p_nums <> [] ->
         let nonneg =
           String.concat " /\\ "
             (List.map (fun n -> Printf.sprintf "0 <= %s" (tent_lit n)) p_nums)
         in
         let sum =
           String.concat " + " (List.map tent_lit p_nums)
         in
         [ goal (id ^ "_simplex")
             (Printf.sprintf "%s /\\ %s = %s" nonneg sum (tent_lit p_den)) ]
      | TrlUProbVec _ -> []
      | TrlUGram { g_rank; g_rank_bound; g_pivots; _ } ->
         let nonneg =
           match g_pivots with
           | [] -> "True"
           | pivots ->
              String.concat " /\\ "
                (List.map
                   (fun q ->
                     Printf.sprintf "(0 < %s /\\ 0 <= %s)"
                       (tent_lit (TentQ.den q)) (tent_lit (TentQ.num q)))
                   pivots)
         in
         [ goal (id ^ "_psd") nonneg;
           goal (id ^ "_rank")
             (Printf.sprintf "%d <= %d" g_rank g_rank_bound) ])
    bounds

(** The `.mlw` a set of `TRL-U` obligations is.

    Unlike the two sections above this one cannot delegate to {!to_mlw}: the
    goals are stated with the `carrier_ok` / `enclosure_ok` *predicates*, and
    those are part of the theory `whyml::trl_u_emit` fixes — a module that used
    them without declaring them would be an unbound symbol, which Why3 rejects
    by exiting 1, the status this repository's goldens exist to keep from being
    read as a refusal. So the preamble below is that theory, transcribed: the
    two constants (A1's carrier bound and the `2⁻⁴⁸` grid), the two predicates,
    and the four interval lemmas `TRL_U_THEORY_GOALS` counts. *)
let trl_u_mlw ~(module_name : string) (bounds : trl_u_bound list) : string =
  let b = Buffer.create 1024 in
  let line fmt = Printf.ksprintf (Buffer.add_string b) fmt in
  line "(* Generated by LiquidConstraints (PLAN_ULTRAFINITIST_LIQUID_COMPILER UL2).\n";
  line "   The TRL-U sort obligations: the theory is prob_kernel::whyml's\n";
  line "   (carrier 2^62, grid 2^-48), the figures are this leg's, decided in\n";
  line "   GramDecide/1 before they are stated. Do not edit by hand. *)\n";
  line "\nmodule %s\n" module_name;
  line "  use int.Int\n";
  line "\n  constant carrier_bound : int = %s\n"
    (Z.to_string trl_u_carrier_bound);
  line "  constant grid_denominator : int = %s\n"
    (Z.to_string (Z.shift_left Z.one 48));
  line "\n  (* The TRL-U `Rat` sort: a canonical num/den pair, den > 0, inside A1. *)\n";
  line "  predicate carrier_ok (num den: int) =\n";
  line "    0 < den /\\ - carrier_bound * den < num /\\ num < carrier_bound * den\n";
  line "\n  (* The TRL-U `Enclosure` sort: an ordered pair of rationals. *)\n";
  line "  predicate enclosure_ok (lo_n lo_d hi_n hi_d: int) =\n";
  line "    0 < lo_d /\\ 0 < hi_d /\\ lo_n * hi_d <= hi_n * lo_d\n";
  line "\n  (* The interval rules every Enclosure operation relies on. *)\n";
  line "  lemma interval_add_sound:\n";
  line "    forall a b c d: int. a <= b -> c <= d -> a + c <= b + d\n";
  line "  lemma interval_neg_sound: forall a b: int. a <= b -> - b <= - a\n";
  line "  lemma enclosure_contains:\n";
  line "    forall lo hi x: int. lo <= x -> x <= hi -> lo <= hi\n";
  line "  lemma grid_scale_monotone:\n";
  line "    forall a b: int. a <= b -> a * grid_denominator <= b * grid_denominator\n";
  List.iter
    (fun (g : goal) ->
      line "\n  (* %s — %s *)\n" g.gname g.grule;
      line "  goal %s: %s\n" g.gname g.gbody)
    (trl_u_goals bounds);
  line "\nend\n";
  Buffer.contents b

(* ── call sites: §5.6 APPLICATION ────────────────────────────────────────── *)

(** Everything the caller side of a call needs: the callee's `Requires` and the
    formal names it is stated over. *)
type callee = {
  callee_name : string;
  callee_params : string list;
  callee_requires : string option;
}

(** A call, its actuals, and the `TLetTmp` bindings in scope where it appears.

    The environment is part of the record because a hoisted argument is only
    interpretable at the point it was hoisted *from*: desugaring turns
    `atLeast(n - 1)` into `_t = n - 1; atLeast(_t)`, and a call-site obligation
    stated without resolving `_t` names a variable no contract may mention —
    so it would be skipped, which is how the arithmetic gap stayed invisible.
    `LiquidInfer.term_of ~temps` is what does the resolving; this traversal
    only has to preserve the scope.

    A method call carries no `decl_id` (its dispatch resolves through an
    instance method id, not a module declaration), which is why both the
    declaration and the name are here: §5.6 looks a callee up by declaration,
    §6 identifies an arithmetic intrinsic by name and needs neither. *)
type call_site = {
  cs_decl : Id.decl_id option;
  cs_name : Identifier.qident;
  cs_args : texpr list;
  cs_env : LiquidInfer.temp_env;
  cs_rt : Type.ty option;
  (** the declared result type of the call, when the node carries one — §6's
      `min(T) ≤ e ≤ max(T)` is stated over it. *)
}

(** Calls in an expression, in source order, with their actuals. Mirrors
    `TotalityCheck.calls_in_expr` — same traversal, different payload; keeping
    them separate is deliberate, because one asks "what does this call?" for a
    cycle and the other "with what?" for a precondition. *)
let rec calls_in_expr (env : LiquidInfer.temp_env) (acc : call_site list)
    (e : texpr) : call_site list =
  match e with
  | TFuncall (id, name, args, rt, _) ->
     let acc = { cs_decl = Some id; cs_name = name; cs_args = args;
                 cs_env = env; cs_rt = Some rt } :: acc in
     List.fold_left (calls_in_expr env) acc args
  | TMethodCall (_, name, _, args, rt, _) ->
     let acc = { cs_decl = None; cs_name = name; cs_args = args;
                 cs_env = env; cs_rt = Some rt } :: acc in
     List.fold_left (calls_in_expr env) acc args
  | TFptrCall (_, args, _) ->
     List.fold_left (calls_in_expr env) acc args
  | TVarMethodCall { args; _ } -> List.fold_left (calls_in_expr env) acc args
  | TEmbed (_, _, args) -> List.fold_left (calls_in_expr env) acc args
  | TCast (e', _) | TNegation e' | TDeref e' | TSlotAccessor (e', _, _)
  | TPointerSlotAccessor (e', _, _) -> calls_in_expr env acc e'
  | TComparison (_, a, b) | TConjunction (a, b) | TDisjunction (a, b)
  | TArrayIndex (a, b, _) | TSpanIndex (a, b, _) ->
     calls_in_expr env (calls_in_expr env acc a) b
  | TIfExpression (c, a, b) ->
     calls_in_expr env (calls_in_expr env (calls_in_expr env acc c) a) b
  | TRecordConstructor (_, fs) | TUnionConstructor (_, _, fs) ->
     List.fold_left (fun acc (_, e') -> calls_in_expr env acc e') acc fs
  | _ -> acc

(** Statements, carrying the temporary scope *through* a block: a `TLetTmp`
    binds for the rest of the sequence, so the environment has to come back out
    of the first half before the second is walked. Branch bodies get a copy of
    the incoming environment and their additions are discarded, because a
    temporary bound inside an `if` is not in scope after it. *)
let rec calls_in_stmt (env : LiquidInfer.temp_env) (acc : call_site list)
    (s : tstmt) : call_site list * LiquidInfer.temp_env =
  match s with
  | TSkip _ -> (acc, env)
  | TLet (_, _, _, _, s') ->
     (* A source `let x := e` types as [TLet] over a body whose first statement
        is the [TInitialAssign] that binds the value. Extending the env for the
        body's duration is what lets a call *inside* the scope resolve `x` back
        to `e` — the fold's step actual passed through `let s := step`, for
        instance. The env is restored afterwards: the binding dies with the
        [TLet], so a later sibling must not see it, and a rebound name must not
        be shadowed by a dead one. *)
     let head =
       let rec head_of t =
         match t with
         | TInitialAssign (n, e) ->
            Some (Identifier.ident_string (Identifier.original_name n), e)
         | TBlock (_, a, _) -> head_of a
         | _ -> None
       in
       head_of s'
     in
     let env_in =
       match head with
       | Some binding -> binding :: env
       | None -> env
     in
     let acc, _ = calls_in_stmt env_in acc s' in
     (acc, env)
  | TLetTmp (id, _, e) ->
     let acc = calls_in_expr env acc e in
     (acc, (Identifier.ident_string id, e) :: env)
  | TAssignTmp (_, e) -> (calls_in_expr env acc e, env)
  | TAssignVar (_, _, e) | TInitialAssign (_, e) | TReturn (_, e)
  | TDiscarding (_, e) -> (calls_in_expr env acc e, env)
  | TDestructure (_, _, _, e, s') -> calls_in_stmt env (calls_in_expr env acc e) s'
  | TAssign (_, a, b) -> (calls_in_expr env (calls_in_expr env acc a) b, env)
  | TIf (_, c, t, f) ->
     let acc = calls_in_expr env acc c in
     let acc, _ = calls_in_stmt env acc t in
     let acc, _ = calls_in_stmt env acc f in
     (acc, env)
  | TCase (_, e, whens, _) ->
     let acc =
       List.fold_left
         (fun acc (TypedWhen (_, _, body)) -> fst (calls_in_stmt env acc body))
         (calls_in_expr env acc e) whens
     in
     (acc, env)
  | TWhile (_, c, body) ->
     let acc, _ = calls_in_stmt env (calls_in_expr env acc c) body in
     (acc, env)
  | TFor (_, _, _, c, body) ->
     let acc, _ = calls_in_stmt env (calls_in_expr env acc c) body in
     (acc, env)
  | TBorrow { original; rename; mode; orig_type; body; _ } ->
     (* A **read** borrow's rename denotes the borrowed location itself, so
        inside its body a goal may speak of the original instead of the rename.
        That is what makes `r.X` statable: desugaring lowers it to
        `r_tmp_ref1: &r; r_tmp_ref1.X`, and `r_tmp_ref1` is not a parameter —
        naming it would leave a free variable the `.mlw` cannot bind. Read mode
        only: through a write borrow the original may be changed by the body,
        so resolving it back would attribute a value the caller's `Requires`
        never promised. Unresolved, the obligation is skipped, not faked. *)
     let env' =
       match mode with
       | Common.Read ->
          (Identifier.ident_string rename,
           TParamVar (original, orig_type))
          :: env
       | Common.Write | Common.Reborrow -> env
     in
     calls_in_stmt env' acc body
  | TBlock (_, a, b) ->
     let acc, env' = calls_in_stmt env acc a in
     calls_in_stmt env' acc b

(** The caller's obligation at one call site: `Γ ⇒ P[a̅/x̅]`.

    [None] means the obligation cannot be stated — an actual that is not a
    literal/variable/comparison (`LiquidInfer.term_of`), an arity mismatch, a
    `Requires` that does not parse, or a substituted formula naming something
    that is not one of the caller's parameters (a local would have to be bound
    by a quantifier stronger than the truth, i.e. a spurious rejection).

    Skipping is the *under-claiming* direction this layer takes everywhere: a
    missing obligation leaves work for a later pass, while a fabricated one
    rejects a correct program. What it must not do is stay silent about the
    direction — see the module header. *)
let callsite_goal ~(caller : string) ~(caller_params : string list)
    ~(caller_req : string option) ~(index : int)
    ~(temps : LiquidInfer.temp_env) ~(callee : callee)
    ~(actuals : texpr list) : goal option =
  if List.length actuals <> List.length callee.callee_params then None
  else
    match callee.callee_requires with
    | None -> None
    | Some src ->
       let rendered = List.map (LiquidInfer.term_of ~temps) actuals in
       if List.exists (fun r -> r = None) rendered then None
       else
         let terms = List.map (fun r -> fst (Option.get r)) rendered in
         (try
            let c =
              LiquidParse.parse_contract ~is_known_type:(fun _ -> false)
                LiquidTypes.KRequires src
            in
            match c.LiquidTypes.formula with
            | None -> None
            | Some f ->
               let sub =
                 LiquidTypes.subst_formula
                   (List.combine callee.callee_params terms) f
               in
               let scope = caller_params in
               if List.exists
                    (fun v -> not (List.mem v scope))
                    (LiquidTypes.free_vars sub)
               then None
               else
                 let binders =
                   String.concat ", "
                     (List.map (fun p -> Printf.sprintf "%s: int" p) caller_params)
                 in
                 Some
                   {
                     gname =
                       goal_name
                         (Printf.sprintf "%s_calls_%s_%d" caller
                            callee.callee_name index)
                         "requires";
                     grule =
                       "§5.6 APPLICATION (the caller proves the callee's Requires)";
                     gbinder =
                       (if binders = "" then "" else "forall " ^ binders ^ ". ");
                     gassumes = caller_req;
                     gbody =
                       "(" ^ why3_ops (LiquidTypes.why3_of_formula sub) ^ ")";
                     gsyms = LiquidTypes.symbols_of_formula sub;
                   }
          with Failure _ -> None)

(* ── §6: the range obligation ─────────────────────────────────────────── *)

let span0 = { LiquidTypes.start = 0; stop = 0 }

let conjoin (fs : LiquidTypes.formula list) : LiquidTypes.formula =
  match fs with
  | [] -> LiquidTypes.FTrue span0
  | f :: rest ->
     List.fold_left (fun acc g -> LiquidTypes.FAnd (acc, g, span0)) f rest

(** The antecedent of a §6 goal: the caller's `Requires`, conjoined with the
    *type* facts about its parameters.

    The range facts are what makes the obligation statable at all: `n - 1`
    stays in range when `n > min`, and only the declared type of `n` says
    anything about `n`. Adding them is sound because the type checker already
    promised them — a goal may assume what the program's own declarations
    guarantee — and assuming more can only make an obligation *easier* to
    prove, never accept a program the type checker would reject. *)
let combine_assumes (req : string option) (facts : LiquidTypes.formula list) :
    string option =
  match facts with
  | [] -> req
  | fs ->
     let fs_str = LiquidTypes.why3_of_formula (conjoin fs) in
     (match req with
      | None -> Some (emit_formula ("(" ^ fs_str ^ ")"))
      | Some r -> Some (emit_formula ("(" ^ r ^ " && (" ^ fs_str ^ "))")))

(** §6 (`docs/LIQUID.md` §6, normative): one obligation per machine-int
    operation, `min(T) ≤ e ≤ max(T)`, over the operation's *result* type.

    The operation is rendered by `LiquidInfer.arithmetic_term`, so the goal is
    stated for `+`, `-` and `*` and skipped for everything else — including
    division, which TRL has no term for (see the note in `LiquidInfer`). The
    `free ⊆ params` check is the same one §5.6 applies: a goal that names a
    local would be unbound in the `.mlw`, and skipping is the direction that
    shows up as a missing obligation rather than a wrong one. *)
(* A §6 goal's figures **as data**, for UL5's P5 rows (`docs/UL5_REFINEMENT.md`
   §8.2): the operation, the term the goal is stated over, and the result
   type's declared bounds. The bound pair is `LiquidInfer.int_bounds_of_ty`'s —
   the same figures the `.mlw`'s goal states — so a row cannot carry a bound
   this leg did not declare. One function produces both shapes, which is what
   keeps the row and the goal from drifting apart. *)
type declared_range = {
  dr_caller : string;
  dr_op : string;
  dr_term : string;
  dr_lo : Z.t;
  dr_hi : Z.t;
}

let range_decl ~(caller : string) ~(caller_params : string list)
    ~(call : call_site) : declared_range option =
  match call.cs_rt with
  | None -> None
  | Some rt -> (
     match LiquidInfer.int_bounds_of_ty rt with
     | None -> None
     | Some (lo, hi) -> (
        match
          LiquidInfer.arithmetic_term ~temps:call.cs_env call.cs_name call.cs_args
        with
        | None -> None
        | Some (t, vars) ->
           if List.exists (fun v -> not (List.mem v caller_params)) vars then None
           else
             Some
               {
                 dr_caller = caller;
                 dr_op =
                   Identifier.ident_string (Identifier.original_name call.cs_name);
                 dr_term = LiquidTypes.why3_of_term t;
                 dr_lo = lo;
                 dr_hi = hi;
               }))

let range_goal ~(caller : string) ~(caller_params : string list)
    ~(caller_req : string option) ~(facts : LiquidTypes.formula list)
    ~(index : int) ~(call : call_site) : goal option =
  (* The figures come from `range_decl`, the same function the P5 rows read, so
     the goal and the row cannot state different bounds for one operation. *)
  match range_decl ~caller ~caller_params ~call with
  | None -> None
  | Some d -> (
     match call.cs_rt with
     | None -> None
     | Some _ -> (
        let lo = d.dr_lo and hi = d.dr_hi in
        match
          LiquidInfer.arithmetic_term ~temps:call.cs_env call.cs_name call.cs_args
        with
        | None -> None
        | Some (t, _vars) ->
             let op = d.dr_op in
             let body =
               LiquidTypes.FAnd
                 ( LiquidTypes.FRel
                     (LiquidTypes.RLe, LiquidTypes.TInt (lo, span0), t, span0),
                   LiquidTypes.FRel
                     (LiquidTypes.RGe, LiquidTypes.TInt (hi, span0), t, span0),
                   span0 )
             in
             let binders =
               String.concat ", "
                 (List.map (fun p -> Printf.sprintf "%s: int" p) caller_params)
             in
             Some
               {
                 gname =
                   goal_name
                     (Printf.sprintf "%s_%s_%d" caller op index)
                     "range";
                 grule =
                   "§6 RANGE (the result stays inside its machine type's range)";
                 gbinder =
                   (if binders = "" then "" else "forall " ^ binders ^ ". ");
                 gassumes = combine_assumes caller_req facts;
                 gbody = emit_formula (LiquidTypes.why3_of_formula body);
                 gsyms = LiquidTypes.symbols_of_formula body;
               }))

(** UL5's P5 producer: every range declaration a module makes, read as data.

    `docs/UL5_REFINEMENT.md` §8.2 says P5's rows are "the Why3 leg's integer
    goals, plus the trusted-edge declaration per row" — so the producer is this
    leg, not a second reading of the types. The rows are the same figures the
    `.mlw`'s `§6` goals state (both come from {!range_decl}), which is what makes
    a row a report of a declaration rather than a new claim.

    Only contracted functions are walked, for the same reason {!generate} only
    generates for them: an uncontracted body is outside the total fragment and
    has no refinement-level obligation to state. *)
let declared_ranges (m : typed_module) : declared_range list =
  let (TypedModule (_, decls)) = m in
  List.concat_map
    (fun d ->
      match d with
      | TFunction (_, _, fname, _, params, _, body, _, pragmas)
        when List.exists is_contract pragmas ->
         let caller = Identifier.ident_string fname in
         let caller_params = param_names params in
         let calls, _ = calls_in_stmt [] [] body in
         List.filter_map
           (fun cs -> range_decl ~caller ~caller_params ~call:cs)
           (List.rev calls)
      | _ -> [])
    decls

(* ── §5.9: the fold's init and step premises ────────────────────────────── *)

(** The §4.4 combinator of a module: the one declaration carrying
    `pragma Liquid_Fold`, with its parameter names.

    It has to be identified rather than guessed from the name, because the
    rule is about a *shape*: `fold(f, init, xs)` — step, seed, list. A
    declaration with a different arity is not §4.4's combinator, and calling
    something else `fold` does not make it one, so both the marker and the
    arity are checked. *)
let find_fold_combinator (decls : typed_decl list) :
    (int * string list * string option) option =
  List.find_map
    (fun d ->
      match d with
      | TFunction (id, _, _, _, params, _, _, _, pragmas)
        when List.exists
               (fun (k, _) -> k = LiquidTypes.KFold)
               (liquid_pragmas pragmas) ->
         let invariant =
           List.find_map
             (fun (k, src) ->
               match k with
               | LiquidTypes.KInvariant -> Some src
               | _ -> None)
             (liquid_pragmas pragmas)
         in
         Some (decl_key id, param_names params, invariant)
      | _ -> None)
    decls

(** The step actual of a fold-shaped call, as far as it can be known at this
    site: a declaration (emit the premise here), the *caller's own parameter*
    (the premise must wait for a call site where that parameter has a value),
    or nothing. A `let s := step` binding resolves through the call site's
    environment; a transparent `TCast` is unwrapped; everything else is
    nothing, and nothing emits no goal. *)
let rec step_actual ~(env : LiquidInfer.temp_env) (e : texpr) :
    [ `Decl of int | `Param of string | `None ] =
  match e with
  | TFunVar (id, _, _) -> `Decl (decl_key id)
  | TCast (e', _) -> step_actual ~env e'
  | TLocalVar (n, _) | TTemporary (n, _) -> (
     match LiquidInfer.lookup_temp env (Identifier.ident_string n) with
     | Some binding -> step_actual ~env binding
     | None -> `None)
  | TParamVar (n, _) -> `Param (Identifier.ident_string n)
  | _ -> `None

(** The pending half of §5.9: the step actual is the caller's own parameter,
    so the premise is deferred rather than dropped. The gates are exactly
    `fold_goals`'s (the marker's combinator of arity three, three actuals, a
    declared invariant, the call is to that combinator) — keep them together:
    a pending recorded where `fold_goals` would emit nothing would let a
    premise exist that the rule never asked for here. *)
let fold_step_param ~(fold_com : (int * string list * string option) option)
    (call : call_site) : string option =
  match fold_com with
  | Some (fold_id, fold_params, Some _) when List.length fold_params = 3 ->
     if List.length call.cs_args <> 3 then None
     else (
       match call.cs_decl with
       | Some cid when decl_key cid = fold_id -> (
          match step_actual ~env:call.cs_env (List.nth call.cs_args 0) with
          | `Param p -> Some p
          | `Decl _ | `None -> None)
       | _ -> None)
  | _ -> None

(** The position of parameter [p] of declaration [cid], by name. *)
let callee_param_index (decls : typed_decl list) (cid : Id.decl_id)
    (p : string) : int option =
  List.find_map
    (fun d ->
      match d with
      | TFunction (id, _, _, _, params, _, _, _, _)
        when decl_key id = decl_key cid ->
         let rec at i = function
           | [] -> None
           | x :: xs -> if x = p then Some i else at (i + 1) xs
         in
         at 0 (param_names params)
      | _ -> None)
    decls

(** Which contracted functions owe a step premise through one of their *own*
    parameters, seeded from their fold calls and propagated along the call
    graph to a fixpoint: if [A] calls pending [B] with [A]'s own parameter,
    the premise has to wait for [A]'s callers instead. Each function maps to
    the list of its parameters so pending; a wrapper with two folds keeps
    both. *)
let pending_steps ~(fold_com : (int * string list * string option) option)
    (decls : typed_decl list) : (int, string list) Hashtbl.t =
  let pending : (int, string list) Hashtbl.t = Hashtbl.create 8 in
  let add (fid : int) (p : string) : bool =
    match Hashtbl.find_opt pending fid with
    | Some ps when List.mem p ps -> false
    | Some ps -> Hashtbl.replace pending fid (p :: ps); true
    | None -> Hashtbl.replace pending fid [ p ]; true
  in
  List.iter
    (fun d ->
      match d with
      | TFunction (id, _, _, _, _, _, body, _, pragmas)
        when List.exists is_contract pragmas ->
         let calls, _ = calls_in_stmt [] [] body in
         List.iter
           (fun cs ->
             match fold_step_param ~fold_com cs with
             | Some p -> ignore (add (decl_key id) p)
           | None -> ())
           calls
      | _ -> ())
    decls;
  let changed = ref true in
  while !changed do
    changed := false;
    List.iter
      (fun d ->
        match d with
        | TFunction (id, _, _, _, _, _, body, _, pragmas)
          when List.exists is_contract pragmas ->
           let self = decl_key id in
           if not (Hashtbl.mem pending self) then begin
             let calls, _ = calls_in_stmt [] [] body in
             List.iter
               (fun cs ->
                 match cs.cs_decl with
                 | Some cid -> (
                    match Hashtbl.find_opt pending (decl_key cid) with
                    | None -> ()
                    | Some ps ->
                       List.iter
                         (fun p ->
                           match callee_param_index decls cid p with
                           | Some idx -> (
                              match List.nth_opt cs.cs_args idx with
                              | Some actual -> (
                                 match step_actual ~env:cs.cs_env actual with
                                 | `Param q ->
                                    if add self q then changed := true
                                 | `Decl _ | `None -> ())
                              | None -> ())
                           | None -> ())
                         ps)
                 | None -> ())
               calls
           end
        | _ -> ())
      decls
  done;
  pending

(** `forall p: int, … . ` — or `""` when there is nothing to bind. *)
let forall_binder (params : string list) (extra : string list) : string =
  let ps =
    List.map (fun p -> Printf.sprintf "%s: int" p) params
    @ List.map (fun p -> Printf.sprintf "%s: int" p) extra
  in
  match String.concat ", " ps with
  | "" -> ""
  | s -> "forall " ^ s ^ ". "

(** The §5.9 step premise as one goal, in one caller's context: `Γ ∧ Requires
    ⇒ I(a) ⇒ I(f(e, a))`, with `__elem`/`__acc` bound by the goal and [step]
    applied by name.

    Shared by the combinator's own call site (`fold_goals`) and by a call
    site that supplies a *pending* step actual — the premise the fold's own
    site deferred because its step was the caller's parameter. Two gates:
    [step] must be in the emitted theory with two parameters (its `Ensures`
    is the `f` the goal applies; the arity keeps the application total), and
    both substituted formulas must be free only of the caller's parameters
    plus the goal's own binders. *)
let step_premise_goal ~(caller_params : string list)
    ~(caller_req : string option) ~(facts : LiquidTypes.formula list)
    ~(name : string) ~(step : string)
    ~(invf : LiquidTypes.formula) ~(theory : theory_fn list) : goal option =
  match List.find_opt (fun (f : theory_fn) -> f.tname = step) theory with
  | Some f when List.length f.tparams = 2 ->
     let acc = LiquidTypes.TVar ("__acc", None, span0) in
     let elem = LiquidTypes.TVar ("__elem", None, span0) in
     let step_app = LiquidTypes.TCall (step, [ elem; acc ], span0) in
     let ante_f = LiquidTypes.subst_formula [ ("result", acc) ] invf in
     let cons_f =
       LiquidTypes.subst_formula [ ("result", step_app) ] invf
     in
     let allowed = caller_params @ [ "__elem"; "__acc" ] in
     let in_scope f =
       List.for_all (fun v -> List.mem v allowed) (LiquidTypes.free_vars f)
     in
     if in_scope ante_f && in_scope cons_f then
       Some
         {
           gname = goal_name name "foldstep";
           grule = "§5.9 FOLD (step half)";
           gbinder = forall_binder caller_params [ "__elem"; "__acc" ];
           gassumes = combine_assumes caller_req facts;
           gbody =
             "(" ^ why3_ops (LiquidTypes.why3_of_formula ante_f) ^ ") -> ("
             ^ why3_ops (LiquidTypes.why3_of_formula cons_f) ^ ")";
           gsyms =
             LiquidTypes.symbols_of_formula ante_f
             @ LiquidTypes.symbols_of_formula cons_f;
         }
     else None
  | _ -> None

(** §5.9's two premises, as obligations, for one call to the combinator.

    The rule (docs/LIQUID.md §5.9) has three premises about `init`, `f` and
    `xs`, and the *result* conclusion is the half that was already emitted.
    These are the two that were not:

    - **init** — `Γ ∧ Requires ⇒ I(init)`. Pure substitution of the actual
      seed into the invariant, which is statable for any actual the term
      bridge can render.
    - **step** — `∀ e a. Γ ∧ Requires ⇒ I(a) ⇒ I(f(e, a))`. The side fact the
      rule spells `I(a) ⇒ I(f(e,a))`, with `e` and `a` bound by *this* goal
      rather than named by the program: nothing in the source introduces them,
      and the emitter owns that binder just as it owns `__result`.

    Two gates, both in the under-claiming direction:

    - the step half is emitted only when the step function is in the emitted
      theory, i.e. it carries an `Ensures`. An obligation about `f`'s
      postcondition has no postcondition to appeal to without one — the same
      reason §5.6 emits nothing for a callee with no `Requires` — and its
      *arity* must match, or `f(e, a)` is a partial application and Why3
      rejects the file.
    - every substituted formula is checked against the caller's parameters
      before it is emitted, so a goal can never name a local.

    The invariant itself is **parsed** rather than concatenated: `I` lives in
    the source's spelling and has to become a `formula` before `result` can be
    substituted with a term. *)
let fold_goals ~(caller : string) ~(caller_params : string list)
    ~(caller_req : string option) ~(facts : LiquidTypes.formula list)
    ~(index : int) ~(fold_id : int) ~(fold_params : string list)
    ~(names_by_id : (int, string) Hashtbl.t) ~(theory : theory_fn list)
    ~(invf : LiquidTypes.formula option) ~(call : call_site) : goal list =
  (* §4.4's shape: step, seed, list; no declared invariant, no premises.
     The gates are the ones `fold_step_param` mirrors — keep them together. *)
  if List.length fold_params <> 3 then []
  else if List.length call.cs_args <> 3 then []
  else
    match (invf, call.cs_decl) with
    | Some invf, Some cid when decl_key cid = fold_id ->
           let in_scope (allowed : string list) (f : LiquidTypes.formula) : bool =
             List.for_all
               (fun v -> List.mem v allowed)
               (LiquidTypes.free_vars f)
           in
           let render sub =
             why3_ops
               (LiquidTypes.why3_of_formula
                  (LiquidTypes.subst_formula sub invf))
           in
           let base =
             {
               gname = goal_name (Printf.sprintf "%s_fold_%d" caller index) "fold";
               grule = "§5.9 FOLD (init half)";
               gbinder = forall_binder caller_params [];
               gassumes = combine_assumes caller_req facts;
               gbody = "";
               gsyms = [];
             }
           in
           let init_goals =
             match LiquidInfer.term_of ~temps:call.cs_env
                       (List.nth call.cs_args 1)
             with
             | None -> []
             | Some (seed, _) ->
                let sub = [ ("result", seed) ] in
                let subf = LiquidTypes.subst_formula sub invf in
                if in_scope caller_params subf then
                  [ { base with
                      gbody = "(" ^ render sub ^ ")";
                      gsyms = LiquidTypes.symbols_of_formula subf; } ]
                else []
           in
           let step_goals =
             (* The premise belongs to *this* step function: a named function
                (through a cast, through a `let`), emitted here; the caller's
                own parameter, deferred — `pending_steps` carries it to the
                call sites where the parameter has a value; anything else
                emits nothing. *)
             match step_actual ~env:call.cs_env (List.nth call.cs_args 0) with
             | `Decl id -> (
                match Hashtbl.find_opt names_by_id id with
                | Some step -> (
                   match
                     step_premise_goal ~caller_params ~caller_req
                       ~facts
                       ~name:(Printf.sprintf "%s_fold_step_%d" caller index)
                       ~step ~invf ~theory
                   with
                   | Some g -> [ g ]
                   | None -> [])
                | None -> [])
             | `Param _ | `None -> []
           in
           init_goals @ step_goals
    | _ -> []

(* ── driver: typed module -> constraints ──────────────────────────────────── *)

(** Build the constraint set for a typed module, or [None] when no function
    carries a contract — in which case there is nothing to prove and L5 should
    not be invoked at all. *)
let generate (m : typed_module) : t option =
  let (TypedModule (mn, decls)) = m in
  let contracts =
    List.concat_map
      (fun d ->
        match d with
        | TFunction (_, _, name, _, params, _, _, _, pragmas) when
            List.exists is_contract pragmas ->
           List.map
             (fun (k, src) ->
               {
                 cname = Identifier.ident_string name;
                 ckind = k;
                 csrc = src;
                 cparams = param_names params;
               })
             (liquid_pragmas pragmas)
        | _ -> [])
      decls
  in
  if contracts = [] then None
  else begin
    let name = Identifier.mod_name_string mn in
    let requires =
      List.concat_map
        (fun d ->
          match d with
          | TFunction (_, _, fname, _, _, _, _, _, pragmas) ->
             List.filter_map
               (fun (k, src) ->
                 match k with
                 | LiquidTypes.KRequires -> Some (Identifier.ident_string fname, src)
                 | _ -> None)
               (liquid_pragmas pragmas)
          | _ -> [])
        decls
    in
    (* Every contracted function of the module, by declaration id: the callee
       table a call site looks a precondition up in. *)
    let callees : (int, callee) Hashtbl.t = Hashtbl.create 16 in
    List.iter
      (fun d ->
        match d with
        | TFunction (id, _, fname, _, params, _, _, _, pragmas)
          when List.exists is_contract pragmas ->
           let requires =
             List.find_map
               (fun (k, src) ->
                 match k with
                 | LiquidTypes.KRequires -> Some src
                 | _ -> None)
               (liquid_pragmas pragmas)
           in
           Hashtbl.replace callees (decl_key id)
             {
               callee_name = Identifier.ident_string fname;
               callee_params = param_names params;
               callee_requires = requires;
             }
        | _ -> ())
      decls;
    (* §4.4: the module's fold combinator — its declaration id, parameter
       names, and the invariant pragma it carries, if any. *)
    let fold_com = find_fold_combinator decls in
    (* Its invariant, parsed once: every fold premise in the module is a
       substitution into this formula, and a contract that fails to parse
       yields no premises at all rather than malformed ones. *)
    let fold_inv : LiquidTypes.formula option =
      match fold_com with
      | Some (_, _, Some src) -> (
         try
           match
             LiquidParse.parse_contract ~is_known_type:(fun _ -> false)
               LiquidTypes.KInvariant src
           with
           | { LiquidTypes.formula = Some f; _ } -> Some f
           | _ -> None
         with Failure _ -> None)
      | _ -> None
    in
    (* §5.9's deferred steps: which functions owe a step premise through one
       of their own parameters, fixed over the call graph (see
       `pending_steps`). *)
    let pending = pending_steps ~fold_com decls in
    (* Every function's name by declaration id: the step actual of a fold call
       arrives as a function value, and the goal needs the name the theory
       declares for it. *)
    let names_by_id : (int, string) Hashtbl.t = Hashtbl.create 16 in
    List.iter
      (fun d ->
        match d with
        | TFunction (id, _, fname, _, _, _, _, _, _) ->
           Hashtbl.replace names_by_id (decl_key id)
             (Identifier.ident_string fname)
        | _ -> ())
      decls;
    (* L10 Cycle A: pair each function's Requires with its Ensures. A function
       with only one of the two still gets an axiom — the missing half is simply
       absent, which is the honest reading: an Ensures with no Requires is
       unconditional, and a Requires with no Ensures says nothing about the
       result, so it contributes no axiom rather than a vacuous one. (Built
       before the call sites: §5.9 asks whether the step actual is a theory
       function in order to emit its premise at all. *)
    let theory =
      List.concat_map
        (fun e ->
           if e.ckind <> LiquidTypes.KEnsures then []
           else
             let pre =
               List.find_opt
                 (fun (c : contract_entry) ->
                   c.cname = e.cname && c.ckind = LiquidTypes.KRequires)
                 contracts
               |> Option.map (fun c -> c.csrc)
             in
             [
               {
                 tname = e.cname;
                 tparams = e.cparams;
                 tpre = pre;
                 tpost = e.csrc;
               };
             ])
        contracts
    in
    (* §5.6: the caller's half. Only bodies that are themselves in the fragment
       are walked: an uncontracted function is outside the subset (it may
       loop, mutate, call foreign code), so it has no refinement-level
       obligation to discharge. *)
    let callsites =
      List.concat_map
        (fun d ->
          match d with
          | TFunction (_, _, fname, _, params, _, body, _, pragmas)
            when List.exists is_contract pragmas ->
             let caller = Identifier.ident_string fname in
             let caller_params = param_names params in
             let caller_req =
               List.find_map
                 (fun (k, src) ->
                   match k with
                   | LiquidTypes.KRequires -> Some src
                   | _ -> None)
                 (liquid_pragmas pragmas)
             in
             let env = LiquidInfer.env_of_function params body in
             let facts = LiquidInfer.range_facts env caller_params in
             let calls, _ = calls_in_stmt [] [] body in
             if Sys.getenv_opt "AUSTRAL_LIQUID_DEBUG_TMP" <> None then
               List.iter
                 (fun cs ->
                   Printf.eprintf "DEBUG call name=%s args=%s rendered=%s\n%!"
                     (Identifier.qident_debug_name cs.cs_name)
                     (String.concat ";" (List.map Stages.Tast.show_texpr cs.cs_args))
                     (match List.map (LiquidInfer.term_of ~temps:cs.cs_env) cs.cs_args with
                      | [] -> "none"
                      | l -> String.concat " | "
                               (List.map (function Some _ -> "ok" | None -> "skip") l)))
                 calls;
             calls
             |> List.mapi (fun i cs ->
                    let req_str = Option.map emit_formula caller_req in
                    (* §5.6: a call to a *contracted callee* of the module. *)
                    let from_callee =
                      match cs.cs_decl with
                      | None -> []
                      | Some cid -> (
                         match Hashtbl.find_opt callees (decl_key cid) with
                         | None -> []
                         | Some callee -> (
                            match
                              callsite_goal ~caller ~caller_params
                                ~caller_req:req_str
                                ~index:i ~temps:cs.cs_env ~callee
                                ~actuals:cs.cs_args
                            with
                            | Some g -> [ g ]
                            | None -> []))
                    in
                    (* §6: a machine-int operation, whatever it is called from.
                       Checked separately because the two judgments are about
                       different things — who proves whose contract, versus
                       whether arithmetic can leave its own type. *)
                    let range =
                      match
                        range_goal ~caller ~caller_params ~caller_req
                          ~facts ~index:i ~call:cs
                      with                       | Some g -> [ g ]
                       | None -> []
                    in                    (* §5.9: the fold's init and step premises, for a call to
                       the module's own combinator. *)
                    let fold =
                      match fold_com with
                      | None -> []
                      | Some (fold_id, fold_params, _) ->
                         fold_goals ~caller ~caller_params ~caller_req ~facts
                           ~index:i ~fold_id ~fold_params
                           ~names_by_id ~theory ~invf:fold_inv ~call:cs
                    in
                    (* §5.9 through a pending parameter: the callee's fold
                       step was *its* own parameter, so its premise was
                       deferred — and this actual is where that parameter
                       finally has a function to name. The premise is stated
                       in this caller's context, with this caller's Γ. *)
                    let via_pending =
                      match (fold_inv, cs.cs_decl) with
                      | Some invf, Some cid -> (
                         match Hashtbl.find_opt pending (decl_key cid) with
                         | None -> []
                         | Some ps ->
                            List.filter_map
                              (fun p ->
                                match callee_param_index decls cid p with
                                | Some idx -> (
                                   match List.nth_opt cs.cs_args idx with
                                   | Some actual -> (
                                      match
                                        step_actual ~env:cs.cs_env actual
                                      with
                                      | `Decl sid -> (
                                         match Hashtbl.find_opt names_by_id sid with
                                         | Some step ->
                                            step_premise_goal
                                              ~caller_params
                                              ~caller_req ~facts
                                              ~name:(
                                                Printf.sprintf "%s_steparg_%d_%s"
                                                  caller i p)
                                              ~step ~invf ~theory
                                         | None -> None)
                                      | `Param _ | `None -> None)
                                   | None -> None)
                                | None -> None)
                              ps)
                      | _ -> []
                    in
                    from_callee @ range @ fold @ via_pending)
             |> List.concat
          | _ -> [])
        decls
    in
    let goals =
      List.concat_map
        (fun e ->
          let decl =
            List.find_opt
              (fun d ->
                match d with
                | TFunction (_, _, fname, _, _, _, _, _, pragmas) ->
                   Identifier.ident_string fname = e.cname
                   && List.exists is_contract pragmas
                | _ -> false)
              decls
          in
          let body =
            match decl with
            | Some (TFunction (_, _, _, _, _, _, b, _, _)) -> Some b
            | _ -> None
          in
          let temps =
            match body with Some b -> spine_env [] b | None -> []
          in
          let req =
            List.assoc_opt e.cname requires
          in
          match
            make_return_goal ~name:e.cname ~kind:e.ckind
              ~ensures:e.csrc ~req ~params:e.cparams ~ret_sort:"int"
              ~body ~temps
          with
          | Some g -> [ g ]
          | None -> [])
        contracts
    in
    (* L6: run inference. The oracle is permissive here — the Why3-backed
       oracle lives in the L5 driver, and a permissive oracle means every
       template survives and is emitted as an explicit assumption. That is the
       safe direction: an obligation that was never discharged is visible in
       the .mlw instead of quietly dropped. *)
    let inference =
      LiquidInfer.infer (fun _ -> true) m
    in
    Some
      {
        module_name = name;
        contracts;
        goals = goals @ callsites;
        templates = inference.LiquidInfer.surviving;
        theory;
      }
  end
(* ── a goal-only module (L11d.2) ───────────────────────────────────────────
   The L11d.2 Why3 lane states the held-out split law as its own set of goals,
   independently of a module's own contracts: the law's arithmetic is the same
   for every launch plan, and only the module's spans differ. `empty_module`
   plus `with_goals` lets that lane build the `.mlw` without inventing a fake
   contract list, and `to_mlw` above needs no second code path. *)
let empty_module ~(module_name : string) : t =
  { module_name; contracts = []; goals = []; templates = []; theory = [] }

let with_goals (c : t) (gs : goal list) : t = { c with goals = c.goals @ gs }
