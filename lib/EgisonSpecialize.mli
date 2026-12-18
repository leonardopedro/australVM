(*
   Part of the Austral project, under the Apache License v2.0 with LLVM Exceptions.
   See LICENSE file for details.

   SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
*)

(** E6: specialize the generated Egison rule modules' trivial field-accessor
    helpers at their call sites. Opt-in behind `--egison-specialize`; the
    default compiler path is unchanged. *)
val run : Env.env -> Stages.Tast.typed_module -> Stages.Tast.typed_module
