{ moduleWithSystem, ... }:

{
  flake.modules.homeManager.rai = moduleWithSystem (
    { self', ... }:
    { ... }:
    {
      home.packages = [ self'.packages.rai ];

      xdg.configFile."rai/config.json".text = builtins.toJSON {
        defaultModel = "openrouter/deepseek/deepseek-v4.1-flash-1017";
      };
    }
  );
}
