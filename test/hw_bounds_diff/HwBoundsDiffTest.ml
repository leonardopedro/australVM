(* extended.md EX7c: seeded, shrinkable differential oracle.
   
   Compares the EX6 static byte bound (`HardwareBoundsGate.static_peak_bytes`)
   with the real arena high-water mark of executing the same generated module
   through the bridge (`install_arena` / `arena_used`). The seed token is
   deterministic and replayable; on a mismatch the oracle shrinks to the
   smallest failing seed. A planted under-charge mutant must fail and print
   that minimal seed. Static admission is never replaced by this oracle. *)

open OUnit2

type shape = {
  fields : int;       (* record fields, 1..4 *)
  base_allocs : int;  (* record allocations before the loop, 1..3 *)
  loop_bound : int;   (* inclusive loop bound, 0..4 *)
  loop_allocs : int;  (* record allocations inside the loop, 0..2 *)
}

let decode seed =
  let seed = max 0 seed in
  let fields = 1 + seed mod 4 in
  let seed = seed / 4 in
  let base_allocs = 1 + seed mod 3 in
  let seed = seed / 3 in
  let loop_bound = seed mod 5 in
  let seed = seed / 5 in
  let loop_allocs = seed mod 3 in
  { fields; base_allocs; loop_bound; loop_allocs }

let encode s =
  (((s.loop_allocs * 5 + s.loop_bound) * 3 + (s.base_allocs - 1)) * 4)
  + (s.fields - 1)

let seed_token seed = Printf.sprintf "ex7c-%d" (encode (decode seed))

let field_names fields =
  ["a"; "b"; "c"; "d"]
  |> List.filteri (fun i _ -> i < fields)

let record_source (s : shape) =
  let names = field_names s.fields in
  let fields_decl =
    String.concat "" (List.map (fun f -> "        " ^ f ^ ": Int64;\n") names)
  in
  let ctor value =
    String.concat ", "
      (List.mapi (fun i f -> Printf.sprintf "%s => %d" f (value + i)) names)
  in
  let buf = Buffer.create 256 in
  Buffer.add_string buf "module body Diff is\n";
  Buffer.add_string buf "    record Cell: Free is\n";
  Buffer.add_string buf fields_decl;
  Buffer.add_string buf "    end;\n";
  Buffer.add_string buf "    function run(): Int64 is\n";
  for i = 0 to s.base_allocs - 1 do
    Buffer.add_string buf
      (Printf.sprintf "        let c%d: Cell := Cell(%s);\n" i (ctor (i + 1)))
  done;
  Buffer.add_string buf "        var acc: Int64 := 0;\n";
  Buffer.add_string buf
    (Printf.sprintf "        for i from 0 to %d do\n" s.loop_bound);
  for i = 0 to s.loop_allocs - 1 do
    Buffer.add_string buf
      (Printf.sprintf "            let l%d: Cell := Cell(%s);\n" i
         (ctor (i + 2)))
  done;
  if s.loop_allocs > 0 then
    Buffer.add_string buf "            acc := acc + l0.a;\n"
  else
    Buffer.add_string buf "            acc := acc + c0.a;\n";
  Buffer.add_string buf "        end for;\n";
  Buffer.add_string buf "        return acc + c0.a;\n";
  Buffer.add_string buf "    end;\n";
  Buffer.add_string buf "end module body.\n";
  Buffer.contents buf

let prepare shape =
  let env = Compiler.cenv Compiler.empty_compiler in
  let source =
    Compiler.BodyModuleSource
      { body_filename = "Diff.aum"; body_code = record_source shape }
  in
  match Compiler.prepare_module env source with
  | _, prepared -> prepared.Compiler.prepared_mono
  | exception Error.Austral_error e ->
      assert_failure
        ("the generated module failed the frontend:\n"
         ^ Error.render_error_to_plain e)

let run_dynamic shape =
  let mono = prepare shape in
  let (funcs, _) =
    Compiler_cps.compile_module_cps
      ~admitted:(AdmittedModule.mint ~name:"Diff" ~pragmas:[]) mono
  in
  let fn =
    match
      List.find_opt
        (fun (f : CpsGen.function_def) -> f.CpsGen.name = "run")
        funcs
    with
    | Some f -> f
    | None -> assert_failure "the generated module has no run function"
  in
  assert_bool "the JIT bridge did not initialize"
    (CamlCompiler_rust_bridge.initialize ());
  let base = CamlCompiler_rust_bridge.install_arena 65536 in
  if base = Int64.zero then assert_failure "the bridge refused a 64 KiB arena";
  let (ptr, err) =
    CamlCompiler_rust_bridge.compile_binary (CpsGen.serialize_functions [ fn ])
  in
  if ptr = Int64.zero then
    assert_failure
      ("the generated module did not compile: "
       ^ match err with Some m -> m | None -> "unknown");
  ignore (CamlCompiler_rust_bridge.execute_function ptr);
  CamlCompiler_rust_bridge.arena_used ()

(* The static EX6 bound for the same entry, aligned to the arena's 16-byte
   allocation granularity. `mutate` is the planted under-charge control: it
   reports the bound 16 bytes lower than the gate computes. *)
let static_bound ~mutate shape =
  let mono = prepare shape in
  let bound =
    HardwareBoundsGate.static_peak_bytes ~granule:16 ~contracts:[]
      ~entry:"run" mono
  in
  if mutate then max 0 (bound - 16) else bound

type oracle_result =
  | Agree of { static : int; used : int }
  | Mismatch of { seed : int; token : string; static : int; used : int }

let check_seed ~mutate seed =
  let shape = decode seed in
  let static = static_bound ~mutate shape in
  let used = run_dynamic shape in
  if Sys.getenv_opt "DEBUG_DIFF" <> None then
    Printf.eprintf "seed=%d token=%s static=%d used=%d\n%!" seed
      (seed_token seed) static used;
  if used <= static then Agree { static; used }
  else Mismatch { seed; token = seed_token seed; static; used }

let shrink ~mutate =
  let rec loop seed =
    if seed > 200 then None
    else
      match check_seed ~mutate seed with
      | Agree _ -> loop (seed + 1)
      | Mismatch _ as mismatch -> Some mismatch
  in
  loop 0

let test_static_bound_covers_dynamic_arena _ =
  for seed = 0 to 15 do
    let shape = decode seed in
    let static = static_bound ~mutate:false shape in
    let used = run_dynamic shape in
    assert_bool
      (Printf.sprintf "seed %s: static bound %d < arena high-water %d"
         (seed_token seed) static used)
      (used <= static);
    assert_bool
      (Printf.sprintf "seed %s: a positive allocation was charged zero bytes"
         (seed_token seed))
      (static > 0)
  done

let test_under_charge_mutant_fails_and_prints_minimal_seed _ =
  match shrink ~mutate:true with
  | None -> assert_failure "the under-charge mutant survived every seed"
  | Some (Agree _) -> assert_failure "shrink returned an agreeing seed"
  | Some (Mismatch { seed; token; static; used }) ->
      let printed =
        Printf.sprintf
          "[oracle] EX6 under-charge mutant failed; minimal seed: %s (seed=%d, \
           static=%d, used=%d)"
          token seed static used
      in
      print_endline printed;
      assert_bool
        (Printf.sprintf "the minimal seed %s was not the smallest failing seed" token)
        (seed = 0);
      for earlier = 0 to seed - 1 do
        match check_seed ~mutate:true earlier with
        | Agree _ -> ()
        | Mismatch _ ->
            assert_failure
              (Printf.sprintf "seed %d also fails but %s was reported"
                 earlier token)
      done

let suite =
  "hw_bounds_diff"
  >::: [
         "static bound covers dynamic arena high-water" >::
           test_static_bound_covers_dynamic_arena;
         "under-charge mutant fails and prints its minimal seed" >::
           test_under_charge_mutant_fails_and_prints_minimal_seed;
       ]

let () = run_test_tt_main suite
