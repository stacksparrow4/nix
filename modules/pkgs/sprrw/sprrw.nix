{
  perSystem =
    { pkgs, ... }:
    {
      packages.sprrw = pkgs.buildLakePackage {
        pname = "sprrw";
        version = "0.1.0";
        src = ./.;
      };
    };
}
