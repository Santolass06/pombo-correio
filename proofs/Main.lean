import FamilyMerge

set_option autoImplicit false


structure Line where
  side : String
  id : Nat
  sig : Nat
  body : Body

def parseLine (s : String) : Option Line :=
  match (String.ofList (s.toList.filter (fun c => c != '\n' && c != '\r'))).splitOn " " with
  | [side, id, sig, author, presence, order] =>
    some { side, id := id.toNat!, sig := sig.toNat!,
           body := { author := author.toNat!, presence := presence == "1", order := order.toNat! } }
  | _ => none

def main : IO Unit := do
  let stdin ← IO.getStdin
  let mut lines : Array Line := #[]
  repeat
    let s ← stdin.getLine
    if s.isEmpty then break
    if let some l := parseLine s then lines := lines.push l
  let all := lines.toList
  let body : Nat → Body := fun i => ((all.find? (·.id == i)).map (·.body)).getD default
  let side (name : String) : Entries := (all.filter (·.side == name)).map (fun l => (l.id, l.sig))
  let merged := merge body (side "a") (side "b")
  let ids := (all.map (·.id)).eraseDups.mergeSort (· ≤ ·)
  for i in ids do
    if let some g := view body merged i then IO.println s!"{i} {g}"
