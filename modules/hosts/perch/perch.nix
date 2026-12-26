{
  self,
  inputs,
  moduleWithSystem,
  ...
}:

{
  flake.nixosConfigurations.perch = inputs.nixpkgs.lib.nixosSystem {
    modules = [
      (moduleWithSystem (
        { self', ... }:
        {
          pkgsUnstable,
          lib,
          ...
        }:
        {
          imports = [
            ./_hardware-configuration.nix
            inputs.nixos-apple-silicon.nixosModules.apple-silicon-support
          ]
          ++ (with self.modules.nixos; [
            base
            workstation
            locale
            nix-config
            users
            tailscale
            podman
          ]);

          home-manager.users.sprrw =
            { config, ... }:
            {
              imports = with self.modules.homeManager; [
                base
                general
                misc
                sandbox
                term
                linux
                nvim
                git
                gui
                rai
                ssh
                sops
                reversing
              ];

              # Dirty hack to disable wayland fractional scale on brave
              programs.brave.package = lib.mkForce (
                pkgsUnstable.brave.overrideAttrs (old: {
                  preFixup = (old.preFixup or "") + ''
                    merged=()
                    for arg in "''${gappsWrapperArgs[@]}"; do
                      case "$arg" in
                        --disable-features=*) merged+=("$arg,WaylandFractionalScaleV1") ;;
                        *) merged+=("$arg") ;;
                      esac
                    done
                    gappsWrapperArgs=("''${merged[@]}")
                  '';
                })
              );

              sprrw.term.zsh.prompt = "\n%B%F{#279645} %1~ %(!.#.$)%f%b ";
              programs.tmux.extraConfig = ''
                set -g status-style "bg=#18471b"
                set -g pane-active-border-style "fg=#547531"
              '';

              home = {
                file.".background-image".source = ./bg.jpg;
                file.".config/noctalia/perch.toml".source =
                  config.lib.file.mkOutOfStoreSymlink "${config.home.homeDirectory}/${config.sprrw.nixosRepoPath}/modules/hosts/perch/noctalia.toml";

                file.".config/sway/conf.d/perch".source =
                  config.lib.file.mkOutOfStoreSymlink "${config.home.homeDirectory}/${config.sprrw.nixosRepoPath}/modules/hosts/perch/sway.config";

                packages = with self'.packages; [
                  programming
                ];
              };
            };

          swapDevices = [
            {
              device = "/swapfile";
              size = 16 * 1024;
            }
          ];

          hardware.asahi = {
            enable = true;
            pkgs = lib.mkForce (
              import inputs.nixos-apple-silicon.inputs.nixpkgs {
                system = "aarch64-linux";
                overlays = [ inputs.nixos-apple-silicon.overlays.default ];
              }
            );
            peripheralFirmwareDirectory = null;
          };

          boot.loader.efi.canTouchEfiVariables = lib.mkForce false;

          boot.kernelParams = [ "hid_apple.swap_opt_cmd=1" ];

          networking.hostName = "perch";

          networking.networkmanager.wifi.backend = "iwd";

          services.upower.enable = true;

          nix.settings = {
            extra-substituters = [ "https://nix-community.cachix.org" ];
            extra-trusted-public-keys = [
              "nix-community.cachix.org-1:mB9FSh9qf2dCimDSUo8Zy7bkq5CX+/rkCWyvRCYg3Fs="
            ];
          };

          system.stateVersion = "26.11";
        }
      ))
    ];
  };
}
