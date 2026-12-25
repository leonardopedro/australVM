(*
   The `for` loop's endpoint is part of the language specification: Austral's
   `for i from A to B` executes `B - A + 1` times, and the C renderer emits
   `i <= B` (`CRenderer.CFor`). This lowering used to emit `CmpLt`, so the CPS
   backend ran one iteration fewer and `for i from 0 to 0` did nothing.

   These tests pin the relation on the emitted CPS, both from a hand-built
   monomorphic statement and from real Austral source, so the endpoint cannot
   drift back to the exclusive one without a red suite.
*)

open OUnit2

let source_module ~name functions =
  let aum =
    Printf.sprintf "module body %s is\n" name
    ^ String.concat "" (List.map (fun body -> "    " ^ body ^ "\n") functions)
    ^ "end module body.\n"
  in
  let env = Compiler.cenv Compiler.empty_compiler in
  let source =
    Compiler.BodyModuleSource { body_filename = name ^ ".aum"; body_code = aum }
  in
  match Compiler.prepare_module env source with
  | (_, p) -> (p.Compiler.prepared_env, p.Compiler.prepared_mono)
  | exception Error.Austral_error e ->
     assert_failure
       ("loop fixture failed the frontend:\n" ^ Error.render_error_to_plain e)

(* UL5's producer writes one rows file per module. `AUSTRAL_REFINEMENT_ROWS_DIR`
   is the directory (the gate's own `AUSTRAL_REFINEMENT_ROWS` names a single
   file), so a suite run refreshes every module's rows at once instead of the
   last test to run overwriting the others. *)
let write_rows json module_name =
  match Sys.getenv_opt "AUSTRAL_REFINEMENT_ROWS_DIR" with
  | Some dir when String.trim dir <> "" ->
      let oc = open_out (Filename.concat (String.trim dir) (module_name ^ ".json")) in
      output_string oc json;
      close_out oc
  | _ -> ()

(* The body the fixture's loop lowers to; find the one While it contains. *)
let rec find_while (s: CpsGen.cps_stmt): CpsGen.cps_expr option =
  match s with
  | CpsGen.While (cond, _) -> Some cond
  | CpsGen.Block (a, b) ->
     (match find_while a with Some c -> Some c | None -> find_while b)
  | CpsGen.If (_, a, b) ->
     (match find_while a with Some c -> Some c | None -> find_while b)
  | CpsGen.Let (_, _, body) -> find_while body
  | CpsGen.Match (_, cases, default) ->
     let rec first = function
       | [] -> find_while default
       | (_, s) :: rest ->
          (match find_while s with Some c -> Some c | None -> first rest)
     in
     first cases
  | _ -> None

let lowered_condition ~entry functions =
  let (env, mono) = source_module ~name:"Loops" functions in
  ignore env;
  let (funcs, _) = Compiler_cps.compile_module_cps ~admitted:(AdmittedModule.mint ~name:"Test" ~pragmas:[]) mono in
  let fn =
    match List.find_opt (fun (f: CpsGen.function_def) -> f.CpsGen.name = entry) funcs with
    | Some f -> f
    | None -> assert_failure ("no CPS function named " ^ entry)
  in
  match find_while fn.CpsGen.body with
  | Some cond -> cond
  | None -> assert_failure (entry ^ " lowered without a loop")

let assert_inclusive ~entry functions =
  match lowered_condition ~entry functions with
  | CpsGen.CmpLte _ -> ()
  | CpsGen.CmpLt _ ->
     assert_failure
       (entry
        ^ " lowers its `for` to `CmpLt`: the CPS backend would run one \
           iteration fewer than the specification and C (`i <= K`)")
  | other ->
     assert_failure
       (entry ^ " does not lower its `for` to a comparison: "
        ^ CpsGen.string_of_expr other)

let loop_fixture =
  [ "function countZero(): Nat32 is\n\
    \    let one: Nat32 := 1;\n\
    \    var acc: Nat32 := 0;\n\
    \    for i from 0 to 0 do\n\
    \        acc := trappingSubtract(acc, one);\n\
    \    end for;\n\
    \    return acc;\n\
     end;";
    "function countTen(): Nat32 is\n\
    \    let one: Nat32 := 1;\n\
    \    var acc: Nat32 := 0;\n\
    \    for i from 0 to 10 do\n\
    \        acc := trappingSubtract(acc, one);\n\
    \    end for;\n\
    \    return acc;\n\
     end;" ]

(* A bound of 0 is the sharpest case: exclusive semantics run it zero times,
   inclusive semantics exactly once. *)
let test_zero_bound_loop_is_inclusive _ =
  assert_inclusive ~entry:"countZero" loop_fixture

let test_bounded_loop_is_inclusive _ =
  assert_inclusive ~entry:"countTen" loop_fixture

(* The hand-built path: `Mt.MFor` directly, including a start other than 0. *)
let test_hand_built_for_lowers_to_cmplte _ =
  let open Stages.Mtast in
  let stmt =
    MFor (Identifier.make_ident "i",
          MIntConstant "3",
          MIntConstant "7",
          MAssignVar (Identifier.make_qident
                        (Identifier.make_mod_name "Loops",
                         Identifier.make_ident "acc",
                         Identifier.make_ident "acc"),
                      MTemporary (Identifier.make_ident "t", MonoInteger (Unsigned, Width32))))
  in
  match Compiler_cps.convert_stmt stmt with
  | CpsGen.Block (_, CpsGen.While (CpsGen.CmpLte _, _)) -> ()
  | CpsGen.Block (_, CpsGen.While (CpsGen.CmpLt _, _)) ->
     assert_failure "MFor lowered to CmpLt"
  | other ->
     assert_failure
       ("MFor did not lower to a While with a comparison: "
        ^ CpsGen.string_of_stmt other)

(* E6033 / design (a): a static tile is `length` CPS variables, not a heap
   buffer. `RegTile` is the recognizer both the lowering and the placement walk
   obey, so these tests pin both halves of the claim: the lowering allocates
   nothing, and the plan reports the tile as a register array instead of
   charging the pointer to memory. *)
let contains haystack needle =
  let n = String.length haystack and m = String.length needle in
  let rec go i = i + m <= n && (String.sub haystack i m = needle || go (i + 1)) in
  m = 0 || go 0

let tile_module_name = Identifier.make_mod_name "Tiles"

let qid name =
  Identifier.make_qident
    (tile_module_name, Identifier.make_ident name, Identifier.make_ident name)

let tile_ty = MonoType.MonoAddress MonoType.MonoDoubleFloat

(* `let t: Address[F64] := @embed(Address[F64], "au_calloc($1, $2)",
   sizeof(F64), 4)`, one constant-index store and one constant-index load. *)
let tile_body ?(len = "4") ?(index = "3") () =
  let open Stages.Mtast in
  let local = MLocalVar (Identifier.make_ident "t", MonoType.MonoDoubleFloat) in
  MBlock
    ( MLetTmp
        ( Identifier.make_ident "alloc_tmp",
          tile_ty,
          MEmbed (tile_ty, "au_calloc($1, $2)", [ MSizeOf MonoType.MonoDoubleFloat; MIntConstant len ]) ),
      MLet
        ( Identifier.make_ident "t",
          tile_ty,
          MBlock
            ( MInitialAssign
                (qid "t", MTemporary (Identifier.make_ident "alloc_tmp", tile_ty)),
              MBlock
                ( MAssign (MArrayIndex (local, MIntConstant "0", MonoType.MonoDoubleFloat),
                           MFloatConstant "1.5"),
                  MReturn (MArrayIndex (local, MIntConstant index, MonoType.MonoDoubleFloat)) ) ) ) )

let test_a_static_tile_is_recognized _ =
  match RegTile.tiles (tile_body ()) with
  | [ tile ] ->
      assert_equal "f64" tile.RegTile.t_dtype;
      assert_equal 4 tile.RegTile.t_len;
      assert_equal [ 0; 3 ] tile.RegTile.t_indices
  | other ->
      assert_failure ("expected one tile, got " ^ string_of_int (List.length other))

(* One index the lowering cannot resolve and the buffer stays in memory: the
   lowering keeps the whole tile or nothing, never a partial claim. *)
let test_a_dynamic_index_is_not_a_tile _ =
  assert_equal 0 (List.length (RegTile.tiles (tile_body ~index:"n" ())))

let test_an_out_of_range_index_is_not_a_tile _ =
  assert_equal 0 (List.length (RegTile.tiles (tile_body ~index:"9" ())))

let test_the_lowering_keeps_the_tile_in_variables _ =
  (* The contract the function builders follow: the tiles are registered for a
     body before that body is converted. *)
  let body = tile_body () in
  Compiler_cps.prepare_tiles body;
  let lowered = CpsGen.string_of_stmt (Compiler_cps.convert_stmt body) in
  assert_bool ("the tile's allocation survived: " ^ lowered)
    (not (contains lowered "au_calloc"));
  assert_bool ("no element variable was declared: " ^ lowered)
    (contains lowered "__tile_t_0");
  assert_bool ("the load was not lowered to the element: " ^ lowered)
    (contains lowered "__tile_t_3")

let test_the_plan_reports_the_tile_as_a_register_array _ =
  let open Stages.Mtast in
  let decl =
    MFunction
      ( Id.fresh_decl_id (),
        Identifier.make_ident "tileFn",
        [],
        MonoType.MonoDoubleFloat,
        tile_body () )
  in
  let json = HardwareBoundsGate.plan_json (MonoModule (tile_module_name, [ decl ])) in
  assert_bool json
    (contains json
       "\"registers\":[{\"name\":\"reg t\",\"dtype\":\"f64\",\"len\":4,\"indices\":[0,3]}]");
  (* The elements are registers, so the pointer must not also be charged to
     memory: one buffer, one placement. *)
  assert_bool json (not (contains json "\"local t\""))

(* Reachability, the surface half: `a[k]` on an `Address` is a raw (unchecked)
   index, so it exists only in a module that declared `pragma Unsafe_Module;`.
   The typing decision for a read is that it yields the element *value* — a
   pointer carries no region to hand out — so a read is a load and a write is a
   store, and the CPS lowering sees one `MArrayIndex` either way. *)
let tile_source ?(imports = "Address") functions =
  "pragma Unsafe_Module;\n\n"
  ^ Printf.sprintf "import Austral.Memory (%s);\n\n" imports
  ^ "module body Tiles is\n"
  ^ String.concat "" (List.map (fun body -> "    " ^ body ^ "\n") functions)
  ^ "end module body.\n"

let prepare_source aum =
  let env = Compiler.cenv Compiler.empty_compiler in
  let source = Compiler.BodyModuleSource { body_filename = "Tiles.aum"; body_code = aum } in
  Compiler.prepare_module env source

let error_text e = Error.render_error_to_plain e

(* A buffer the function allocates itself with a literal length, written and
   read only at literal indices: the recognizer's shape, in source. *)
let source_tile =
  [ "function tileSum(): Float64 is\n\
    \        var t: Address[Float64] := @embed(Address[Float64], \"au_calloc($1, $2)\", sizeof(Float64), 4);\n\
    \        t[0] := 1.5;\n\
    \        t[3] := 2.5;\n\
    \        return t[0] + t[3];\n\
     end;" ]

(* The measurement this whole feature exists for: the source program above
   lowers with no allocation and the plan claims the buffer as registers. *)
let test_a_source_tile_is_a_register_array _ =
  match prepare_source (tile_source source_tile) with
  | (_, prepared) ->
      let json = HardwareBoundsGate.plan_json prepared.Compiler.prepared_mono in
      assert_bool ("the source tile was not claimed: " ^ json)
        (contains json
           "\"registers\":[{\"name\":\"reg t\",\"dtype\":\"f64\",\"len\":4,\"indices\":[0,3]}]");
      assert_bool ("the tile's pointer was also charged to memory: " ^ json)
        (not (contains json "\"local t\""));
      let (funcs, _) = Compiler_cps.compile_module_cps ~admitted:(AdmittedModule.mint ~name:"Test" ~pragmas:[]) prepared.Compiler.prepared_mono in
      let lowered =
        match List.find_opt (fun (f: CpsGen.function_def) -> f.CpsGen.name = "tileSum") funcs with
        | Some f -> CpsGen.string_of_stmt f.CpsGen.body
        | None -> assert_failure "no CPS function named tileSum"
      in
      assert_bool ("the tile's allocation survived: " ^ lowered)
        (not (contains lowered "au_calloc"));
      assert_bool ("the write did not reach the element variable: " ^ lowered)
        (contains lowered "__tile_t_0 =");
      assert_bool ("the second write did not reach its element: " ^ lowered)
        (contains lowered "__tile_t_3 =");
      assert_bool ("the read did not lower to the element: " ^ lowered)
        (contains lowered "add(__tile_t_0, __tile_t_3)")
  | exception Error.Austral_error e ->
      assert_failure ("the tile fixture failed the frontend:\n" ^ error_text e)

(* The tile path, executed: the program above must compute 1.5 + 2.5 = 4.0
   out of registers. This is the half the IR inspection cannot show — a tile
   variable read in the wrong order, or a load left in, would look plausible
   as text and compute the wrong number. The expected word is the f64 bit
   pattern (4.0 = 0x4010_0000_0000_0000), so an integer 4 fails. *)
let test_a_source_tile_executes _ =
  match prepare_source (tile_source source_tile) with
  | (_, prepared) ->
      let (funcs, _) = Compiler_cps.compile_module_cps ~admitted:(AdmittedModule.mint ~name:"Test" ~pragmas:[]) prepared.Compiler.prepared_mono in
      let fn =
        match List.find_opt (fun (f: CpsGen.function_def) -> f.CpsGen.name = "tileSum") funcs with
        | Some f -> f
        | None -> assert_failure "no CPS function named tileSum"
      in
      assert_bool "the JIT bridge did not initialize"
        (CamlCompiler_rust_bridge.initialize ());
      let (ptr, err) =
        CamlCompiler_rust_bridge.compile_binary (CpsGen.serialize_functions [ fn ])
      in
      if ptr = Int64.zero then
        assert_failure
          ("the tile program did not compile: "
           ^ (match err with Some message -> message | None -> "unknown"));
      assert_equal ~printer:Int64.to_string 0x4010000000000000L
        (CamlCompiler_rust_bridge.execute_function ptr)
  | exception Error.Austral_error e ->
      assert_failure ("the tile fixture failed the frontend:\n" ^ error_text e)

(* The gate is two locks. `ImportResolution` already refuses to import
   `Austral.Memory` into a safe module, so a pointer type cannot even be named
   there and the index check cannot fire from source; it stays as the lock that
   holds if a safe wrapper ever re-exports an `Address`. The read-only lock
   *is* reachable, because `Pointer` and `Address` can both be named in an
   unsafe module. *)

(* `Pointer` is the read-only half of the buffer protocol (`Address` the
   mutable one), so a store through one is refused instead of stored. *)
let test_a_pointer_index_is_read_only _ =
  let aum =
    tile_source ~imports:"Pointer"
      [ "function writeAt(p: Pointer[Float64]): Float64 is\n\
        \        var q: Pointer[Float64] := p;\n\
        \        q[0] := 1.5;\n\
        \        return p[0];\n\
         end;" ]
  in
  match prepare_source aum with
  | _ -> assert_failure "a write through a read-only Pointer was accepted"
  | exception Error.Austral_error e ->
      let rendered = error_text e in
      assert_bool ("the refusal does not say it is read-only: " ^ rendered)
        (contains rendered "read-only")

(* Reachability, the anchor half: a buffer from `Memory.allocateBuffer` is a
   register tile when the *call* is the anchor. The fixture indexes it at
   literals, and the allocation lowers to a call of the monomorphized
   `allocateBuffer` (`addr = monomorph_(Id.MonoId 13)(4)`), whose own body is
   `return au_calloc(8, count)` — so the anchor and the uses sit in different
   functions. The recognizer links them: a function monomorph with one return,
   the `au_calloc` embed, and that embed's count its own parameter is the
   allocator, and a call to it with a literal count is the tile's anchor. The
   mono id is opaque, so that *shape* is the identity; a fixed-size allocator or
   one that returns something else is not an allocator and grants nothing.

   The buffer never escapes (the recognizer refuses any use that is not a
   constant index), so promoting it is sound: the elements become variables and
   the allocation disappears from the emitted CPS. *)
let test_a_source_allocator_buffer_is_a_register_tile _ =
  let aum =
    tile_source ~imports:"Address, allocateBuffer"
      [ "function tileSum(): Float64 is\n\
        \        var t: Address[Float64] := allocateBuffer(4);\n\
        \        t[0] := 1.5;\n\
        \        t[3] := 2.5;\n\
        \        let a: Float64 := t[0];\n\
        \        let b: Float64 := t[3];\n\
        \        return a + b;\n\
         end;" ]
  in
  match prepare_source aum with
  | _, prepared ->
      let json = HardwareBoundsGate.plan_json prepared.Compiler.prepared_mono in
      assert_bool ("the allocateBuffer tile was not claimed: " ^ json)
        (contains json
           "\"registers\":[{\"name\":\"reg t\",\"dtype\":\"f64\",\"len\":4,\"indices\":[0,3]}]");
      let (funcs, _) = Compiler_cps.compile_module_cps ~admitted:(AdmittedModule.mint ~name:"Test" ~pragmas:[]) prepared.Compiler.prepared_mono in
      let lowered =
        match List.find_opt (fun (f: CpsGen.function_def) -> f.CpsGen.name = "tileSum") funcs with
        | Some f -> CpsGen.string_of_stmt f.CpsGen.body
        | None -> assert_failure "no CPS function named tileSum"
      in
      assert_bool ("the tile's allocator call survived: " ^ lowered)
        (not (contains lowered "monomorph_"));
      assert_bool ("the buffer's elements are not variables: " ^ lowered)
        (contains lowered "__tile_t_3")
  | exception Error.Austral_error e ->
      assert_failure
        ("the buffer fixture failed the frontend:\n" ^ error_text e)

(* The same promotion executes: the elements are registers, so a JIT run of the
   fixture returns 1.5 + 2.5 as an f64 bit pattern. A lowering that kept the
   pointer but pointed it at a dead zero would fail here, not in the plan. *)
let test_a_source_allocator_tile_executes _ =
  let aum =
    tile_source ~imports:"Address, allocateBuffer"
      [ "function tileSum(): Float64 is\n\
        \        var t: Address[Float64] := allocateBuffer(4);\n\
        \        t[0] := 1.5;\n\
        \        t[3] := 2.5;\n\
        \        let a: Float64 := t[0];\n\
        \        let b: Float64 := t[3];\n\
        \        return a + b;\n\
         end;" ]
  in
  match prepare_source aum with
  | _, prepared ->
      let (funcs, _) = Compiler_cps.compile_module_cps ~admitted:(AdmittedModule.mint ~name:"Test" ~pragmas:[]) prepared.Compiler.prepared_mono in
      let fn =
        match List.find_opt (fun (f: CpsGen.function_def) -> f.CpsGen.name = "tileSum") funcs with
        | Some f -> f
        | None -> assert_failure "no CPS function named tileSum"
      in
      assert_bool "the JIT bridge did not initialize"
        (CamlCompiler_rust_bridge.initialize ());
      let (ptr, err) =
        CamlCompiler_rust_bridge.compile_binary (CpsGen.serialize_functions [ fn ])
      in
      if ptr = Int64.zero then
        assert_failure
          ("the allocateBuffer tile did not compile: "
           ^ (match err with Some message -> message | None -> "unknown"));
      assert_equal ~printer:Int64.to_string 0x4010000000000000L
        (CamlCompiler_rust_bridge.execute_function ptr)
  | exception Error.Austral_error e ->
      assert_failure ("the buffer fixture failed the frontend:\n" ^ error_text e)

(* The refusal half of the call anchor: a buffer that *escapes* is not a tile.
   Handing the pointer to another function — the recognizer's "a call that
   hands the pointer out" — puts the elements behind a name the promotion does
   not control, so the whole buffer stays a memory allocation. The recognizer
   keeps a tile whole or not at all; this pins the refusal end of that, where
   the allocation is visible and the plan claims no registers. *)
let test_an_escaping_allocator_buffer_is_not_a_tile _ =
  let aum =
    tile_source ~imports:"Address, allocateBuffer"
      [ "function peek(p: Address[Float64]): Float64 is\n\
        \        return p[0];\n\
         end;";
        "function escaped(): Float64 is\n\
        \        var t: Address[Float64] := allocateBuffer(4);\n\
        \        t[0] := 1.5;\n\
        \        return peek(t);\n\
         end;" ]
  in
  match prepare_source aum with
  | _, prepared ->
      let json = HardwareBoundsGate.plan_json prepared.Compiler.prepared_mono in
      assert_bool ("the escaping buffer was claimed as a tile: " ^ json)
        (contains json "\"registers\":[]");
      let (funcs, _) = Compiler_cps.compile_module_cps ~admitted:(AdmittedModule.mint ~name:"Test" ~pragmas:[]) prepared.Compiler.prepared_mono in
      let lowered =
        match List.find_opt (fun (f: CpsGen.function_def) -> f.CpsGen.name = "escaped") funcs with
        | Some f -> CpsGen.string_of_stmt f.CpsGen.body
        | None -> assert_failure "no CPS function named escaped"
      in
      (* The refusal is a placement, not an error: the allocation is still
         emitted, because a buffer that escapes really does need memory. *)
      assert_bool ("the escaping buffer's allocation was dropped: " ^ lowered)
        (contains lowered "monomorph_")
  | exception Error.Austral_error e ->
      assert_failure ("the escape fixture failed the frontend:\n" ^ error_text e)

(* EX6 (`../Vx` working-set adaptation): a heap allocation with a statically
   known byte size is a `cpu_dram` placement, so the existing hardware gate
   refuses an oversized allocation (E6009) or a peak live set over the declared
   space capacity (E6010) at compile time. The fixture uses a tiny machine
   profile so the whole refusal is measured, not just the plan text. *)
let tiny_machine_profile capacity =
  Printf.sprintf
    {|{"name":"tiny_fixture","topology":{"levels":[{"kind":"blocks","max":1}],"dtypes":["i8","f64"]},"spaces":[{"space":"cpu_dram","capacity":%d,"alignment":1,"granule":1,"replicas":1,"scope":"host","visible_from":["host"],"within":null,"provenance":{"kind":"spec","source":"EX6 test fixture"}},{"space":"reg","capacity":256,"alignment":4,"granule":4,"replicas":1,"scope":"thread","visible_from":["thread"],"within":null,"provenance":{"kind":"spec","source":"EX6 test fixture"}}],"transfers":[]}|}
    capacity

(* The profile lives in the bridge's environment, so the verdict is taken in a
   child process: the test runner's own environment is left untouched. Returns
   `admitted`, `no-answer`, or a comma-separated list of refusal codes. *)
let gate_in_child ~machine ~pragmas mono =
  let file = Filename.temp_file "avm-ex6-gate-" ".txt" in
  match Unix.fork () with
  | 0 ->
      Unix.putenv "AUSTRAL_HW_MACHINE" machine;
      let line =
        match HardwareBoundsGate.gate ~pragmas mono with
        | None -> "no-answer"
        | Some v when v.HardwareBoundsGate.v_admitted -> "admitted"
        | Some v ->
            String.concat ","
              (List.map
                 (fun (r: HardwareBoundsGate.refusal) -> r.r_code)
                 v.HardwareBoundsGate.v_refusals)
      in
      let oc = open_out_bin file in
      output_string oc line;
      close_out oc;
      exit 0
  | pid ->
      ignore (Unix.waitpid [] pid);
      let ic = open_in_bin file in
      let n = in_channel_length ic in
      let text = really_input_string ic n in
      close_in ic;
      (try Sys.remove file with _ -> ());
      text

let allocation_prepared ?(pragma_lines = []) ~bodies () =
  let declared =
    String.concat ""
      (List.map (fun pragma -> "pragma " ^ pragma ^ ";\n\n") pragma_lines)
  in
  let aum =
    declared
    ^ "pragma Unsafe_Module;\n\nimport Austral.Memory (Address, allocateBuffer);\n\nmodule body Tiles is\n    function peek(p: Address[Float64]): Float64 is\n        return p[0];\n    end;\n"
    ^ String.concat "" (List.map (fun body -> "    " ^ body ^ "\n") bodies)
    ^ "end module body.\n"
  in
  match prepare_source aum with
  | (_, prepared) ->
      (prepared.Compiler.prepared_mono, prepared.Compiler.prepared_pragmas)
  | exception Error.Austral_error e ->
      assert_failure ("the allocation fixture failed the frontend:\n" ^ error_text e)

let allocation_fixture ~bodies =
  fst (allocation_prepared ~bodies ())

(* EX6b: a module's `Liquid_Sku` pragma wins over `AUSTRAL_HW_MACHINE`, and the
   gate's verdict names the selected profile with the digest of its JSON bytes. *)
let gate_probe_in_child ?machine ?host ?(sandbox = false) ~pragmas mono =
  let file = Filename.temp_file "avm-ex6-probe-" ".txt" in
  match Unix.fork () with
  | 0 ->
      Unix.putenv "AUSTRAL_HW_MACHINE" (Option.value ~default:"" machine);
      Unix.putenv "AUSTRAL_HW_HOST" (Option.value ~default:"" host);
      if sandbox then Compiler_cps.sandbox_enabled := true;
      let verdict = HardwareBoundsGate.gate ~pragmas mono in
      let oc = open_out_bin file in
      (match verdict with
      | None -> output_string oc "verdict=no-answer\n"
      | Some v ->
          let codes =
            String.concat ","
              (List.map
                 (fun (r: HardwareBoundsGate.refusal) -> r.r_code)
                 v.HardwareBoundsGate.v_refusals)
          in
          output_string oc
            (Printf.sprintf "verdict=%s\ncodes=%s\n"
               (if v.HardwareBoundsGate.v_admitted then "admitted" else "refused")
               codes);
          let profile label =
            function
            | None -> ()
            | Some (p: HardwareBoundsGate.profile_evidence) ->
                Printf.fprintf oc "%s_name=%s\n%s_sha256=%s\n%s_provenance=%s\n"
                  label p.pe_name label p.pe_sha256 label p.pe_provenance
          in
          List.iter
            (fun (r: HardwareBoundsGate.refusal) ->
              Printf.fprintf oc "refusal=%s %s\n" r.r_code r.r_what)
            v.HardwareBoundsGate.v_refusals;
          profile "machine_profile" v.HardwareBoundsGate.v_machine_profile;
          profile "host_profile" v.HardwareBoundsGate.v_host_profile);
      close_out oc;
      exit 0
  | pid ->
      ignore (Unix.waitpid [] pid);
      let ic = open_in_bin file in
      let n = in_channel_length ic in
      let text = really_input_string ic n in
      close_in ic;
      (try Sys.remove file with _ -> ());
      text

let sha256_of text = Digestif.SHA256.(to_hex (digest_string text))

let escaping_allocation_body count =
  Printf.sprintf
    "function escaped_%d(): Float64 is\n\
     \        var t: Address[Float64] := allocateBuffer(%d);\n\
     \        t[0] := 1.5;\n\
     \        return peek(t);\n\
      end;"
    count count

let test_a_constant_allocation_is_a_memory_placement _ =
  let mono = allocation_fixture ~bodies:[ escaping_allocation_body 4 ] in
  let json = HardwareBoundsGate.plan_json mono in
  assert_bool ("the constant allocation was not charged: " ^ json)
    (contains json "\"bytes\":32");
  assert_bool ("the allocation placement was not named: " ^ json)
    (contains json "\"name\":\"alloc ")

(* EX6b: an allocation in a module `constant` initializer is charged into the
   placement plan like any other allocation, so it is not dropped (or carried
   into the next declaration's flush) and an oversized one refuses E6009. *)
let test_a_constant_initializer_allocation_is_charged _ =
  let open Stages.Mtast in
  let constant =
    MConstant
      ( Id.fresh_decl_id (),
        Identifier.make_ident "BUF",
        tile_ty,
        MEmbed
          ( tile_ty,
            "au_calloc($1, $2)",
            [ MSizeOf MonoType.MonoDoubleFloat; MIntConstant "4" ] ) )
  in
  let mono =
    MonoModule (Identifier.make_mod_name "ConstAlloc", [ constant ])
  in
  let json = HardwareBoundsGate.plan_json mono in
  assert_bool ("the constant initializer's allocation was not charged: " ^ json)
    (contains json "\"bytes\":32");
  assert_bool ("the constant initializer's placement was not named: " ^ json)
    (contains json "\"name\":\"allocation\"");
  let pragmas = [ Common.LiquidPragma ("Profile", "Emit") ] in
  let codes = gate_in_child ~machine:(tiny_machine_profile 16) ~pragmas mono in
  assert_bool ("the oversized constant allocation did not refuse E6009: " ^ codes)
    (contains codes "E6009")

(* EX6b: a constant-size allocation whose byte product overflows is still a
   static oversized allocation, not an ignored one. It saturates to the largest
   byte figure so the placement gate refuses it (E6009) instead of admitting a
   module whose allocation size it could not compute. *)
let test_an_overflowing_constant_allocation_is_refused _ =
  let body =
    "function huge(): Float64 is\n\
     \        var t: Address[Float64] := allocateBuffer(2000000000000000000);\n\
     \        t[0] := 1.5;\n\
     \        return peek(t);\n\
      end;"
  in
  let mono = allocation_fixture ~bodies:[ body ] in
  let json = HardwareBoundsGate.plan_json mono in
  assert_bool ("the overflowing allocation was not charged: " ^ json)
    (contains json "\"bytes\":4611686018427387903");
  let pragmas = [ Common.LiquidPragma ("Profile", "Emit") ] in
  let codes = gate_in_child ~machine:(tiny_machine_profile 64) ~pragmas mono in
  assert_bool ("the overflowing allocation did not refuse E6009: " ^ codes)
    (contains codes "E6009")

(* EX6b: a negative constant allocation count is charged as an oversized
   allocation, not dropped as a zero-byte one. *)
let test_a_negative_constant_allocation_is_refused _ =
  let open Stages.Mtast in
  let constant =
    MConstant
      ( Id.fresh_decl_id (),
        Identifier.make_ident "BUF",
        tile_ty,
        MEmbed
          ( tile_ty,
            "au_calloc($1, $2)",
            [ MSizeOf MonoType.MonoDoubleFloat; MIntConstant "-1" ] ) )
  in
  let mono =
    MonoModule (Identifier.make_mod_name "NegAlloc", [ constant ])
  in
  let json = HardwareBoundsGate.plan_json mono in
  assert_bool ("the negative allocation was not saturated: " ^ json)
    (contains json "\"bytes\":4611686018427387903");
  let pragmas = [ Common.LiquidPragma ("Profile", "Emit") ] in
  let codes = gate_in_child ~machine:(tiny_machine_profile 64) ~pragmas mono in
  assert_bool ("the negative allocation did not refuse E6009: " ^ codes)
    (contains codes "E6009")

(* EX6b: a constant-bound loop whose byte count times the trip count
   overflows is still an oversized allocation. The total saturates to the
   largest byte figure, so the placement gate refuses it (E6009) instead of
   charging one iteration's bytes. *)
let test_an_overflowing_loop_allocation_is_refused _ =
  let body =
    "function huge_loop(): Float64 is\n\
     \        var total: Float64 := 0.0;\n\
     \        for i from 0 to 1000000000000000000 do\n\
     \            var t: Address[Float64] := allocateBuffer(1);\n\
     \            t[0] := 1.5;\n\
     \            total := total + peek(t);\n\
     \        end for;\n\
     \        return total;\n\
      end;"
  in
  let mono = allocation_fixture ~bodies:[ body ] in
  let json = HardwareBoundsGate.plan_json mono in
  assert_bool ("the overflowing loop allocation was not saturated: " ^ json)
    (contains json "\"bytes\":4611686018427387903");
  let pragmas = [ Common.LiquidPragma ("Profile", "Emit") ] in
  let codes = gate_in_child ~machine:(tiny_machine_profile 64) ~pragmas mono in
  assert_bool ("the overflowing loop allocation did not refuse E6009: " ^ codes)
    (contains codes "E6009")

(* EX6b: a constant-bound loop whose range overflows int64 is not a short
   loop. `-2^62` to `2^62` has 2^63 + 1 iterations, so `hi - lo` wraps; without
   the overflow check the wrapped difference plus one was truncated to `Some 1`,
   charging one iteration and admitting the allocation. *)
let test_an_overflowing_loop_range_is_refused _ =
  let body =
    "function wide_loop(): Float64 is\n\
     \        var total: Float64 := 0.0;\n\
     \        for i from -4611686018427387904 to 4611686018427387904 do\n\
     \            var t: Address[Float64] := allocateBuffer(1);\n\
     \            t[0] := 1.5;\n\
     \            total := total + peek(t);\n\
     \        end for;\n\
     \        return total;\n\
      end;"
  in
  let mono = allocation_fixture ~bodies:[ body ] in
  let json = HardwareBoundsGate.plan_json mono in
  assert_bool ("the overflowing loop allocation was not saturated: " ^ json)
    (contains json "\"bytes\":4611686018427387903");
  let pragmas = [ Common.LiquidPragma ("Profile", "Emit") ] in
  let codes = gate_in_child ~machine:(tiny_machine_profile 64) ~pragmas mono in
  assert_bool ("the overflowing loop range did not refuse E6009: " ^ codes)
    (contains codes "E6009")

let test_an_oversized_allocation_is_refused_at_compile_time _ =
  let mono = allocation_fixture ~bodies:[ escaping_allocation_body 16 ] in
  let pragmas = [ Common.LiquidPragma ("Profile", "Emit") ] in
  let codes = gate_in_child ~machine:(tiny_machine_profile 64) ~pragmas mono in
  assert_bool ("the refusal did not name E6009 (got " ^ codes ^ ")")
    (contains codes "E6009")

let test_a_peak_live_allocation_set_is_refused_at_compile_time _ =
  let bodies =
    [ "function escaped_pair(): Float64 is\n\
       \        var a: Address[Float64] := allocateBuffer(4);\n\
       \        var b: Address[Float64] := allocateBuffer(4);\n\
       \        a[0] := 1.5;\n\
       \        b[0] := 2.5;\n\
       \        return peek(a) + peek(b);\n\
        end;" ]
  in
  let mono = allocation_fixture ~bodies in
  let pragmas = [ Common.LiquidPragma ("Profile", "Emit") ] in
  (* Each 32-byte allocation fits 48 bytes; the two resident together do not. *)
  let codes = gate_in_child ~machine:(tiny_machine_profile 48) ~pragmas mono in
  assert_bool ("the refusal did not name E6010 (got " ^ codes ^ ")")
    (contains codes "E6010")

(* EX6b: a `case` pattern binding is live through its branch body, so an
   allocation inside the branch coexists with it. The branch allocation fits
   the space alone and next to the parameter and the scrutinee local; the
   pattern binding is the last word that pushes the peak over. *)
let test_a_case_binding_is_live_through_its_branch _ =
  let aum =
    "pragma Unsafe_Module;\n\n"
    ^ "import Austral.Memory (Address, allocateBuffer);\n\n"
    ^ "module body CaseLive is\n"
    ^ "    function peek(p: Address[Int64]): Int64 is\n"
    ^ "        return p[0];\n"
    ^ "    end;\n\n"
    ^ "    function branch(n: Int64): Int64 is\n"
    ^ "        let outcome: Option[Int64] := Some(value => n);\n"
    ^ "        case outcome of\n"
    ^ "            when Some(value: Int64) do\n"
    ^ "                var t: Address[Int64] := allocateBuffer(4);\n"
    ^ "                t[0] := value;\n"
    ^ "                return peek(t);\n"
    ^ "            when None do\n"
    ^ "                return 0;\n"
    ^ "        end case;\n"
    ^ "    end;\n"
    ^ "end module body.\n"
  in
  let mono =
    match prepare_source aum with
    | _, prepared -> prepared.Compiler.prepared_mono
    | exception Error.Austral_error e ->
        assert_failure ("the case fixture failed the frontend:\n" ^ error_text e)
  in
  let pragmas = [ Common.LiquidPragma ("Profile", "Emit") ] in
  let codes = gate_in_child ~machine:(tiny_machine_profile 64) ~pragmas mono in
  assert_bool ("the case binding did not overlap the branch allocation (got "
               ^ codes ^ ")")
    (contains codes "E6010")

let test_a_bounded_allocation_is_admitted_under_a_tiny_sku _ =
  let mono = allocation_fixture ~bodies:[ escaping_allocation_body 4 ] in
  let pragmas = [ Common.LiquidPragma ("Profile", "Emit") ] in
  let codes = gate_in_child ~machine:(tiny_machine_profile 256) ~pragmas mono in
  assert_equal "admitted" codes

let write_temp_profile text =
  let path = Filename.temp_file "avm-ex6-sku-" ".json" in
  let oc = open_out_bin path in
  output_string oc text;
  close_out oc;
  path

let test_a_module_declared_sku_selects_the_profile _ =
  let profile = tiny_machine_profile 64 in
  let path = write_temp_profile profile in
  let mono, pragmas =
    allocation_prepared
      ~pragma_lines:[ Printf.sprintf "Liquid_Sku(%S)" path ]
      ~bodies:[ escaping_allocation_body 16 ] ()
  in
  let out =
    gate_probe_in_child ~machine:(tiny_machine_profile 1048576) ~pragmas mono
  in
  (try Sys.remove path with _ -> ());
  assert_bool ("the module's SKU was ignored: " ^ out) (contains out "codes=E6009");
  assert_bool ("the verdict did not name the selected profile: " ^ out)
    (contains out "machine_profile_name=tiny_fixture");
  assert_bool ("the verdict did not pin the profile bytes: " ^ out)
    (contains out ("machine_profile_sha256=" ^ sha256_of profile));
  assert_bool ("the verdict did not carry provenance: " ^ out)
    (contains out "machine_profile_provenance=per-space")

let test_conflicting_module_skus_are_refused _ =
  let mono, pragmas =
    allocation_prepared
      ~pragma_lines:
        [ Printf.sprintf "Liquid_Sku(%S)" (tiny_machine_profile 64);
          Printf.sprintf "Liquid_Sku(%S)" (tiny_machine_profile 128) ]
      ~bodies:[ escaping_allocation_body 4 ] ()
  in
  let out = gate_probe_in_child ~pragmas mono in
  assert_bool ("the conflict was not refused as E6001: " ^ out)
    (contains out "codes=E6001")

let test_an_unreadable_module_sku_is_refused _ =
  let mono, pragmas =
    allocation_prepared
      ~pragma_lines:[ "Liquid_Sku(\"/nonexistent/avm-ex6-sku.json\")" ]
      ~bodies:[ escaping_allocation_body 4 ] ()
  in
  let out = gate_probe_in_child ~pragmas mono in
  assert_bool ("the unreadable SKU was not refused as E6001: " ^ out)
    (contains out "codes=E6001")

let test_an_unreadable_explicit_env_profile_is_refused _ =
  let mono = allocation_fixture ~bodies:[ escaping_allocation_body 4 ] in
  let pragmas = [ Common.LiquidPragma ("Profile", "Emit") ] in
  let out =
    gate_probe_in_child ~machine:"/nonexistent/avm-ex6-env.json" ~pragmas mono
  in
  assert_bool ("the unreadable environment profile was not refused: " ^ out)
    (contains out "codes=E6001");
  assert_bool ("the refusal did not name the environment variable: " ^ out)
    (contains out "AUSTRAL_HW_MACHINE");
  let out =
    gate_probe_in_child ~host:"{not-json" ~pragmas mono
  in
  assert_bool ("the unreadable host environment profile was not refused: " ^ out)
    (contains out "codes=E6001");
  assert_bool ("the host refusal did not name the environment variable: " ^ out)
    (contains out "AUSTRAL_HW_HOST")

let test_a_module_sku_wins_over_an_unreadable_environment_profile _ =
  let path = write_temp_profile (tiny_machine_profile 256) in
  let mono, pragmas =
    allocation_prepared
      ~pragma_lines:[ Printf.sprintf "Liquid_Sku(%S)" path ]
      ~bodies:[ escaping_allocation_body 4 ] ()
  in
  let out =
    gate_probe_in_child ~machine:"/nonexistent/avm-ex6-env.json" ~pragmas mono
  in
  (try Sys.remove path with _ -> ());
  assert_bool ("the module SKU did not win over the environment profile: " ^ out)
    (contains out "verdict=admitted");
  assert_bool ("the verdict did not name the module SKU: " ^ out)
    (contains out "machine_profile_name=tiny_fixture")

let test_an_unreadable_environment_profile_is_recorded _ =
  let mono, pragmas =
    allocation_prepared ~bodies:[ escaping_allocation_body 4 ] ()
  in
  let missing = "/nonexistent/avm-ex6-env.json" in
  let out = gate_probe_in_child ~machine:missing ~pragmas mono in
  assert_bool ("the unreadable environment profile was not refused as E6001: " ^ out)
    (contains out "codes=E6001");
  assert_bool ("the verdict did not name the unreadable env profile: " ^ out)
    (contains out "machine_profile_name=unreadable AUSTRAL_HW_MACHINE");
  assert_bool ("the verdict did not pin the requested env value: " ^ out)
    (contains out ("machine_profile_sha256=" ^ sha256_of missing));
  assert_bool ("the verdict did not record why the env value failed: " ^ out)
    (contains out
       "machine_profile_provenance=AUSTRAL_HW_MACHINE=/nonexistent/avm-ex6-env.json could not be read");
  let bad = "{not json" in
  let out = gate_probe_in_child ~machine:bad ~pragmas mono in
  assert_bool ("malformed environment text was not refused as E6001: " ^ out)
    (contains out "codes=E6001");
  assert_bool ("the malformed env value was not pinned: " ^ out)
    (contains out ("machine_profile_sha256=" ^ sha256_of bad));
  assert_bool ("the verdict did not say the env text is not valid JSON: " ^ out)
    (contains out "is not valid JSON")

let test_an_explicit_host_profile_is_recorded _ =
  let host =
    {|{"name":"host_fixture","compiler_arena":4096,"stack_max":64,"step_max":128,"provenance":{"kind":"spec","source":"EX6 test fixture"}}|}
  in
  let mono, pragmas =
    allocation_prepared
      ~pragma_lines:[ Printf.sprintf "Liquid_Sku(%S)" (tiny_machine_profile 256) ]
      ~bodies:[ escaping_allocation_body 4 ] ()
  in
  let out = gate_probe_in_child ~host ~pragmas mono in
  assert_bool ("the explicit host profile was not admitted: " ^ out)
    (contains out "verdict=admitted");
  assert_bool ("the verdict did not name the host profile: " ^ out)
    (contains out "host_profile_name=host_fixture");
  assert_bool ("the verdict did not pin the host profile bytes: " ^ out)
    (contains out ("host_profile_sha256=" ^ sha256_of host));
  assert_bool ("the verdict did not carry host provenance: " ^ out)
    (contains out "host_profile_provenance={\"kind\":\"spec\"")

(* EX6b: a build with no module SKU and no environment profile is checked
   against the bridge's compiled-in default profiles; the verdict and ledger
   name them and pin their bytes rather than leaving provenance blank. *)
let test_a_default_profile_is_recorded _ =
  let mono, pragmas =
    allocation_prepared ~bodies:[ escaping_allocation_body 4 ] ()
  in
  let out = gate_probe_in_child ~pragmas mono in
  let machine =
    match CamlCompiler_rust_bridge.hardware_default_machine_profile () with
    | Some text -> text
    | None -> assert_failure "the bridge did not report its default machine profile"
  in
  let host =
    match CamlCompiler_rust_bridge.hardware_default_host_profile () with
    | Some text -> text
    | None -> assert_failure "the bridge did not report its default host profile"
  in
  assert_bool ("the default-profile module was not admitted: " ^ out)
    (contains out "verdict=admitted");
  assert_bool ("the default machine profile was not recorded: " ^ out)
    (contains out "machine_profile_name=x86_64_h100_sxm");
  assert_bool ("the default machine profile digest was not pinned: " ^ out)
    (contains out ("machine_profile_sha256=" ^ sha256_of machine));
  assert_bool ("the default host profile was not recorded: " ^ out)
    (contains out "host_profile_name=x86_64_host");
  assert_bool ("the default host profile digest was not pinned: " ^ out)
    (contains out ("host_profile_sha256=" ^ sha256_of host))

(* EX6b: cross-call peaks. Each function fits the 48-byte space by itself
   (32-byte allocation), but the caller holds its 32 bytes across the call and
   the callee's own peak is another 32: the folded path is 64 > 48 (E6027). *)
let cross_call_bodies =
  [ "function callee(): Float64 is\n\
     \        var t: Address[Float64] := allocateBuffer(4);\n\
     \        t[0] := 1.5;\n\
     \        return peek(t);\n\
      end;";
    "function caller(): Float64 is\n\
     \        var u: Address[Float64] := allocateBuffer(4);\n\
     \        u[0] := 2.5;\n\
     \        return peek(u) + callee();\n\
      end;" ]

let test_a_cross_call_peak_is_refused _ =
  let mono = allocation_fixture ~bodies:cross_call_bodies in
  let pragmas = [ Common.LiquidPragma ("Profile", "Emit") ] in
  let codes = gate_in_child ~machine:(tiny_machine_profile 60) ~pragmas mono in
  assert_bool ("the cross-call peak was not refused as E6027 (got " ^ codes ^ ")")
    (contains codes "E6027");
  let out =
    gate_probe_in_child ~machine:(tiny_machine_profile 60) ~pragmas mono
  in
  assert_bool ("the refusal did not name the call path: " ^ out)
    (contains out "caller -> callee");
  assert_bool ("per-function admission failed first: " ^ out)
    (not (contains out "E6010"))

(* EX6b: a concrete instance method is a real function: its allocation is a
   placement (E6009 when oversized) and its peak folds into its caller (E6027
   when the caller holds bytes across the call). *)
let concrete_method_bodies =
  [ "typeclass Box(T: Type) is\n\
     \        method fill(x: T): Address[Float64];\n\
     \    end;\n\
     \    instance Box(Index) is\n\
     \        method fill(x: Index): Address[Float64] is\n\
     \            var t: Address[Float64] := allocateBuffer(4);\n\
     \            t[0] := 1.5;\n\
     \            return t;\n\
     \        end;\n\
     \    end;";
    "function caller(n: Index): Address[Float64] is\n\
     \        var u: Address[Float64] := allocateBuffer(4);\n\
     \        u[0] := peek(u);\n\
     \        return fill((1 : Index));\n\
     \    end;" ]

let test_a_concrete_method_allocation_is_charged _ =
  let mono = allocation_fixture ~bodies:concrete_method_bodies in
  let pragmas = [ Common.LiquidPragma ("Profile", "Emit") ] in
  let out = gate_probe_in_child ~machine:(tiny_machine_profile 60) ~pragmas mono in
  assert_bool ("the method call peak was not refused as E6027: " ^ out)
    (contains out "E6027");
  assert_bool ("the refusal did not name the concrete method: " ^ out)
    (contains out "caller -> concrete_method_");
  let small =
    gate_probe_in_child ~machine:(tiny_machine_profile 24) ~pragmas mono
  in
  assert_bool ("the concrete method's allocation was not a placement: " ^ small)
    (contains small "E6009");
  let admitted = gate_in_child ~machine:(tiny_machine_profile 96) ~pragmas mono in
  assert_equal "admitted" admitted

let test_sequential_calls_compose_by_max _ =
  let bodies =
    cross_call_bodies
    @ [ "function wrap(): Float64 is\n\
         \        return callee() + callee();\n\
          end;" ]
  in
  let mono = allocation_fixture ~bodies in
  let pragmas = [ Common.LiquidPragma ("Profile", "Emit") ] in
  let codes = gate_in_child ~machine:(tiny_machine_profile 96) ~pragmas mono in
  assert_equal "admitted" codes

(* EX6b: an allocating recursion cycle is unbounded (E6028). *)
let test_allocating_recursion_is_refused _ =
  let body =
    "function spin(n: Nat64): Float64 is\n\
     \        var t: Address[Float64] := allocateBuffer(4);\n\
     \        t[0] := 1.5;\n\
     \        if n > 0 then\n\
     \            return peek(t) + spin(n - 1);\n\
     \        end if;\n\
     \        return peek(t);\n\
      end;"
  in
  let mono = allocation_fixture ~bodies:[ body ] in
  let pragmas = [ Common.LiquidPragma ("Profile", "Emit") ] in
  let out = gate_probe_in_child ~machine:(tiny_machine_profile 256) ~pragmas mono in
  assert_bool ("the allocating recursion was not refused as E6028: " ^ out)
    (contains out "codes=E6028");
  assert_bool ("the recursion refusal did not name the cycle: " ^ out)
    (contains out "'spin' calls itself")

(* EX6b strict mode: a dynamic-size allocation is refused (`E6048`) by default
   and under `Liquid_Hw_Strict`; `Liquid_Hw_Relaxed` is the explicit opt-out
   that keeps the uncharged-dynamic behaviour. *)
let dynamic_allocation_body =
  "function dyn(n: Index): Float64 is\n\
   \        var t: Address[Float64] := allocateBuffer(n);\n\
   \        t[0] := 1.5;\n\
   \        return peek(t);\n\
    end;"

let test_strict_mode_refuses_dynamic_allocations _ =
  let mono, all_pragmas =
    allocation_prepared ~pragma_lines:[ "Liquid_Hw_Strict" ]
      ~bodies:[ dynamic_allocation_body ] ()
  in
  let out =
    gate_probe_in_child ~machine:(tiny_machine_profile 256) ~pragmas:all_pragmas mono
  in
  assert_bool ("the dynamic allocation was not refused as E6048: " ^ out)
    (contains out "codes=E6048");
  assert_bool ("the strict refusal did not name the allocation: " ^ out)
    (contains out "alloc t");
  let default_out =
    gate_probe_in_child ~machine:(tiny_machine_profile 256) ~pragmas:[] mono
  in
  assert_bool ("the default build did not refuse the dynamic allocation E6048: "
               ^ default_out)
    (contains default_out "codes=E6048");
  let mono_relaxed, relaxed_pragmas =
    allocation_prepared ~pragma_lines:[ "Liquid_Hw_Relaxed" ]
      ~bodies:[ dynamic_allocation_body ] ()
  in
  let relaxed =
    gate_in_child ~machine:(tiny_machine_profile 256)
      ~pragmas:relaxed_pragmas mono_relaxed
  in
  assert_equal "admitted" relaxed

(* EX6b: explicit host `step_max`/`stack_max` ceilings refuse the gate's own
   `steps`/`depth` figures (E6047). *)
let test_host_ceilings_refuse_the_walk_and_depth _ =
  let host =
    {|{"name":"host_tight","compiler_arena":4096,"stack_max":1,"step_max":1,"provenance":{"kind":"spec","source":"EX6 tight fixture"}}|}
  in
  let mono, pragmas =
    allocation_prepared
      ~pragma_lines:[ Printf.sprintf "Liquid_Sku(%S)" (tiny_machine_profile 256) ]
      ~bodies:[ escaping_allocation_body 4 ] ()
  in
  let out = gate_probe_in_child ~host ~pragmas mono in
  assert_bool ("the host step ceiling was not refused as E6047: " ^ out)
    (contains out "codes=E6047");
  assert_bool ("the step ceiling refusal did not name StepMax: " ^ out)
    (contains out "StepMax");
  assert_bool ("the stack ceiling refusal did not name StackMax: " ^ out)
    (contains out "StackMax")

(* EX6b: a declared capacity contract is the cut point for a recursive group:
   `pragma Liquid_Hw_Requires(Function => "countdown", Bytes => "32")` bounds
   countdown's working set to 32 bytes. Its allocation happens after the
   recursive call (so the call holds 0 bytes), and callers compose against the
   declared bound rather than the unbounded cycle. *)
let hw_requires fn bytes =
  Printf.sprintf "Liquid_Hw_Requires(Function => \"%s\", Bytes => \"%d\")" fn
    bytes

let contracted_recursive_body =
  "function countdown(n: Nat64): Float64 is\n\
   \        var x: Float64 := 0.0;\n\
   \        if n > 0 then\n\
   \            x := countdown(n - 1);\n\
   \        end if;\n\
   \        var t: Address[Float64] := allocateBuffer(4);\n\
   \        t[0] := 1.5;\n\
   \        return peek(t) + x;\n\
    end;"

let test_a_capacity_contract_cuts_recursive_admission _ =
  let mono, pragmas =
    allocation_prepared
      ~pragma_lines:[ hw_requires "countdown" 32 ]
      ~bodies:[ contracted_recursive_body ] ()
  in
  let out = gate_probe_in_child ~machine:(tiny_machine_profile 96) ~pragmas mono in
  assert_bool ("the contracted recursion was not admitted: " ^ out)
    (contains out "verdict=admitted");
  assert_bool ("the contracted recursion still hit E6028: " ^ out)
    (not (contains out "E6028"))

let test_a_capacity_contract_is_a_cut_point_for_callers _ =
  let outer =
    "function outer(): Float64 is\n\
     \        var u: Address[Float64] := allocateBuffer(6);\n\
     \        u[0] := 2.5;\n\
     \        return peek(u) + countdown(2);\n\
      end;"
  in
  let mono, pragmas =
    allocation_prepared
      ~pragma_lines:[ hw_requires "countdown" 32 ]
      ~bodies:[ contracted_recursive_body; outer ] ()
  in
  (* Each function fits 72 bytes alone (allocation plus locals); the caller
     holds 48 bytes across the call and the declared contract is 32: 80 > 72. *)
  let out = gate_probe_in_child ~machine:(tiny_machine_profile 72) ~pragmas mono in
  assert_bool ("a caller over the contracted bound was not refused E6027: " ^ out)
    (contains out "E6027");
  assert_bool ("per-function admission failed first: " ^ out)
    (not (contains out "E6010"));
  assert_bool ("the refusal did not compose against the contract: " ^ out)
    (contains out "outer -> countdown")

(* EX6b: when a caller is refused E6027 against a contracted callee, the
   refusal names the callee's declared contract, not its smaller own peak,
   so the named figures add up to the reported peak. *)
let test_a_contracted_terminal_is_named_by_its_contract _ =
  let outer =
    "function outer(): Float64 is\n\
     \        var u: Address[Float64] := allocateBuffer(6);\n\
     \        u[0] := 2.5;\n\
     \        return peek(u) + countdown(2);\n\
      end;"
  in
  let mono, pragmas =
    allocation_prepared
      ~pragma_lines:[ hw_requires "countdown" 48 ]
      ~bodies:[ contracted_recursive_body; outer ] ()
  in
  (* outer holds 48 bytes across the call and the declared contract is 48:
     96 > 72. countdown's own peak is only 32. *)
  let out = gate_probe_in_child ~machine:(tiny_machine_profile 72) ~pragmas mono in
  assert_bool ("a caller over the contracted bound was not refused E6027: " ^ out)
    (contains out "E6027");
  assert_bool ("the refusal did not name the call path: " ^ out)
    (contains out "outer -> countdown");
  assert_bool ("the refusal did not name the contract bound: " ^ out)
    (contains out "bounded by its 48 byte capacity contract");
  assert_bool ("the refusal still stated the smaller self peak: " ^ out)
    (not (contains out "itself peaks at"))

(* EX6b: a foreign function has no body to walk, so a declared capacity
   contract is its whole summary. Calls to it fold against that bound (E6027
   when the caller holds bytes across the call), and a foreign call with no
   contract stays unknown and contributes nothing. *)
let foreign_callee_body =
  "pragma Foreign_Import(External_Name => \"foreign_value\");\n\
     \        function foreign_value(): Float64 is end;"

let foreign_caller_body =
  "function outer(): Float64 is\n\
     \        var u: Address[Float64] := allocateBuffer(6);\n\
     \        u[0] := 2.5;\n\
     \        return peek(u) + foreign_value();\n\
      end;"

let test_a_foreign_contract_is_a_cut_point_for_callers _ =
  let mono, pragmas =
    allocation_prepared
      ~pragma_lines:[ hw_requires "foreign_value" 32 ]
      ~bodies:[ foreign_callee_body; foreign_caller_body ] ()
  in
  let out = gate_probe_in_child ~machine:(tiny_machine_profile 72) ~pragmas mono in
  assert_bool ("a caller over the foreign contract was not refused E6027: " ^ out)
    (contains out "E6027");
  assert_bool ("per-function admission failed first: " ^ out)
    (not (contains out "E6010"));
  assert_bool ("the refusal did not compose against the foreign contract: " ^ out)
    (contains out "outer -> foreign_value");
  let admitted =
    gate_probe_in_child ~machine:(tiny_machine_profile 96) ~pragmas mono
  in
  assert_bool ("the foreign contract was not admitted under a larger space: " ^ admitted)
    (contains admitted "verdict=admitted");
  let mono_free, free_pragmas =
    allocation_prepared
      ~bodies:[ foreign_callee_body; foreign_caller_body ] ()
  in
  let free_out =
    gate_probe_in_child ~machine:(tiny_machine_profile 72) ~pragmas:free_pragmas
      mono_free
  in
  assert_bool ("an uncontracted foreign call should contribute nothing: " ^ free_out)
    (contains free_out "verdict=admitted")

(* EX6b: an imported function lives in another module, so the caller module
   has no body to walk for it. A declared capacity contract naming that
   imported callee bounds it: the caller composes against the bound (E6027
   when it holds bytes across the call), while an uncontracted imported call
   stays unknown and contributes nothing. *)
let imported_call_prepared ?(pragma_lines = []) ?(local_assist = false) () =
  let declared =
    String.concat ""
      (List.map (fun pragma -> "pragma " ^ pragma ^ ";\n\n") pragma_lines)
  in
  let env = Compiler.cenv Compiler.empty_compiler in
  let helper_source =
    Compiler.TwoFileModuleSource
      { int_filename = "External.aui";
        int_code =
          "module External is\n\
           \    function assist(): Float64;\n\
           end module.\n";
        body_filename = "External.aum";
        body_code =
          "module body External is\n\
           \    function assist(): Float64 is\n\
           \        return 1.0;\n\
           \    end;\n\
           end module body.\n" }
  in
  let (env, _) = Compiler.prepare_module env helper_source in
  let local_assist_code =
    if local_assist then
      "    function assist(): Float64 is\n\
       \        return 2.0;\n\
       \    end;\n"
    else ""
  in
  let caller_code =
    declared
    ^ "pragma Unsafe_Module;\n\n\
       import Austral.Memory (Address, allocateBuffer);\n\n\
       import External (assist as help);\n\n\
       module body Caller is\n\
       \    function peek(p: Address[Float64]): Float64 is\n\
       \        return p[0];\n\
       \    end;\n"
    ^ local_assist_code
    ^ "    function outer(): Float64 is\n\
       \        var u: Address[Float64] := allocateBuffer(6);\n\
       \        u[0] := 2.5;\n\
       \        return peek(u) + help();\n\
       \    end;\n\
       end module body.\n"
  in
  let caller_source =
    Compiler.BodyModuleSource { body_filename = "Caller.aum";
                                body_code = caller_code }
  in
  let (_, prepared) = Compiler.prepare_module env caller_source in
  (prepared.Compiler.prepared_mono, prepared.Compiler.prepared_pragmas)

let test_an_imported_contract_is_a_cut_point_for_callers _ =
  let mono, pragmas =
    imported_call_prepared ~pragma_lines:[ hw_requires "assist" 32 ] ()
  in
  let out = gate_probe_in_child ~machine:(tiny_machine_profile 72) ~pragmas mono in
  assert_bool ("a caller over the imported contract was not refused E6027: " ^ out)
    (contains out "E6027");
  assert_bool ("the refusal did not compose against the imported contract: " ^ out)
    (contains out "outer -> assist");
  let admitted =
    gate_probe_in_child ~machine:(tiny_machine_profile 96) ~pragmas mono
  in
  assert_bool ("the imported contract was not admitted under a larger space: "
               ^ admitted)
    (contains admitted "verdict=admitted");
  let mono_free, free_pragmas = imported_call_prepared () in
  let free_out =
    gate_probe_in_child ~machine:(tiny_machine_profile 72) ~pragmas:free_pragmas
      mono_free
  in
  assert_bool ("an uncontracted imported call should contribute nothing: "
               ^ free_out)
    (contains free_out "verdict=admitted")

(* EX6b: an explicit `Liquid_Hw_Strict` module refuses calls to foreign or
   imported functions that have no declared capacity contract (`E6052`), while
   a contracted callee is still admitted and a module without the strict
   marker keeps the unknown-extern behaviour (the callee contributes nothing). *)
let test_strict_mode_refuses_uncontracted_calls _ =
  let mono_foreign, strict_foreign =
    allocation_prepared ~pragma_lines:[ "Liquid_Hw_Strict" ]
      ~bodies:[ foreign_callee_body; foreign_caller_body ] ()
  in
  let out =
    gate_probe_in_child ~machine:(tiny_machine_profile 72) ~pragmas:strict_foreign
      mono_foreign
  in
  assert_bool ("the uncontracted foreign call was not refused E6052: " ^ out)
    (contains out "E6052");
  assert_bool ("the strict refusal did not name the caller and callee: " ^ out)
    (contains out "'outer': foreign_value");
  let mono_contracted, contracted_pragmas =
    allocation_prepared
      ~pragma_lines:[ "Liquid_Hw_Strict"; hw_requires "foreign_value" 32 ]
      ~bodies:[ foreign_callee_body; foreign_caller_body ] ()
  in
  let admitted =
    gate_probe_in_child ~machine:(tiny_machine_profile 96)
      ~pragmas:contracted_pragmas mono_contracted
  in
  assert_bool ("a contracted callee was not admitted under strict mode: "
               ^ admitted)
    (contains admitted "verdict=admitted");
  let mono_imported, strict_imported =
    imported_call_prepared ~pragma_lines:[ "Liquid_Hw_Strict" ] ()
  in
  let out_imported =
    gate_probe_in_child ~machine:(tiny_machine_profile 72)
      ~pragmas:strict_imported mono_imported
  in
  assert_bool ("the uncontracted imported call was not refused E6052: "
               ^ out_imported)
    (contains out_imported "E6052");
  assert_bool ("the strict refusal did not name the imported callee: "
               ^ out_imported)
    (contains out_imported "'outer': assist");
  let mono_free, free_pragmas =
    allocation_prepared ~bodies:[ foreign_callee_body; foreign_caller_body ] ()
  in
  let free_out =
    gate_probe_in_child ~machine:(tiny_machine_profile 72) ~pragmas:free_pragmas
      mono_free
  in
  assert_bool ("an uncontracted call without the strict marker was refused: "
               ^ free_out)
    (contains free_out "verdict=admitted")

(* EX6b: a contract on an imported callee may name the function by its
   declaration name or by the nickname the module imported it under. *)
let test_an_imported_alias_contract_matches_either_name _ =
  let mono, pragmas =
    imported_call_prepared ~pragma_lines:[ hw_requires "help" 32 ] ()
  in
  let out = gate_probe_in_child ~machine:(tiny_machine_profile 72) ~pragmas mono in
  assert_bool ("the alias-named contract was not refused E6027: " ^ out)
    (contains out "E6027");
  assert_bool ("the refusal did not compose against the alias contract: " ^ out)
    (contains out "outer -> help");
  let admitted =
    gate_probe_in_child ~machine:(tiny_machine_profile 96) ~pragmas mono
  in
  assert_bool ("the alias-named contract was not admitted under a larger space: "
               ^ admitted)
    (contains admitted "verdict=admitted");
  let mono_strict, strict_pragmas =
    imported_call_prepared ~pragma_lines:[ "Liquid_Hw_Strict"; hw_requires "help" 32 ] ()
  in
  let strict_admitted =
    gate_probe_in_child ~machine:(tiny_machine_profile 96)
      ~pragmas:strict_pragmas mono_strict
  in
  assert_bool ("an alias-named contract did not cover the strict call: "
               ^ strict_admitted)
    (contains strict_admitted "verdict=admitted");
  let mono_conflict, conflict_pragmas =
    imported_call_prepared
      ~pragma_lines:[ hw_requires "assist" 32; hw_requires "help" 64 ] ()
  in
  let conflict_out =
    gate_probe_in_child ~machine:(tiny_machine_profile 96)
      ~pragmas:conflict_pragmas mono_conflict
  in
  assert_bool ("two different bounds for one imported callee were not refused E6001: "
               ^ conflict_out)
    (contains conflict_out "E6001");
  assert_bool ("the alias conflict did not name the import nickname: " ^ conflict_out)
    (contains conflict_out "import nickname");
  let mono_agree, agree_pragmas =
    imported_call_prepared
      ~pragma_lines:[ hw_requires "assist" 32; hw_requires "help" 32 ] ()
  in
  let agree_admitted =
    gate_probe_in_child ~machine:(tiny_machine_profile 96)
      ~pragmas:agree_pragmas mono_agree
  in
  assert_bool ("matching alias bounds were refused: " ^ agree_admitted)
    (contains agree_admitted "verdict=admitted")

(* EX6b: a local declaration owns its source name. When an imported callee's
   declaration name matches a local function, a contract on that name belongs
   to the local function: it does not bound the imported call (which must be
   named by its import nickname), and it does not conflict with a nickname
   contract. *)
let test_a_local_function_shadows_an_imported_declaration_name _ =
  let mono_strict, strict_pragmas =
    imported_call_prepared ~local_assist:true
      ~pragma_lines:[ "Liquid_Hw_Strict"; hw_requires "assist" 32 ] ()
  in
  let strict_out =
    gate_probe_in_child ~machine:(tiny_machine_profile 96)
      ~pragmas:strict_pragmas mono_strict
  in
  assert_bool ("a local function's contract covered the shadowed imported call: "
               ^ strict_out)
    (contains strict_out "E6052");
  assert_bool ("the strict refusal did not name the imported callee: " ^ strict_out)
    (contains strict_out "'outer': assist");
  let mono_alias_strict, alias_strict_pragmas =
    imported_call_prepared ~local_assist:true
      ~pragma_lines:[ "Liquid_Hw_Strict"; hw_requires "help" 32 ] ()
  in
  let alias_admitted =
    gate_probe_in_child ~machine:(tiny_machine_profile 96)
      ~pragmas:alias_strict_pragmas mono_alias_strict
  in
  assert_bool ("the nickname contract did not cover the shadowed imported call: "
               ^ alias_admitted)
    (contains alias_admitted "verdict=admitted");
  let mono_shadow, shadow_pragmas =
    imported_call_prepared ~local_assist:true
      ~pragma_lines:[ hw_requires "assist" 32 ] ()
  in
  let shadow_out =
    gate_probe_in_child ~machine:(tiny_machine_profile 72)
      ~pragmas:shadow_pragmas mono_shadow
  in
  assert_bool ("a shadowed local contract bounded the imported call: " ^ shadow_out)
    (contains shadow_out "verdict=admitted");
  let mono_pair, pair_pragmas =
    imported_call_prepared ~local_assist:true
      ~pragma_lines:[ hw_requires "assist" 32; hw_requires "help" 64 ] ()
  in
  let pair_out =
    gate_probe_in_child ~machine:(tiny_machine_profile 96)
      ~pragmas:pair_pragmas mono_pair
  in
  assert_bool ("a local function contract conflicted with the nickname contract: "
               ^ pair_out)
    (not (contains pair_out "E6001"));
  assert_bool ("the nickname contract did not compose against the imported call: "
               ^ pair_out)
    (contains pair_out "outer -> help")

(* EX6b: an imported instance method is not a local declaration either. A
   contract naming that method bounds callers, and strict mode refuses an
   uncontracted imported method call. *)
let imported_method_prepared ?(pragma_lines = []) () =
  let declared =
    String.concat ""
      (List.map (fun pragma -> "pragma " ^ pragma ^ ";\n\n") pragma_lines)
  in
  let env = Compiler.cenv Compiler.empty_compiler in
  let helper_source =
    Compiler.TwoFileModuleSource
      { int_filename = "External.aui";
        int_code =
          "module External is\n\
           \    typeclass Assist(T: Type) is\n\
           \        method assist(x: T): Float64;\n\
           \    end;\n\
           \    instance Assist(Index);\n\
           end module.\n";
        body_filename = "External.aum";
        body_code =
          "module body External is\n\
           \    instance Assist(Index) is\n\
           \        method assist(x: Index): Float64 is\n\
           \            return 1.0;\n\
           \        end;\n\
           \    end;\n\
           end module body.\n" }
  in
  let (env, _) = Compiler.prepare_module env helper_source in
  let caller_code =
    declared
    ^ "pragma Unsafe_Module;\n\n\
       import Austral.Memory (Address, allocateBuffer);\n\n\
       import External (assist);\n\n\
       module body Caller is\n\
       \    function peek(p: Address[Float64]): Float64 is\n\
       \        return p[0];\n\
       \    end;\n\
       \    function outer(): Float64 is\n\
       \        var u: Address[Float64] := allocateBuffer(6);\n\
       \        u[0] := 2.5;\n\
       \        return peek(u) + assist((1 : Index));\n\
       \    end;\n\
       end module body.\n"
  in
  let caller_source =
    Compiler.BodyModuleSource { body_filename = "Caller.aum";
                                body_code = caller_code }
  in
  let (_, prepared) = Compiler.prepare_module env caller_source in
  (prepared.Compiler.prepared_mono, prepared.Compiler.prepared_pragmas)

let test_an_imported_method_contract_is_a_cut_point_for_callers _ =
  let mono, pragmas =
    imported_method_prepared ~pragma_lines:[ hw_requires "assist" 32 ] ()
  in
  let out = gate_probe_in_child ~machine:(tiny_machine_profile 72) ~pragmas mono in
  assert_bool ("a caller over the imported method contract was not refused E6027: " ^ out)
    (contains out "E6027");
  assert_bool ("the method refusal did not compose against the contract: " ^ out)
    (contains out "outer -> assist");
  let admitted =
    gate_probe_in_child ~machine:(tiny_machine_profile 96) ~pragmas mono
  in
  assert_bool ("the imported method contract was not admitted under a larger space: "
               ^ admitted)
    (contains admitted "verdict=admitted");
  let mono_free, free_pragmas = imported_method_prepared () in
  let free_out =
    gate_probe_in_child ~machine:(tiny_machine_profile 72) ~pragmas:free_pragmas
      mono_free
  in
  assert_bool ("an uncontracted imported method call should stay unknown: "
               ^ free_out)
    (contains free_out "verdict=admitted");
  let mono_strict, strict_pragmas =
    imported_method_prepared ~pragma_lines:[ "Liquid_Hw_Strict" ] ()
  in
  let strict_out =
    gate_probe_in_child ~machine:(tiny_machine_profile 72)
      ~pragmas:strict_pragmas mono_strict
  in
  assert_bool ("strict mode did not refuse the uncontracted imported method: "
               ^ strict_out)
    (contains strict_out "E6052");
  assert_bool ("the strict refusal did not name the imported method: " ^ strict_out)
    (contains strict_out "'outer': assist");
  let mono_strict_ok, strict_ok_pragmas =
    imported_method_prepared
      ~pragma_lines:[ "Liquid_Hw_Strict"; hw_requires "assist" 32 ] ()
  in
  let strict_admitted =
    gate_probe_in_child ~machine:(tiny_machine_profile 96)
      ~pragmas:strict_ok_pragmas mono_strict_ok
  in
  assert_bool ("the imported method contract did not cover the strict call: "
               ^ strict_admitted)
    (contains strict_admitted "verdict=admitted")

(* EX6b: a capacity contract may name a local concrete instance method by its
   source name. The contract applies to the method's own summary: callers
   compose against the declared bound (E6027 under 96 with an 80-byte contract,
   admitted under 128), and a bound below the method's own peak refuses E6049. *)
let test_a_local_method_contract_binds_its_summary _ =
  let mono, pragmas =
    allocation_prepared ~pragma_lines:[ hw_requires "fill" 80 ]
      ~bodies:concrete_method_bodies ()
  in
  let out =
    gate_probe_in_child ~machine:(tiny_machine_profile 96) ~pragmas mono
  in
  assert_bool ("a caller over the local method contract was not refused E6027: " ^ out)
    (contains out "E6027");
  assert_bool ("the local method contract did not compose against the bound: " ^ out)
    (contains out "caller -> concrete_method_");
  let admitted =
    gate_probe_in_child ~machine:(tiny_machine_profile 128) ~pragmas mono
  in
  assert_bool ("the local method contract was not admitted under 128: " ^ admitted)
    (contains admitted "verdict=admitted");
  let mono_small, small_pragmas =
    allocation_prepared ~pragma_lines:[ hw_requires "fill" 16 ]
      ~bodies:concrete_method_bodies ()
  in
  let small_out =
    gate_probe_in_child ~machine:(tiny_machine_profile 128)
      ~pragmas:small_pragmas mono_small
  in
  assert_bool ("a method contract below the method peak was not refused E6049: "
               ^ small_out)
    (contains small_out "E6049");
  assert_bool ("the local method contract name was treated as unknown: " ^ small_out)
    (not (contains small_out "E6001"))

let test_a_too_small_capacity_contract_is_refused _ =
  let mono, pragmas =
    allocation_prepared
      ~pragma_lines:[ hw_requires "countdown" 16 ]
      ~bodies:[ contracted_recursive_body ] ()
  in
  let out = gate_probe_in_child ~machine:(tiny_machine_profile 96) ~pragmas mono in
  assert_bool ("the unmet contract was not refused as E6049: " ^ out)
    (contains out "codes=E6049");
  assert_bool ("the refusal did not name the own peak: " ^ out)
    (contains out "its own peak is 32 bytes")

let test_a_capacity_contract_must_hold_across_recursion _ =
  let spin =
    "function spin(n: Nat64): Float64 is\n\
     \        var t: Address[Float64] := allocateBuffer(4);\n\
     \        t[0] := 1.5;\n\
     \        if n > 0 then\n\
     \            return peek(t) + spin(n - 1);\n\
     \        end if;\n\
     \        return peek(t);\n\
      end;"
  in
  let mono, pragmas =
    allocation_prepared
      ~pragma_lines:[ hw_requires "spin" 64 ]
      ~bodies:[ spin ] ()
  in
  let out = gate_probe_in_child ~machine:(tiny_machine_profile 256) ~pragmas mono in
  assert_bool ("a contract that ignores held-across bytes was not refused: " ^ out)
    (contains out "codes=E6049");
  assert_bool ("the refusal did not name the held-across bytes: " ^ out)
    (contains out "holds 32 bytes across its call to 'spin'");
  assert_bool ("the violated contract still reported E6028: " ^ out)
    (not (contains out "E6028"))

(* EX6b: the contract fold's sums must not wrap on a host-int-sized bound.
   A recursive function that holds 32 bytes across its call cannot meet a
   contract of `max_int` bytes with a capacity of `max_int` bytes, because
   32 + `max_int` is over the contract. Plain OCaml int addition wrapped the
   sum negative and admitted it. *)
let test_an_overflowing_contract_reach_is_refused _ =
  let spin =
    "function spin(n: Nat64): Float64 is\n\
     \        var t: Address[Float64] := allocateBuffer(4);\n\
     \        t[0] := 1.5;\n\
     \        if n > 0 then\n\
     \            return peek(t) + spin(n - 1);\n\
     \        end if;\n\
     \        return peek(t);\n\
      end;"
  in
  let mono, pragmas =
    allocation_prepared
      ~pragma_lines:[ hw_requires "spin" max_int ]
      ~bodies:[ spin ] ()
  in
  let out =
    gate_probe_in_child ~machine:(tiny_machine_profile max_int) ~pragmas mono
  in
  assert_bool ("the overflowing contract reach was not refused E6049: " ^ out)
    (contains out "codes=E6049");
  assert_bool ("the refusal did not name the held-across bytes: " ^ out)
    (contains out "holds 32 bytes across its call to 'spin'");
  assert_bool ("the refusal did not name the wrapped bound: " ^ out)
    (contains out "contract is 4611686018427387903 bytes");
  assert_bool ("the violated contract still reported E6028: " ^ out)
    (not (contains out "E6028"))

let test_conflicting_capacity_contracts_are_refused _ =
  let mono, pragmas =
    allocation_prepared
      ~pragma_lines:
        [ hw_requires "countdown" 32; hw_requires "countdown" 64 ]
      ~bodies:[ contracted_recursive_body ] ()
  in
  let out = gate_probe_in_child ~pragmas mono in
  assert_bool ("the conflict was not refused as E6001: " ^ out)
    (contains out "codes=E6001");
  assert_bool ("the conflict refusal did not name the two bounds: " ^ out)
    (contains out "declared both 32 and 64 bytes")

(* EX6b: an optional `Depth => "<d>"` turns a capacity contract into a
   depth-parameterized bound. The recursive group may hold bytes across its
   recursive call, and `Bytes` is the peak reachable at that declared depth
   (each activation keeps its 32-byte buffer live across the call, so depth 2
   reaches 64 bytes and depth 3 reaches 96). *)
let hw_requires_depth fn bytes depth =
  Printf.sprintf
    "Liquid_Hw_Requires(Function => \"%s\", Bytes => \"%d\", Depth => \"%d\")"
    fn bytes depth

let growing_recursive_body =
  "function spin(n: Nat64): Float64 is\n\
   \        var t: Address[Float64] := allocateBuffer(4);\n\
   \        t[0] := 1.5;\n\
   \        if n > 0 then\n\
   \            return peek(t) + spin(n - 1);\n\
   \        end if;\n\
   \        return peek(t);\n\
    end;"

let test_a_depth_parameterized_contract_admits_growing_recursion _ =
  let mono, pragmas =
    allocation_prepared
      ~pragma_lines:[ hw_requires_depth "spin" 64 2 ]
      ~bodies:[ growing_recursive_body ] ()
  in
  let out = gate_probe_in_child ~machine:(tiny_machine_profile 256) ~pragmas mono in
  assert_bool ("the depth-2 contract was not admitted: " ^ out)
    (contains out "verdict=admitted");
  assert_bool ("the admitted recursion still hit E6028: " ^ out)
    (not (contains out "E6028"))

let test_a_depth_parameterized_contract_checks_the_depth _ =
  let mono, pragmas =
    allocation_prepared
      ~pragma_lines:[ hw_requires_depth "spin" 64 3 ]
      ~bodies:[ growing_recursive_body ] ()
  in
  let out = gate_probe_in_child ~machine:(tiny_machine_profile 256) ~pragmas mono in
  assert_bool ("a depth-3 contract over a 64 byte bound was not refused E6049: " ^ out)
    (contains out "codes=E6049");
  assert_bool ("the refusal did not name the depth and working set: " ^ out)
    (contains out "for depth 3" && contains out "reaches 96 bytes")

(* EX6b: a huge declared `Depth` is checked without iterating once per depth
   step: the reach at depth 1000000000 is computed directly (32 bytes per
   activation, so 32000000000 bytes) and the contract is refused E6049. *)
let test_a_huge_depth_contract_does_not_stall_the_gate _ =
  let mono, pragmas =
    allocation_prepared
      ~pragma_lines:[ hw_requires_depth "spin" 64 1000000000 ]
      ~bodies:[ growing_recursive_body ] ()
  in
  let out =
    gate_probe_in_child ~machine:(tiny_machine_profile 256) ~pragmas mono
  in
  assert_bool ("the huge-depth contract was not refused E6049: " ^ out)
    (contains out "codes=E6049");
  assert_bool ("the refusal did not name the depth and reach: " ^ out)
    (contains out "for depth 1000000000"
     && contains out "reaches 32000000000 bytes")

let test_a_duplicate_capacity_contract_field_is_refused _ =
  let aum =
    "pragma Liquid_Hw_Requires(Function => \"countdown\", \
     Function => \"spin\", Bytes => \"32\");\n\n\
     pragma Unsafe_Module;\n\n\
     import Austral.Memory (Address, allocateBuffer);\n\n\
     module body Tiles is\n\
     \    function countdown(n: Nat64): Float64 is\n\
     \        return 0.0;\n\
     \    end;\n\
     end module body.\n"
  in
  match prepare_source aum with
  | _ -> assert_failure "a duplicate capacity-contract field was accepted"
  | exception Error.Austral_error e ->
      assert_bool
        ("the duplicate-field refusal did not name the pragma: " ^ error_text e)
        (contains (error_text e) "Liquid_Hw_Requires")

(* EX6b: an `Allocation => "0"` bound would charge a dynamic-size
   allocation zero bytes and admit it, so the pragma parser refuses it like a
   zero `Depth`. *)
let test_a_zero_allocation_bound_is_refused _ =
  let aum =
    "pragma Liquid_Hw_Requires(Function => \"countdown\", Bytes => \"32\", \
     Allocation => \"0\");\n\n\
     pragma Unsafe_Module;\n\n\
     import Austral.Memory (Address, allocateBuffer);\n\n\
     module body Tiles is\n\
     \    function countdown(n: Nat64): Float64 is\n\
     \        return 0.0;\n\
     \    end;\n\
     end module body.\n"
  in
  match prepare_source aum with
  | _ -> assert_failure "a zero allocation bound was accepted"
  | exception Error.Austral_error e ->
      assert_bool
        ("the zero-bound refusal did not name the pragma: " ^ error_text e)
        (contains (error_text e) "Liquid_Hw_Requires")

(* EX6b: `gate ~pragmas` can be called without the pragma parser, so the gate
   validates a contract's values itself. An `Allocation => "0"`, a zero
   `Depth` or a negative `Bytes` would otherwise charge zero bytes and admit a
   dynamic-size allocation; the gate now refuses each as `E6001`. *)
let test_an_invalid_gate_contract_is_refused _ =
  let mono = allocation_fixture ~bodies:[ dynamic_allocation_body ] in
  let probe value =
    gate_probe_in_child ~machine:(tiny_machine_profile 256)
      ~pragmas:
        [ Common.LiquidPragma ("Profile", "Emit");
          Common.LiquidPragma ("Hw_Requires", value) ]
      mono
  in
  let control = probe "dyn=64;alloc=64" in
  assert_bool ("the valid control contract was not admitted: " ^ control)
    (contains control "verdict=admitted");
  List.iter
    (fun value ->
      let out = probe value in
      assert_bool
        (Printf.sprintf "the invalid contract `%s` was not refused E6001: %s"
           value out)
        (contains out "codes=E6001");
      assert_bool
        (Printf.sprintf "the refusal did not name the invalid contract: %s" out)
        (contains out "not a valid capacity contract"))
    [ "dyn=32;alloc=0"; "dyn=32;depth=0"; "dyn=-1" ]

let test_conflicting_capacity_contract_depths_are_refused _ =
  let mono, pragmas =
    allocation_prepared
      ~pragma_lines:
        [ hw_requires "spin" 64; hw_requires_depth "spin" 64 2 ]
      ~bodies:[ growing_recursive_body ] ()
  in
  let out = gate_probe_in_child ~pragmas mono in
  assert_bool ("the depth conflict was not refused as E6001: " ^ out)
    (contains out "codes=E6001");
  assert_bool ("the conflict refusal did not name the two depths: " ^ out)
    (contains out "both no Depth and Depth 2")

(* EX6b: an optional `Allocation => "M"` declares an upper bound for each
   dynamic-size allocation in that function. The summary charges the bound, so
   a strict module can admit the allocation instead of refusing it `E6048`, and
   the contract's own `Bytes` bound is checked against the charged peak. *)
let hw_requires_alloc fn bytes alloc =
  Printf.sprintf
    "Liquid_Hw_Requires(Function => \"%s\", Bytes => \"%d\", Allocation => \"%d\")"
    fn bytes alloc

let test_strict_and_relaxed_markers_conflict _ =
  let mono, pragmas =
    allocation_prepared
      ~pragma_lines:[ "Liquid_Hw_Strict"; "Liquid_Hw_Relaxed" ]
      ~bodies:[ escaping_allocation_body 4 ] ()
  in
  let out = gate_probe_in_child ~pragmas mono in
  assert_bool ("the contradictory markers were not refused E6001: " ^ out)
    (contains out "codes=E6001")

let test_an_allocation_bound_covers_a_dynamic_shape _ =
  let mono, pragmas =
    allocation_prepared
      ~pragma_lines:[ "Liquid_Hw_Strict"; hw_requires_alloc "dyn" 64 64 ]
      ~bodies:[ dynamic_allocation_body ] ()
  in
  let out = gate_probe_in_child ~machine:(tiny_machine_profile 256) ~pragmas mono in
  assert_bool ("the bounded dynamic allocation was not admitted: " ^ out)
    (contains out "verdict=admitted");
  assert_bool ("the covered dynamic allocation still hit E6048: " ^ out)
    (not (contains out "E6048"))

let test_an_allocation_bound_is_checked_against_the_contract _ =
  let mono, pragmas =
    allocation_prepared
      ~pragma_lines:[ hw_requires_alloc "dyn" 32 64 ]
      ~bodies:[ dynamic_allocation_body ] ()
  in
  let out = gate_probe_in_child ~machine:(tiny_machine_profile 256) ~pragmas mono in
  assert_bool ("an allocation bound over the contract was not refused E6049: " ^ out)
    (contains out "codes=E6049");
  assert_bool ("the refusal did not name the charged peak: " ^ out)
    (contains out "its own peak is 64 bytes")

(* EX6b: a dynamic allocation covered by an `Allocation` bound is charged in
   the placement plan at that bound, not only in the cross-call fold. The
   placement peak includes the declared bytes, so a bounded dynamic allocation
   plus the function's words over the SKU capacity refuses E6010. *)
let test_an_allocation_bound_is_charged_in_the_placement_plan _ =
  let mono, pragmas =
    allocation_prepared
      ~pragma_lines:[ "Liquid_Hw_Strict"; hw_requires_alloc "dyn" 64 64 ]
      ~bodies:[ dynamic_allocation_body ] ()
  in
  let out = gate_probe_in_child ~machine:(tiny_machine_profile 72) ~pragmas mono in
  assert_bool ("a bounded dynamic allocation over the capacity was not refused: " ^ out)
    (contains out "E6010");
  assert_bool ("the bounded dynamic allocation hit E6049 instead: " ^ out)
    (not (contains out "E6049"));
  let admitted =
    gate_probe_in_child ~machine:(tiny_machine_profile 128) ~pragmas mono
  in
  assert_bool ("the bounded dynamic allocation was refused under 128: " ^ admitted)
    (contains admitted "verdict=admitted")

let test_conflicting_allocation_bounds_are_refused _ =
  let mono, pragmas =
    allocation_prepared
      ~pragma_lines:
        [ hw_requires_alloc "dyn" 64 64; hw_requires_alloc "dyn" 64 32 ]
      ~bodies:[ dynamic_allocation_body ] ()
  in
  let out = gate_probe_in_child ~pragmas mono in
  assert_bool ("the allocation-bound conflict was not refused as E6001: " ^ out)
    (contains out "codes=E6001");
  assert_bool ("the conflict refusal did not name the two bounds: " ^ out)
    (contains out "allocation bound 64 bytes and allocation bound 32 bytes")

(* EX6b: a dynamic-size allocation is seen in every expression position, not
   only when it is bound to a local. `return allocateBuffer(n)` is refused by
   the default check and `Liquid_Hw_Strict` (`E6048`) and its `Allocation` bound
   is charged in the function summary (`E6049` when the bound exceeds `Bytes`). *)
let unbound_dynamic_allocation_body =
  "function dyn_return(n: Index): Address[Float64] is\n\
   \        return allocateBuffer(n);\n\
    end;"

let test_strict_mode_refuses_an_unbound_dynamic_allocation _ =
  let mono, all_pragmas =
    allocation_prepared ~pragma_lines:[ "Liquid_Hw_Strict" ]
      ~bodies:[ unbound_dynamic_allocation_body ] ()
  in
  let out =
    gate_probe_in_child ~machine:(tiny_machine_profile 256) ~pragmas:all_pragmas mono
  in
  assert_bool ("the returned dynamic allocation was not refused E6048: " ^ out)
    (contains out "codes=E6048");
  assert_bool ("the strict refusal did not name the allocation: " ^ out)
    (contains out "dynamic allocation");
  let default_out =
    gate_probe_in_child ~machine:(tiny_machine_profile 256) ~pragmas:[] mono
  in
  assert_bool ("the default build did not refuse the returned allocation E6048: "
               ^ default_out)
    (contains default_out "codes=E6048");
  let mono_relaxed, relaxed_pragmas =
    allocation_prepared ~pragma_lines:[ "Liquid_Hw_Relaxed" ]
      ~bodies:[ unbound_dynamic_allocation_body ] ()
  in
  let relaxed =
    gate_in_child ~machine:(tiny_machine_profile 256)
      ~pragmas:relaxed_pragmas mono_relaxed
  in
  assert_equal "admitted" relaxed

let test_an_allocation_bound_charges_an_unbound_dynamic_allocation _ =
  let mono, pragmas =
    allocation_prepared
      ~pragma_lines:[ "Liquid_Hw_Strict"; hw_requires_alloc "dyn_return" 32 64 ]
      ~bodies:[ unbound_dynamic_allocation_body ] ()
  in
  let out = gate_probe_in_child ~machine:(tiny_machine_profile 256) ~pragmas mono in
  assert_bool ("the returned allocation's bound was not charged E6049: " ^ out)
    (contains out "codes=E6049");
  assert_bool ("the refusal did not name the charged peak: " ^ out)
    (contains out "its own peak is 64 bytes");
  let mono2, pragmas2 =
    allocation_prepared
      ~pragma_lines:[ "Liquid_Hw_Strict"; hw_requires_alloc "dyn_return" 64 64 ]
      ~bodies:[ unbound_dynamic_allocation_body ] ()
  in
  let admitted =
    gate_probe_in_child ~machine:(tiny_machine_profile 256) ~pragmas:pragmas2 mono2
  in
  assert_bool ("the returned bounded allocation was not admitted: " ^ admitted)
    (contains admitted "verdict=admitted")

let unbound_static_allocation_body =
  "function static_return(): Address[Float64] is\n\
   \        return allocateBuffer(4);\n\
    end;"

let test_a_nonbinding_static_allocation_is_charged _ =
  let mono = allocation_fixture ~bodies:[ unbound_static_allocation_body ] in
  let json = HardwareBoundsGate.plan_json mono in
  assert_bool ("the returned allocation was not charged: " ^ json)
    (contains json "\"bytes\":32");
  assert_bool ("the returned allocation was not named: " ^ json)
    (contains json "\"name\":\"allocation\"");
  let pragmas = [ Common.LiquidPragma ("Profile", "Emit") ] in
  let codes = gate_in_child ~machine:(tiny_machine_profile 16) ~pragmas mono in
  assert_bool ("the returned oversized allocation did not refuse E6009: " ^ codes)
    (contains codes "E6009")

(* EX6b: a module-level `constant` is a compile-time value, so an allocation
   sized by it is static: strict mode admits it and the placement is charged
   at the constant's byte size rather than refused `E6048`. *)
let module_constant_allocation_body =
  "constant CAP: Index := 4;\n\
   function sized(): Float64 is\n\
   \        var t: Address[Float64] := allocateBuffer(CAP);\n\
   \        t[0] := 1.5;\n\
   \        return peek(t);\n\
    end;"

let test_a_module_constant_sizes_an_allocation _ =
  let mono, pragmas =
    allocation_prepared ~pragma_lines:[ "Liquid_Hw_Strict" ]
      ~bodies:[ module_constant_allocation_body ] ()
  in
  let json = HardwareBoundsGate.plan_json mono in
  assert_bool ("the module-constant allocation was not charged: " ^ json)
    (contains json "\"bytes\":32");
  let admitted =
    gate_probe_in_child ~machine:(tiny_machine_profile 256) ~pragmas mono
  in
  assert_bool ("the module-constant allocation was refused: " ^ admitted)
    (contains admitted "verdict=admitted");
  assert_bool ("the module-constant allocation hit E6048: " ^ admitted)
    (not (contains admitted "E6048"))

(* EX6b: a local binding initialized to a compile-time constant is resolved
   the same way, so an allocation sized by a `let` binding is static. A `var`
   that is later reassigned loses its constant value and is refused E6048. *)
let local_constant_allocation_body =
  "function sized_local(): Float64 is\n\
   \        let cap: Index := 4;\n\
   \        var t: Address[Float64] := allocateBuffer(cap);\n\
   \        t[0] := 1.5;\n\
   \        return peek(t);\n\
    end;"

let test_a_local_constant_sizes_an_allocation _ =
  let mono, pragmas =
    allocation_prepared ~pragma_lines:[ "Liquid_Hw_Strict" ]
      ~bodies:[ local_constant_allocation_body ] ()
  in
  let json = HardwareBoundsGate.plan_json mono in
  assert_bool ("the local-constant allocation was not charged: " ^ json)
    (contains json "\"bytes\":32");
  let admitted =
    gate_probe_in_child ~machine:(tiny_machine_profile 256) ~pragmas mono
  in
  assert_bool ("the local-constant allocation was refused: " ^ admitted)
    (contains admitted "verdict=admitted");
  assert_bool ("the local-constant allocation hit E6048: " ^ admitted)
    (not (contains admitted "E6048"))

let reassigned_local_allocation_body =
  "function reassigned(): Address[Float64] is\n\
   \        var cap: Index := 4;\n\
   \        let eight: Index := 8;\n\
   \        cap := eight;\n\
   \        return allocateBuffer(cap);\n\
    end;"

let test_a_reassigned_local_is_not_constant _ =
  let mono, pragmas =
    allocation_prepared ~pragma_lines:[ "Liquid_Hw_Strict" ]
      ~bodies:[ reassigned_local_allocation_body ] ()
  in
  let out =
    gate_probe_in_child ~machine:(tiny_machine_profile 256) ~pragmas mono
  in
  assert_bool ("the reassigned local allocation was not refused E6048: " ^ out)
    (contains out "codes=E6048")

(* EX6b: arithmetic over known constants (`trappingAdd`, `trappingSubtract`,
   `trappingMultiply`, `trappingDivide`) is itself a compile-time constant,
   so `allocateBuffer(two * 3)` is charged 48 bytes and strict mode admits it,
   and a loop bound over constants gives the trip count. Overflowing results
   are not treated as constants. *)
let arithmetic_allocation_body =
  "function expr_sized(): Float64 is\n\
   \        let two: Index := 2;\n\
   \        var t: Address[Float64] := allocateBuffer(two * 3);\n\
   \        t[0] := 1.5;\n\
   \        return peek(t);\n\
    end;"

let arithmetic_loop_body =
  "function expr_loopy(): Float64 is\n\
   \        let one: Index := 1;\n\
   \        var total: Float64 := 0.0;\n\
   \        for i from 0 to one + 1 do\n\
   \            var t: Address[Float64] := allocateBuffer(4);\n\
   \            t[0] := 1.5;\n\
   \            total := total + peek(t);\n\
   \        end for;\n\
   \        return total;\n\
    end;"

let test_a_constant_expression_sizes_an_allocation _ =
  let mono, pragmas =
    allocation_prepared ~pragma_lines:[ "Liquid_Hw_Strict" ]
      ~bodies:[ arithmetic_allocation_body ] ()
  in
  let json = HardwareBoundsGate.plan_json mono in
  assert_bool ("the constant-expression allocation was not charged: " ^ json)
    (contains json "\"bytes\":48");
  let admitted =
    gate_probe_in_child ~machine:(tiny_machine_profile 256) ~pragmas mono
  in
  assert_bool ("the constant-expression allocation was refused: " ^ admitted)
    (contains admitted "verdict=admitted");
  assert_bool ("the constant-expression allocation hit E6048: " ^ admitted)
    (not (contains admitted "E6048"));
  let loop_mono = allocation_fixture ~bodies:[ arithmetic_loop_body ] in
  let loop_json = HardwareBoundsGate.plan_json loop_mono in
  assert_bool ("the constant-expression loop bound was not resolved: " ^ loop_json)
    (contains loop_json "\"bytes\":96")

(* EX6b: arithmetic folding is for `Austral.Pervasive`'s own trapping
   methods, not for a user function whose name ends the same way. A module
   definition named `faketrappingAdd` returns its own body's result, so a
   call to it is not a compile-time constant: the allocation stays dynamic
   and strict mode refuses it `E6048`. *)
let fake_arithmetic_helper_body =
  "function faketrappingAdd(a: Index, b: Index): Index is\n\
   \        return a + b;\n\
   \    end;"

let fake_arithmetic_allocation_body =
  "function expr_sized(): Float64 is\n\
   \        var t: Address[Float64] := allocateBuffer(faketrappingAdd(2, 3));\n\
   \        t[0] := 1.5;\n\
   \        return peek(t);\n\
   \    end;"

let test_a_suffix_named_user_call_is_not_constant _ =
  let mono, pragmas =
    allocation_prepared ~pragma_lines:[ "Liquid_Hw_Strict" ]
      ~bodies:[ fake_arithmetic_helper_body;
                fake_arithmetic_allocation_body ] ()
  in
  let json = HardwareBoundsGate.plan_json mono in
  assert_bool ("a user call with a trappingAdd suffix was folded: " ^ json)
    (not (contains json "\"bytes\":40"));
  let out =
    gate_probe_in_child ~machine:(tiny_machine_profile 256) ~pragmas mono
  in
  assert_bool ("the suffix-named user call was treated as a constant size: "
               ^ out)
    (contains out "E6048")

(* EX6b: a call through a function pointer has an unknown target. Under a
   declared capacity profile the fold cannot bound the callee's working set,
   so the gate refuses it (`E6050`) instead of silently ignoring the callee;
   the resolved profile includes the bridge default, so a module with no
   explicit SKU also refuses the call. *)
(* EX6b: a constant-bound `for` loop allocates once per iteration and the
   arena never frees, so the charge is the byte size times the trip count
   (`for i from 0 to 3` runs four times: 4 * 32 = 128 bytes). An unknown-trip
   loop (`while`) has no compile-time bound and is refused `E6051` under a
   declared capacity. *)
let constant_loop_allocation_body =
  "function loopy(): Float64 is\n\
   \        var total: Float64 := 0.0;\n\
   \        for i from 0 to 3 do\n\
   \            var t: Address[Float64] := allocateBuffer(4);\n\
   \            t[0] := 1.5;\n\
   \            total := total + peek(t);\n\
   \        end for;\n\
   \        return total;\n\
    end;"

let unknown_loop_allocation_body =
  "function loopy(n: Nat64): Float64 is\n\
   \        var i: Nat64 := n;\n\
   \        var total: Float64 := 0.0;\n\
   \        while i > 0 do\n\
   \            var t: Address[Float64] := allocateBuffer(4);\n\
   \            t[0] := 1.5;\n\
   \            total := total + peek(t);\n\
   \            i := i - 1;\n\
   \        end while;\n\
   \        return total;\n\
    end;"

let unknown_for_loop_allocation_body =
  "function loopy(n: Index): Float64 is\n\
   \        var total: Float64 := 0.0;\n\
   \        for i from 0 to n do\n\
   \            var t: Address[Float64] := allocateBuffer(4);\n\
   \            t[0] := 1.5;\n\
   \            total := total + peek(t);\n\
   \        end for;\n\
   \        return total;\n\
    end;"

let test_a_constant_loop_allocation_is_charged_per_iteration _ =
  let mono = allocation_fixture ~bodies:[ constant_loop_allocation_body ] in
  let json = HardwareBoundsGate.plan_json mono in
  assert_bool ("the loop allocation was not multiplied by the trip count: " ^ json)
    (contains json "\"bytes\":128");
  let pragmas = [ Common.LiquidPragma ("Profile", "Emit") ] in
  let codes = gate_in_child ~machine:(tiny_machine_profile 96) ~pragmas mono in
  assert_bool ("the loop-total allocation did not refuse E6009 (got " ^ codes ^ ")")
    (contains codes "E6009");
  let admitted = gate_in_child ~machine:(tiny_machine_profile 256) ~pragmas mono in
  assert_equal "admitted" admitted

let test_an_allocation_in_an_unknown_loop_is_refused _ =
  let mono, pragmas =
    allocation_prepared
      ~pragma_lines:[ Printf.sprintf "Liquid_Sku(%S)" (tiny_machine_profile 256) ]
      ~bodies:[ unknown_loop_allocation_body ] ()
  in
  let out = gate_probe_in_child ~pragmas:(Common.LiquidPragma ("Profile", "Emit") :: pragmas) mono in
  assert_bool ("the allocation in a while loop was not refused E6051: " ^ out)
    (contains out "E6051");
  assert_bool ("the refusal did not name the site: " ^ out)
    (contains out "alloc t");
  let mono2, pragmas2 =
    allocation_prepared ~bodies:[ unknown_loop_allocation_body ] ()
  in
  let control = gate_probe_in_child ~pragmas:pragmas2 mono2 in
  assert_bool ("the default-profile control was not refused E6051: " ^ control)
    (contains control "E6051")

let unknown_condition_allocation_body =
  "function loopy(n: Nat64): Float64 is\n\
   \        var i: Nat64 := n;\n\
   \        while peek(@embed(Address[Float64], \"au_calloc($1, $2)\", sizeof(Float64), 4)) > 0.0 do\n\
   \            i := i - 1;\n\
   \        end while;\n\
   \        return 0.0;\n\
    end;"

let test_a_while_condition_allocation_is_refused _ =
  let mono, pragmas =
    allocation_prepared
      ~pragma_lines:[ Printf.sprintf "Liquid_Sku(%S)" (tiny_machine_profile 256) ]
      ~bodies:[ unknown_condition_allocation_body ] ()
  in
  let out =
    gate_probe_in_child
      ~pragmas:(Common.LiquidPragma ("Profile", "Emit") :: pragmas) mono
  in
  assert_bool ("the allocation in a while condition was not refused E6051: "
               ^ out)
    (contains out "E6051");
  assert_bool ("the refusal did not name the condition allocation: " ^ out)
    (contains out "allocation");
  let mono2, pragmas2 =
    allocation_prepared ~bodies:[ unknown_condition_allocation_body ] ()
  in
  let control = gate_probe_in_child ~pragmas:pragmas2 mono2 in
  assert_bool ("the default-profile while-condition control was not refused E6051: "
               ^ control)
    (contains control "E6051")

(* EX6b: a static tile inside an unknown-trip loop is promoted to register
   variables by the lowering, so no heap allocation is emitted for it. It must
   not be refused as an unbounded loop allocation (`E6051`); the placement walk
   and the fold already skip tiles. *)
let tile_in_unknown_loop_body =
  "function loopy(n: Nat64): Float64 is\n\
   \        var i: Nat64 := n;\n\
   \        var total: Float64 := 0.0;\n\
   \        while i > 0 do\n\
   \            var t: Address[Float64] := allocateBuffer(4);\n\
   \            t[0] := 1.5;\n\
   \            total := total + t[0];\n\
   \            i := i - 1;\n\
   \        end while;\n\
   \        return total;\n\
    end;"

let tile_profile capacity =
  Printf.sprintf
    {|{"name":"tile_fixture","topology":{"levels":[{"kind":"blocks","max":1}],"dtypes":["i8","f64"]},"spaces":[{"space":"cpu_dram","capacity":%d,"alignment":1,"granule":1,"replicas":1,"scope":"host","visible_from":["host"],"within":null,"provenance":{"kind":"spec","source":"EX6 test fixture"}}],"transfers":[]}|}
    capacity

let test_a_tile_in_an_unknown_loop_is_not_refused _ =
  let mono, pragmas =
    allocation_prepared
      ~pragma_lines:[ Printf.sprintf "Liquid_Sku(%S)" (tile_profile 256) ]
      ~bodies:[ tile_in_unknown_loop_body ] ()
  in
  let json = HardwareBoundsGate.plan_json mono in
  assert_bool ("the loop tile was not claimed as a register array: " ^ json)
    (contains json "\"name\":\"reg t\"");
  let out =
    gate_probe_in_child
      ~pragmas:(Common.LiquidPragma ("Profile", "Emit") :: pragmas) mono
  in
  assert_bool ("the register tile in a while loop was refused E6051: " ^ out)
    (not (contains out "E6051"))

(* EX6b: under sandbox lowering (`--lfi-sandbox` / `AVM_LFI_SANDBOX=1`) the
   lowering does not promote a static tile to registers, so the allocation is
   a real heap block: the gate must report no registers, charge the block and
   refuse the unknown-trip loop `E6051` (skipping it as a tile would miss an
   allocation the emitted code really performs each iteration). *)
let test_a_tile_in_a_sandboxed_unknown_loop_is_refused _ =
  let mono, pragmas =
    allocation_prepared
      ~pragma_lines:[ Printf.sprintf "Liquid_Sku(%S)" (tile_profile 256) ]
      ~bodies:[ tile_in_unknown_loop_body ] ()
  in
  let saved = !Compiler_cps.sandbox_enabled in
  Compiler_cps.sandbox_enabled := true;
  let json = HardwareBoundsGate.plan_json mono in
  Compiler_cps.sandbox_enabled := saved;
  assert_bool ("the sandboxed loop tile was still claimed as a register array: " ^ json)
    (contains json "\"registers\":[]");
  let out =
    gate_probe_in_child ~sandbox:true
      ~pragmas:(Common.LiquidPragma ("Profile", "Emit") :: pragmas) mono
  in
  assert_bool ("the sandboxed loop allocation was not refused E6051: " ^ out)
    (contains out "E6051")

(* EX6b: a module `constant` initializer runs at startup and can hold bytes
   across a call. Its call is a root of the cross-call fold like a function
   body, so a buffer allocated in the initializer and passed to a callee
   composes against the callee's peak. *)
let test_a_constant_initializer_call_composes_in_the_fold _ =
  let open Stages.Mtast in
  (* Built at the monomorphic level: the frontend restricts a module
     `constant` initializer to a constant expression, so a startup call with an
     allocation argument cannot be written in source. *)
  let callee_id = Id.fresh_decl_id () in
  let alloc count =
    MEmbed
      ( tile_ty,
        "au_calloc($1, $2)",
        [ MSizeOf MonoType.MonoDoubleFloat; MIntConstant count ] )
  in
  let outer =
    MFunction
      ( callee_id,
        Identifier.make_ident "outer",
        [ MValueParameter (Identifier.make_ident "p", tile_ty) ],
        MonoType.MonoDoubleFloat,
        MBlock
          ( MLetTmp (Identifier.make_ident "tmp", tile_ty, alloc "4"),
            MReturn (MIntConstant "0") ) )
  in
  let constant =
    MConstant
      ( Id.fresh_decl_id (),
        Identifier.make_ident "C",
        MonoType.MonoDoubleFloat,
        MConcreteFuncall
          (callee_id, qid "outer", [ alloc "6" ], MonoType.MonoDoubleFloat) )
  in
  let mono =
    MonoModule (Identifier.make_mod_name "Tiles", [ constant; outer ])
  in
  let pragmas = [ Common.LiquidPragma ("Profile", "Emit") ] in
  let out =
    gate_probe_in_child ~machine:(tiny_machine_profile 72) ~pragmas mono
  in
  assert_bool ("the constant initializer's call was not refused E6027: " ^ out)
    (contains out "E6027");
  assert_bool ("the refusal did not name the constant root and callee: " ^ out)
    (contains out "constant C -> outer");
  let admitted =
    gate_probe_in_child ~machine:(tiny_machine_profile 96) ~pragmas mono
  in
  assert_bool
    ("the constant initializer's call was not admitted under a larger space: "
     ^ admitted)
    (contains admitted "verdict=admitted")

let test_an_allocation_in_a_non_constant_for_loop_is_refused _ =
  let mono, pragmas =
    allocation_prepared
      ~pragma_lines:[ Printf.sprintf "Liquid_Sku(%S)" (tiny_machine_profile 256) ]
      ~bodies:[ unknown_for_loop_allocation_body ] ()
  in
  let out =
    gate_probe_in_child
      ~pragmas:(Common.LiquidPragma ("Profile", "Emit") :: pragmas) mono
  in
  assert_bool ("the allocation in a non-constant for loop was not refused E6051: "
               ^ out)
    (contains out "E6051");
  assert_bool ("the refusal did not name the site: " ^ out)
    (contains out "alloc t");
  let mono2, pragmas2 =
    allocation_prepared ~bodies:[ unknown_for_loop_allocation_body ] ()
  in
  let control = gate_probe_in_child ~pragmas:pragmas2 mono2 in
  assert_bool ("the default-profile for-loop control was not refused E6051: "
               ^ control)
    (contains control "E6051")

(* EX6b: sibling `if`/`case` branches execute one at a time, so the capacity
   fold joins them by `max` instead of adding both branches' allocations. Two
   branches that each allocate a bounded dynamic buffer peak at one buffer;
   two sequential allocations in one branch still add. *)
let branch_dynamic_body =
  "function branchy(n: Index, c: Bool): Float64 is\n\
   \        if c then\n\
   \            var a: Address[Float64] := allocateBuffer(n);\n\
   \            a[0] := 1.5;\n\
   \            return peek(a);\n\
   \        else\n\
   \            var b: Address[Float64] := allocateBuffer(n);\n\
   \            b[0] := 2.5;\n\
   \            return peek(b);\n\
   \        end if;\n\
    end;"

let sequential_dynamic_body =
  "function both(n: Index): Float64 is\n\
   \        var a: Address[Float64] := allocateBuffer(n);\n\
   \        var b: Address[Float64] := allocateBuffer(n);\n\
   \        a[0] := 1.5;\n\
   \        b[0] := 2.5;\n\
   \        return peek(a) + peek(b);\n\
    end;"

let test_sibling_branches_compose_by_max _ =
  let mono, pragmas =
    allocation_prepared
      ~pragma_lines:[ "Liquid_Hw_Strict"; hw_requires_alloc "branchy" 32 32 ]
      ~bodies:[ branch_dynamic_body ] ()
  in
  let admitted =
    gate_probe_in_child ~machine:(tiny_machine_profile 256) ~pragmas mono
  in
  assert_bool ("the sibling branches were not admitted: " ^ admitted)
    (contains admitted "verdict=admitted");
  assert_bool ("the sibling branches were charged as if both were live: " ^ admitted)
    (not (contains admitted "E6049"));
  let mono2, pragmas2 =
    allocation_prepared
      ~pragma_lines:[ "Liquid_Hw_Strict"; hw_requires_alloc "both" 32 32 ]
      ~bodies:[ sequential_dynamic_body ] ()
  in
  let refused =
    gate_probe_in_child ~machine:(tiny_machine_profile 256) ~pragmas:pragmas2 mono2
  in
  assert_bool ("the sequential allocations were not refused E6049: " ^ refused)
    (contains refused "E6049");
  assert_bool ("the refusal did not name the 64-byte peak: " ^ refused)
    (contains refused "its own peak is 64 bytes")

let test_an_indirect_call_is_refused_under_capacity _ =
  let open Stages.Mtast in
  let decl =
    MFunction
      ( Id.fresh_decl_id (),
        Identifier.make_ident "indirect",
        [],
        MonoType.MonoDoubleFloat,
        MReturn
          (MFptrCall
             (Identifier.make_ident "fptr", [], MonoType.MonoDoubleFloat)) )
  in
  let mono = MonoModule (Identifier.make_mod_name "Indirect", [ decl ]) in
  let pragmas = [ Common.LiquidPragma ("Profile", "Emit") ] in
  let out =
    gate_probe_in_child ~machine:(tiny_machine_profile 256) ~pragmas mono
  in
  assert_bool ("the indirect call was not refused as E6050: " ^ out)
    (contains out "codes=E6050");
  assert_bool ("the refusal did not name the caller and pointer: " ^ out)
    (contains out "'indirect' calls through function pointer 'fptr'");
  let control = gate_probe_in_child ~pragmas mono in
  assert_bool ("the default-profile control was not refused E6050: " ^ control)
    (contains control "codes=E6050")

(* EX6b: the OCaml-side fold and the E6050/E6051 scanners run against the
   resolved machine profile, including the bridge's compiled-in default SKU,
   not only an explicit `Liquid_Sku` or environment value. *)
let test_the_default_profile_runs_the_capacity_fold _ =
  let body =
    "function spin(n: Nat64): Float64 is\n\
     \        var t: Address[Float64] := allocateBuffer(4);\n\
     \        t[0] := 1.5;\n\
     \        if n > 0 then\n\
     \            return peek(t) + spin(n - 1);\n\
     \        end if;\n\
     \        return peek(t);\n\
      end;"
  in
  let mono, pragmas = allocation_prepared ~bodies:[ body ] () in
  let out = gate_probe_in_child ~pragmas mono in
  assert_bool ("the default profile did not refuse the allocating recursion: " ^ out)
    (contains out "codes=E6028");
  assert_bool ("the default-profile fold did not name the cycle: " ^ out)
    (contains out "'spin' calls itself")

(* UL5's producer: the rows `scripts/refinement-ledger-rows` certifies.

   The producer is in `HardwareBoundsGate.refinement_rows_json` — it reports the
   tile spans and the arena the plan already computed, so the certificate cannot
   disagree with the plan about a tile. The row arithmetic is checked twice:
   here (the shape the producer must emit, so a rename cannot silently stop the
   script finding its rows) and by `scripts/refinement-ledger-rows` (the figures
   and the MM0 instance). Setting `AUSTRAL_REFINEMENT_ROWS` writes the rows the
   committed artifact is generated from, which is how `mm0/rows/` is refreshed. *)
(* The host's declared P6 ceilings. The suite states them as constants rather
   than reading the environment so `dune runtest` with no environment reproduces
   the committed rows byte for byte; a real compile reads the same three figures
   from `AUSTRAL_COMPILER_ARENA`/`AUSTRAL_STEP_MAX`/`AUSTRAL_STACK_MAX`
   (`HardwareBoundsGate.declared_ceilings`), and a row with an absent ceiling
   says `null` rather than inventing a budget. *)
let declared_arena = 65536
let declared_step_max = 1024
let declared_stack_max = 64

let plan_rows ~mono () =
  HardwareBoundsGate.refinement_rows_json ~compiler_arena:declared_arena
    ~step_max:declared_step_max ~stack_max:declared_stack_max mono

let test_the_refinement_rows_report_the_tile _ =
  let open Stages.Mtast in
  let decl =
    MFunction
      ( Id.fresh_decl_id (),
        Identifier.make_ident "tileFn",
        [],
        MonoType.MonoDoubleFloat,
        tile_body () )
  in
  let rows =
    plan_rows ~mono:(MonoModule (tile_module_name, [ decl ])) ()
  in
  let json = Yojson.Basic.to_string rows in
  write_rows json "Tiles";
  (* f64: index 0 is byte 0 and index 3 is byte 24, of a 32-byte extent. *)
  assert_bool json (contains json "\"clause\":\"P3\"");
  assert_bool json (contains json "\"tile\":\"reg t\"");
  assert_bool json (contains json "\"off\":24");
  assert_bool json (contains json "\"extent\":32");
  (* One per-buffer ceiling from the P3 span extent, for UL6's transfer plan. *)
  assert_bool json
    (contains json
       "\"ceilings\":[{\"clause\":\"P3\",\"buffer\":\"reg t\",\"ceiling\":32}]");
  (* P6's three figures are the plan's own: the arena the walk charges, the
     steps it took and the depth it recursed to, each against the host's
     declared ceiling. *)
  assert_bool json (contains json "\"clause\":\"P6\"");
  assert_bool json (contains json "\"cap\":65536");
  assert_bool json (contains json "\"step_max\":1024");
  assert_bool json (contains json "\"stack_max\":64");
  assert_bool json (contains json "\"steps\":");
  assert_bool json (contains json "\"depth\":")

(* P6's other half: a host that declares no `StepMax` and no `StackMax` still
   has a walk, so the row states the figures and puts `null` where the ceilings
   would be. That is the case `scripts/refinement-ledger-rows` refuses to
   state, and pinning it keeps "the host declared none" from drifting into a
   default: a `null` that became `1024` would certify a budget nobody declared.
   The arena ceiling is still there, so the group also shows the mixed case —
   one half stated, two halves left out of the instance. *)
let test_a_host_that_declares_no_bounds_states_none _ =
  let open Stages.Mtast in
  let decl =
    MFunction
      ( Id.fresh_decl_id (),
        Identifier.make_ident "tileFn",
        [],
        MonoType.MonoDoubleFloat,
        tile_body () )
  in
  let mono = MonoModule (Identifier.make_mod_name "Undeclared", [ decl ]) in
  let rows = HardwareBoundsGate.refinement_rows_json ~compiler_arena:declared_arena mono in
  let json = Yojson.Basic.to_string rows in
  write_rows json "Undeclared";
  assert_bool json (contains json "\"clause\":\"P6\"");
  assert_bool json (contains json "\"cap\":65536");
  assert_bool json (contains json "\"step_max\":null");
  assert_bool json (contains json "\"stack_max\":null");
  (* The figures are still the walk's, so the row is "no ceiling declared"
     rather than "nothing measured". *)
  assert_bool json (contains json "\"steps\":");
  assert_bool json (contains json "\"depth\":");
  assert_bool ("an absent ceiling was filled in: " ^ json)
    (not (contains json "\"stack_max\":64"))

(* P1's rows come from the loops whose count is a number: `for i from A to B`
   with literal endpoints runs `B - A + 1` times. The measure is one more than
   the count, which is the premise `p1_the_iterations_are_within_measure` takes
   (`steps + 1 <= measure`), and `StepMax` is the host's budget — a parameter,
   so an absent one leaves `null` and the producer refuses the claim. *)
let test_the_refinement_rows_report_a_loop _ =
  let _env, mono = source_module ~name:"LoopRows" loop_fixture in
  let (funcs, _) = Compiler_cps.compile_module_cps ~admitted:(AdmittedModule.mint ~name:"Test" ~pragmas:[]) mono in
  (if Sys.getenv_opt "AUSTRAL_DEBUG_CPS" <> None then
     List.iter (fun (f: CpsGen.function_def) ->
       Printf.eprintf "=== %s\n%s\n%!" f.CpsGen.name (CpsGen.string_of_stmt f.CpsGen.body)) funcs);
  let loops = RefinementRows.loop_rows ~step_max:1024 ~module_name:"LoopRows" funcs in
  let rows =
    RefinementRows.merge (plan_rows ~mono ()) loops
  in
  let json = Yojson.Basic.to_string rows in
  write_rows json "LoopRows";
  assert_bool json (contains json "\"clause\":\"P1\"");
  (* `countTen` is `for i from 0 to 10`: eleven iterations, measure twelve. *)
  assert_bool json
    (contains json
       "{\"clause\":\"P1\",\"loop\":\"LoopRows.countTen i\",\"from\":0,\"to\":10,\
        \"iterations\":11,\"measure\":12,\"step_max\":1024}");
  (* `countZero` is `for i from 0 to 0`: one iteration, not zero. *)
  assert_bool json
    (contains json
       "{\"clause\":\"P1\",\"loop\":\"LoopRows.countZero i\",\"from\":0,\"to\":0,\
        \"iterations\":1,\"measure\":2,\"step_max\":1024}")

(* The completeness half of P1: the rows must account for every loop the
   statement tree has. `count_loops` is the independent traversal (shape only,
   no literal environment), so a `while` the producing walk forgot to descend
   into shows up as a mismatch instead of as one fewer row. *)
let test_the_loop_rows_account_for_every_loop _ =
  let _env, mono = source_module ~name:"LoopRows" loop_fixture in
  let (funcs, _) = Compiler_cps.compile_module_cps ~admitted:(AdmittedModule.mint ~name:"Test" ~pragmas:[]) mono in
  let loops = RefinementRows.loop_rows ~step_max:1024 ~module_name:"LoopRows" funcs in
  let seen = RefinementRows.count_loops_of funcs in
  if seen <> 2 then
    assert_failure
      (Printf.sprintf "the fixture should lower to two loops, the tree has %d" seen);
  let rows = List.length loops.RefinementRows.rows in
  if rows <> 2 then
    assert_failure (Printf.sprintf "two countable loops should produce two rows, got %d" rows);
  let json = Yojson.Basic.to_string (RefinementRows.merge (plan_rows ~mono ()) loops) in
  assert_bool json
    (contains json
       "\"coverage\":{\"loops\":{\"visited\":2,\"rows\":2,\"uncountable\":0,\"symbolic\":0,\"mono\":2}}")

(* The denominator above is still a walk of the CPS, so a lowering that never
   emitted one of the fixture's two loops would shorten the rows and the
   denominator together. The placement plan walks the monomorphic tree, before
   the lowering, and `merge` refuses a CPS walk that disagrees with it: here the
   producer is handed one of the two functions, as a short walk would. *)
let test_the_mono_tree_anchors_the_loop_denominator _ =
  let _env, mono = source_module ~name:"LoopRows" loop_fixture in
  let (funcs, _) = Compiler_cps.compile_module_cps ~admitted:(AdmittedModule.mint ~name:"Test" ~pragmas:[]) mono in
  let shorter =
    List.filter (fun (f: CpsGen.function_def) -> f.CpsGen.name <> "countTen") funcs
  in
  let loops = RefinementRows.loop_rows ~step_max:1024 ~module_name:"LoopRows" shorter in
  (* The short walk is self-consistent: one loop seen, one row stated. *)
  if RefinementRows.count_loops_of shorter <> 1 then
    assert_failure "the shortened function list should carry one loop";
  (match RefinementRows.merge (plan_rows ~mono ()) loops with
   | _ ->
       assert_failure
         "merge stated a loop set the monomorphic tree says is one subject short"
   | exception RefinementRows.Incomplete _ -> ());
  (* The tree's own count is what refused it: the plan states two loops. *)
  let plan = Yojson.Basic.from_string (HardwareBoundsGate.plan_json mono) in
  let step_loops =
    match plan with
    | `Assoc fields -> (
        match List.assoc_opt "step_loops" fields with
        | Some (`List steps) -> List.length steps
        | _ -> assert_failure "the plan carries no step_loops")
    | _ -> assert_failure "the plan is not an object"
  in
  if step_loops <> 2 then
    assert_failure
      (Printf.sprintf "the monomorphic tree should have two loops, the plan says %d"
         step_loops)

(* A runtime-bound loop states a *symbolic* count rather than no row: the form
   `iterations = n`, `measure = n + 1` is still an identity, and the script
   re-checks the offset relation. A loop whose endpoints resolve to no form at
   all (here, a symbolic start) still has no row, and the denominator has to
   say so. *)
let test_a_runtime_bound_states_a_symbolic_count _ =
  let open Stages.Mtast in
  (* Built at the Mtast level: the frontend casts a `for` bound to `Index`, so a
     source fixture cannot carry a runtime bound without a cast the type checker
     refuses. The unbound temporary is what such a bound lowers to. *)
  let stmt =
    MFor (Identifier.make_ident "i",
          MIntConstant "0",
          MTemporary (Identifier.make_ident "n", MonoInteger (Unsigned, Width32)),
          MAssignVar (Identifier.make_qident
                        (Identifier.make_mod_name "Uncountable",
                         Identifier.make_ident "acc",
                         Identifier.make_ident "acc"),
                      MTemporary (Identifier.make_ident "t",
                                  MonoInteger (Unsigned, Width32))))
  in
  let lowered = Compiler_cps.convert_stmt stmt in
  (* The inclusive form one off zero: `for i from 1 to n` runs `n - 1 + 1`, so
     its count is the symbol with a *zero* offset rather than one. Both forms
     are committed, because the offset relation `measure = iterations + 1` is
     only distinguishable from `iterations = n` by a second row. *)
  let inclusive =
    Compiler_cps.convert_stmt
      (MFor (Identifier.make_ident "i",
             MIntConstant "1",
             MTemporary (Identifier.make_ident "n", MonoInteger (Unsigned, Width32)),
             MAssignVar (Identifier.make_qident
                           (Identifier.make_mod_name "Uncountable",
                            Identifier.make_ident "acc",
                            Identifier.make_ident "acc"),
                         MTemporary (Identifier.make_ident "t",
                                     MonoInteger (Unsigned, Width32)))))
  in
  let funcs =
    [ { CpsGen.name = "upto"; params = [ "n" ];
        return_type = CpsGen.Unit; body = lowered };
      { CpsGen.name = "uptoFromOne"; params = [ "n" ];
        return_type = CpsGen.Unit; body = inclusive } ]
  in
  if RefinementRows.count_loops_of funcs <> 2 then
    assert_failure "the hand-built functions should contain two loops";
  let loops = RefinementRows.loop_rows ~step_max:1024 ~module_name:"Symbolic" funcs in
  if List.length loops.RefinementRows.rows <> 2 then
    assert_failure "both runtime bounds should state a symbolic P1 row";
  let json =
    Yojson.Basic.to_string
      (RefinementRows.merge
         (`Assoc [ ("module", `String "Symbolic"); ("lane", `String "emit");
                   ("mono_loops", `Int 2) ])
         loops)
  in
  (* `for i from 0 to n` runs `n` times and spends `n + 1`: one symbol, offset
     one, and no `step_max` — a symbolic measure is not compared with a
     constant by this producer. *)
  if not (contains json "\"symbolic\":true") then
    assert_failure ("the runtime-bound row is not symbolic: " ^ json);
  assert_bool json
    (contains json
       "\"iterations\":{\"var\":\"n\",\"offset\":1},\"measure\":{\"var\":\"n\",\"offset\":2}");
  (* `for i from 1 to n` is the same symbol at offset zero. *)
  assert_bool json
    (contains json
       "\"iterations\":{\"var\":\"n\",\"offset\":0},\"measure\":{\"var\":\"n\",\"offset\":1}");
  assert_bool json
    (contains json
       "\"coverage\":{\"loops\":{\"visited\":2,\"rows\":2,\"uncountable\":0,\"symbolic\":2,\"mono\":2}}");
  write_rows json "Symbolic";
  (* A start that is not a literal leaves no single-symbol form, so the loop
     stays uncountable — stated, not silently dropped. *)
  let symbolic_start =
    MFor (Identifier.make_ident "i",
          MTemporary (Identifier.make_ident "m", MonoInteger (Unsigned, Width32)),
          MTemporary (Identifier.make_ident "n", MonoInteger (Unsigned, Width32)),
          MAssignVar (Identifier.make_qident
                        (Identifier.make_mod_name "Uncountable",
                         Identifier.make_ident "acc",
                         Identifier.make_ident "acc"),
                      MTemporary (Identifier.make_ident "t",
                                  MonoInteger (Unsigned, Width32))))
  in
  let funcs2 =
    [ { CpsGen.name = "between"; params = [ "m"; "n" ];
        return_type = CpsGen.Unit; body = Compiler_cps.convert_stmt symbolic_start } ]
  in
  let loops2 =
    RefinementRows.loop_rows ~step_max:1024 ~module_name:"Symbolic" funcs2
  in
  if List.length loops2.RefinementRows.rows <> 0 then
    assert_failure "a symbolic start must not claim a single-symbol count";
  let json2 =
    Yojson.Basic.to_string
      (RefinementRows.merge
         (`Assoc [ ("module", `String "Symbolic"); ("lane", `String "emit");
                   ("mono_loops", `Int 1) ])
         loops2)
  in
  assert_bool json2
    (contains json2
       "\"coverage\":{\"loops\":{\"visited\":1,\"rows\":0,\"uncountable\":1,\"symbolic\":0,\"mono\":1}}")

(* The producer-side refusal: a row set that is shorter than its own
   denominator is not a shorter claim, it is an incomplete one, and `merge`
   must not state it. *)
let test_the_merge_refuses_a_short_row_set _ =
  let one_row =
    `Assoc [ ("clause", `String "P1"); ("loop", `String "M.f i") ]
  in
  let short =
    RefinementRows.{ rows = [ one_row ];
                     coverage =
                       `Assoc
                         [ ("loops",
                            `Assoc
                              [ ("visited", `Int 2); ("rows", `Int 2);
                                ("uncountable", `Int 0) ]) ] }
  in
  let plan =
    `Assoc [ ("module", `String "M"); ("lane", `String "emit");
             ("mono_loops", `Int 2) ]
  in
  match RefinementRows.merge plan short with
  | _ -> assert_failure "merge stated a row set shorter than its denominator"
  | exception RefinementRows.Incomplete _ -> ()

(* P2's row is the *target* edge count, and a release is a statement in the
   CPS (`Discard (App ("<symbol>__free", [Var value]))`), so the producer counts
   them instead of re-reading the types. The fixture is the shape the
   checked-adapter path exists for: an `rs_*` import whose declared result is the
   built-in `Option[Int64]`, so the `case` on it releases the union it was
   handed. `Compiler_cps` decides releases per function; this pins the per-value
   count the row reports. *)
let release_source =
  "pragma Unsafe_Module;\n\n"
  ^ "module body Release is\n"
  ^ "    pragma Foreign_Import(External_Name => \"rs_maybe\");\n"
  ^ "    pragma Rust_Ownership(Params => \"borrowed\", Return => \"owned\");\n"
  ^ "    function rs_maybe(value: Int64): Option[Int64] is\n"
  ^ "    end;\n\n"
  ^ "    function readMaybe(): Int64 is\n"
  ^ "        let outcome: Option[Int64] := rs_maybe(1);\n"
  ^ "        case outcome of\n"
  ^ "            when Some(value: Int64) do\n"
  ^ "                return value;\n"
  ^ "            when None do\n"
  ^ "                return 0;\n"
  ^ "        end case;\n"
  ^ "    end;\n"
  ^ "end module body.\n"

let test_the_refinement_rows_report_a_release _ =
  (* P2 pairs two halves: the source consumption the linearity ledger records
     and the release edge the lowering emits. The ledger is off by default
     (`--emit-linearity-ledger`), so the test turns it on for this compile and
     reads the *consumed* variables back from it — the checker's answer, not a
     second reading of the source. *)
  LinearityLedger.clear ();
  LinearityLedger.set_enabled true;
  let prepared_result =
    try prepare_source release_source with exn -> (LinearityLedger.set_enabled false; raise exn)
  in
  let consumed = LinearityLedger.consumed_variables () in
  LinearityLedger.set_enabled false;
  match prepared_result with
  | (_, prepared) ->
      let (funcs, _) = Compiler_cps.compile_module_cps ~admitted:(AdmittedModule.mint ~name:"Test" ~pragmas:[]) prepared.Compiler.prepared_mono in
      (if Sys.getenv_opt "AUSTRAL_DEBUG_CPS" <> None then
         List.iter (fun (f: CpsGen.function_def) ->
           Printf.eprintf "=== %s\n%s\n%!" f.CpsGen.name (CpsGen.string_of_stmt f.CpsGen.body)) funcs);
      (* The fixture names its value `outcome`, and the ledger consumed it. *)
      if not (List.exists (fun (f, v, _) -> f = "readMaybe" && v = "outcome") consumed) then
        assert_failure
          ("the source ledger should consume `outcome` in `readMaybe`; it lists "
           ^ String.concat ", "
               (List.map (fun (f, v, n) -> f ^ "." ^ v ^ "=" ^ string_of_int n) consumed)
           ^ " and recorded "
           ^ String.concat "; "
               (List.map
                  (fun (f, _, rows) ->
                    f ^ "="
                    ^ String.concat " "
                        (List.map
                           (fun (r: LinearityLedger.row) ->
                             r.LinearityLedger.var ^ "["
                             ^ LinearityLedger.event_token r.LinearityLedger.event
                             ^ "]")
                           rows))
                  (LinearityLedger.completed_functions ())));
      let releases =
        RefinementRows.release_rows ~module_name:"Release" ~consumed funcs
      in
      let rows =
        RefinementRows.merge ~releases
          (plan_rows ~mono:prepared.Compiler.prepared_mono ())
          (RefinementRows.loop_rows funcs)
      in
      let json = Yojson.Basic.to_string rows in
      write_rows json "Release";
      assert_bool json (contains json "\"clause\":\"P2\"");
      (* The row names the local the edge frees. The `case` lowering copies its
         scrutinee into `__match_scrutinee` and releases the copy, so that is
         the value this release is about; one edge, one settled row. *)
      assert_bool json
        (contains json
           "{\"clause\":\"P2\",\"value\":\"Release.readMaybe __match_scrutinee\",\
            \"release\":\"rs_maybe__adapter__free\",\"edges\":1,\"settled\":true,\
            \"origin\":\"outcome\",\"uses\":1}");
      (* The refusal half: a source variable the ledger never consumed cannot
         pair with a release edge, so the producer must not state that row. *)
      (match
         RefinementRows.release_rows ~module_name:"Release"
           ~consumed:[ ("readMaybe", "somethingElse", 1) ] funcs
       with
       | _ -> assert_failure "a release paired with a variable no timeline consumes"
       | exception RefinementRows.Incomplete _ -> ())
  | exception Error.Austral_error e ->
      assert_failure ("the release fixture failed the frontend:\n" ^ error_text e)

(* P4's row is the erasure measurement per pass and per function: the bytes the
   build emits for a function and the bytes the same build emits for it with the
   TRL-U annotations stripped. The fixture is `LiquidErasureTest`'s shape — the
   same program twice, differing only in annotations — because that is the only
   way the claim is honest: if an annotation reached codegen, one of the two
   serializations would be longer. The figures are taken on
   `CpsGen.serialize_functions`, the artifact the JIT decodes, so the row is
   about what would run rather than about source text. *)
let erasure_pragmas =
  [ "pragma Liquid_Requires(Contract => \"n : Nat\");";
    "pragma Liquid_Ensures(Contract => \"result : Span[Nat8, 1]\");" ]

let erasure_functions =
  [ "function nudge(n: Int64): Int64 is\n" ^
    "        var r: Int64 := n;\n" ^
    "        return r;\n" ^
    "     end;";
    "function bump(n: Int64): Int64 is\n" ^
    "        return n + 1;\n" ^
    "     end;";
    "function step(n: Int64): Int64 is\n" ^
    "        var a: Int64 := n + n;\n" ^
    "        var b: Int64 := a + n;\n" ^
    "        return b;\n" ^
    "     end;" ]

let erasure_cps ~annotations =
  let functions = if annotations then erasure_pragmas @ erasure_functions else erasure_functions in
  let (_, mono) = source_module ~name:"Erasure" functions in
  let funcs, _ = Compiler_cps.compile_module_cps ~admitted:(AdmittedModule.mint ~name:"Test" ~pragmas:[]) mono in
  (mono, funcs)

let test_the_refinement_rows_report_an_erasure _ =
  let (mono, annotated) = erasure_cps ~annotations:true in
  let _, stripped = erasure_cps ~annotations:false in
  (* Several functions in one pass is the case the per-function rows exist for:
     a one-function fixture cannot tell a row per function from a row per pass,
     and it never shows a group whose rows carry different figures. *)
  assert_bool
    "the erasure fixture no longer carries several functions in one pass"
    (List.length annotated >= 2);
  let erasures =
    RefinementRows.erasure_rows ~module_name:"Erasure" ~pass:"cps" ~annotated
      ~stripped
  in
  let rows =
    RefinementRows.merge ~erasures
      (plan_rows ~mono ())
      (RefinementRows.loop_rows annotated)
  in
  let json = Yojson.Basic.to_string rows in
  write_rows json "Erasure";
  assert_bool json (contains json "\"clause\":\"P4\"");
  assert_bool json (contains json "\"pass\":\"cps\"");
  (* The claim `p4_an_erased_row_emits_same_bytes` states: the two builds emit
     one figure per function. A mismatch means an annotation became a target
     value. The rows are per function, so the header both builds share (magic,
     module name, function count) is not part of any figure. *)
  let header = String.length (CpsGen.serialize_functions ~module_name:"Erasure" []) in
  let share (funcs: CpsGen.function_def list) =
    String.length (CpsGen.serialize_functions ~module_name:"Erasure" funcs) - header
  in
  List.iter2
    (fun (a: CpsGen.function_def) (s: CpsGen.function_def) ->
      let bytes = share [ a ] in
      let ghost = share [ s ] in
      assert_bool
        (Printf.sprintf
           "erasure broken at the cps pass for %s: %d annotated bytes vs %d \
            stripped"
           a.CpsGen.name bytes ghost)
        (bytes = ghost);
      assert_bool json
        (contains json
           (Printf.sprintf
              "{\"clause\":\"P4\",\"value\":\"Erasure.%s\",\
               \"pass\":\"cps\",\"bytes\":%d,\"ghost_bytes\":%d}"
              a.CpsGen.name bytes ghost)))
    annotated stripped;
  (* The group's denominator is the population the two builds carried, so the
     claim "the rows are the pass's functions" is stated where the ledger reads
     it: three functions, three rows. *)
  assert_bool json
    (contains json
       (Printf.sprintf
          "\"erasures\":{\"pass\":\"cps\",\"functions\":%d,\"rows\":%d}"
          (List.length annotated) (List.length annotated)))

(* P5's row is the enclosure the *trusted edge* declared, not one the producer
   invents: the Liquid leg states `min(T) ≤ e ≤ max(T)` as a `.mlw` goal
   (`LiquidConstraints` §6), so the row is that declaration read back as data.
   `Int64`'s bounds are the decimal strings they have to be — the lower bound is
   `-2^63`, which is not an OCaml `int` — and pinning them is the point of the
   test: a row that rounded them would be a bound nobody declared. *)
let enclosure_source =
  [ "pragma Liquid_Requires(Contract => \"n : Nat\");";
    "function bump(n: Int64): Int64 is\n" ^
    "        return n + 1;\n" ^
    "     end;" ]

(* `source_module` stops at the mono module; P5's figures are the Liquid leg's,
   so this variant keeps the prepared record (and with it the typed module the
   leg reads). *)
let prepared_module ~name functions =
  let aum =
    Printf.sprintf "module body %s is\n" name
    ^ String.concat "" (List.map (fun body -> "    " ^ body ^ "\n") functions)
    ^ "end module body.\n"
  in
  let env = Compiler.cenv Compiler.empty_compiler in
  Compiler.prepare_module env
    (Compiler.BodyModuleSource { body_filename = name ^ ".aum"; body_code = aum })

let test_the_refinement_rows_report_an_enclosure _ =
  match prepared_module ~name:"Enclosure" enclosure_source with
  | exception Error.Austral_error e ->
      assert_failure ("the enclosure fixture failed the frontend:\n" ^ error_text e)
  | (_, prepared) ->
      let ranges =
        LiquidConstraints.declared_ranges prepared.Compiler.prepared_typed
      in
      let triples =
        List.map
          (fun (r: LiquidConstraints.declared_range) ->
            (Printf.sprintf "Enclosure %s %s" r.LiquidConstraints.dr_caller
               r.LiquidConstraints.dr_term,
             r.LiquidConstraints.dr_lo, r.LiquidConstraints.dr_hi))
          ranges
      in
      (* P5's denominator is the number of `§6` range goals the leg *states*,
         counted on the goal list, not on the declarations these rows are shaped
         from. The two are produced by different paths (`generate`'s goal list
         and `declared_ranges`), so a declaration either path drops is a
         mismatch rather than a shorter row set that still adds up. *)
      let stated =
        match LiquidConstraints.generate prepared.Compiler.prepared_typed with
        | None -> 0
        | Some c ->
            List.length
              (List.filter
                 (fun (g: LiquidConstraints.goal) ->
                   contains g.LiquidConstraints.grule "\xc2\xa76 RANGE")
                 c.LiquidConstraints.goals)
      in
      let enclosures =
        RefinementRows.enclosure_rows ~origin:"proved" ~declared:stated
          triples
      in
      let rows =
        RefinementRows.merge ~enclosures
          (plan_rows ~mono:prepared.Compiler.prepared_mono ())
          (RefinementRows.loop_rows [])
      in
      let json = Yojson.Basic.to_string rows in
      write_rows json "Enclosure";
      assert_bool json (contains json "\"clause\":\"P5\"");
      (* `bump`'s `n + 1` has `Int64` as its result type, so the leg declares the
         type's own bounds — written exactly, as decimals, because `-2^63` is not
         an OCaml `int`. *)
      assert_bool json
        (contains json
           "\"value\":\"Enclosure bump (n + 1)\",\
            \"lo\":\"-9223372036854775808\",\"hi\":\"9223372036854775807\",\
            \"origin\":\"proved\"")

(* The producer-side completeness of P4 and P5, tested where the denominator
   can disagree with the rows: one from the *builds* (each pass's functions are
   the population, so a dropped function is a short row denominator), one from
   the leg's *goal list* (a declaration the leg never stated cannot be a row).
   Both are refused by the producer, before `merge` could state them. *)
let test_the_erasure_denominator_is_the_build _ =
  let none =
    RefinementRows.erasure_rows ~module_name:"Empty" ~pass:"cps"
      ~annotated:[] ~stripped:[]
  in
  if none.RefinementRows.rows <> [] then
    assert_failure "a pass with no function to serialize reported a row";
  (match none.RefinementRows.coverage with
   | `Assoc [] -> ()
   | other ->
       assert_failure
         ("an empty erasure pass stated a denominator: "
          ^ Yojson.Basic.to_string other));
  let (_, mono) = source_module ~name:"Erasure" erasure_functions in
  let funcs, _ = Compiler_cps.compile_module_cps ~admitted:(AdmittedModule.mint ~name:"Test" ~pragmas:[]) mono in
  (* A function the stripped build dropped is a short population, not a smaller
     `ghost_bytes`: the rows only add up if every function annotated has one. *)
  let second = { (List.hd funcs) with CpsGen.name = "nudge_stripped_away" } in
  (match
     RefinementRows.erasure_rows ~module_name:"Erasure" ~pass:"cps"
       ~annotated:(funcs @ [ second ]) ~stripped:funcs
   with
   | _ -> assert_failure "an erasure row set stated a dropped function"
   | exception RefinementRows.Incomplete _ -> ());
  (* And the two builds have to measure the same population at all. *)
  match
    RefinementRows.erasure_rows ~module_name:"Erasure" ~pass:"cps"
      ~annotated:funcs ~stripped:[]
  with
  | _ -> assert_failure "an erasure row compared two different populations"
  | exception RefinementRows.Incomplete _ -> ()

let test_the_enclosure_denominator_is_the_goal_list _ =
  let one = [ ("M.f (n + 1)", Z.of_int 0, Z.of_int 255) ] in
  (match RefinementRows.enclosure_rows ~origin:"proved" ~declared:1 one with
   | { RefinementRows.rows = [ _ ]; coverage = `Assoc [ ("enclosures", _) ] } -> ()
   | _ -> assert_failure "a declaration per stated goal was not accepted");
  match RefinementRows.enclosure_rows ~origin:"proved" ~declared:2 one with
  | _ -> assert_failure "a row set shorter than the leg's goal list was stated"
  | exception RefinementRows.Incomplete _ -> ()

let test_loop_call_before_allocation_is_refused _ =
  let bodies =
    [ "function calm(): Float64 is\n\
       \        var c: Address[Float64] := allocateBuffer(8);\n\
       \        c[0] := 1.5;\n\
       \        return peek(c);\n\
        end;";
      "function loopy(): Float64 is\n\
       \        var acc: Float64 := 0.0;\n\
       \        for i from 0 to 3 do\n\
       \            acc := acc + calm();\n\
       \            var t: Address[Float64] := allocateBuffer(4);\n\
       \            t[0] := 2.5;\n\
       \            acc := acc + peek(t);\n\
       \        end for;\n\
       \        return acc;\n\
        end;" ]
  in
  let mono = allocation_fixture ~bodies in
  let pragmas = [ Common.LiquidPragma ("Profile", "Emit") ] in
  let tight =
    gate_probe_in_child ~machine:(tiny_machine_profile 160) ~pragmas mono
  in
  assert_bool ("the loop call was not refused E6027: " ^ tight)
    (contains tight "codes=E6027");
  assert_bool ("the refusal did not name the loop caller and callee: " ^ tight)
    (contains tight "loopy -> calm");
  (* The loop runs four times, so the callee's 64-byte allocation repeats:
     128 bytes of loop allocations + 4 * 64 = 384 bytes, not 128 + 64. *)
  let over = gate_probe_in_child ~machine:(tiny_machine_profile 192) ~pragmas mono in
  assert_bool ("the loop call was not multiplied by the trip count: " ^ over)
    (contains over "codes=E6027");
  assert_bool ("the multiplied refusal did not name the loop caller and callee: "
               ^ over)
    (contains over "loopy -> calm");
  let roomy = gate_in_child ~machine:(tiny_machine_profile 384) ~pragmas mono in
  assert_equal "admitted" roomy

(* EX6b: a recursion whose activation allocates through a callee outside the
   cycle is unbounded too (E6028). The arena never frees, so bytes an
   allocating callee leaves behind grow with the recursion depth even when the
   recursive function allocates nothing itself. *)
let test_a_recursion_through_an_allocating_callee_is_refused _ =
  let bodies =
    [ "function calm(): Float64 is\n\
       \        var c: Address[Float64] := allocateBuffer(4);\n\
       \        c[0] := 1.5;\n\
       \        return peek(c);\n\
        end;";
      "function spin(n: Nat64): Float64 is\n\
       \        if n > 0 then\n\
       \            return calm() + spin(n - 1);\n\
       \        end if;\n\
       \        return 0.0;\n\
        end;" ]
  in
  let mono = allocation_fixture ~bodies in
  let pragmas = [ Common.LiquidPragma ("Profile", "Emit") ] in
  let out =
    gate_probe_in_child ~machine:(tiny_machine_profile 256) ~pragmas mono
  in
  assert_bool
    ("the recursion through an allocating callee was not refused E6028: " ^ out)
    (contains out "codes=E6028");
  assert_bool ("the refusal did not name the cycle: " ^ out)
    (contains out "'spin' calls itself")

(* EX6b: `au_realloc` is the other heap allocator `Austral.Memory` uses. Its
   total byte count is charged like `au_calloc`'s product: a constant one is a
   placement (E6009 when oversized), a dynamic one is refused E6048, and one
   inside a non-constant loop is refused E6051. *)
let realloc_static_body =
  "function resized(): Address[Float64] is\n\
   \        var p: Address[Float64] := @embed(Address[Float64], \"au_realloc($1, $2)\", 0, 32);\n\
   \        return p;\n\
    end;"

let realloc_dynamic_body =
  "function resized(n: Index): Address[Float64] is\n\
   \        var p: Address[Float64] := @embed(Address[Float64], \"au_realloc($1, $2)\", 0, n);\n\
   \        return p;\n\
    end;"

let realloc_loop_body =
  "function resized(n: Index): Float64 is\n\
   \        var acc: Float64 := 0.0;\n\
   \        for i from 0 to n do\n\
   \            var p: Address[Float64] := @embed(Address[Float64], \"au_realloc($1, $2)\", 0, 32);\n\
   \            p[0] := 1.5;\n\
   \            acc := acc + peek(p);\n\
   \        end for;\n\
   \        return acc;\n\
    end;"

let test_a_realloc_allocation_is_charged _ =
  let mono = allocation_fixture ~bodies:[ realloc_static_body ] in
  let json = HardwareBoundsGate.plan_json mono in
  assert_bool ("the realloc allocation was not charged: " ^ json)
    (contains json "\"bytes\":32");
  let pragmas = [ Common.LiquidPragma ("Profile", "Emit") ] in
  let codes = gate_in_child ~machine:(tiny_machine_profile 16) ~pragmas mono in
  assert_bool ("the oversized realloc did not refuse E6009: " ^ codes)
    (contains codes "E6009");
  let mono, pragmas =
    allocation_prepared ~pragma_lines:[ "Liquid_Hw_Strict" ]
      ~bodies:[ realloc_dynamic_body ] ()
  in
  let out =
    gate_probe_in_child
      ~pragmas:(Common.LiquidPragma ("Profile", "Emit") :: pragmas) mono
  in
  assert_bool ("the dynamic realloc was not refused E6048: " ^ out)
    (contains out "E6048");
  let mono, pragmas =
    allocation_prepared
      ~pragma_lines:[ Printf.sprintf "Liquid_Sku(%S)" (tiny_machine_profile 256) ]
      ~bodies:[ realloc_loop_body ] ()
  in
  let out =
    gate_probe_in_child
      ~pragmas:(Common.LiquidPragma ("Profile", "Emit") :: pragmas) mono
  in
  assert_bool ("the realloc in an unknown loop was not refused E6051: " ^ out)
    (contains out "E6051")

(* EX6b: a call through a function pointer is an unknown callee. Under a
   capacity profile with no `cpu_dram` space the E6050 capacity refusal does
   not run, so a `Liquid_Hw_Strict` module must still refuse the indirect call
   as an uncontracted callee (`E6052`) rather than admitting it. *)
let npu_only_profile =
  {|{"name":"npu_fixture","topology":{"levels":[{"kind":"blocks","max":1}],"dtypes":["i8"]},"spaces":[{"space":"npu_sram","capacity":256,"alignment":1,"granule":1,"replicas":1,"scope":"host","visible_from":["host"],"within":null,"provenance":{"kind":"spec","source":"EX6 test fixture"}}],"transfers":[]}|}

let test_a_strict_indirect_call_is_refused _ =
  let open Stages.Mtast in
  let decl =
    MFunction
      ( Id.fresh_decl_id (),
        Identifier.make_ident "indirect",
        [],
        MonoType.MonoDoubleFloat,
        MReturn
          (MFptrCall
             (Identifier.make_ident "fptr", [], MonoType.MonoDoubleFloat)) )
  in
  let mono = MonoModule (Identifier.make_mod_name "Indirect", [ decl ]) in
  let pragmas =
    [ Common.LiquidPragma ("Profile", "Emit");
      Common.LiquidPragma ("Hw_Strict", "") ]
  in
  let out =
    gate_probe_in_child ~machine:npu_only_profile ~pragmas mono
  in
  assert_bool ("the strict indirect call was not refused E6052: " ^ out)
    (contains out "codes=E6052");
  assert_bool ("the strict refusal did not name the caller and pointer: " ^ out)
    (contains out "'indirect': function pointer 'fptr'");
  let control =
    gate_probe_in_child ~machine:npu_only_profile
      ~pragmas:[ Common.LiquidPragma ("Profile", "Emit") ] mono
  in
  assert_bool ("the non-strict indirect call control was refused: " ^ control)
    (contains control "verdict=admitted")

(* EX6b: calling an allocating local callee inside an unknown-trip loop is an
   unbounded allocation too: each iteration runs the callee and the arena never
   frees its block. The scanner follows local callees, including a callee that
   allocates only through another local callee, and the E6051 refusal names the
   call site. A call to the same callee outside a loop is still admitted. *)
let loop_callee_allocates_body =
  "function calm(): Float64 is\n\
   \        var c: Address[Float64] := allocateBuffer(4);\n\
   \        c[0] := 1.5;\n\
   \        return peek(c);\n\
   \    end;"

let loop_callee_via_other_body =
  "function calm2(): Float64 is\n\
   \        return calm();\n\
   \    end;"

let loop_call_allocating_body =
  "function loopy(n: Nat64): Float64 is\n\
   \        var i: Nat64 := n;\n\
   \        var acc: Float64 := 0.0;\n\
   \        while i > 0 do\n\
   \            acc := acc + calm2();\n\
   \            i := i - 1;\n\
   \        end while;\n\
   \        return acc;\n\
   \    end;"

let test_a_loop_call_to_an_allocating_callee_is_refused _ =
  let mono, pragmas =
    allocation_prepared
      ~pragma_lines:[ Printf.sprintf "Liquid_Sku(%S)" (tiny_machine_profile 256) ]
      ~bodies:[ loop_callee_allocates_body; loop_callee_via_other_body;
                loop_call_allocating_body ] ()
  in
  let out =
    gate_probe_in_child
      ~pragmas:(Common.LiquidPragma ("Profile", "Emit") :: pragmas) mono
  in
  assert_bool
    ("the call to an allocating callee in a while loop was not refused E6051: "
     ^ out)
    (contains out "codes=E6051");
  assert_bool ("the refusal did not name the call site: " ^ out)
    (contains out "call to calm2");
  let mono_control, pragmas_control =
    allocation_prepared
      ~pragma_lines:[ Printf.sprintf "Liquid_Sku(%S)" (tiny_machine_profile 256) ]
      ~bodies:[ loop_callee_allocates_body; loop_callee_via_other_body ] ()
  in
  let admitted =
    gate_probe_in_child
      ~pragmas:(Common.LiquidPragma ("Profile", "Emit") :: pragmas_control)
      mono_control
  in
  assert_bool ("the allocating callee control was refused: " ^ admitted)
    (contains admitted "verdict=admitted")

(* EX6b: a call inside a constant-bound loop whose range is empty never runs,
   so it is not a call edge. Before this fix the zero-multiplicity edge still
   made the caller look recursive and refused E6028. *)
let zero_trip_loop_call_body tripped =
  Printf.sprintf
    "function spin(n: Nat64): Float64 is\n\
     \        var t: Address[Float64] := allocateBuffer(4);\n\
     \        t[0] := 1.5;\n\
     \        var acc: Float64 := 0.0;\n\
     \        for i from %s do\n\
     \            var v: Float64 := spin(n - 1);\n\
     \            acc := acc + v;\n\
     \            acc := acc + peek(t);\n\
     \        end for;\n\
     \        return acc;\n\
      end;"
    tripped

let test_a_zero_trip_loop_call_is_not_an_edge _ =
  let mono = allocation_fixture ~bodies:[ zero_trip_loop_call_body "1 to 0" ] in
  let pragmas = [ Common.LiquidPragma ("Profile", "Emit") ] in
  let out =
    gate_probe_in_child ~machine:(tiny_machine_profile 256) ~pragmas mono
  in
  assert_bool ("the zero-trip loop self-call was refused: " ^ out)
    (contains out "verdict=admitted");
  (* Control: the same loop with two real iterations is still a recursion. *)
  let mono = allocation_fixture ~bodies:[ zero_trip_loop_call_body "0 to 1" ] in
  let out =
    gate_probe_in_child ~machine:(tiny_machine_profile 256) ~pragmas mono
  in
  assert_bool ("the real loop self-call was not refused E6028: " ^ out)
    (contains out "codes=E6028")

(* EX6b: a callee whose only allocation sits in a `for` loop with an empty
   constant range (`from 1 to 0`) never allocates. It must not be marked as
   an allocating callee by the fixed point, and its own empty loop inside a
   `while` must not be refused `E6051` either. *)
let zero_trip_helper_body range =
  Printf.sprintf
    "function calm(): Float64 is\n\
     \        var acc: Float64 := 0.0;\n\
     \        for i from %s do\n\
     \            var t: Address[Float64] := allocateBuffer(4);\n\
     \            t[0] := 1.5;\n\
     \            acc := acc + peek(t);\n\
     \        end for;\n\
     \        return acc;\n\
      end;"
    range

let loop_call_zero_trip_callee_body =
  "function loopy(n: Nat64): Float64 is\n\
   \        var i: Nat64 := n;\n\
   \        var acc: Float64 := 0.0;\n\
   \        while i > 0 do\n\
   \            acc := acc + calm();\n\
   \            i := i - 1;\n\
   \        end while;\n\
   \        return acc;\n\
   \    end;"

let zero_trip_loop_in_while_body =
  "function loopy2(n: Nat64): Float64 is\n\
   \        var i: Nat64 := n;\n\
   \        var acc: Float64 := 0.0;\n\
   \        while i > 0 do\n\
   \            for j from 1 to 0 do\n\
   \                var t: Address[Float64] := allocateBuffer(4);\n\
   \                t[0] := 1.5;\n\
   \                acc := acc + peek(t);\n\
   \            end for;\n\
   \            i := i - 1;\n\
   \        end while;\n\
   \        return acc;\n\
   \    end;"

let test_a_zero_trip_loop_body_allocates_nothing _ =
  let run bodies =
    let mono, pragmas =
      allocation_prepared
        ~pragma_lines:[ Printf.sprintf "Liquid_Sku(%S)" (tiny_machine_profile 256) ]
        ~bodies ()
    in
    gate_probe_in_child
      ~pragmas:(Common.LiquidPragma ("Profile", "Emit") :: pragmas) mono
  in
  let admitted =
    run [ zero_trip_helper_body "1 to 0"; loop_call_zero_trip_callee_body;
          zero_trip_loop_in_while_body ]
  in
  assert_bool ("the zero-trip loop allocation was refused E6051: " ^ admitted)
    (contains admitted "verdict=admitted");
  (* Control: a one-iteration loop really allocates, so the call in the
     unknown loop is still refused E6051. *)
  let control =
    run [ zero_trip_helper_body "0 to 0"; loop_call_zero_trip_callee_body ]
  in
  assert_bool ("the allocating callee control was not refused E6051: " ^ control)
    (contains control "codes=E6051");
  assert_bool ("the refusal did not name the call site: " ^ control)
    (contains control "call to calm")

(* EX6b: a record or union constructor lowers to `__record_new`/`__union_new`,
   which allocate the constructed value through `au_alloc` in the module
   arena. The gate must charge that allocation: a 16-field record is 128 bytes,
   and an `Option` union's widest case has one field, so it is 16 bytes. *)
let constructor_fixture ?(extra = "") body =
  let aum =
    "pragma Unsafe_Module;\n\n"
    ^ "module body Constructors is\n"
    ^ "    record Big: Free is\n"
    ^ "        a: Int64;\n        b: Int64;\n        c: Int64;\n        d: Int64;\n"
    ^ "        e: Int64;\n        f: Int64;\n        g: Int64;\n        h: Int64;\n"
    ^ "        i: Int64;\n        j: Int64;\n        k: Int64;\n        l: Int64;\n"
    ^ "        m: Int64;\n        n: Int64;\n        o: Int64;\n        p: Int64;\n"
    ^ "    end;\n\n"
    ^ "    " ^ extra ^ "\n"
    ^ "    " ^ body ^ "\n"
    ^ "end module body.\n"
  in
  match prepare_source aum with
  | _, prepared -> prepared.Compiler.prepared_mono
  | exception Error.Austral_error e ->
      assert_failure ("the constructor fixture failed the frontend:\n" ^ error_text e)

let constructor_record_body =
  "function make(): Int64 is\n\
   \        let r: Big := Big(a => 1, b => 2, c => 3, d => 4, e => 5, f => 6,\n\
   \                        g => 7, h => 8, i => 9, j => 10, k => 11, l => 12,\n\
   \                        m => 13, n => 14, o => 15, p => 16);\n\
   \        return r.a;\n\
   \    end;"

let constructor_union_body =
  "function some(n: Int64): Int64 is\n\
   \        let opt: Option[Int64] := Some(value => n);\n\
   \        case opt of\n\
   \            when Some(value: Int64) do\n\
   \                return value;\n\
   \            when None do\n\
   \                return 0;\n\
   \        end case;\n\
   \    end;"

let test_a_constructor_allocation_is_charged _ =
  let mono = constructor_fixture constructor_record_body in
  let json = HardwareBoundsGate.plan_json mono in
  assert_bool ("the record constructor was not charged: " ^ json)
    (contains json "\"name\":\"alloc r\"");
  assert_bool ("the record constructor was not charged 128 bytes: " ^ json)
    (contains json "\"bytes\":128");
  let pragmas = [ Common.LiquidPragma ("Profile", "Emit") ] in
  let out = gate_probe_in_child ~machine:(tiny_machine_profile 96) ~pragmas mono in
  assert_bool ("the oversized record constructor was not refused E6009: " ^ out)
    (contains out "codes=E6009");
  let mono_union = constructor_fixture constructor_union_body in
  let json_union = HardwareBoundsGate.plan_json mono_union in
  assert_bool ("the union constructor was not charged: " ^ json_union)
    (contains json_union "\"name\":\"alloc opt\"");
  assert_bool ("the union constructor was not charged 16 bytes: " ^ json_union)
    (contains json_union "\"bytes\":16")

(** EX6b: a dynamic-size allocation inside a constant-bound `for` loop with
    an empty range (`from 1 to 0`) never runs. The strict-mode dynamic scan
    walked the body anyway and refused E6048; the body is now skipped when the
    loop has zero iterations, while a one-iteration loop is still refused. *)
let zero_trip_dynamic_body range =
  Printf.sprintf
    "function dynloop(n: Index): Float64 is\n\
     \        var acc: Float64 := 0.0;\n\
     \        for i from %s do\n\
     \            var t: Address[Float64] := allocateBuffer(n);\n\
     \            t[0] := 1.5;\n\
     \            acc := acc + peek(t);\n\
     \        end for;\n\
     \        return acc;\n\
      end;"
    range

let test_a_zero_trip_loop_dynamic_allocation_is_not_refused _ =
  let run bodies =
    let mono, pragmas =
      allocation_prepared ~pragma_lines:[ "Liquid_Hw_Strict" ] ~bodies ()
    in
    gate_probe_in_child ~machine:(tiny_machine_profile 256) ~pragmas mono
  in
  let admitted = run [ zero_trip_dynamic_body "1 to 0" ] in
  assert_bool ("the zero-trip loop dynamic allocation was refused: " ^ admitted)
    (contains admitted "verdict=admitted");
  (* Control: one iteration really runs the dynamic allocation. *)
  let control = run [ zero_trip_dynamic_body "0 to 0" ] in
  assert_bool ("the one-iteration dynamic allocation was not refused E6048: "
               ^ control)
    (contains control "codes=E6048")

(** EX6b: a call to an uncontracted foreign function inside a constant-bound
    `for` loop with an empty range (`for i from 1 to 0`) never runs, so strict
    mode must not refuse it `E6052`. The scanner now skips the body for a
    zero-iteration loop, while the one-iteration control is still refused. *)
let zero_trip_uncontracted_call_body range =
  Printf.sprintf
    "function outer(): Float64 is\n\
     \        var acc: Float64 := 0.0;\n\
     \        for i from %s do\n\
     \            acc := acc + foreign_value();\n\
     \        end for;\n\
     \        return acc;\n\
      end;"
    range

let test_a_zero_trip_loop_uncontracted_call_is_not_refused _ =
  let run bodies =
    let mono, pragmas =
      allocation_prepared ~pragma_lines:[ "Liquid_Hw_Strict" ] ~bodies ()
    in
    gate_probe_in_child ~machine:(tiny_machine_profile 256) ~pragmas mono
  in
  let admitted =
    run [ foreign_callee_body; zero_trip_uncontracted_call_body "1 to 0" ]
  in
  assert_bool ("the zero-trip loop uncontracted call was refused: " ^ admitted)
    (contains admitted "verdict=admitted");
  (* Control: one iteration really runs the uncontracted call. *)
  let control =
    run [ foreign_callee_body; zero_trip_uncontracted_call_body "0 to 0" ]
  in
  assert_bool ("the one-iteration uncontracted call was not refused E6052: "
               ^ control)
    (contains control "codes=E6052")

(** EX6b: a function-pointer call inside a constant-bound `for` loop with an
    empty range (`for i from 1 to 0`) never runs, so capacity mode must not
    refuse it `E6050`. The scanner now skips the loop body site when the loop
    multiplier is 0, while the one-iteration control is still refused. *)
let zero_trip_indirect_call_fixture lo hi =
  let open Stages.Mtast in
  let decl =
    MFunction
      ( Id.fresh_decl_id (),
        Identifier.make_ident "indirect",
        [],
        MonoType.MonoDoubleFloat,
        MBlock
          ( MFor
              ( Identifier.make_ident "i",
                MIntConstant lo,
                MIntConstant hi,
                MReturn
                  (MFptrCall
                     (Identifier.make_ident "fptr", [],
                      MonoType.MonoDoubleFloat)) ),
            MReturn (MFloatConstant "0.0") ) )
  in
  MonoModule (Identifier.make_mod_name "Indirect", [ decl ])

let test_a_zero_trip_loop_indirect_call_is_not_refused _ =
  let pragmas = [ Common.LiquidPragma ("Profile", "Emit") ] in
  let admitted =
    gate_probe_in_child ~machine:(tiny_machine_profile 256) ~pragmas
      (zero_trip_indirect_call_fixture "1" "0")
  in
  assert_bool ("the zero-trip loop indirect call was refused: " ^ admitted)
    (contains admitted "verdict=admitted");
  (* Control: one iteration really runs the indirect call. *)
  let control =
    gate_probe_in_child ~machine:(tiny_machine_profile 256) ~pragmas
      (zero_trip_indirect_call_fixture "0" "0")
  in
  assert_bool ("the one-iteration indirect call was not refused E6050: " ^ control)
    (contains control "codes=E6050");
  assert_bool ("the refusal did not name the caller and pointer: " ^ control)
    (contains control "'indirect' calls through function pointer 'fptr'")

(** EX6b: a `while` loop nested inside a constant-bound `for` loop with an
    empty range (`for k from 1 to 0`) never runs either. The placement walk and
    capacity fold reset the loop multiplier to unknown for a `while` body, so
    an allocation inside the nested `while` was charged at saturation and
    refused `E6009`; they now keep the enclosing multiplier 0, while the
    one-iteration control is still refused `E6051`. *)
let zero_trip_nested_while_body outer_range =
  Printf.sprintf
    "function nested(n: Nat64): Float64 is\n\
     \        var acc: Float64 := 0.0;\n\
     \        var i: Nat64 := n;\n\
     \        for k from %s do\n\
     \            while i > 0 do\n\
     \                var t: Address[Float64] := allocateBuffer(4);\n\
     \                t[0] := 1.5;\n\
     \                acc := acc + peek(t);\n\
     \                i := i - 1;\n\
     \            end while;\n\
     \        end for;\n\
     \        return acc;\n\
      end;"
    outer_range

let zero_trip_nested_for_body outer_range =
  Printf.sprintf
    "function nested_for(n: Index): Float64 is\n\
     \        var acc: Float64 := 0.0;\n\
     \        for k from %s do\n\
     \            for j from 0 to n do\n\
     \                var t: Address[Float64] := allocateBuffer(4);\n\
     \                t[0] := 1.5;\n\
     \                acc := acc + peek(t);\n\
     \            end for;\n\
     \        end for;\n\
     \        return acc;\n\
      end;"
    outer_range

let test_a_while_inside_a_zero_trip_loop_allocates_nothing _ =
  let run bodies =
    let mono, pragmas =
      allocation_prepared
        ~pragma_lines:[ Printf.sprintf "Liquid_Sku(%S)" (tiny_machine_profile 256) ]
        ~bodies ()
    in
    gate_probe_in_child
      ~pragmas:(Common.LiquidPragma ("Profile", "Emit") :: pragmas) mono
  in
  let admitted =
    run [ zero_trip_nested_while_body "1 to 0";
          zero_trip_nested_for_body "1 to 0" ]
  in
  assert_bool ("the nested loop allocation was refused: " ^ admitted)
    (contains admitted "verdict=admitted");
  (* Control: one outer iteration runs the inner loop and its allocation. *)
  let control_while = run [ zero_trip_nested_while_body "0 to 0" ] in
  assert_bool ("the one-iteration nested while was not refused E6051: "
               ^ control_while)
    (contains control_while "E6051");
  let control_for = run [ zero_trip_nested_for_body "0 to 0" ] in
  assert_bool ("the one-iteration nested for was not refused E6051: "
               ^ control_for)
    (contains control_for "E6051")

let suite =
  "CpsLoopLowering" >::: [
      "a bound of 0 executes once (inclusive)" >:: test_zero_bound_loop_is_inclusive;
      "a bounded loop keeps the inclusive endpoint" >:: test_bounded_loop_is_inclusive;
      "MFor lowers to CmpLte" >:: test_hand_built_for_lowers_to_cmplte;
      "the loop rows account for every loop" >:: test_the_loop_rows_account_for_every_loop;
      "the monomorphic tree anchors the loop denominator"
      >:: test_the_mono_tree_anchors_the_loop_denominator;
      "an uncountable loop is reported as uncountable"
        >:: test_a_runtime_bound_states_a_symbolic_count;
      "the merge refuses a short row set" >:: test_the_merge_refuses_a_short_row_set;
      "a static tile is recognized" >:: test_a_static_tile_is_recognized;
      "a dynamic index is not a tile" >:: test_a_dynamic_index_is_not_a_tile;
      "an out-of-range index is not a tile" >:: test_an_out_of_range_index_is_not_a_tile;
      "the lowering keeps a tile in variables" >:: test_the_lowering_keeps_the_tile_in_variables;
      "the plan reports a tile as a register array"
      >:: test_the_plan_reports_the_tile_as_a_register_array;
      "a source tile is a register array and allocates nothing"
      >:: test_a_source_tile_is_a_register_array;
      "a Pointer index is read-only" >:: test_a_pointer_index_is_read_only;
      "a source tile executes out of registers" >:: test_a_source_tile_executes;
      "a source allocator buffer is a register tile (the call anchor)"
      >:: test_a_source_allocator_buffer_is_a_register_tile;
  "a source allocator tile executes"
      >:: test_a_source_allocator_tile_executes;
      "an escaping allocateBuffer buffer is not a tile"
      >:: test_an_escaping_allocator_buffer_is_not_a_tile;
      "a constant allocation is a memory placement"
      >:: test_a_constant_allocation_is_a_memory_placement;
            "a constant initializer allocation is charged"
        >:: test_a_constant_initializer_allocation_is_charged;
      "an overflowed constant allocation is refused at compile time"
        >:: test_an_overflowing_constant_allocation_is_refused;
            "an overflowed loop allocation is refused at compile time"
      >:: test_an_overflowing_loop_allocation_is_refused;
      "an overflowed loop range is refused at compile time"
      >:: test_an_overflowing_loop_range_is_refused;
      "an oversized allocation is refused at compile time"
        >:: test_an_oversized_allocation_is_refused_at_compile_time;
      "a peak live allocation set is refused at compile time"
      >:: test_a_peak_live_allocation_set_is_refused_at_compile_time;
            "a case binding overlaps an allocation in its branch"
        >:: test_a_case_binding_is_live_through_its_branch;
      "a bounded allocation is admitted under a tiny SKU"
        >:: test_a_bounded_allocation_is_admitted_under_a_tiny_sku;
      "a module-declared SKU selects the profile and records its digest"
        >:: test_a_module_declared_sku_selects_the_profile;
      "conflicting module SKUs are refused"
        >:: test_conflicting_module_skus_are_refused;
      "an unreadable module SKU is refused"
        >:: test_an_unreadable_module_sku_is_refused;
      "an unreadable explicit env profile is refused"
        >:: test_an_unreadable_explicit_env_profile_is_refused;
      "a module SKU wins over an unreadable environment profile"
        >:: test_a_module_sku_wins_over_an_unreadable_environment_profile;
      "an unreadable environment profile is recorded"
        >:: test_an_unreadable_environment_profile_is_recorded;
      "an explicit host profile is recorded with its digest"
        >:: test_an_explicit_host_profile_is_recorded;
      "a default profile is recorded"
        >:: test_a_default_profile_is_recorded;
      "a cross-call peak is refused as E6027"
        >:: test_a_cross_call_peak_is_refused;
      "a concrete method allocation is charged and folds into its caller"
        >:: test_a_concrete_method_allocation_is_charged;
      "sequential calls compose by max"
        >:: test_sequential_calls_compose_by_max;
      "an allocating recursion is refused as E6028"
        >:: test_allocating_recursion_is_refused;
      "strict mode refuses dynamic-size allocations"
        >:: test_strict_mode_refuses_dynamic_allocations;
      "host StepMax and StackMax refuse the walk and depth"
        >:: test_host_ceilings_refuse_the_walk_and_depth;
      "a capacity contract cuts recursive admission"
        >:: test_a_capacity_contract_cuts_recursive_admission;
      "a capacity contract is a cut point for callers"
        >:: test_a_capacity_contract_is_a_cut_point_for_callers;
      "a contracted terminal is named by its contract"
        >:: test_a_contracted_terminal_is_named_by_its_contract;
      "a foreign contract is a cut point for callers"
        >:: test_a_foreign_contract_is_a_cut_point_for_callers;
      "an imported contract is a cut point for callers"
        >:: test_an_imported_contract_is_a_cut_point_for_callers;
      "strict mode refuses uncontracted external calls"
        >:: test_strict_mode_refuses_uncontracted_calls;
      "an imported alias contract matches either name"
        >:: test_an_imported_alias_contract_matches_either_name;
      "a local function shadows an imported declaration name"
        >:: test_a_local_function_shadows_an_imported_declaration_name;
      "an imported method contract is a cut point for callers"
        >:: test_an_imported_method_contract_is_a_cut_point_for_callers;
      "a local method contract binds the method summary"
        >:: test_a_local_method_contract_binds_its_summary;
      "a too-small capacity contract is refused as E6049"
        >:: test_a_too_small_capacity_contract_is_refused;
      "a capacity contract must hold across recursion"
        >:: test_a_capacity_contract_must_hold_across_recursion;
      "conflicting capacity contracts are refused"
        >:: test_conflicting_capacity_contracts_are_refused;
      "a duplicate capacity contract field is refused"
        >:: test_a_duplicate_capacity_contract_field_is_refused;
      "a depth-parameterized contract admits growing recursion"
        >:: test_a_depth_parameterized_contract_admits_growing_recursion;
      "a depth-parameterized contract checks the declared depth"
        >:: test_a_depth_parameterized_contract_checks_the_depth;
      "a huge depth contract does not stall the gate"
        >:: test_a_huge_depth_contract_does_not_stall_the_gate;
      "an overflowing contract reach is refused"
        >:: test_an_overflowing_contract_reach_is_refused;
      "conflicting capacity contract depths are refused"
        >:: test_conflicting_capacity_contract_depths_are_refused;
      "an allocation bound covers a dynamic shape"
        >:: test_an_allocation_bound_covers_a_dynamic_shape;
      "an allocation bound is checked against the contract"
        >:: test_an_allocation_bound_is_checked_against_the_contract;
      "an allocation bound is charged in the placement plan"
        >:: test_an_allocation_bound_is_charged_in_the_placement_plan;
      "conflicting allocation bounds are refused"
        >:: test_conflicting_allocation_bounds_are_refused;
      "a zero allocation bound is refused"
        >:: test_a_zero_allocation_bound_is_refused;
      "an invalid gate contract is refused"
        >:: test_an_invalid_gate_contract_is_refused;
      "strict and relaxed mode markers conflict"
        >:: test_strict_and_relaxed_markers_conflict;
      "strict mode refuses an unbound dynamic allocation"
        >:: test_strict_mode_refuses_an_unbound_dynamic_allocation;
      "an allocation bound charges an unbound dynamic allocation"
        >:: test_an_allocation_bound_charges_an_unbound_dynamic_allocation;
      "a non-binding static allocation is charged"
        >:: test_a_nonbinding_static_allocation_is_charged;
      "a module constant sizes an allocation"
        >:: test_a_module_constant_sizes_an_allocation;
      "a local constant sizes an allocation"
        >:: test_a_local_constant_sizes_an_allocation;
      "a reassigned local is not constant"
        >:: test_a_reassigned_local_is_not_constant;
      "a constant expression sizes an allocation and a loop"
        >:: test_a_constant_expression_sizes_an_allocation;
      "a suffix-named user call is not constant arithmetic"
        >:: test_a_suffix_named_user_call_is_not_constant;
      "a negative constant allocation is refused"
        >:: test_a_negative_constant_allocation_is_refused;
      "a constant loop allocation is charged per iteration"
        >:: test_a_constant_loop_allocation_is_charged_per_iteration;
      "an allocation in an unknown loop is refused"
        >:: test_an_allocation_in_an_unknown_loop_is_refused;
      "an allocation in a non-constant for loop is refused"
        >:: test_an_allocation_in_a_non_constant_for_loop_is_refused;
      "an allocation in a while condition is refused"
        >:: test_a_while_condition_allocation_is_refused;
      "a register tile in an unknown loop is not refused"
        >:: test_a_tile_in_an_unknown_loop_is_not_refused;
      "a sandboxed tile in an unknown loop is refused"
        >:: test_a_tile_in_a_sandboxed_unknown_loop_is_refused;
      "a constant initializer call composes in the fold"
        >:: test_a_constant_initializer_call_composes_in_the_fold;
      "sibling branches compose by max"
        >:: test_sibling_branches_compose_by_max;
      "an indirect call is refused under capacity"
        >:: test_an_indirect_call_is_refused_under_capacity;
      "the default profile runs the capacity fold"
        >:: test_the_default_profile_runs_the_capacity_fold;
      "the refinement rows report the tile's spans and the pass's three bounds"
      >:: test_the_refinement_rows_report_the_tile;
      "a host with no StepMax or StackMax gets no bound stated"
      >:: test_a_host_that_declares_no_bounds_states_none;
      "the refinement rows report a literal-bound loop's count"
      >:: test_the_refinement_rows_report_a_loop;
      "the refinement rows report a release's target edge"
      >:: test_the_refinement_rows_report_a_release;
      "the refinement rows report an erasure at the cps pass"
      >:: test_the_refinement_rows_report_an_erasure;
      "the refinement rows report the declared enclosure"
      >:: test_the_refinement_rows_report_an_enclosure;
      "the erasure denominator is each pass's functions, not the rows"
      >:: test_the_erasure_denominator_is_the_build;
      "the enclosure denominator is the leg's goal list"
      >:: test_the_enclosure_denominator_is_the_goal_list;
      "a call before a loop allocation sees earlier iterations"
        >:: test_loop_call_before_allocation_is_refused;
      "a recursion through an allocating callee is refused"
        >:: test_a_recursion_through_an_allocating_callee_is_refused;
      "a realloc allocation is charged"
        >:: test_a_realloc_allocation_is_charged;
      "a strict indirect call is refused"
        >:: test_a_strict_indirect_call_is_refused;
      "a loop call to an allocating callee is refused"
        >:: test_a_loop_call_to_an_allocating_callee_is_refused;
      "a zero-trip loop call is not an edge"
        >:: test_a_zero_trip_loop_call_is_not_an_edge;
      "a zero-trip loop body allocates nothing"
        >:: test_a_zero_trip_loop_body_allocates_nothing;
      "a constructor allocation is charged"
        >:: test_a_constructor_allocation_is_charged;
      "a zero-trip loop dynamic allocation is not refused"
        >:: test_a_zero_trip_loop_dynamic_allocation_is_not_refused;
      "a zero-trip loop uncontracted call is not refused"
        >:: test_a_zero_trip_loop_uncontracted_call_is_not_refused;
      "a zero-trip loop indirect call is not refused"
        >:: test_a_zero_trip_loop_indirect_call_is_not_refused;
      "a while inside a zero-trip loop allocates nothing"
        >:: test_a_while_inside_a_zero_trip_loop_allocates_nothing;
    ]

let () = run_test_tt_main suite
