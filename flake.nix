{
  description = "ssparrow NixOS Flake";

  inputs = {
    flake-parts.url = "github:hercules-ci/flake-parts/63bf28d1422cb81de4e64a29cb4c7b92ca5d97fc";

    nixpkgs.url = "github:nixos/nixpkgs?ref=nixos-26.11";
    nixpkgs-unstable.url = "github:nixos/nixpkgs?ref=nixos-unstable";
    home-manager = {
      url = "github:nix-community/home-manager?ref=release-26.11";
      inputs.nixpkgs.follows = "nixpkgs";
    };
    nixos-apple-silicon.url = "github:nix-community/nixos-apple-silicon?ref=main";
    nixvirt = {
      url = "github:stacksparrow4/NixVirt?ref=master";
      inputs.nixpkgs.follows = "nixpkgs";
    };
    nix-flatpak.url = "github:gmodena/nix-flatpak/f1f045fc8b35ff59f88982c1752d3f3a42ca6a61";
    pi = {
      url = "github:earendil-works/pi/641a09f973c9d821df4571d0228372fe326bd954";
      inputs.nixpkgs.follows = "nixpkgs-unstable";
    };
    ncro = {
      url = "github:manic-systems/ncro/v2.5.0";
      inputs.nixpkgs.follows = "nixpkgs-unstable";
    };
    noctalia.url = "github:noctalia-dev/noctalia/cachix";
    sops-nix = {
      url = "github:Mic92/sops-nix/031cadb3ecf121a36c6808fd920bc7475e4215e7";
      inputs.nixpkgs.follows = "nixpkgs";
    };

    blink-cmp = {
      url = "github:saghen/blink.cmp";
      inputs.nixpkgs.follows = "nixpkgs";
    };

    nvim-http-client = {
      url = "github:stacksparrow4/nvim-http-client?ref=main";
      inputs.nixpkgs.follows = "nixpkgs";
    };
    pwnproxy = {
      url = "github:stacksparrow4/pwnproxy?ref=main";
      inputs.nixpkgs.url = "github:nixos/nixpkgs/a799d3e3886da994fa307f817a6bc705ae538eeb";
    };
    autorize = {
      url = "github:stacksparrow4/autorize?ref=main";
      inputs = {
        nixpkgs.follows = "nixpkgs";
        nvim-http-client.follows = "nvim-http-client";
      };
    };
  };

  outputs =
    inputs@{ nixpkgs, flake-parts, ... }:
    let
      inherit (nixpkgs.lib) hasPrefix lists;
      inherit (nixpkgs.lib.fileset) toList fileFilter;
      mkImport = path: toList (fileFilter (f: f.hasExt "nix" && !(hasPrefix "_" f.name)) path);
    in
    flake-parts.lib.mkFlake { inherit inputs; } {
      imports = lists.flatten [ (mkImport ./modules) ];
    };
}
