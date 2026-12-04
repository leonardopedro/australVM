import Base

# L14.1 (unpack-once): an affine closure is packed in a `Type` family. `unpack`
# returns the field exactly once, and the caller applies that closure exactly
# once; a second application is the copy that `self-application.bend` refuses.

type Pack is Type:
  MkPack{f: U32 -> U32}

def unpack(p: Pack) -> U32 -> U32:
  match p:
    case MkPack{f}:
      f

def main() -> U32:
  f = unpack(MkPack{x => (x + 1 : U32)})
  f(41)
