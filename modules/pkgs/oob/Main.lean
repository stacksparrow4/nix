import Lean
import Std.Time

open Lean
open Std.Time

def rgb (r g b : UInt8) (text : String) : String :=
  s!"\x1b[38;2;{r};{g};{b}m{text}\x1b[0m"

def colourByHash [Hashable α] (hashable : α) (text : String) : String :=
  let h := mixHash (hash hashable) 0x9e3779b97f4a7c15
  let getColAtOffset (offset : UInt64) : UInt8 :=
    ((h >>> offset).toUInt8 &&& 0b111_1111) + 128
  rgb (getColAtOffset 0) (getColAtOffset 7) (getColAtOffset 14) text

instance : FromJson Timestamp where
  fromJson? j := do
    let s ← j.getStr?
    let s := match s.splitOn "." with
      | [base, _] => s!"{base}Z"
      | _ => s
    return (← DateTime.fromISO8601String s).toTimestamp

structure Interaction where
  protocol : String
  «remote-address» : String
  «raw-request» : String
  timestamp : Timestamp
  deriving FromJson

def Interaction.parse (s : String) : Except String Interaction := do
  let j ← Json.parse s
  fromJson? j

def Interaction.render (i : Interaction) : IO String := do
  let tzRules ← Database.defaultGetLocalZoneRules
  let renderedTimestamp := (DateTime.ofTimestamp i.timestamp tzRules).format "uuuu-MM-dd HH:mm:ss"
  let colouredTimestamp := colourByHash i.timestamp.toSecondsSinceUnixEpoch.val renderedTimestamp
  let header := s!"{i.protocol} (from {i.«remote-address»})"
  let content := match i.protocol with
    | "dns" => rgb 100 100 100 header
    | _ => s!"{header}\n{i.«raw-request».trimAsciiEnd}"
  return s!"{colouredTimestamp} {content}"

def main : IO UInt32 := do
  let (child, hookUrl) : (IO.Process.Child _) × String ← IO.FS.withTempFile fun _ fp => do
    let child ← IO.Process.spawn {
      cmd := "interactsh-client",
      args := #[
        "-json",
        "-payload-store", "-payload-store-file", fp.toString,
        "-poll-interval", "1"
      ],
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
    let interaction ← IO.ofExcept <| Interaction.parse line
    IO.println (← interaction.render)

  child.wait
