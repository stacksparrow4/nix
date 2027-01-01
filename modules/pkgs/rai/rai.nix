{
  perSystem =
    {
      pkgs,
      pkgsUnstable,
      lib,
      inputs',
      self',
      ...
    }:
    {
      packages.rai =
        let
          wrapper = (pkgs.callPackage ./wrapper/_Cargo.nix { }).rootCrate.build;
          agentWorkspace = (pkgs.callPackage ./agent/_Cargo.nix { }).workspaceMembers;
          agent = agentWorkspace.rai-cli.build;
          tools = agentWorkspace.rai-tools.build;
          piUpstream = inputs'.pi.packages.pi.override {
            wl-clipboard = pkgs.emptyDirectory;
            xclip = pkgs.emptyDirectory;
          };
          piBridge = pkgs.runCommand "rai-pi-bridge" { } ''
            mkdir -p $out/lib $out/bin
            cp ${./pi-bridge.mjs} $out/lib/pi-bridge.mjs
            ln -s ${piUpstream}/lib/pi/node_modules $out/lib/node_modules
            cat > $out/bin/rai-pi-bridge <<EOF
            #!${pkgs.runtimeShell}
            exec ${pkgsUnstable.nodejs_22}/bin/node $out/lib/pi-bridge.mjs
            EOF
            chmod +x $out/bin/rai-pi-bridge
          '';
          raiWrapper = pkgs.writeShellApplication {
            name = "rai";
            text = ''
              export SPRRW_RAI_NVIM=${self'.packages.nvim}/bin/nvim
              export SPRRW_RAI_AGENT=${agent}/bin/rai-agent
              export SPRRW_RAI_TOOLS=${tools}/bin/rai-tools
              export SPRRW_RAI_PI_BRIDGE=${piBridge}/bin/rai-pi-bridge
              export SPRRW_RAI_BX=${self'.packages.bx}/bin/bx
              export PATH="${lib.makeBinPath [ self'.packages.box ]}:$PATH"

              exec ${wrapper}/bin/rai "$@"
            '';
          };
        in
        pkgs.runCommand "rai" { nativeBuildInputs = [ pkgs.installShellFiles ]; } ''
          mkdir -p $out/bin
          ln -s ${raiWrapper}/bin/rai $out/bin/rai
          installShellCompletion --cmd rai \
            --bash <(${wrapper}/bin/rai --completions bash) \
            --zsh <(${wrapper}/bin/rai --completions zsh) \
            --fish <(${wrapper}/bin/rai --completions fish)
        '';
    };
}
