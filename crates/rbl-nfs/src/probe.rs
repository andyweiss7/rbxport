//! How each player moves through each file it reads, logged for the
//! CDJ-3000 Touch Preview study: a touch on a waveform should show as a
//! jump to a new place in the file, then a short sequential run.
//!
//! Each line starts with "touch probe:" so a DJ can grep them out.

use std::collections::HashMap;
use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// A gap this long between two reads ends a run even when they follow on.
const PAUSE: Duration = Duration::from_millis(1500);
/// Runs idle this long are dropped, so the map stays small.
const FORGET: Duration = Duration::from_secs(120);

#[derive(Debug, Clone)]
struct Run {
    start: u64,
    end: u64,
    reads: u32,
    began: Instant,
    last: Instant,
}

#[derive(Debug, Default)]
pub(crate) struct ReadProbe {
    runs: Mutex<HashMap<(Ipv4Addr, PathBuf), Run>>,
}

fn percent(at: u64, size: u64) -> f64 {
    if size == 0 {
        return 0.0;
    }
    #[allow(clippy::cast_precision_loss, reason = "a log figure, one decimal")]
    let p = at as f64 * 100.0 / size as f64;
    (p * 10.0).round() / 10.0
}

fn short(path: &Path) -> String {
    path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned())
}

impl ReadProbe {
    pub(crate) fn read(&self, from: Ipv4Addr, file: &Path, offset: u32, len: usize, size: u64) {
        let now = Instant::now();
        let offset = u64::from(offset);
        let len = len as u64;
        let mut runs = self.runs.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        runs.retain(|_, run| now.duration_since(run.last) < FORGET);
        let key = (from, file.to_path_buf());
        if let Some(run) = runs.get_mut(&key) {
            // A retransmit or a read that follows on extends the run.
            let follows = offset >= run.start && offset <= run.end;
            let gap = now.duration_since(run.last);
            if follows && gap < PAUSE {
                run.end = run.end.max(offset + len);
                run.reads += 1;
                run.last = now;
                return;
            }
            let ended = run.clone();
            Self::summary(from, file, &ended, size);
            tracing::debug!(
                player = %from,
                file = %short(file),
                from_byte = ended.end,
                to_byte = offset,
                at_pct = percent(offset, size),
                idle_ms = gap.as_millis(),
                "touch probe: jump"
            );
        } else {
            tracing::debug!(
                player = %from,
                file = %short(file),
                at_byte = offset,
                at_pct = percent(offset, size),
                size,
                "touch probe: new file"
            );
        }
        runs.insert(key, Run { start: offset, end: offset + len, reads: 1, began: now, last: now });
    }

    fn summary(from: Ipv4Addr, file: &Path, run: &Run, size: u64) {
        let took = run.last.duration_since(run.began);
        let bytes = run.end - run.start;
        let millis = u64::try_from(took.as_millis()).unwrap_or(u64::MAX);
        let rate = (bytes * 1000).checked_div(millis).unwrap_or(0);
        tracing::debug!(
            player = %from,
            file = %short(file),
            from_pct = percent(run.start, size),
            to_pct = percent(run.end, size),
            bytes,
            reads = run.reads,
            took_ms = took.as_millis(),
            bytes_per_s = rate,
            "touch probe: run"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_jump_starts_a_new_run_and_a_follow_on_extends_it() {
        let probe = ReadProbe::default();
        let player = Ipv4Addr::new(192, 168, 1, 182);
        let file = Path::new("/music/a.mp3");
        probe.read(player, file, 0, 1000, 10_000);
        probe.read(player, file, 1000, 1000, 10_000);
        let run = probe.runs.lock().unwrap_or_else(std::sync::PoisonError::into_inner)[&(player, file.to_path_buf())].clone();
        assert_eq!((run.start, run.end, run.reads), (0, 2000, 2));
        probe.read(player, file, 7000, 1000, 10_000);
        let run = probe.runs.lock().unwrap_or_else(std::sync::PoisonError::into_inner)[&(player, file.to_path_buf())].clone();
        assert_eq!((run.start, run.end, run.reads), (7000, 8000, 1));
    }
}
