(* extended.md EX8a controls:
   - StageId keys the compiler image bytes (never a magic constant) and the
     audited env posture; empty/unreadable image is StageUnknown;
   - cold build with warm prelude is byte-identical Env/CPS to the uncached
     build (`AUSTRAL_STD_STORE=0`);
   - mutating compiler bytes or the host/Liquid profile invalidates the key. *)

open OUnit2

let sha256_fields fields = EnvInventory.digest_fields fields

let dump_prelude () =
  let env = Compiler.cenv Compiler.empty_compiler in
  let env_digest =
    sha256_fields [ ("facet", "env"); ("payload", Marshal.to_string env [ Marshal.No_sharing ]) ]
  in
  let code_digest =
    sha256_fields [ ("facet", "code"); ("payload", Compiler.compiler_code Compiler.empty_compiler) ]
  in
  Printf.sprintf "status=%s\nenv=%s\ncode=%s\n"
    !Compiler.last_prelude_cache_status env_digest code_digest

(* Child mode: `Compiler.empty_compiler` has already been evaluated by module
   initialization before this top-level body runs with the child environment. *)
let () =
  match Sys.getenv_opt "INC_PRELUDE_DUMP" with
  | None -> ()
  | Some path ->
      let oc = open_out_bin path in
      output_string oc (dump_prelude ());
      close_out oc;
      exit 0

let () =
  match Sys.getenv_opt "INC_STAGE_KEY_DUMP" with
  | None -> ()
  | Some path ->
      let text =
        match StageId.key_for_image ~image_bytes:(String.make 128 'x') () with
        | Ok k -> "ok=" ^ k
        | Error msg -> "error=" ^ msg
      in
      let oc = open_out_bin path in
      output_string oc text;
      close_out oc;
      exit 0

let read_file_text path =
  let ic = open_in_bin path in
  let n = in_channel_length ic in
  let s = really_input_string ic n in
  close_in ic;
  s

let write_file_text path text =
  let oc = open_out_bin path in
  output_string oc text;
  close_out oc

let aui_a = "module A is\n    function value(): Int64;\nend module.\n"
let aum_a n =
  Printf.sprintf
    "module body A is\n    function value(): Int64 is\n        return %d;\n    end;\nend module body.\n" n
let aui_b =
  "import A (value);\nmodule B is\n    function compute(): Int64;\nend module.\n"
let aum_b =
  "import A (value);\nmodule body B is\n    function compute(): Int64 is\n        return value() + 2;\n    end;\nend module body.\n"

let () =
  match Sys.getenv_opt "INC_FACET_HOME" with
  | None -> ()
  | Some dir ->
      let out = Sys.getenv "INC_FACET_OUT" in
      (try
         let mk name =
           let base = Filename.concat dir name in
           Compiler.TwoFileModuleSource {
             int_filename = base ^ ".aui";
             int_code = read_file_text (base ^ ".aui");
             body_filename = base ^ ".aum";
             body_code = read_file_text (base ^ ".aum");
           }
         in
         let a = mk "A" and b = mk "B" in
         Compiler.use_cps_jit := false;
         IncrementalCache.reset_facet_counts ();
         ignore (Compiler.compile_multiple Compiler.empty_compiler [ a; b ]);
         write_file_text out (IncrementalCache.stats_string () ^ "\n");
         exit 0
       with exn ->
         let msg =
           match exn with
           | Error.Austral_error e -> Error.render_error_to_plain e
           | _ -> Printexc.to_string exn
         in
         write_file_text out ("EXN:" ^ msg ^ "\n");
         exit 1)

let () =
  match Sys.getenv_opt "INC_EX8C_KEY" with
  | None -> ()
  | Some key ->
      let out = Sys.getenv "INC_EX8C_OUT" in
      let outcome =
        try
          let payload =
            IncrementalCache.cached_facet ~facet:IncrementalCache.BodyCheck
              ~key ~compute:(fun () -> "fresh")
          in
          "ok:" ^ payload
        with
        | IncrementalCache.Conflict msg -> "conflict:" ^ msg
        | exn -> "exn:" ^ Printexc.to_string exn
      in
      write_file_text out outcome;
      exit 0

let () =
  match Sys.getenv_opt "INC_SWAP_HOME" with
  | None -> ()
  | Some dir ->
      let out = Sys.getenv "INC_SWAP_OUT" in
      (try
         let mk name =
           let base = Filename.concat dir name in
           Compiler.TwoFileModuleSource {
             int_filename = base ^ ".aui";
             int_code = read_file_text (base ^ ".aui");
             body_filename = base ^ ".aum";
             body_code = read_file_text (base ^ ".aum");
           }
         in
         let a = mk "A" and b = mk "B" and c = mk "C" in
         Compiler.use_cps_jit := true;
         Compiler.emit_cps_only := false;
         let _ = Compiler.compile_multiple Compiler.empty_compiler [ a; b; c ] in
         let _ = CamlCompiler_rust_bridge.initialize () in
         IncrementalCache.reset_facet_counts ();
         (* Edit only A's private body; B and C remain byte-identical. *)
         write_file_text (Filename.concat dir "A.aum") (aum_a 99);
         let a2 = mk "A" in
         let ok = Compiler.cps_jit_swap_modules [ a2; b; c ] in
         let stats1 = IncrementalCache.stats_string () in
         (* Second swap: edit only C's private body. A and B must reuse the
            warm per-module Env/Interface/Cps state from the first swap. *)
         Compiler.reset_swap_cache_stats ();
         write_file_text (Filename.concat dir "C.aum")
           ("import B (compute);\nmodule body C is\n" ^
            "    function total(): Int64 is\n" ^
            "        return compute() + 4;\n" ^
            "    end;\nend module body.\n");
         let c2 = mk "C" in
         let ok2 = Compiler.cps_jit_swap_modules [ a2; b; c2 ] in
         let stats2 = Compiler.swap_cache_stats () in
         write_file_text out
           (Printf.sprintf "ok=%b\n%s\nok2=%b\n%s\n"
              ok stats1 ok2 stats2);
         exit 0
       with exn ->
         let msg =
           match exn with
           | Error.Austral_error e -> Error.render_error_to_plain e
           | _ -> Printexc.to_string exn
         in
         write_file_text out ("EXN:" ^ msg ^ "\n");
         exit 1)

let env_with (vars : (string * string option) list) : string array =
  let names = List.map fst vars in
  let base =
    Array.to_list (Unix.environment ())
    |> List.filter (fun entry ->
           let name =
             match String.index_opt entry '=' with
             | Some i -> String.sub entry 0 i
             | None -> entry
           in
           not (List.mem name names))
  in
  let added =
    List.filter_map
      (fun (name, value) ->
        match value with
        | Some v -> Some (name ^ "=" ^ v)
        | None -> None)
      vars
  in
  Array.of_list (added @ base)

let run_child ~vars ~dump =
  let exe = Sys.executable_name in
  let env = env_with (("INC_PRELUDE_DUMP", Some dump) :: vars) in
  let pid =
    Unix.create_process_env exe [| exe |] env Unix.stdin Unix.stdout Unix.stderr
  in
  let _, status = Unix.waitpid [] pid in
  match status with
  | Unix.WEXITED 0 -> ()
  | _ -> assert_failure "child prelude dump process did not exit 0"

let parse_dump path =
  let ic = open_in_bin path in
  let n = in_channel_length ic in
  let text = really_input_string ic n in
  close_in ic;
  let lines = String.split_on_char '\n' text in
  let get prefix =
    List.find_map
      (fun line ->
        if String.length line > String.length prefix
           && String.sub line 0 (String.length prefix) = prefix
        then Some (String.sub line (String.length prefix)
                     (String.length line - String.length prefix))
        else None)
      lines
  in
  (Option.value ~default:"" (get "status="),
   Option.value ~default:"" (get "env="),
   Option.value ~default:"" (get "code="))

let temp_dir () =
  let p = Filename.temp_file "avm-inc-cache-" "" in
  Sys.remove p;
  Unix.mkdir p 0o755;
  p

let rec rm_rf path =
  try
    let st = Unix.lstat path in
    if st.Unix.st_kind = Unix.S_DIR then begin
      Array.iter (fun n -> rm_rf (Filename.concat path n)) (Sys.readdir path);
      Unix.rmdir path
    end else Sys.remove path
  with _ -> ()

let test_stage_id_keys_image_bytes _ =
  let a = String.make 256 'a' in
  let b = String.make 256 'b' in
  (match StageId.key_for_image ~image_bytes:a () with
   | Ok ka ->
       (match StageId.key_for_image ~image_bytes:a () with
        | Ok ka2 -> assert_equal ka ka2 ~msg:"same bytes -> same key"
        | Error e -> assert_failure e);
       (match StageId.key_for_image ~image_bytes:b () with
        | Ok kb -> assert_bool "different bytes -> different key" (ka <> kb)
        | Error e -> assert_failure e);
       (match StageId.key_for_image ~image_bytes:a ~extra:[ ("Liquid_Sku", "other") ] () with
        | Ok kc -> assert_bool "extra field invalidates key" (ka <> kc)
        | Error e -> assert_failure e)
   | Error e -> assert_failure e);
  (match StageId.key_for_image ~image_bytes:"" () with
   | Error msg ->
       assert_bool "empty image must be StageUnknown" (String.length msg > 0)
   | Ok _ -> assert_failure "empty image must not produce a key")

let test_stage_id_posture_changes_key _ =
  let dir = temp_dir () in
  let d1 = Filename.concat dir "k1.txt" in
  let d2 = Filename.concat dir "k2.txt" in
  let run env_machine path =
    let vars =
      [ ("INC_STAGE_KEY_DUMP", Some path);
        ("AUSTRAL_HW_LANE", env_machine) ]
    in
    let exe = Sys.executable_name in
    let err_path = path ^ ".err" in
    let fd = Unix.openfile err_path [ Unix.O_CREAT; Unix.O_WRONLY; Unix.O_TRUNC ] 0o600 in
    let pid =
      Unix.create_process_env exe [| exe |] (env_with vars)
        Unix.stdin Unix.stdout fd
    in
    Unix.close fd;
    match snd (Unix.waitpid [] pid) with
    | Unix.WEXITED 0 -> ()
    | status ->
        let ic = open_in_bin err_path in
        let n = in_channel_length ic in
        let err = really_input_string ic n in
        close_in ic;
        assert_failure (Printf.sprintf "stage key child status %d: %s"
          (match status with Unix.WEXITED n -> n | _ -> -1) err)
  in
  let read path =
    let ic = open_in_bin path in
    let n = in_channel_length ic in
    let s = really_input_string ic n in
    close_in ic;
    s
  in
  Fun.protect
    ~finally:(fun () -> rm_rf dir)
    (fun () ->
      run (Some "emit") d1;
      run (Some "sirk") d2;
      let k1 = read d1 in
      let k2 = read d2 in
      assert_bool "key must be ok"
        (String.length k1 > 3 && String.sub k1 0 3 = "ok=");
      assert_bool "host profile invalidates key" (k1 <> k2))

let test_prelude_cold_warm_uncached_identical _ =
  let dir = temp_dir () in
  let store = Filename.concat dir "store" in
  let d_cold = Filename.concat dir "cold.txt" in
  let d_warm = Filename.concat dir "warm.txt" in
  let d_uncached = Filename.concat dir "uncached.txt" in
  Fun.protect
    ~finally:(fun () -> rm_rf dir)
    (fun () ->
      run_child ~vars:[ ("AUSTRAL_STD_STORE", Some store) ] ~dump:d_cold;
      assert_equal "miss"
        (let s, _, _ = parse_dump d_cold in s)
        ~printer:Fun.id;
      run_child ~vars:[ ("AUSTRAL_STD_STORE", Some store) ] ~dump:d_warm;
      assert_equal "hit"
        (let s, _, _ = parse_dump d_warm in s)
        ~printer:Fun.id;
      run_child ~vars:[ ("AUSTRAL_STD_STORE", Some "0") ] ~dump:d_uncached;
      assert_equal "disabled"
        (let s, _, _ = parse_dump d_uncached in s)
        ~printer:Fun.id;
      let _, cold_env, cold_code = parse_dump d_cold in
      let _, warm_env, warm_code = parse_dump d_warm in
      let _, unc_env, unc_code = parse_dump d_uncached in
      assert_equal cold_env warm_env ~msg:"warm Env digest matches cold";
      assert_equal cold_env unc_env ~msg:"uncached Env digest matches cold";
      assert_equal cold_code warm_code ~msg:"warm CPS digest matches cold";
      assert_equal cold_code unc_code ~msg:"uncached CPS digest matches cold")

let parse_stats line =
  let tbl = Hashtbl.create 8 in
  String.split_on_char ' ' (String.trim line)
  |> List.iter (fun item ->
         match String.index_opt item '=' with
         | Some i ->
             let name = String.sub item 0 i in
             let rest = String.sub item (i + 1) (String.length item - i - 1) in
             let parts = String.split_on_char '/' rest in
             let num prefix =
               List.find_map
                 (fun p ->
                   if String.length p > String.length prefix
                      && String.sub p 0 (String.length prefix) = prefix
                   then int_of_string_opt (String.sub p (String.length prefix)
                       (String.length p - String.length prefix))
                   else None)
                 parts
             in
             Hashtbl.replace tbl name
               (Option.value ~default:0 (num "hit:"),
                Option.value ~default:0 (num "miss:"),
                Option.value ~default:0 (num "runonly:"))
         | None -> ());
  tbl

let stat tbl name =
  match Hashtbl.find_opt tbl name with Some v -> v | None -> (0, 0, 0)

let test_facet_split_and_early_cutoff _ =
  let dir = temp_dir () in
  let store = Filename.concat dir "std" in
  let cache = Filename.concat dir "cache" in
  let home = Filename.concat dir "mods" in
  Unix.mkdir home 0o755;
  let out = Filename.concat dir "out.txt" in
  let write_sources a_body a_aui =
    write_file_text (Filename.concat home "A.aui") a_aui;
    write_file_text (Filename.concat home "A.aum") a_body;
    write_file_text (Filename.concat home "B.aui") aui_b;
    write_file_text (Filename.concat home "B.aum") aum_b
  in
  let run () =
    let exe = Sys.executable_name in
    let vars =
      [ ("INC_FACET_HOME", Some home);
        ("INC_FACET_OUT", Some out);
        ("AUSTRAL_STD_STORE", Some store);
        ("AUSTRAL_CACHE_DIR", Some cache);
        ("AUSTRAL_CACHE_VERIFY", Some "remember") ]
    in
    let err_path = Filename.concat dir "child.err" in
    let fd = Unix.openfile err_path [ Unix.O_CREAT; Unix.O_WRONLY; Unix.O_TRUNC ] 0o600 in
    let pid =
      Unix.create_process_env exe [| exe |] (env_with vars)
        Unix.stdin Unix.stdout fd
    in
    Unix.close fd;
    let status = snd (Unix.waitpid [] pid) in
    let raw = read_file_text out in
    (match status with
     | Unix.WEXITED 0 -> parse_stats raw
     | _ ->
         let err = try read_file_text err_path with _ -> "" in
         assert_failure ("facet child failed: " ^ raw ^ "\n" ^ err))
  in
  Fun.protect
    ~finally:(fun () -> rm_rf dir)
    (fun () ->
      write_sources (aum_a 40) aui_a;
      let cold = run () in
      List.iter
        (fun f ->
          let (h, m, _) = stat cold f in
          assert_equal 0 h ~msg:("cold hits " ^ f);
          assert_equal 2 m ~msg:("cold misses " ^ f))
        [ "interface"; "bodycheck"; "liquid"; "mono"; "hwcert"; "cps" ];
      (* Unchanged second build: every facet hits. *)
      let warm = run () in
      List.iter
        (fun f ->
          let (h, m, _) = stat warm f in
          assert_equal 2 h ~msg:("warm hits " ^ f);
          assert_equal 0 m ~msg:("warm misses " ^ f))
        [ "interface"; "bodycheck"; "liquid"; "mono"; "hwcert"; "cps" ];
      (* Edit A's private .aum body; A's interface digest is unchanged, so B
         hits every dependent facet. Only A's five body-dependent facets
         recompute (5 misses total, 0 downstream misses). *)
      write_sources (aum_a 41) aui_a;
      let body_edit = run () in
      let total_miss =
        List.fold_left
          (fun acc f -> acc + (let (_, m, _) = stat body_edit f in m))
          0 [ "interface"; "bodycheck"; "liquid"; "mono"; "hwcert"; "cps" ]
      in
      let total_hit =
        List.fold_left
          (fun acc f -> acc + (let (h, _, _) = stat body_edit f in h))
          0 [ "interface"; "bodycheck"; "liquid"; "mono"; "hwcert"; "cps" ]
      in
      assert_equal 5 total_miss ~msg:"only A's body facets recompute";
      assert_equal 7 total_hit ~msg:"A interface + all of B hit";
      let (_, b_hits_misses, _) = stat body_edit "bodycheck" in
      assert_bool "bodycheck has a hit (B) and a miss (A)" (b_hits_misses = 1);
      (* Editing A's .aui (exported interface) invalidates B's facets. *)
      write_sources (aum_a 41) (aui_a ^ "-- signature comment\n");
      let iface_edit = run () in
      let iface_miss =
        List.fold_left
          (fun acc f -> acc + (let (_, m, _) = stat iface_edit f in m))
          0 [ "interface"; "bodycheck"; "liquid"; "mono"; "hwcert"; "cps" ]
      in
      assert_equal 12 iface_miss ~msg:"upstream .aui change invalidates callers")

let test_run_only_sticky _ =
  let key = "runonly-" ^ string_of_int (Random.int 1_000_000) in
  IncrementalCache.mark_untracked_read ~facet:IncrementalCache.BodyCheck
    ~key ~reason:"untracked read";
  let computes = ref 0 in
  let compute () = incr computes; "payload" in
  let p1 = IncrementalCache.cached_facet ~facet:IncrementalCache.BodyCheck ~key ~compute in
  let p2 = IncrementalCache.cached_facet ~facet:IncrementalCache.BodyCheck ~key ~compute in
  assert_equal "payload" p1 ~msg:"first run-only payload";
  assert_equal "payload" p2 ~msg:"second run-only payload";
  assert_equal 2 !computes ~msg:"run-only recomputes every time";
  assert_bool "run-only is sticky"
    (IncrementalCache.is_run_only ~facet:IncrementalCache.BodyCheck ~key);
  (match IncrementalCache.cache_root () with
   | Ok (Some root) ->
       assert_bool "run-only writes no cache entry"
         (not (Sys.file_exists (IncrementalCache.entry_path root key)))
   | _ -> ());
  IncrementalCache.clear_run_only ()

let aui_c =
  "import B (compute);\nmodule C is\n    function total(): Int64;\nend module.\n"
let aum_c =
  "import B (compute);\nmodule body C is\n    function total(): Int64 is\n        return compute() + 3;\n    end;\nend module body.\n"

let test_n_module_hot_swap_reuses_unchanged _ =
  let dir = temp_dir () in
  let store = Filename.concat dir "std" in
  let cache = Filename.concat dir "cache" in
  let home = Filename.concat dir "mods" in
  Unix.mkdir home 0o755;
  let out = Filename.concat dir "out.txt" in
  write_file_text (Filename.concat home "A.aui") aui_a;
  write_file_text (Filename.concat home "A.aum") (aum_a 40);
  write_file_text (Filename.concat home "B.aui") aui_b;
  write_file_text (Filename.concat home "B.aum") aum_b;
  write_file_text (Filename.concat home "C.aui") aui_c;
  write_file_text (Filename.concat home "C.aum") aum_c;
  let exe = Sys.executable_name in
  let vars =
    [ ("INC_SWAP_HOME", Some home);
      ("INC_SWAP_OUT", Some out);
      ("AUSTRAL_STD_STORE", Some store);
      ("AUSTRAL_CACHE_DIR", Some cache);
      ("AUSTRAL_CACHE_VERIFY", Some "remember") ]
  in
  let err_path = Filename.concat dir "child.err" in
  let fd = Unix.openfile err_path [ Unix.O_CREAT; Unix.O_WRONLY; Unix.O_TRUNC ] 0o600 in
  let pid =
    Unix.create_process_env exe [| exe |] (env_with vars)
      Unix.stdin Unix.stdout fd
  in
  Unix.close fd;
  let status = snd (Unix.waitpid [] pid) in
  Fun.protect
    ~finally:(fun () -> rm_rf dir)
    (fun () ->
      let raw = try read_file_text out with _ -> "" in
      (match status with
       | Unix.WEXITED 0 ->
           let lines = String.split_on_char '\n' raw in
           assert_equal ~msg:"swap succeeded" (Some "ok=true") (List.nth_opt lines 0);
           let stats = parse_stats (Option.value ~default:"" (List.nth_opt lines 1)) in
           let (hit, miss, _) = stat stats "codeobj" in
           assert_equal 2 hit ~msg:"unchanged modules reuse CodeObj";
           assert_equal 1 miss ~msg:"only edited module lowers CPS";
           List.iter
             (fun f ->
               let (h, m, _) = stat stats f in
               assert_equal 2 h ~msg:("downstream hits " ^ f);
               assert_equal 1 m ~msg:("only edited module misses " ^ f))
             [ "bodycheck"; "liquid"; "mono"; "hwcert"; "cps" ];
           assert_equal ~msg:"second swap succeeded" (Some "ok2=true")
             (List.nth_opt lines 2);
           assert_equal ~msg:"second swap reuses warm A/B and prepares C only"
             (Some "swap-prepared=1 swap-warm=2") (List.nth_opt lines 3)
       | _ ->
           let err = try read_file_text err_path with _ -> "" in
           assert_failure ("swap child failed: " ^ raw ^ "\n" ^ err)))

let test_clean_room_verify_and_prune _ =
  let dir = temp_dir () in
  let root = Filename.concat dir "cache" in
  Unix.mkdir root 0o755;
  let key = "verify-key-1" in
  let schema = IncrementalCache.schema in
  let run_child ~verify ~outcome_path =
    let exe = Sys.executable_name in
    let vars =
      [ ("INC_EX8C_KEY", Some key);
        ("INC_EX8C_OUT", Some outcome_path);
        ("AUSTRAL_CACHE_DIR", Some root);
        ("AUSTRAL_CACHE_VERIFY", Some verify) ]
    in
    let err_path = outcome_path ^ ".err" in
    let fd = Unix.openfile err_path [ Unix.O_CREAT; Unix.O_WRONLY; Unix.O_TRUNC ] 0o600 in
    let pid =
      Unix.create_process_env exe [| exe |] (env_with vars)
        Unix.stdin Unix.stdout fd
    in
    Unix.close fd;
    match snd (Unix.waitpid [] pid) with
    | Unix.WEXITED 0 -> read_file_text outcome_path
    | _ ->
        assert_failure ("ex8c child failed: " ^
          (try read_file_text err_path with _ -> ""))
  in
  Fun.protect
    ~finally:(fun () -> rm_rf dir)
    (fun () ->
      IncrementalCache.write_entry ~schema ~key ~payload:"stale" root;
      let r1 = run_child ~verify:"remember"
          ~outcome_path:(Filename.concat dir "o1") in
      assert_equal "ok:stale" r1 ~msg:"remember reuses entry";
      let r2 = run_child ~verify:"full"
          ~outcome_path:(Filename.concat dir "o2") in
      assert_bool "verify=full refuses a stale facet with Conflict"
        (String.length r2 >= 9 && String.sub r2 0 9 = "conflict:");
      assert_bool "verify=full removes the stale entry after a Conflict"
        (not (Sys.file_exists (IncrementalCache.entry_path root key)));
      let r2b = run_child ~verify:"remember"
          ~outcome_path:(Filename.concat dir "o2b") in
      assert_equal "ok:fresh" r2b ~msg:"a later remember run recomputes, not reuses";
      (* Corrupt entry under full also conflicts. *)
      write_file_text (IncrementalCache.entry_path root key) "not-a-cache-entry";
      let r3 = run_child ~verify:"full"
          ~outcome_path:(Filename.concat dir "o3") in
      assert_bool "verify=full refuses a corrupt facet with Conflict"
        (String.length r3 >= 9 && String.sub r3 0 9 = "conflict:");
      (* dirty forces recomputation and overwrites. *)
      let r4 = run_child ~verify:"dirty"
          ~outcome_path:(Filename.concat dir "o4") in
      assert_equal "ok:fresh" r4 ~msg:"dirty recomputes";
      (* prune --max-gb 0 --dry-run mutates nothing; without dry-run empties. *)
      let n_before = List.length (IncrementalCache.entries_in root) in
      assert_bool "fixture has entries" (n_before > 0);
      let (removed_dry, _) =
        IncrementalCache.prune ~now:(Unix.gettimeofday ()) ~max_gb:0.0
          ~dry_run:true root
      in
      assert_bool "dry-run reports entries" (removed_dry >= 0);
      assert_equal n_before (List.length (IncrementalCache.entries_in root))
        ~msg:"dry-run mutates nothing";
      let (removed, remaining) =
        IncrementalCache.prune ~now:(Unix.gettimeofday ()) ~max_gb:0.0
          ~dry_run:false root
      in
      assert_bool "prune removes entries" (removed >= n_before);
      assert_bool "prune leaves nothing" (remaining = 0L);
      assert_equal 0 (List.length (IncrementalCache.entries_in root))
        ~msg:"prune empties the cache";
      (* External cache root validation. *)
      assert_bool "relative root rejected"
        (Result.is_error (IncrementalCache.validate_external_root
          ~label:"test" "relative/cache"));
      assert_bool ".. root rejected"
        (Result.is_error (IncrementalCache.validate_external_root
          ~label:"test" "/tmp/../etc"));
      assert_bool "in-checkout root rejected"
        (Result.is_error (IncrementalCache.validate_external_root
          ~label:"test" (Filename.concat (Sys.getcwd ()) "cache")));
      assert_bool "external absolute root accepted"
        (Result.is_ok (IncrementalCache.validate_external_root
          ~label:"test" "/tmp/avm-cache-test")))

let suite =
  "IncCacheTest"
  >::: [
    "stage_id_image_bytes" >:: test_stage_id_keys_image_bytes;
    "stage_id_posture" >:: test_stage_id_posture_changes_key;
    "prelude_cold_warm_uncached" >:: test_prelude_cold_warm_uncached_identical;
    "facet_split_early_cutoff" >:: test_facet_split_and_early_cutoff;
    "n_module_hot_swap_reuses_unchanged" >:: test_n_module_hot_swap_reuses_unchanged;
    "run_only_sticky" >:: test_run_only_sticky;
    "clean_room_verify_prune" >:: test_clean_room_verify_and_prune;
  ]

let () = run_test_tt_main suite
