import Base

# L14.1 (identity-at-own-type): the polymorphic identity applied at its own
# type. `A` is erased and passed explicitly at the call site (the guide's
# `replicate(A, ...)` shape); the proof is reflexivity because `id` computes.
def id(-A: Data, x: A) -> A:
  x

def main() -> {id(U32, 7) == 7 : U32}:
  {==}
