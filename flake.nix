{
  description = "tailctl — event-driven niri time tracker with an ActivityWatch terminal dashboard";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

  outputs =
    { self, nixpkgs }:
    let
      lib = nixpkgs.lib;
      systems = [
        "x86_64-linux"
        "aarch64-linux"
      ];
      forAllSystems = lib.genAttrs systems;
      version = (lib.importTOML ./Cargo.toml).package.version;
      testFonts = pkgs: pkgs.makeFontsConf { fontDirectories = [ pkgs.maple-mono.NF-CN-unhinted ]; };
    in
    {
      packages = forAllSystems (
        system:
        let
          pkgs = nixpkgs.legacyPackages.${system};
          tailctl = pkgs.rustPlatform.buildRustPackage {
            pname = "tailctl";
            inherit version;

            src = lib.cleanSource ./.;
            cargoLock.lockFile = ./Cargo.lock;

            nativeCheckInputs = [
              pkgs.fontconfig
              pkgs.python3
            ];
            FONTCONFIG_FILE = testFonts pkgs;

            meta = {
              description = "Event-driven niri time tracker and ActivityWatch terminal dashboard";
              homepage = "https://github.com/Vitus213/TaiL";
              license = lib.licenses.mit;
              platforms = systems;
              mainProgram = "tailctl";
            };
          };
        in
        {
          inherit tailctl;
          default = tailctl;
        }
      );

      overlays.default = final: _prev: { tailctl = self.packages.${final.system}.default; };

      # 采集器属于用户图形会话，因此只提供 Home Manager 模块；不提供 NixOS 模块。
      homeManagerModules.default = import ./nix/module.nix {
        inherit lib;
        flake = self;
      };

      devShells = forAllSystems (
        system:
        let
          pkgs = nixpkgs.legacyPackages.${system};
        in
        {
          default = pkgs.mkShell {
            FONTCONFIG_FILE = testFonts pkgs;
            packages = with pkgs; [
              fontconfig
              python3
              rust-analyzer
              rustfmt
              clippy
              pkg-config
              wayland
            ];
          };
        }
      );
    };
}
