(*
   Part of the Austral project, under the Apache License v2.0 with LLVM Exceptions.
   See LICENSE file for details.

   SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
*)

(* The one pure helper a package recipe may call inside a `constant`
   initializer: `Stdenv.stdenv(name, version, sources, deps, env)`
   (stdlib/pkg/Stdenv.aum), whose body is the `Derivation` record.

   This predicate is shared by the two passes that must agree about it:

   * `TypingPass.is_constant`, which otherwise rejects every call in a
     constant initializer — without this the exporter's fold is
     unreachable, because the module never type-checks;
   * `DerivAst.derivation_of_initializer`, which folds exactly this call
     and refuses every other one.

   Keeping one predicate means a second helper cannot be admitted by one
   pass and rejected by the other. *)

open Identifier

let is_pure (qid: qident): bool =
  (mod_name_string (source_module_name qid)) = "Stdenv"
  && (ident_string (original_name qid)) = "stdenv"
