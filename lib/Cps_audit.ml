(*
   PLAN_lfi.md L2.1 — the CPS admission gate.

   The front end emits CPS IR (`CpsGen.function_def`), and every path that
   turns that IR into something executable must first answer one question:
   *can this module reach a host entry point the deployment does not admit?*

   Two properties are enforced here:

     LFI-2001  a call to a forbidden host symbol (raw clock, syscall,
               thread, mapping, or I/O primitive) is refused;
     LFI-2002  in allowlist mode, a call to a symbol the deployment did not
               name is refused.

   The *decision* is not implemented in this file. `Cps_gate.gate` is the
   OCaml extracted from `lib/why3_plugin/cps_gate.mlw`, where the contract
   "0 iff every symbol is allowed and none is forbidden" is proved. This
   module only classifies names into those two id sets and walks the IR.
   That split is the point: the security-relevant arithmetic is proved, and
   the name table is visible enough to review.

   ## Why `defined` names are exempt

   The bridge resolves a call by checking the module's own function table
   first (`cps.rs::emit_expr`, `name_map` before `import_map`). A guest that
   names a function `time` therefore calls *its own* function, not the libc
   symbol; refusing it would be a false positive, and exempting it is not a
   hole because the same name cannot also resolve to the host import. Only
   unresolvable names — the ones that become external imports — are gated.

   ## What this does not do

   It does not inspect memory operands, indirect branch targets, or fuel;
   those are L2/L3 in the plan and live in the bridge, where the CLIF is
   actually built. This pass closes the capability half of the gate.
*)

(* Number of `App` nodes seen, including nested ones. *)
type report = {
  calls : int;
  (* Distinct callee names, sorted. *)
  callees : string list;
  (* Distinct functions whose address is taken as a value (`Var` naming a
     module function), sorted. This is the only function-pointer surface the
     current lowering has (`func_addr`). *)
  address_taken : string list;
  (* `(function, symbol)` pairs refused by a policy. Empty on success. *)
  refused : (string * string) list;
}

type policy = {
  (* `None` is deny-list mode (the default): every name is admitted except
     the forbidden table. `Some names` is allowlist mode: only those names,
     the module's own functions and its built-in intrinsics are admitted. *)
  allow : string list option;
  (* Exact symbol names that are forbidden in either mode. *)
  forbidden : string list;
}

(* Raw host entry points a sandboxed module must never reach. The list is
   deliberately about *names*, not prefixes: an `au_*` trampoline that
   internally writes to stdout is an admitted runtime primitive, while a
   direct `write` import is not. Kernel symbols (`uk_*`/`uz_*`) are gated by
   the manifest engine instead (`auth.rs`), and tier-1 `rs_*` imports by the
   same grant list; this table is the ambient-authority floor beneath both. *)
let forbidden_symbols = [
  (* clocks and timers — a guest must not build a clock out of the host's *)
  "clock"; "clock_gettime"; "clock_gettime64"; "clock_getres";
  "gettimeofday"; "time"; "timespec_get";
  "nanosleep"; "clock_nanosleep"; "usleep"; "sleep";
  (* architectural counters *)
  "cntvct_el0"; "pmccntr_el0";
  (* syscalls and process control *)
  "svc"; "__svc"; "syscall"; "__syscall"; "prctl"; "seccomp";
  (* threads — synthetic concurrency is a timer side channel *)
  "clone"; "fork"; "vfork"; "pthread_create"; "thrd_create";
  (* address-space control — the arena is the host's to map *)
  "mmap"; "mmap64"; "munmap"; "mprotect"; "mremap"; "brk"; "sbrk";
  (* raw I/O and sockets *)
  "open"; "open64"; "openat"; "creat"; "close";
  "read"; "write"; "pread"; "pwrite"; "readv"; "writev";
  "socket"; "connect"; "bind"; "listen"; "accept"; "accept4";
  "ioctl"; "fcntl";
]

let default_policy () = { allow = None; forbidden = forbidden_symbols }

(* `AVM_LFI_ALLOW` (colon-separated) opts into allowlist mode;
   `AVM_LFI_DENY` (colon-separated) adds names to the forbidden table. Both
   are read once per check so a deployment can tighten a running host
   without recompiling the front end. *)
let split_colon s =
  String.split_on_char ':' s
  |> List.map String.trim
  |> List.filter (fun s -> s <> "")

let policy_from_env () =
  let base = default_policy () in
  let forbidden =
    match Sys.getenv_opt "AVM_LFI_DENY" with
    | None -> base.forbidden
    | Some s -> base.forbidden @ split_colon s
  in
  let allow =
    match Sys.getenv_opt "AVM_LFI_ALLOW" with
    | Some s when String.trim s <> "" -> Some (split_colon s)
    | _ -> base.allow
  in
  { allow; forbidden }

let rec expr_calls acc = function
  | CpsGen.App (name, args) ->
      List.fold_left expr_calls (name :: acc) args
  | CpsGen.Deref e -> expr_calls acc e
  | CpsGen.CmpLt (a, b)
  | CpsGen.CmpGt (a, b)
  | CpsGen.CmpLte (a, b)
  | CpsGen.CmpGte (a, b)
  | CpsGen.CmpEq (a, b)
  | CpsGen.CmpNeq (a, b)
  | CpsGen.And (a, b)
  | CpsGen.Or (a, b)
  | CpsGen.Add (a, b)
  | CpsGen.Sub (a, b)
  | CpsGen.Mul (a, b)
  | CpsGen.Div (a, b) ->
      expr_calls (expr_calls acc a) b
  | CpsGen.Not e -> expr_calls acc e
  | CpsGen.IntLit _ | CpsGen.BoolLit _ | CpsGen.FloatLit _
  | CpsGen.FloatLit32 _ | CpsGen.StringLit _ | CpsGen.Var _ ->
      acc

let rec stmt_calls acc = function
  | CpsGen.Skip -> acc
  | CpsGen.Let (_, e, body) -> stmt_calls (expr_calls acc e) body
  | CpsGen.Assign (_, e) -> expr_calls acc e
  | CpsGen.Store (a, b) -> expr_calls (expr_calls acc a) b
  | CpsGen.If (c, t, e) ->
      stmt_calls (stmt_calls (expr_calls acc c) t) e
  | CpsGen.While (c, body) -> stmt_calls (expr_calls acc c) body
  | CpsGen.Match (scrutinee, cases, default) ->
      let acc = expr_calls acc scrutinee in
      let acc = List.fold_left (fun a (_, s) -> stmt_calls a s) acc cases in
      stmt_calls acc default
  | CpsGen.Block (a, b) -> stmt_calls (stmt_calls acc a) b
  | CpsGen.Discard e -> expr_calls acc e
  | CpsGen.Return e -> expr_calls acc e

(* A `Var` that names a module function is its address being taken; the JIT
   lowers it with `func_addr`. Locals shadow function names in the bridge,
   so a same-named parameter is not counted. *)
let rec expr_vars acc = function
  | CpsGen.Var name -> name :: acc
  | CpsGen.App (_, args) -> List.fold_left expr_vars acc args
  | CpsGen.Deref e -> expr_vars acc e
  | CpsGen.CmpLt (a, b)
  | CpsGen.CmpGt (a, b)
  | CpsGen.CmpLte (a, b)
  | CpsGen.CmpGte (a, b)
  | CpsGen.CmpEq (a, b)
  | CpsGen.CmpNeq (a, b)
  | CpsGen.And (a, b)
  | CpsGen.Or (a, b)
  | CpsGen.Add (a, b)
  | CpsGen.Sub (a, b)
  | CpsGen.Mul (a, b)
  | CpsGen.Div (a, b) ->
      expr_vars (expr_vars acc a) b
  | CpsGen.Not e -> expr_vars acc e
  | CpsGen.IntLit _ | CpsGen.BoolLit _ | CpsGen.FloatLit _
  | CpsGen.FloatLit32 _ | CpsGen.StringLit _ ->
      acc

let rec stmt_vars acc = function
  | CpsGen.Skip -> acc
  | CpsGen.Let (_, e, body) -> stmt_vars (expr_vars acc e) body
  | CpsGen.Assign (_, e) -> expr_vars acc e
  | CpsGen.Store (a, b) -> expr_vars (expr_vars acc a) b
  | CpsGen.If (c, t, e) -> stmt_vars (stmt_vars (expr_vars acc c) t) e
  | CpsGen.While (c, body) -> stmt_vars (expr_vars acc c) body
  | CpsGen.Match (s, cases, default) ->
      let acc = expr_vars acc s in
      let acc = List.fold_left (fun a (_, b) -> stmt_vars a b) acc cases in
      stmt_vars acc default
  | CpsGen.Block (a, b) -> stmt_vars (stmt_vars acc a) b
  | CpsGen.Discard e -> expr_vars acc e
  | CpsGen.Return e -> expr_vars acc e

(* A stable id per symbol: the extracted gate works on `int list`, and the
   ordering only has to be consistent within one check. *)
let ids_of symbols =
  let tbl = Hashtbl.create 32 in
  let next = ref 0 in
  List.map
    (fun name ->
      match Hashtbl.find_opt tbl name with
      | Some id -> id
      | None ->
          let id = !next in
          incr next;
          Hashtbl.add tbl name id;
          id)
    symbols

let builtin name =
  let starts prefix =
    String.length name >= String.length prefix
    && String.sub name 0 (String.length prefix) = prefix
  in
  starts "__" || starts "au_"

let dedup_sort xs = List.sort_uniq String.compare xs

let admitted ~(policy : policy) ~defined symbol =
  let is_allowed =
    match policy.allow with
    | None -> true
    | Some names ->
        List.mem symbol names || List.mem symbol defined || builtin symbol
  in
  is_allowed && not (List.mem symbol policy.forbidden)

let dedup_sort_pairs xs =
  List.sort_uniq
    (fun (a, b) (c, d) ->
      match String.compare a c with 0 -> String.compare b d | n -> n)
    xs

(* Check every function. `defined` is the set of function names the module
   itself exports; those are internal no matter what the policy says. The
   default policy reads the environment here (not at module load), so a
   deployment can tighten `AVM_LFI_ALLOW`/`AVM_LFI_DENY` per compile. *)
let check ?(policy = policy_from_env ()) ?(module_name = "") funcs =
  let defined = List.map (fun (f : CpsGen.function_def) -> f.CpsGen.name) funcs in
  let calls = ref [] in
  let vars = ref [] in
  List.iter
    (fun (f : CpsGen.function_def) ->
      calls := stmt_calls !calls f.CpsGen.body;
      vars := stmt_vars !vars f.CpsGen.body)
    funcs;
  let calls = List.rev !calls in
  let vars = List.rev !vars in
  let callees = dedup_sort calls in
  let address_taken =
    dedup_sort (List.filter (fun n -> List.mem n defined) vars)
  in
  (* Per-function refused list, so a diagnostic names the function whose
     body actually contains the call. Re-walking is cheap and keeps the walk
     functions reusable. *)
  let refused =
    List.concat_map
      (fun (f : CpsGen.function_def) ->
        let names = List.rev (stmt_calls [] f.CpsGen.body) in
        dedup_sort names
        |> List.filter (fun n -> not (List.mem n defined))
        |> List.filter (fun n -> not (admitted ~policy ~defined n))
        |> List.map (fun n -> (f.CpsGen.name, n)))
      funcs
  in
  (* The Why3-extracted decision, over the same sets. This is the proved
     contract; the `refused` list above only produces the diagnostics. *)
  let symbols =
    dedup_sort
      (List.filter (fun n -> not (List.mem n defined)) (callees @ address_taken))
  in
  let ids = ids_of symbols in
  let allowed_ids =
    List.filter_map
      (fun (name, id) ->
        if admitted ~policy ~defined name then Some id else None)
      (List.combine symbols ids)
  in
  let forbidden_ids =
    List.filter_map
      (fun (name, id) -> if List.mem name policy.forbidden then Some id else None)
      (List.combine symbols ids)
  in
  let verdict = Cps_gate.gate allowed_ids forbidden_ids ids in
  let report =
    {
      calls = List.length calls;
      callees;
      address_taken;
      refused = dedup_sort_pairs refused;
    }
  in
  if verdict = 0 && refused = [] then Ok report
  else
    let where = if module_name = "" then "<unnamed module>" else module_name in
    let lines =
      List.map
        (fun (fn, sym) ->
          if List.mem sym policy.forbidden then
            Printf.sprintf
              "LFI-2001: %s: function '%s' calls forbidden host symbol '%s' \
               (raw clocks, syscalls, threads, mappings and I/O are not \
               reachable from sandboxed code)"
              where fn sym
          else
            Printf.sprintf
              "LFI-2002: %s: function '%s' calls '%s', which is not in the \
               deployment allowlist (AVM_LFI_ALLOW)"
              where fn sym)
        report.refused
    in
    Error (String.concat "\n" (dedup_sort lines))

(** [`enforce`] is the seam the compiler calls: it raises on a refusal so a
    caller that forgets to inspect a result cannot execute the module. *)
let enforce ?policy ?module_name funcs =
  match check ?policy ?module_name funcs with
  | Ok _ -> ()
  | Error msg -> failwith msg

let summary (r : report) =
  Printf.sprintf "%d call(s), %d distinct callee(s), %d address-of"
    r.calls (List.length r.callees) (List.length r.address_taken)
