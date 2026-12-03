{
  flake-parts,
  ...
}@inputs:
flake-parts.lib.mkFlake { inherit inputs; } {
  systems = [
    "x86_64-linux"
    "aarch64-linux"
    "aarch64-darwin"
  ];
  imports = [
    inputs.treefmt-nix.flakeModule
  ];

  perSystem =
    { pkgs, ... }:
    let
      craneLib = inputs.crane.mkLib pkgs;
      tomet = pkgs.callPackage ./pkgs/tomet.nix { inherit craneLib; };
    in
    {
      packages = {
        default = tomet;
        inherit tomet;

        # What CI builds and sends to Cachix (.github/workflows/nix-ci.yml).
        ci = pkgs.linkFarm "ci" [
          {
            name = "tomet";
            path = tomet;
          }
        ];
      };

      devShells.default = pkgs.callPackage ./dev.nix {
        inherit
          inputs
          craneLib
          tomet
          ;
        fenix = inputs.fenix.packages.${pkgs.stdenv.hostPlatform.system};
        # The other tools; tomet itself is the one built from this checkout.
        tools =
          let
            system = pkgs.stdenv.hostPlatform.system;
          in
          pkgs.symlinkJoin {
            name = "tomet-toolchain";
            paths = [
              inputs.sisho.packages.${system}.sisho
              inputs.tomet-convert.packages.${system}.tomet-convert
              inputs.twrit.packages.${system}.twrit
              inputs.tomet-shelf.packages.${system}.tomet-shelf
              # `sisho check` runs `catasto check` beside `tomet` and `twrit`.
              inputs.catasto.packages.${system}.catasto
            ];
          };
      };

      treefmt = import ./formatter.nix {
        inherit tomet;
      };
    };
}
