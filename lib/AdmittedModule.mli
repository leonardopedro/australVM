(* AdmittedModule.mli — extended.md EX7b.

   The type-stated seal between a module's verification gates and CPS
   lowering. `Compiler_cps.compile_module_cps` requires a value of this
   abstract type, so a caller that did not run `Admission.admit` cannot emit
   CPS. The record constructor is hidden: `mint` is the only producer, and in
   production it is called only by `Admission.admit` after
   `CertifiedRewrite.check`, `Compiler_plugin.run_on_typed` (LiquidWhy3),
   totality/ultrafinitist checks, and `HardwareBoundsGate.gate` +
   `LratBvCheck` have all succeeded. *)

type t

(** The seal. `Admission.admit` in `lib/Admission.ml` is the production
    caller; unit tests that exercise the lowering itself mint an explicit
    token so the lowering stays testable without running the hardware gate. *)
val mint : name:string -> pragmas:Common.pragma list -> t

val name : t -> string
val pragmas : t -> Common.pragma list
