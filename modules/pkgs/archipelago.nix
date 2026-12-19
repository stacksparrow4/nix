{
  perSystem =
    {
      pkgs,
      pkgsUnstable,
      self',
      ...
    }:
    let
      minaTheHollowerApworld = pkgs.fetchurl {
        url = "https://github.com/Minapelago/world/releases/download/v1.1.3/mina_the_hollower.apworld";
        hash = "sha256-T61dsj7ydvszDTfkpl1LoutjD/RomX/dEMmYkokGago=";
      };
      archipelago = pkgsUnstable.archipelago.overrideAttrs (old: {
        postInstall = (old.postInstall or "") + ''
          chmod u+w $out/lib/opt/Archipelago/lib/worlds
          ln -s ${minaTheHollowerApworld} $out/lib/opt/Archipelago/lib/worlds/mina_the_hollower.apworld
        '';
      });
      archipelagoWayland =
        pkgs.runCommand "archipelago-wayland" { nativeBuildInputs = [ pkgs.makeWrapper ]; }
          ''
            mkdir -p $out/bin $out/lib
            ln -s ${archipelago}/bin/archipelago $out/bin/archipelago
            sdl2Name=$(basename ${archipelago}/lib/opt/Archipelago/lib/Kivy.libs/libSDL2-2-*.so.*)
            ln -s ${pkgs.SDL2}/lib/libSDL2-2.0.so.0 "$out/lib/$sdl2Name"
            wrapProgram $out/bin/archipelago \
              --prefix LD_LIBRARY_PATH : $out/lib
          '';
      sandbox = self'.wrappers.mkSandbox {
        name = "archipelago";
        wayland = true;
        gpu = true;
        network = true;
        sharedPaths = [
          {
            hostPath = "$HOME/.local/share/Archipelago";
            boxPath = "~/.local/share/Archipelago";
            ro = false;
            type = "dir";
          }
          {
            hostPath = "$HOME/.config/Archipelago";
            boxPath = "~/.config/Archipelago";
            ro = false;
            type = "dir";
          }
          {
            hostPath = "$HOME/.cache/Archipelago";
            boxPath = "~/.cache/Archipelago";
            ro = false;
            type = "dir";
          }
        ];
        prog = "${archipelagoWayland}/bin/archipelago";
      };
    in
    {
      packages.archipelago = pkgs.symlinkJoin {
        name = "archipelago";
        paths = [ sandbox ];
        postBuild = ''
          mkdir -p $out/share/applications $out/share/icons/hicolor/512x512/apps
          ln -s ${archipelago}/lib/opt/Archipelago/icon.png $out/share/icons/hicolor/512x512/apps/archipelago.png
          cat > $out/share/applications/archipelago.desktop <<DESKTOP
          [Desktop Entry]
          Type=Application
          Name=Archipelago
          Comment=Archipelago MultiWorld randomizer client
          Exec=${sandbox}/bin/archipelago
          Icon=archipelago
          Terminal=false
          Categories=Game;
          DESKTOP
        '';
      };
    };
}
