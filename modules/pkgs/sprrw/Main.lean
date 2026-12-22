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

def buildFlake (dir : System.FilePath) (extraArgs : List String) : IO Unit := do
  runCmd {
    cmd := "nixos-rebuild",
    args := #["switch", "--sudo", "--flake", dir.toString, "--option", "warn-dirty", "false", "--show-trace", "--print-build-logs"] ++ extraArgs
  }

def updateFlake (dir : System.FilePath) : IO Unit := do
  runCmd {
    cmd := "nix",
    args := #["flake", "update"],
    cwd := dir
  }

inductive Nixos : Type where
  | simple
  | nested

def nixosDir : System.FilePath := "/home/sprrw/nixos"
def nestedNixDir : System.FilePath := "/home/sprrw/nixos/nix"
def nestedMainDir : System.FilePath := "/home/sprrw/nixos/main"

def Nixos.create : IO Nixos := do
  if ← (nixosDir / ".git").isDir then
    pure Nixos.simple
  else
    pure Nixos.nested

def Nixos.allRepos : Nixos -> List System.FilePath
  | simple => [nixosDir]
  | nested => [
      nestedNixDir,
      nestedMainDir
    ]

def Nixos.build (self : Nixos) : IO Unit := do
  for r in self.allRepos do
    gitAdd r
  match self with
  | simple => buildFlake nixosDir []
  | nested => buildFlake nestedMainDir ["--override-input", "nix", "git+file:///home/sprrw/nixos/nix"]

def Nixos.update (self : Nixos) : IO Unit := do
  let pullTasks ← self.allRepos.mapM fun r => IO.asTask (gitPull r)
  flatpakUpdate
  for t in pullTasks do
    _ ← IO.wait t
  for r in self.allRepos do
    updateFlake r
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
