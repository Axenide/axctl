{
  description = "axctl IPC daemon and CLI";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
  };

  outputs = { self, nixpkgs }:
    let
      systems = [
        "x86_64-linux"
        "aarch64-linux"
      ];
      forAllSystems = nixpkgs.lib.genAttrs systems;
      version = "0.0.21";
    in
    {
      packages = forAllSystems (system:
        let
          pkgs = import nixpkgs { inherit system; };
        in
        {
          default = pkgs.rustPlatform.buildRustPackage {
            pname = "axctl";
            inherit version;

            src = self;
            cargoLock.lockFile = ./Cargo.lock;

            nativeBuildInputs = [ pkgs.pkg-config ];
            buildInputs = [ pkgs.wayland ];

            # main.rs embeds the release version via option_env! so
            # `axctl --version` matches the Go ldflag build.
            AXCTL_VERSION = version;

            doCheck = false;

            meta = {
              description = "axctl IPC daemon and CLI";
              mainProgram = "axctl";
            };
          };
        });

      apps = forAllSystems (system: {
        default = {
          type = "app";
          program = "${self.packages.${system}.default}/bin/axctl";
        };
      });

      devShells = forAllSystems (system:
        let
          pkgs = import nixpkgs { inherit system; };
        in
        {
          default = pkgs.mkShell {
            packages = [
              pkgs.rustc
              pkgs.cargo
              pkgs.pkg-config
              pkgs.wayland
              pkgs.go_latest
              pkgs.gopls
            ];
          };
        });
    };
}
