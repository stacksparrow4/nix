def main : List String → IO Unit
  | [projName] => do
    let _ ← IO.Process.run {
      cmd := "lake",
      args := #["new", projName, "lib"]
    }
    let projPath := (projName : System.FilePath)
    let entries ← System.FilePath.readDir projPath
    let some libFile := entries.find? (·.path.extension == some "lean")
      | throw (IO.userError "failed to find lean lib file")
    let [libName, _] := libFile.fileName.splitOn "."
      | throw (IO.userError "failed to get fileName of lib file")
    IO.FS.removeDirAll (projPath / ".github")
    IO.FS.removeFile (projPath / "README.md")
    IO.FS.removeDirAll (projPath / libName)
    IO.FS.removeFile (projPath / s!"{libName}.lean")
    IO.FS.writeFile (projPath / "lakefile.toml") s!"name = \"{projName}\"
version = \"0.1.0\"
defaultTargets = [\"Core\"]

[[lean_lib]]
name = \"Core\"

[[lean_lib]]
name = \"AI\"
"
    IO.FS.writeFile (projPath / "comparator.json") "{
  \"challenge_module\": \"Core.Challenge\",
  \"solution_module\": \"AI.Proofs\",
  \"theorem_names\": [\"establishLaws\"],
  \"definition_names\": [],
  \"permitted_axioms\": [\"propext\", \"Quot.sound\", \"Classical.choice\"]
}
"
    IO.FS.createDir (projPath / "Core")
    IO.FS.writeFile (projPath / "Core" / "Laws.lean") "structure Laws : Prop where
  tmp : 1 + 1 = 2
"
    IO.FS.writeFile (projPath / "Core" / "Challenge.lean") "import Core.Laws

theorem establishLaws : Laws := by sorry"
    IO.FS.createDir (projPath / "AI")
    IO.FS.writeFile (projPath / "AI" / "Proofs.lean") "import Core.Laws

theorem establishLaws : Laws := by sorry"
    IO.FS.writeFile (projPath / "rai-config.yaml") "max-mode: ro-cwd
default-goal:
  goal: |
    Make `lake comparator` succeed by filling in files in the ./AI directory only.
    Test runs will need to occur in a temporary directory as the current working directory (excluding ./AI) is read-only.
  limit: 80
  check: |
    tdir=$(mktemp -d)
    cp -r * $tdir
    cd $tdir
    lake build || true
    lake comparator
volumes:
- ./AI:/root/box/AI:rw
"
    IO.println s!"Created {projPath}"
  | _ => do
    IO.println "Usage: rai-prove-new myproject"
