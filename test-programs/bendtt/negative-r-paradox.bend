import Base

# L14.3 (negative-r-paradox): Curry's paradox for the negative recursive
# family. `app` calls `f` and also rebuilds its argument with `f`, so the field
# closure is consumed twice. `app(Fold{app}) : Empty` would reduce to itself
# forever; the affinity check refuses the second use instead. This is the
# guide's measured `R`/`Fold`/`app` example, and it is the refusal
# `scripts/live-erased-check`'s `negative-r-copied` models.

type R is Type:
  Fold{f: R -> Empty}

def app(r: R) -> Empty:
  match r:
    case Fold{f}:
      f(Fold{f})
