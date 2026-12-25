(* AdmittedModule.ml — extended.md EX7b. See the .mli for the contract. *)

type t = {
  am_name: string;
  am_pragmas: Common.pragma list;
}

let mint ~(name: string) ~(pragmas: Common.pragma list) : t =
  { am_name = name; am_pragmas = pragmas }

let name (t: t) : string = t.am_name

let pragmas (t: t) : Common.pragma list = t.am_pragmas
