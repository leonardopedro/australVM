import Base

# L14.1 (self-application-copies): a closure is `Type`, i.e. affine, so a
# binder used twice is refused. There is no proof here on purpose — the file
# is a live-use check, and the expected BendTT verdict is `SOME PROOFS FAIL`.
def apply_twice(f: U32 -> U32, x: U32) -> U32:
  f(f(x))
