{
  flake.modules.nixos.podman =
    { pkgs, ... }:
    {
      environment.systemPackages = with pkgs; [
        podman-compose
      ];

      virtualisation = {
        containers = {
          containersConf.settings = {
            engine.compose_warning_logs = false;
            engine.detach_keys = "";
          };
          registries.settings.unqualified-search-registries = [ "docker.io" ];
        };
        podman = {
          enable = true;
          dockerCompat = true;
          defaultNetwork.settings.dns_enabled = true;
        };
      };
    };
}
