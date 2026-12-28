(* CounterSnapshot.ml — extended.md EX8a.
   
   The compiler's fresh-ID and temporary-name counters are mutable globals.
   A prelude snapshot restores the checked environment without re-running the
   frontend, so it must restore the counters to the values the uncached run
   would have left behind. Otherwise a later module could reuse an ID or a
   generated name from the cached prelude. *)

type t = {
  id_counters : Id.snapshot;
  ident_counter : Identifier.snapshot;
  desugar_borrows : DesugarBorrows.snapshot;
  group_region : AbstractionPass.snapshot;
  region : Region.snapshot;
  codegen : CodeGen.snapshot;
  cps_xfer : Compiler_cps.snapshot;
}

let snapshot () : t =
  {
    id_counters = Id.snapshot ();
    ident_counter = Identifier.snapshot ();
    desugar_borrows = DesugarBorrows.snapshot ();
    group_region = AbstractionPass.snapshot ();
    region = Region.snapshot ();
    codegen = CodeGen.snapshot ();
    cps_xfer = Compiler_cps.snapshot ();
  }

let restore (s : t) : unit =
  Id.restore s.id_counters;
  Identifier.restore s.ident_counter;
  DesugarBorrows.restore s.desugar_borrows;
  AbstractionPass.restore s.group_region;
  Region.restore s.region;
  CodeGen.restore s.codegen;
  Compiler_cps.restore s.cps_xfer
