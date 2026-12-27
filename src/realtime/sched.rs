//! 音声スレッドのリアルタイム優先度（SCHED_FIFO）と CPU コア固定。
//!
//! 音声スレッドから呼ばれる `apply_audio_thread_rt` は、システムコールとアトミック操作だけを
//! 使い、ヒープ確保・ロック・I/O を一切しない。結果は `AudioRtStatus` に残し、制御スレッドが
//! ログと計測表示（status）へ出す。

use std::fmt;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU8, AtomicU64, Ordering};

use anyhow::{Result, bail};
use serde::Serialize;

/// 音声出力スレッドの SCHED_FIFO 優先度。
/// `threadirqs` の割り込みスレッド（50）より高く、`LimitRTPRIO=95` より低い値を選ぶ。
pub const AUDIO_RT_PRIORITY: i32 = 70;

/// 音声入力（録音）スレッドの SCHED_FIFO 優先度。
/// 入力リングバッファの欠落は出力側が間に合っても無音になるため、出力より 1 だけ高くする。
pub const AUDIO_INPUT_RT_PRIORITY: i32 = 71;

/// cpulist として受け入れる CPU 番号の上限（Linux の `CPU_SETSIZE` の標準値）
const MAX_CPUS: usize = 1024;

/// 環境変数で指定する CPU コアの集合（例: `"2"`, `"0-1"`, `"0-1,3"`）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CpuSet {
    raw: String,
    cpus: Vec<usize>,
}

impl CpuSet {
    /// Linux の cpulist 形式（`2`・`0-1`・`0,2-3`）を解析して検証する。
    /// 空文字・数値でない文字・逆順レンジ・範囲外はエラーにする。
    pub fn parse(spec: &str) -> Result<Self> {
        let trimmed = spec.trim();
        if trimmed.is_empty() {
            bail!("CPU リストが空です（例: 2 または 0-1）");
        }
        let mut cpus = Vec::new();
        for part in trimmed.split(',') {
            let part = part.trim();
            if part.is_empty() {
                bail!("CPU リストの形式が不正です: {spec:?}");
            }
            if let Some((a, b)) = part.split_once('-') {
                let start = parse_cpu_num(a, spec)?;
                let end = parse_cpu_num(b, spec)?;
                if start > end {
                    bail!("CPU 範囲の開始が終了より大きいです: {part:?}");
                }
                cpus.extend(start..=end);
            } else {
                cpus.push(parse_cpu_num(part, spec)?);
            }
        }
        cpus.sort_unstable();
        cpus.dedup();
        Ok(Self {
            raw: trimmed.to_string(),
            cpus,
        })
    }

    pub fn as_str(&self) -> &str {
        &self.raw
    }

    pub fn cpus(&self) -> &[usize] {
        &self.cpus
    }

    #[cfg(target_os = "linux")]
    fn to_libc(&self) -> Result<libc::cpu_set_t> {
        // SAFETY: `cpu_set_t` は POD のビット配列であり、直後に `CPU_ZERO` で全ビットを初期化する。
        let mut mask: libc::cpu_set_t = unsafe { std::mem::zeroed() };
        // SAFETY: 有効な `cpu_set_t` へのポインタを渡してゼロ初期化する。
        unsafe { libc::CPU_ZERO(&mut mask) };
        for &cpu in &self.cpus {
            if cpu >= libc::CPU_SETSIZE as usize {
                bail!(
                    "CPU 番号 {cpu} が上限（{}）を超えています",
                    libc::CPU_SETSIZE
                );
            }
            // SAFETY: `cpu < CPU_SETSIZE` を確認済みであり、有効な `mask` にビットを立てる。
            unsafe { libc::CPU_SET(cpu, &mut mask) };
        }
        Ok(mask)
    }
}

impl fmt::Display for CpuSet {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.raw)
    }
}

fn parse_cpu_num(s: &str, whole: &str) -> Result<usize> {
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        bail!("CPU リストの番号が不正です: {s:?}（指定値: {whole:?}）");
    }
    let n: usize = s
        .parse()
        .map_err(|_| anyhow::anyhow!("CPU 番号が範囲外です: {s:?}"))?;
    if n >= MAX_CPUS {
        bail!("CPU 番号 {n} が上限（{MAX_CPUS}）を超えています");
    }
    Ok(n)
}

/// 起動時に確定させるリアルタイム設定。
/// 音声スレッド内でヒープ確保しないよう、Linux 用の `cpu_set_t` は構築時に作成しておく。
#[derive(Clone, Debug, Default)]
pub struct AudioRtConfig {
    audio_cpus: Option<CpuSet>,
    // 補助の指定に誤りがあっても 1 コアで起動できるよう、検証は補助の起動時に行う。
    helper_cpu: Option<String>,
    other_cpus: Option<CpuSet>,
    #[cfg(target_os = "linux")]
    audio_mask: Option<libc::cpu_set_t>,
}

impl AudioRtConfig {
    pub fn new(
        audio_cpus: Option<CpuSet>,
        other_cpus: Option<CpuSet>,
        helper_cpu: Option<String>,
    ) -> Result<Self> {
        #[cfg(target_os = "linux")]
        let audio_mask = match &audio_cpus {
            Some(set) => Some(set.to_libc()?),
            None => None,
        };
        Ok(Self {
            audio_cpus,
            helper_cpu,
            other_cpus,
            #[cfg(target_os = "linux")]
            audio_mask,
        })
    }

    /// 補助スレッド内で、処理の開始前に検証・適用する。
    pub fn setup_helper(&self, spec: &str) -> Result<(), String> {
        let cpu = CpuSet::parse(spec).map_err(|e| e.to_string())?;
        let &[id] = cpu.cpus() else {
            return Err("補助コアは 1 つだけ指定してください。".into());
        };
        if self
            .audio_cpus
            .iter()
            .chain(&self.other_cpus)
            .any(|c| c.cpus().contains(&id))
        {
            return Err(format!("補助コア {id} が他のスレッドと重複しています。"));
        }
        let config = Self::new(Some(cpu), None, None).map_err(|e| e.to_string())?;
        let status = AudioRtStatus::default();
        apply_audio_thread_rt(&config, &status, RtThreadKind::Helper);
        let result = status.snapshot(Some(spec));
        if result.state == RtState::Unsupported {
            return Err("補助コアの固定には Linux が必要です。".into());
        }
        if !result.affinity_ok {
            return Err(format!(
                "補助コア {id} に固定できません（{}）。",
                result.affinity_error.as_deref().unwrap_or("原因不明")
            ));
        }
        if !result.policy_ok {
            return Err(format!(
                "補助スレッドの優先度を上げられません（{}）。",
                result.policy_error.as_deref().unwrap_or("原因不明")
            ));
        }
        Ok(())
    }

    pub fn audio_cpus(&self) -> Option<&CpuSet> {
        self.audio_cpus.as_ref()
    }

    pub fn helper_cpu(&self) -> Option<&str> {
        self.helper_cpu.as_deref()
    }

    pub fn other_cpus(&self) -> Option<&CpuSet> {
        self.other_cpus.as_ref()
    }
}

/// プロセス全体の CPU 親和性を設定する（`vertfx serve` 起動直後に呼ぶ）。
#[cfg(target_os = "linux")]
pub fn apply_process_affinity(cpus: &CpuSet) -> Result<()> {
    let mask = cpus.to_libc()?;
    // SAFETY: pid 0 は呼び出しスレッド（シングルスレッドの起動直後）、`mask` は初期化済みの有効な領域を指す。
    let ret = unsafe { libc::sched_setaffinity(0, std::mem::size_of::<libc::cpu_set_t>(), &mask) };
    if ret != 0 {
        bail!(
            "プロセスをコア {cpus} に固定できません: {}",
            std::io::Error::last_os_error()
        );
    }
    Ok(())
}

#[cfg(not(target_os = "linux"))]
pub fn apply_process_affinity(cpus: &CpuSet) -> Result<()> {
    bail!("コア {cpus} への固定（VERTFX_OTHER_CPUS）は Linux でのみ対応しています");
}

/// 音声スレッドのリアルタイム設定の状態。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
#[repr(u8)]
pub enum RtState {
    Pending = 0,
    Active = 1,
    Failed = 2,
    Unsupported = 3,
}

impl RtState {
    fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Active,
            2 => Self::Failed,
            3 => Self::Unsupported,
            _ => Self::Pending,
        }
    }
}

/// リアルタイム設定を適用した音声スレッドの種類。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
#[repr(u8)]
pub enum RtThreadKind {
    None = 0,
    Clock = 1,
    Device = 2,
    Fake = 3,
    Input = 4,
    Helper = 5,
}

impl RtThreadKind {
    fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Clock,
            2 => Self::Device,
            3 => Self::Fake,
            4 => Self::Input,
            5 => Self::Helper,
            _ => Self::None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Clock => "clock",
            Self::Device => "device",
            Self::Fake => "fake",
            Self::Input => "input",
            Self::Helper => "helper",
        }
    }
}

/// 音声スレッドから制御スレッドへリアルタイム設定結果を渡すアトミック変数群。
pub struct AudioRtStatus {
    state: AtomicU8,
    thread_kind: AtomicU8,
    policy_ok: AtomicBool,
    policy_errno: AtomicI32,
    priority: AtomicI32,
    affinity_configured: AtomicBool,
    affinity_ok: AtomicBool,
    affinity_errno: AtomicI32,
    generation: AtomicU64,
}

impl Default for AudioRtStatus {
    fn default() -> Self {
        Self {
            state: AtomicU8::new(RtState::Pending as u8),
            thread_kind: AtomicU8::new(RtThreadKind::None as u8),
            policy_ok: AtomicBool::new(false),
            policy_errno: AtomicI32::new(0),
            priority: AtomicI32::new(0),
            affinity_configured: AtomicBool::new(false),
            affinity_ok: AtomicBool::new(false),
            affinity_errno: AtomicI32::new(0),
            generation: AtomicU64::new(0),
        }
    }
}

/// 制御スレッド・UI へ渡すリアルタイム設定の結果。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct AudioRtSnapshot {
    pub state: RtState,
    pub thread: RtThreadKind,
    pub policy_ok: bool,
    pub priority: Option<i32>,
    pub policy_error: Option<String>,
    pub affinity_configured: bool,
    pub affinity_ok: bool,
    pub affinity_error: Option<String>,
    pub cpus: Option<String>,
}

impl AudioRtStatus {
    #[allow(clippy::too_many_arguments)]
    fn record(
        &self,
        state: RtState,
        thread: RtThreadKind,
        policy_ok: bool,
        policy_errno: i32,
        priority: i32,
        affinity_configured: bool,
        affinity_ok: bool,
        affinity_errno: i32,
    ) {
        self.state.store(state as u8, Ordering::Relaxed);
        self.thread_kind.store(thread as u8, Ordering::Relaxed);
        self.policy_ok.store(policy_ok, Ordering::Relaxed);
        self.policy_errno.store(policy_errno, Ordering::Relaxed);
        self.priority.store(priority, Ordering::Relaxed);
        self.affinity_configured
            .store(affinity_configured, Ordering::Relaxed);
        self.affinity_ok.store(affinity_ok, Ordering::Relaxed);
        self.affinity_errno.store(affinity_errno, Ordering::Relaxed);
        // 読み手は generation の Acquire ロードで上記フィールドの書き込み完了を同期する
        self.generation.fetch_add(1, Ordering::Release);
    }

    pub fn generation(&self) -> u64 {
        self.generation.load(Ordering::Acquire)
    }

    pub fn snapshot(&self, configured_cpus: Option<&str>) -> AudioRtSnapshot {
        let _ = self.generation.load(Ordering::Acquire);
        let state = RtState::from_u8(self.state.load(Ordering::Relaxed));
        let thread = RtThreadKind::from_u8(self.thread_kind.load(Ordering::Relaxed));
        let policy_ok = self.policy_ok.load(Ordering::Relaxed);
        let policy_errno = self.policy_errno.load(Ordering::Relaxed);
        let priority_raw = self.priority.load(Ordering::Relaxed);
        let affinity_configured = self.affinity_configured.load(Ordering::Relaxed);
        let affinity_ok = self.affinity_ok.load(Ordering::Relaxed);
        let affinity_errno = self.affinity_errno.load(Ordering::Relaxed);
        AudioRtSnapshot {
            state,
            thread,
            policy_ok,
            priority: (priority_raw > 0).then_some(priority_raw),
            policy_error: (policy_errno != 0)
                .then(|| std::io::Error::from_raw_os_error(policy_errno).to_string()),
            affinity_configured,
            affinity_ok,
            affinity_error: (affinity_errno != 0)
                .then(|| std::io::Error::from_raw_os_error(affinity_errno).to_string()),
            cpus: configured_cpus.map(str::to_string),
        }
    }
}

#[cfg(target_os = "linux")]
fn last_errno() -> i32 {
    // SAFETY: Linux の glibc / musl では `__errno_location` は常に呼び出しスレッド固有の有効な errno を返す。
    unsafe { *libc::__errno_location() }
}

/// 呼び出し中の音声スレッドを SCHED_FIFO・優先度 70 に上げ、指定があれば CPU コアに固定する。
///
/// ヒープ確保・ロック・I/O を行わない。結果は `status` に記録し、ログ出力は制御スレッドに任せる。
pub fn apply_audio_thread_rt(config: &AudioRtConfig, status: &AudioRtStatus, thread: RtThreadKind) {
    apply_audio_thread_rt_with_priority(config, status, thread, AUDIO_RT_PRIORITY);
}

/// 優先度を指定して、呼び出し中の音声スレッドを SCHED_FIFO に上げ、指定があれば CPU コアに固定する。
///
/// ヒープ確保・ロック・I/O を行わない。結果は `status` に記録し、ログ出力は制御スレッドに任せる。
#[cfg(target_os = "linux")]
pub fn apply_audio_thread_rt_with_priority(
    config: &AudioRtConfig,
    status: &AudioRtStatus,
    thread: RtThreadKind,
    target_priority: i32,
) {
    let param = libc::sched_param {
        sched_priority: target_priority,
    };
    // SAFETY: tid 0 は呼び出しスレッド自身を指し、`param` は有効な `sched_param` である。
    let policy_ret = unsafe { libc::sched_setscheduler(0, libc::SCHED_FIFO, &param) };
    let (policy_ok, policy_errno, priority) = if policy_ret == 0 {
        (true, 0, target_priority)
    } else {
        (false, last_errno(), 0)
    };

    let (affinity_configured, affinity_ok, affinity_errno) = match &config.audio_mask {
        Some(mask) => {
            // SAFETY: tid 0 は呼び出しスレッド自身を指し、`mask` は構築時に初期化済みの有効な `cpu_set_t` である。
            let ret =
                unsafe { libc::sched_setaffinity(0, std::mem::size_of::<libc::cpu_set_t>(), mask) };
            if ret == 0 {
                (true, true, 0)
            } else {
                (true, false, last_errno())
            }
        }
        None => (false, true, 0),
    };

    let state = if policy_ok && affinity_ok {
        RtState::Active
    } else {
        RtState::Failed
    };
    status.record(
        state,
        thread,
        policy_ok,
        policy_errno,
        priority,
        affinity_configured,
        affinity_ok,
        affinity_errno,
    );
}

#[cfg(not(target_os = "linux"))]
pub fn apply_audio_thread_rt_with_priority(
    config: &AudioRtConfig,
    status: &AudioRtStatus,
    thread: RtThreadKind,
    _target_priority: i32,
) {
    status.record(
        RtState::Unsupported,
        thread,
        false,
        0,
        0,
        config.audio_cpus.is_some(),
        true,
        0,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_valid_cpulists() {
        let single = CpuSet::parse("2").unwrap();
        assert_eq!(single.as_str(), "2");
        assert_eq!(single.cpus(), &[2]);

        let range = CpuSet::parse("0-1").unwrap();
        assert_eq!(range.as_str(), "0-1");
        assert_eq!(range.cpus(), &[0, 1]);

        let mixed = CpuSet::parse(" 3, 0-1, 1 ").unwrap();
        assert_eq!(mixed.as_str(), "3, 0-1, 1");
        assert_eq!(mixed.cpus(), &[0, 1, 3]);
    }

    #[test]
    fn rejects_invalid_cpulists() {
        for bad in [
            "", "   ", "abc", "-1", "2-1", "0,", ",1", "1024", "0-1024", "1a",
        ] {
            assert!(
                CpuSet::parse(bad).is_err(),
                "不正な cpulist を受け入れた: {bad:?}"
            );
        }
    }

    #[test]
    fn rejects_multiple_or_overlapping_helper_cpus() {
        let config = AudioRtConfig::new(
            Some(CpuSet::parse("2").unwrap()),
            Some(CpuSet::parse("0-1").unwrap()),
            None,
        )
        .unwrap();
        for spec in ["0", "1", "2"] {
            assert!(config.setup_helper(spec).unwrap_err().contains("重複"));
        }
        for spec in ["3,4", "3-4"] {
            assert!(config.setup_helper(spec).unwrap_err().contains("1 つだけ"));
        }
    }

    #[test]
    fn status_records_failure_and_advances_generation() {
        let st = AudioRtStatus::default();
        assert_eq!(st.generation(), 0);
        assert_eq!(st.snapshot(Some("2")).state, RtState::Pending);

        st.record(
            RtState::Failed,
            RtThreadKind::Device,
            false,
            1,
            0,
            true,
            true,
            0,
        );
        assert_eq!(st.generation(), 1);
        let snap = st.snapshot(Some("2"));
        assert_eq!(snap.state, RtState::Failed);
        assert_eq!(snap.thread, RtThreadKind::Device);
        assert!(!snap.policy_ok);
        assert!(snap.policy_error.is_some());
        assert_eq!(snap.priority, None);
        assert!(snap.affinity_configured);
        assert!(snap.affinity_ok);
        assert_eq!(snap.affinity_error, None);
        assert_eq!(snap.cpus.as_deref(), Some("2"));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn apply_records_affinity_error_for_nonexistent_cpu() {
        let cfg = AudioRtConfig::new(Some(CpuSet::parse("1023").unwrap()), None, None).unwrap();
        let st = AudioRtStatus::default();
        std::thread::spawn(move || {
            apply_audio_thread_rt(&cfg, &st, RtThreadKind::Device);
            st
        })
        .join()
        .map(|st| {
            assert_eq!(st.generation(), 1);
            let snap = st.snapshot(Some("1023"));
            assert_eq!(snap.state, RtState::Failed);
            assert_eq!(snap.thread, RtThreadKind::Device);
            assert!(snap.affinity_configured);
            assert!(!snap.affinity_ok);
            assert!(snap.affinity_error.is_some());
            assert_eq!(snap.cpus.as_deref(), Some("1023"));
            if !snap.policy_ok {
                assert!(snap.policy_error.is_some());
            }
        })
        .unwrap();
    }
}
