(* EnvInventory.ml — extended.md EX7a.

   One audited inventory of every environment variable that can change what
   the compiler lowers, caches, or verifies. `../blood` tracks the same list
   because an env variable that silently changes a verdict makes a cache hit
   or a summary incomparable between two shells. The test in
   `test/env_drift/EnvDriftTest.ml` scans `lib/` for env reads and refuses any
   name that is not listed here, so a new knob cannot be added silently.

   The same module owns the length-framed key encoding used by
   `LiquidWhy3.declaration_cache_key` (`schema=liquid.decl-cache/3`): two
   distinct field splits must never hash alike because of a separator, and
   `Some ""` must never read as `None`. *)

type area =
  | Compile
  | Liquid
  | Hardware
  | Lfi
  | Tool

type entry = {
  env_name : string;
  env_area : area;
  env_effect : string;
}

let all : entry list =
  [
    { env_name = "AUSTRAL_BUILD_ID"; env_area = Tool;
      env_effect = "build identifier recorded by the CLI" };
    { env_name = "AUSTRAL_CACHE_DIR"; env_area = Tool;
      env_effect = "external incremental cache root (absolute, outside the checkout)" };
    { env_name = "AUSTRAL_CACHE_MAX_AGE_DAYS"; env_area = Tool;
      env_effect = "maximum age of incremental cache entries before pruning" };
    { env_name = "AUSTRAL_CACHE_ROOT"; env_area = Tool;
      env_effect = "root directory for the incremental compilation cache" };
    { env_name = "AUSTRAL_CACHE_VERIFY"; env_area = Tool;
      env_effect = "cache verification posture (`full` or `dirty`)" };
    { env_name = "AUSTRAL_COMPILER_ARENA"; env_area = Hardware;
      env_effect = "host compiler arena ceiling for the hardware gate" };
    { env_name = "AUSTRAL_CPS_BUNDLE_MANIFEST"; env_area = Compile;
      env_effect = "per-module CPS bundle manifest path (umbrella loader)" };
    { env_name = "AUSTRAL_GPU_CHECKER"; env_area = Tool;
      env_effect = "explicit `avm-gpu` checker path" };
    { env_name = "AUSTRAL_HW_CERT_DIR"; env_area = Hardware;
      env_effect = "where the DIMACS/LRAT certificate pair is written" };
    { env_name = "AUSTRAL_HW_HOST"; env_area = Hardware;
      env_effect = "host profile JSON (path or inline text)" };
    { env_name = "AUSTRAL_HW_LANE"; env_area = Hardware;
      env_effect = "fallback lowering lane for an unannotated module" };
    { env_name = "AUSTRAL_HW_MACHINE"; env_area = Hardware;
      env_effect = "machine profile JSON (path or inline text)" };
    { env_name = "AUSTRAL_LIQUID_CACHE"; env_area = Liquid;
      env_effect = "opaque per-obligation proof cache directory" };
    { env_name = "AUSTRAL_LIQUID_DEBUG_TMP"; env_area = Liquid;
      env_effect = "debug dump directory for liquid artifacts" };
    { env_name = "AUSTRAL_LIQUID_DESCENT_EVIDENCE"; env_area = Liquid;
      env_effect = "descent evidence output path" };
    { env_name = "AUSTRAL_LIQUID_DUMP"; env_area = Liquid;
      env_effect = "directory where emitted `.mlw` and ledger are written" };
    { env_name = "AUSTRAL_LIQUID_EVIDENCE"; env_area = Liquid;
      env_effect = "liquid evidence output path" };
    { env_name = "AUSTRAL_LIQUID_FAMILY_EVIDENCE"; env_area = Liquid;
      env_effect = "family evidence output path" };
    { env_name = "AUSTRAL_LIQUID_REQUIRED"; env_area = Liquid;
      env_effect = "make an absent prover a hard refusal instead of a skip" };
    { env_name = "AUSTRAL_LIQUID_SIDECAR"; env_area = Liquid;
      env_effect = "module directory where `liquid.ok` is written" };
    { env_name = "AUSTRAL_LIQUID_SPLIT_DUMP"; env_area = Liquid;
      env_effect = "split pilot dump path" };
    { env_name = "AUSTRAL_LIQUID_SPLIT_VERIFY"; env_area = Liquid;
      env_effect = "split pilot refusal toggle" };
    { env_name = "AUSTRAL_LIQUID_TRUSTED_EDGES"; env_area = Liquid;
      env_effect = "trusted-edge ledger path hashed into the cache key" };
    { env_name = "AUSTRAL_LIQUID_VERIFY"; env_area = Liquid;
      env_effect = "enable liquid verification for the run" };
    { env_name = "AUSTRAL_MLIR_OPT"; env_area = Tool;
      env_effect = "explicit `mlir-opt` path for the MLIR bundle target" };
    { env_name = "AUSTRAL_NO_TEST_CACHE"; env_area = Tool;
      env_effect = "disable the pure test-verdict cache" };
    { env_name = "AUSTRAL_REFINEMENT_ROWS"; env_area = Liquid;
      env_effect = "refinement rows output path" };
    { env_name = "AUSTRAL_STACK_MAX"; env_area = Hardware;
      env_effect = "host stack ceiling checked by the hardware gate" };
    { env_name = "AUSTRAL_STD_STORE"; env_area = Tool;
      env_effect = "prelude snapshot cache directory (`0` disables)" };
    { env_name = "AUSTRAL_STEP_MAX"; env_area = Hardware;
      env_effect = "host step ceiling checked by the hardware gate" };
    { env_name = "AUSTRAL_UK_GRANTS"; env_area = Tool;
      env_effect = "comma-separated kernel grant list for the WhyML plugin" };
    { env_name = "AUSTRALVM_CERTIFIED_REWRITES"; env_area = Liquid;
      env_effect = "override for the certified-rewrite rule file" };
    { env_name = "AUSTRALVM_TRUSTED_EDGES"; env_area = Liquid;
      env_effect = "override for the proof-edge ledger" };
    { env_name = "AVM_LFI_ALLOW"; env_area = Lfi;
      env_effect = "LFI symbol allowlist" };
    { env_name = "AVM_LFI_DENY"; env_area = Lfi;
      env_effect = "LFI symbol denylist" };
    { env_name = "AVM_LFI_BTI"; env_area = Lfi;
      env_effect = "enable AArch64 branch-target identification guards" };
    { env_name = "AVM_LFI_PINNED_REG"; env_area = Lfi;
      env_effect = "reserve the AArch64 sandbox base register" };
    { env_name = "AVM_TARGET_TRIPLE"; env_area = Hardware;
      env_effect = "explicit target triple for per-module object keys" };
    { env_name = "AVM_LFI_SANDBOX"; env_area = Lfi;
      env_effect = "use checked sandbox memory lowerings" };
    { env_name = "CPS_DEBUG"; env_area = Compile;
      env_effect = "print the lowered CPS to stderr" };
    { env_name = "CPS_JIT_ADVISORY"; env_area = Compile;
      env_effect = "advisory mode for a missing CPS JIT bridge" };
    { env_name = "EGISON_CERTIFIED_REWRITES"; env_area = Liquid;
      env_effect = "script-side certified-rewrite toggle" };
    { env_name = "HOME"; env_area = Tool;
      env_effect = "fallback lookup location for `~/.why3.conf`" };
    { env_name = "PATH"; env_area = Tool;
      env_effect = "lookup path for `why3`, `logos`, and other tools" };
    { env_name = "UNFER_DELTANET"; env_area = Compile;
      env_effect = "enable the DeltaNet compiler plugin" };
    { env_name = "UNFER_LOGOS"; env_area = Compile;
      env_effect = "enable the formalize/WhyML compiler plugin" };
    { env_name = "UNFER_LOGOS_BIN"; env_area = Tool;
      env_effect = "explicit `logos` binary path" };
    { env_name = "WHY3_CLI"; env_area = Liquid;
      env_effect = "explicit `why3` binary path" };
    { env_name = "WHY3_CONFIG"; env_area = Liquid;
      env_effect = "explicit Why3 configuration file" };
    { env_name = "XDG_CONFIG_HOME"; env_area = Tool;
      env_effect = "base directory for `why3/why3.conf`" };
  ]

let names : string list = List.map (fun e -> e.env_name) all

let known (name : string) : bool = List.mem name names

(* ── length-framed, variant-tagged key fields (EX7a) ─────────────────────── *)

(** A length-prefixed field: `len:label len:payload`. A separator character
    can never make `("ab", "c")` encode like `("a", "bc")`. *)
let frame (label : string) (payload : string) : string =
  Printf.sprintf "%d:%s%d:%s"
    (String.length label) label
    (String.length payload) payload

(** Variant-tagged option field. `None` and `Some ""` differ because each
    variant carries its own tag; no `"absent"` sentinel can collide with a
    real file's digest. *)
let frame_option (label : string) (value : string option) : string =
  match value with
  | Some payload -> frame label ("some:" ^ frame "value" payload)
  | None -> frame label "none"

(** SHA-256 (hex) over an ordered list of `(label, payload)` fields, each one
    length-framed. This is the single encoding `LiquidWhy3` keys with. *)
let digest_fields (fields : (string * string) list) : string =
  let b = Buffer.create 256 in
  List.iter (fun (label, payload) ->
      Buffer.add_string b (frame label payload))
    fields;
  Digestif.SHA256.(to_hex (digest_string (Buffer.contents b)))
