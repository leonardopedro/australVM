(*
   Part of the Austral project, under the Apache License v2.0 with LLVM Exceptions.
   See LICENSE file for details.

   SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception

   Interface of the Why3-extracted authorization gate (S36). The
   implementation `authorize_gate.ml` is the byte-for-byte pinned output of

     why3 extract -D unfer_ocaml.drv authorize_gate.mlw -o authorize_gate.ml

   re-derived and compared by `scripts/check-why3-extraction-pins` (the stock
   `ocaml64` driver would produce Zarith `Z.t`, which is not this interface).
   The extraction is a semantics-preserving translation of the WhyML program
   produced by the unfer probability kernel (`uk_whyml_emit`), so by Why3's
   extraction soundness both functions satisfy the postcondition proved in the
   `.mlw`:

     authorize grants required = true  <->  required ⊆ grants
     gate_verdict grants required = 0  <->  required ⊆ grants

   This interface is the contract the compiler plugin relies on; the `.ml` is
   a pin, so edit the `.mlw` and regenerate, never the extraction.
*)

val authorize : int list -> int list -> bool
val gate_verdict : int list -> int list -> int
