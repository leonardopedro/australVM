(*
   Part of the Austral project, under the Apache License v2.0 with LLVM Exceptions.
   See LICENSE file for details.

   SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception

   UL2: the OCaml leg of `decideGram` — the `O(m³)` LDLᵀ decision of
   `G ⪰ 0 ∧ rank(G) ≤ R` over `ℚ` that `USMK`'s A3 names
   (`../unfer/prob_kernel/src/usmk.rs`'s `decide_gram`, the `GramWitness` it
   returns, and the Lean statement in
   `../timepiece/BookProof/Ultrafinitism/ChapterGramPolyDecision.lean`).

   Why this exists at all: the compiler's `TRL-U` obligation for a `GramCert[m, R]`
   is discharged in two different places, and before this the OCaml side could
   only *state* the certificate it was handed — `Gram` goals in
   [LiquidConstraints] were a transcription of a pivot list from another
   process. A certificate the local checker cannot re-derive is an assertion,
   not a check. With this module the pass decides the matrix itself and then
   states the pivots it derived, so the goal it emits is one it has already
   satisfied exactly.

   ## Why this is not an extraction

   The plan (`PLAN_ULTRAFINITIST_LIQUID_COMPILER.md` UL2) says "extract
   `decideGram` via `unfer_ocaml.drv`". That mechanism fits `LiquidMeasure` and
   `Cps_gate`, and it does not fit this kernel, for a reason that is not
   stylistic: `lib/why3_plugin/unfer_ocaml.drv` maps Why3 `int` to a **native
   OCaml `int`** (63 bits). `decide_gram`'s internals are products of three
   carrier entries — `l[i][j] * l[k][j] * pivots[j]` — and the Rust leg only
   stays sound because every operation there is `checked_*` and refuses to leave
   `(-2⁶², 2⁶²)`. Extracted into native `int` those products wrap silently at
   `2⁶²`, and a wrapped intermediate is a *wrong decision*, not an error. The
   exact carrier this file uses is Zarith's `Z` (already a dependency of
   `austral_liquid`), so arithmetic cannot wrap and the carrier refusal can be
   stated explicitly — see {!carrier_check}, which reproduces the Rust leg's
   `CarrierOverflow` so the two still refuse the same inputs.

   ## Parity

   The algorithm is the Rust one, step for step, including the two errors that
   are decisions rather than failures: a zero pivot must have the rest of its
   column vanish (`NotPsd`), and a negative pivot is `NotPsd` at once. Titles of
   the exceptions are the Rust `UsmkError` `Display` strings, so a divergence
   between the legs is a text diff, not two different words for one refusal.
   `prob_kernel/examples/trl_u_goals.rs` emits the pivots its own `decide_gram`
   derives as a Why3 goal (`d3_gram_psd` in `lib/liquid/golden/trl-u-goals.txt`),
   and `test/LiquidVCTest.ml` holds this module's pivots to that golden.
*)

(** A rational `num/den` with `den > 0`. Deliberately a pair rather than a
    named type: the interface stays convertible to and from
    [LiquidConstraints.TentQ.t] without either module owning the other. *)
type rat = Z.t * Z.t

(** A symmetric rational matrix, rows outermost. *)
type matrix = rat array array

(** What a decision returns: `pivots` are the diagonal of the `D` factor in
    `G = L·D·Lᵀ`, the rank is the number of positive pivots, and `dim` is the
    order. `usmk::GramWitness` is this record. *)
type witness = { dim : int; rank : int; pivots : rat list }

(** A refusal. The payload is the Rust leg's message text; the exception carries
    it so a caller reads one spelling whatever it does with it. *)
exception Gram_domain of string

(** `usmk::CARRIER_BOUND`, `2⁶²`: every numerator and denominator is strictly
    inside `(-2⁶², 2⁶²)`. This is A1's carrier, and it is a *hypothesis* of the
    decision rather than a convenience: `decideGram` is proved over the bounded
    carrier, so a matrix outside it is not the theorem's input. *)
let carrier_bound = Z.shift_left Z.one 62

let error fmt = Printf.ksprintf (fun s -> raise (Gram_domain s)) fmt

(* ── exact rationals on `Z` ──────────────────────────────────────────────── *)

(** canonical `n/d` with `d > 0`, reduced. *)
let make n d =
  if Z.equal d Z.zero then error "rational denominator is zero";
  let sign = if Z.sign d < 0 then Z.minus_one else Z.one in
  let n = Z.mul n sign and d = Z.mul d sign in
  let g = Z.gcd n d in
  let g = if Z.equal g Z.zero then Z.one else g in
  (Z.div n g, Z.div d g)

let num (n, _) = n
let den (_, d) = d
let zero = (Z.zero, Z.one)
let one = (Z.one, Z.one)
let is_zero (n, _) = Z.equal n Z.zero
let is_negative (n, _) = Z.sign n < 0
let is_positive (n, _) = Z.sign n > 0
let neg (n, d) = (Z.neg n, d)
let add (an, ad) (bn, bd) = make (Z.add (Z.mul an bd) (Z.mul bn ad)) (Z.mul ad bd)
let sub a b = add a (neg b)
let mul (an, ad) (bn, bd) = make (Z.mul an bn) (Z.mul ad bd)
let div a (bn, bd) =
  if Z.equal bn Z.zero then error "division by a zero rational";
  mul a (bd, bn)

let equal (an, ad) (bn, bd) = Z.equal (Z.mul an bd) (Z.mul bn ad)
let compare (an, ad) (bn, bd) = Z.compare (Z.mul an bd) (Z.mul bn ad)
let to_string (n, d) = if Z.equal d Z.one then Z.to_string n else Z.to_string n ^ "/" ^ Z.to_string d

(** `usmk::Rat`'s carrier check: `|num| < 2⁶²` and `den < 2⁶²`. Rust checks it
    at every construction; here it is applied to every entry the decision reads
    and every pivot it produces, so a matrix the Rust leg would refuse with
    `CarrierOverflow` is refused here with the same message instead of being
    decided exactly in `Z`. *)
let carrier_check (what : string) ((n, d) : rat) : rat =
  if Z.equal d Z.zero then error "rational denominator is zero";
  if Z.sign d < 0 then
    error "%s: rational denominator %s is negative" what (Z.to_string d);
  let too_big v = Z.compare (Z.abs v) carrier_bound >= 0 in
  if too_big n || too_big d then
    error
      "rational numerator or denominator exceeds the U-SMK carrier (-2^62, \
       2^62): %s/%s (%s)"
      (Z.to_string n) (Z.to_string d) what;
  (n, d)

(* ── the decision ────────────────────────────────────────────────────────── *)

(** `decideGram G R` — positive semidefiniteness and rank, exactly, without a
    square root and without a real-closed-field procedure.

    The three shape checks come first, in the Rust order, because each names a
    different mistake: `EmptyMatrix`, `NotSquare` (with the offending row),
    `NotSymmetric` (with the pair). Then LDLᵀ: a zero pivot is admissible — a
    semidefinite matrix legitimately has them — but only if the rest of that
    column vanishes; otherwise the matrix is not PSD and the error says at which
    index. The rank is the number of *positive* pivots, and a rank above
    `rank_bound` is `RankExceeded`, not a truncation. *)
let decide ?(rank_bound = max_int) (g : matrix) : witness =
  let dim = Array.length g in
  if dim = 0 then error "Gram matrix is empty";
  Array.iteri
    (fun row entries ->
      if Array.length entries <> dim then
        error "Gram matrix is not square: %d rows, row %d has %d entries" dim
          row (Array.length entries))
    g;
  Array.iteri
    (fun i row -> Array.iteri (fun j _ -> if j < i && not (equal row.(j) g.(j).(i)) then error "Gram matrix is not symmetric at (%d, %d)" i j) row)
    g;
  (* A fresh copy so a caller's matrix is never aliased into the factor. *)
  let a = Array.map (fun row -> Array.map (fun e -> carrier_check "entry" e) row) g in
  let l = Array.make_matrix dim dim zero in
  (* Pivots are indexed as they are produced — `pivot.(k)` is the `D` entry for
     row `k` — so the inner loop reads them by position rather than by the
     length of a list it is still building. *)
  let pivot = Array.make dim zero in
  let produced = ref 0 in
  for i = 0 to dim - 1 do
    for k = 0 to i - 1 do
      let s = ref a.(i).(k) in
      for j = 0 to k - 1 do
        if not (is_zero pivot.(j)) then
          s := sub !s (mul (mul l.(i).(j) l.(k).(j)) pivot.(j))
      done;
      if is_zero pivot.(k) then begin
        if not (is_zero !s) then
          error "Gram matrix is not positive semidefinite: negative pivot at \
                 index %d" i;
        l.(i).(k) <- zero
      end
      else l.(i).(k) <- div !s pivot.(k)
    done;
    let d = ref a.(i).(i) in
    for k = 0 to i - 1 do
      if not (is_zero pivot.(k)) then
        d := sub !d (mul (mul l.(i).(k) l.(i).(k)) pivot.(k))
    done;
    if is_negative !d then
      error "Gram matrix is not positive semidefinite: negative pivot at index \
             %d" i;
    pivot.(i) <- carrier_check (Printf.sprintf "pivot %d" i) !d;
    incr produced
  done;
  let pivots = List.init !produced (fun i -> pivot.(i)) in
  let rank = List.length (List.filter is_positive pivots) in
  if rank > rank_bound then
    error "Gram matrix rank %d exceeds the declared bound R = %d" rank rank_bound;
  { dim; rank; pivots }

(** Re-run the decision and compare against a witness. The Rust leg's
    `GramWitness::recheck`: a witness produced by {!decide} always passes, one
    edited in transit does not. Returns the refusal rather than raising, because
    the caller is a checker deciding what to report, not a builder. *)
let recheck (g : matrix) (w : witness) : (unit, string) result =
  match decide ~rank_bound:w.rank g with
  | again ->
     if again.dim = w.dim && again.rank = w.rank
        && List.length again.pivots = List.length w.pivots
        && List.for_all2 equal again.pivots w.pivots
     then Ok ()
     else Error "Gram witness does not re-check against the matrix it claims"
  | exception Gram_domain msg -> Error msg

(** `VᵀV` of a matrix whose *rows* are the vectors — `usmk::gram_matrix`, the
    Gram matrix a whitened Krylov basis induces. *)
let gram_matrix (v : matrix) : matrix =
  let cols = if Array.length v = 0 then 0 else Array.length v.(0) in
  Array.iter
    (fun entries ->
      if Array.length entries <> cols then
        error "Gram matrix is not square: %d rows, row 0 has %d entries"
          (Array.length v) (Array.length entries))
    v;
  Array.init cols (fun i ->
      Array.init cols (fun j ->
          Array.fold_left
            (fun acc row -> add acc (mul row.(i) row.(j)))
            zero v))

(** The largest `|(VᵀV − I)_{ij}|`: the isometry defect
    `uSirk_isometry_decideGram` bounds, and the figure a caller reports when a
    basis that claims to be orthonormal is not. *)
let isometry_defect (v : matrix) : rat =
  let g = gram_matrix v in
  let defect = ref zero in
  Array.iteri
    (fun i row ->
      Array.iteri
        (fun j entry ->
          let target = if i = j then one else zero in
          let d = sub entry target in
          let d = if is_negative d then neg d else d in
          if compare d !defect > 0 then defect := d)
        row)
    g;
  !defect
