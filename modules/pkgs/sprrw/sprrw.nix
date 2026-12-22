{
  perSystem =
    { pkgsUnstable, ... }:
    {
      packages.sprrw = pkgsUnstable.buildLakePackage {
        pname = "sprrw";
        version = "0.1.0";
        src = ./.;
      };
    };
}
