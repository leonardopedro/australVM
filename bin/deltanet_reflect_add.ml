(* Reflect one checked public function into the operand positions for U-SMK
   badd. Keep the lookup environment for primitive identity confined to the
   compiler's builtins, before preparing the caller's module. *)
open Identifier
open Stages.Tast

exception Outside = Deltanet_fold.Outside

let int64 = Type.Integer (Type.Signed, Type.Width64)

let word_operation builtins method_id =
  let open EnvTypes in
  let class_name = make_sident BuiltIn.pervasive_module_name (make_ident "ModularArithmetic") in
  match Env.get_instance_method builtins method_id, Env.get_decl_by_name builtins class_name with
  | Some (InsMethRec { instance_id; name; _ }), Some (TypeClass cls) ->
      (match Env.get_decl_by_id builtins instance_id with
       | Some (Instance inst) when Id.equal_decl_id inst.typeclass_id cls.id && inst.argument = int64 ->
           (match ident_string name with
            | ("modularAdd" | "modularSubtract") as op -> Some op
            | _ -> None)
       | _ -> None)
  | _ -> None

type addition = Parameter of int | Sum of addition * addition

let rec bounded_term = function
  | Parameter i -> Printf.sprintf "p%d" i
  | Sum (a, b) -> Printf.sprintf "(badd %s %s)" (bounded_term a) (bounded_term b)

let reflect builtins entry (TypedModule (_, decls)) =
  match decls with
  | [TFunction (_, Common.VisPublic, name, typarams, params, rt, TReturn (_, result), _, [])]
    when equal_identifier name (make_ident entry) && TypeParameters.typarams_size typarams = 0
         && rt = int64 && List.for_all (fun (Type.ValueParameter (_, ty)) -> ty = int64) params ->
      let positions = Deltanet_fold.parameter_positions params in
      let rec read e = match Deltanet_fold.uncast_word e with
        | TParamVar (p, ty) when ty = int64 ->
            (match List.assoc_opt p positions with
             | Some i -> Parameter i
             | None -> raise (Outside "unbound Int64 operand"))
        | TMethodCall (id, _, _, [a; b], ty, _)
          when ty = int64 && word_operation builtins id = Some "modularAdd" -> Sum (read a, read b)
        | _ -> raise (Outside "expected Int64 parameters and builtin modularAdd")
      in
      List.length params, read result
  | _ -> raise (Outside "expected one public Int64 function returning a single expression")

let () =
  match Array.to_list Sys.argv with
  | [_; ("operands" | "logos" | "fold" | "mm0" as mode); aui; aum; entry] ->
      (try
         let builtins = Compiler.cenv Compiler.empty_compiler in
         let source = Compiler.TwoFileModuleSource {
           int_filename = aui; int_code = In_channel.with_open_bin aui In_channel.input_all;
           body_filename = aum; body_code = In_channel.with_open_bin aum In_channel.input_all;
         } in
         let _, p = Compiler.prepare_module ~after_typing:Totality.check_module builtins source in
         if mode = "fold" then
           print_endline (Deltanet_fold.lower (word_operation builtins) entry p.prepared_typed)
         else match mode, reflect builtins entry p.prepared_typed with
           | "mm0", (arity, tree) -> Printf.printf "%d\t%s\n" arity (bounded_term tree)
           | "operands", (2, Sum (Parameter left, Parameter right)) -> Printf.printf "%d %d\n" left right
           | "logos", (2, Sum (Parameter left, Parameter right)) when left <> right -> Printf.printf
             "function evaluate(arg0: Int64, arg1: Int64): Int64 is\n    return modularAdd(arg%d, arg%d);\nend;\n"
             left right
           | _ -> raise (Outside "expected one addition of two parameters, with one use each for Logos")
       with
       | Outside message -> prerr_endline message; exit 3
       | Error.Austral_error error -> prerr_endline (Error.render_error_to_plain error); exit 1)
  | _ -> prerr_endline "usage: deltanet_reflect_add (operands|logos|fold|mm0) MODULE.aui MODULE.aum ENTRY"; exit 2
