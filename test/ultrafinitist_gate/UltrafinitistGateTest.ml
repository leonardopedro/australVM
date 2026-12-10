(*
   Part of the Austral project, under the Apache License v2.0 with LLVM Exceptions.
   See LICENSE file for details.

   SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception

   UL1 acceptance, driven through the real compiler: a module that declares

       pragma Liquid_Profile(Ultrafinitist);

   opts into the finite-carrier profile, and the two shapes outside it are
   refused before anything is emitted (`E6040`, `lib/liquid/UltrafinitistGate.ml`):

   - an unbounded carrier — the TRL `List[T]` sort, or a declared type that
     reaches itself (the `Chain` case below is the same refusal under a name
     that is not `List`, which is what makes the rule structural rather than a
     lookup);
   - an unrestricted product, `x * y` with both factors unknown.

   The positive cases are the other half of the claim: a fixed extent
   (`Span[T, N]`) and a literal scaling (`2 * n`) are admitted, a module that
   declared no profile is untouched even when its contract has the offending
   shape, and the profile composes with a lowering lane rather than replacing
   it (`Sirk` + `Ultrafinitist` is one lane and one profile, not a conflict).

   Dynamic AST checks are covered where they can be stated precisely — the
   `Chain` case — rather than by a unit test that only re-reads the message.
*)

open OUnit2

let contains ~(needle : string) (hay : string) : bool =
  let n = String.length needle and h = String.length hay in
  let rec at i =
    if i + n > h then false
    else if String.sub hay i n = needle then true
    else at (i + 1)
  in
  n = 0 || at 0

let read_file path =
  let ic = open_in_bin path in
  let n = in_channel_length ic in
  let s = really_input_string ic n in
  close_in ic;
  s

let write_file path contents =
  let oc = open_out_bin path in
  output_string oc contents;
  close_out oc

(* `AUSTRAL_BIN` first (the CLI passes it), else the `bin/` beside the test
   executable. The dependency in `dune` makes `dune runtest` build it. *)
let compiler () =
  match Sys.getenv_opt "AUSTRAL_BIN" with
  | Some p -> p
  | None ->
     let rec search dir hops =
       let candidate = Filename.concat dir "bin/austral.exe" in
       if Sys.file_exists candidate then candidate
       else if hops = 0 then
         failwith
           "ultrafinitist_gate: no bin/austral.exe above the test executable; \
            build the compiler (dune build bin/) or set AUSTRAL_BIN"
       else search (Filename.dirname dir) (hops - 1)
     in
     search (Filename.dirname Sys.executable_name) 4

let workdir () =
  Filename.concat (Filename.dirname Sys.executable_name) "ultrafinitist-scratch"

let compile ?(env = "") ~(name : string) (source : string) : int * string =
  let dir = workdir () in
  (try Unix.mkdir dir 0o755 with _ -> ());
  let src = Filename.concat dir (name ^ ".aum") in
  let err = Filename.concat dir (name ^ ".err") in
  write_file src source;
  let out = Filename.concat dir (name ^ ".c") in
  let cmd =
    Printf.sprintf "%s%s compile --target-type=c --no-entrypoint --output=%s %s 2>%s"
      env (Filename.quote (compiler ())) (Filename.quote out) (Filename.quote src)
      (Filename.quote err)
  in
  let rc = Sys.command cmd in
  let stderr = try read_file err with _ -> "" in
  (rc, stderr)

(* The profile is what decides these cases, so the environment must not: a
   shell exporting a lane would otherwise change what a case compiles. *)
let isolated = "env -u AUSTRAL_HW_LANE "

let profile = "pragma Liquid_Profile(Ultrafinitist);\n"

(** A fixed extent and a literal scaling — both inside the profile. *)
let fixed_extent =
  profile
  ^ {|module body UltraFixed is
    pragma Liquid_Indexed(Index => "xs n");
    pragma Liquid_Requires(Contract => "n >= 0");
    pragma Liquid_Requires(Contract => "2 * n <= 8");
    pragma Liquid_Requires(Contract => "xs : Span[Nat8, n]");
    function head(xs: Span[Nat8, Static], n: Int64): Int64 is
        return 0;
    end;

    function main(): ExitCode is
        return ExitSuccess();
    end;
end module body.
|}

(** The unbounded carrier, written as the module's own declared list type. *)
let list_carrier =
  profile
  ^ {|module body UltraList is
    pragma Liquid_Family(Index => "Int64 Nat");
    union List: Free is
        case Nil;
        case Cons is
            head: Int64;
            tail: List;
    end;

    pragma Liquid_Indexed(Index => "xs n");
    pragma Liquid_Requires(Contract => "xs : List[n]");
    function first(xs: List): Int64 is
        return 0;
    end;

    function main(): ExitCode is
        return ExitSuccess();
    end;
end module body.
|}

(** The same recursive carrier under a name the gate has never heard of: the
    refusal has to come from the shape, not from the spelling. *)
let renamed_carrier =
  profile
  ^ {|module body UltraChain is
    pragma Liquid_Family(Index => "Int64 Nat");
    union Chain: Free is
        case End;
        case Link is
            at: Int64;
            rest: Chain;
    end;

    pragma Liquid_Indexed(Index => "xs n");
    pragma Liquid_Requires(Contract => "xs : Chain[n]");
    function first(xs: Chain): Int64 is
        return 0;
    end;

    function main(): ExitCode is
        return ExitSuccess();
    end;
end module body.
|}

(** `x * y` with both factors unknown. *)
let unrestricted_product =
  profile
  ^ {|module body UltraProduct is
    pragma Liquid_Requires(Contract => "n >= 0");
    pragma Liquid_Requires(Contract => "m * n <= 8");
    function area(n: Int64, m: Int64): Int64 is
        return 0;
    end;

    function main(): ExitCode is
        return ExitSuccess();
    end;
end module body.
|}

(** The same contract with no profile declaration: the control for inertness. *)
let product_without_profile =
  {|module body PlainProduct is
    pragma Liquid_Requires(Contract => "n >= 0");
    pragma Liquid_Requires(Contract => "m * n <= 8");
    function area(n: Int64, m: Int64): Int64 is
        return 0;
    end;

    function main(): ExitCode is
        return ExitSuccess();
    end;
end module body.
|}

(** A lowering lane and the profile are two declarations, not a conflict. *)
let lane_and_profile =
  "pragma Liquid_Profile(Sirk);\n" ^ profile
  ^ {|module body UltraBoth is
    pragma Liquid_Requires(Contract => "n >= 0");
    function hold(n: Int64): Int64 is
        return n;
    end;

    function main(): ExitCode is
        return ExitSuccess();
    end;
end module body.
|}

let admits name source ~lane =
  name >:: fun _ ->
  let rc, err = compile ~env:isolated ~name source in
  assert_bool
    (Printf.sprintf "%s should compile, but exited %d:\n%s" name rc err)
    (rc = 0);
  let needle =
    Printf.sprintf "admitted in the %s lane" lane
  in
  assert_bool
    (Printf.sprintf "%s: stderr does not contain %S:\n%s" name needle err)
    (contains ~needle err)

let refuses name source ~needles =
  name >:: fun _ ->
  let rc, err = compile ~env:isolated ~name source in
  assert_bool
    (Printf.sprintf "%s should be refused, but exited 0:\n%s" name err)
    (rc <> 0);
  List.iter
    (fun needle ->
      assert_bool
        (Printf.sprintf "%s: stderr does not contain %S:\n%s" name needle err)
        (contains ~needle err))
    needles

let admitted =
  "inside the finite carrier" >::: [
    admits "fixed_extent" fixed_extent ~lane:"emit";
    admits "lane_and_profile" lane_and_profile ~lane:"sirk";
    (* The inertness control: the profile is a declaration, so a module that
       did not make it keeps the compiler it had. *)
    admits "no_profile_is_untouched" product_without_profile ~lane:"emit";
  ]

let refused =
  "outside the finite carrier" >::: [
    refuses "list_carrier" list_carrier
      ~needles:
        [ "E6040"; "UF1 (A1)"; "`List`, whose carrier is unbounded";
          "Span[T, N]" ];
    refuses "renamed_carrier" renamed_carrier
      ~needles:[ "E6040"; "UF1 (A1)"; "`Chain`, whose carrier is unbounded" ];
    refuses "unrestricted_product" unrestricted_product
      ~needles:
        [ "E6040"; "UF2 (A3/N1)"; "multiplies two unknown values"; "`m` * `n`" ];
  ]

let suite = "ultrafinitist_gate" >::: [ admitted; refused ]

let () = run_test_tt_main suite
