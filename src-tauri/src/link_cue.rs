//! LINK CUE: the decks and the preview heard in a DJM's headphone cue
//! rather than on the computer, as rekordbox's Link Monitor does.
//!
//! Preferences › Audio › LINK MONITOR turns it on, as in rekordbox; the
//! interface keeps the choice and sends it at launch. While it is on, both engines (the
//! decks and the browser's preview) render into a [`PacedSink`] instead of
//! the audio device, and the LINK session's port 50004 hands their sum to
//! the mixer 7 ms at a time, at the mixer's pace (`rbl_link::cue`). With no
//! mixer asking, the sinks pace themselves and the audio goes nowhere, as
//! it would on a device nobody listens to.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock, Weak};

use parking_lot::Mutex;
use rbl_deck::{PacedSink, Render};
use rbl_link::{CueSource, LinkCue};
use rbl_prolink::cue::CUE_FRAMES;
use tauri::{AppHandle, Emitter, Manager, Runtime};

/// The output id the player opens a [`PacedSink`] for, in place of a device.
pub const DEVICE: &str = "rbxport:link-cue";
/// Whether LINK CUE is on.
static ON: AtomicBool = AtomicBool::new(false);

/// The engines' paced sinks, summed into what the mixer hears.
#[derive(Default)]
pub struct CueBus {
    sinks: Mutex<Vec<Weak<PacedSink>>>,
    /// Scratch for one sink's 7 ms and for the sum, kept to avoid an
    /// allocation every 7 ms.
    scratch: Mutex<(Vec<f32>, Vec<f32>)>,
}

impl CueBus {
    /// Opens a sink for an engine and lists it; it leaves the list when the
    /// engine drops it.
    pub fn open(&self, render: Render) -> Arc<PacedSink> {
        let sink = Arc::new(PacedSink::new(render));
        let mut sinks = self.sinks.lock();
        sinks.retain(|s| s.strong_count() > 0);
        sinks.push(Arc::downgrade(&sink));
        sink
    }

    fn live(&self) -> Vec<Arc<PacedSink>> {
        self.sinks.lock().iter().filter_map(Weak::upgrade).collect()
    }
}

impl CueSource for CueBus {
    fn playing(&self) -> bool {
        self.live().iter().any(|sink| sink.active())
    }

    fn take(&self, pcm: &mut [i16; CUE_FRAMES * 2]) {
        let mut scratch = self.scratch.lock();
        let (one, sum) = &mut *scratch;
        one.resize(CUE_FRAMES * 2, 0.0);
        sum.clear();
        sum.resize(CUE_FRAMES * 2, 0.0);
        for sink in self.live() {
            sink.pull(one);
            for (total, sample) in sum.iter_mut().zip(one.iter()) {
                *total += *sample;
            }
        }
        for (out, sample) in pcm.iter_mut().zip(sum.iter()) {
            // The engine's limiter keeps each one inside ±1; two at once can
            // still sum past it.
            #[allow(clippy::cast_possible_truncation, reason = "clamped to the i16 range first")]
            let value = (sample.clamp(-1.0, 1.0) * f32::from(i16::MAX)).round() as i16;
            *out = value;
        }
    }
}

/// The app's one bus.
pub fn bus() -> Arc<CueBus> {
    static BUS: OnceLock<Arc<CueBus>> = OnceLock::new();
    Arc::clone(BUS.get_or_init(|| Arc::new(CueBus::default())))
}

/// The app's LINK CUE state, fed from the bus; every LINK session answers
/// mixers from it.
pub fn shared() -> Arc<LinkCue> {
    static CUE: OnceLock<Arc<LinkCue>> = OnceLock::new();
    Arc::clone(CUE.get_or_init(|| {
        let cue = LinkCue::new();
        let source: Arc<dyn CueSource> = bus();
        cue.set_source(Some(source));
        cue
    }))
}

/// Turns LINK CUE on or off: the decks reload into the new output.
#[tauri::command]
#[allow(clippy::needless_pass_by_value, reason = "Tauri injects the AppHandle by value")]
pub fn set_link_monitor<R: Runtime>(app: AppHandle<R>, on: bool) {
    if ON.swap(on, Ordering::SeqCst) == on {
        return;
    }
    tracing::info!(on, "LINK MONITOR");
    // The preview follows the decks' output at its next start.
    let dropped = app.try_state::<Arc<crate::player::Player>>().is_some_and(|player| player.set_link_cue(on));
    if dropped {
        // As for a device change: the decks reload from where they were,
        // into the new output.
        let _ = app.emit("deck:reset", ());
    }
}

/// Relays the CDJ-3000s' Touch Cue to a mixer that cannot take it from
/// them (experimental; `rbl_link::cue`).
#[tauri::command]
pub fn set_touch_relay(on: bool) {
    let cue = shared();
    if cue.touch_relay() != on {
        tracing::info!(on, "CDJ-3000 touch relay");
        cue.set_touch_relay(on);
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::float_cmp, clippy::cast_possible_truncation)]
mod tests {
    use super::*;
    use rbl_deck::Sink;

    #[test]
    fn the_bus_sums_its_engines_and_forgets_dropped_ones() {
        let bus = CueBus::default();
        let a = bus.open(Box::new(|out: &mut [f32]| out.fill(0.25)));
        let b = bus.open(Box::new(|out: &mut [f32]| out.fill(0.5)));
        assert!(!bus.playing());
        a.start().unwrap();
        b.start().unwrap();
        assert!(bus.playing());
        let mut pcm = [0_i16; CUE_FRAMES * 2];
        bus.take(&mut pcm);
        assert!(pcm.iter().all(|&s| s == (0.75 * f32::from(i16::MAX)).round() as i16));
        drop(b);
        bus.take(&mut pcm);
        assert!(pcm.iter().all(|&s| s == (0.25 * f32::from(i16::MAX)).round() as i16));
        drop(a);
        assert!(!bus.playing());
        bus.take(&mut pcm);
        assert!(pcm.iter().all(|&s| s == 0));
    }

    #[test]
    fn a_hot_sum_is_clamped() {
        let bus = CueBus::default();
        let a = bus.open(Box::new(|out: &mut [f32]| out.fill(0.9)));
        let b = bus.open(Box::new(|out: &mut [f32]| out.fill(-0.9)));
        let c = bus.open(Box::new(|out: &mut [f32]| out.fill(0.9)));
        for sink in [&a, &b, &c] {
            sink.start().unwrap();
        }
        drop(b);
        let mut pcm = [0_i16; CUE_FRAMES * 2];
        bus.take(&mut pcm);
        assert!(pcm.iter().all(|&s| s == i16::MAX));
    }
}
