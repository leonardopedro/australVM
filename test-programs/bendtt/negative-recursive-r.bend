import Base

# L14.1 (negative-recursive-r): a negative recursive family is legal. `R`
# carries a field of type `R -> Empty`, but the field is an affine closure:
# nothing here applies a value of `R` to itself, so the family does not build
# an `Empty`. Reaching `Empty` needs that self-application, which is the
# refused direction recorded by `self-application.bend`.

type R is Type:
  MkR{f: R -> Empty}

# LAW: a value of a negative recursive family is reflexively equal to itself.
law r_reflexive:
  for r: R
  {r == r : R}

def r_reflexive(r):
  {==}
