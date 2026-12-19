{ moduleWithSystem, ... }:

{
  flake.modules.homeManager.rai = moduleWithSystem (
    { self', ... }:
    { config, lib, ... }:
    let
      cfg = config.sprrw.ai.rai;
    in
    {
      options.sprrw.ai.rai = {
        config = lib.mkOption {
          type = lib.types.attrsOf lib.types.anything;
          default = {
            defaultModel = "openrouter/deepseek/deepseek-v4.1-flash-1214";
            defaultHideThinking = true;
          };
        };

        models = lib.mkOption {
          type = lib.types.attrsOf lib.types.anything;
          default = {
            providers = { };
          };
        };
      };

      config = {
        home.packages = [ self'.packages.rai ];

        home.file.".rai/config.json".text = builtins.toJSON cfg.config;
        home.file.".rai/models.json".text = builtins.toJSON cfg.models;
      };
    }
  );
}
