def run (args : IO.Process.SpawnArgs) : IO Unit := do
  let child ← IO.Process.spawn args
  let exitCode ← child.wait
  if exitCode != 0 then
    throw <| IO.userError s!"{args.cmd} failed with exit code {exitCode}"

def build : IO Unit := do
  run {
    cmd := "git",
    args := #["add", "-A"],
    cwd := "/home/sprrw/nixos"
  }
  run {
    cmd := "nixos-rebuild",
    args := #["switch", "--sudo", "--flake", "/home/sprrw/nixos", "--option", "warn-dirty", "false", "--show-trace", "--print-build-logs"]
  }

def update : IO Unit := do
  run {
    cmd := "git",
    args := #["restore", "--staged", "--worktree", "flake.lock"],
    cwd := "/home/sprrw/nixos"
  }
  run {
    cmd := "git",
    args := #["pull"],
    cwd := "/home/sprrw/nixos"
  }
  run {
    cmd := "nix",
    args := #["flake", "update"],
    cwd := "/home/sprrw/nixos"
  }
  run {
    cmd := "git",
    args := #["add", "-A"],
    cwd := "/home/sprrw/nixos"
  }
  run {
    cmd := "nixos-rebuild",
    args := #["switch", "--sudo", "--flake", "/home/sprrw/nixos", "--option", "warn-dirty", "false", "--show-trace", "--print-build-logs"]
  }

def main : List String -> IO Unit
  | [] => build
  | ["build"] => build
  | ["update"] => update
  | _ => throw (IO.userError "usage: sprrw <build|update>")
