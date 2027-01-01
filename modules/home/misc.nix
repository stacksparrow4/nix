{ moduleWithSystem, ... }:

{
  flake.modules.homeManager.misc = moduleWithSystem (
    { self', ... }:
    { pkgs, ... }:
    {
      home.packages = [
        self'.packages.shtris
        self'.packages.zbarimg
        self'.packages.twitch-dl
        self'.packages.yt-dlp
        self'.packages.qpdf
        self'.packages.rai-prove-new
        pkgs.semgrep
        pkgs.gh
        pkgs.ffmpeg
      ];
    }
  );
}
