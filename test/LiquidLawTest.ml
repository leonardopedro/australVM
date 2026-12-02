(*
   Part of the Austral project, under the Apache License v2.0 with LLVM Exceptions.
   See LICENSE file for details.

   SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception

   L12.3 acceptance, driven through the real compiler at `--target-type=tc`.
   One inductive law is stated at source level and checked per constructor
   branch: the branch's own fact instantiates it, the structural self-call is
   the induction hypothesis, and a `Liquid_Rule` the declaration states is the
   extra rewrite the step case needs. The evidence records the derivation, and
   every refusal here is one the card names: a mutated recursive call, a
   modified implementation, a law the step case cannot close, a definitional
   law, a law about the wrong binder, and a rule that is stated but never used.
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
  match Sys.getenv_opt "AUSTRAL_LAW_WORKDIR" with
  | Some p -> p
  | None ->
     Filename.concat (Filename.dirname Sys.executable_name) "law-scratch"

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

(** Replace every occurrence; a refusal case differs from the accepted program
    in exactly the claim under test. *)
let replace ~(old : string) ~(new_ : string) (s : string) : string =
  let n = String.length old and h = String.length s in
  let b = Buffer.create h in
  let rec go i =
    if i >= h then ()
    else if i + n <= h && String.sub s i n = old then begin
      Buffer.add_string b new_;
      go (i + n)
    end
    else begin
      Buffer.add_char b s.[i];
      go (i + 1)
    end
  in
  go 0;
  Buffer.contents b

(* `app` is the two-argument dependent function L12.2 could declare but not
   recurse: L11e now reads the self-call at the inducted parameter's position,
   so the second argument is carried through unchanged. The result index
   (`n + m`) is L12.2's obligation; the law (`n + m = m + n`) is L12.3's, proved
   by induction on `n` with one stated rule for the step case. *)
let accepted =
  {|module body Law is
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

    pragma Liquid_Descent;
    pragma Liquid_Indexed(Index => "xs n, ys m");
    pragma Liquid_Requires(Contract => "xs : List[n]");
    pragma Liquid_Requires(Contract => "ys : List[m]");
    pragma Liquid_Ensures(Contract => "result : List[n + m]");
    pragma Liquid_Law(Index => "n + m = m + n");
    pragma Liquid_Rule(Index => "x + (1 + y) = 1 + (x + y)");
    function app(xs: List, ys: List): List is
        case xs of
            when Nil do
                return ys;
            when Cons(head: Int64, tail: List) do
                return Cons(head => head, tail => app(tail, ys));
        end case;
    end;

    function main(): ExitCode is
        let xs: List := Cons(head => 1, tail => Nil());
        return ExitSuccess();
    end;
end module body.
|}

(* The binary-tree half of the family model: `Node` has two recursive slots,
   so the index is `1 + (left + right)` and the step branch states one
   induction hypothesis per slot. `copy` recurses on both slots; the law
   `n + 1 = 1 + n` closes in the `Node` branch with the right slot's hypothesis
   and the cited index-shift rule. *)
let tree_accepted =
  {|module body TreeLaw is
    union Tree: Free is
        case Leaf;
        case Node is
            value: Int64;
            left: Tree;
            right: Tree;
    end;

    pragma Liquid_Descent;
    pragma Liquid_Family(Index => "Int64 Nat");
    function size(t: Tree): Int64 is
        case t of
            when Leaf do
                return 0;
            when Node(value: Int64, left: Tree, right: Tree) do
                let one: Int64 := 1;
                return one + (size(left) + size(right));
        end case;
    end;

    pragma Liquid_Descent;
    pragma Liquid_Indexed(Index => "t n");
    pragma Liquid_Requires(Contract => "t : Tree[n]");
    pragma Liquid_Ensures(Contract => "result : Tree[n]");
    pragma Liquid_Law(Index => "n + 1 = 1 + n");
    pragma Liquid_Rule(Index => "x + (1 + y) = 1 + (x + y)");
    function copy(t: Tree): Tree is
        case t of
            when Leaf do
                return Leaf();
            when Node(value: Int64, left: Tree, right: Tree) do
                return Node(value => value, left => copy(left), right => copy(right));
        end case;
    end;

    function main(): ExitCode is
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
      "CPS_JIT_ADVISORY=1 %s compile %s --entrypoint=Law:main \
       --use-cps-jit --emit-cps=%s --output=%s >%s 2>%s"
      (Filename.quote (compiler ())) (Filename.quote src) (Filename.quote cps)
      (Filename.quote c)
      (Filename.quote (Filename.concat work (name ^ ".out")))
      (Filename.quote err)
  in
  let rc = Sys.command cmd in
  (rc, (try read_file err with _ -> ""), read_file cps)

let suite =
  "LiquidLaw" >::: [
    "proves one inductive law per branch and records its derivation"
      >:: (fun _ ->
            let rc, err, ev = compile ~name:"ok_law" ~evidence:true accepted in
            assert_bool
              (Printf.sprintf "the program should compile, but exited %d:\n%s" rc
                 err)
              (rc = 0);
            List.iter
              (fun needle ->
                assert_bool
                  (Printf.sprintf "evidence does not contain %S:\n%s" needle ev)
                  (contains ~needle ev))
              [ "indexed: app binders=xs:n,ys:m result=(+ v0 v1) returns=2 \
                 self-calls=1 indexed-calls=1";
                "law: app (+ v0 v1) = (+ v1 v0) [induction on n over xs]";
                "law-branch: app case=Nil goal=v1 = v1 ih=none steps=0 \
                 verdict=convertible";
                "law-branch: app case=Cons goal=(+ 1 (+ v4 v1)) = (+ v1 (+ 1 \
                 v4)) ih=(+ v4 v1) = (+ v1 v4) steps=2 verdict=convertible";
                "law-step: app case=Cons lhs IH -> (+ 1 (+ v4 v1)) => (+ 1 (+ \
                 v1 v4))";
                "law-step: app case=Cons rhs rule:x + (1 + y) = 1 + (x + y) -> \
                 (+ v1 (+ 1 v4)) => (+ 1 (+ v1 v4))";
                "law-rule: app (+ v2 (+ 1 v3)) = (+ 1 (+ v2 v3)) [cited \
                 mm0/pairing/full2.mm0#logos_index_shift, 1 use]" ]);
    "checks a binary tree's law with one hypothesis per recursive slot"
      >:: (fun _ ->
            let rc, err, ev =
              compile ~name:"ok_tree" ~evidence:true tree_accepted
            in
            assert_bool
              (Printf.sprintf "the tree should compile, but exited %d:\n%s" rc
                 err)
              (rc = 0);
            List.iter
              (fun needle ->
                assert_bool
                  (Printf.sprintf "tree evidence does not contain %S:\n%s"
                     needle ev)
                  (contains ~needle ev))
              [ "family: Tree element=Int64 index=Nat measure=size";
                "constructor: Node index=1+(left+right) payload=value \
                 recursive=left,right [checked]";
                "measure: size Node => 1+(size(left) + size(right)) [checked]";
                "indexed: copy binders=t:n result=v0 returns=2 self-calls=2 \
                 indexed-calls=2 [checked: preserves]";
                "law: copy (+ v0 1) = (+ 1 v0) [induction on n over t]";
                "law-branch: copy case=Node goal=(+ 1 (+ v3 (+ v4 1))) = (+ 2 \
                 (+ v3 v4)) ih=IH:left:(+ v3 1) = (+ 1 v3),IH:right:(+ v4 1) \
                 = (+ 1 v4) steps=2 verdict=convertible";
                "law-branch: copy case=Leaf goal=1 = 1 ih=none steps=0 \
                 verdict=convertible";
                "law-step: copy case=Node lhs IH:right -> (+ 1 (+ v3 (+ v4 1))) \
                 => (+ 1 (+ v3 (+ 1 v4)))";
                "law-step: copy case=Node lhs rule:x + (1 + y) = 1 + (x + y) -> \
                 (+ 1 (+ v3 (+ 1 v4))) => (+ 2 (+ v3 v4))";
                "law-rule: copy (+ v1 (+ 1 v2)) = (+ 1 (+ v1 v2)) [cited \
                 mm0/pairing/full2.mm0#logos_index_shift, 1 use]" ]);
    expects_refusal "refuses a recursive call mutated off the inducted argument"
      (replace ~old:"app(tail, ys)" ~new_:"app(xs, ys)" accepted)
      ~needles:
        [ "L11e: `app` is not a direct structural descent: it calls itself on \
           the original argument" ];
    expects_refusal "refuses an implementation change that drops the step"
      (replace ~old:"return Cons(head => head, tail => app(tail, ys));"
         ~new_:"return ys;" accepted)
      ~needles:
        [ "L12.1: `app`'s return has index `v1`";
          "the family check has no prover" ];
    expects_refusal "refuses a law whose step case does not close"
      (replace ~old:"\"n + m = m + n\"" ~new_:"\"n + m = m + 1 + n\"" accepted)
      ~needles:
        [ "L12.3: `app`'s `Cons` branch does not prove the law";
          "no stated rule or induction hypothesis applies to the residual goal"
        ];
    expects_refusal "refuses a proof whose step case has no stated rule"
      (replace ~old:"    pragma Liquid_Rule(Index => \"x + (1 + y) = 1 + (x + y)\");\n"
         ~new_:"" accepted)
      ~needles:
        [ "L12.3: `app`'s `Cons` branch does not prove the law";
          "no stated rule or induction hypothesis applies to the residual goal"
        ];
    expects_refusal "refuses a definitional law"
      (replace ~old:"\"n + m = m + n\"" ~new_:"\"n + 0 = n\"" accepted)
      ~needles:
        [ "L12.3: `app`'s law `(+ v0 0) = v0` is already decided by the \
           definitional conversion";
          "a definitional equality is L12.2's `Liquid_Eq`" ];
    expects_refusal "refuses a law about an index the induction does not move"
      (replace ~old:"\"n + m = m + n\"" ~new_:"\"m + 1 = 1 + m\"" accepted)
      ~needles:
        [ "L12.3: `app`'s law `(+ v1 1) = (+ 1 v1)` does not mention `n`";
          "a law about another index is not this induction" ];
    expects_refusal "refuses a rule with no law to take part in"
      (replace ~old:"    pragma Liquid_Law(Index => \"n + m = m + n\");\n"
         ~new_:"" accepted)
      ~needles:
        [ "L12.3: `app` states a rewrite rule but no `Liquid_Law`";
          "a rule is stated for the derivation that uses it" ];
    expects_refusal "refuses a rule that is stated but never used"
      (replace
         ~old:"pragma Liquid_Rule(Index => \"x + (1 + y) = 1 + (x + y)\");"
         ~new_:
           "pragma Liquid_Rule(Index => \"x + (1 + y) = 1 + (x + y)\");\n    \
            pragma Liquid_Rule(Index => \"x + (1 + 1) = 1 + (x + 1)\");"
         accepted)
      ~needles:
        [ "L12.3: `app` states the rule `x + (1 + 1) = 1 + (x + 1)` but no \
           branch uses it";
          "a rule that changes no step is not stated before a use" ];
    "the pragmas erase: the same program with and without them has identical \
     CPS bytes"
      >:: (fun _ ->
            let work = workdir () in
            (try Unix.mkdir work 0o755 with _ -> ());
            let marked = accepted in
            let plain = unmarked marked in
            let rc_a, err_a, a = compile_to_cps ~work "law_marked" marked in
            let rc_b, err_b, b = compile_to_cps ~work "law_plain" plain in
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
