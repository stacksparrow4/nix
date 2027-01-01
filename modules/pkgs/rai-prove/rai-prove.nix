{
  perSystem =
    {
      pkgsUnstable,
      self',
      ...
    }:
    let
      rai-prove = pkgsUnstable.buildLakePackage {
        pname = "rai-prove";
        version = "0.1.0";
        src = ./.;
      };
    in
    {
      packages.rai-prove = pkgsUnstable.writeShellApplication {
        name = "rai-prove";
        runtimeInputs = [ self'.packages.rai ];
        text = ''
          exec ${rai-prove}/bin/rai-prove "$@"
        '';
      };
    };
}
