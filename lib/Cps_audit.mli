(* PLAN_lfi.md L2.1 — the CPS admission gate's public surface. *)

type report = {
  calls : int;
  callees : string list;
  address_taken : string list;
  refused : (string * string) list;
}

type policy = {
  allow : string list option;
  forbidden : string list;
}

(** Deny-list mode with the build's forbidden table. *)
val default_policy : unit -> policy

(** [`policy_from_env ()`] reads `AVM_LFI_ALLOW` (allowlist mode) and
    `AVM_LFI_DENY` (additional forbidden names), both colon-separated. *)
val policy_from_env : unit -> policy

(** [check ?policy ?module_name funcs] walks every function body and applies
    [Cps_gate.gate] to the set of calls and taken function addresses. Returns
    a report on admission, or the `LFI-2001`/`LFI-2002` diagnostics. *)
val check :
  ?policy:policy ->
  ?module_name:string ->
  CpsGen.function_def list ->
  (report, string) result

(** [enforce] is the compiler seam: same decision, but raises [Failure] with
    the diagnostics so a caller cannot ignore a refusal. *)
val enforce :
  ?policy:policy ->
  ?module_name:string -> CpsGen.function_def list -> unit

(** One-line human summary, for the artifact-writing log lines. *)
val summary : report -> string
