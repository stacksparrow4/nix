{ inputs, self, ... }:

{
  flake.modules.nixos.nix-config =
    { pkgs, ... }:
    let
      nixpkgsConfig = import ../../nixpkgs-config.nix;
    in
    {
      imports = [ self.modules.nixos.ncro ];

      sprrw.ncro.extraCaches = {
        "https://noctalia.cachix.org" =
          "noctalia.cachix.org-1:pCOR47nnMEo5thcxNDtzWpOxNFQsBRglJzxWPp3dkU4=";
        "https://nix-community.cachix.org" =
          "nix-community.cachix.org-1:mB9FSh9qf2dCimDSUo8Zy7bkq5CX+/rkCWyvRCYg3Fs=";
      };

      nix.settings = {
        experimental-features = [
          "nix-command"
          "flakes"
        ];

        builders-use-substitutes = true;
      };

      nixpkgs.config = nixpkgsConfig;

      _module.args.pkgsUnstable = import inputs.nixpkgs-unstable {
        system = pkgs.stdenv.hostPlatform.system;
        config = nixpkgsConfig;
      };

      nix.registry.nixpkgs.flake = inputs.nixpkgs;
      nix.registry.home-manager.flake = inputs.home-manager;
      nix.channel.enable = false;

      nix.nixPath = [
        "nixpkgs=${inputs.nixpkgs}"
        "nixpkgs-unstable=${inputs.nixpkgs-unstable}"
      ];

      nix.extraOptions = ''
        !include /home/sprrw/.local/nix-access-tokens.conf
      '';

      programs.nix-ld.enable = true;
    };
}
