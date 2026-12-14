{ moduleWithSystem, ... }:

{
  flake.modules.homeManager.rai = moduleWithSystem (
    { self', ... }:
    { config, lib, ... }:
    let
      cfg = config.sprrw.ai.rai;
    in
    {
      options.sprrw.ai.rai.models = lib.mkOption {
        type = lib.types.attrsOf lib.types.anything;
        default = {
          providers = { };
        };
      };

      config = {
        home.packages = [ self'.packages.rai ];

        home.file.".rai/config.json".text = builtins.toJSON {
          # defaultModel = "openrouter/deepseek/deepseek-v4.1-flash-1017";
          defaultModel = "openrouter/meta/muse-ember-1.1:free";
        };

        home.file.".rai/models.json".text = builtins.toJSON cfg.models;
      };
    }
  );
}
