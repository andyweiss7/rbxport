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
//! keeps it until our playback starts again: we do not fight a DJ cueing
//! on a deck.
//!
//! **Touch relay** (experimental): a mixer older than the DJM-900NXS2 (the
//! DJM-2000, the DJM-900NXS) takes audio from computers but never sends a
//! CDJ-3000 the timing that lets it stream its Touch Cue and Touch Preview.
//! With the relay on, each timing our mixer sends us is passed on to every
//! CDJ-3000 on the link, in the mixer's name and with its LINK CUE flag,
//! and we play the mixer's part for them (Deep Symmetry's
//! `touch_audio.adoc`): a player that asks to engage or take over is
//! elected and handed the cue, and the audio it sends back goes out to the
//! mixer as ours, ahead of our own playback, while the player sends sound.

use std::collections::VecDeque;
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
/// A relayed player is heard while it sent sound this recently: a touch
/// that lifts leaves it sending silence for as long as it is elected.
const TOUCH_HELD: Duration = Duration::from_millis(200);
/// The relayed audio kept ahead at most, in packets (7 ms each).
const TOUCH_BACKLOG: usize = 8;
/// Until a player answers, the relay switches the DJM-A9's number this
/// often.
const IDENTITY_TRY: Duration = Duration::from_secs(15);
/// The numbers the relay's DJM-A9 tries, in turn: one beside the real
/// mixer's, then the mixers' own 33.
const POSES: [u8; 2] = [34, 33];
/// The name timing goes out under while the relay poses as a mixer.
const POSE_NAME: &str = "DJM-A9";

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
    /// The CDJ whose touch cue we relay to it now, 0 none.
    pub touch: u8,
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
                touch: 0,
            },
            _ => CueState::default(),
        }
    }
}

/// LINK CUE's shared state: the source of audio and the decisions. Lives
/// as long as the app and outlives link sessions, so the app can hand it a
/// source once.
#[derive(Default)]
pub struct LinkCue {
    decider: Mutex<Decider>,
    source: RwLock<Option<Arc<dyn CueSource>>>,
    relay_on: AtomicBool,
    relay: Mutex<Relay>,
}

/// The players a session relays timing to, by number and address: the
/// CDJ-3000s on its link.
pub type TouchPlayers = Arc<dyn Fn() -> Vec<(u8, Ipv4Addr)> + Send + Sync>;

/// Tells the link which DJM-A9 number to announce; 0 for none.
pub type PoseAs = Arc<dyn Fn(u8) + Send + Sync>;

/// The mixer's part towards the CDJ-3000s, for the touch relay.
#[derive(Debug, Default)]
struct Relay {
    /// Our own timing counter towards the players.
    counter: u32,
    /// The player elected, 0 none.
    elected: u8,
    /// Its audio, waiting for the mixer to ask.
    queue: VecDeque<i16>,
    /// When it last sent sound.
    sounded: Option<Instant>,
    /// Players heard at least once, for the log.
    seen: u8,
    /// Players sent a timing at least once, for the log.
    told: u8,
    /// Which of `POSES` the DJM-A9 we pose as has now. A CDJ-3000 ignores
    /// timing from a computer; until one answers, the numbers are tried in
    /// turn, and the one answered is kept.
    try_at: usize,
    since: Option<Instant>,
    answered: bool,
}

impl Relay {
    /// The timing to send the players for the mixer's `t`, where we are
    /// `us` on the link.
    fn timing(&mut self, t: &CueTiming, us: (&str, u8), now: Instant) -> CueTiming {
        if !self.answered {
            match self.since {
                None => self.since = Some(now),
                Some(at) if now.duration_since(at) >= IDENTITY_TRY => {
                    self.try_at = (self.try_at + 1) % POSES.len();
                    self.since = Some(now);
                    tracing::info!(number = self.pose(), "touch relay: no player answered; the DJM-A9 tries another number");
                }
                Some(_) => {}
            }
        }
        self.counter = self.counter.wrapping_add(1);
        let (name, mixer) = self.identity(t, us);
        CueTiming { name, mixer, counter: self.counter, on: t.on, source: self.elected }
    }

    /// The name and number the players are spoken to in: the DJM-A9's.
    fn identity(&self, _t: &CueTiming, _us: (&str, u8)) -> (String, u8) {
        (POSE_NAME.to_owned(), self.pose())
    }

    /// The DJM-A9's number now.
    fn pose(&self) -> u8 {
        POSES.get(self.try_at).copied().unwrap_or(POSES[0])
    }

    /// Takes a player's audio packet; returns true when it is newly elected
    /// and must be handed the cue.
    fn audio(&mut self, a: &CueAudio, now: Instant) -> bool {
        if !self.answered {
            self.answered = true;
            tracing::info!(number = self.pose(), "touch relay: a player answers the DJM-A9; keeping its number");
        }
        let mut handed = false;
        if a.number != self.elected && matches!(a.request, CueRequest::Engage | CueRequest::TakeOver) {
            self.elected = a.number;
            self.queue.clear();
            self.sounded = None;
            handed = true;
        }
        if a.number != self.elected {
            return handed;
        }
        if let Some(pcm) = &a.pcm {
            if pcm.iter().any(|&s| s != 0) {
                self.sounded = Some(now);
            }
            self.queue.extend(pcm.iter());
            let most = TOUCH_BACKLOG * CUE_FRAMES * 2;
            if self.queue.len() > most {
                let drop = self.queue.len() - most;
                self.queue.drain(..drop);
            }
        }
        handed
    }

    fn sounding(&self, now: Instant) -> bool {
        self.elected != 0 && self.sounded.is_some_and(|at| now.duration_since(at) < TOUCH_HELD)
    }

    /// The next 7 ms of the player's audio, silence where it fell short.
    fn take(&mut self, pcm: &mut [i16; CUE_FRAMES * 2]) {
        for sample in pcm.iter_mut() {
            *sample = self.queue.pop_front().unwrap_or(0);
        }
    }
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
        let now = Instant::now();
        let mut state = self.decider.lock().state(now);
        let relay = self.relay.lock();
        if relay.sounding(now) {
            state.touch = relay.elected;
        }
        state
    }

    /// Relays the CDJ-3000s' touch cue to a mixer that cannot take it.
    pub fn set_touch_relay(&self, on: bool) {
        self.relay_on.store(on, Ordering::SeqCst);
        if !on {
            *self.relay.lock() = Relay::default();
        }
    }

    pub fn touch_relay(&self) -> bool {
        self.relay_on.load(Ordering::SeqCst)
    }

    /// The audio packet answering `t`, written into `out`; false to send
    /// nothing.
    fn answer_into(&self, from: Ipv4Addr, number: u8, name: &str, t: &CueTiming, out: &mut Vec<u8>, pcm: &mut [i16; CUE_FRAMES * 2]) -> bool {
        let now = Instant::now();
        let source = self.source.read().clone();
        let touching = self.touch_relay() && self.relay.lock().sounding(now);
        let playing = touching || source.as_ref().is_some_and(|s| s.playing());
        let Some(request) = self.decider.lock().answer(from, number, t, now, playing) else {
            return false;
        };
        if touching {
            self.relay.lock().take(pcm);
        } else if let Some(source) = source {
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
        *self.relay.lock() = Relay::default();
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
    /// link: nothing else is answered; `touch_players` lists the CDJ-3000s
    /// the touch relay passes timing to.
    #[allow(clippy::too_many_arguments, reason = "one call site, each argument a different fact of the link")]
    pub fn start(
        cue: Arc<LinkCue>,
        address: Ipv4Addr,
        port: u16,
        mixer_port: u16,
        name: String,
        number: Arc<AtomicU8>,
        known: KnownDevice,
        touch_players: TouchPlayers,
        pose_as: PoseAs,
    ) -> io::Result<Self> {
        let socket = UdpSocket::bind(SocketAddrV4::new(address, port))?;
        socket.set_read_timeout(Some(POLL))?;
        let port = socket.local_addr()?.port();
        let stop = Arc::new(AtomicBool::new(false));
        let stopping = Arc::clone(&stop);
        let serving = Arc::clone(&cue);
        let thread = std::thread::Builder::new()
            .name("link-cue".to_owned())
            .spawn(move || {
                let link = Link { mixer_port, name: &name, number: &number, known: &known, touch_players: &touch_players, pose_as: &pose_as };
                serve(&socket, &serving, &stopping, &link);
                (pose_as)(0);
            })?;
        tracing::info!(%address, port, "LINK CUE listening");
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

/// What a session's thread knows of its link.
struct Link<'a> {
    mixer_port: u16,
    name: &'a str,
    number: &'a AtomicU8,
    known: &'a KnownDevice,
    touch_players: &'a TouchPlayers,
    pose_as: &'a PoseAs,
}

fn serve(socket: &UdpSocket, cue: &LinkCue, stop: &AtomicBool, link: &Link<'_>) {
    let mut buf = [0_u8; 2048];
    let mut out = Vec::with_capacity(cue::AUDIO_LEN);
    let mut pcm = [0_i16; CUE_FRAMES * 2];
    let mut mixer: Option<Ipv4Addr> = None;
    let mut last_timing: Option<CueTiming> = None;
    let mut logged: Vec<(Ipv4Addr, Option<u8>)> = Vec::new();
    while !stop.load(Ordering::SeqCst) {
        let (len, from) = match socket.recv_from(&mut buf) {
            Ok(got) => got,
            Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut | io::ErrorKind::Interrupted) => continue,
            Err(e) => {
                // A port-unreachable bounced back on Windows, or the
                // interface going away: wait and look again.
                tracing::debug!(error = %e, "LINK CUE receive failed");
                std::thread::sleep(POLL);
                continue;
            }
        };
        let SocketAddr::V4(from) = from else { continue };
        let packet = buf.get(..len).unwrap_or(&[]);
        let ours = link.number.load(Ordering::SeqCst);
        if !cue.touch_relay() {
            (link.pose_as)(0);
        }
        let kind = cue::cue_kind(packet);
        if cue.touch_relay() && mixer != Some(*from.ip()) && kind != Some(cue::KIND_TIMING) && logged.len() < 64 && !logged.contains(&(*from.ip(), kind)) {
            // Anything but the mixer's timing, once per sender and kind:
            // what a CDJ-3000 sends us, if anything, while the relay is new.
            logged.push((*from.ip(), kind));
            tracing::info!(from = %from, len, kind = ?kind.map(|k| format!("{k:#04x}")), known = (link.known)(*from.ip()), head = %hex_head(packet), "touch relay: packet on the LINK CUE port");
        }
        if ours == 0 || !(link.known)(*from.ip()) {
            continue;
        }
        match kind {
            Some(cue::KIND_TIMING) => {
                let Ok(timing) = CueTiming::decode(packet) else { continue };
                if cue.answer_into(*from.ip(), ours, link.name, &timing, &mut out, &mut pcm) {
                    let to = SocketAddrV4::new(*from.ip(), link.mixer_port);
                    if let Err(e) = socket.send_to(&out, to) {
                        tracing::debug!(error = %e, %to, "LINK CUE send failed");
                    }
                }
                if cue.touch_relay() && cue.state().mixer == Some(timing.mixer) {
                    mixer = Some(*from.ip());
                    relay_timing(socket, cue, link, &timing, ours);
                    last_timing = Some(timing);
                }
            }
            Some(cue::KIND_AUDIO) if cue.touch_relay() && mixer.is_some_and(|m| m != *from.ip()) => {
                let Ok(audio) = CueAudio::decode(packet) else { continue };
                let handed = {
                    let mut relay = cue.relay.lock();
                    if audio.number < 8 && relay.seen & (1 << audio.number) == 0 {
                        relay.seen |= 1 << audio.number;
                        tracing::info!(player = audio.number, from = %from.ip(), request = ?audio.request, "touch relay: first audio from a player");
                    }
                    relay.audio(&audio, Instant::now())
                };
                if handed {
                    tracing::info!(player = audio.number, "touch relay: player elected, handing it the cue");
                    let to = SocketAddrV4::new(*from.ip(), link.mixer_port);
                    let (name, number) = last_timing
                        .as_ref()
                        .map(|t| cue.relay.lock().identity(t, (link.name, ours)))
                        .unwrap_or_default();
                    let handover = cue::encode_handover(&name, number);
                    if let Err(e) = socket.send_to(&handover, to) {
                        tracing::debug!(error = %e, %to, "touch relay: handover failed");
                    }
                }
            }
            Some(cue::KIND_HANDOVER) => {
                if let Ok(mixer) = cue::decode_handover(packet) {
                    tracing::debug!(mixer, "LINK CUE handed to us");
                }
            }
            _ => {}
        }
    }
}

/// The first bytes of a packet, for the log.
fn hex_head(packet: &[u8]) -> String {
    packet.iter().take(0x30).map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(" ")
}

/// Passes the mixer's timing `t` on to every CDJ-3000 on the link.
fn relay_timing(socket: &UdpSocket, cue: &LinkCue, link: &Link<'_>, t: &CueTiming, ours: u8) {
    let players = (link.touch_players)();
    if players.is_empty() {
        return;
    }
    let packet = {
        let mut relay = cue.relay.lock();
        for &(number, address) in &players {
            if number < 8 && relay.told & (1 << number) == 0 {
                relay.told |= 1 << number;
                tracing::info!(player = number, %address, mixer = t.mixer, "touch relay: passing the mixer's timing to a CDJ-3000");
            }
        }
        let packet = relay.timing(t, (link.name, ours), Instant::now()).encode();
        (link.pose_as)(relay.pose());
        packet
    };
    for (_, address) in players {
        let to = SocketAddrV4::new(address, link.mixer_port);
        if let Err(e) = socket.send_to(&packet, to) {
            tracing::debug!(error = %e, %to, "touch relay: timing failed");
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
            Arc::new(Vec::new),
            Arc::new(|_| {}),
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

    fn player_audio(number: u8, request: CueRequest, counter: u32, level: i16) -> CueAudio {
        CueAudio {
            name: "CDJ-3000".to_owned(),
            number,
            request,
            counter,
            pcm: Some(Box::new([level; CUE_FRAMES * 2])),
        }
    }

    #[test]
    fn the_relay_elects_a_touching_player_and_queues_its_audio() {
        let mut r = Relay::default();
        let now = Instant::now();
        let t = r.timing(&timing(41, true, 17), ("rekordbox", 17), now);
        assert_eq!((t.name.as_str(), t.mixer, t.counter, t.on, t.source), ("DJM-A9", 34, 1, true, 0));
        // A touch starts: engage, silent.
        assert!(r.audio(&player_audio(2, CueRequest::Engage, 1, 0), now));
        assert_eq!(r.timing(&timing(42, true, 17), ("rekordbox", 17), now).source, 2);
        assert!(!r.sounding(now), "silence is not a touch yet");
        assert!(!r.audio(&player_audio(2, CueRequest::GoOn, 2, 500), now));
        assert!(r.sounding(now));
        let mut pcm = [0_i16; CUE_FRAMES * 2];
        r.take(&mut pcm);
        // The engage's silence first, then the sound.
        assert!(pcm.iter().all(|&s| s == 0));
        r.take(&mut pcm);
        assert!(pcm.iter().all(|&s| s == 500));
        r.take(&mut pcm);
        assert!(pcm.iter().all(|&s| s == 0), "dry: silence");
        // Lifted: silence for a while, then no longer heard.
        r.audio(&player_audio(2, CueRequest::GoOn, 3, 0), now + Duration::from_millis(100));
        assert!(r.sounding(now + Duration::from_millis(150)));
        assert!(!r.sounding(now + Duration::from_millis(250)));
        // Another player's go-on is ignored; its take-over elects it.
        assert!(!r.audio(&player_audio(3, CueRequest::GoOn, 1, 700), now));
        assert!(r.audio(&player_audio(3, CueRequest::TakeOver, 1, 700), now));
        assert_eq!(r.elected, 3);
    }

    #[test]
    fn the_relay_poses_as_a_djm_a9_trying_its_numbers_until_a_player_answers() {
        let mut r = Relay::default();
        let t0 = Instant::now();
        let us = ("rekordbox", 17);
        let first = r.timing(&timing(1, true, 0), us, t0);
        assert_eq!((first.name.as_str(), first.mixer), ("DJM-A9", 34));
        assert_eq!(r.timing(&timing(2, true, 0), us, t0 + IDENTITY_TRY).mixer, 33);
        r.audio(&player_audio(2, CueRequest::Engage, 3, 0), t0 + IDENTITY_TRY);
        // Answered: kept, however long.
        assert_eq!(r.timing(&timing(4, true, 0), us, t0 + Duration::from_secs(120)).mixer, 33);
        let (name, number) = r.identity(&timing(5, true, 0), us);
        assert_eq!((name.as_str(), number), ("DJM-A9", 33));
    }

    #[test]
    fn the_relay_keeps_a_short_backlog() {
        let mut r = Relay::default();
        let now = Instant::now();
        r.audio(&player_audio(2, CueRequest::Engage, 0, 0), now);
        for n in 1..=20 {
            r.audio(&player_audio(2, CueRequest::GoOn, n, 100), now);
        }
        assert_eq!(r.queue.len(), TOUCH_BACKLOG * CUE_FRAMES * 2);
    }

    /// A mixer on 127.0.0.1 and a CDJ-3000 on 127.0.0.2, as Linux routes
    /// the whole of 127/8 to loopback.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_service_relays_a_cdj_touch_to_the_mixer() {
        let cue = LinkCue::new();
        cue.set_touch_relay(true);
        let mixer = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        mixer.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        let port = mixer.local_addr().unwrap().port();
        let cdj_ip = Ipv4Addr::new(127, 0, 0, 2);
        let cdj = UdpSocket::bind((cdj_ip, port)).unwrap();
        cdj.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        let service = CueService::start(
            Arc::clone(&cue),
            Ipv4Addr::LOCALHOST,
            0,
            port,
            "rekordbox".to_owned(),
            Arc::new(AtomicU8::new(17)),
            Arc::new(|_| true),
            Arc::new(move || vec![(2, cdj_ip)]),
            Arc::new(|_| {}),
        )
        .unwrap();
        let to = (Ipv4Addr::LOCALHOST, service.port());
        let mut buf = [0_u8; 2048];

        // Nothing plays: the mixer gets nothing, the CDJ its timing.
        mixer.send_to(&timing(1, true, 0).encode(), to).unwrap();
        let (len, _) = cdj.recv_from(&mut buf).unwrap();
        let relayed = CueTiming::decode(&buf[..len]).unwrap();
        assert_eq!((relayed.name.as_str(), relayed.mixer, relayed.on, relayed.source), ("DJM-A9", 34, true, 0));

        // The CDJ is touched: engage, then sound.
        cdj.send_to(&player_audio(2, CueRequest::Engage, relayed.counter, 0).encode(), to).unwrap();
        let (len, _) = cdj.recv_from(&mut buf).unwrap();
        assert_eq!(cue::decode_handover(&buf[..len]).unwrap(), 34);
        cdj.send_to(&player_audio(2, CueRequest::GoOn, relayed.counter, 900).encode(), to).unwrap();
        std::thread::sleep(Duration::from_millis(50));

        // The mixer's next timing takes the cue for the CDJ's sound.
        mixer.send_to(&timing(2, true, 0).encode(), to).unwrap();
        let (len, _) = mixer.recv_from(&mut buf).unwrap();
        let audio = CueAudio::decode(&buf[..len]).unwrap();
        assert_eq!((audio.number, audio.request), (17, CueRequest::TakeOver));
        mixer.send_to(&timing(3, true, 17).encode(), to).unwrap();
        let (len, _) = mixer.recv_from(&mut buf).unwrap();
        let audio = CueAudio::decode(&buf[..len]).unwrap();
        assert!(audio.pcm.unwrap().iter().all(|&s| s == 900));
        assert_eq!(cue.state().touch, 2);
        let (len, _) = cdj.recv_from(&mut buf).unwrap();
        assert_eq!(CueTiming::decode(&buf[..len]).unwrap().source, 2);

        service.stop();
    }
}
