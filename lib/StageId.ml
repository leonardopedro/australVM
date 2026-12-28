(* StageId.ml — extended.md EX8a.
   
   The identity of the compiler stage that produced a cached product. It is
   derived from the compiler executable's bytes (never a magic version
   constant) and the audited environment posture from `EnvInventory` (EX7a).
   If the executable cannot be read or is empty, the result is an explicit
   `Error "StageUnknown: ..."`: callers must fail closed and skip the cache
   rather than reuse a product whose producer is unknown. *)

let digest_bytes (s : string) : string =
  Digestif.SHA256.(to_hex (digest_string s))

let read_executable_bytes () : (string, string) result =
  let path =
    if Sys.file_exists "/proc/self/exe" then "/proc/self/exe"
    else Sys.executable_name
  in
  try
    let ic = open_in_bin path in
    let n = in_channel_length ic in
    let bytes = really_input_string ic n in
    close_in ic;
    if n <= 0 then
      Error ("StageUnknown: compiler executable is empty: " ^ path)
    else Ok bytes
  with Sys_error message ->
    Error ("StageUnknown: cannot read compiler executable " ^ path ^ ": " ^ message)

(* Cache control knobs choose where and how entries are checked, not what the
   compiler produces. Hashing them would make a `remember` compile and a `full`
   verify look at different keys, so a planted/corrupt entry could never be
   reached by the clean-room check, and moving the cache root would invalidate
   every product. They stay in EnvInventory (they are audited env reads) but
   are excluded from the stage posture. *)
let cache_control_names =
  [ "AUSTRAL_CACHE_DIR";
    "AUSTRAL_CACHE_MAX_AGE_DAYS";
    "AUSTRAL_CACHE_ROOT";
    "AUSTRAL_CACHE_VERIFY";
    "AUSTRAL_NO_TEST_CACHE";
    "AUSTRAL_STD_STORE" ]

let posture_fields () : (string * string) list =
  List.filter
    (fun (e : EnvInventory.entry) ->
      not (List.mem e.env_name cache_control_names))
    EnvInventory.all
  |> List.map (fun (e : EnvInventory.entry) ->
         let value =
           match Sys.getenv_opt e.env_name with
           | Some v -> EnvInventory.frame_option "env" (Some v)
           | None -> EnvInventory.frame_option "env" None
         in
         (e.env_name, value))

let key_for_image ?(extra : (string * string) list = [])
    ~(image_bytes : string) () : (string, string) result =
  if String.length image_bytes = 0 then
    Error "StageUnknown: compiler image is empty"
  else
    let fields =
      ("schema", "austral.stage-id/1")
      :: ("image", digest_bytes image_bytes)
      :: List.map (fun (k, v) -> ("extra:" ^ k, v)) extra
      @ posture_fields ()
      @ [ ("encoding", "length-framed-variant-tagged") ]
    in
    Ok (EnvInventory.digest_fields fields)

let key ?extra () : (string, string) result =
  match read_executable_bytes () with
  | Error _ as e -> e
  | Ok bytes -> key_for_image ?extra ~image_bytes:bytes ()

let key_with_posture ?(extra : (string * string) list = []) ()
    : (string, string) result =
  key ~extra ()

let image_digest () : (string, string) result =
  match read_executable_bytes () with
  | Error _ as e -> e
  | Ok bytes -> Ok (digest_bytes bytes)
