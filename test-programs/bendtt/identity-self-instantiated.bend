import Base

# L14.3 (identity-self-instantiated): the polymorphic identity instantiated at
# its own quantified type. `@-A: Type -> @_: A -> A` is the type of `id`
# itself, and that type is what the erased `A` is bound to at the call site.
# This is the shape `scripts/live-erased-check`'s
# `impredicative-id-self-instantiated` models; the guide measures this very
# definition as the first step that needs no universe level.

def id(-A: Type, x: A) -> A:
  x

law idid:
  @-A: Type -> @_: A -> A

def idid():
  id(@-A: Type -> @_: A -> A, id)
