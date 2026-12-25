(*
   Part of the Austral project, under the Apache License v2.0 with LLVM Exceptions.
   See LICENSE file for details.

   SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception

   PLAN_liquid_types.md L5: the Why3 driver. `docs/LIQUID.md` §2.3 specifies a
   subprocess `why3 prove -P alt-ergo` — no Why3 library linkage in any Apache
   binary, the LGPL discipline of WHYML_CYCLE. This module is that seam.

   It deliberately **reuses `Util.run_command`**, the compiler's existing
   subprocess helper, rather than opening a second mechanism: that helper
   already does the three things this driver needs (`open_process_full` with an
   explicit environment, full output capture, and exit-status extraction) and
   is what `compile_c_code` uses. One way to shell out, not two.

   Outcomes are a four-way sum rather than a bool, because the plan requires
   three distinguishable behaviours (§2.3):

     `Proved          the engine ran and every goal held
      `Refused (goals) the engine ran and at least one goal failed
      `Unknown         the engine ran but returned an inconclusive status
      `NoEngine        why3 is not installed — a *structured skip*, not a pass

   `NoEngine` is the important one. A missing prover must never read as
   success: it is reported as a skip, and it becomes a hard compile error only
   when the module manifest asks for liquid types to be `required`.
*)
open Stages.Tast

type outcome =
  | Proved of int                     (** goals proved *)
  | Refused of string list            (** the goals that did not hold *)
  | Unknown of string                 (** engine inconclusive *)
  | NoEngine of string                (** why3 not found *)

(* ── locating the engine ──────────────────────────────────────────────────── *)

(** `WHY3_CLI` overrides, then `PATH` — the order §2.3 specifies. *)
let why3_cli () : string =
  match Sys.getenv_opt "WHY3_CLI" with
  | Some c when c <> "" -> c
  | _ -> "why3"

(** Is liquid checking required for this compilation?

    D18 makes the required posture a compiler input (`--liquid-required`) so a
    caller cannot carry a manifest requirement that the compiler never sees.
    The environment variable remains supported for existing drivers. *)
let required () : bool =
  !Compiler_plugin.liquid_required
  || (match Sys.getenv_opt "AUSTRAL_LIQUID_REQUIRED" with
      | Some ("1" | "true" | "required") -> true
      | _ -> false)

(* ── goal bookkeeping ────────────────────────────────────────────────────── *)

(** The goal names in an emitted `.mlw`, so a failure can name the contract it
    came from. Read back from the file rather than recomputed: the file is the
    artefact the engine actually saw. *)
let goals_in (mlw_path : string) : string list =
  let ic = open_in mlw_path in
  let found = ref [] in
  (try
     while true do
       let line = input_line ic in
       let line = String.trim line in
       (* The line is trimmed above, so it starts at `goal`, not at the two
          spaces the emitter wrote. Testing for `"  goal"` here was the other
          half of why this reader never found a single goal. *)
       if String.length line > 5 && String.sub line 0 5 = "goal " then begin
         let rest = String.trim (String.sub line 5 (String.length line - 5)) in
         (* `goal <name>: <term>`. The name ends at the FIRST colon, not at
            the end of the line: a goal's term follows on the same line. The
            old end-of-line test found nothing for any emitted `.mlw`, so a
            fully proved file reported `Proved 0`. *)
         (match String.index_opt rest ':' with
          | Some i ->
             let name = String.trim (String.sub rest 0 i) in
             if name <> "" then found := name :: !found
          | None -> ())
       end
     done
   with End_of_file -> close_in ic);
  List.rev !found

(* ── the driver ──────────────────────────────────────────────────────────── *)

(** `Util.run_command` hands the child an environment containing only [PATH],
    so Why3 cannot find `~/.why3.conf` on its own: it then says "No prover in
    .why3.conf corresponds to alt-ergo" and exits 1, which looked exactly like
    a *refuted* goal (with no name, because no goal was ever run). Point it at
    the config explicitly, the same way a registered prover is found by a
    normal shell. A missing config stays the structured `NoEngine`/`Unknown`
    path; supplying `-C` never claims a proof.
*)
let why3_config_path () : string option =
  let candidates =
    [ Sys.getenv_opt "WHY3_CONFIG";
      (match Sys.getenv_opt "XDG_CONFIG_HOME" with
       | Some d -> Some (Filename.concat d "why3/why3.conf")
       | None -> None);
      (match Sys.getenv_opt "HOME" with
       | Some h -> Some (Filename.concat h ".why3.conf")
       | None -> None) ]
  in
  List.find_opt (fun p -> Sys.file_exists p)
    (List.filter_map (fun p -> p) candidates)

let why3_config_arg () : string =
  match why3_config_path () with
  | Some p -> " -C " ^ Filename.quote p
  | None -> ""

(* ── EX1: opaque declaration-level proof cache ──────────────────────────── *)

(** Read a file's bytes, or [None] when it cannot be read. *)
let read_bytes (path : string) : string option =
  try
    let ic = open_in_bin path in
    let n = in_channel_length ic in
    let s = really_input_string ic n in
    close_in ic;
    Some s
  with Sys_error _ -> None

(** Hex digest used for every cache-key field (SHA-256, EX1b). Every field's
    bytes are carried into the key text before the final digest, so a digest
    collision alone cannot turn a different build into a cache hit. *)
let hex_digest (s : string) : string =
  Digestif.SHA256.(to_hex (digest_string s))

(** A stable one-line spelling of a pragma, so the active
    `Liquid_Profile(<lane>)` / `Ultrafinitist` profile is part of the key. *)
let pragma_line (p : Common.pragma) : string =
  match p with
  | Common.LiquidPragma (k, v) -> "liquid:" ^ k ^ "=" ^ v
  | Common.ForeignImportPragma s -> "foreign_import:" ^ s
  | Common.ForeignExportPragma s -> "foreign_export:" ^ s
  | Common.UnsafeModulePragma -> "unsafe_module"
  | Common.RustOwnershipPragma (ins, out) ->
     "rust_ownership:" ^ String.concat "," ins ^ "->" ^ out
  | Common.HandleOwnershipPragma (a, b, c, n, d, e) ->
     Printf.sprintf "handle_ownership:%s:%s:%s:%d:%s:%s" a b c n
       (match d with None -> "-" | Some s -> s)
       (match e with None -> "-" | Some s -> s)

let oneline (s : string) : string =
  String.map (fun c -> if c = '\n' || c = '\r' then ' ' else c) s

(** Version text of a tool, run through the same subprocess helper the
    prover driver uses. A missing tool is recorded as its exit status, never
    as an empty string that could match another missing tool. *)
let tool_version (prog : string) : string =
  let cmd = Filename.quote prog ^ " --version 2>&1" in
  let (Util.CommandOutput { code; stdout; stderr; _ }) = Util.run_command cmd in
  let text = String.trim (if stdout <> "" then stdout else stderr) in
  Printf.sprintf "%s exit=%d %s" prog code (oneline text)

(** The trusted-edge inventory is an input to the cache key: a proof that
    leaned on an edge which has since changed must not be reused. *)
let trusted_edges_path () : string =
  match Sys.getenv_opt "AUSTRAL_LIQUID_TRUSTED_EDGES" with
  | Some p when p <> "" -> p
  | _ -> "mm0/trusted_edges.json"

let trusted_edges_entries () : (string * string) list =
  match read_bytes (trusted_edges_path ()) with
  | None -> []
  | Some bytes -> (
      try
        match Yojson.Safe.from_string bytes with
        | `Assoc fields -> (
            match List.assoc_opt "edges" fields with
            | Some (`List xs) ->
               List.filter_map
                 (fun j ->
                   match j with
                   | `Assoc f -> (
                       match
                         List.assoc_opt "id" f, List.assoc_opt "kind" f
                       with
                       | Some (`String id), Some (`String kind) ->
                          Some (id, kind)
                       | _ -> None)
                   | _ -> None)
                 xs
            | _ -> [])
        | _ -> []
      with Yojson.Json_error _ -> [])

let trusted_edges_digest () : string option =
  Option.map hex_digest (read_bytes (trusted_edges_path ()))

(** EX7a: an absent input is a tagged `None`, never the text `"absent"` — a
    real file whose digest happened to spell that cannot exist, but the
    sentinel discipline is what keeps the encoding uniform. *)
let digest_text = function Some d -> d | None -> "absent"

(** EX1b: the resolved Why3 config and the certified-rewrite rule file are
    inputs to a verdict, so they are hashed into the cache key too. *)
let why3_config_digest () : string option =
  match why3_config_path () with
  | Some p -> Option.map hex_digest (read_bytes p)
  | None -> None

let certified_rewrites_path () : string =
  match Sys.getenv_opt "AUSTRALVM_CERTIFIED_REWRITES" with
  | Some p when String.trim p <> "" -> String.trim p
  | _ -> "stdlib/egison/rules/certified_rewrites.egison"

let certified_rewrites_digest () : string option =
  Option.map hex_digest (read_bytes (certified_rewrites_path ()))

let has_certified_rewrite () : bool =
  List.exists
    (function
      | Common.LiquidPragma (k, _) ->
         String.lowercase_ascii (String.trim k) = "certified_rewrite"
      | _ -> false)
    (Compiler_plugin.get_module_pragmas ())

(** The edges a Liquid verdict actually relies on: the pass-emission edge
    that produces `mm0/rows`, and the certified-rewrite edge only when the
    module declares `pragma Certified_Rewrite(...)` (EX2b). Listing every
    declared edge made the ledger a copy of the file, not a record of use. *)
let relied_liquid_edges () : (string * string) list =
  List.filter
    (fun (id, _) ->
      id = "ul5.pass_emission"
      || (id = "egison.certified_rewrites" && has_certified_rewrite ()))
    (trusted_edges_entries ())

let cache_dir () : string option =
  match Sys.getenv_opt "AUSTRAL_LIQUID_CACHE" with
  | Some d when d <> "" -> Some d
  | _ -> None

(** The common part of every cache key: active module pragmas (including
    `Liquid_Profile`), trusted edges, resolved Why3 config, certified-rewrite
    file, the environment inputs that select them, and the prover/Why3
    versions (EX1b/EX7a).

    EX7a: every field is length-framed and variant-tagged (`EnvInventory`),
    and the schema is `liquid.decl-cache/3`. Raw `key=value` concatenation and
    an untagged `absent` sentinel could let two different inputs collide. *)
let env_input (name : string) : string option =
  match Sys.getenv_opt name with
  | Some v when String.trim v <> "" -> Some v
  | _ -> None

let cache_common_fields () : (string * string) list =
  let pragmas =
    List.map pragma_line (Compiler_plugin.get_module_pragmas ())
    |> List.sort compare
  in
  let pragma_blob =
    String.concat ""
      (List.map (fun p -> EnvInventory.frame "pragma" p) pragmas)
  in
  let opt name = EnvInventory.frame_option name in
  [ ("schema", "liquid.decl-cache/3");
    ("pragmas", hex_digest pragma_blob);
    ("trusted_edges_path", opt "trusted_edges_path"
       (Some (trusted_edges_path ())));
    ("trusted_edges", opt "trusted_edges" (trusted_edges_digest ()));
    ("why3_config_path", opt "why3_config_path" (why3_config_path ()));
    ("why3_config", opt "why3_config" (why3_config_digest ()));
    ("certified_rewrites_path", opt "certified_rewrites_path"
       (Some (certified_rewrites_path ())));
    ("certified_rewrites", opt "certified_rewrites"
       (certified_rewrites_digest ()));
    ("env_WHY3_CLI", opt "WHY3_CLI" (env_input "WHY3_CLI"));
    ("env_WHY3_CONFIG", opt "WHY3_CONFIG" (env_input "WHY3_CONFIG"));
    ("env_AUSTRAL_LIQUID_TRUSTED_EDGES",
     opt "AUSTRAL_LIQUID_TRUSTED_EDGES"
       (env_input "AUSTRAL_LIQUID_TRUSTED_EDGES"));
    ("env_AUSTRALVM_CERTIFIED_REWRITES",
     opt "AUSTRALVM_CERTIFIED_REWRITES"
       (env_input "AUSTRALVM_CERTIFIED_REWRITES"));
    ("why3_cli", why3_cli ());
    ("why3", tool_version (why3_cli ()));
    ("prover", tool_version "alt-ergo");
  ]

(** EX1b: one key per obligation, not per module. The key text is the `.mlw`
    Why3 would see for that obligation alone — its own body, assumptions and
    symbols, plus the theory (callee contracts) and templates it stands on —
    so editing one contract does not re-prove an unrelated declaration.

    EX7a: framed/tagged SHA-256 over the ordered fields (`EnvInventory`). *)
let declaration_cache_key ~(c : LiquidConstraints.t)
    ~(g : LiquidConstraints.goal) : string =
  let view = { c with LiquidConstraints.goals = [ g ]; contracts = [] } in
  let mlw = LiquidConstraints.to_mlw view in
  EnvInventory.digest_fields
    (cache_common_fields () @ [ ("mlw", hex_digest mlw) ])

let escape_goal (g : string) : string =
  let b = Buffer.create (String.length g) in
  String.iter
    (fun c ->
      match c with
      | '\n' -> Buffer.add_string b "\\n"
      | '\r' -> Buffer.add_string b "\\r"
      | '\\' -> Buffer.add_string b "\\\\"
      | c -> Buffer.add_char b c)
    g;
  Buffer.contents b

let unescape_goal (g : string) : string =
  let b = Buffer.create (String.length g) in
  let rec go i =
    if i < String.length g then
      if g.[i] = '\\' && i + 1 < String.length g then begin
        (match g.[i + 1] with
         | 'n' -> Buffer.add_char b '\n'
         | 'r' -> Buffer.add_char b '\r'
         | c -> Buffer.add_char b c);
        go (i + 2)
      end else begin
        Buffer.add_char b g.[i];
        go (i + 1)
      end
  in
  go 0;
  Buffer.contents b

let cache_render (o : outcome) : string option =
  match o with
  | Proved n -> Some (Printf.sprintf "kind=proved\ncount=%d\n" n)
  | Refused goals ->
     Some
       ("kind=refused\n"
        ^ String.concat ""
            (List.map (fun g -> "goal=" ^ escape_goal g ^ "\n") goals))
  | Unknown _ | NoEngine _ -> None

let cache_parse (s : string) : outcome option =
  match String.split_on_char '\n' s with
  | "kind=proved" :: count :: _ -> (
      let digits =
        if String.length count >= 6 && String.sub count 0 6 = "count=" then
          Some (String.sub count 6 (String.length count - 6))
        else None
      in
      match Option.bind digits int_of_string_opt with
      | Some n when n >= 0 -> Some (Proved n)
      | _ -> None)
  | "kind=refused" :: rest ->
     let goals =
       List.filter_map
         (fun line ->
           if String.length line >= 5 && String.sub line 0 5 = "goal=" then
             Some (unescape_goal (String.sub line 5 (String.length line - 5)))
           else None)
         rest
     in
     if goals = [] then Some (Refused [ "<unnamed goal>" ])
     else Some (Refused goals)
  | _ -> None

(** Read one cached verdict. A malformed entry is ignored and recomputed;
    only a well-formed entry can answer. *)
let cache_lookup (dir : string) (key : string) : outcome option =
  let path = Filename.concat dir (key ^ ".cache") in
  match read_bytes path with
  | Some text -> cache_parse text
  | None -> None

(** Write one cached verdict through a unique temp file and an atomic rename;
    two concurrent compiler processes never write the same temp path (EX1b). *)
let cache_store (dir : string) (key : string) (o : outcome) : unit =
  match cache_render o with
  | None -> ()
  | Some text -> (
      let path = Filename.concat dir (key ^ ".cache") in
      try
        let tmp = Filename.temp_file ~temp_dir:dir ("cache-" ^ key) ".tmp" in
        let oc = open_out_bin tmp in
        output_string oc text;
        close_out oc;
        Sys.rename tmp path
      with Sys_error _ -> ())

(** EX2: write `<module>.verdict.axioms` beside the `.mlw`. The file names
    every trusted edge and every admitted contract axiom this build relied on,
    plus the solver mechanism, as a deterministic `key = value` ledger that
    `scripts/check-trusted-edges` cross-checks against
    `mm0/trusted_edges.json`. *)
let write_verdict_axioms ~(mlw_path : string) (c : LiquidConstraints.t)
    (o : outcome) : unit =
  let stem =
    if Filename.check_suffix mlw_path ".mlw" then Filename.chop_suffix mlw_path ".mlw"
    else mlw_path
  in
  let path = stem ^ ".verdict.axioms" in
  let outcome_text =
    match o with
    | Proved _ -> "proved"
    | Refused _ -> "refused"
    | Unknown _ -> "unknown"
    | NoEngine _ -> "no-engine"
  in
  let pragmas =
    List.map pragma_line (Compiler_plugin.get_module_pragmas ())
    |> List.sort compare
  in
  let edges = relied_liquid_edges () in
  let b = Buffer.create 512 in
  let line fmt = Printf.ksprintf (Buffer.add_string b) fmt in
  line "# australVM verdict axioms ledger (extended.md EX2)\n";
  line "schema = 1\n";
  line "module = %s\n" c.LiquidConstraints.module_name;
  line "outcome = %s\n" outcome_text;
  (* EX7c: an explicit verdict class. A refused/inconclusive run admits
     nothing; only `Proved _` is `proved`. *)
  line "verdict_class = %s\n"
    (match o with Proved _ -> "proved" | Refused _ | Unknown _ | NoEngine _ -> "unknown");
  line "solver = why3\n";
  line "prover = alt-ergo\n";
  line "why3_cli = %s\n" (oneline (why3_cli ()));
  line "why3_version = %s\n" (oneline (tool_version (why3_cli ())));
  line "prover_version = %s\n" (oneline (tool_version "alt-ergo"));
  line "trusted_edges_digest = %s\n" (digest_text (trusted_edges_digest ()));
  line "trusted_edges_count = %d\n" (List.length edges);
  line "profile = %s\n" (String.concat "; " pragmas);
  List.iter (fun (id, kind) -> line "edge = %s | %s\n" id kind) edges;
  (* EX2b: a contract is `origin=proved` only when the prover proved it. A
     refused/unknown/no-engine outcome admits nothing. *)
  (match o with
   | Proved _ ->
      List.iter
        (fun (e : LiquidConstraints.contract_entry) ->
          line "axiom = liquid.contract.%s.%s | origin=proved\n" e.cname
            (LiquidTypes.string_of_contract_kind e.ckind))
        c.LiquidConstraints.contracts
   | Refused _ | Unknown _ | NoEngine _ -> ());
  (try
     let oc = open_out_bin path in
     output_string oc (Buffer.contents b);
     close_out oc
   with Sys_error _ -> ())

(** EX2b: a contract-free module still passes the hardware build gate; that
    admission gets its own ledger in the same `<module>.verdict.axioms` shape
    so a build without Liquid contracts is not invisible to the ledger check.
    Written beside the `.mlw` directory when `AUSTRAL_LIQUID_DUMP` is set (the
    same place LiquidWhy3 puts the Liquid ledger). *)
let write_hardware_ledger ?(machine_profile : (string * string * string) option)
    ?(host_profile : (string * string * string) option)
    ?(verdict_class : string = "proved")
    ~(module_name : string) ~(goals : int)
    ~(lane : string) ~(sha256 : string option) () : unit =
  let dir =
    match Sys.getenv_opt "AUSTRAL_LIQUID_DUMP" with
    | Some d -> d
    | None -> Filename.get_temp_dir_name ()
  in
  let path = Filename.concat dir (module_name ^ ".verdict.axioms") in
  if Sys.file_exists path then ()
  else begin
    let edges =
      List.filter
        (fun (id, _) ->
          id = "ul5.pass_emission" || id = "ul6.cpu_clif_isa"
          || id = "ul6.gpu_mlir_target")
        (trusted_edges_entries ())
    in
    let b = Buffer.create 512 in
    let line fmt = Printf.ksprintf (Buffer.add_string b) fmt in
    line "# australVM hardware-gate verdict ledger (extended.md EX2b)\n";
    line "schema = 1\n";
    line "module = %s\n" module_name;
    line "outcome = admitted\n";
    (* EX7c: `bounded` for a Depth-bounded contract, `relaxed` for
       `Liquid_Hw_Relaxed`, `proved` for an unbounded admission. *)
    line "verdict_class = %s\n" verdict_class;
    line "solver = hardware-gate\n";
    line "hardware_gate = bounds\n";
    line "lane = %s\n" (oneline lane);
    line "hardware_goals = %d\n" goals;
    line "certificate_sha256 = %s\n"
      (match sha256 with Some s -> oneline s | None -> "none");
    (match machine_profile with
     | Some (name, digest, provenance) ->
        line "machine_profile = %s\n" (oneline name);
        line "machine_profile_sha256 = %s\n" (oneline digest);
        line "machine_profile_provenance = %s\n" (oneline provenance)
     | None -> ());
    (match host_profile with
     | Some (name, digest, provenance) ->
        line "host_profile = %s\n" (oneline name);
        line "host_profile_sha256 = %s\n" (oneline digest);
        line "host_profile_provenance = %s\n" (oneline provenance)
     | None -> ());
    line "trusted_edges_digest = %s\n"
      (digest_text (trusted_edges_digest ()));
    line "trusted_edges_count = %d\n" (List.length edges);
    List.iter (fun (id, kind) -> line "edge = %s | %s\n" id kind) edges;
    (try
       let oc = open_out_bin path in
       output_string oc (Buffer.contents b);
       close_out oc
     with Sys_error _ -> ())
  end

(** Run `why3 prove` over an emitted `.mlw`.

    Why3's exit status is not a boolean proof result: 0 means the goals were
    discharged, 1 means at least one was refuted, and anything else (2, or a
    signal) means the run itself did not conclude. A run that could not
    conclude is reported as [Unknown], never folded into success. *)
let prove (mlw_path : string) : outcome =
  (* `run_command` goes through `sh -c`, and `mlw_path`'s directory comes from
     `AUSTRAL_LIQUID_DUMP` or `TMPDIR` — either can hold a space. *)
  let cmd =
    Printf.sprintf "%s%s prove -P alt-ergo %s"
      (Filename.quote (why3_cli ())) (why3_config_arg ()) (Filename.quote mlw_path)
  in
  let (Util.CommandOutput { code; stdout; stderr; _ }) = Util.run_command cmd in
  let cli = why3_cli () in
  if code = 127 || (code <> 0 && cli <> "" && not (String.length stdout > 0)
                    && String.length stderr > 0
                    && (let sub = "not found" in
                        try ignore (Str.search_forward (Str.regexp_string sub) stderr 0); true
                        with Not_found -> false)) then
    NoEngine (Printf.sprintf "`%s` is not installed (looked at WHY3_CLI then PATH)" cli)
  else
    match code with
    | 0 -> Proved (List.length (goals_in mlw_path))
    | 1 ->
       (* Why3 1.x reports each unproved goal as

            File <path>, line <n>, characters <p>-<q>: Unproved goal:
            File <path>, line <n>, characters <p>-<q>: The following holds: <goal>

          so the goal name is whatever follows the last ": " on a line that
          carries a `characters p-q:` location. Taking it from the engine's own
          output — rather than re-deriving which goal failed from the file —
          is what keeps the diagnostic honest: it names what Why3 actually
          refused, and it degrades to "<unnamed goal>" only if the output does
          not carry the location at all. *)
       let refs =
         List.filter_map
           (fun line ->
             if
               (try
                  ignore
                    (Str.search_forward
                       (Str.regexp_string ", characters ") line 0);
                  true
                with Not_found -> false)
             then
               match String.rindex_opt line ':' with
               | None -> None
               | Some i ->
                  let name = String.trim (String.sub line (i + 1) (String.length line - i - 1)) in
                  if name = "" then None
                  else if name = "Unproved goal" then None
                  else Some name
             else None)
           (String.split_on_char '\n' stdout)
       in
       let failed = if refs = [] then [ "<unnamed goal>" ] else refs in
       Refused failed
    | other ->
       Unknown
         (Printf.sprintf "`%s prove` exited %d: %s" cli other
            (String.trim (String.sub stderr 0 (min 400 (String.length stderr)))))

(** Turn an outcome into a compiler verdict. `~where_` names the artifact. *)
let verdict ~(where_ : string) (o : outcome) : Compiler_plugin.verdict =
  match o with
  | Proved _ -> Compiler_plugin.VerdictOk
  | Refused goals ->
     Compiler_plugin.VerdictReject
       (Printf.sprintf
          "liquid: Why3 refused %d goal(s) in %s: %s%s"
          (List.length goals) where_ (String.concat ", " goals)
          " — the contract does not hold (the asserted goal names the \
           declaration it came from)")
  | Unknown msg ->
     Compiler_plugin.VerdictReject
       (Printf.sprintf "liquid: Why3 was inconclusive on %s: %s" where_ msg)
  | NoEngine msg ->
     if required () then
       Compiler_plugin.VerdictReject
         (Printf.sprintf
            "liquid: %s, and the module requires liquid checking \
             (--liquid-required or AUSTRAL_LIQUID_REQUIRED); install Why3 or \
             unset the requirement"
            msg)
     else begin
       (* Structured skip: report it, do not fail the build, and do not pretend
          the contracts were discharged. D18 makes the gap visible so an
          optional profile is not silently indistinguishable from a proved
          one. *)
       Printf.eprintf "liquid: [gap] %s; optional mode continues without a \
                       verdict\n%!" msg;
       Compiler_plugin.VerdictOk
     end

(* ── the `liquid.ok` sidecar (L8) ────────────────────────────────────────── *)

(** FNV-1a 64, byte-for-byte the function in
    `safestos/cranelift/src/liquid_attest.rs`. The two must agree or every
    attestation would read as stale; OCaml's [Int64] arithmetic wraps modulo
    2^64, which is exactly what the Rust `wrapping_mul` does. The value is
    carried across the language boundary as decimal text, so the shared
    implementation is 20 lines rather than a format negotiation. *)
(* 0xcbf29ce484222325 exceeds Int64.max, so it is written as its
   two-complement value: 14695981039346656037 - 2^64. *)
let fnv1a_offset = Int64.of_string "-3750763034362895579"
let fnv1a_prime = Int64.of_string "1099511628211"

(** Render an FNV digest the way the Rust side reads it: an *unsigned* 64-bit
    decimal. `Int64.to_string` renders the top bit as a sign, which Rust's
    `parse::<u64>()` rejects, so the value is widened through Zarith (already a
    dependency) before printing. *)
let u64_decimal (x : Int64.t) : string =
  let z = Z.of_int64 x in
  let z = if Z.sign z < 0 then Z.add z (Z.shift_left Z.one 64) else z in
  Z.to_string z

let fnv1a_string (s : string) : Int64.t =
  let h = ref fnv1a_offset in
  String.iter
    (fun c ->
       h := Int64.mul (Int64.logxor !h (Int64.of_int (Char.code c))) fnv1a_prime)
    s;
  !h

(** The digest over a module's `.aui`/`.aum` sources: sorted `name\0bytes\0`.
    Must match `liquid_attest::sources_digest`. *)
let sources_digest (dir : string) : string option =
  let suffixes = [ ".aui"; ".aum" ] in
  let files =
    try Array.to_list (Sys.readdir dir) with Sys_error _ -> []
  in
  let picked =
    List.filter
      (fun f ->
        List.exists
          (fun sfx ->
            let n = String.length f and m = String.length sfx in
            n >= m && String.sub f (n - m) m = sfx)
          suffixes)
      files
    |> List.sort compare
  in
  if picked = [] then None
  else
    let buf = Buffer.create 4096 in
    let ok = ref true in
    List.iter
      (fun f ->
        let p = Filename.concat dir f in
        match open_in_bin p with
        | exception Sys_error _ -> ok := false
        | ic ->
           Buffer.add_string buf f;
           Buffer.add_char buf '\000';
           (try
              while true do
                Buffer.add_channel buf ic 1
              done
            with End_of_file -> ());
           (* NUL *after* the bytes as well as before: the separator is what
              stops ("Demo.a", "ui") and ("Demo.a", "um") hashing alike. Both
              reference implementations include it. *)
           Buffer.add_char buf '\000';
           close_in ic)
      picked;
    if not !ok then None else Some (u64_decimal (fnv1a_string (Buffer.contents buf)))

(** Write the sidecar the Rust load gate reads. Only written when
    `AUSTRAL_LIQUID_SIDECAR` names the module directory, and only for a
    non-`NoEngine` outcome: an attestation that says "proved" must never be
    produced by a run where no prover ran. *)
let write_sidecar ~(mlw : string) (o : outcome) =
  let dir = Sys.getenv_opt "AUSTRAL_LIQUID_SIDECAR" in
  match dir, o with
  | None, _ | Some _, NoEngine _ -> ()
  | Some dir, outcome ->
     (match sources_digest dir with
      | None -> ()
      | Some sources ->
         let verdict =
           match outcome with
           | Proved _ -> "proved"
           | Refused _ -> "refused"
           | Unknown _ -> "unknown"
           | NoEngine _ -> "unknown"
         in
         let mlw_hash =
           try
             let ic = open_in_bin mlw in
             let b = Buffer.create 4096 in
             (try
                while true do Buffer.add_channel b ic 1 done
              with End_of_file -> ());
             close_in ic;
             u64_decimal (fnv1a_string (Buffer.contents b))
           with Sys_error _ -> "0"
         in
         let oc = open_out (Filename.concat dir "liquid.ok") in
         Printf.fprintf oc
           "sources_hash = %s\nmlw_hash = %s\nprover = %s\nprover_version = %s\nverdict = %s\ntrusted_contracts = 0\n"
           sources mlw_hash (why3_cli ()) (oneline (tool_version "alt-ergo"))
           verdict;
         close_out oc)

(** Verify one module end to end: emit, prove, verdict. Returns [None] when the
    module has no contracts at all, so the driver is never invoked. *)
let verify (m : typed_module) : Compiler_plugin.verdict option =
  match LiquidConstraints.generate m with
  | None -> None
  | Some c ->
     (* EX4b: apply the module's admitted certified rules at the A1 AST level
        before the goals reach Why3 (and before the cache key is computed). *)
     let c = LiquidCanon.canonicalize_constraints c in
     (* Emit beside a caller-chosen directory so the `.mlw` survives for
        inspection; `AUSTRAL_LIQUID_DUMP` already chose one for L4's goldens,
        and reusing it keeps a single knob. *)
     let dir =
       match Sys.getenv_opt "AUSTRAL_LIQUID_DUMP" with
       | Some d -> d
       | None -> Filename.get_temp_dir_name ()
     in
     let path = Filename.concat dir (c.LiquidConstraints.module_name ^ ".mlw") in
     let mlw_text = LiquidConstraints.to_mlw c in
     let oc = open_out path in
     output_string oc mlw_text;
     close_out oc;
     let outcome =
       match cache_dir () with
       | None -> prove path
       | Some dir ->
          (* EX1b: prove only the obligations whose own key missed, then
             combine them with the cached verdicts of the rest. *)
          let keyed =
            List.map (fun g -> (g, declaration_cache_key ~c ~g)) c.LiquidConstraints.goals
          in
          let cached =
            List.map (fun (g, k) -> (g, k, cache_lookup dir k)) keyed
          in
          let missing =
            List.filter_map
              (fun (g, k, o) ->
                match o with Some _ -> None | None -> Some (g, k))
              cached
          in
          let cached_refused =
            List.filter_map
              (fun (g, _, o) ->
                match o with
                | Some (Refused _) -> Some g.LiquidConstraints.gname
                | _ -> None)
              cached
          in
          if missing = [] then
            if cached_refused = [] then Proved (List.length c.LiquidConstraints.goals)
            else Refused cached_refused
          else begin
            let subset = List.map fst missing in
            let all_missing =
              List.length subset = List.length c.LiquidConstraints.goals
            in
            let subset_path, cleanup =
              if all_missing then (path, false)
              else
                let p =
                  Filename.concat (Filename.dirname path)
                    (c.LiquidConstraints.module_name ^ ".pending.mlw")
                in
                let oc = open_out p in
                output_string oc
                  (LiquidConstraints.to_mlw { c with goals = subset });
                close_out oc;
                (p, true)
            in
            let fresh = prove subset_path in
            if cleanup then (try Sys.remove subset_path with Sys_error _ -> ());
            (match fresh with
             | Proved _ ->
                List.iter
                  (fun (_, k) -> cache_store dir k (Proved 1))
                  missing;
                if cached_refused = [] then
                  Proved (List.length c.LiquidConstraints.goals)
                else Refused cached_refused
             | Refused goals ->
                if List.length missing = 1 then begin
                  let (_, k) = List.hd missing in
                  let g = List.hd subset in
                  cache_store dir k (Refused [ g.LiquidConstraints.gname ])
                end;
                Refused (cached_refused @ goals)
             | (Unknown _ | NoEngine _) as o -> o)
          end
     in
     write_sidecar ~mlw:path outcome;
     write_verdict_axioms ~mlw_path:path c outcome;
     Some (verdict ~where_:path outcome)
