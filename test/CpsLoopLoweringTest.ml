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
  let (funcs, _) = Compiler_cps.compile_module_cps mono in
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

(* Reachability, pinned half one: the recognizer's shape is not writable from
   Austral source today, because `augment_array_index` accepts only a
   `Span`/`SpanMut` value or a read/write reference *to* one
   (`cant_index_not_span` otherwise). So the lowering half above is a
   precondition, not yet a feature a program can reach; when this test starts
   failing, the surface exists and the tile path becomes live. *)
let test_a_raw_address_cannot_be_indexed _ =
  let aum =
    "module body Tiles is\n"
    ^ "    function tileSum(): F64 is\n"
    ^ "        let t: Address[F64] := @embed(Address[F64], \"au_calloc($1, $2)\", sizeof(F64), 4);\n"
    ^ "        t[0] := 1.5;\n"
    ^ "        return t[0];\n"
    ^ "    end;\n"
    ^ "end module body.\n"
  in
  let env = Compiler.cenv Compiler.empty_compiler in
  let source = Compiler.BodyModuleSource { body_filename = "Tiles.aum"; body_code = aum } in
  match Compiler.prepare_module env source with
  | _ -> assert_failure "an Address was indexable: the tile surface now exists"
  | exception Error.Austral_error _ -> ()

(* Reachability, pinned half two, and it is the sharper half: even a program
   that steps around the missing index operator makes no register claim. A
   source function allocates a literal-count buffer and touches it only at
   literal indices — through `store`/`load`/`positiveOffset`, because the only
   indexable value is a `Span`/`Span!` and a span's region has no denotable
   name, so a span over a locally allocated buffer cannot be typed at all.

   That program lowers to a call of the monomorphized `Memory.allocateBuffer`
   (`addr = monomorph_(Id.MonoId 13)(4)`), whose *own* body is
   `return au_calloc(8, count)`, and its accesses are calls to `load` and
   `positiveOffset`. The recognizer looks for the `au_calloc` embed and
   `MArrayIndex` in the body it is judging, so it sees neither: the tile shape
   exists only in the hand-built IR above, not in anything the frontend emits.

   So the register-tile path is a precondition for a surface that does not exist
   yet, and this test is the measurement of that. It fails the day either half
   lands — an indexable buffer, or an allocation anchor a source module carries
   itself — and the tile path then becomes live. *)
let test_a_source_buffer_makes_no_register_claim _ =
  let aum =
    "pragma Unsafe_Module;\n\n"
    ^ "import Austral.Memory (Pointer, Address, allocateBuffer, nullCheck,\n"
    ^ "    deallocate, load, store, positiveOffset);\n\n"
    ^ "module body Tiles is\n"
    ^ "    function tileSum(): Float64 is\n"
    ^ "        let addr: Address[Float64] := allocateBuffer(4);\n"
    ^ "        case nullCheck(addr) of\n"
    ^ "            when Some(value: Pointer[Float64]) do\n"
    ^ "                store(positiveOffset(value, 0), 1.5);\n"
    ^ "                store(positiveOffset(value, 3), 2.5);\n"
    ^ "                let a: Float64 := load(positiveOffset(value, 0));\n"
    ^ "                let b: Float64 := load(positiveOffset(value, 3));\n"
    ^ "                deallocate(value);\n"
    ^ "                return a + b;\n"
    ^ "            when None do\n"
    ^ "                abort(\"no memory\");\n"
    ^ "        end case;\n"
    ^ "    end;\n"
    ^ "end module body.\n"
  in
  let env = Compiler.cenv Compiler.empty_compiler in
  let source = Compiler.BodyModuleSource { body_filename = "Tiles.aum"; body_code = aum } in
  match Compiler.prepare_module env source with
  | _, prepared ->
      let json = HardwareBoundsGate.plan_json prepared.Compiler.prepared_mono in
      assert_bool ("a source buffer became a register claim: " ^ json)
        (contains json "\"registers\":[]")
  | exception Error.Austral_error e ->
      assert_failure
        ("the buffer fixture failed the frontend:\n" ^ Error.render_error_to_plain e)

let suite =
  "CpsLoopLowering" >::: [
      "a bound of 0 executes once (inclusive)" >:: test_zero_bound_loop_is_inclusive;
      "a bounded loop keeps the inclusive endpoint" >:: test_bounded_loop_is_inclusive;
      "MFor lowers to CmpLte" >:: test_hand_built_for_lowers_to_cmplte;
      "a static tile is recognized" >:: test_a_static_tile_is_recognized;
      "a dynamic index is not a tile" >:: test_a_dynamic_index_is_not_a_tile;
      "an out-of-range index is not a tile" >:: test_an_out_of_range_index_is_not_a_tile;
      "the lowering keeps a tile in variables" >:: test_the_lowering_keeps_the_tile_in_variables;
      "the plan reports a tile as a register array"
      >:: test_the_plan_reports_the_tile_as_a_register_array;
      "a raw Address cannot be indexed (the surface gap)"
      >:: test_a_raw_address_cannot_be_indexed;
      "a source buffer makes no register claim (the anchor gap)"
      >:: test_a_source_buffer_makes_no_register_claim;
    ]

let () = run_test_tt_main suite
