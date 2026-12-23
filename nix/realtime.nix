{ ... }:

{
  # 4 コア環境での CPU とメモリの分離:
  # - 音声処理（vertfx）をコア 2・3 に専有させ、最低保証メモリを確保する
  # - OS・システム・ユーザー・キオスクはコア 0・1 に寄せる
  systemd.slices.vertfx = {
    description = "vertfx audio processing slice";
    sliceConfig = {
      AllowedCPUs = "2-3";
      MemoryMin = "512M";
    };
  };
  systemd.slices.system.sliceConfig.AllowedCPUs = "0-1";
  systemd.slices.user.sliceConfig.AllowedCPUs = "0-1";
  systemd.units."init.scope" = {
    overrideStrategy = "asDropin";
    text = ''
      [Scope]
      AllowedCPUs=0-1
    '';
  };

  systemd.services.vertfx.serviceConfig = {
    Slice = "vertfx.slice";
    MemoryMin = "512M";
    OOMScoreAdjust = -500;
  };
}
