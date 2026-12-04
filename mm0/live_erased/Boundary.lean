/-
  mm0/live_erased/Boundary.lean — the L14.4 prototype for the live/erased
  boundary that `scripts/live-erased-check` decides.

  WHY THIS FILE EXISTS. L14.2/L14.3 gave the profile an executable decision
  procedure (`scripts/live-erased-check`, 36 cases and 8 controls). A decision
  procedure is not a soundness argument: the script says what one implementation
  computes, and nothing about the rule it claims to implement. L14.4 asks for a
  mechanized argument, and this file is where it starts: the *usage* half of the
  model, stated over an intrinsic De Bruijn term language and checked by
  Lean's kernel, with the two named refusals (a copied closure and a live use of
  an erased binder) as theorems rather than test rows, together with the typed
  core's progress and preservation.

  WHAT IS MECHANIZED HERE.
    * `uses`       — the live-occurrence count of the binder at index `k`.
                     Dead positions (a `tapp` argument) contribute nothing,
                     which is the model's "types are erased" rule stated once.
    * `accepts`    — the checker: `dead` binders may not be used live, `live`
                     binders at most once, `many` (copyable data) without bound.
                     A negative family's field `R -> Empty` is the `live` case.
    * `erase`      — dropping dead arguments, and
      `erase_preserves_live_uses` / `erase_preserves_acceptance` prove the
      erasure step does not change the live discipline. That is the erasure
      correspondence for this core, not for the compiler's CPS output.
    * `curry_refused` and `curry_copies_the_field` — `app(r) = match r { Fold f
      => f(Fold f) }`, the guide's Curry-paradox definition, is refused and the
      refusal is exactly the two occurrences of `f`. `capture_refused` is the
      same count through an inner binder. `id_at_own_type_accepted` is L14.3's
      self-instantiating identity, accepted.

    * `namespace Typed` — the operational half: `Ty`/`Tm`, a typing judgment
      `Has`, `Value`, call-by-value `Step`, the `ren`/`substAt` pair and the
      substitution lemma, then `progress` and `preservation`. Terms are De
      Bruijn indexed, so substitution is capture-free by construction and the
      two theorems need no side condition on the term substituted.

  WHAT IS NOT MECHANIZED, AND IS NOT CLAIMED. The two cores are not composed:
  no theorem says a term `accepts` accepts is typable, or that a typable term
  is accepted, because `Has` deliberately carries no quantity. No termination
  or call-graph argument; no consistency statement beyond these refusal
  theorems; no statement about the compiler, CPS, Cranelift or the host. Those
  are the next L14.4 increments and are listed as trusted imports in
  `docs/LIVE_ERASED.md`. The script's parser and foreign models stay outside
  this file.

  Run: `lean mm0/live_erased/Boundary.lean` (the gate
  `scripts/check-live-erased-lean` runs it and audits `#print axioms`). No
  Mathlib, no dependencies.
-/

namespace LiveErased

/-- The three quantities the model uses: an erased (`-`) binder, a live affine
binder, and copyable first-order data (`+`). -/
inductive Q where
  | dead
  | live
  | many
  deriving DecidableEq, Repr

/-- Terms of the core: variables by De Bruijn index, a type constant, lambda,
application, type application (whose argument is dead), the negative family's
constructor field, and its elimination (which binds the field). -/
inductive Tm where
  | var : Nat → Tm
  | ty : Tm
  | lam : Q → Tm → Tm
  | app : Tm → Tm → Tm
  | tapp : Tm → Tm → Tm
  | fold : Tm → Tm
  | rmatch : Tm → Tm → Tm
  deriving DecidableEq, Repr

/-- Live occurrences of the binder at index `k`. A `tapp` argument is a dead
position, so its occurrences are not counted; nothing else is dead in this core. -/
def uses : Tm → Nat → Nat
  | .var i, k => if i = k then 1 else 0
  | .ty, _ => 0
  | .lam _ b, k => uses b (k + 1)
  | .app f a, k => uses f k + uses a k
  | .tapp f _, k => uses f k
  | .fold f, k => uses f k
  | .rmatch r b, k => uses r k + uses b (k + 1)

/-- One binder's measured usage against its declared quantity. -/
def within (q : Q) (n : Nat) : Bool :=
  match q with
  | .dead => n = 0
  | .live => n ≤ 1
  | .many => true

/-- The checker for the core. A negative family's field is the `live` case of
`rmatch`; `fold` is its constructor. -/
def accepts : Tm → Bool
  | .var _ => true
  | .ty => true
  | .lam q b => accepts b && within q (uses b 0)
  | .app f a => accepts f && accepts a
  | .tapp f a => accepts f && accepts a
  | .fold f => accepts f
  | .rmatch r b => accepts r && accepts b && within .live (uses b 0)

/-- Runtime erasure: drop every dead argument. This is the whole erasure rule
of the core, and the two theorems below are the correspondence it owes. -/
def erase : Tm → Tm
  | .var i => .var i
  | .ty => .ty
  | .lam q b => .lam q (erase b)
  | .app f a => .app (erase f) (erase a)
  | .tapp f _ => erase f
  | .fold f => .fold (erase f)
  | .rmatch r b => .rmatch (erase r) (erase b)

/-- Erasure does not change the live occurrence count. -/
theorem erase_preserves_live_uses (e : Tm) (k : Nat) :
    uses (erase e) k = uses e k := by
  induction e generalizing k with
  | var i => rfl
  | ty => rfl
  | lam q b ih => simp [erase, uses, ih]
  | app f a ihf iha => simp [erase, uses, ihf, iha]
  | tapp f a ihf _ => simp [erase, uses, ihf]
  | fold f ih => simp [erase, uses, ih]
  | rmatch r b ihr ihb => simp [erase, uses, ihr, ihb]

/-- An accepted term erases to an accepted term. The `tapp` case is the one that
uses the dead argument's own acceptance, and it is why dropping it is sound. -/
theorem erase_preserves_acceptance (e : Tm) (h : accepts e = true) :
    accepts (erase e) = true := by
  induction e with
  | var i => simp [erase, accepts]
  | ty => simp [erase, accepts]
  | lam q b ih =>
      simp only [accepts, erase] at h ⊢
      rw [Bool.and_eq_true] at h ⊢
      exact ⟨ih h.1, by rw [erase_preserves_live_uses]; exact h.2⟩
  | app f a ihf iha =>
      simp only [accepts, erase] at h ⊢
      rw [Bool.and_eq_true] at h ⊢
      exact ⟨ihf h.1, iha h.2⟩
  | tapp f a ihf iha =>
      simp only [accepts, erase] at h ⊢
      rw [Bool.and_eq_true] at h
      exact ihf h.1
  | fold f ih =>
      simp only [accepts, erase] at h ⊢
      exact ih h
  | rmatch r b ihr ihb =>
      simp only [accepts, erase] at h ⊢
      rw [Bool.and_eq_true, Bool.and_eq_true] at h ⊢
      exact ⟨⟨ihr h.1.1, ihb h.1.2⟩,
        by rw [erase_preserves_live_uses]; exact h.2⟩

/-- The polymorphic identity's body: `x` used once. -/
def idBody : Tm := .lam .live (.var 0)

/-- `@-A: Type -> @_: A -> A`, the type of `id` itself, as a term. -/
def idType : Tm := .lam .dead (.lam .live (.var 0))

/-- L14.3's self-instantiating identity: `id` applied at the type of `id`. -/
def idAtOwnType : Tm := .tapp idType idType

/-- The body of `app(r) = match r { Fold f => f(Fold f) }`. -/
def curryBody : Tm := .rmatch (.var 0) (.app (.var 0) (.fold (.var 0)))

/-- Curry's paradox definition for the negative family. -/
def curry : Tm := .lam .live curryBody

/-- A closure that captures an outer live binder twice, through a dead one. -/
def capture : Tm := .lam .live (.lam .dead (.app (.var 1) (.var 1)))

theorem id_accepted : accepts idBody = true := by decide

theorem id_at_own_type_accepted : accepts idAtOwnType = true := by decide

/-- The refusal is the count, not a side condition: `f` is used twice. -/
theorem curry_copies_the_field :
    uses (.app (.var 0) (.fold (.var 0))) 0 = 2 := by decide

theorem curry_refused : accepts curry = false := by decide

theorem capture_refused : accepts capture = false := by decide

/-- A dead argument is not a live use (the one rule `uses` states). -/
theorem dead_argument_is_uncounted :
    uses (.tapp (.var 0) (.fold (.var 0))) 0 = 1 := by decide

/-- Copyable data is not affine: `+` may be read many times. -/
theorem many_binder_may_copy :
    accepts (.lam .many (.app (.var 0) (.var 0))) = true := by decide

/-- An erased binder may not be used in a live position at all. -/
theorem erased_binder_may_not_be_used_live :
    accepts (.lam .dead (.var 0)) = false := by decide

/-- Acceptance is preserved by erasure, at the terms above. -/
theorem erased_id_at_own_type :
    accepts (erase idAtOwnType) = true :=
  erase_preserves_acceptance idAtOwnType id_at_own_type_accepted

/-! ## The typed core (L14.4 step 2)

The usage core above decides *quantity* over an untyped term language, so it
cannot say that a well-typed program either steps or is a value. This second
core is the operational half: types, a typing judgment, a call-by-value step
relation, and `progress` / `preservation` with the substitution lemma they both
need. The quantity discipline is deliberately not part of `Has` here — joining
the two halves (a judgment carrying both `Has` and `accepts`) is the next
increment, not a claim this file makes. Types are first-order data, functions
with their parameter's quantity, and the erased proof type.

Terms are De Bruijn indexed because substitution and weakening are what the
two theorems need; `ren`/`lift` are the renaming pair, and `substAt` inserts a
term under `d` binders with `ren` doing the shifting, so capture is impossible
by construction rather than by a side condition. -/
namespace Typed

/-- Types of the typed core. `fn q A B` is a closure (an affine value); its
parameter is bound with quantity `q`. -/
inductive Ty where
  | data
  | fn : Q → Ty → Ty → Ty
  | proof
  deriving DecidableEq, Repr

/-- Terms of the typed core. `triv` is the single proof value; the proof type
has no elimination in this core. -/
inductive Tm where
  | lit : Tm
  | var : Nat → Tm
  | lam : Q → Tm → Tm
  | app : Tm → Tm → Tm
  | triv : Tm
  deriving DecidableEq, Repr

abbrev Ctx := List Ty

/-- The type of De Bruijn index `n`: index 0 is the innermost binder. -/
def Ctx.get : Ctx → Nat → Option Ty
  | [], _ => none
  | A :: _, 0 => some A
  | _ :: Γ, n + 1 => Ctx.get Γ n

/-- The typing judgment. It says nothing about quantities: `lam` accepts any
`q`, and the usage core is what refuses a dead binder used live. -/
inductive Has : Ctx → Tm → Ty → Prop where
  | lit : Has Γ .lit .data
  | var : Γ.get n = some A → Has Γ (.var n) A
  | lam : Has (A :: Γ) b B → Has Γ (.lam q b) (.fn q A B)
  | app : Has Γ f (.fn q A B) → Has Γ a A → Has Γ (.app f a) B
  | triv : Has Γ .triv .proof

inductive Value : Tm → Prop where
  | lit : Value .lit
  | lam : Value (.lam q b)
  | triv : Value .triv

/-- `lift ρ` is the renaming used under a binder: index 0 is the binder itself
and stays put, everything else moves by `ρ`. -/
def lift (ρ : Nat → Nat) : Nat → Nat
  | 0 => 0
  | n + 1 => ρ n + 1

/-- Rename every free variable. Under a binder the renaming is `lift ρ`, which
is what keeps the binder's own variable at index 0. -/
def ren (ρ : Nat → Nat) : Tm → Tm
  | .lit => .lit
  | .var n => .var (ρ n)
  | .lam q b => .lam q (ren (lift ρ) b)
  | .app f a => .app (ren ρ f) (ren ρ a)
  | .triv => .triv

/-! ### The two context lemmas the substitution proof uses -/

/-- A prefix lookup: inside the prefix, `get` is the prefix's own. -/
theorem get_append_left {Δ Γ : Ctx} {n : Nat} (h : n < Δ.length) :
    (Δ ++ Γ).get n = Δ.get n := by
  induction Δ generalizing n with
  | nil => exact absurd h (Nat.not_lt_zero n)
  | cons A Δ ih =>
      cases n with
      | zero => rfl
      | succ n =>
          have h' : n < Δ.length := by
            simp [List.length_cons] at h
            omega
          simpa [Ctx.get] using ih h'

/-- A suffix lookup: past the prefix, `get` is the suffix's. -/
theorem get_append_right (Δ Γ : Ctx) (n : Nat) :
    (Δ ++ Γ).get (Δ.length + n) = Γ.get n := by
  induction Δ generalizing n with
  | nil => simp
  | cons A Δ ih =>
      have hlen : (A :: Δ).length + n = (Δ.length + n) + 1 := by
        simp [List.length_cons]
        omega
      rw [hlen]
      simpa [Ctx.get] using ih n

/-- The typing judgment's inversions, so a proof can name the pieces. -/
theorem has_app_inv {Γ : Ctx} {f a : Tm} {A : Ty} (h : Has Γ (.app f a) A) :
    ∃ (A' : Ty) (q : Q), Has Γ f (.fn q A' A) ∧ Has Γ a A' := by
  cases h with
  | app hf ha => exact ⟨_, _, hf, ha⟩

theorem has_lam_inv {Γ : Ctx} {q : Q} {b : Tm} {A : Ty}
    (h : Has Γ (.lam q b) A) :
    ∃ (A' B : Ty), A = .fn q A' B ∧ Has (A' :: Γ) b B := by
  cases h with
  | lam hb => exact ⟨_, _, rfl, hb⟩

/-- Renaming preserves typing: the hypothesis relates the two contexts
pointwise along `ρ`. -/
theorem ren_has (t : Tm) :
    ∀ {Γ : Ctx} {A : Ty} {ρ : Nat → Nat} {Δ : Ctx}, Has Γ t A →
      (∀ {n B}, Γ.get n = some B → Δ.get (ρ n) = some B) →
      Has Δ (ren ρ t) A := by
  induction t with
  | lit =>
      intro Γ A ρ Δ h _
      cases h with
      | lit => exact .lit
  | triv =>
      intro Γ A ρ Δ h _
      cases h with
      | triv => exact .triv
  | var n =>
      intro Γ A ρ Δ h hρ
      cases h with
      | var hget => exact .var (hρ hget)
  | app f a ihf iha =>
      intro Γ A ρ Δ h hρ
      obtain ⟨A', q, hf, ha⟩ := has_app_inv h
      exact .app (ihf hf hρ) (iha ha hρ)
  | lam q b ih =>
      intro Γ A ρ Δ h hρ
      obtain ⟨A', B, rfl, hb⟩ := has_lam_inv h
      apply Has.lam
      refine ih hb ?_
      intro n B' hg
      cases n with
      | zero =>
          show Ctx.get (A' :: Δ) (lift ρ 0) = some B'
          rw [show lift ρ 0 = 0 from rfl]
          exact hg
      | succ n =>
          have h' : Γ.get n = some B' := by simpa [Ctx.get] using hg
          simpa [Ctx.get, lift] using hρ h'

/-- Weakening by `Γ₁` prefix: adding binders *inside* shifts every free
variable by the prefix's length. -/
theorem has_append_shift {Γ₁ Γ₂ : Ctx} {t : Tm} {A : Ty} (h : Has Γ₂ t A) :
    Has (Γ₁ ++ Γ₂) (ren (fun n => n + Γ₁.length) t) A :=
  ren_has t h (by
    intro n B hget
    rw [Nat.add_comm n Γ₁.length]
    exact (get_append_right Γ₁ Γ₂ n).trans hget)

/-- Substitute `v` for the variable `d` binders in, decrementing the free
variables above it and shifting `v` past the `d` binders it lands under. -/
def substAt (d : Nat) (v : Tm) : Tm → Tm
  | .lit => .lit
  | .var n =>
      if n < d then .var n
      else if n = d then ren (fun m => m + d) v
      else .var (n - 1)
  | .lam q b => .lam q (substAt (d + 1) v b)
  | .app f a => .app (substAt d v f) (substAt d v a)
  | .triv => .triv

/-- `subst v b` replaces the outermost variable of `b` with `v`. -/
def subst (v b : Tm) : Tm := substAt 0 v b

/-- The substitution lemma: replacing a binder keeps the term typed at the
context with that binder removed. This is the lemma both theorems need, and
its statement is where the two context prefixes come from. -/
theorem subst_has {Γ₁ Γ₂ : Ctx} {b : Tm} {B : Ty} {v : Tm} {A : Ty}
    (hb : Has (Γ₁ ++ A :: Γ₂) b B) (hv : Has Γ₂ v A) :
    Has (Γ₁ ++ Γ₂) (substAt Γ₁.length v b) B := by
  induction b generalizing Γ₁ Γ₂ B A hv with
  | lit =>
      cases hb
      exact .lit
  | triv =>
      cases hb
      exact .triv
  | var n =>
      cases hb with
      | var hget =>
          simp only [substAt]
          by_cases hlt : n < Γ₁.length
          · have hg : Ctx.get (Γ₁ ++ Γ₂) n = some B := by
              have hle : n < (Γ₁ ++ A :: Γ₂).length := by
                rw [List.length_append]
                omega
              calc Ctx.get (Γ₁ ++ Γ₂) n = Ctx.get Γ₁ n :=
                    get_append_left hlt
                _ = Ctx.get (Γ₁ ++ A :: Γ₂) n :=
                    (get_append_left (Δ := Γ₁) (Γ := A :: Γ₂) hlt).symm
                _ = some B := hget
            rw [if_pos hlt]
            exact .var hg
          · by_cases heq : n = Γ₁.length
            · have hgn : Ctx.get (Γ₁ ++ A :: Γ₂) Γ₁.length = some A :=
                get_append_right Γ₁ (A :: Γ₂) 0
              have hB : B = A := by
                rw [heq, hgn] at hget
                exact (Option.some.inj hget).symm
              subst B
              rw [if_neg hlt, if_pos heq]
              exact has_append_shift hv
            · have hgt : Γ₁.length < n := by omega
              have hsplit : Ctx.get (A :: Γ₂) (n - Γ₁.length) =
                  Ctx.get Γ₂ (n - Γ₁.length - 1) := by
                cases hk : n - Γ₁.length with
                | zero => omega
                | succ k => simp [Ctx.get]
              have hk : Ctx.get Γ₂ (n - Γ₁.length - 1) = some B := by
                have hsum : Γ₁.length + (n - Γ₁.length) = n := by omega
                have h1 := get_append_right Γ₁ (A :: Γ₂) (n - Γ₁.length)
                rw [hsum] at h1
                rw [h1] at hget
                rw [hsplit] at hget
                exact hget
              have hg : Ctx.get (Γ₁ ++ Γ₂) (n - 1) =
                  Ctx.get Γ₂ (n - Γ₁.length - 1) := by
                have hle : Γ₁.length ≤ n - 1 := by omega
                have hsum : Γ₁.length + (n - 1 - Γ₁.length) = n - 1 := by
                  omega
                have h1 := get_append_right Γ₁ Γ₂ (n - 1 - Γ₁.length)
                rw [hsum] at h1
                rw [h1]
                congr 1
                omega
              rw [if_neg hlt, if_neg heq]
              exact .var (hg.trans hk)
  | lam q body ih =>
      obtain ⟨A', B', rfl, hbody⟩ := has_lam_inv hb
      apply Has.lam
      exact ih (Γ₁ := A' :: Γ₁) hbody hv
  | app f a ihf iha =>
      cases hb with
      | app hf ha => exact .app (ihf hf hv) (iha ha hv)

/-- Call-by-value, left to right. -/
inductive Step : Tm → Tm → Prop where
  | beta {q : Q} {b v : Tm} : Value v → Step (.app (.lam q b) v) (subst v b)
  | app_f {f f' a : Tm} : Step f f' → Step (.app f a) (.app f' a)
  | app_a {f a a' : Tm} : Value f → Step a a' → Step (.app f a) (.app f a')

/-- A value of function type is a lambda: the other two value forms are typed
at `data` and `proof`, so typing rules them out. -/
theorem value_of_fn_type {t : Tm} {q : Q} {A B : Ty}
    (hv : Value t) (ht : Has [] t (.fn q A B)) : ∃ b, t = .lam q b := by
  cases hv with
  | lit => nomatch ht
  | triv => nomatch ht
  | lam =>
      cases ht with
      | lam _ => exact ⟨_, rfl⟩

/-- Progress: a closed, well-typed term is a value or it steps. -/
theorem progress {t : Tm} :
    ∀ {A : Ty}, Has [] t A → Value t ∨ ∃ t', Step t t' := by
  induction t with
  | lit => intro A _; exact Or.inl .lit
  | triv => intro A _; exact Or.inl .triv
  | lam => intro A _; exact Or.inl .lam
  | var n =>
      intro A h
      cases h with
      | var hget => simp [Ctx.get] at hget
  | app f a ihf iha =>
      intro A h
      cases h with
      | app hf ha =>
          rcases ihf hf with hv | ⟨f', hstep⟩
          · rcases iha ha with hva | ⟨a', hstep_a⟩
            · obtain ⟨b, rfl⟩ := value_of_fn_type hv hf
              exact Or.inr ⟨_, .beta hva⟩
            · exact Or.inr ⟨_, .app_a hv hstep_a⟩
          · exact Or.inr ⟨_, .app_f hstep⟩

/-- Preservation: a step keeps the type. -/
theorem preservation {Γ : Ctx} {A : Ty} {t t' : Tm}
    (h : Has Γ t A) (hs : Step t t') : Has Γ t' A := by
  induction hs generalizing A with
  | beta hv =>
      cases h with
      | app hf ha =>
          cases hf with
          | lam hb => exact subst_has (Γ₁ := []) (Γ₂ := Γ) hb ha
  | app_f hs ih =>
      cases h with
      | app hf ha => exact .app (ih hf) ha
  | app_a hv hs ih =>
      cases h with
      | app hf ha => exact .app hf (ih ha)

/-! ### The core at work, on the identity -/

/-- `λx. x` with a live parameter. -/
def idTm : Tm := .lam .live (.var 0)

/-- `U32 → U32`. -/
def idTy : Ty := .fn .live .data .data

theorem id_has : Has [] idTm idTy := .lam (.var rfl)

theorem id_applied_has : Has [] (.app idTm .lit) .data := .app id_has .lit

/-- The applied identity steps, by the theorem a checker would use. -/
theorem id_progress :
    Value (.app idTm .lit) ∨ ∃ t', Step (.app idTm .lit) t' :=
  progress id_applied_has

/-- The same step preserves the type. -/
theorem id_preservation : Has [] .lit .data :=
  preservation id_applied_has (.beta .lit)

end Typed

end LiveErased

/-!
  The kernel audit the gate reads. Every theorem must depend on nothing, or only
  on Lean's three standard axioms; a `sorry` shows up here as `sorryAx`.
-/
#print axioms LiveErased.erase_preserves_live_uses
#print axioms LiveErased.erase_preserves_acceptance
#print axioms LiveErased.id_accepted
#print axioms LiveErased.id_at_own_type_accepted
#print axioms LiveErased.curry_copies_the_field
#print axioms LiveErased.curry_refused
#print axioms LiveErased.capture_refused
#print axioms LiveErased.dead_argument_is_uncounted
#print axioms LiveErased.many_binder_may_copy
#print axioms LiveErased.erased_binder_may_not_be_used_live
#print axioms LiveErased.erased_id_at_own_type
#print axioms LiveErased.Typed.get_append_left
#print axioms LiveErased.Typed.get_append_right
#print axioms LiveErased.Typed.ren_has
#print axioms LiveErased.Typed.has_append_shift
#print axioms LiveErased.Typed.subst_has
#print axioms LiveErased.Typed.value_of_fn_type
#print axioms LiveErased.Typed.progress
#print axioms LiveErased.Typed.preservation
#print axioms LiveErased.Typed.id_has
#print axioms LiveErased.Typed.id_applied_has
#print axioms LiveErased.Typed.id_progress
#print axioms LiveErased.Typed.id_preservation
