import Base

# L14.1 (dependent-case-transport): a motive over a datatype refines in each
# constructor branch, and an explicit equality transports a goal along it.
# `IsRed` computes to `Unit` at `Red{}` and to `Empty` at `Blue{}`, so the
# proof consumes each branch's refinement instead of restating it.

type Color is Data:
  Red{}
  Blue{}

def IsRed(c: Color) -> Type:
  match c:
    case Red{}:
      Unit
    case Blue{}:
      Empty

# LAW: a proof that `c` is red forces `c` to be `Red{}`.
law red_refines:
  for c: Color
  for p: IsRed(c)
  {c == Red{} : Color}

# PROOF: the `Red{}` branch is reflexivity. In the `Blue{}` branch the motive
# reduces to `Empty`, and a case with no cases consumes the impossible proof.
def red_refines(c, p):
  match c:
    case Red{}:
      match p:
        case Unit{}:
          {==}
    case Blue{}:
      match p:

def IsZero(n: Nat) -> Type:
  match n:
    case 0n:
      Unit
    case 1n+p:
      Empty

# LAW: an equality transports the motive from `0n` to `n`.
law transport_zero:
  for n: Nat
  for e: {0n == n : Nat}
  IsZero(n)

# PROOF: rewriting with `e` turns the goal into `IsZero(0n)`, which computes
# to `Unit`.
def transport_zero(n, e):
  %e : IsZero(_)
  Unit{}
