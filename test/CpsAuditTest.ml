(*************************************************************************)
(* CpsAuditTest — PLAN_lfi.md L2.1.                                      *)
(*                                                                       *)
(* The gate has two halves and both are tested here:                     *)
(*   - `Cps_gate.gate` is the extracted Why3 decision, checked on the    *)
(*     four shapes that make its contract non-vacuous (empty set,        *)
(*     forbidden present, allowed present, allowed plus unlisted);       *)
(*   - `Cps_audit.check` classifies names and walks the IR, checked on   *)
(*     nested bodies, internal calls, builtins, and the allowlist mode.  *)
(* A test that only exercised the deny-list would pass with the Why3     *)
(* decision replaced by `0`; the empty/forbidden cases are what make the *)
(* extraction load-bearing.                                             *)
(*************************************************************************)

open OUnit2
open CpsGen

let fn name body = { name; params = []; return_type = I64; body }
let call name = Return (App (name, []))

let assert_error ~contains = function
  | Ok _ -> assert_failure "expected a refusal, got admission"
  | Error msg ->
      assert_bool
        (Printf.sprintf "diagnostic %S must contain %S" msg contains)
        (let re = Str.regexp_string contains in
         (try ignore (Str.search_forward re msg 0); true
          with Not_found -> false))

(* ── the extracted decision ───────────────────────────────────────────── *)

let test_gate_admits_the_empty_set _ =
  assert_equal 0 (Cps_gate.gate [] [] [])

let test_gate_refuses_a_forbidden_symbol _ =
  assert_equal 1 (Cps_gate.gate [] [0] [0]);
  (* A forbidden symbol is refused even when it is also allowed: the
     conjunction in the contract is not a union. *)
  assert_equal 1 (Cps_gate.gate [0] [0] [0])

let test_gate_refuses_an_unlisted_symbol _ =
  assert_equal 1 (Cps_gate.gate [0] [] [0; 1])

let test_gate_admits_when_every_symbol_is_listed _ =
  assert_equal 0 (Cps_gate.gate [0; 1] [2] [1; 0])

(* ── the walk and the classification ──────────────────────────────────── *)

let test_internal_calls_are_admitted _ =
  let funcs =
    [ fn "run" (Return (App ("helper", [IntLit 1L])));
      fn "helper" (Return (IntLit 1L)) ]
  in
  match Cps_audit.check ~module_name:"m" funcs with
  | Error msg -> assert_failure ("internal call refused: " ^ msg)
  | Ok report ->
      (* One call site: `run` calls `helper`; `helper`'s body is a literal. *)
      assert_equal 1 report.calls;
      assert_equal [ "helper" ] report.callees

let test_forbidden_symbol_is_refused_wherever_it_is_nested _ =
  let funcs =
    [ fn "run"
        (While (BoolLit true,
                If (CmpEq (IntLit 1L, IntLit 1L),
                    Return (App ("clock_gettime", [])),
                    Skip))) ]
  in
  match Cps_audit.check ~module_name:"m" funcs with
  | Ok _ -> assert_failure "a nested clock_gettime call must be refused"
  | Error msg ->
      assert_bool "names the symbol" (Str.string_match (Str.regexp ".*clock_gettime.*") msg 0);
      assert_bool "names the function"
        (Str.string_match (Str.regexp ".*function 'run'.*") msg 0);
      assert_bool "is LFI-2001"
        (Str.string_match (Str.regexp ".*LFI-2001.*") msg 0)

(* L5: the table is load-bearing per *name*. Until this test, `clock_gettime`
   was the only entry any test exercised, so dropping `svc` — the entry the
   plan cites for "a forbidden name with no ISA flag behind it" — or
   special-casing a name in the classifier would have left the suite green.
   The loop walks the policy's own table, so it cannot drift from it; the two
   `List.mem` checks pin that the names the plan quotes are still in it, which
   a loop over the table alone would not notice. *)
let contains hay needle =
  try ignore (Str.search_forward (Str.regexp_string needle) hay 0); true
  with Not_found -> false

let test_every_forbidden_name_in_the_table_is_refused _ =
  let policy = Cps_audit.default_policy () in
  let table = policy.forbidden in
  assert_bool "svc is in the forbidden table" (List.mem "svc" table);
  assert_bool "clock_gettime is in the forbidden table"
    (List.mem "clock_gettime" table);
  List.iter
    (fun sym ->
      match Cps_audit.check ~module_name:"m" [ fn "run" (call sym) ] with
      | Ok _ -> assert_failure (Printf.sprintf "%S was admitted" sym)
      | Error msg ->
          assert_bool (Printf.sprintf "%S is LFI-2001" sym)
            (contains msg "LFI-2001");
          assert_bool (Printf.sprintf "the diagnostic names %S" sym)
            (contains msg sym))
    table

let test_an_unlisted_host_name_is_admitted _ =
  (* The other direction: the loop above would also hold for a gate that
     refused every external name. `uk_version` is ordinary and outside the
     table, so deny-list mode has to admit it. *)
  match Cps_audit.check ~module_name:"m" [ fn "run" (call "uk_version") ] with
  | Ok _ -> ()
  | Error msg -> assert_failure ("an unlisted name was refused: " ^ msg)

let test_allowlist_mode_refuses_an_unlisted_call _ =
  let policy = { Cps_audit.allow = Some [ "uk_version" ]; forbidden = [] } in
  assert_error ~contains:"LFI-2002"
    (Cps_audit.check ~policy ~module_name:"m"
       [ fn "run" (Return (App ("uk_evolve", []))) ])

let test_allowlist_mode_admits_a_listed_call _ =
  let policy = { Cps_audit.allow = Some [ "uk_version" ]; forbidden = [] } in
  match
    Cps_audit.check ~policy ~module_name:"m"
      [ fn "run" (Return (App ("uk_version", []))) ]
  with
  | Error msg -> assert_failure ("listed call refused: " ^ msg)
  | Ok _ -> ()

let test_builtins_are_admitted_in_allowlist_mode _ =
  (* `__record_new` is lowered to allocation by the bridge, not resolved as
     a host import, so an allowlist has to admit it without naming it. *)
  let policy = { Cps_audit.allow = Some []; forbidden = [] } in
  match
    Cps_audit.check ~policy ~module_name:"m"
      [ fn "run" (Return (App ("__record_new", [IntLit 16L; IntLit 7L]))) ]
  with
  | Error msg -> assert_failure ("builtin refused: " ^ msg)
  | Ok _ -> ()

let test_address_of_a_module_function_is_reported _ =
  let funcs =
    [ fn "run" (Return (Var "helper"));
      fn "helper" (Return (IntLit 1L)) ]
  in
  match Cps_audit.check ~module_name:"m" funcs with
  | Error msg -> assert_failure ("address-of refused: " ^ msg)
  | Ok report -> assert_equal [ "helper" ] report.address_taken

(* ── L3: the front end's sandbox lowering shapes ───────────────────── *)
(* These are the exact rewrites `Compiler_cps` applies when
   `AVM_LFI_SANDBOX=1`; testing the pure forms keeps the mapping visible
   and default-off byte-identity obvious. *)
let test_sandbox_lowering_shapes _ =
  let p = Var "p" in
  let one = IntLit 1L in
  assert_equal (Deref p) (Compiler_cps.deref_expr ~sandbox:false p);
  assert_equal
    (App ("__sandbox_load", [ p ]))
    (Compiler_cps.deref_expr ~sandbox:true p);
  assert_equal (Store (p, one)) (Compiler_cps.store_stmt ~sandbox:false p one);
  assert_equal
    (Discard (App ("__sandbox_store", [ p; one ])))
    (Compiler_cps.store_stmt ~sandbox:true p one);
  assert_equal
    (App ("__slot_get", [ p; IntLit 8L ]))
    (Compiler_cps.slot_load_expr ~sandbox:false p (IntLit 8L));
  assert_equal
    (App ("__sandbox_load", [ Add (p, IntLit 8L) ]))
    (Compiler_cps.slot_load_expr ~sandbox:true p (IntLit 8L));
  (* The address-producing form is not a load: the sandbox rewrites it to a
     clamped address, never to `__sandbox_load` (which would yield the field's
     value). Leaving it as `__ptr_slot_get` under the sandbox was the raw
     address a hosted module could carry past its enclosing dereference. *)
  assert_equal
    (App ("__ptr_slot_get", [ p; IntLit 8L ]))
    (Compiler_cps.ptr_slot_addr_expr ~sandbox:false p (IntLit 8L));
  assert_equal
    (App ("__sandbox_addr", [ Add (p, IntLit 8L) ]))
    (Compiler_cps.ptr_slot_addr_expr ~sandbox:true p (IntLit 8L))

(* L3: a span index is `s.data + k * sizeof(T)`, not a symbol no backend
   defines. The data word load is what the sandbox rewrites (`__slot_get` →
   `__sandbox_load`), so both halves are visible here: the shapes differ
   exactly the way every other load's do, and the byte stride comes from the
   element type (8-bit → 2 bytes for index 2, 64-bit → index * 8). *)
let test_span_index_lowering_shapes _ =
  let s = Var "s" in
  let i64_elem = MonoType.MonoInteger (Type.Signed, Type.Width64) in
  let i8_elem = MonoType.MonoInteger (Type.Signed, Type.Width8) in
  assert_equal
    (Add (App ("__slot_get", [ s; IntLit 0L ]), IntLit 2L))
    (Compiler_cps.span_element_addr ~sandbox:false s (IntLit 2L) i8_elem);
  assert_equal
    (Add (App ("__sandbox_load", [ Add (s, IntLit 0L) ]), IntLit 2L))
    (Compiler_cps.span_element_addr ~sandbox:true s (IntLit 2L) i8_elem);
  (* A non-literal index keeps the multiply, so the stride is measured rather
     than folded. *)
  assert_equal
    (Add
       (App ("__slot_get", [ s; IntLit 0L ]),
        Mul (Var "k", IntLit 8L)))
    (Compiler_cps.span_element_addr ~sandbox:false s (Var "k") i64_elem)

let suite =
  "cps_audit"
  >::: [
         "gate admits the empty set" >:: test_gate_admits_the_empty_set;
         "gate refuses a forbidden symbol" >:: test_gate_refuses_a_forbidden_symbol;
         "gate refuses an unlisted symbol" >:: test_gate_refuses_an_unlisted_symbol;
         "gate admits a fully listed set" >:: test_gate_admits_when_every_symbol_is_listed;
         "internal calls are admitted" >:: test_internal_calls_are_admitted;
         "a nested forbidden call is refused"
         >:: test_forbidden_symbol_is_refused_wherever_it_is_nested;
         "every forbidden name in the table is refused"
         >:: test_every_forbidden_name_in_the_table_is_refused;
         "an unlisted host name is admitted in deny-list mode"
         >:: test_an_unlisted_host_name_is_admitted;
         "allowlist refuses an unlisted call"
         >:: test_allowlist_mode_refuses_an_unlisted_call;
         "allowlist admits a listed call"
         >:: test_allowlist_mode_admits_a_listed_call;
         "allowlist admits builtins"
         >:: test_builtins_are_admitted_in_allowlist_mode;
         "address-of is reported" >:: test_address_of_a_module_function_is_reported;
         "sandbox lowering shapes" >:: test_sandbox_lowering_shapes;
         "span index lowering shapes" >:: test_span_index_lowering_shapes;
       ]

let () = run_test_tt_main suite
