import Lean

open Lean

-- instance : FromJson Std.Time.Timestamp where
--   fromJson? := fun j => ((do
--     let s ← j.getStr?.toOption
--     let [date, time] := s.splitOn "T" | none
--     let [year, month, day] := date.splitOn "-" | none
--     let [time, ""] := time.splitOn "Z" | none
--     let [hour, minute, second] := time.splitOn ":" | none
--     return {
--       year   := ← year.toNat?
--       month  := ← month.toNat?
--       day    := ← day.toNat?
--       hour   := ← hour.toNat?
--       minute := ← minute.toNat?
--       second := ← second.toNat?
--     }
--   ) : Option Std.Time.Timestamp).elim (.error "invalid timestamp") .ok

structure Interaction where
    protocol : String
    «remote-address» : String
    timestamp : String
    deriving FromJson, ToJson, Repr

def main : IO UInt32 := do
  let (child, hookUrl) : (IO.Process.Child _) × String ← IO.FS.withTempFile fun _ fp => do
    let child ← IO.Process.spawn {
      cmd := "interactsh-client",
      args := #["-json", "-ps", "-psf", fp.toString],
      stdout := .piped
      stderr := .null
    }

    let mut hookUrl := ""
    while hookUrl.isEmpty do
      IO.sleep 100
      hookUrl ← IO.FS.readFile fp
    return (child, hookUrl)

  IO.println hookUrl

  repeat 
    let line ← child.stdout.getLine
    if line.isEmpty then
      break
    let interactionJson ← IO.ofExcept <| Json.parse line
    let interaction : Interaction ← IO.ofExcept <| fromJson? interactionJson
    IO.println s!"{repr interaction}"

  let exitCode ← child.wait
  return exitCode
