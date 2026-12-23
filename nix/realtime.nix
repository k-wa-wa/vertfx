{ ... }:

{
  # 4 コア環境での CPU とメモリの分離（PREEMPT_RT カーネルは見送り済み）:
  # - コア 0・1: OS・割り込み・画面（cage・Chromium）・vertfx の音声以外のスレッド
  # - コア 2: 音声スレッド（SCHED_FIFO・優先度 70）
  # - コア 3: 将来の音声並列化（補助スレッド）用に空けておく（今回は何も載せない）
  boot.kernelParams = [
    "threadirqs"
    "irqaffinity=0-1"
    # Pi 5 カーネル（linux_rpi-bcm2712-6.18.65）で CONFIG_NO_HZ_FULL=y / CONFIG_RCU_NOCB_CPU=y を確認済み
    "nohz_full=2-3"
    "rcu_nocbs=2-3"
  ];

  # vertfx.service 全体は 0-2 に許可し、起動直後に VERTFX_OTHER_CPUS=0-1 で全スレッドを 0-1 に寄せ、
  # 音声スレッドだけが VERTFX_AUDIO_CPUS=2 でコア 2 へ移る。コア 3 は今回は空ける。
  systemd.slices.vertfx = {
    description = "vertfx audio processing slice";
    sliceConfig = {
      AllowedCPUs = "0-2";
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

  systemd.services.vertfx = {
    environment = {
      VERTFX_AUDIO_CPUS = "2";
      VERTFX_OTHER_CPUS = "0-1";
    };
    serviceConfig = {
      Slice = "vertfx.slice";
      MemoryMin = "512M";
      OOMScoreAdjust = -500;
    };
  };
}
