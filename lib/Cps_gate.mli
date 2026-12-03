(*
   PLAN_lfi.md L2.1 — the CPS admission gate's contract.

   `Cps_gate.ml` is the true output of:

     why3 extract -D lib/why3_plugin/unfer_ocaml.drv \
       lib/why3_plugin/cps_gate.mlw -o lib/Cps_gate.ml

   Do not edit it by hand: `scripts/verify-invariants` re-extracts the
   `.mlw` and requires the result to be byte-identical, so a hand edit is a
   red gate rather than a quiet second implementation. The proof goals are
   `contains'vc`, `admitted'vc` and `gate'vc` in `cps_gate.mlw`; all three
   are `Valid` under alt-ergo.

   The functions decide admission over *symbol ids*. Names are classified
   once, in `Cps_audit`, and never here — this module's contract is the
   property name classification must not be able to violate:

     gate allowed forbidden symbols = 0
       <->  every symbol in `symbols` is in `allowed`
            and no symbol in `symbols` is in `forbidden`
*)

(** `contains x l` is the program-level membership test for `Mem.mem x l`. *)
val contains : int -> int list -> bool

(** `admitted allowed forbidden symbols` is 0 exactly when every symbol is
    allowed and none is forbidden. *)
val admitted : int list -> int list -> int list -> int

(** The compiler-pass entrypoint: 0 = admit, 1 = refuse. *)
val gate : int list -> int list -> int list -> int
