{
  lib,
  stdenv,
  buildNpmPackage,
  rustPlatform,
  faust,
  pkg-config,
  which,
  alsa-lib,
}:

let
  fs = lib.fileset;

  # web/ は ../resources/gear/*/schematic.tsx と face.css を参照するため両方含める
  webSrc = fs.toSource {
    root = ../.;
    fileset = fs.unions [
      ../web/index.html
      ../web/nuage-i18n.config.mjs
      ../web/package.json
      ../web/package-lock.json
      ../web/tsconfig.json
      ../web/vite.config.ts
      ../web/src
      ../web/public
      ../web/icons
      ../resources/gear
    ];
  };

  vertfx-web = buildNpmPackage {
    pname = "vertfx-web";
    version = "0.1.0";
    src = webSrc;
    sourceRoot = "${webSrc.name}/web";
    npmDepsHash = "sha256-1JQ8BAWcdbiXdcRUrmFQ7xvMUIBkcr0/cFdYDEybA+w=";
    npmBuildScript = "build";

    installPhase = ''
      runHook preInstall
      cp -r dist $out
      runHook postInstall
    '';
  };

  # サンプル音源・IR は CC0 として確認済みのファイル、NAM は MIT として確認済みのモデルだけを含める
  rustSrc = fs.toSource {
    root = ../.;
    fileset = fs.unions [
      ../Cargo.toml
      ../Cargo.lock
      ../build.rs
      ../rustfmt.toml
      ../src
      ../crates
      ../dsp
      ../resources/gear
      ../resources/samples/README.md
      ../resources/samples/riff1.wav
      ../resources/samples/riff2.wav
      ../resources/samples/riff3.wav
      ../resources/samples/riff4.wav
      ../resources/irs/README.md
      ../resources/irs/01-greenback-sm57-a.wav
      ../resources/irs/04-greenback-e606.wav
      ../resources/nams/README.md
      ../resources/nams/LICENSE
      ../resources/nams/fender-deluxe-reverb.nam
      ../resources/nams/marshall-jcm800.nam
    ];
  };
in
rustPlatform.buildRustPackage {
  pname = "vertfx";
  version = "0.1.0";
  src = rustSrc;
  cargoLock.lockFile = ../Cargo.lock;

  # build.rs が web/dist/index.html を埋め込むため、Rust ビルド前に配置する
  preBuild = ''
    mkdir -p web
    rm -rf web/dist
    cp -r ${vertfx-web} web/dist
  '';

  nativeBuildInputs = [
    faust
    # nixos-26.05 の faust 2.85.5 は内部で which を呼んで stdfaust.lib の場所を探す
    which
  ]
  ++ lib.optionals stdenv.hostPlatform.isLinux [
    pkg-config
  ];

  buildInputs = lib.optionals stdenv.hostPlatform.isLinux [
    alsa-lib
  ];

  # テストは ./scripts/check.sh（CI）で実行する
  doCheck = false;

  postInstall = ''
    mkdir -p $out/share/vertfx/samples $out/share/vertfx/irs $out/share/vertfx/nams
    cp resources/samples/README.md \
      resources/samples/riff1.wav \
      resources/samples/riff2.wav \
      resources/samples/riff3.wav \
      resources/samples/riff4.wav \
      $out/share/vertfx/samples/
    cp resources/irs/README.md \
      resources/irs/01-greenback-sm57-a.wav \
      resources/irs/04-greenback-e606.wav \
      $out/share/vertfx/irs/
    cp resources/nams/README.md \
      resources/nams/LICENSE \
      resources/nams/fender-deluxe-reverb.nam \
      resources/nams/marshall-jcm800.nam \
      $out/share/vertfx/nams/
  '';

  meta = {
    description = "vertfx: WDF ギタープロセッサー（Faust + Rust）";
    mainProgram = "vertfx";
    platforms = [
      "x86_64-linux"
      "aarch64-linux"
      "aarch64-darwin"
    ];
  };
}
