import Base

# L14.1 (live-escape): live code may not inspect an erased proof. `escape`
# matches the erased `p` to return a `U32`, i.e. it eliminates an erased term
# into a live result. The expected verdict is `SOME PROOFS FAIL`: no live
# branch may be decided by a proof the runtime does not carry.

def IsZero(n: Nat) -> Type:
  match n:
    case 0n:
      Unit
    case 1n+p:
      Empty

def escape(n: Nat, -p: IsZero(n)) -> U32:
  match n:
    case 0n:
      match p:
        case Unit{}:
          1
    case 1n+q:
      match p:
