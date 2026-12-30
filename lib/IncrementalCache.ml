(* IncrementalCache.ml — extended.md EX8a/EX8b/EX8c/EX8e.
   
   Content-addressed facet store for incremental compilation. Keys are computed
   with `EnvInventory.digest_fields` (length-framed, variant-tagged, EX7a);
   entries are written atomically through `<key>.tmp` + rename under an
   advisory lock and validated against their schema/key/digest on load.
   `Presence` observations are explicit (`Absent` / `Present digest`), and a
   facet marked run-only (an untracked read or a gap) is sticky and never
   persisted. *)

let schema = "austral.incremental-cache/1"

let digest_bytes (s : string) = Digestif.SHA256.(to_hex (digest_string s))

let env_flag name =
  match Sys.getenv_opt name with
  | Some v ->
      let v = String.trim v in
      if v = "" || v = "0" || String.lowercase_ascii v = "off" then None
      else Some v
  | None -> None

let env_is_disabled name =
  match Sys.getenv_opt name with
  | Some v ->
      let v = String.lowercase_ascii (String.trim v) in
      v = "0" || v = "off"
  | None -> false

(* ── roots ──────────────────────────────────────────────────────────────── *)

(* EX8c: explicit cache roots must be absolute, contain no `..` component, and
   must not live inside the current checkout (a committed cache directory in
   an untrusted tree is not trusted). *)
let path_components path = String.split_on_char '/' path

let has_parent_component path =
  List.exists (fun c -> c = "..") (path_components path)

let is_under ~root path =
  let root = if String.length root > 1 && root.[String.length root - 1] = '/' then
      String.sub root 0 (String.length root - 1) else root in
  path = root
  || (String.length path > String.length root
      && String.sub path 0 (String.length root) = root
      && path.[String.length root] = '/')

let validate_external_root ~label path =
  let path = String.trim path in
  if path = "" then Error (label ^ " is empty")
  else if Filename.is_relative path then
    Error (label ^ " must be an absolute path: " ^ path)
  else if has_parent_component path then
    Error (label ^ " must not contain '..': " ^ path)
  else
    let cwd = try Sys.getcwd () with Sys_error _ -> "/" in
    if is_under ~root:cwd path then
      Error (label ^ " must be outside the checkout: " ^ path)
    else Ok path

let default_xdg_cache () =
  let base =
    match Sys.getenv_opt "XDG_CACHE_HOME" with
    | Some d when String.trim d <> "" -> String.trim d
    | _ ->
        (match Sys.getenv_opt "HOME" with
         | Some h when String.trim h <> "" -> Filename.concat (String.trim h) ".cache"
         | _ -> Filename.concat (Filename.get_temp_dir_name ()) "austral-cache")
  in
  Filename.concat (Filename.concat base "austral") "cache"

(* EX8a: `AUSTRAL_STD_STORE` selects the prelude snapshot store. Unset uses
   the XDG cache location; `0`/`off` disables it. `AUSTRAL_CACHE_DIR`
   (EX8c, also `AUSTRAL_CACHE_ROOT` for compatibility) selects the wider
   incremental cache root when set. *)
let store_root ?(env_name = "AUSTRAL_STD_STORE") () : (string option, string) result =
  match env_flag env_name with
  | Some path -> Ok (Some path)
  | None ->
      if env_is_disabled env_name then Ok None
      else
        let base =
          match Sys.getenv_opt "XDG_CACHE_HOME" with
          | Some d when String.trim d <> "" -> d
          | _ ->
              (match Sys.getenv_opt "HOME" with
               | Some h when String.trim h <> "" -> Filename.concat h ".cache"
               | _ -> Filename.concat (Filename.get_temp_dir_name ()) "austral-cache")
        in
        Ok (Some (Filename.concat (Filename.concat base "austral") "std-store"))

let cache_root () : (string option, string) result =
  match Sys.getenv_opt "AUSTRAL_CACHE_DIR" with
  | Some raw when String.trim raw <> "" ->
      if env_is_disabled "AUSTRAL_CACHE_DIR" then Ok None
      else (match validate_external_root ~label:"AUSTRAL_CACHE_DIR" raw with
            | Ok p -> Ok (Some p)
            | Error _ as e -> e)
  | _ ->
      if env_is_disabled "AUSTRAL_STD_STORE" then Ok None
      else
        (match Sys.getenv_opt "AUSTRAL_CACHE_ROOT" with
         | Some raw when String.trim raw <> "" ->
             if env_is_disabled "AUSTRAL_CACHE_ROOT" then Ok None
             else (match validate_external_root ~label:"AUSTRAL_CACHE_ROOT" raw with
                   | Ok p -> Ok (Some p)
                   | Error _ as e -> e)
         | _ -> Ok (Some (default_xdg_cache ())))

let ensure_dir path =
  let rec make p =
    if p = "" || p = Filename.dirname p then ()
    else begin
      if not (Sys.file_exists p) then begin
        make (Filename.dirname p);
        (try Unix.mkdir p 0o755 with Unix.Unix_error (Unix.EEXIST, _, _) -> ())
      end
    end
  in
  make path

let entry_path root key =
  Filename.concat root (String.map (function '/' | '\\' -> '_' | c -> c) key)

(* ── entry format, validation and locked atomic write ──────────────────── *)

let encode_entry ~schema ~key ~payload =
  let digest = digest_bytes payload in
  Marshal.to_string
    (schema, key, digest, payload)
    [ Marshal.No_sharing ]

let decode_entry ~schema ~key (raw : string) : (string, string) result =
  try
    match Marshal.from_string raw 0 with
    | (s, k, d, payload) when s = schema && k = key ->
        let actual = digest_bytes payload in
        if actual = d then Ok payload
        else Error (Printf.sprintf "digest mismatch (recorded %s, actual %s)" d actual)
    | (s, k, _, _) ->
        Error (Printf.sprintf "header mismatch (schema=%s key=%s)" s k)
  with _ -> Error "unreadable cache entry"

type read_result =
  | Absent
  | Valid of string
  | Corrupt of string

let load_entry ~schema ~key (root : string) : read_result =
  let path = entry_path root key in
  if not (Sys.file_exists path) then Absent
  else
    try
      let ic = open_in_bin path in
      let n = in_channel_length ic in
      let raw = really_input_string ic n in
      close_in ic;
      match decode_entry ~schema ~key raw with
      | Ok payload -> Valid payload
      | Error msg -> Corrupt msg
    with Sys_error message -> Corrupt ("cannot read cache entry: " ^ message)

let read_entry ~schema ~key (root : string) : (string, string) result =
  match load_entry ~schema ~key root with
  | Valid payload -> Ok payload
  | Absent -> Error "absent"
  | Corrupt msg -> Error msg

let write_entry ~schema ~key ~payload (root : string) : unit =
  ensure_dir root;
  let path = entry_path root key in
  let lock_path = Filename.concat root ".cache.lock" in
  let lock_fd =
    Unix.openfile lock_path [ Unix.O_CREAT; Unix.O_RDWR ] 0o600
  in
  Fun.protect
    ~finally:(fun () ->
      (try Unix.lockf lock_fd Unix.F_ULOCK 0 with Unix.Unix_error _ -> ());
      Unix.close lock_fd)
    (fun () ->
      Unix.lockf lock_fd Unix.F_LOCK 0;
      let raw = encode_entry ~schema ~key ~payload in
      let tmp =
        Printf.sprintf "%s.tmp.%d.%d" path (Unix.getpid ())
          (int_of_float (Unix.gettimeofday () *. 1000.0) land 0xffffff)
      in
      let oc = open_out_bin tmp in
      (try
         output_string oc raw;
         close_out oc
       with exn ->
         (try close_out oc with _ -> ());
         (try Sys.remove tmp with _ -> ());
         raise exn);
      Sys.rename tmp path)

let with_entry ~schema ~key ~root ~compute : (string * string) =
  match read_entry ~schema ~key root with
  | Ok payload -> (payload, "hit")
  | Error _ ->
      let payload = compute () in
      write_entry ~schema ~key ~payload root;
      (payload, "miss")

let key_of_fields fields = EnvInventory.digest_fields (("schema", schema) :: fields)

(* ── EX8b: explicit presence, facets, sticky run-only and hit counters ─── *)

type presence =
  | Absent
  | Present of string

let presence_field (label : string) (p : presence) : (string * string) =
  (label,
   EnvInventory.frame_option label
     (match p with Absent -> None | Present digest -> Some digest))

let presence_digest (p : presence) : string =
  match p with
  | Absent -> EnvInventory.frame "presence" "absent"
  | Present d -> EnvInventory.frame "presence" ("present:" ^ d)

type facet =
  | Interface
  | BodyCheck
  | Liquid
  | Mono
  | HwCert
  | Cps
  | CodeObj

let facet_name = function
  | Interface -> "interface"
  | BodyCheck -> "bodycheck"
  | Liquid -> "liquid"
  | Mono -> "mono"
  | HwCert -> "hwcert"
  | Cps -> "cps"
  | CodeObj -> "codeobj"

let all_facets = [ Interface; BodyCheck; Liquid; Mono; HwCert; Cps; CodeObj ]

(* EX8c: `full` recomputes a hit and fails closed on any byte/verdict
   difference; `dirty` forces recomputation; default remembers. *)
type verify_mode = Remember | Verify | Dirty

let verify_mode () : verify_mode =
  match Sys.getenv_opt "AUSTRAL_CACHE_VERIFY" with
  | Some v ->
      (match String.lowercase_ascii (String.trim v) with
       | "full" | "verify" -> Verify
       | "dirty" -> Dirty
       | _ -> Remember)
  | None -> Remember

exception Conflict of string

let verify_label = function
  | Verify -> "full"
  | Dirty -> "dirty"
  | Remember -> "remember"

let counters : (string, int * int * int) Hashtbl.t = Hashtbl.create 32

let bump facet field =
  let name = facet_name facet in
  let (h, m, r) =
    match Hashtbl.find_opt counters name with
    | Some v -> v
    | None -> (0, 0, 0)
  in
  let next =
    match field with
    | `Hit -> (h + 1, m, r)
    | `Miss -> (h, m + 1, r)
    | `RunOnly -> (h, m, r + 1)
  in
  Hashtbl.replace counters name next

let reset_facet_counts () = Hashtbl.clear counters

let facet_counts facet =
  match Hashtbl.find_opt counters (facet_name facet) with
  | Some v -> v
  | None -> (0, 0, 0)

let total_counts () =
  List.fold_left
    (fun (h, m, r) facet ->
      let (h', m', r') = facet_counts facet in
      (h + h', m + m', r + r'))
    (0, 0, 0) all_facets

let stats_string () =
  String.concat " "
    (List.map
       (fun facet ->
         let (h, m, r) = facet_counts facet in
         Printf.sprintf "%s=hit:%d/miss:%d/runonly:%d"
           (facet_name facet) h m r)
       all_facets)

(* Sticky `RunOnly(Gap)` table: once a facet key is marked run-only it is
   never read from or written to the persistent store. *)
let run_only_keys : (string, string) Hashtbl.t = Hashtbl.create 32

let run_only_id facet key = facet_name facet ^ ":" ^ key

let mark_untracked_read ~(facet : facet) ~(key : string) ~(reason : string) : unit =
  Hashtbl.replace run_only_keys (run_only_id facet key) reason

let clear_run_only () = Hashtbl.clear run_only_keys

let is_run_only ~(facet : facet) ~(key : string) : bool =
  Hashtbl.mem run_only_keys (run_only_id facet key)

let record_run_only ~facet ~key =
  let reason =
    match Hashtbl.find_opt run_only_keys (run_only_id facet key) with
    | Some r -> r
    | None -> "gap"
  in
  bump facet `RunOnly;
  reason

(* A cached facet computation under EX8c posture. The payload is the facet's
   serialized product; `compute` returns the freshly computed bytes. *)
let cached_facet ~(facet : facet) ~(key : string) ~(compute : unit -> string)
    : string =
  if is_run_only ~facet ~key then begin
    ignore (record_run_only ~facet ~key);
    compute ()
  end else
    match cache_root () with
    | Error msg ->
        (* An unsafe/relative cache root is a clean-room error, not a
           silent fallback. *)
        raise (Conflict (msg))
    | Ok None ->
        bump facet `Miss;
        compute ()
    | Ok (Some root) ->
        (match verify_mode () with
         | Dirty ->
             let payload = compute () in
             (try
                write_entry ~schema ~key ~payload root;
                bump facet `Miss
              with _ -> bump facet `Miss);
             payload
         | Verify ->
             (match load_entry ~schema ~key root with
              | Absent ->
                  let payload = compute () in
                  (try write_entry ~schema ~key ~payload root
                   with _ -> ());
                  bump facet `Miss;
                  payload
              | Corrupt msg ->
                  raise (Conflict
                    (Printf.sprintf "cache entry for %s is corrupt: %s"
                       (facet_name facet) msg))
              | Valid cached ->
                  let fresh =
                    try compute ()
                    with exn ->
                      (try Sys.remove (entry_path root key) with _ -> ());
                      raise exn
                  in
                  if fresh <> cached then begin
                    (* A failed full verification must not leave the stale
                       entry in place: the next default run would reuse it. *)
                    (try Sys.remove (entry_path root key) with _ -> ());
                    raise (Conflict
                      (Printf.sprintf
                         "cache verify=full: %s facet differs from cached entry (%s)"
                         (facet_name facet) key))
                  end;
                  bump facet `Hit;
                  cached)
         | Remember ->
             (match load_entry ~schema ~key root with
              | Valid payload ->
                  bump facet `Hit;
                  payload
              | Corrupt _ | Absent ->
                  let payload = compute () in
                  (try
                     write_entry ~schema ~key ~payload root;
                     bump facet `Miss
                   with _ -> bump facet `Miss);
                  payload))

(* ── EX8b: per-module interface registry and source observations ───────── *)

let module_interfaces : (string, string) Hashtbl.t = Hashtbl.create 64

let register_module_interface ~(module_name : string) ~(digest : string) : unit =
  Hashtbl.replace module_interfaces module_name digest

let module_interface_presence (module_name : string) : presence =
  match Hashtbl.find_opt module_interfaces module_name with
  | Some d when d <> "" -> Present d
  | _ -> Absent

let clear_module_interfaces () = Hashtbl.clear module_interfaces

(* ── EX8c: pruning ─────────────────────────────────────────────────────── *)

let entries_in root =
  if not (Sys.file_exists root) then []
  else
    let names = try Sys.readdir root |> Array.to_list with Sys_error _ -> [] in
    List.filter_map
      (fun name ->
        if name = ".cache.lock" || String.length name > 4
           && Filename.check_suffix name ".lock"
        then None
        else
          let path = Filename.concat root name in
          try
            let st = Unix.lstat path in
            if st.Unix.st_kind = Unix.S_REG then Some (path, st) else None
          with Unix.Unix_error _ -> None)
      names

let prune_by_age ~(now : float) (root : string) : int =
  let days =
    match Sys.getenv_opt "AUSTRAL_CACHE_MAX_AGE_DAYS" with
    | Some v -> (match int_of_string_opt (String.trim v) with Some n when n > 0 -> n | _ -> 0)
    | None -> 0
  in
  if days = 0 then 0
  else
    let cutoff = now -. float_of_int days *. 86400.0 in
    let removed = ref 0 in
    List.iter
      (fun (path, st) ->
        if st.Unix.st_mtime < cutoff then begin
          (try Sys.remove path; incr removed with Sys_error _ -> ())
        end)
      (entries_in root);
    !removed

(* `austral cache prune --max-gb N`: remove oldest entries until total size is
   under N GiB. `max_gb <= 0` removes every entry. `dry_run` mutates nothing
   and returns what would be removed. *)
let prune ~(now : float) ?(max_gb : float option) ?(dry_run = false)
    (root : string) : (int * int64) =
  let removed_age = if not dry_run then prune_by_age ~now root else 0 in
  let entries = entries_in root in
  let total = List.fold_left (fun acc (_, st) -> Int64.add acc (Int64.of_int st.Unix.st_size)) 0L entries in
  match max_gb with
  | None -> (removed_age, total)
  | Some gb ->
      let limit =
        if gb <= 0.0 then 0L
        else Int64.of_float (gb *. 1024.0 *. 1024.0 *. 1024.0)
      in
      let need_remove = total > limit in
      if not need_remove then (removed_age, total)
      else
        let sorted =
          List.sort
            (fun (_, a) (_, b) -> compare a.Unix.st_mtime b.Unix.st_mtime)
            entries
        in
        let cur = ref total in
        let removed = ref removed_age in
        List.iter
          (fun (path, st) ->
            if !cur > limit then begin
              let size = Int64.of_int st.Unix.st_size in
              if not dry_run then (try Sys.remove path with Sys_error _ -> ());
              cur := Int64.sub !cur size;
              incr removed
            end)
          sorted;
        if dry_run then (!removed, total) else (!removed, !cur)

let describe () =
  match store_root () with
  | Ok None -> "disabled"
  | Ok (Some dir) -> dir
  | Error msg -> "error: " ^ msg
