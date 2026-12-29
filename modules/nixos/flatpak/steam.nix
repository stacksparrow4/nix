{
  flake.modules.nixos.steam = {
    services.flatpak = {
      packages = [
        {
          appId = "org.freedesktop.Platform.VulkanLayer.gamescope//26.08";
          origin = "flathub";
        }
        {
          appId = "com.valvesoftware.Steam.CompatibilityTool.Proton-GE";
          origin = "flathub";
        }
        # Hat in Time: gamescope -w 2560 -h 1440 -f --force-grab-cursor --expose-wayland -- bash -c 'for a; do [[ $a == */proton ]] && o+=(env "DISPLAY=$DISPLAY"); o+=("$a"); done; exec "${o[@]}"' _ %command%
        # Celeste: gamescope -w 2560 -h 1440 -W 2560 -H 1440 -f --expose-wayland -- env SDL_VIDEODRIVER=wayland %command%
        {
          appId = "com.valvesoftware.Steam";
          origin = "flathub";
        }
        {
          appId = "io.github.everestapi.Olympus";
          origin = "flathub";
        }
      ];

      overrides = {
        "com.valvesoftware.Steam".Context = {
          filesystems = [
            "!xdg-config/MangoHud"
            "!xdg-music"
            "!xdg-pictures"
            "!xdg-run/app/com.discordapp.Discord"
            "!/run/media"
            "!/mnt"
            "!/media"
            "/nix/store:ro"
            "/run/opengl-driver:ro"
            "/run/opengl-driver-32:ro"
          ];
        };
        "io.github.everestapi.Olympus".Context = {
          filesystems = [
            "!home"
            "!/run/media"
          ];
        };
      };
    };
  };
}
