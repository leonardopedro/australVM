import Base

# L14.1 (branch-duplication-allowed): the two arms of a match are alternative
# paths, so an affine closure used once in each is one use per path, not two.
# The checker joins the arms' usage (`pmap_union ... quant_join` in bend2),
# so `Lone` on both sides stays `Lone`. The same closure used twice on one
# path is `branch-duplication-refused.bend`.
type Flag is Data:
  On{}
  Off{}

def pick(b: Flag, f: U32 -> U32, x: U32) -> U32:
  match b:
    case On{}:
      f(x)
    case Off{}:
      f(x)
