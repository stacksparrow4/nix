{ inputs, moduleWithSystem, ... }:

{
  flake.modules.nixos.ncro = moduleWithSystem (
    { self', system, ... }:
    {
      config,
      lib,
      pkgs,
      ...
    }:
    let
      listen = "127.0.0.1:5757";
      sandbox = self'.wrappers.mkSandbox {
        name = "ncro";
        prog = "${inputs.ncro.packages.${system}.default.outPath}/bin/ncro";
        network = true;
        sharedPaths = [
          {
            hostPath = "/var/lib/ncro";
            boxPath = "/var/lib/ncro";
            type = "dir";
          }
        ];
      };
      extraCaches = config.sprrw.ncro.extraCaches;
      settings = (pkgs.formats.toml { }).generate "ncro.toml" {
        server = { inherit listen; };
        cache.db_path = "/var/lib/ncro/routes.db";
        logging = {
          level = "warn";
          timestamps = false;
        };
        upstreams = [
          {
            url = "https://cache.nixos.org";
            public_key = "cache.nixos.org-1:6NCHdD59X431o0gWypbMrAURkbJ16ZPMQFGspcDShjY=";
            priority = 10;
          }
        ]
        ++ lib.mapAttrsToList (url: public_key: {
          inherit url public_key;
          priority = 20;
        }) extraCaches;
      };
    in
    {
      options.sprrw.ncro.extraCaches = lib.mkOption {
        type = lib.types.attrsOf lib.types.str;
        default = { };
      };

      config = {
        nix.settings = {
          substituters = lib.mkForce [ "http://${listen}" ];
          extra-trusted-public-keys = builtins.attrValues extraCaches;
        };

        systemd.services.ncro = {
          wantedBy = [ "multi-user.target" ];
          after = [ "network.target" ];
          serviceConfig = {
            ExecStart = "${sandbox}/bin/ncro --config ${settings}";
            DynamicUser = true;
            StateDirectory = "ncro";
            StateDirectoryMode = "0700";
            Restart = "on-failure";
            RestartSec = "5s";
            LimitNOFILE = 65536;
          };
        };
      };
    }
  );
}
