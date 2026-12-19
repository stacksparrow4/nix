{ config, moduleWithSystem, ... }:

{
  flake.modules.homeManager.sec = {
    imports = with config.flake.modules.homeManager; [
      cracking
      forensics
      mobile
      pwn
      pwnproxy
      reversing
      scanning
      web
      windows

      (moduleWithSystem (
        { self', ... }:
        { ... }:
        {
          home.packages = [ self'.packages.jwt-tool ];
        }
      ))
    ];
  };
}
