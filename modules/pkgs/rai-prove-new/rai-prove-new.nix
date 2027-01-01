{
  perSystem =
    {
      pkgsUnstable,
      self',
      ...
    }:
    let
      rai-prove-new = pkgsUnstable.buildLakePackage {
        pname = "rai-prove-new";
        version = "0.1.0";
        src = ./.;
      };
    in
    {
      packages.rai-prove-new = pkgsUnstable.writeShellApplication {
        name = "rai-prove-new";
        runtimeInputs = [ self'.packages.rai ];
        text = ''
          exec ${rai-prove-new}/bin/rai-prove-new "$@"
        '';
      };
    };
}
