import Parts

set_option autoImplicit false

def main : IO Unit := do
  let stdin ← IO.getStdin
  repeat
    let s ← stdin.getLine
    if s.isEmpty then break
    match (String.ofList (s.toList.filter (fun c => c != '\n' && c != '\r'))).splitOn " " with
    | [t, len, largest, c, k] =>
      let (t, len, largest, c, k) := (t.toNat!, len.toNat!, largest.toNat!, c.toNat!, k.toNat!)
      let p := Parts.perPart len largest
      IO.println s!"{p} {Parts.count t p} {Parts.partOf t p c} {Parts.first t p k} {Parts.stop t p k}"
    | _ => pure ()
