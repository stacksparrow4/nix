def runCmd (args : IO.Process.SpawnArgs) : IO Unit := do
  let child ← IO.Process.spawn args
  let exitCode ← child.wait
  if exitCode != 0 then
    throw <| IO.userError s!"{args.cmd} failed with exit code {exitCode}"

def gitAdd (dir : System.FilePath) : IO Unit := do
  runCmd {
    cmd := "git",
    args := #["add", "-A"],
    cwd := dir
  }

def gitPull (dir : System.FilePath) : IO Unit := do
  runCmd {
    cmd := "git",
    args := #["restore", "--staged", "--worktree", "flake.lock"],
    cwd := dir
  }
  runCmd {
    cmd := "git",
    args := #["pull"],
    cwd := dir
  }

def flatpakUpdate : IO Unit := do
  runCmd {
    cmd := "flatpak",
    args := #["update"],
  }

def buildFlake (dir : System.FilePath) : IO Unit := do
  runCmd {
    cmd := "nixos-rebuild",
    args := #["switch", "--sudo", "--flake", dir.toString, "--option", "warn-dirty", "false", "--show-trace", "--print-build-logs"]
  }

def updateFlake (dir : System.FilePath) : IO Unit := do
  runCmd {
    cmd := "nix",
    args := #["flake", "update"],
    cwd := dir
  }

structure Nixos where
  main : System.FilePath
  aux : List System.FilePath

def nixosDir : System.FilePath := "/home/sprrw/nixos"
def nestedNixosDir : System.FilePath := "/home/sprrw/nixos/nix"

def Nixos.create : IO Nixos := do
  if ← (nixosDir / ".git").isDir then
    pure {
      main := nixosDir,
      aux := []
    }
  else
    let subDirs ← nixosDir.readDir
    let subPaths := subDirs.map (·.path)
    pure {
      main := nestedNixosDir,
      aux := (subPaths.erase nestedNixosDir).toList
    }

def Nixos.build (self : Nixos) : IO Unit := do
  for p in (self.main :: self.aux) do
    gitAdd p
  buildFlake self.main

def Nixos.update (self : Nixos) : IO Unit := do
  for p in (self.main :: self.aux) do
    gitPull p
  flatpakUpdate
  for p in (self.main :: self.aux) do
    updateFlake p
  self.build

def main (args : List String) : IO Unit := do
  try
    match args with
      | [] | ["build"] => do
        let nix ← Nixos.create
        nix.build
      | ["update"] => do
        let nix ← Nixos.create
        nix.update
      | _ => throw <| IO.userError "usage: sprrw <build|update>"
  catch e =>
    IO.eprintln e
