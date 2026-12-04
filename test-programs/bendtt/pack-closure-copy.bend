import Base

# L14.1 (pack-closure-copy): a pack does not launder affinity. The closure
# comes out of `unpack` once, but applying it twice is still a copied live
# value (`consumed more than once`). The permitted shape is `pack-closure.bend`.
type Packed is Type:
  MkPacked{f: U32 -> U32, k: U32}

def apply_twice(p: Packed) -> U32:
  match p:
    case MkPacked{f, k}:
      f(f(k))
