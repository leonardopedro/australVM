(*
   Part of the Austral project, under the Apache License v2.0 with LLVM Exceptions.
   See LICENSE file for details.

   SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception

   L12.1 acceptance, driven through the real compiler at `--target-type=tc`.
   Every case is about the diagnostic or evidence a user sees: the opt-in
   fragment admits one explicitly indexed family, ties its index to the
   constructors and to its call sites, and refuses a wrong element width, a
   wrong index arity, a branch binder at declaration level, a branch equality
   used outside its `case`, and a return that does not preserve the index. The
   erasure case compiles the same program with and without the pragmas and
   compares the emitted CPS bytes.
*)

open OUnit2

let compiler () =
  match Sys.getenv_opt "AUSTRAL_BIN" with
  | Some p -> p
  | None ->
     let bin_dir =
       Filename.concat
         (Filename.dirname (Filename.dirname Sys.executable_name))
         "bin"
     in
     Filename.concat bin_dir "austral.exe"

let workdir () =
  match Sys.getenv_opt "AUSTRAL_FAMILY_WORKDIR" with
  | Some p -> p
  | None ->
     Filename.concat (Filename.dirname Sys.executable_name) "family-scratch"

let write_file path contents =
  let oc = open_out_bin path in
  output_string oc contents;
  close_out oc

let read_file path =
  let ic = open_in_bin path in
  let n = in_channel_length ic in
  let s = really_input_string ic n in
  close_in ic;
  s

let contains ~(needle : string) (hay : string) : bool =
  let n = String.length needle and h = String.length hay in
  let rec at i =
    if i + n > h then false
    else if String.sub hay i n = needle then true
    else at (i + 1)
  in
  n = 0 || at 0

let compile ~(name : string) ?(evidence : bool = false) (source : string) :
    int * string * string =
  let dir = workdir () in
  (try Unix.mkdir dir 0o755 with _ -> ());
  let src = Filename.concat dir (name ^ ".aum") in
  let err = Filename.concat dir (name ^ ".err") in
  let ev = Filename.concat dir (name ^ ".evidence") in
  (try Sys.remove ev with _ -> ());
  write_file src source;
  let ev_prefix =
    if evidence then
      Printf.sprintf "AUSTRAL_LIQUID_FAMILY_EVIDENCE=%s " (Filename.quote ev)
    else ""
  in
  let cmd =
    Printf.sprintf "%s%s compile %s --target-type=tc 2>%s" ev_prefix
      (Filename.quote (compiler ()))
      (Filename.quote src) (Filename.quote err)
  in
  let rc = Sys.command cmd in
  let stderr = try read_file err with _ -> "" in
  let evidence = try read_file ev with _ -> "" in
  (rc, stderr, evidence)

(* The module under test. `family`, `map_ensures`, `map_cons` and
   `measure_step` are the single mutable pieces, so each refusal differs from
   the accepted program in exactly one place. *)
let program ~family ~map_ensures ~map_cons ~measure_step (extra : string) =
  Printf.sprintf
    {|module body Family is
    union List: Free is
        case Nil;
        case Cons is
            head: Int64;
            tail: List;
    end;

    pragma Liquid_Descent;
    pragma Liquid_Family(Index => "%s");
    function length(xs: List): Int64 is
        case xs of
            when Nil do
                return 0;
            when Cons(head: Int64, tail: List) do
                %s
        end case;
    end;

    pragma Liquid_Descent;
    pragma Liquid_Indexed(Index => "xs n");
    pragma Liquid_Requires(Contract => "xs : List[n]");
    pragma Liquid_Ensures(Contract => "%s");
    function map(xs: List): List is
        case xs of
            when Nil do
                return Nil();
            when Cons(head: Int64, tail: List) do
                %s
        end case;
    end;

    pragma Liquid_Indexed(Index => "xs n");
    pragma Liquid_Requires(Contract => "xs : List[n]");
    pragma Liquid_Ensures(Contract => "result : List[n]");
    function id(xs: List): List is
        return xs;
    end;

    pragma Liquid_Indexed(Index => "xs n");
    pragma Liquid_Requires(Contract => "xs : List[n]");
    pragma Liquid_Ensures(Contract => "result : List[n]");
    function copy(xs: List): List is
        return id(xs);
    end;
%s
    function main(): ExitCode is
        let xs: List := Cons(head => 1, tail => Nil());
        let n: Int64 := length(xs);
        return ExitSuccess();
    end;
end module body.
|}
    family measure_step map_ensures map_cons extra

let step_good =
  "let one: Int64 := 1;\n                return one + length(tail);"

let cons_good = "return Cons(head => head, tail => map(tail));"

let accepted ?(family = "Int64 Nat") ?(map_ensures = "result : List[n]")
    ?(map_cons = cons_good) ?(measure_step = step_good) () =
  program ~family ~map_ensures ~map_cons ~measure_step ""

let expects_refusal name source ~needles =
  name >:: fun _ ->
  let rc, err, _ = compile ~name source in
  assert_bool
    (Printf.sprintf "%s should be refused, but exited 0:\n%s" name err)
    (rc <> 0);
  List.iter
    (fun needle ->
      assert_bool
        (Printf.sprintf "%s: stderr does not contain %S:\n%s" name needle err)
        (contains ~needle err))
    needles

(* `--output` is required by the CLI, and the C step cannot accept the
   by-value recursive union; the CPS bytes are written before that step, which
   is exactly the artifact this case compares. Both runs are asserted to fail
   the same way so the comparison is not read as a successful codegen. *)
let compile_to_cps ~work name source =
  let src = Filename.concat work (name ^ ".aum") in
  let cps = Filename.concat work (name ^ ".cpsbin") in
  let c = Filename.concat work (name ^ ".c") in
  let err = Filename.concat work (name ^ ".err") in
  write_file src source;
  let cmd =
    Printf.sprintf
      "CPS_JIT_ADVISORY=1 %s compile %s --entrypoint=Family:main \
       --use-cps-jit --emit-cps=%s --output=%s >%s 2>%s"
      (Filename.quote (compiler ())) (Filename.quote src) (Filename.quote cps)
      (Filename.quote c)
      (Filename.quote (Filename.concat work (name ^ ".out")))
      (Filename.quote err)
  in
  let rc = Sys.command cmd in
  (rc, (try read_file err with _ -> ""), read_file cps)

(* The same program with every `pragma` line removed: the family declaration,
   the two index declarations and the descent marker all erase. *)
let unmarked (source : string) : string =
  String.split_on_char '\n' source
  |> List.filter (fun line ->
         not
           (match String.trim line with
            | "" -> false
            | l -> String.length l >= 6 && String.sub l 0 6 = "pragma"))
  |> String.concat "\n"

let suite =
  "LiquidFamily" >::: [
    "accepts the checked family and reports what it checked"
      >:: (fun _ ->
            let rc, err, ev =
              compile ~name:"ok_family" ~evidence:true (accepted ())
            in
            assert_bool
              (Printf.sprintf "the family should compile, but exited %d:\n%s"
                 rc err)
              (rc = 0);
            List.iter
              (fun needle ->
                assert_bool
                  (Printf.sprintf "evidence does not contain %S:\n%s" needle ev)
                  (contains ~needle ev))
              [ "# liquid family evidence (L12.1)";
                "family: List element=Int64 index=Nat measure=length";
                "constructor: Nil index=0 [checked]";
                "constructor: Cons index=1+tail payload=head recursive=tail \
                 [checked]";
                "measure: length Cons => 1+length(tail) [checked]";
                "indexed: map binders=xs:n result=v0 returns=2 self-calls=1 \
                 indexed-calls=1 [checked: preserves]";
                "indexed: copy binders=xs:n result=v2 returns=1 self-calls=0 \
                 indexed-calls=1 [checked: preserves]" ]);
    expects_refusal "refuses a family whose element slot has the wrong width"
      (accepted ~family:"Int32 Nat" ())
      ~needles:
        [ "L12.1: `length` declares element type `Int32`";
          "wrong element width for this family" ];
    expects_refusal "refuses an annotation with the wrong index arity"
      (accepted ~map_ensures:"result : List[n, n]" ())
      ~needles:[ "L12.1: `map`'s `annotation`"; "`List` takes 1 argument(s)" ];
    expects_refusal "refuses a constructor binder at declaration level"
      (accepted ~map_ensures:"result : List[tail]" ())
      ~needles:
        [ "L12.1: `map`'s `annotation` names `tail`, a constructor binder";
          "only in scope inside its `case` branch" ];
    expects_refusal "refuses a branch equality used outside its `case`"
      (program ~family:"Int64 Nat" ~map_ensures:"result : List[n]"
         ~measure_step:step_good ~map_cons:cons_good
         {|    pragma Liquid_Indexed(Index => "xs n");
    pragma Liquid_Requires(Contract => "xs : List[n]");
    pragma Liquid_Ensures(Contract => "result : List[n]");
    function leak(xs: List): List is
        let ys: List := Nil();
        case xs of
            when Nil do
                return Nil();
            when Cons(head: Int64, tail: List) do
                return Cons(head => head, tail => tail);
        end case;
        return ys;
    end;
|})
      ~needles:
        [ "L12.1: `leak`'s return needs the index equality `n = 0`";
          "only justified inside the `Nil` branch of `leak`";
          "a branch equality does not survive its `case`" ];
    expects_refusal "refuses a return that does not preserve the index"
      (accepted ~map_cons:"return Cons(head => head, tail => xs);" ())
      ~needles:
        [ "L12.1: `map`'s return has index `(+ 1 (+ 1 v1))`";
          "the declared index is `(+ 1 v1)`" ];
    expects_refusal "refuses a measure that does not read the constructors"
      (accepted ~measure_step:"return 0 + 0;" ())
      ~needles:
        [ "L12.1: `length`'s `Cons` arm must return `1 + length(tail)`" ];
    expects_refusal "refuses a self-call on a shadowing binding at the source"
      (accepted
         ~map_cons:
           "let xs: List := Nil();\n                return Cons(head => head, \
            tail => map(xs));" ())
      ~needles:[ "push_var: var with the name xs already exists" ];
    "the pragmas erase: marked and unmarked programs have identical CPS bytes"
      >:: (fun _ ->
            let work = workdir () in
            (try Unix.mkdir work 0o755 with _ -> ());
            let marked = accepted () in
            let plain = unmarked marked in
            let rc_a, err_a, a = compile_to_cps ~work "family_marked" marked in
            let rc_b, err_b, b = compile_to_cps ~work "family_plain" plain in
            assert_bool
              (Printf.sprintf
                 "both runs must reach the same C limit; exits %d and %d, and \
                  the reasons differ:\n%s\n---\n%s"
                 rc_a rc_b err_a err_b)
              (rc_a <> 0 && rc_a = rc_b
               && contains ~needle:"field 'tail' has incomplete type" err_a
               && contains ~needle:"field 'tail' has incomplete type" err_b);
            assert_bool "the CPS capture is empty" (String.length a > 0);
            assert_bool
              (Printf.sprintf
                 "the pragmas reached codegen: %d vs %d CPS bytes"
                 (String.length a) (String.length b))
              (a = b));
  ]

let () = run_test_tt_main suite
