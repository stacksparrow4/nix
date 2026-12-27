This is a NixOS repo using flakes and the dendritic pattern. Flake parts modules exist under `modules/`, which are imported automatically in `flake.nix`.

Recursive greps may time out due to the existence of rust projects with large target directories, so be sure to exclude those.

Do not build Nix derivations (unless explicitly asked) as Nix build does not usually work in the sandbox. Instead, ask the user to build and test. You are allowed to build other things (eg Rust)

The user knows how to git add and build the flake. You do not need to tell them.

Do not write documentation or tests unless explicitly asked.
