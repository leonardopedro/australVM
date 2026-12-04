import Base

# L14.1 (pack-closure): a pack may hold a live closure beside copyable
# first-order data. `unpack` returns both fields exactly once; the closure is
# applied once and the `U32` payload is read (a `+` position copies it).
# Unpacking and then applying the closure twice is `pack-closure-copy.bend`.
type Packed is Type:
  MkPacked{f: U32 -> U32, k: U32}

def run(p: Packed) -> U32:
  match p:
    case MkPacked{f, k}:
      f(k)

def main() -> U32:
  run(MkPacked{x => (x + 1 : U32), 41})
