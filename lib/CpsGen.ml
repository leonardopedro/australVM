(* CpsGen.ml
   Convert Austral Monomorphic AST to Binary CPS IR
   
   IR Format (as understood by cranelift/src/cps.rs):
   [magic: u32 = 0x43505331][functions: u32]
   For each function:
     [name_len][name][params][return_type][body_len][body...]
   
   Instructions:
   0x01: IntLit(value: i64)
   0x02: Var(name: string)
   0x03: Let(name, value, body)
   0x04: App(func, args...)
   0x05: Add(a, b)
   0x06: Sub(a, b)
   0x07: Return(value)
   0x0B: Div(a, b)
*)

open Stages.Mtast
open MonoType
open Identifier

(*************************************************************************
 * Binary Writer
 *************************************************************************)

type writer = {
  buf: Buffer.t;
}

let create_writer () : writer = {
  buf = Buffer.create 1024;
}

let write_u8 w b =
  Buffer.add_char w.buf (Char.chr (b land 0xFF))

(* Every opcode goes through `Cps_codec` so the encoder and the JIT decoder
   share one table; `test/CpsCodecTest.ml` checks the round trip. *)
let write_op w op = write_u8 w (Cps_codec.to_byte op)

let write_u32 w n =
  let open Int32 in
  let b0 = to_int (logand n 0xFFl) in
  let b1 = to_int (logand (shift_right n 8) 0xFFl) in
  let b2 = to_int (logand (shift_right n 16) 0xFFl) in
  let b3 = to_int (logand (shift_right n 24) 0xFFl) in
  Buffer.add_char w.buf (Char.chr b0);
  Buffer.add_char w.buf (Char.chr b1);
  Buffer.add_char w.buf (Char.chr b2);
  Buffer.add_char w.buf (Char.chr b3)

let write_i64 w n =
  let open Int64 in
  for i = 0 to 7 do
    let byte = to_int (logand (shift_right n (i * 8)) 0xFFL) in
    Buffer.add_char w.buf (Char.chr byte)
  done

let write_string w s =
  let len = String.length s in
  write_u32 w (Int32.of_int len);
  Buffer.add_string w.buf s

let write_bytes w b =
  Buffer.add_bytes w.buf b

let to_bytes w = Buffer.to_bytes w.buf

let magic_number = 0x43505331l

(*************************************************************************
 * CPS IR Type Definitions
 *************************************************************************)

type cps_type =
  | Unit
  | I64
  | I32
  | Bool
  | String
  | F64

type cps_expr =
  | IntLit of int64
  | BoolLit of bool
  | FloatLit of float
  (* A Float32 value in the one-word model: its f32 bits, zero-extended. The
     scalar ABI's `F32` decode refuses a word with anything above bit 31, so a
     narrowed literal cannot be confused with an f64 one. *)
  | FloatLit32 of float
  | StringLit of string
  | Var of string
  | App of string * cps_expr list
  | Deref of cps_expr
  | CmpLt of cps_expr * cps_expr
  | CmpGt of cps_expr * cps_expr
  | CmpLte of cps_expr * cps_expr
  | CmpGte of cps_expr * cps_expr
  | CmpEq of cps_expr * cps_expr
  | CmpNeq of cps_expr * cps_expr
  | And of cps_expr * cps_expr
  | Or of cps_expr * cps_expr
  | Add of cps_expr * cps_expr
  | Sub of cps_expr * cps_expr
  | Mul of cps_expr * cps_expr
  | Div of cps_expr * cps_expr
  | Not of cps_expr

and cps_stmt =
  | Skip
  | Let of string * cps_expr * cps_stmt
  | Assign of string * cps_expr
  | Store of cps_expr * cps_expr
  | If of cps_expr * cps_stmt * cps_stmt
  | While of cps_expr * cps_stmt
  | Match of cps_expr * (int64 * cps_stmt) list * cps_stmt
  | Block of cps_stmt * cps_stmt
  | Discard of cps_expr
  | Return of cps_expr

type function_def = {
  name: string;
  params: string list;
  return_type: cps_type;
  body: cps_stmt;
}

(*************************************************************************
 * CPS IR Pretty Printing
 *************************************************************************)

let rec string_of_expr = function
  | IntLit n -> Int64.to_string n
  | BoolLit b -> string_of_bool b
  | FloatLit f -> string_of_float f
  | FloatLit32 f -> string_of_float f ^ "f32"
  | StringLit s -> "\"" ^ s ^ "\""
  | Var name -> name
  | App (f, args) -> f ^ "(" ^ String.concat ", " (List.map string_of_expr args) ^ ")"
  | Deref e -> "*(" ^ string_of_expr e ^ ")"
  | CmpLt (a, b) -> "(" ^ string_of_expr a ^ " < " ^ string_of_expr b ^ ")"
  | CmpGt (a, b) -> "(" ^ string_of_expr a ^ " > " ^ string_of_expr b ^ ")"
  | CmpLte (a, b) -> "(" ^ string_of_expr a ^ " <= " ^ string_of_expr b ^ ")"
  | CmpGte (a, b) -> "(" ^ string_of_expr a ^ " >= " ^ string_of_expr b ^ ")"
  | CmpEq (a, b) -> "(" ^ string_of_expr a ^ " == " ^ string_of_expr b ^ ")"
  | CmpNeq (a, b) -> "(" ^ string_of_expr a ^ " != " ^ string_of_expr b ^ ")"
  | And (a, b) -> "(" ^ string_of_expr a ^ " && " ^ string_of_expr b ^ ")"
  | Or (a, b) -> "(" ^ string_of_expr a ^ " || " ^ string_of_expr b ^ ")"
  | Add (a, b) -> "(" ^ string_of_expr a ^ " + " ^ string_of_expr b ^ ")"
  | Sub (a, b) -> "(" ^ string_of_expr a ^ " - " ^ string_of_expr b ^ ")"
  | Mul (a, b) -> "(" ^ string_of_expr a ^ " * " ^ string_of_expr b ^ ")"
  | Div (a, b) -> "(" ^ string_of_expr a ^ " / " ^ string_of_expr b ^ ")"
  | Not e -> "!" ^ string_of_expr e

and string_of_stmt = function
  | Skip -> "skip"
  | Let (n, v, body) -> "let " ^ n ^ " = " ^ string_of_expr v ^ "; " ^ string_of_stmt body
  | Assign (n, v) -> n ^ " = " ^ string_of_expr v
  | Store (ptr, v) -> "*(" ^ string_of_expr ptr ^ ") = " ^ string_of_expr v
  | If (c, t, f) -> "if " ^ string_of_expr c ^ " { " ^ string_of_stmt t ^ " } else { " ^ string_of_stmt f ^ " }"
  | While (c, b) -> "while " ^ string_of_expr c ^ " { " ^ string_of_stmt b ^ " }"
  | Match (c, _, _) -> "match " ^ string_of_expr c ^ " { ... }"
  | Block (a, b) -> string_of_stmt a ^ "; " ^ string_of_stmt b
  | Discard e -> "discard " ^ string_of_expr e
  | Return e -> "return " ^ string_of_expr e

(*************************************************************************
 * CPS IR → Binary Serialization (typed CPS IR → binary)
 *************************************************************************)

let rec serialize_cps_expr w expr =
  match expr with
  | IntLit n ->
      write_op w Cps_codec.Int_lit;
      write_i64 w n
  | BoolLit b ->
      write_op w Cps_codec.Int_lit;
      write_i64 w (if b then 1L else 0L)
  | FloatLit f ->
      (* The CPS binary has one 64-bit literal opcode and no float type, so a
         float has to go through `Int64`. It used to go through
         `Int64.of_float (Float.round f)`, which quietly turned `2.5` into `3`:
         any reader that handed the word to a float — the scalar adapter's
         `F64` decode, for one — read `f64::from_bits 3`, a denormal, instead of
         `2.5`. Every value in this format is one word, and the word a float
         needs is its IEEE-754 bits; that is what `FloatLit` writes now. Every
         `f64` has bits (NaN and infinity included), so the out-of-range compile
         error that rounding required is gone with it. *)
      write_op w Cps_codec.Int_lit;
      write_i64 w (Int64.bits_of_float f)
  | FloatLit32 f ->
      (* Same literal opcode, width carried in the *value*: `Int32.bits_of_float`
         keeps 0.0 and -0.0 apart (0x0000_0000 / 0x8000_0000) exactly as the f64
         form does, and `of_int32` would sign-extend bit 31 into the upper half,
         so the word is masked to 32 bits. *)
      write_op w Cps_codec.Int_lit;
      write_i64 w (Int64.logand 0xFFFF_FFFFL (Int64.of_int32 (Int32.bits_of_float f)))
  | StringLit s ->
      (* 0x21 = string/byte constant. The JIT embeds the bytes in memory and
         yields a Span pointer (heap {data, size}); see cps.rs. *)
      write_op w Cps_codec.String_lit;
      let bytes = Bytes.of_string s in
      write_u32 w (Int32.of_int (Bytes.length bytes));
      write_bytes w bytes
  | Var name ->
      write_op w Cps_codec.Var;
      write_string w name
  | App (fname, args) ->
      write_op w Cps_codec.App;
      write_string w fname;
      write_u32 w (Int32.of_int (List.length args));
      List.iter (serialize_cps_expr w) args
  | Deref e ->
      write_op w Cps_codec.Deref;
      serialize_cps_expr w e
  | CmpLt (a, b) ->
      write_op w Cps_codec.Cmp_lt;
      serialize_cps_expr w a;
      serialize_cps_expr w b
  | CmpGt (a, b) ->
      write_op w Cps_codec.Cmp_gt;
      serialize_cps_expr w a;
      serialize_cps_expr w b
  | CmpLte (a, b) ->
      write_op w Cps_codec.Cmp_lte;
      serialize_cps_expr w a;
      serialize_cps_expr w b
  | CmpGte (a, b) ->
      write_op w Cps_codec.Cmp_gte;
      serialize_cps_expr w a;
      serialize_cps_expr w b
  | CmpEq (a, b) ->
      write_op w Cps_codec.Cmp_eq;
      serialize_cps_expr w a;
      serialize_cps_expr w b
  | CmpNeq (a, b) ->
      write_op w Cps_codec.Cmp_neq;
      serialize_cps_expr w a;
      serialize_cps_expr w b
  | And (a, b) ->
      write_op w Cps_codec.And;
      serialize_cps_expr w a;
      serialize_cps_expr w b
  | Or (a, b) ->
      write_op w Cps_codec.Or;
      serialize_cps_expr w a;
      serialize_cps_expr w b
  | Add (a, b) ->
      write_op w Cps_codec.Add;
      serialize_cps_expr w a;
      serialize_cps_expr w b
  | Sub (a, b) ->
      write_op w Cps_codec.Sub;
      serialize_cps_expr w a;
      serialize_cps_expr w b
  | Mul (a, b) ->
      write_op w Cps_codec.Mul;
      serialize_cps_expr w a;
      serialize_cps_expr w b
  | Div (a, b) ->
      write_op w Cps_codec.Div;
      serialize_cps_expr w a;
      serialize_cps_expr w b
  | Not e ->
      write_op w Cps_codec.Not;
      serialize_cps_expr w e

and serialize_cps_stmt w = function
  | Skip -> ()
  | Let (name, value, body) ->
      write_op w Cps_codec.Let;
      write_string w name;
      serialize_cps_expr w value;
      serialize_cps_stmt w body
  | Assign (name, value) ->
      write_op w Cps_codec.Let;
      write_string w name;
      serialize_cps_expr w value
  | Store (ptr, value) ->
      write_op w Cps_codec.Store;
      serialize_cps_expr w ptr;
      serialize_cps_expr w value
  | If (cond, then_branch, else_branch) ->
      write_op w Cps_codec.If;
      serialize_cps_expr w cond;
      let then_w = { buf = Buffer.create 64 } in
      serialize_cps_stmt then_w then_branch;
      let then_data = Buffer.to_bytes then_w.buf in
      write_u32 w (Int32.of_int (Bytes.length then_data));
      write_bytes w then_data;
      let else_w = { buf = Buffer.create 64 } in
      serialize_cps_stmt else_w else_branch;
      let else_data = Buffer.to_bytes else_w.buf in
      write_u32 w (Int32.of_int (Bytes.length else_data));
      write_bytes w else_data
  | While (cond, body) ->
      write_op w Cps_codec.While;
      serialize_cps_expr w cond;
      let body_w = { buf = Buffer.create 64 } in
      serialize_cps_stmt body_w body;
      let body_data = Buffer.to_bytes body_w.buf in
      write_u32 w (Int32.of_int (Bytes.length body_data));
      write_bytes w body_data
  | Match (cond, cases, default) ->
      write_op w Cps_codec.Match;
      serialize_cps_expr w cond;
      write_u32 w (Int32.of_int (List.length cases));
      List.iter (fun (val_, body) ->
        write_i64 w val_;
        let body_w = { buf = Buffer.create 64 } in
        serialize_cps_stmt body_w body;
        let body_data = Buffer.to_bytes body_w.buf in
        write_u32 w (Int32.of_int (Bytes.length body_data));
        write_bytes w body_data
      ) cases;
      let def_w = { buf = Buffer.create 64 } in
      serialize_cps_stmt def_w default;
      let def_data = Buffer.to_bytes def_w.buf in
      write_u32 w (Int32.of_int (Bytes.length def_data));
      write_bytes w def_data
  | Block (a, b) ->
      serialize_cps_stmt w a;
      serialize_cps_stmt w b
  | Discard e ->
      serialize_cps_expr w e
  | Return e ->
      write_op w Cps_codec.Return;
      serialize_cps_expr w e

let serialize_function_def w func =
  write_string w func.name;
  write_u32 w (Int32.of_int (List.length func.params));
  List.iter (fun pname ->
    write_string w pname
  ) func.params;
  write_u8 w (match func.return_type with
    | I64 -> 0x01
    | I32 -> 0x03
    | Bool -> 0x02
    | Unit -> 0x00
    | String -> 0x04
    | F64 -> 0x05);
  let body_w = create_writer () in
  serialize_cps_stmt body_w func.body;
  let body_data = Buffer.to_bytes body_w.buf in
  let len = Bytes.length body_data in
  write_u32 w (Int32.of_int len);
  write_bytes w body_data

(* Serialize a function list to the CPS binary format.
   If [module_name] is [Some n], emits the v2 header
   (magic 0x43505332, then the module name string) so the JIT can use the
   module as the authorization principal. With [None], emits the legacy v1
   header (magic 0x43505331) with no module header. *)
let serialize_functions ?(module_name: string option) (funcs: function_def list): string =
  let w = create_writer () in
  (match module_name with
   | Some n ->
       write_u32 w 0x43505332l;
       write_string w n
   | None ->
       write_u32 w 0x43505331l);
  write_u32 w (Int32.of_int (List.length funcs));
  List.iter (serialize_function_def w) funcs;
  Bytes.to_string (Buffer.to_bytes w.buf)

(*************************************************************************
 * Direct MAST → Binary Compilation (legacy path)
 *************************************************************************)

let rec compile_expr w ctx expr =
  match expr with
  | MIntConstant s ->
      write_op w Cps_codec.Int_lit;
      (* The same decoder `Compiler_cps` uses: an unsigned 64-bit literal is a
         word, and a failure must not become the constant 0. *)
      write_i64 w (Util.int_literal_word s)

  | MBoolConstant b ->
      write_op w Cps_codec.Int_lit;
      write_i64 w (if b then 1L else 0L)

  | MLocalVar (id, _) ->
      write_op w Cps_codec.Var;
      write_string w (ident_string id)

  | MParamVar (id, _) ->
      write_op w Cps_codec.Var;
      write_string w (ident_string id)

  | MTemporary (id, _) ->
      write_op w Cps_codec.Var;
      write_string w (ident_string id)

  | MConstVar (qname, _) ->
      write_op w Cps_codec.Var;
      write_string w (qident_debug_name qname)

  | MComparison (op, lhs, rhs) ->
      compile_binop w op lhs rhs

  | MIfExpression (cond, tbranch, fbranch) ->
      write_op w Cps_codec.If;
      compile_expr w ctx cond;
      compile_expr w ctx tbranch;
      compile_expr w ctx fbranch

  | MDeref expr ->
      write_op w Cps_codec.While;
      compile_expr w ctx expr

  | MSizeOf _ | MSlotAccessor _ | MPointerSlotAccessor _ 
  | MArrayIndex _ | MSpanIndex _ | MEmbed _ | MRecordConstructor _
  | MUnionConstructor _ | MGenericFunVar _ | MConcreteFunVar _
  | MTypecast _ | MConjunction _ | MDisjunction _ | MNegation _ ->
      write_op w Cps_codec.Int_lit;
      write_i64 w 0L

  | MConcreteFuncall (_, qname, args, _) ->
      compile_funcall w (qident_debug_name qname) args

  | MGenericFuncall (mono_id, args, _) ->
      let name = Printf.sprintf "func_%d" (Obj.magic mono_id) in
      compile_funcall w name args

  | MConcreteMethodCall _ | MGenericMethodCall _ | MFptrCall _
  | MNilConstant | MFloatConstant _ | MStringConstant _
  | MCast (_, _) ->
      write_op w Cps_codec.Int_lit;
      write_i64 w 0L

and compile_binop w op lhs rhs =
  (* Through the table, like every other opcode site: a comparison code that
     exists here and not in `Cps_codec` is a byte the decoder would read as
     some other instruction. *)
  let opcode = match op with
    | Equal -> Cps_codec.Cmp_eq
    | NotEqual -> Cps_codec.Cmp_neq
    | LessThan -> Cps_codec.Cmp_lt
    | LessThanOrEqual -> Cps_codec.Cmp_lte
    | GreaterThan -> Cps_codec.Cmp_gt
    | GreaterThanOrEqual -> Cps_codec.Cmp_gte
  in
  write_op w opcode;
  compile_expr w () lhs;
  compile_expr w () rhs

and compile_funcall w func_name args =
  write_op w Cps_codec.App;
  write_string w func_name;
  write_u32 w (Int32.of_int (List.length args));
  List.iter (compile_expr w ()) args

let rec compile_stmt w ctx stmt =
  match stmt with
  | MSkip -> ()

  | MLet (id, _, body) ->
      write_op w Cps_codec.Let;
      write_string w (ident_string id);
      write_op w Cps_codec.Int_lit;
      write_i64 w 0L;
      compile_stmt w ctx body

  | MAssign (_, value) ->
      compile_expr w ctx value

  | MAssignVar (_, value) ->
      compile_expr w ctx value

  | MInitialAssign (_, expr) ->
      compile_expr w ctx expr

  | MIf (cond, then_stmt, else_stmt) ->
      compile_expr w ctx cond;
      write_op w Cps_codec.If;
      compile_stmt w ctx then_stmt;
      compile_stmt w ctx else_stmt

  | MCase (expr, whens, _) ->
      compile_expr w ctx expr;
      (match whens with
       | MTypedWhen (_, _, body) :: _ -> compile_stmt w ctx body
       | [] -> ())

  | MWhile (cond, body) ->
      compile_expr w ctx cond;
      write_op w Cps_codec.If;
      compile_stmt w ctx body

  | MFor (_, start, end_, body) ->
      compile_expr w ctx start;
      compile_expr w ctx end_;
      compile_stmt w ctx body

  | MBorrow { body; _ } ->
      compile_stmt w ctx body

  | MBlock (s1, s2) ->
      compile_stmt w ctx s1;
      compile_stmt w ctx s2

  | MDiscarding expr ->
      compile_expr w ctx expr

  | MReturn expr ->
      write_op w Cps_codec.Return;
      compile_expr w ctx expr

  | MLetTmp (id, _, expr) ->
      write_op w Cps_codec.Let;
      write_string w (ident_string id);
      compile_expr w ctx expr;
      write_op w Cps_codec.Var;
      write_string w (ident_string id)

  | MAssignTmp (id, expr) ->
      write_op w Cps_codec.Let;
      write_string w (ident_string id);
      compile_expr w ctx expr;
      write_op w Cps_codec.Var;
      write_string w (ident_string id)

  | MDestructure (_, expr, body) ->
      compile_expr w ctx expr;
      compile_stmt w ctx body

let compile_function w mfunc =
  match mfunc with
  | MFunction (_, name, params, ret_ty, body) ->
      write_string w (ident_string name);
      write_u32 w (Int32.of_int (List.length params));
      write_u8 w (match ret_ty with
        | MonoInteger _ -> 0x01
        | MonoBoolean -> 0x02
        | MonoUnit -> 0x00
        | _ -> 0x01);
      let temp_w = create_writer () in
      compile_stmt temp_w () body;
      let body_bytes = to_bytes temp_w in
      write_u32 w (Int32.of_int (Bytes.length body_bytes));
      Buffer.add_bytes w.buf body_bytes

  | MFunctionMonomorph (_, params, ret_ty, body) ->
      write_string w "monomorph";
      write_u32 w (Int32.of_int (List.length params));
      write_u8 w (match ret_ty with
        | MonoInteger _ -> 0x01
        | MonoBoolean -> 0x02
        | MonoUnit -> 0x00
        | _ -> 0x01);
      let temp_w = create_writer () in
      compile_stmt temp_w () body;
      let body_bytes = to_bytes temp_w in
      write_u32 w (Int32.of_int (Bytes.length body_bytes));
      Buffer.add_bytes w.buf body_bytes

  | _ -> ()

let compile_module _module_name decls =
  let funcs = List.filter (function
    | MFunction _ | MFunctionMonomorph _ -> true
    | _ -> false
  ) decls in
  
  if funcs = [] then None
  else
    let w = create_writer () in
    write_u32 w magic_number;
    write_u32 w (Int32.of_int (List.length funcs));
    List.iter (compile_function w) funcs;
    Some (to_bytes w)

let compile_function_expr name params body =
  let w = create_writer () in
  write_u32 w magic_number;
  write_u32 w 1l;
  write_string w name;
  write_u32 w (Int32.of_int (List.length params));
  write_op w Cps_codec.Int_lit;
  let temp_w = create_writer () in
  compile_stmt temp_w () body;
  let body_bytes = to_bytes temp_w in
  write_u32 w (Int32.of_int (Bytes.length body_bytes));
  Buffer.add_bytes w.buf body_bytes;
  Some (to_bytes w)
