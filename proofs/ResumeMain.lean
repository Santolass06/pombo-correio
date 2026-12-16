import Resume

set_option autoImplicit false

def main : IO Unit := do
  let stdin ← IO.getStdin
  repeat
    let s ← stdin.getLine
    if s.isEmpty then break
    match (String.ofList (s.toList.filter (fun c => c != '\n' && c != '\r'))).splitOn " " with
    | [len, c, k, b] =>
      let (len, c, k, b) := (len.toNat!, c.toNat!, k.toNat!, b.toNat!)
      IO.println s!"{Resume.total len c} {Resume.offset len c k} {Resume.whole len c b}"
    | _ => pure ()
