This is a NixOS repo using flakes and the dendritic pattern. Flake parts modules exist under `modules/`, which are imported automatically in `flake.nix`.

Recursive greps may time out due to the existence of rust projects with large target directories, so be sure to exclude those.

Do not build Nix derivations (unless explicitly asked). Instead, ask the user to build and test.

The user knows how to git add and build. You do not need to tell them.

You are allowed to rebuild _Cargo.nix using crate2nix, this is an exception to the no build rule.
