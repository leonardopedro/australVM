import Base

# L14.1 (branch-duplication-refused): the closure is applied twice on the same
# path, which is a second live use (`f` measured `Many`, declared `Lone`).
# Moving one of the two uses into the other arm is the permitted shape in
# `branch-duplication-allowed.bend`.
type Flag is Data:
  On{}
  Off{}

def duplicate_on_one_path(b: Flag, f: U32 -> U32, x: U32) -> U32:
  match b:
    case On{}:
      f(f(x))
    case Off{}:
      x
