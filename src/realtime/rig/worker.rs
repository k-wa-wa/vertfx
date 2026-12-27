//! 処理中だけ後半の部品を所有する。起動時の通知以外は長さ 1 の SPSC を往復する。
//! 音声側が待つ間も補助側に渡した領域には触れない。

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc,
};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use super::pipeline::Batch;

pub(super) struct Worker {
    send: rtrb::Producer<Box<Batch>>,
    recv: rtrb::Consumer<Box<Batch>>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    pending: bool,
}

impl Worker {
    pub fn start(
        init: impl FnOnce() -> Result<(), String> + Send + 'static,
    ) -> Result<Self, String> {
        let (send, mut input) = rtrb::RingBuffer::<Box<Batch>>::new(1);
        let (mut output, recv) = rtrb::RingBuffer::new(1);
        let (ready, started) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let quit = stop.clone();
        let thread = thread::Builder::new()
            .name("audio-helper".into())
            .spawn(move || {
                let result = init();
                let ok = result.is_ok();
                if ready.send(result).is_err() || !ok {
                    return;
                }
                drop(ready);
                loop {
                    if quit.load(Ordering::Acquire) {
                        break;
                    }
                    let Ok(mut batch) = input.pop() else {
                        // unpark の通知は先に届いても残る。FIFO で空転して RT 枠を使い切らない。
                        thread::park();
                        continue;
                    };
                    let start = Instant::now();
                    batch.wake = start.duration_since(batch.sent);
                    batch.run();
                    batch.elapsed = start.elapsed();
                    if output.push(batch).is_err() {
                        unreachable!("未回収の仕事は常に 1 件以下");
                    }
                }
            })
            .map_err(|e| format!("補助スレッドを作成できません（{e}）。"))?;
        let worker = Self {
            send,
            recv,
            stop,
            thread: Some(thread),
            pending: false,
        };
        started
            .recv()
            .map_err(|_| "補助スレッドが起動中に停止しました。")??;
        Ok(worker)
    }

    pub fn dispatch(&mut self, mut batch: Box<Batch>) {
        batch.sent = Instant::now();
        self.pending = true;
        if self.send.push(batch).is_err() {
            unreachable!("直前の仕事は回収済み");
        }
        self.thread.as_ref().unwrap().thread().unpark();
    }

    pub fn collect(&mut self) -> Option<(Box<Batch>, Duration)> {
        self.collect_with_clock(Instant::now)
    }

    pub(super) fn collect_with_clock(
        &mut self,
        mut now: impl FnMut() -> Instant,
    ) -> Option<(Box<Batch>, Duration)> {
        self.pending = false;
        if self.stop.load(Ordering::Acquire) {
            return None;
        }
        if let Ok(batch) = self.recv.pop() {
            return Some((batch, Duration::ZERO));
        }
        let start = now();
        let mut last = start;
        let mut remaining = Duration::from_millis(100);
        loop {
            if let Ok(batch) = self.recv.pop() {
                return Some((batch, now().duration_since(start)));
            }
            // プロセス全体が止まると補助も進めない。停止判定だけは、待ちの 1 周を
            // 最大 1 ms と数える。負荷・締め切りの計測には中断を含む実時間を返す。
            let current = now();
            let step = current.duration_since(last).min(Duration::from_millis(1));
            last = current;
            remaining = remaining.saturating_sub(step);
            if self.recv.is_abandoned() || remaining.is_zero() {
                self.stop.store(true, Ordering::Release);
                return None;
            }
            std::hint::spin_loop();
        }
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        // 旧配線の最後の処理を待つ場合も、通常の回収と同じ時間で打ち切る。
        if self.pending {
            let _ = self.collect();
        }
        let timed_out = self.stop.swap(true, Ordering::AcqRel);
        if let Some(thread) = self.thread.take() {
            thread.thread().unpark();
            // 処理が戻らない障害で、デバイスを閉じる側まで無期限に待たせない。
            // Batch は補助側が所有したままなので、遅れて終了しても解放済み領域を参照しない。
            if !timed_out || thread.is_finished() {
                let _ = thread.join();
            }
        }
    }
}
