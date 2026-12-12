(*
   Part of the Austral project, under the Apache License v2.0 with LLVM Exceptions.
   See LICENSE file for details.

   SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception

   Contract for the pinned Why3 extraction of `why3_plugin/npu_dma_gate.mlw`
   (GPU.md): the compiler plugin relies on `dma_verdict` deciding the SRAM
   bound. By the WhyML postcondition (proved by Why3, extraction
   semantics-preserving):

     dma_verdict offset bytes = 0  <->  offset + bytes <= max_npu_sram

   `lib/npu_dma_gate.ml` is the byte-for-byte output of

     why3 extract -D unfer_ocaml.drv npu_dma_gate.mlw -o npu_dma_gate.ml

   re-checked by `scripts/check-why3-extraction-pins`; edit the `.mlw`, not the
   extraction. The value computation never adds the two terms (it compares
   `bytes <= max_npu_sram - offset`), so a 2^62-byte transfer cannot wrap into a
   "safe" verdict; the A1 no-wrap band in the spec is what makes that
   subtraction faithful.
*)

(** The linear NPU buffer: `offset` is where the transfer starts. *)
type npu_buffer = { size: int; offset: int }

(** Physical safety of an async DMA load: true iff the transfer stays inside
    the NPU SRAM. *)
val dma_ok : npu_buffer -> int -> bool

(** The compiler-pass decision: 0 = allow (offset + bytes <= max_npu_sram),
    1 = reject. Why3-verified postcondition. *)
val dma_verdict : int -> int -> int
