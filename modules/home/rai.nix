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
            defaultModel = "openai-codex/gpt-6.3-astra";
            scopedModels = ["openai-codex/gpt-6.2-sol" "openai-codex/gpt-6.3-astra" "openrouter/deepseek/deepseek-v4.1-flash-1214"];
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
