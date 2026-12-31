{
  description = "Shares the clipboard between an iPhone and a Linux desktop, over your own network";

  inputs.nixpkgs.url = "github:nixos/nixpkgs/nixos-unstable";

  outputs =
    { self, nixpkgs }:
    let
      inherit (nixpkgs) lib;
      eachSystem =
        make:
        lib.genAttrs [
          "x86_64-linux"
          "aarch64-linux"
        ] (system: make nixpkgs.legacyPackages.${system});
    in
    {
      nixosModules.default = import ./nix/module.nix { inherit self; };

      packages = eachSystem (pkgs: {
        default = pkgs.callPackage ./nix/package.nix { };
        # Needs nothing of the system, for the releases.
        static = pkgs.pkgsStatic.callPackage ./nix/package.nix {
          libheif = pkgs.pkgsStatic.callPackage ./nix/libheif-decoder.nix { };
        };
      });

      devShells = eachSystem (pkgs: {
        default = pkgs.mkShell {
          inputsFrom = [ self.packages.${pkgs.stdenv.hostPlatform.system}.default ];
          packages = with pkgs; [
            actionlint
            clippy
            nixfmt-tree
            rust-analyzer
            rustfmt
          ];
        };
      });

      formatter = eachSystem (pkgs: pkgs.nixfmt-tree);

      checks = eachSystem (
        pkgs:
        {
          # With the tests of the program.
          package = self.packages.${pkgs.stdenv.hostPlatform.system}.default;
          vendor = pkgs.callPackage ./nix/tests/vendor.nix { };
        }
        // lib.optionalAttrs (pkgs.stdenv.hostPlatform.system == "x86_64-linux") {
          clipboard = import ./nix/tests/clipboard.nix { inherit pkgs; };
          pairing = import ./nix/tests/pairing.nix {
            inherit pkgs;
            module = self.nixosModules.default;
          };
        }
      );
    };
}
