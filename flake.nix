{
  description = "vertfx: WDF ギタープロセッサー（Faust + Rust）";

  nixConfig = {
    extra-substituters = [
      "https://nixos-raspberrypi.cachix.org"
    ];
    extra-trusted-public-keys = [
      "nixos-raspberrypi.cachix.org-1:4iMO9LXa8BqhU+Rpg6LQKiGa2lsNh/j2oiYLNOQ5sPI="
    ];
  };

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    # カーネル・ファームウェアを nixos-raspberrypi.cachix.org から取得するため、nixpkgs は追従させない
    nixos-raspberrypi.url = "github:nvmd/nixos-raspberrypi/main";
  };

  outputs =
    {
      self,
      nixpkgs,
      nixos-raspberrypi,
    }:
    let
      systems = [
        "x86_64-linux"
        "aarch64-linux"
        "aarch64-darwin"
      ];
      forAllSystems = f: nixpkgs.lib.genAttrs systems (system: f nixpkgs.legacyPackages.${system});
    in
    {
      packages = forAllSystems (
        pkgs:
        let
          vertfx = pkgs.callPackage ./nix/package.nix { };
        in
        {
          inherit vertfx;
          default = vertfx;
        }
        // pkgs.lib.optionalAttrs (pkgs.stdenv.hostPlatform.system == "aarch64-linux") {
          sdImage = self.nixosConfigurations.vertfx-pi.config.system.build.sdImage;
        }
      );

      nixosConfigurations = {
        vertfx-pi = nixos-raspberrypi.lib.nixosSystem {
          specialArgs = {
            gitCommit = self.rev or self.dirtyRev or "unknown";
          };
          modules = with nixos-raspberrypi.nixosModules; [
            raspberry-pi-5.base
            raspberry-pi-5.wireless
            sd-image
            ./nix/raspi5.nix
          ];
        };
      };

      checks.x86_64-linux = {
        wifi = import ./nix/wifi-test.nix {
          pkgs = nixpkgs.legacyPackages.x86_64-linux;
          vertfx = self.packages.x86_64-linux.vertfx;
        };
        kiosk = import ./nix/kiosk-test.nix {
          pkgs = nixpkgs.legacyPackages.x86_64-linux;
          vertfx = self.packages.x86_64-linux.vertfx;
        };
        ota = import ./nix/ota-test.nix {
          pkgs = nixpkgs.legacyPackages.x86_64-linux;
          vertfx = self.packages.x86_64-linux.vertfx;
        };
      };

      devShells = forAllSystems (
        pkgs:
        let
          # 回路の伝達関数を導出するスクリプト (scripts/gen_networks.py) 用
          python = pkgs.python3.withPackages (p: [
            p.sympy
            p.numpy
            p.scipy
          ]);
        in
        {
          default = pkgs.mkShell {
            packages = [
              pkgs.cargo
              pkgs.rustc
              pkgs.clippy
              pkgs.rustfmt
              pkgs.faust
              # 回路モデルを SPICE と突き合わせる（crates/vertfx-dsp/tests/spice_*.rs）
              pkgs.ngspice
              pkgs.nodejs_22
              pkgs.pkg-config
              python
            ]
            # cpal は Linux で ALSA を使う
            # Storybook 撮影（Playwright）は Linux で nixpkgs の Chromium を使う
            # SD イメージ書き込みスクリプトのテストは Linux で e2fsprogs を使う
            ++ pkgs.lib.optionals pkgs.stdenv.hostPlatform.isLinux [
              pkgs.alsa-lib
              pkgs.chromium
              pkgs.e2fsprogs
            ];

            shellHook = pkgs.lib.optionalString pkgs.stdenv.hostPlatform.isLinux ''
              export PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH="''${PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH:-${pkgs.chromium}/bin/chromium}"
              export PLAYWRIGHT_SKIP_BROWSER_DOWNLOAD="''${PLAYWRIGHT_SKIP_BROWSER_DOWNLOAD:-1}"
            '';
          };

          # ケースの図面（hardware/enclosure）用。普段の開発と CI では使わないので分ける
          cad = pkgs.mkShell {
            packages = [
              pkgs.openscad-unstable
              pkgs.python3 # scripts/view_enclosure.py が使う
            ];
          };
        }
      );

      formatter = forAllSystems (pkgs: pkgs.nixfmt-rfc-style);
    };
}
