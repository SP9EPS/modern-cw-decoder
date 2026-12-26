//! The `dxpile-v1-draft` scenes (FUNC3.1): a DX station working split and the pile-up that calls it, in one audio band.
//!
//! One clip is [`DXPILE_QSOS`] contacts of one DX station (400-600 Hz, USB: a higher tone is a higher frequency). The callers
//! are 300-2800 Hz above it. In every round most of them send their callsign, the DX answers the one nearest to where it
//! listens **whatever its level here** (the DX hears other signals than we do), sometimes with a fragment first, and moves
//! its listening place. The scene knows who was answered, when, and where that station called. No receiver filter, AGC, QRN
//! or callers gathering at the last worked frequency: a real pile-up is harder. **A DRAFT**: not frozen, may change until a
//! verdict depends on it; the description and the limit are in `docs/QUESTIONS.md`, „2026-12-23 — FUNC3.1”.

use crate::dist::sample_fist;
use crate::fading::{fading_gain, Fading};
use crate::keying::{key_text, Fist, FistKind, Keying, Mark};
use crate::noise::{add_awgn, awgn_sigma};
use crate::rx::{apply_rx, RxParams};
use crate::textgen::gen_callsign;
use crate::tx::{render_station, TxParams};
use cw_core::rng::{mix, Rng};
use cw_core::token::encode_lossy;
use std::collections::HashSet;

/// Seed base of the scenes (own family).
pub const DXPILE_SEED: u64 = 20_261_223;
/// Default number of clips per number of callers.
pub const DXPILE_CLIPS: u32 = 20;
/// Contacts in a clip.
pub const DXPILE_QSOS: usize = 12;
/// How many stations call at a time, one cell each.
pub const DXPILE_CALLERS: [usize; 4] = [5, 10, 20, 40];
/// The callers are this far above the DX station, Hz.
pub const DXPILE_OFFSET_HZ: (f64, f64) = (300.0, 2800.0);
/// Range of the callers' SNR here, dB in 2500 Hz.
pub const DXPILE_SNR_DB: (f64, f64) = (-6.0, 18.0);

/// Probability that a caller calls in a round.
const P_CALL: f64 = 0.7;
/// Probability that a caller sends its callsign twice.
const P_TWICE: f64 = 0.4;
/// Probability that a caller that was not answered calls over the DX station's answer.
const P_STUBBORN: f64 = 0.15;
/// Probability that the DX station answers with a fragment first.
const P_FRAGMENT: f64 = 0.25;
/// Probability that the answered station sends its callsign with the report.
const P_CALL_IN_REPORT: f64 = 0.15;
/// Probability that the DX station jumps to another place to listen instead of moving on.
const P_JUMP: f64 = 0.1;
/// Longest move of the listening place after a contact, Hz.
const MAX_STEP_HZ: f64 = 200.0;
/// Amplitude of a station at 0 dB SNR before the output level is set.
const AMPLITUDE_0DB: f64 = 0.1;
/// Silence after the last transmission.
const LEAD_OUT_S: f64 = 3.0;
const FS: f64 = 8000.0;

/// One transmission of a station.
#[derive(Clone, Debug, PartialEq)]
pub struct Over {
    /// Start of the first mark, stream time.
    pub t_start: f64,
    /// End of the last mark.
    pub t_end: f64,
    /// What was sent.
    pub text: String,
}

/// A station of the scene.
#[derive(Clone, Debug, PartialEq)]
pub struct PileStation {
    /// Callsign.
    pub call: String,
    /// Audio tone, Hz.
    pub freq_hz: f64,
    /// SNR here, dB in 2500 Hz.
    pub snr_db: f64,
    /// Keying.
    pub fist: Fist,
    /// Fading of the signal.
    pub fading: Fading,
    /// The transmissions, in time order, never overlapping.
    pub overs: Vec<Over>,
    marks: Vec<Mark>,
}

/// One contact of the DX station: whom it answered and when.
#[derive(Clone, Debug, PartialEq)]
pub struct PileQso {
    /// Index of the answered station in [`DxPileScene::callers`].
    pub caller: usize,
    /// Start of the answer with the full callsign.
    pub answer_start: f64,
    /// End of that answer.
    pub answer_end: f64,
    /// The DX station sent a fragment with a question mark first.
    pub fragment: bool,
}

/// A clip of the suite.
#[derive(Clone, Debug, PartialEq)]
pub struct DxPileScene {
    /// Root seed.
    pub seed: u64,
    /// The DX station.
    pub dx: PileStation,
    /// Every station that ever called (a worked one is replaced by a new one).
    pub callers: Vec<PileStation>,
    /// The contacts in time order.
    pub qsos: Vec<PileQso>,
    /// Clip length, seconds.
    pub duration_s: f64,
}

impl PileStation {
    fn free_at(&self) -> f64 {
        self.overs.last().map_or(0.0, |o| o.t_end)
    }

    /// Sends `text` from `t`, or from shortly after its own previous transmission; returns the end.
    fn send(&mut self, t: f64, text: String, rng: &mut Rng) -> f64 {
        let t = if self.overs.is_empty() {
            t
        } else {
            t.max(self.free_at() + 0.3)
        };
        let k = key_text(&encode_lossy(&text), &self.fist, rng);
        self.marks.extend(k.marks.iter().map(|m| Mark {
            t_on: m.t_on + t,
            t_off: m.t_off + t,
        }));
        let t_end = t + k.duration_s;
        self.overs.push(Over {
            t_start: t,
            t_end,
            text,
        });
        t_end
    }
}

fn new_caller(dx_hz: f64, used: &mut HashSet<String>, rng: &mut Rng) -> PileStation {
    let mut call = gen_callsign(rng);
    while !used.insert(call.clone()) {
        call = gen_callsign(rng);
    }
    let wpm = rng.range(20.0, 34.0);
    let fist = if rng.bool(0.3) {
        sample_fist(FistKind::Paddle, wpm, rng)
    } else {
        Fist::machine(wpm)
    };
    let fading = if rng.bool(0.5) {
        Fading::Rayleigh {
            doppler_hz: rng.log_uniform(0.05, 0.5),
        }
    } else {
        Fading::None
    };
    PileStation {
        call,
        freq_hz: dx_hz + rng.range(DXPILE_OFFSET_HZ.0, DXPILE_OFFSET_HZ.1),
        snr_db: rng.range(DXPILE_SNR_DB.0, DXPILE_SNR_DB.1),
        fist,
        fading,
        overs: Vec::new(),
        marks: Vec::new(),
    }
}

/// What the DX station got of `call`: the start up to the digit and maybe a letter, or the last letters.
fn fragment(call: &str, rng: &mut Rng) -> String {
    let n = call.len();
    let part = if rng.bool(0.6) {
        let digit = call.rfind(|c: char| c.is_ascii_digit()).unwrap_or(n / 2);
        &call[..(digit + 1).clamp(2, n - 1)]
    } else {
        &call[n.saturating_sub(3).max(1)..]
    };
    format!("{part}?")
}

/// The next listening offset: on in the same direction, back from the edges, sometimes a jump.
fn next_listen(offset: f64, dir: &mut f64, rng: &mut Rng) -> f64 {
    let (lo, hi) = DXPILE_OFFSET_HZ;
    let step = rng.range(0.0, MAX_STEP_HZ);
    let jump = rng.bool(P_JUMP);
    let place = rng.range(lo, hi);
    if jump {
        return place;
    }
    if !(lo..=hi).contains(&(offset + *dir * step)) {
        *dir = -*dir;
    }
    offset + *dir * step
}

/// The scene of clip `clip` with `callers` stations calling. Deterministic: the seed comes from [`DXPILE_SEED`], the number
/// of callers and the clip index only.
pub fn dxpile_scene(callers: usize, clip: u32) -> DxPileScene {
    let seed = mix(mix(mix(DXPILE_SEED) ^ callers as u64) ^ u64::from(clip));
    let mut rng = Rng::from_seed(seed).fork(1223);
    let mut used = HashSet::new();
    let dx_call = gen_callsign(&mut rng);
    used.insert(dx_call.clone());
    let mut dx = PileStation {
        call: dx_call.clone(),
        freq_hz: rng.range(400.0, 600.0),
        snr_db: rng.range(6.0, 15.0),
        fist: Fist::machine(rng.range(26.0, 34.0)),
        fading: Fading::None,
        overs: Vec::new(),
        marks: Vec::new(),
    };
    let mut stations: Vec<PileStation> = (0..callers.max(1))
        .map(|_| new_caller(dx.freq_hz, &mut used, &mut rng))
        .collect();
    // indices of the stations that still call
    let mut pile: Vec<usize> = (0..stations.len()).collect();
    let mut listen = rng.range(DXPILE_OFFSET_HZ.0, DXPILE_OFFSET_HZ.1);
    let mut dir = if rng.bool(0.5) { 1.0 } else { -1.0 };
    let mut qsos = Vec::new();
    let mut t = dx.send(1.0, format!("CQ {dx_call} UP"), &mut rng);
    for _ in 0..DXPILE_QSOS {
        let mut calling: Vec<usize> = pile.iter().copied().filter(|_| rng.bool(P_CALL)).collect();
        if calling.is_empty() {
            calling.push(pile[0]);
        }
        let mut ends = Vec::new();
        for &i in &calling {
            let call = stations[i].call.clone();
            let text = if rng.bool(P_TWICE) {
                format!("{call} {call}")
            } else {
                call
            };
            let at = t + rng.range(0.1, 1.5);
            ends.push(stations[i].send(at, text, &mut rng));
        }
        let place = dx.freq_hz + listen;
        let away = |k: usize| (stations[calling[k]].freq_hz - place).abs();
        let k = (0..calling.len())
            .min_by(|&a, &b| away(a).total_cmp(&away(b)))
            .unwrap_or(0);
        let (winner, mut heard_at) = (calling[k], ends[k]);
        let call = stations[winner].call.clone();
        let first_answer = heard_at + rng.range(0.3, 0.9);
        let with_fragment = rng.bool(P_FRAGMENT);
        if with_fragment {
            let end = dx.send(first_answer, fragment(&call, &mut rng), &mut rng);
            let text = if rng.bool(P_TWICE) {
                format!("{call} {call}")
            } else {
                call.clone()
            };
            heard_at = stations[winner].send(end + rng.range(0.3, 0.8), text, &mut rng);
        }
        let at = if with_fragment {
            heard_at + rng.range(0.3, 0.9)
        } else {
            first_answer
        };
        let answer_end = dx.send(at, format!("{call} 5NN"), &mut rng);
        let answer_start = dx.overs.last().map_or(at, |o| o.t_start);
        for &i in pile.iter().filter(|&&i| i != winner) {
            if rng.bool(P_STUBBORN) {
                let text = stations[i].call.clone();
                let at = first_answer + rng.range(0.0, 2.0);
                stations[i].send(at, text, &mut rng);
            }
        }
        let report = match rng.int_range(0, 3) {
            0 => "5NN TU",
            1 => "R 5NN",
            _ => "TU 5NN",
        };
        let report = if rng.bool(P_CALL_IN_REPORT) {
            format!("{call} {report}")
        } else {
            report.to_string()
        };
        let end = stations[winner].send(answer_end + rng.range(0.3, 0.8), report, &mut rng);
        let bye = match rng.int_range(0, 3) {
            0 => "TU".to_string(),
            1 => "TU UP".to_string(),
            _ => format!("TU {dx_call} UP"),
        };
        t = dx.send(end + rng.range(0.3, 0.8), bye, &mut rng);
        qsos.push(PileQso {
            caller: winner,
            answer_start,
            answer_end,
            fragment: with_fragment,
        });
        // the worked station leaves, another one comes
        pile.retain(|&i| i != winner);
        pile.push(stations.len());
        stations.push(new_caller(dx.freq_hz, &mut used, &mut rng));
        listen = next_listen(listen, &mut dir, &mut rng);
    }
    let last = stations.iter().map(PileStation::free_at).fold(t, f64::max);
    stations.iter_mut().for_each(|s| {
        s.marks.sort_by(|a, b| a.t_on.total_cmp(&b.t_on));
    });
    DxPileScene {
        seed,
        dx,
        callers: stations,
        qsos,
        duration_s: last + LEAD_OUT_S,
    }
}

/// The 8 kHz audio of a scene (Gaussian noise, -20 dBFS RMS).
pub fn dxpile_render(scene: &DxPileScene) -> Vec<f32> {
    let n = (scene.duration_s * FS).ceil().max(0.0) as usize;
    let mut buf = vec![0.0f32; n];
    let root = Rng::from_seed(scene.seed);
    let stations = std::iter::once(&scene.dx).chain(&scene.callers);
    for (i, s) in stations.enumerate() {
        if s.marks.is_empty() {
            continue;
        }
        let gain = fading_gain(&s.fading, n, &mut root.fork(100 + i as u64));
        let keying = Keying {
            marks: s.marks.clone(),
            ..Keying::default()
        };
        let amplitude = AMPLITUDE_0DB * 10f64.powf(s.snr_db / 20.0);
        let tx = TxParams::clean(s.freq_hz);
        render_station(&mut buf, &keying, &tx, 0.0, amplitude, gain.as_deref());
    }
    let sigma = awgn_sigma(AMPLITUDE_0DB, 0.0);
    add_awgn(&mut buf, sigma, &mut root.fork(3));
    apply_rx(&mut buf, &RxParams::normalized());
    buf
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scenes() -> impl Iterator<Item = (usize, DxPileScene)> {
        DXPILE_CALLERS
            .iter()
            .flat_map(|&n| (0..6).map(move |c| (n, dxpile_scene(n, c))))
    }

    #[test]
    fn every_station_is_in_its_range_and_never_talks_over_itself() {
        for (n, s) in scenes() {
            assert_eq!(s.callers.len(), n + DXPILE_QSOS);
            assert!((400.0..=600.0).contains(&s.dx.freq_hz));
            let mut calls = HashSet::from([s.dx.call.clone()]);
            for c in &s.callers {
                assert!(calls.insert(c.call.clone()), "{} twice", c.call);
                let up = c.freq_hz - s.dx.freq_hz;
                assert!((DXPILE_OFFSET_HZ.0..=DXPILE_OFFSET_HZ.1).contains(&up));
                assert!((DXPILE_SNR_DB.0..=DXPILE_SNR_DB.1).contains(&c.snr_db));
            }
            for st in s.callers.iter().chain([&s.dx]) {
                assert!(st.overs.windows(2).all(|w| w[0].t_end < w[1].t_start));
                assert!(st.marks.windows(2).all(|w| w[0].t_off <= w[1].t_on));
                assert!(st.free_at() < s.duration_s);
            }
        }
    }

    #[test]
    fn the_answered_station_called_just_before_and_reports_after() {
        for (_, s) in scenes() {
            assert_eq!(s.qsos.len(), DXPILE_QSOS);
            let mut worked = HashSet::new();
            for q in &s.qsos {
                assert!(worked.insert(q.caller), "a station is worked once");
                let c = &s.callers[q.caller];
                let before = c.overs.iter().rfind(|o| o.t_end < q.answer_start).unwrap();
                assert!(before.text.split(' ').all(|w| w == c.call));
                assert!(q.answer_start - before.t_end < 1.0);
                let answer = format!("{} 5NN", c.call);
                let sent = s.dx.overs.iter().find(|o| o.text == answer).unwrap();
                assert!((sent.t_end - q.answer_end).abs() < 1e-9);
                let after = c.overs.last().unwrap();
                assert!(after.t_start > q.answer_end && after.text.contains("5NN"));
            }
        }
    }

    #[test]
    fn the_choice_does_not_follow_the_level_and_the_place_moves() {
        let all: Vec<DxPileScene> = (0..40).map(|c| dxpile_scene(20, c)).collect();
        let snr: Vec<f64> = all
            .iter()
            .flat_map(|s| s.qsos.iter().map(|q| s.callers[q.caller].snr_db))
            .collect();
        let mean = snr.iter().sum::<f64>() / snr.len() as f64;
        assert!((mean - 6.0).abs() < 1.5, "{mean}");
        let fragments = all.iter().flat_map(|s| &s.qsos).filter(|q| q.fragment);
        let share = fragments.count() as f64 / snr.len() as f64;
        assert!((share - P_FRAGMENT).abs() < 0.08, "{share}");
        for s in &all {
            let f: Vec<f64> = s.qsos.iter().map(|q| s.callers[q.caller].freq_hz).collect();
            let spread = f.iter().copied().fold(f64::MIN, f64::max)
                - f.iter().copied().fold(f64::MAX, f64::min);
            assert!(spread > 100.0, "{spread}");
        }
    }

    #[test]
    fn a_fragment_is_a_part_with_a_question_mark() {
        let mut rng = Rng::from_seed(3);
        for _ in 0..500 {
            let call = gen_callsign(&mut rng);
            let f = fragment(&call, &mut rng);
            let part = f.strip_suffix('?').unwrap();
            assert!(!part.is_empty() && part.len() < call.len() && call.contains(part));
        }
    }

    #[test]
    fn the_same_clip_is_the_same_audio_and_the_dx_is_on_its_tone() {
        let s = dxpile_scene(5, 1);
        assert_eq!(s, dxpile_scene(5, 1));
        assert_ne!(s, dxpile_scene(5, 2));
        assert_ne!(s.seed, dxpile_scene(10, 1).seed);
        let a = dxpile_render(&s);
        let b = dxpile_render(&s);
        assert!(a.iter().zip(&b).all(|(x, y)| x.to_bits() == y.to_bits()));
        let rms = (a.iter().map(|v| f64::from(*v).powi(2)).sum::<f64>() / a.len() as f64).sqrt();
        assert!((20.0 * rms.log10() + 20.0).abs() < 0.1);
        // only the DX station sends in its CQ
        let cq = &s.dx.overs[0];
        let from = (cq.t_start * FS) as usize;
        let peak = cw_testkit::peak_freq(&a[from..from + 4000]);
        assert!((peak - s.dx.freq_hz).abs() < 5.0, "{peak}");
    }
}
