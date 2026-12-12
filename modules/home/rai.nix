{ moduleWithSystem, ... }:

{
  flake.modules.homeManager.rai = moduleWithSystem (
    { self', ... }:
    { ... }:
    {
      home.packages = [ self'.packages.rai ];

      home.file.".rai/config.json".text = builtins.toJSON {
        # defaultModel = "openrouter/deepseek/deepseek-v4.1-flash-1017";
        defaultModel = "openrouter/meta/muse-ember-1.1:free";
      };
    }
  );
}
