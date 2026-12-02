(*
   Part of the Austral project, under the Apache License v2.0 with LLVM Exceptions.
   See LICENSE file for details.

   SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception

   L12.2 acceptance, driven through the real compiler at `--target-type=tc`.
   The dependent result index mentions its arguments and the call site
   substitutes them; `Liquid_Eq` is the explicit equality the shared conversion
   decides; `Liquid_Assume` is the labelled abbreviation for a non-definitional
   equality. Every refusal here is one the card names: an equality that needs
   symbolic arithmetic, the wrong orientation, no motive, a capture of a value
   binder, evidence from a closed branch, and a ghost read of a value.
*)

open OUnit2

let compiler () =
  match Sys.getenv_opt "AUSTRAL_BIN" with
  | Some p -> p
  | None ->
     Filename.concat
       (Filename.concat
          (Filename.dirname (Filename.dirname Sys.executable_name))
          "bin")
       "austral.exe"

let workdir () =
  match Sys.getenv_opt "AUSTRAL_DEPENDENT_WORKDIR" with
  | Some p -> p
  | None ->
     Filename.concat (Filename.dirname Sys.executable_name) "dependent-scratch"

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

(** Replace the first occurrence; the fixtures differ from the accepted
    program in exactly one place. *)
let replace ~(old : string) ~(new_ : string) (s : string) : string =
  let n = String.length old and h = String.length s in
  let rec at i =
    if i + n > h then s
    else if String.sub s i n = old then
      String.sub s 0 i ^ new_ ^ String.sub s (i + n) (h - i - n)
    else at (i + 1)
  in
  at 0

let replace_last ~(old : string) ~(new_ : string) (s : string) : string =
  let n = String.length old and h = String.length s in
  let rec at i last =
    if i + n > h then
      match last with
      | None -> s
      | Some i ->
         String.sub s 0 i ^ new_ ^ String.sub s (i + n) (h - i - n)
    else if String.sub s i n = old then at (i + 1) (Some i)
    else at (i + 1) last
  in
  at 0 None

(* The accepted program. `replace`/`replace_last` produce the refusal cases
   from it, so a refusal differs in exactly the claim under test. *)
let accepted =
  {|module body Dependent is
    union List: Free is
        case Nil;
        case Cons is
            head: Int64;
            tail: List;
    end;

    pragma Liquid_Descent;
    pragma Liquid_Family(Index => "Int64 Nat");
    function length(xs: List): Int64 is
        case xs of
            when Nil do
                return 0;
            when Cons(head: Int64, tail: List) do
                let one: Int64 := 1;
                return one + length(tail);
        end case;
    end;

    pragma Liquid_Indexed(Index => "xs n");
    pragma Liquid_Requires(Contract => "xs : List[n]");
    pragma Liquid_Ensures(Contract => "result : List[1 + n]");
    function prepend(head: Int64, xs: List): List is
        return Cons(head => head, tail => xs);
    end;

    pragma Liquid_Indexed(Index => "xs n");
    pragma Liquid_Requires(Contract => "xs : List[n]");
    pragma Liquid_Ensures(Contract => "result : List[1 + n]");
    function cons_zero(xs: List): List is
        return prepend(0, xs);
    end;

    pragma Liquid_Indexed(Index => "xs n, ys m");
    pragma Liquid_Requires(Contract => "xs : List[n]");
    pragma Liquid_Requires(Contract => "ys : List[m]");
    pragma Liquid_Ensures(Contract => "result : List[m]");
    function second(xs: List, ys: List): List is
        return ys;
    end;

    pragma Liquid_Indexed(Index => "xs n, ys m");
    pragma Liquid_Requires(Contract => "xs : List[n]");
    pragma Liquid_Requires(Contract => "ys : List[m]");
    pragma Liquid_Ensures(Contract => "result : List[m]");
    function pick(xs: List, ys: List): List is
        return second(xs, ys);
    end;

    pragma Liquid_Eq(Index => "n + 0 = n");
    pragma Liquid_Indexed(Index => "xs n");
    pragma Liquid_Requires(Contract => "xs : List[n]");
    pragma Liquid_Ensures(Contract => "result : List[n + 0]");
    function widen(xs: List): List is
        return xs;
    end;

    pragma Liquid_Assume(Index => "m = 1 + n");
    pragma Liquid_Indexed(Index => "xs n");
    pragma Liquid_Requires(Contract => "xs : List[n]");
    pragma Liquid_Ensures(Contract => "result : List[m]");
    function pad(xs: List): List is
        return Cons(head => 0, tail => xs);
    end;

    function main(): ExitCode is
        let xs: List := Cons(head => 1, tail => Nil());
        return ExitSuccess();
    end;
end module body.
|}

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

let unmarked (source : string) : string =
  String.split_on_char '\n' source
  |> List.filter (fun line ->
         match String.trim line with
         | "" -> false
         | l ->
            not
              (String.length l >= 6
               && (String.sub l 0 6 = "pragma"
                  || (String.length l >= 7 && String.sub l 0 7 = "pragma "))))
  |> String.concat "\n"

let compile_to_cps ~work name source =
  let src = Filename.concat work (name ^ ".aum") in
  let cps = Filename.concat work (name ^ ".cpsbin") in
  let c = Filename.concat work (name ^ ".c") in
  let err = Filename.concat work (name ^ ".err") in
  write_file src source;
  let cmd =
    Printf.sprintf
      "CPS_JIT_ADVISORY=1 %s compile %s --entrypoint=Dependent:main \
       --use-cps-jit --emit-cps=%s --output=%s >%s 2>%s"
      (Filename.quote (compiler ())) (Filename.quote src) (Filename.quote cps)
      (Filename.quote c)
      (Filename.quote (Filename.concat work (name ^ ".out")))
      (Filename.quote err)
  in
  let rc = Sys.command cmd in
  (rc, (try read_file err with _ -> ""), read_file cps)

let suite =
  "LiquidDependent" >::: [
    "checks a dependent result index, its call site and both equalities"
      >:: (fun _ ->
            let rc, err, ev = compile ~name:"ok_dependent" ~evidence:true accepted in
            assert_bool
              (Printf.sprintf "the program should compile, but exited %d:\n%s" rc
                 err)
              (rc = 0);
            List.iter
              (fun needle ->
                assert_bool
                  (Printf.sprintf "evidence does not contain %S:\n%s" needle ev)
                  (contains ~needle ev))
              [ "indexed: prepend binders=xs:n result=(+ 1 v0)";
                "indexed: cons_zero binders=xs:n result=(+ 1 v1) returns=1 \
                 self-calls=0 indexed-calls=1";
                "indexed: second binders=xs:n,ys:m result=v3";
                "indexed: widen binders=xs:n result=(+ v6 0)";
                "indexed: pad binders=xs:n result=(+ 1 v7)";
                "assume: pad m = (+ 1 v7) [trusted: unfolds in the result \
                 index]" ]);
    expects_refusal "refuses an equality that needs symbolic arithmetic"
      (replace ~old:"n + 0 = n" ~new_:"n + 1 = 1 + n" accepted)
      ~needles:
        [ "L12.2: `widen`'s equality `(+ v6 1) = (+ 1 v6)` is not definitional";
          "a symbolic arithmetic identity is a proof rule or a lemma" ];
    expects_refusal "refuses an equality assumption written the wrong way round"
      (replace ~old:"m = 1 + n" ~new_:"1 + n = m" accepted)
      ~needles:
        [ "L12.2: `Liquid_Assume(Index => \"<name> = <term>\")` abbreviates a \
           name";
          "an equality written the other way round has no orientation" ];
    expects_refusal "refuses an equality that nothing uses"
      (replace_last ~old:"result : List[m]" ~new_:"result : List[n]" accepted)
      ~needles:
        [ "L12.2: `pad` declares the equality `m = (+ 1 v7)` but its result \
           index does not mention `m`";
          "an explicit equality that changes nothing is refused" ];
    expects_refusal "refuses an equality with no motive"
      (replace
         ~old:
           {|    pragma Liquid_Assume(Index => "m = 1 + n");
    pragma Liquid_Indexed(Index => "xs n");
    pragma Liquid_Requires(Contract => "xs : List[n]");
    pragma Liquid_Ensures(Contract => "result : List[m]");
    function pad(xs: List): List is
        return Cons(head => 0, tail => xs);
    end;|}
         ~new_:
           {|    pragma Liquid_Assume(Index => "m = 1 + n");
    function plain(xs: List): List is
        return xs;
    end;|}
         accepted)
      ~needles:
        [ "L12.2: `plain` declares an index equality but no `Liquid_Indexed` \
           binder";
          "the equality has no motive to transport" ];
    expects_refusal "refuses an equality term that captures a value binder"
      (replace
         ~old:
           {|    pragma Liquid_Assume(Index => "m = 1 + n");
    pragma Liquid_Indexed(Index => "xs n");
    pragma Liquid_Requires(Contract => "xs : List[n]");
    pragma Liquid_Ensures(Contract => "result : List[m]");
    function pad(xs: List): List is
        return Cons(head => 0, tail => xs);
    end;|}
         ~new_:
           {|    pragma Liquid_Assume(Index => "m = 1 + head");
    pragma Liquid_Indexed(Index => "xs n");
    pragma Liquid_Requires(Contract => "xs : List[n]");
    pragma Liquid_Ensures(Contract => "result : List[m]");
    function pad(head: Int64, xs: List): List is
        return Cons(head => 0, tail => xs);
    end;|}
         accepted)
      ~needles:
        [ "L12.1: `pad`'s `equality of `m`` names `head`, a value parameter";
          "an index term cannot capture a runtime value" ];
    expects_refusal "refuses evidence from a closed branch"
      (replace
         ~old:
           {|    pragma Liquid_Eq(Index => "n + 0 = n");
    pragma Liquid_Indexed(Index => "xs n");
    pragma Liquid_Requires(Contract => "xs : List[n]");
    pragma Liquid_Ensures(Contract => "result : List[n + 0]");
    function widen(xs: List): List is
        return xs;
    end;|}
         ~new_:
           {|    pragma Liquid_Eq(Index => "n = tail");
    pragma Liquid_Indexed(Index => "xs n");
    pragma Liquid_Requires(Contract => "xs : List[n]");
    pragma Liquid_Ensures(Contract => "result : List[n]");
    function widen(xs: List): List is
        case xs of
            when Nil do
                return xs;
            when Cons(head: Int64, tail: List) do
                return xs;
        end case;
    end;|}
         accepted)
      ~needles:
        [ "L12.1: `widen`'s `equality` names `tail`, a constructor binder";
          "only in scope inside its `case` branch" ];
    expects_refusal "refuses reading a value as a ghost index"
      (replace ~old:"result : List[1 + n]\")" ~new_:"result : List[head]\")"
         accepted)
      ~needles:
        [ "L12.1: `prepend`'s `annotation` names `head`, a value parameter";
          "a ghost measurement of a value that may have moved is not read here" ];
    "the pragmas erase: the same program with and without them has identical CPS bytes"
      >:: (fun _ ->
            let work = workdir () in
            (try Unix.mkdir work 0o755 with _ -> ());
            let marked = accepted in
            let plain = unmarked marked in
            let rc_a, err_a, a = compile_to_cps ~work "dependent_marked" marked in
            let rc_b, err_b, b = compile_to_cps ~work "dependent_plain" plain in
            assert_bool
              (Printf.sprintf
                 "both runs must reach the same C limit; exits %d and %d:\n%s\n---\n%s"
                 rc_a rc_b err_a err_b)
              (rc_a <> 0 && rc_a = rc_b
               && contains ~needle:"field 'tail' has incomplete type" err_a
               && contains ~needle:"field 'tail' has incomplete type" err_b);
            assert_bool "the CPS capture is empty" (String.length a > 0);
            assert_bool
              (Printf.sprintf "the pragmas reached codegen: %d vs %d CPS bytes"
                 (String.length a) (String.length b))
              (a = b));
  ]

let () = run_test_tt_main suite
