//! A sink pulled by somebody else's clock: LINK CUE's.
//!
//! A DJM asks for 7 ms of 48 kHz audio at a time, at its own pace; the
//! engine renders exactly what it is asked for, so the mixer's clock is the
//! one the decks move by and nothing drifts. While nobody pulls (LINK CUE
//! off, no mixer on the link, a mixer holding enough), a pacer thread pulls
//! in its place and throws the audio away, so a playing deck keeps moving
//! as it would on a device nobody is listening to.

use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::sink::{linger_frames, Render, Sink};
use crate::Result;

/// The rate LINK CUE carries.
pub const PACED_SAMPLE_RATE: u32 = 48_000;
/// Frames the pacer pulls at a time: what one mixer request takes.
const PACER_FRAMES: usize = 336;
/// How often the pacer pulls them: 7 ms.
const PACER_TICK: Duration = Duration::from_millis(7);
/// How long without a pull before the pacer takes over. Longer than a
/// mixer goes without asking while it holds enough (58 ms on a DJM-A9).
const PACER_AFTER: Duration = Duration::from_millis(150);

struct Inner {
    render: Mutex<Render>,
    running: AtomicBool,
    linger: AtomicUsize,
    /// Milliseconds since `epoch` of the last outside pull, 0 none.
    pulled_at: AtomicU64,
    epoch: Instant,
    quit: AtomicBool,
}

impl Inner {
    fn now_ms(&self) -> u64 {
        u64::try_from(self.epoch.elapsed().as_millis()).unwrap_or(u64::MAX).max(1)
    }

    /// Renders `out` if the stream is up or lingering; silence otherwise.
    fn render(&self, out: &mut [f32]) {
        out.fill(0.0);
        if !self.running.load(Ordering::SeqCst) {
            let left = self.linger.load(Ordering::SeqCst);
            if left == 0 {
                return;
            }
            self.linger.store(left.saturating_sub(out.len() / 2), Ordering::SeqCst);
        }
        if let Ok(mut render) = self.render.lock() {
            render(out);
        }
    }

    fn active(&self) -> bool {
        self.running.load(Ordering::SeqCst) || self.linger.load(Ordering::SeqCst) > 0
    }
}

/// The engine's output when it goes to a mixer's LINK CUE.
pub struct PacedSink {
    inner: Arc<Inner>,
    pacer: Option<JoinHandle<()>>,
}

impl PacedSink {
    pub fn new(render: Render) -> Self {
        let inner = Arc::new(Inner {
            render: Mutex::new(render),
            running: AtomicBool::new(false),
            linger: AtomicUsize::new(0),
            pulled_at: AtomicU64::new(0),
            epoch: Instant::now(),
            quit: AtomicBool::new(false),
        });
        let pacing = Arc::clone(&inner);
        let pacer = std::thread::Builder::new()
            .name("link-cue-pacer".to_owned())
            .spawn(move || pace(&pacing))
            .ok();
        Self { inner, pacer }
    }

    /// Pulls `out.len() / 2` stereo frames, as the mixer asks for them.
    /// Silence while the stream is down.
    pub fn pull(&self, out: &mut [f32]) {
        self.inner.pulled_at.store(self.inner.now_ms(), Ordering::SeqCst);
        self.inner.render(out);
    }

    /// Whether the engine has anything playing (or fading out).
    pub fn active(&self) -> bool {
        self.inner.active()
    }
}

/// While nobody pulls, pulls in their place and throws it away.
fn pace(inner: &Inner) {
    let mut scratch = vec![0.0_f32; PACER_FRAMES * 2];
    let mut next = Instant::now();
    while !inner.quit.load(Ordering::SeqCst) {
        next += PACER_TICK;
        let now = Instant::now();
        if next > now {
            std::thread::sleep(next - now);
        } else {
            // Fell behind (a suspended laptop): start the beat again.
            next = now;
        }
        let pulled = inner.pulled_at.load(Ordering::SeqCst);
        let idle = pulled == 0 || inner.now_ms().saturating_sub(pulled) >= PACER_AFTER.as_millis() as u64;
        if idle && inner.active() {
            inner.render(&mut scratch);
        }
    }
}

impl Sink for PacedSink {
    fn sample_rate(&self) -> u32 {
        PACED_SAMPLE_RATE
    }

    fn start(&self) -> Result<()> {
        self.inner.linger.store(0, Ordering::SeqCst);
        self.inner.running.store(true, Ordering::SeqCst);
        Ok(())
    }

    fn stop(&self) -> Result<()> {
        if self.inner.running.swap(false, Ordering::SeqCst) {
            self.inner.linger.store(linger_frames(PACED_SAMPLE_RATE), Ordering::SeqCst);
        }
        Ok(())
    }
}

impl Drop for PacedSink {
    fn drop(&mut self) {
        self.inner.quit.store(true, Ordering::SeqCst);
        if let Some(pacer) = self.pacer.take() {
            let _ = pacer.join();
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::float_cmp)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    fn counting() -> (Arc<AtomicUsize>, Render) {
        let frames = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&frames);
        (frames, Box::new(move |out: &mut [f32]| {
            counted.fetch_add(out.len() / 2, Ordering::SeqCst);
            out.fill(0.25);
        }))
    }

    #[test]
    fn a_stopped_sink_is_silent_and_renders_nothing() {
        let (frames, render) = counting();
        let sink = PacedSink::new(render);
        let mut out = [1.0_f32; 8];
        sink.pull(&mut out);
        assert_eq!(out, [0.0; 8]);
        std::thread::sleep(Duration::from_millis(30));
        assert_eq!(frames.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn the_mixer_pulls_what_it_asks_for() {
        let (frames, render) = counting();
        let sink = PacedSink::new(render);
        sink.start().unwrap();
        let mut out = [0.0_f32; 672];
        sink.pull(&mut out);
        assert!(out.iter().all(|&s| s == 0.25));
        // The pacer stays out of it while the mixer pulls.
        assert_eq!(frames.load(Ordering::SeqCst), 336);
    }

    #[test]
    fn the_pacer_keeps_playback_moving_while_nobody_pulls() {
        let (frames, render) = counting();
        let sink = PacedSink::new(render);
        sink.start().unwrap();
        std::thread::sleep(Duration::from_millis(100));
        assert!(frames.load(Ordering::SeqCst) >= 336 * 5, "{}", frames.load(Ordering::SeqCst));
        assert!(sink.active());
        sink.stop().unwrap();
        std::thread::sleep(Duration::from_millis(120));
        assert!(!sink.active());
    }
}
