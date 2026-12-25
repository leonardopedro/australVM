(* Admission.ml — extended.md EX7b.

   The single production gate pipeline that mints `AdmittedModule.t`.
   `Compiler_cps.compile_module_cps` requires the token, so a caller that
   skips this function cannot emit CPS: there is no public constructor for
   the token besides `AdmittedModule.mint`, and this module is its only
   non-test caller.

   The gates that need the typed/monomorphic module run here (and in
   `prepare_module`, which the compiler calls first):
   - `CertifiedRewrite.check` (rule admission),
   - `HardwareBoundsGate.gate` + `LratBvCheck` (UL4b certificate),
   - `Compiler_plugin.run_on_typed` (LiquidWhy3, totality, ultrafinitist
     gate) and the linearity check, both already run in `prepare_module`. *)

let admit ~(name: string) ~(pragmas: Common.pragma list)
    ~(mono: Stages.Mtast.mono_module) : AdmittedModule.t =
  (* E7.1 / EX4: a declared rewrite is admitted only when the registry holds
     the rule and a proof edge, before the hardware gate spends time. *)
  CertifiedRewrite.check pragmas;
  match HardwareBoundsGate.gate ~pragmas mono with
  | None ->
    let reason =
      match CamlCompiler_rust_bridge.last_jit_error () with
      | Some message -> message
      | None -> "the Rust bridge is unavailable"
    in
    Error.austral_raise Error.GenericError [
      ErrorText.Text "The hardware build gate did not answer, so this module has no \
                      UL4b certificate: ";
      ErrorText.Text reason;
      ErrorText.Break;
      ErrorText.Text "No module was emitted. A build is admitted only with a \
                      certificate; a tree without the bridge cannot produce one." ]
  | Some verdict when verdict.HardwareBoundsGate.v_admitted ->
    (* EX2b: a contract-free module still gets a hardware-gate ledger; a
       contracted module already wrote its Liquid ledger and this is a no-op. *)
    let profile_fields = function
      | None -> None
      | Some (p: HardwareBoundsGate.profile_evidence) ->
          Some (p.pe_name, p.pe_sha256, p.pe_provenance)
    in
    LiquidWhy3.write_hardware_ledger
      ?machine_profile:(profile_fields verdict.HardwareBoundsGate.v_machine_profile)
      ?host_profile:(profile_fields verdict.HardwareBoundsGate.v_host_profile)
      ~verdict_class:(HardwareBoundsGate.verdict_class pragmas)
      ~module_name:verdict.HardwareBoundsGate.v_module
      ~goals:verdict.HardwareBoundsGate.v_goals
      ~lane:verdict.HardwareBoundsGate.v_lane
      ~sha256:verdict.HardwareBoundsGate.v_sha256 ();
    if verdict.HardwareBoundsGate.v_goals > 0 then begin
      let certificate =
        match verdict.HardwareBoundsGate.v_sha256 with
        | Some sha -> Printf.sprintf "sha256 %s" sha
        | None -> "no certificate (the module places nothing)"
      in
      let artifacts =
        match verdict.HardwareBoundsGate.v_lrat with
        | Some path -> Printf.sprintf ", LRAT %s" path
        | None -> ""
      in
      let rechecked =
        match verdict.HardwareBoundsGate.v_lrat_checked with
        | Some checked -> ", " ^ LratBvCheck.describe checked
        | None -> ""
      in
      Printf.eprintf "HW GATE: %s admitted in the %s lane (%d goal(s), %s%s%s)\n%!"
        verdict.HardwareBoundsGate.v_module
        verdict.HardwareBoundsGate.v_lane
        verdict.HardwareBoundsGate.v_goals certificate artifacts rechecked
    end;
    AdmittedModule.mint ~name ~pragmas
  | Some verdict ->
    Error.austral_raise Error.GenericError [
      ErrorText.Text "The hardware build gate refused this module, so no source and \
                      no certificate exist for it: ";
      ErrorText.Text (HardwareBoundsGate.describe verdict);
      ErrorText.Break;
      ErrorText.Text "The declared SKU does not meet the bound this lowering \
                      claims; nothing is emitted and nothing is certified." ]
