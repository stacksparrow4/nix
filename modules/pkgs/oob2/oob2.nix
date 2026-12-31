{
  perSystem =
    {
      pkgsUnstable,
      self',
      ...
    }:
    let
      oob = pkgsUnstable.buildLakePackage {
        pname = "oob";
        version = "0.1.0";
        src = ./.;
      };
      wrapped = pkgsUnstable.writeShellApplication {
        name = "oob";
        runtimeInputs = [ self'.packages.interactsh-unboxed ];
        text = ''
          exec ${oob}/bin/oob "$@"
        '';
      };
    in
    {
      packages.oob2 = self'.wrappers.mkSandbox {
        name = "oob";
        network = true;
        prog = "${wrapped}/bin/oob";
      };
    };
}
