{
  description = "vertfx: WDF ギタープロセッサー（Faust + Rust）";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
  };

  outputs =
    { self, nixpkgs }:
    let
      systems = [
        "x86_64-linux"
        "aarch64-linux"
        "aarch64-darwin"
      ];
      forAllSystems = f: nixpkgs.lib.genAttrs systems (system: f nixpkgs.legacyPackages.${system});
    in
    {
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
            packages =
              [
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
              ++ pkgs.lib.optionals pkgs.stdenv.isLinux [ pkgs.alsa-lib ];
          };
        }
      );

      formatter = forAllSystems (pkgs: pkgs.nixfmt-rfc-style);
    };
}
