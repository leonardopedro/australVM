import Base

# L14.1 (erased-only-stress): reusing an erased (`-`) binder costs no live use.
# `A` is used twice in `A -> A`, and `f` and `x` are each used twice in the
# proof term. The whole equality is ghost, so the repeated uses are admitted;
# the same shape with live binders would be a duplication refusal.

law erased_reuse:
  for -A: Type
  for -f: A -> A
  for -x: A
  {f(x) == f(x) : A}

def erased_reuse(A, f, x):
  {==}
