{
  perSystem =
    {
      pkgs,
      lib,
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
          raiWrapper = pkgs.writeShellApplication {
            name = "rai";
            text = ''
              export SPRRW_RAI_AGENT=${agent}/bin/rai-agent
              export SPRRW_RAI_TOOLS=${tools}/bin/rai-tools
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
