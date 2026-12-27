{ inputs, self, ... }:

{
  flake.modules.nixos.base =
    {
      config,
      lib,
      pkgsUnstable,
      ...
    }:
    {
      imports = [
        inputs.home-manager.nixosModules.home-manager
        self.modules.nixos.sops
      ];

      home-manager = {
        useGlobalPkgs = true;
        useUserPackages = true;
        extraSpecialArgs = { inherit pkgsUnstable; };
      };

      # https://github.com/kachick/dotfiles/blob/16832e2dbf0c5debe3c14bd0e1fd4e46c667a2b0/nixos/hardware.nix#L19
      services.udev = {
        extraHwdb = lib.mkBefore ''
          evdev:input:b*v*p*
            KEYBOARD_KEY_3a=esc
            KEYBOARD_KEY_58=esc
            KEYBOARD_KEY_70039=esc
        '';
      };

      # Place home-files in a place that can easily be mounted by containers
      environment.etc."hm-package".source = config.home-manager.users.sprrw.home.activationPackage;

      boot.loader.timeout = 1;

      boot.tmp.cleanOnBoot = true;

      boot.kernel.sysctl."net.ipv4.ip_unprivileged_port_start" = 0;

      networking.networkmanager.enable = lib.mkDefault true;
      networking.nftables.enable = true;
    };
}
