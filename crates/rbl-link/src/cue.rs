//! LINK CUE: the computer's audio in a DJM's headphone cue, as rekordbox's
//! Link Monitor puts it there (UDP 50004; packets in `rbl_prolink::cue`).
//!
//! A mixer that takes audio from computers (the DJM-900NXS, 900NXS2, V10,
//! A9 and their kin) sends devices 17 and 18 a timing packet every 7 ms
//! once their keep-alives put them in its table; nothing else is asked of
//! us. The source the mixer elected answers every timing with the next 7 ms
//! of 48 kHz audio, and the mixer's clock paces it.
//!
//! What the mixer does with each request (cyanbox's reading of the DJM-A9's
//! firmware 1.22, `docs/LINK.md` in cyanbox, BSD-2-Clause, whose `cue.c`
//! these decisions follow):
//!
//! | LINK CUE | elected        | asked          | the mixer                       |
//! |----------|----------------|----------------|---------------------------------|
//! | off      | none, another  | engage, take   | elects the sender (handover)    |
//! | off      | any            | go on          | does nothing                    |
//! | on       | none, another  | engage, take   | elects the sender and plays it  |
//! | on       | the sender     | go on, take    | plays it                        |
//! | on       | the sender     | engage         | stops it                        |
//!
//! So we never ask to engage. We take over when playback starts, when a
//! mixer is first heard while something plays, and while nobody is elected;
//! then we go on, every timing that names us with LINK CUE on answered with
//! the next 7 ms. After a timing we left unanswered, or a pause in what we
//! sent, the next packet takes over again: a mixer that ran dry let its
//! source go. A player that takes the cue over (a CDJ-3000's touch cue)
//! keeps it until our playback starts again, or until the mixer's LINK
//! CUE is turned off and on again while we play: we do not fight a DJ
//! cueing on a deck. A mixer names the player it elected last even once
//! the touch is let go, and the player, while LINK CUE is on, goes on
//! sending it silence (djl-analysis `touch_audio.adoc`), so nothing on the
//! link says the touch ended; with LINK CUE off the player stops sending,
//! so turned on again, it is ours.
//!
//! A DJM-2000nexus is a mixer that has no LINK CUE of its own: one runs
//! it only with a modified firmware, which lets go of a player once its
//! audio stops and then takes "go on" from whoever sends it. So while we
//! play and a player has its cue, we go on sending it ours: "go on" from a
//! source not elected takes nothing from the player while it is touched,
//! and is what the mixer picks up once the touch is let go.

use std::io;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use parking_lot::{Mutex, RwLock};
use rbl_prolink::cue::{self, CueAudio, CueRequest, CueTiming, CUE_FRAMES};

/// A mixer not heard for this long is gone, and another may be answered.
const MIXER_GONE: Duration = Duration::from_secs(1);
/// After this long without sending, the next packet takes over again.
/// Longer than a mixer goes without asking while it holds enough: the
/// DJM-A9, its 70 ms of silence queued as its LINK CUE starts, asks
/// nothing for 58 ms.
const PAUSE: Duration = Duration::from_millis(150);
/// Audio sent this recently counts as "sending".
const SENDING: Duration = Duration::from_millis(100);
/// How long the service waits on its socket before looking at its stop flag.
const POLL: Duration = Duration::from_millis(100);

/// Where the audio comes from: the app's playback.
pub trait CueSource: Send + Sync {
    /// Whether there is anything to hear: a deck or the preview playing.
    fn playing(&self) -> bool;
    /// The next 336 frames, 48 kHz, interleaved stereo. Called once per
    /// timing answered, so the mixer's clock paces the playback.
    fn take(&self, pcm: &mut [i16; CUE_FRAMES * 2]);
}

/// What the app shows about LINK CUE.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CueState {
    /// The mixer answered, by number, while it is heard.
    pub mixer: Option<u8>,
    pub mixer_name: String,
    /// Its LINK CUE button.
    pub on: bool,
    /// The source it elected last, 0 none.
    pub source: u8,
    /// That source is us.
    pub ours: bool,
    /// We sent it audio in the last 100 ms.
    pub sending: bool,
}

/// The decisions, with no socket and the clock passed in.
#[derive(Debug, Default)]
struct Decider {
    playing: bool,
    /// Take over at the next timing.
    claim: bool,
    mixer: Option<Ipv4Addr>,
    heard: Option<Instant>,
    last: Option<CueTiming>,
    number: u8,
    sent: Option<Instant>,
    answered: u32,
    /// The mixer's LINK CUE button, at the last timing.
    was_on: bool,
}

impl Decider {
    /// What to answer timing `t` from `from` with, where we are `number`
    /// and playback is `playing`; `None` sends nothing.
    fn answer(
        &mut self,
        from: Ipv4Addr,
        number: u8,
        t: &CueTiming,
        now: Instant,
        playing: bool,
    ) -> Option<CueRequest> {
        let known = self.heard.is_some_and(|at| now.duration_since(at) < MIXER_GONE);
        if known && self.mixer != Some(from) {
            // Another mixer while ours is there: one at a time.
            return None;
        }
        if playing && !self.playing {
            self.claim = true;
        }
        if t.on && !self.was_on && known && self.last.is_some() {
            // LINK CUE turned on again: a player that had the cue let it go.
            self.claim = true;
        }
        self.was_on = t.on;
        self.playing = playing;
        if !known {
            // A mixer heard first, or again: asked for the cue while
            // something plays.
            self.mixer = Some(from);
            self.sent = None;
            self.claim = playing;
        }
        self.heard = Some(now);
        self.last = Some(t.clone());
        self.number = number;

        let request = if !playing {
            self.claim = false;
            None
        } else if self.claim || t.source == 0 {
            Some(CueRequest::TakeOver)
        } else if t.source == number && t.on {
            let flowing = self.sent.is_some_and(|at| now.duration_since(at) < PAUSE)
                && t.counter == self.answered.wrapping_add(1);
            Some(if flowing { CueRequest::GoOn } else { CueRequest::TakeOver })
        } else if t.on && takes_go_on_back(&t.name) {
            // A player has the cue: offered, ours again when it lets go.
            Some(CueRequest::GoOn)
        } else {
            None
        };
        if request.is_some() {
            self.sent = Some(now);
            self.answered = t.counter;
            self.claim = false;
        }
        request
    }

    fn state(&self, now: Instant) -> CueState {
        let heard = self.heard.is_some_and(|at| now.duration_since(at) < MIXER_GONE);
        match (&self.last, heard) {
            (Some(t), true) => CueState {
                mixer: Some(t.mixer),
                mixer_name: t.name.clone(),
                on: t.on,
                source: t.source,
                ours: t.source != 0 && t.source == self.number,
                sending: self.sent.is_some_and(|at| now.duration_since(at) < SENDING),
            },
            _ => CueState::default(),
        }
    }
}

/// Whether a mixer, by its name, takes "go on" from a source it has not
/// elected once its own source let go: a DJM-2000nexus, whose LINK CUE is
/// a modified firmware's.
fn takes_go_on_back(mixer: &str) -> bool {
    mixer.starts_with("DJM-2000")
}

/// LINK CUE's shared state: the source of audio and the decisions. Lives
/// as long as the app and outlives link sessions, so the app can hand it a
/// source once.
#[derive(Default)]
pub struct LinkCue {
    decider: Mutex<Decider>,
    source: RwLock<Option<Arc<dyn CueSource>>>,
}

impl LinkCue {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// Where the audio comes from; `None` answers nothing.
    pub fn set_source(&self, source: Option<Arc<dyn CueSource>>) {
        *self.source.write() = source;
    }

    pub fn state(&self) -> CueState {
        self.decider.lock().state(Instant::now())
    }

    /// The audio packet answering `t`, written into `out`; false to send
    /// nothing.
    fn answer_into(&self, from: Ipv4Addr, number: u8, name: &str, t: &CueTiming, out: &mut Vec<u8>, pcm: &mut [i16; CUE_FRAMES * 2]) -> bool {
        let source = self.source.read().clone();
        let playing = source.as_ref().is_some_and(|s| s.playing());
        let Some(request) = self.decider.lock().answer(from, number, t, Instant::now(), playing) else {
            return false;
        };
        if let Some(source) = source {
            source.take(pcm);
        } else {
            pcm.fill(0);
        }
        let packet = CueAudio {
            name: name.to_owned(),
            number,
            request,
            counter: t.counter,
            pcm: Some(Box::new(*pcm)),
        };
        packet.encode_into(out);
        true
    }

    /// Forgets the mixer, when its session stops.
    fn forget(&self) {
        let mut decider = self.decider.lock();
        decider.heard = None;
        decider.sent = None;
    }
}

/// Who a session answers: a device on its link.
pub type KnownDevice = Arc<dyn Fn(Ipv4Addr) -> bool + Send + Sync>;

/// LINK CUE's port, bound for one link session.
pub struct CueService {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    port: u16,
    cue: Arc<LinkCue>,
}

impl CueService {
    /// Binds `port` on `address` and answers mixers at `mixer_port` (both
    /// 50004 on a real link). `number` is our device number, 0 until the
    /// join settles it; `known` says whether an address is a device on the
    /// link: nothing else is answered.
    pub fn start(
        cue: Arc<LinkCue>,
        address: Ipv4Addr,
        port: u16,
        mixer_port: u16,
        name: String,
        number: Arc<AtomicU8>,
        known: KnownDevice,
    ) -> io::Result<Self> {
        let socket = UdpSocket::bind(SocketAddrV4::new(address, port))?;
        socket.set_read_timeout(Some(POLL))?;
        let port = socket.local_addr()?.port();
        let stop = Arc::new(AtomicBool::new(false));
        let stopping = Arc::clone(&stop);
        let serving = Arc::clone(&cue);
        let thread = std::thread::Builder::new()
            .name("link-cue".to_owned())
            .spawn(move || serve(&socket, &serving, &stopping, mixer_port, &name, &number, &known))?;
        Ok(Self { stop, thread: Some(thread), port, cue })
    }

    pub const fn port(&self) -> u16 {
        self.port
    }

    pub fn stop(mut self) {
        self.shut();
    }

    fn shut(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        self.cue.forget();
    }
}

impl Drop for CueService {
    fn drop(&mut self) {
        self.shut();
    }
}

fn serve(
    socket: &UdpSocket,
    cue: &LinkCue,
    stop: &AtomicBool,
    mixer_port: u16,
    name: &str,
    number: &AtomicU8,
    known: &KnownDevice,
) {
    let mut buf = [0_u8; 2048];
    let mut out = Vec::with_capacity(cue::AUDIO_LEN);
    let mut pcm = [0_i16; CUE_FRAMES * 2];
    while !stop.load(Ordering::SeqCst) {
        let (len, from) = match socket.recv_from(&mut buf) {
            Ok(got) => got,
            Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut | io::ErrorKind::Interrupted) => continue,
            Err(_) => {
                // A port-unreachable bounced back on Windows, or the
                // interface going away: wait and look again.
                std::thread::sleep(POLL);
                continue;
            }
        };
        let SocketAddr::V4(from) = from else { continue };
        let packet = buf.get(..len).unwrap_or(&[]);
        let ours = number.load(Ordering::SeqCst);
        if ours == 0 || !known(*from.ip()) {
            continue;
        }
        if cue::cue_kind(packet) == Some(cue::KIND_TIMING) {
            let Ok(timing) = CueTiming::decode(packet) else { continue };
            if cue.answer_into(*from.ip(), ours, name, &timing, &mut out, &mut pcm) {
                // A lost answer is the next timing's to make up, 7 ms later.
                let _ = socket.send_to(&out, SocketAddrV4::new(*from.ip(), mixer_port));
            }
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    const MIXER: Ipv4Addr = Ipv4Addr::new(192, 168, 1, 33);

    fn timing(counter: u32, on: bool, source: u8) -> CueTiming {
        CueTiming { name: "DJM-A9".to_owned(), mixer: 33, counter, on, source }
    }

    #[test]
    fn nothing_is_sent_while_nothing_plays() {
        let mut d = Decider::default();
        let now = Instant::now();
        assert_eq!(d.answer(MIXER, 17, &timing(1, true, 0), now, false), None);
        assert_eq!(d.state(now).mixer, Some(33));
        assert!(!d.state(now).sending);
    }

    #[test]
    fn playback_takes_over_then_goes_on_while_elected() {
        let mut d = Decider::default();
        let t0 = Instant::now();
        assert_eq!(d.answer(MIXER, 17, &timing(1, true, 0), t0, true), Some(CueRequest::TakeOver));
        let t1 = t0 + Duration::from_millis(7);
        assert_eq!(d.answer(MIXER, 17, &timing(2, true, 17), t1, true), Some(CueRequest::GoOn));
        let t2 = t1 + Duration::from_millis(7);
        assert_eq!(d.answer(MIXER, 17, &timing(3, true, 17), t2, true), Some(CueRequest::GoOn));
        let state = d.state(t2);
        assert!(state.on && state.ours && state.sending);
    }

    #[test]
    fn a_mixer_holding_enough_is_no_pause() {
        let mut d = Decider::default();
        let t0 = Instant::now();
        d.answer(MIXER, 17, &timing(1, true, 0), t0, true);
        // 58 ms without asking, then the next counter: go on.
        let t1 = t0 + Duration::from_millis(58);
        assert_eq!(d.answer(MIXER, 17, &timing(2, true, 17), t1, true), Some(CueRequest::GoOn));
    }

    #[test]
    fn a_timing_left_unanswered_takes_over_again() {
        let mut d = Decider::default();
        let t0 = Instant::now();
        d.answer(MIXER, 17, &timing(1, true, 0), t0, true);
        // LINK CUE off: nothing sent.
        assert_eq!(d.answer(MIXER, 17, &timing(2, false, 17), t0 + Duration::from_millis(7), true), None);
        // On again: the counter skipped one, so take over.
        assert_eq!(
            d.answer(MIXER, 17, &timing(3, true, 17), t0 + Duration::from_millis(14), true),
            Some(CueRequest::TakeOver)
        );
    }

    #[test]
    fn a_player_that_took_the_cue_keeps_it_until_playback_starts_again() {
        let mut d = Decider::default();
        let t0 = Instant::now();
        d.answer(MIXER, 17, &timing(1, true, 0), t0, true);
        // A CDJ-3000 (player 2) touched its waveform.
        assert_eq!(d.answer(MIXER, 17, &timing(2, true, 2), t0 + Duration::from_millis(7), true), None);
        assert_eq!(d.answer(MIXER, 17, &timing(3, true, 2), t0 + Duration::from_millis(14), true), None);
        // Paused, then played again: ours once more.
        assert_eq!(d.answer(MIXER, 17, &timing(4, true, 2), t0 + Duration::from_millis(21), false), None);
        assert_eq!(
            d.answer(MIXER, 17, &timing(5, true, 2), t0 + Duration::from_millis(28), true),
            Some(CueRequest::TakeOver)
        );
    }

    #[test]
    fn link_cue_turned_off_and_on_takes_the_cue_back_from_a_player() {
        let mut d = Decider::default();
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        d.answer(MIXER, 17, &timing(1, true, 0), t0, true);
        // A CDJ-3000 (player 2) touched its waveform, then let it go: the
        // mixer still names it.
        assert_eq!(d.answer(MIXER, 17, &timing(2, true, 2), at(7), true), None);
        assert_eq!(d.answer(MIXER, 17, &timing(3, true, 2), at(14), true), None);
        // LINK CUE off, then on again: ours.
        assert_eq!(d.answer(MIXER, 17, &timing(4, false, 2), at(21), true), None);
        assert_eq!(d.answer(MIXER, 17, &timing(5, true, 2), at(28), true), Some(CueRequest::TakeOver));
        assert_eq!(d.answer(MIXER, 17, &timing(6, true, 17), at(35), true), Some(CueRequest::GoOn));
    }

    #[test]
    fn a_djm_2000_is_offered_our_audio_while_a_player_has_the_cue() {
        let mut d = Decider::default();
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let djm = |counter: u32, on: bool, source: u8| CueTiming {
            name: "DJM-2000nexus".to_owned(),
            mixer: 33,
            counter,
            on,
            source,
        };
        assert_eq!(d.answer(MIXER, 17, &djm(1, true, 0), t0, true), Some(CueRequest::TakeOver));
        // A CDJ-3000 touched: never taken from, only offered "go on".
        assert_eq!(d.answer(MIXER, 17, &djm(2, true, 2), at(7), true), Some(CueRequest::GoOn));
        assert_eq!(d.answer(MIXER, 17, &djm(3, true, 2), at(14), true), Some(CueRequest::GoOn));
        // Let go: the mixer named us again, and we go on.
        assert_eq!(d.answer(MIXER, 17, &djm(4, true, 17), at(21), true), Some(CueRequest::GoOn));
        // LINK CUE off, or nothing playing: nothing.
        assert_eq!(d.answer(MIXER, 17, &djm(5, false, 2), at(28), true), None);
        assert_eq!(d.answer(MIXER, 17, &djm(6, true, 2), at(35), false), None);
    }

    #[test]
    fn link_cue_turned_on_while_nothing_plays_takes_nothing() {
        let mut d = Decider::default();
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        d.answer(MIXER, 17, &timing(1, true, 2), t0, false);
        d.answer(MIXER, 17, &timing(2, false, 2), at(7), false);
        assert_eq!(d.answer(MIXER, 17, &timing(3, true, 2), at(14), false), None);
        // Still the player's: nothing played since.
        assert_eq!(d.answer(MIXER, 17, &timing(4, true, 2), at(21), false), None);
    }

    #[test]
    fn one_mixer_at_a_time() {
        let mut d = Decider::default();
        let t0 = Instant::now();
        d.answer(MIXER, 17, &timing(1, true, 0), t0, true);
        let other = Ipv4Addr::new(192, 168, 1, 34);
        assert_eq!(d.answer(other, 17, &timing(9, true, 0), t0 + Duration::from_millis(1), true), None);
        // Once the first has been silent for a second, the other is answered.
        assert_eq!(
            d.answer(other, 17, &timing(10, true, 0), t0 + Duration::from_millis(1100), true),
            Some(CueRequest::TakeOver)
        );
    }

    struct Tone;
    impl CueSource for Tone {
        fn playing(&self) -> bool {
            true
        }
        fn take(&self, pcm: &mut [i16; CUE_FRAMES * 2]) {
            pcm.fill(1000);
        }
    }

    #[test]
    fn the_service_answers_a_mixer_on_the_link_and_nobody_else() {
        let cue = LinkCue::new();
        cue.set_source(Some(Arc::new(Tone)));
        let mixer = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        mixer.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        let mixer_port = mixer.local_addr().unwrap().port();
        let allowed = Arc::new(AtomicBool::new(false));
        let gate = Arc::clone(&allowed);
        let service = CueService::start(
            Arc::clone(&cue),
            Ipv4Addr::LOCALHOST,
            0,
            mixer_port,
            "rekordbox".to_owned(),
            Arc::new(AtomicU8::new(17)),
            Arc::new(move |_| gate.load(Ordering::SeqCst)),
        )
        .unwrap();
        let to = (Ipv4Addr::LOCALHOST, service.port());

        // Not on the link: no answer.
        mixer.send_to(&timing(1, true, 0).encode(), to).unwrap();
        mixer.set_read_timeout(Some(Duration::from_millis(300))).unwrap();
        let mut buf = [0_u8; 2048];
        assert!(mixer.recv_from(&mut buf).is_err());

        allowed.store(true, Ordering::SeqCst);
        mixer.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        mixer.send_to(&timing(2, true, 0).encode(), to).unwrap();
        let (len, _) = mixer.recv_from(&mut buf).unwrap();
        let audio = CueAudio::decode(&buf[..len]).unwrap();
        assert_eq!(audio.number, 17);
        assert_eq!(audio.request, CueRequest::TakeOver);
        assert_eq!(audio.counter, 2);
        assert!(audio.pcm.unwrap().iter().all(|&s| s == 1000));

        mixer.send_to(&timing(3, true, 17).encode(), to).unwrap();
        let (len, _) = mixer.recv_from(&mut buf).unwrap();
        let audio = CueAudio::decode(&buf[..len]).unwrap();
        assert_eq!(audio.request, CueRequest::GoOn);
        assert_eq!(audio.counter, 3);
        assert!(cue.state().ours);

        service.stop();
        assert_eq!(cue.state(), CueState::default());
    }
}
