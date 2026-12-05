(*
   Part of the Austral project, under the Apache License v2.0 with LLVM Exceptions.
   See LICENSE file for details.

   SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
 *)
(** Type checking of expressions. *)
open Stages.AstDB
open Stages.Tast
open Type
open Identifier
open Env
open RegionMap
open TypeParameters
open LexEnv
open TypeBindings

(** The type checking context. *)
type expr_ctx

val make_ctx : module_name -> env -> region_map -> typarams -> lexenv -> expr_ctx

(** Type check an expression. The second argument is the asserted type of the
    expression, this is used when type-checking `let` statements or `cast`
    expressions. *)
val augment_expr : expr_ctx -> ty option -> aexpr -> texpr

(** Type an assignment target. It differs from {!augment_expr} in one case: a
    raw pointer index (`a[k] := v` on an `Address[T]`, in an unsafe module) is
    a place with no reference to assign through, so it is typed as the write
    form of the index rather than as a value. *)
val augment_assign_lvalue : expr_ctx -> aexpr -> texpr

val cast_arguments : type_bindings -> value_parameter list -> texpr list -> texpr list
