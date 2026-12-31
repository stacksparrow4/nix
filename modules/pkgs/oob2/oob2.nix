{
  perSystem =
    {
      pkgsUnstable,
      lib,
      self',
      ...
    }:
    {
      packages.oob2 = self'.wrappers.mkSandbox {
        name = "oob";
        network = true;
        prog = "${
          pkgsUnstable.buildLakePackage {
            pname = "oob";
            version = "0.1.0";
            src = ./.;
            runtimeInputs = [ self'.packages.interactsh-unboxed ];
          }
        }/bin/oob";
      };
    };
}
