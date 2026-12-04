import Base

# L14.3 (negative-r-consumer): the negative recursive family `R` with a valid
# one-use consumer. The field `f: R -> Empty` is affine, and `feed` applies it
# exactly once, to a value that is itself used once. Nothing is rebuilt from
# `f`, so the family is legal here — the refused direction is
# `negative-r-paradox.bend`.

type R is Type:
  Fold{f: R -> Empty}

def feed(r: R, r2: R) -> Empty:
  match r:
    case Fold{f}:
      f(r2)
