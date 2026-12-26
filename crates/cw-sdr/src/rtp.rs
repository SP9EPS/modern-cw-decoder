//! The RTP packets of one `radiod` (ka9q-radio) channel, without sockets and without a clock (FUNC1.3, SPEC §24a):
//! check of one datagram, sequencing by the RTP timestamp, conversion of `s16le` I/Q to frames.
//!
//! Every byte is untrusted: any local process can send to the group. Lengths are checked before they are used,
//! nothing here panics or grows with the content of a packet beyond [`MAX_PACKET`].

use crate::Frame;

/// Length of the fixed RTP header.
pub const HEADER_LEN: usize = 12;
/// Largest datagram accepted (bytes). `radiod` sends at most 1452; this leaves room for a jumbo frame.
pub const MAX_PACKET: usize = 9000;
/// Consecutive packets that follow each other before the stream jumps to them (about 25 ms at 72 kS/s).
pub const CONFIRM_PACKETS: u32 = 5;
/// Longest forward jump of the timestamp that counts as a gap of known length, in seconds of the channel.
pub const MAX_GAP_SECONDS: u32 = 60;

/// Why a datagram of the wanted channel (or one that cannot be told apart) is not used.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reject {
    /// Shorter than the header, or than the CSRC list or the extension it announces.
    Truncated,
    /// Longer than [`MAX_PACKET`].
    Oversize,
    /// Not RTP version 2.
    Version,
    /// A padding count of 0 or larger than what follows the header.
    Padding,
    /// The payload is empty or not a whole number of I/Q frames (4 bytes each).
    Payload,
}

/// The parts of a packet that are used.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Packet<'a> {
    /// Sequence number (16 bits, wraps).
    pub seq: u16,
    /// Timestamp in I/Q frames (32 bits, wraps).
    pub timestamp: u32,
    /// `s16le` I/Q: a multiple of 4 bytes, at least 4.
    pub payload: &'a [u8],
}

/// What [`parse`] found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Parsed<'a> {
    /// A packet of the wanted channel.
    Ours(Packet<'a>),
    /// A packet of another channel.
    Other,
    /// Not usable.
    Bad(Reject),
}

/// The SSRC `radiod` gives a channel with centre `center_hz`: the centre in kHz, rounded half to even (the rule of
/// `tools/recorder/cw_rec_capture_pcm.py`).
pub fn ssrc_for_center(center_hz: f64) -> u32 {
    // `as` saturates: a negative or not-a-number centre gives 0
    (center_hz / 1000.0).round_ties_even() as u32
}

/// Checks one datagram (RFC 3550: padding, CSRC list and header extension are taken into account). A packet of another
/// SSRC is set aside before anything beyond the fixed header is looked at. The payload type is not checked: `radiod`
/// numbers it by the sample rate, dynamically.
pub fn parse(data: &[u8], ssrc: u32) -> Parsed<'_> {
    if data.len() > MAX_PACKET {
        return Parsed::Bad(Reject::Oversize);
    }
    let Some((h, mut rest)) = data.split_first_chunk::<HEADER_LEN>() else {
        return Parsed::Bad(Reject::Truncated);
    };
    if h[0] >> 6 != 2 {
        return Parsed::Bad(Reject::Version);
    }
    if u32::from_be_bytes([h[8], h[9], h[10], h[11]]) != ssrc {
        return Parsed::Other;
    }
    let csrc = usize::from(h[0] & 0x0f) * 4;
    let Some(after) = rest.get(csrc..) else {
        return Parsed::Bad(Reject::Truncated);
    };
    rest = after;
    if h[0] & 0x10 != 0 {
        let Some((x, after)) = rest.split_first_chunk::<4>() else {
            return Parsed::Bad(Reject::Truncated);
        };
        let words = usize::from(u16::from_be_bytes([x[2], x[3]])) * 4;
        let Some(after) = after.get(words..) else {
            return Parsed::Bad(Reject::Truncated);
        };
        rest = after;
    }
    if h[0] & 0x20 != 0 {
        let pad = rest.last().map_or(0, |&n| usize::from(n));
        if pad == 0 || pad > rest.len() {
            return Parsed::Bad(Reject::Padding);
        }
        rest = &rest[..rest.len() - pad];
    }
    if rest.is_empty() || !rest.len().is_multiple_of(4) {
        return Parsed::Bad(Reject::Payload);
    }
    Parsed::Ours(Packet {
        seq: u16::from_be_bytes([h[2], h[3]]),
        timestamp: u32::from_be_bytes([h[4], h[5], h[6], h[7]]),
        payload: rest,
    })
}

/// Appends the frames of an `s16le` I/Q payload to `out` (full scale 32768). An incomplete last frame is left out.
pub fn frames_from_s16le(payload: &[u8], out: &mut Vec<Frame>) {
    out.extend(payload.as_chunks::<4>().0.iter().map(|c| {
        (
            f32::from(i16::from_le_bytes([c[0], c[1]])) / 32768.0,
            f32::from(i16::from_le_bytes([c[2], c[3]])) / 32768.0,
        )
    }));
}

/// What to do with a packet of the channel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// It follows the previous one: deliver its frames.
    Next,
    /// So many frames are missing before it: report the gap, then deliver.
    Gap(u64),
    /// The stream continues somewhere else (confirmed by [`CONFIRM_PACKETS`] packets): report a gap of unknown
    /// length, then deliver.
    Resync,
    /// Late, repeated or out of place: do not deliver.
    Drop,
}

#[derive(Clone, Copy, Debug)]
struct Run {
    seq: u16,
    timestamp: u32,
    packets: u32,
}

/// Orders the packets of one channel by their timestamp, which counts frames.
///
/// There is no reorder buffer: the capture from a real `radiod` shows that the order is kept for each SSRC (the
/// stream stays on the loopback interface). A packet that overtakes another one makes a gap, and the overtaken one is
/// dropped. A packet whose timestamp is behind, or more than [`MAX_GAP_SECONDS`] ahead, is dropped unless it is one of
/// [`CONFIRM_PACKETS`] in a row that follow each other (`radiod` restarted, or a single strange packet moved the
/// position): one packet can never move the stream to a place from which the true packets do not bring it back.
#[derive(Clone, Debug)]
pub struct Sequencer {
    max_gap: u32,
    expected: Option<u32>,
    run: Option<Run>,
}

impl Sequencer {
    /// A sequencer for a channel of `sample_rate` frames per second.
    pub fn new(sample_rate: u32) -> Self {
        Sequencer {
            max_gap: sample_rate
                .saturating_mul(MAX_GAP_SECONDS)
                .min(i32::MAX as u32),
            expected: None,
            run: None,
        }
    }

    /// Takes the header values of the next packet, which holds `frames` frames.
    pub fn push(&mut self, seq: u16, timestamp: u32, frames: u32) -> Step {
        let next = timestamp.wrapping_add(frames);
        let step = match self.expected {
            None => Step::Next,
            Some(e) => match timestamp.wrapping_sub(e) {
                0 => Step::Next,
                d if d <= self.max_gap => Step::Gap(u64::from(d)),
                _ => {
                    let packets = match self.run {
                        Some(r) if r.timestamp == timestamp && r.seq == seq => r.packets + 1,
                        _ => 1,
                    };
                    if packets < CONFIRM_PACKETS {
                        self.run = Some(Run {
                            seq: seq.wrapping_add(1),
                            timestamp: next,
                            packets,
                        });
                        return Step::Drop;
                    }
                    Step::Resync
                }
            },
        };
        self.expected = Some(next);
        self.run = None;
        step
    }
}

/// What happened to the datagrams given to a [`Depacketizer`]. Every datagram is counted in exactly one of
/// `delivered`, `other`, `truncated`, `oversize`, `bad_header`, `bad_payload` and `dropped`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RtpStats {
    /// All datagrams.
    pub packets: u64,
    /// Packets whose frames were delivered.
    pub delivered: u64,
    /// Packets of other channels.
    pub other: u64,
    /// Too short.
    pub truncated: u64,
    /// Too long.
    pub oversize: u64,
    /// Wrong version or padding.
    pub bad_header: u64,
    /// Payload that is not I/Q frames.
    pub bad_payload: u64,
    /// Late, repeated or out of place.
    pub dropped: u64,
    /// Gaps of known length.
    pub gaps: u64,
    /// Frames missing in those gaps.
    pub lost_frames: u64,
    /// Jumps to another place of the stream.
    pub resyncs: u64,
}

/// The frames of one accepted packet.
#[derive(Debug, PartialEq)]
pub struct Block<'a> {
    /// Frames missing before these (`Some(None)`: an unknown number); `None`: nothing is missing.
    pub gap: Option<Option<u64>>,
    /// The frames.
    pub frames: &'a [Frame],
}

/// Turns the datagrams of a group into the stream of one channel.
#[derive(Clone, Debug)]
pub struct Depacketizer {
    ssrc: u32,
    sequencer: Sequencer,
    stats: RtpStats,
    frames: Vec<Frame>,
}

impl Depacketizer {
    /// The channel with this SSRC and sample rate.
    pub fn new(ssrc: u32, sample_rate: u32) -> Self {
        Depacketizer {
            ssrc,
            sequencer: Sequencer::new(sample_rate),
            stats: RtpStats::default(),
            frames: Vec::with_capacity(MAX_PACKET / 4),
        }
    }

    /// The counters so far.
    pub fn stats(&self) -> RtpStats {
        self.stats
    }

    /// Takes one datagram; `Some` when it brings frames of the channel.
    pub fn push(&mut self, data: &[u8]) -> Option<Block<'_>> {
        let s = &mut self.stats;
        s.packets += 1;
        let packet = match parse(data, self.ssrc) {
            Parsed::Ours(p) => p,
            Parsed::Other => {
                s.other += 1;
                return None;
            }
            Parsed::Bad(r) => {
                match r {
                    Reject::Truncated => s.truncated += 1,
                    Reject::Oversize => s.oversize += 1,
                    Reject::Version | Reject::Padding => s.bad_header += 1,
                    Reject::Payload => s.bad_payload += 1,
                }
                return None;
            }
        };
        // at most MAX_PACKET / 4, so it fits
        let n = (packet.payload.len() / 4) as u32;
        let gap = match self.sequencer.push(packet.seq, packet.timestamp, n) {
            Step::Next => None,
            Step::Gap(lost) => {
                s.gaps += 1;
                s.lost_frames += lost;
                Some(Some(lost))
            }
            Step::Resync => {
                s.resyncs += 1;
                Some(None)
            }
            Step::Drop => {
                s.dropped += 1;
                return None;
            }
        };
        s.delivered += 1;
        self.frames.clear();
        frames_from_s16le(packet.payload, &mut self.frames);
        Some(Block {
            gap,
            frames: &self.frames,
        })
    }
}

#[cfg(test)]
mod tests {
    // a failed unwrap or panic is a failed test
    #![allow(clippy::unwrap_used, clippy::panic)]

    use super::*;
    use cw_core::rng::Rng;

    fn packet(ssrc: u32, seq: u16, ts: u32, payload: &[u8]) -> Vec<u8> {
        let mut p = vec![0x80, 78];
        p.extend_from_slice(&seq.to_be_bytes());
        p.extend_from_slice(&ts.to_be_bytes());
        p.extend_from_slice(&ssrc.to_be_bytes());
        p.extend_from_slice(payload);
        p
    }

    #[test]
    fn ssrc_rule_matches_the_recorder() {
        for (hz, ssrc) in [
            (1_825_000.0, 1825),
            (3_530_000.0, 3530),
            (7_020_000.0, 7020),
            (18_081_500.0, 18082),
            (24_902_500.0, 24902),
            (28_030_000.0, 28030),
        ] {
            assert_eq!(ssrc_for_center(hz), ssrc);
        }
        assert_eq!(ssrc_for_center(-1.0), 0);
        assert_eq!(ssrc_for_center(f64::NAN), 0);
    }

    #[test]
    fn the_header_of_the_measured_format_is_read() {
        // docs/results/func1-3a-pakiety-radiod.md: 0x80, type 77 at 72 kS/s, SSRC 7020, s16le I/Q with small
        // values such as `faff` (-6) and `0600` (6)
        let mut d = vec![
            0x80, 0x4d, 0x12, 0x34, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x1b, 0x6c,
        ];
        d.extend_from_slice(&[0xfa, 0xff, 0x06, 0x00]);
        let Parsed::Ours(p) = parse(&d, 7020) else {
            panic!("not accepted")
        };
        assert_eq!((p.seq, p.timestamp), (0x1234, 0x0001_0000));
        let mut f = Vec::new();
        frames_from_s16le(p.payload, &mut f);
        assert_eq!(f, vec![(-6.0 / 32768.0, 6.0 / 32768.0)]);
        assert_eq!(parse(&d, 14030), Parsed::Other);
    }

    #[test]
    fn frames_use_full_scale_32768() {
        let mut f = Vec::new();
        frames_from_s16le(&[0x00, 0x80, 0xff, 0x7f, 1, 2, 3], &mut f);
        assert_eq!(f, vec![(-1.0, 32767.0 / 32768.0)]);
    }

    #[test]
    fn padding_csrc_and_extension_are_skipped() {
        let body = [1u8, 0, 2, 0];
        // two CSRC, an extension of one word, three bytes of payload padding
        let mut d = packet(5, 1, 2, &[]);
        d[0] = 0x80 | 0x20 | 0x10 | 2;
        d.extend_from_slice(&[0; 8]);
        d.extend_from_slice(&[0xbe, 0xde, 0, 1, 9, 9, 9, 9]);
        d.extend_from_slice(&body);
        d.extend_from_slice(&[0, 0, 0, 4]);
        let Parsed::Ours(p) = parse(&d, 5) else {
            panic!("not accepted")
        };
        assert_eq!(p.payload, body);
    }

    #[test]
    fn broken_packets_are_refused_with_a_reason() {
        let ok = packet(5, 0, 0, &[0; 8]);
        for n in 0..HEADER_LEN {
            assert_eq!(parse(&ok[..n], 5), Parsed::Bad(Reject::Truncated), "{n}");
        }
        let with = |first: u8, body: &[u8]| {
            let mut d = packet(5, 0, 0, body);
            d[0] = first;
            d
        };
        let bad = |d: &[u8], r: Reject| assert_eq!(parse(d, 5), Parsed::Bad(r), "{d:?}");
        bad(&with(0x40, &[0; 4]), Reject::Version);
        bad(&with(0x8f, &[0; 4]), Reject::Truncated); // 15 CSRC announced
        bad(&with(0x90, &[0; 3]), Reject::Truncated); // extension header cut
        bad(&with(0x90, &[0, 0, 0xff, 0xff, 1]), Reject::Truncated);
        bad(&with(0xa0, &[0, 0, 0, 0]), Reject::Padding);
        bad(&with(0xa0, &[0, 0, 0, 5]), Reject::Padding);
        bad(&with(0xa0, &[]), Reject::Padding);
        bad(&with(0xa0, &[0, 0, 0, 4]), Reject::Payload); // all padding
        bad(&packet(5, 0, 0, &[]), Reject::Payload);
        bad(&packet(5, 0, 0, &[0; 6]), Reject::Payload);
        bad(&packet(5, 0, 0, &vec![0; MAX_PACKET]), Reject::Oversize);
    }

    /// Feeds `n` packets of 360 frames from (`seq`, `ts`) and returns the steps.
    fn feed(s: &mut Sequencer, seq: u16, ts: u32, n: u32) -> Vec<Step> {
        (0..n)
            .map(|k| {
                s.push(
                    seq.wrapping_add(k as u16),
                    ts.wrapping_add(k.wrapping_mul(360)),
                    360,
                )
            })
            .collect()
    }

    #[test]
    fn consecutive_packets_and_both_wraps() {
        let mut s = Sequencer::new(72_000);
        // the timestamp wraps after 2^32 / 72000 s = 16.6 h, the sequence number after 65536 packets
        let steps = feed(&mut s, u16::MAX - 2, u32::MAX - 1000, 8);
        assert!(steps.iter().all(|&x| x == Step::Next), "{steps:?}");
        // a gap across the wrap keeps its length
        let mut s = Sequencer::new(72_000);
        assert_eq!(s.push(1, u32::MAX - 359, 360), Step::Next);
        assert_eq!(s.push(4, 720, 360), Step::Gap(720));
    }

    #[test]
    fn gaps_late_and_repeated_packets() {
        let mut s = Sequencer::new(72_000);
        assert_eq!(s.push(0, 1000, 360), Step::Next);
        assert_eq!(s.push(3, 1000 + 3 * 360, 360), Step::Gap(720));
        assert_eq!(s.push(1, 1360, 360), Step::Drop); // late
        assert_eq!(s.push(3, 2080, 360), Step::Drop); // repeated
        assert_eq!(s.push(4, 2440, 360), Step::Next);
        // the longest gap of known length
        let end = 2440 + 360;
        assert_eq!(s.push(5, end + 60 * 72_000, 360), Step::Gap(4_320_000));
    }

    #[test]
    fn many_late_packets_between_good_ones_never_move_the_stream() {
        let mut s = Sequencer::new(72_000);
        assert_eq!(s.push(0, 100_000, 360), Step::Next);
        for k in 1..50u32 {
            assert_eq!(
                s.push(k as u16, 100_000 + k * 360, 360),
                Step::Next,
                "good {k}"
            );
            assert_eq!(s.push(k as u16, 100_000 + (k - 1) * 360, 360), Step::Drop);
        }
    }

    #[test]
    fn a_restart_is_confirmed_by_following_packets() {
        for new_start in [5_000_000_u32, 3_000_000_000, 10] {
            let mut s = Sequencer::new(72_000);
            feed(&mut s, 0, 100_000_000, 10);
            let steps = feed(&mut s, 500, new_start, 7);
            assert_eq!(steps[..4], [Step::Drop; 4], "{new_start}");
            assert_eq!(steps[4..], [Step::Resync, Step::Next, Step::Next]);
        }
        // strays that do not follow each other never confirm
        let mut s = Sequencer::new(72_000);
        feed(&mut s, 0, 100_000_000, 3);
        for k in 0..100u32 {
            assert_eq!(s.push(k as u16, k * 7919, 360), Step::Drop);
        }
    }

    #[test]
    fn one_strange_packet_cannot_throw_the_stream_away() {
        // far ahead and behind: dropped, the next true packet fits
        for stray in [1_000_000_000_u32, 3_500_000_000] {
            let mut s = Sequencer::new(72_000);
            feed(&mut s, 0, 100_000_000, 3);
            assert_eq!(s.push(3, stray, 360), Step::Drop);
            assert_eq!(s.push(3, 100_000_000 + 3 * 360, 360), Step::Next);
        }
        // inside the gap window it is believed, and the true packets bring the stream back after a few
        let mut s = Sequencer::new(72_000);
        feed(&mut s, 0, 100_000_000, 3);
        assert_eq!(s.push(3, 104_000_000, 360), Step::Gap(3_998_920));
        let steps = feed(&mut s, 3, 100_000_000 + 3 * 360, 6);
        assert_eq!(steps[..4], [Step::Drop; 4]);
        assert_eq!(steps[4..], [Step::Resync, Step::Next]);
        // the same for a strange first packet
        let mut s = Sequencer::new(72_000);
        assert_eq!(s.push(9, 3_000_000_000, 360), Step::Next);
        assert_eq!(feed(&mut s, 0, 5, 6)[4..], [Step::Resync, Step::Next]);
    }

    #[test]
    fn the_depacketizer_reports_gap_resync_and_counts() {
        let mut d = Depacketizer::new(7020, 48_000);
        let b = d.push(&packet(7020, 0, 0, &[1, 0, 2, 0])).unwrap();
        assert_eq!((b.gap, b.frames.len()), (None, 1));
        let b = d.push(&packet(7020, 5, 11, &[0; 8])).unwrap();
        assert_eq!((b.gap, b.frames.len()), (Some(Some(10)), 2));
        assert!(d.push(&packet(1825, 0, 0, &[0; 4])).is_none());
        assert!(d.push(&[1, 2, 3]).is_none());
        for k in 0..4 {
            assert!(d
                .push(&packet(7020, k, 3_000_000_000 + u32::from(k), &[0; 4]))
                .is_none());
        }
        let b = d.push(&packet(7020, 4, 3_000_000_004, &[0; 4])).unwrap();
        assert_eq!(b.gap, Some(None));
        let s = d.stats();
        assert_eq!(
            (s.packets, s.delivered, s.other, s.truncated, s.dropped),
            (9, 3, 1, 1, 4)
        );
        assert_eq!((s.gaps, s.lost_frames, s.resyncs), (1, 10, 1));
    }

    fn sum(s: &RtpStats) -> u64 {
        s.delivered + s.other + s.truncated + s.oversize + s.bad_header + s.bad_payload + s.dropped
    }

    #[test]
    fn random_bytes_never_panic_and_every_packet_is_counted() {
        let mut rng = Rng::from_seed(0x5254_5031);
        let mut d = Depacketizer::new(7020, 48_000);
        let mut buf = vec![0u8; MAX_PACKET + 8];
        let mut ts = 0u32;
        for i in 0..100_000u32 {
            let len = match i % 7 {
                0 => rng.next_u64() % 16,
                1 => rng.next_u64() % (buf.len() as u64 + 1),
                _ => rng.next_u64() % 80,
            } as usize;
            for b in &mut buf[..len] {
                *b = rng.next_u64() as u8;
            }
            // often a believable start, so that the deeper checks are reached
            if len >= HEADER_LEN && i % 3 != 0 {
                buf[0] = 0x80 | (buf[0] & 0x3f);
                if i % 2 == 0 {
                    buf[0] &= 0xb0;
                }
                buf[8..12].copy_from_slice(&7020u32.to_be_bytes());
                if i % 5 == 0 {
                    ts = ts.wrapping_add((rng.next_u64() % 3000) as u32);
                    buf[4..8].copy_from_slice(&ts.to_be_bytes());
                }
            }
            if let Some(b) = d.push(&buf[..len]) {
                assert!(!b.frames.is_empty() && b.frames.len() <= MAX_PACKET / 4);
            }
        }
        let s = d.stats();
        assert_eq!(s.packets, 100_000);
        assert_eq!(sum(&s), s.packets, "{s:?}");
        for n in [
            s.delivered,
            s.other,
            s.truncated,
            s.oversize,
            s.bad_header,
            s.bad_payload,
            s.dropped,
        ] {
            assert!(n > 0, "a path was not reached: {s:?}");
        }
    }
}
