{
  perSystem = { pkgs, pkgsUnstable, self', ... }: {
    packages.programming = pkgs.buildEnv {
      name = "programming";
      pathsToLink = [ "/bin" ];
      paths = with pkgs; [
        self'.packages.python
        basedpyright
        ruff
        uv

        nixd
        nixfmt

        gcc
        gnumake
        clang-tools
        cmake
        cmake-language-server
        pkg-config
        nasm
        ninja

        postgresql
        mariadb

        dotnet-sdk
        roslyn-ls

        go
        gopls

        openjdk
        jdt-language-server

        kubectl
        kubernetes-helm

        lua
        lua-language-server

        cargo
        rustc
        clippy
        rust-analyzer
        rustfmt
        crate2nix

        nodejs_22
        typescript-language-server

        typst
        tinymist
        typstyle

        lemminx
        php
        ruby

        pkgsUnstable.lean4
        (coqPackages.coq.withPackages (p: [ p.stdlib ]))
      ];
    };
  };
}
