let rec contains (x: int) (l: (int) list) : bool =
  match l with
  | [] -> false
  | y :: r -> x = y || contains x r

let rec admitted (allowed: (int) list) (forbidden: (int) list)
                 (symbols: (int) list) : int =
  match symbols with
  | [] -> 0
  | x :: rest ->
    if contains x forbidden
    then 1
    else
      begin
        if contains x allowed then admitted allowed forbidden rest else 1 end

let gate (allowed: (int) list) (forbidden: (int) list) (symbols: (int) list) :
  int = admitted allowed forbidden symbols

