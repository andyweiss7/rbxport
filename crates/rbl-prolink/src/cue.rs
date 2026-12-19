//! LINK CUE: a source's audio in a DJM's headphone cue (UDP 50004).
//!
//! What rekordbox's Link Monitor and a CDJ-3000's touch cue use. The mixer
//! sends each source it takes audio from a timing packet (`20`) about every
//! 7 ms; the source it has elected answers each with the next 7 ms of audio
//! (`1e`). A source asks to be elected in its audio packet, and the mixer
//! says it was with a handover (`1f`).
//!
//! Layouts from Deep Symmetry's `djl-analysis` (`touch_audio.adoc`: a
//! CDJ-3000 and a DJM-900NXS2 captured) and from cyanbox's reading of the
//! DJM-A9 (1.22) and DJM-900NXS (1.32) firmware (`docs/LINK.md`, "LINK
//! CUE"), which is also what says byte `0x24` of an audio packet is a
//! request. Not yet checked against a capture made for this crate.
//!
//! Every packet uses the status port's header: magic, kind at `0x0a`, the
//! name at `0x0b`, `01` at `0x1f`, a subtype at `0x20`, the sender's number
//! at `0x21` and a big-endian length at `0x22`.

use crate::{PacketError, Result, MAGIC, NAME_LEN};

/// The port all three packets travel on.
pub const PORT_CUE: u16 = 50_004;

/// An audio packet: a source's 7 ms, to the mixer.
pub const KIND_AUDIO: u8 = 0x1e;
/// A handover: the mixer tells a source it is elected.
pub const KIND_HANDOVER: u8 = 0x1f;
/// A timing packet: the mixer's clock.
pub const KIND_TIMING: u8 = 0x20;

/// Stereo frames in one audio packet: 7 ms at 48 kHz.
pub const CUE_FRAMES: usize = 336;
/// The audio's sample rate.
pub const CUE_SAMPLE_RATE: u32 = 48_000;
/// Every audio packet's size, with audio in it or not.
pub const AUDIO_LEN: usize = 0x56c;
/// The header an audio packet's length names when it carries no audio.
pub const AUDIO_HEADER_LEN: usize = 0x2c;
/// A timing packet's size.
pub const TIMING_LEN: usize = 0x2a;
/// A handover's size: the header alone.
pub const HANDOVER_LEN: usize = 0x24;

/// What an audio packet asks of the mixer (byte `0x24`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CueRequest {
    /// Keep playing what this source sends.
    GoOn,
    /// Touch audio engaged. From the source already elected, with LINK CUE
    /// on, the mixer stops it: a computer never sends this.
    Engage,
    /// Elect this source (or, from the elected one, go on).
    TakeOver,
}

impl CueRequest {
    pub const fn to_u8(self) -> u8 {
        match self {
            Self::GoOn => 0,
            Self::Engage => 1,
            Self::TakeOver => 2,
        }
    }

    pub const fn from_u8(value: u8) -> Option<Self> {
        match value {
            0 => Some(Self::GoOn),
            1 => Some(Self::Engage),
            2 => Some(Self::TakeOver),
            _ => None,
        }
    }
}

/// A timing packet (`20`, 0x2a bytes), from the mixer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CueTiming {
    pub name: String,
    /// The mixer's device number.
    pub mixer: u8,
    /// One more on every timing packet the mixer sends.
    pub counter: u32,
    /// Whether the mixer's LINK CUE button is on (byte `0x28`).
    pub on: bool,
    /// The source it elected last; 0 when none yet (byte `0x29`).
    pub source: u8,
}

/// An audio packet (`1e`, always 0x56c bytes), from a source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CueAudio {
    pub name: String,
    /// The source's device number.
    pub number: u8,
    pub request: CueRequest,
    /// The counter of the timing packet this answers.
    pub counter: u32,
    /// 336 interleaved stereo frames, or `None` for the header-only form.
    pub pcm: Option<Box<[i16; CUE_FRAMES * 2]>>,
}

fn write_header(out: &mut Vec<u8>, kind: u8, subtype: u8, name: &str, number: u8) {
    out.extend_from_slice(&MAGIC);
    out.push(kind);
    let mut padded = [0_u8; NAME_LEN];
    for (slot, byte) in padded.iter_mut().zip(name.as_bytes()) {
        *slot = *byte;
    }
    out.extend_from_slice(&padded);
    out.extend_from_slice(&[0x01, subtype, number, 0x00, 0x00]);
}

fn set_len(out: &mut [u8], len: usize) {
    let bytes = u16::try_from(len).unwrap_or(u16::MAX).to_be_bytes();
    if let Some(slot) = out.get_mut(0x22..0x24) {
        slot.copy_from_slice(&bytes);
    }
}

/// Checks the magic and the kind, and returns the name and sender's number.
fn read_header(packet: &[u8], kind: u8, min_len: usize) -> Result<(String, u8)> {
    if packet.len() < min_len {
        return Err(PacketError::TooShort(packet.len()));
    }
    if packet.get(0..10) != Some(&MAGIC) {
        return Err(PacketError::BadMagic);
    }
    let found = packet.get(0x0a).copied().unwrap_or(0);
    if found != kind {
        return Err(PacketError::WrongKind(found));
    }
    let raw = packet.get(0x0b..0x0b + NAME_LEN).unwrap_or(&[]);
    let end = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
    let name = String::from_utf8_lossy(raw.get(..end).unwrap_or(&[])).into_owned();
    Ok((name, packet.get(0x21).copied().unwrap_or(0)))
}

fn u32_at(packet: &[u8], at: usize) -> u32 {
    packet
        .get(at..at + 4)
        .and_then(|b| <[u8; 4]>::try_from(b).ok())
        .map_or(0, u32::from_be_bytes)
}

/// The kind of a port-50004 packet, if it is one.
pub fn cue_kind(packet: &[u8]) -> Option<u8> {
    if packet.get(0..10) != Some(&MAGIC) {
        return None;
    }
    packet.get(0x0a).copied()
}

impl CueTiming {
    pub fn decode(packet: &[u8]) -> Result<Self> {
        let (name, mixer) = read_header(packet, KIND_TIMING, TIMING_LEN)?;
        Ok(Self {
            name,
            mixer,
            counter: u32_at(packet, 0x24),
            on: packet.get(0x28).copied().unwrap_or(0) != 0,
            source: packet.get(0x29).copied().unwrap_or(0),
        })
    }

    /// What a mixer sends; for tests and the stand-in mixer.
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(TIMING_LEN);
        write_header(&mut out, KIND_TIMING, 0x00, &self.name, self.mixer);
        out.extend_from_slice(&self.counter.to_be_bytes());
        out.push(u8::from(self.on));
        out.push(self.source);
        set_len(&mut out, TIMING_LEN - HANDOVER_LEN);
        debug_assert_eq!(out.len(), TIMING_LEN);
        out
    }
}

/// Decodes a handover: the number of the mixer that elected us.
pub fn decode_handover(packet: &[u8]) -> Result<u8> {
    read_header(packet, KIND_HANDOVER, HANDOVER_LEN).map(|(_, mixer)| mixer)
}

/// A handover, as a mixer sends it.
pub fn encode_handover(name: &str, mixer: u8) -> Vec<u8> {
    let mut out = Vec::with_capacity(HANDOVER_LEN);
    write_header(&mut out, KIND_HANDOVER, 0x00, name, mixer);
    out
}

impl CueAudio {
    /// Writes the packet into `out`, which is cleared first: always 0x56c
    /// bytes, the samples little-endian. Byte `0x20` is `06`, as a
    /// CDJ-3000's is; the length at `0x22` says the whole packet with audio
    /// and the header alone without.
    pub fn encode_into(&self, out: &mut Vec<u8>) {
        out.clear();
        write_header(out, KIND_AUDIO, 0x06, &self.name, self.number);
        out.push(self.request.to_u8());
        out.extend_from_slice(&[0, 0, 0]);
        out.extend_from_slice(&self.counter.to_be_bytes());
        if let Some(pcm) = &self.pcm {
            for sample in pcm.as_slice() {
                out.extend_from_slice(&sample.to_le_bytes());
            }
            set_len(out, AUDIO_LEN);
        } else {
            out.resize(AUDIO_LEN, 0);
            set_len(out, AUDIO_HEADER_LEN);
        }
        debug_assert_eq!(out.len(), AUDIO_LEN);
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(AUDIO_LEN);
        self.encode_into(&mut out);
        out
    }

    pub fn decode(packet: &[u8]) -> Result<Self> {
        let (name, number) = read_header(packet, KIND_AUDIO, AUDIO_LEN)?;
        let raw = packet.get(0x24).copied().unwrap_or(0);
        let request = CueRequest::from_u8(raw).ok_or(PacketError::WrongSubtype(raw))?;
        let len = packet
            .get(0x22..0x24)
            .and_then(|b| <[u8; 2]>::try_from(b).ok())
            .map_or(0, u16::from_be_bytes);
        let pcm = (usize::from(len) == AUDIO_LEN).then(|| {
            let mut pcm = Box::new([0_i16; CUE_FRAMES * 2]);
            let data = packet.get(AUDIO_HEADER_LEN..AUDIO_LEN).unwrap_or(&[]);
            for (sample, bytes) in pcm.iter_mut().zip(data.chunks_exact(2)) {
                if let [lo, hi] = bytes {
                    *sample = i16::from_le_bytes([*lo, *hi]);
                }
            }
            pcm
        });
        Ok(Self { name, number, request, counter: u32_at(packet, 0x28), pcm })
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    #[test]
    fn a_timing_packet_has_the_documented_layout() {
        let timing = CueTiming { name: "DJM-A9".to_owned(), mixer: 33, counter: 0x0a73, on: true, source: 17 };
        let bytes = timing.encode();
        assert_eq!(bytes.len(), 0x2a);
        assert_eq!(&bytes[..10], &MAGIC);
        assert_eq!(bytes[0x0a], 0x20);
        assert_eq!(&bytes[0x0b..0x11], b"DJM-A9");
        assert_eq!(bytes[0x1f], 0x01);
        assert_eq!(bytes[0x20], 0x00);
        assert_eq!(bytes[0x21], 33);
        // len_r: the six bytes after it.
        assert_eq!(&bytes[0x22..0x24], &[0x00, 0x06]);
        assert_eq!(&bytes[0x24..0x28], &[0x00, 0x00, 0x0a, 0x73]);
        assert_eq!(bytes[0x28], 0x01);
        assert_eq!(bytes[0x29], 17);
        assert_eq!(CueTiming::decode(&bytes).unwrap(), timing);
    }

    #[test]
    fn an_audio_packet_is_always_0x56c_bytes() {
        let mut pcm = Box::new([0_i16; CUE_FRAMES * 2]);
        pcm[0] = 0x1234;
        pcm[1] = -2;
        let audio = CueAudio {
            name: "rekordbox".to_owned(),
            number: 17,
            request: CueRequest::TakeOver,
            counter: 0x0102_0304,
            pcm: Some(pcm),
        };
        let bytes = audio.encode();
        assert_eq!(bytes.len(), 0x56c);
        assert_eq!(bytes[0x0a], 0x1e);
        assert_eq!(bytes[0x20], 0x06);
        assert_eq!(bytes[0x21], 17);
        assert_eq!(&bytes[0x22..0x24], &[0x05, 0x6c]);
        assert_eq!(bytes[0x24], 2);
        assert_eq!(&bytes[0x25..0x28], &[0, 0, 0]);
        assert_eq!(&bytes[0x28..0x2c], &[1, 2, 3, 4]);
        // Little-endian samples from 0x2c.
        assert_eq!(&bytes[0x2c..0x30], &[0x34, 0x12, 0xfe, 0xff]);
        assert_eq!(CueAudio::decode(&bytes).unwrap(), audio);

        let silent = CueAudio { pcm: None, request: CueRequest::GoOn, ..audio };
        let bytes = silent.encode();
        assert_eq!(bytes.len(), 0x56c);
        assert_eq!(&bytes[0x22..0x24], &[0x00, 0x2c]);
        assert!(bytes[0x2c..].iter().all(|&b| b == 0));
        assert_eq!(CueAudio::decode(&bytes).unwrap(), silent);
    }

    #[test]
    fn a_handover_is_the_header_alone() {
        let bytes = encode_handover("DJM-900NXS2", 33);
        assert_eq!(bytes.len(), 0x24);
        assert_eq!(bytes[0x0a], 0x1f);
        assert_eq!(decode_handover(&bytes).unwrap(), 33);
    }

    #[test]
    fn short_or_foreign_packets_are_refused() {
        let timing = CueTiming { name: "DJM".to_owned(), mixer: 33, counter: 1, on: false, source: 0 }.encode();
        assert_eq!(CueTiming::decode(&timing[..0x29]), Err(PacketError::TooShort(0x29)));
        assert_eq!(CueAudio::decode(&timing), Err(PacketError::TooShort(0x2a)));
        let mut wrong = timing.clone();
        wrong[0] = 0;
        assert_eq!(CueTiming::decode(&wrong), Err(PacketError::BadMagic));
        assert_eq!(decode_handover(&timing), Err(PacketError::WrongKind(0x20)));
        assert_eq!(cue_kind(&timing), Some(0x20));
        assert_eq!(cue_kind(&wrong), None);
    }
}
