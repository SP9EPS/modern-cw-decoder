//! Scenario rendering (T1.6).

use crate::fading::fading_gain;
use crate::keying::{key_text, CharSpan, Mark};
use crate::noise::{add_awgn, add_carrier, add_qrn, awgn_sigma};
use crate::noise_lib::{file_noise, NoiseSource};
use crate::rx::apply_rx;
use crate::scenario::{Labels, Scenario};
use crate::tx::render_station;
use cw_core::rng::Rng;
use cw_core::timing::frame_time;
use cw_core::token::{decode, encode_lossy};

/// Amplitude of the primary station before fading.
pub const PRIMARY_AMPLITUDE: f64 = 0.1;

/// The noise of a file source for a clip of `n` samples, or `None` for Gaussian noise (also when
/// the file cannot be read: the clip is then rendered with Gaussian noise).
fn file_noise_for(src: &NoiseSource, n: usize, freq_hz: f64, sigma: f64) -> Option<Vec<f32>> {
    match src {
        NoiseSource::Awgn => None,
        NoiseSource::File {
            path,
            t_start,
            t_end,
            ..
        } => {
            let x = file_noise(path, *t_start, *t_end, n, freq_hz, sigma);
            crate::noise_lib::note_file_noise(x.is_some());
            x
        }
    }
}

/// Render a scenario into 8 kHz audio and exact labels.
///
/// Precondition: all times in the scenario are finite and the clip duration is
/// non-negative (validate scenarios coming from outside, see QUESTIONS.md).
pub fn render(scenario: &Scenario) -> (Vec<f32>, Labels) {
    let root = Rng::from_seed(scenario.seed);
    let p = &scenario.primary;
    let tokens = encode_lossy(&p.text);
    let keying = key_text(&tokens, &p.fist, &mut root.fork(1));
    let content = keying.duration_s.max(scenario.min_content_s);
    let duration = scenario.lead_in_s + content + scenario.lead_out_s;
    let n = (duration * 8000.0).ceil().max(0.0) as usize;
    let mut buf = vec![0.0f32; n];

    let gain = fading_gain(&p.fading, n, &mut root.fork(2));
    render_station(
        &mut buf,
        &keying,
        &p.tx,
        scenario.lead_in_s,
        PRIMARY_AMPLITUDE,
        gain.as_deref(),
    );
    for (i, q) in scenario.qrm.iter().enumerate() {
        let r = root.fork(100 + i as u64);
        let toks = encode_lossy(&q.station.text);
        let k = key_text(&toks, &q.station.fist, &mut r.fork(1));
        let g = fading_gain(&q.station.fading, n, &mut r.fork(2));
        let amp = PRIMARY_AMPLITUDE * 10f64.powf(q.rel_db / 20.0);
        render_station(&mut buf, &k, &q.station.tx, q.start_s, amp, g.as_deref());
    }
    for (i, c) in scenario.carriers.iter().enumerate() {
        add_carrier(
            &mut buf,
            c,
            PRIMARY_AMPLITUDE,
            &mut root.fork(5).fork(i as u64),
        );
    }
    let sigma = awgn_sigma(PRIMARY_AMPLITUDE, scenario.snr_db);
    // real band noise replaces the Gaussian noise (scaled to the same density around the
    // station) and the receiver's filter and AGC are skipped: the recording went through them
    let mut rx = scenario.rx.clone();
    match file_noise_for(&scenario.noise, n, scenario.primary.tx.freq_hz, sigma) {
        Some(noise) => {
            for (b, v) in buf.iter_mut().zip(&noise) {
                *b += *v;
            }
            rx.filter = None;
            rx.agc = None;
        }
        None => add_awgn(&mut buf, sigma, &mut root.fork(3)),
    }
    for (i, q) in scenario.qrn.iter().enumerate() {
        add_qrn(&mut buf, q, sigma, &mut root.fork(4).fork(i as u64));
    }
    apply_rx(&mut buf, &rx);

    let shift = scenario.lead_in_s;
    let labels = Labels {
        text: decode(&tokens),
        tokens,
        chars: keying
            .chars
            .iter()
            .map(|c| CharSpan {
                token: c.token,
                t_start: c.t_start + shift,
                t_end: c.t_end + shift,
            })
            .collect(),
        marks: keying
            .marks
            .iter()
            .map(|m| Mark {
                t_on: m.t_on + shift,
                t_off: m.t_off + shift,
            })
            .collect(),
        duration_s: duration,
        scenario: scenario.clone(),
    };
    (buf, labels)
}

/// Key mask per feature frame, SPEC §9.4.
pub fn key_mask(labels: &Labels, n_frames: usize) -> Vec<u8> {
    // marks are sorted and disjoint: one advancing pointer, O(frames + marks)
    let mut j = 0;
    (0..n_frames)
        .map(|i| {
            let t = frame_time(i as u64);
            while j < labels.marks.len() && labels.marks[j].t_off <= t {
                j += 1;
            }
            u8::from(t >= 0.0 && j < labels.marks.len() && labels.marks[j].t_on <= t)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fading::Fading;
    use crate::keying::Fist;
    use crate::noise::{Carrier, Qrn};
    use crate::rx::RxParams;
    use crate::scenario::{QrmStation, Station};
    use crate::tx::TxParams;

    fn station(text: &str, wpm: f64) -> Station {
        Station {
            text: text.into(),
            fist: Fist::machine(wpm),
            tx: TxParams::clean(600.0),
            fading: Fading::None,
        }
    }

    fn scenario(text: &str, wpm: f64, snr_db: f64) -> Scenario {
        Scenario {
            seed: 1,
            lead_in_s: 1.0,
            lead_out_s: 1.0,
            min_content_s: 0.0,
            primary: station(text, wpm),
            callsigns: vec![],
            snr_db,
            qrm: vec![],
            qrn: vec![],
            carriers: vec![],
            rx: RxParams::default(),
            tune_err_hz: 0.0,
            noise: Default::default(),
        }
    }

    fn power(x: &[f32]) -> f64 {
        x.iter().map(|&v| f64::from(v).powi(2)).sum::<f64>() / x.len().max(1) as f64
    }

    #[test]
    fn determinism_and_seed() {
        let mut s = scenario("CQ TEST", 20.0, 10.0);
        s.qrn.push(Qrn::Impulses {
            rate_hz: 5.0,
            level_db: 10.0,
            level_sigma_db: 2.0,
        });
        s.carriers.push(Carrier {
            freq_hz: 900.0,
            rel_db: -10.0,
        });
        s.primary.fading = Fading::Rayleigh { doppler_hz: 0.5 };
        let (a, la) = render(&s);
        let (b, lb) = render(&s);
        assert_eq!(a, b);
        assert_eq!(la, lb);
        s.seed = 2;
        assert_ne!(a, render(&s).0);
    }

    #[test]
    fn snr_does_not_change_keying() {
        let mut s = scenario("CQ TEST", 20.0, 10.0);
        s.primary.fist.jitter_mark = 0.1;
        s.primary.fist.jitter_gap = 0.1;
        let (_, a) = render(&s);
        s.snr_db = -5.0;
        let (_, b) = render(&s);
        assert_eq!(a.marks, b.marks);
        assert_eq!(a.chars, b.chars);
    }

    #[test]
    fn length() {
        let s = scenario("PARIS", 20.0, 20.0);
        let (x, l) = render(&s);
        let want = ((1.0 + 2.58 + 1.0) * 8000.0f64).ceil() as usize;
        assert_eq!(x.len(), want);
        assert!((l.duration_s - 4.58).abs() < 1e-9);
        assert!((l.marks[0].t_on - 1.0).abs() < 1e-12);
        assert!((l.chars[0].t_start - 1.0).abs() < 1e-12);
    }

    #[test]
    fn clean_energy_in_marks() {
        let s = scenario("CQ", 20.0, 60.0);
        let (x, l) = render(&s);
        let mut inside = Vec::new();
        let mut outside = Vec::new();
        for (i, v) in x.iter().enumerate() {
            let t = i as f64 / 8000.0;
            if l.marks
                .iter()
                .any(|m| t >= m.t_on + 0.01 && t < m.t_off - 0.01)
            {
                inside.push(*v);
            } else if l
                .marks
                .iter()
                .all(|m| t < m.t_on - 0.01 || t > m.t_off + 0.015)
            {
                outside.push(*v);
            }
        }
        assert!(power(&inside) > 100.0 * power(&outside));
    }

    #[test]
    fn snr_measurement() {
        let s = scenario("T", 1.0, 0.0);
        let (x, _) = render(&s);
        let noise_p = power(&x[..7200]);
        let mid = &x[(1.5 * 8000.0) as usize..(4.1 * 8000.0) as usize];
        let ratio = (power(mid) - noise_p) / (noise_p * 2500.0 / 4000.0);
        assert!((ratio - 1.0).abs() < 0.1, "{ratio}");
    }

    fn white_file(name: &str, sigma: f64) -> String {
        let path = cw_testkit::temp_dir().join(format!("cw-render-{}-{name}", std::process::id()));
        let mut x = vec![0.0f32; 8000 * 30];
        add_awgn(&mut x, sigma, &mut Rng::from_seed(77));
        crate::wav::write_wav_i16(&path, &x, 8000).unwrap();
        path.to_str().unwrap().to_string()
    }

    fn file_scenario(path: &str) -> Scenario {
        let mut s = scenario("T", 1.0, 0.0);
        s.noise = NoiseSource::File {
            path: path.to_string(),
            t_start: 1.0,
            t_end: 25.0,
            pass_lo_hz: 300.0,
            pass_hi_hz: 2700.0,
        };
        s
    }

    #[test]
    fn file_noise_gives_the_requested_snr() {
        let path = white_file("snr.wav", 0.2);
        let (x, _) = render(&file_scenario(&path));
        let noise_p = power(&x[..7200]);
        let mid = &x[(1.5 * 8000.0) as usize..(4.1 * 8000.0) as usize];
        let ratio = (power(mid) - noise_p) / (noise_p * 2500.0 / 4000.0);
        // within 1 dB of the requested SNR
        let db = 10.0 * ratio.log10();
        assert!(db.abs() < 1.0, "{db} dB");
        std::fs::remove_file(path).ok();
    }

    #[test]
    fn file_noise_skips_the_receiver_filter_and_agc_but_keeps_the_output_level() {
        let path = white_file("rx.wav", 0.2);
        let mut with_rx = file_scenario(&path);
        with_rx.rx.agc = Some(crate::rx::Agc {
            attack_ms: 2.0,
            decay_ms: 100.0,
            target: 0.1,
            max_gain_db: 40.0,
        });
        with_rx.rx.filter = Some(crate::rx::RxFilter {
            center_hz: 600.0,
            width_hz: 300.0,
        });
        let plain = file_scenario(&path);
        assert_eq!(render(&with_rx).0, render(&plain).0);
        // the output level still applies
        with_rx.rx.out_rms_dbfs = Some(-20.0);
        let (y, _) = render(&with_rx);
        let rms_db = 10.0 * power(&y).log10();
        assert!((rms_db + 20.0).abs() < 0.3, "{rms_db}");
        std::fs::remove_file(path).ok();
    }

    #[test]
    fn an_unreadable_noise_file_renders_with_gaussian_noise_and_old_json_still_reads() {
        let mut s = scenario("T", 1.0, 0.0);
        let awgn = render(&s).0;
        s.noise = NoiseSource::File {
            path: "/nonexistent/noise.wav".into(),
            t_start: 0.0,
            t_end: 0.0,
            pass_lo_hz: 300.0,
            pass_hi_hz: 2700.0,
        };
        assert_eq!(render(&s).0, awgn);
        // a scenario without the field (written before T17.5) reads and renders as before
        let json = serde_json::to_string(&scenario("T", 1.0, 0.0)).unwrap();
        assert!(!json.contains("noise"), "the default is not written");
        let back: Scenario = serde_json::from_str(&json).unwrap();
        assert_eq!(back.noise, NoiseSource::Awgn);
    }

    #[test]
    fn empty_text() {
        let mut s = scenario("", 20.0, 10.0);
        s.min_content_s = 2.0;
        let (x, l) = render(&s);
        assert!(l.tokens.is_empty() && l.marks.is_empty());
        assert_eq!(x.len(), 32_000);
        let sigma = awgn_sigma(PRIMARY_AMPLITUDE, 10.0);
        assert!((power(&x) / (sigma * sigma) - 1.0).abs() < 0.05);
    }

    #[test]
    fn mask() {
        let s = scenario("E", 12.0, 30.0);
        let (_, l) = render(&s);
        let m = key_mask(&l, 800);
        let n_on = m.iter().filter(|&&v| v == 1).count();
        assert!((n_on as i64 - 25).abs() <= 1, "{n_on}");
        for (i, &v) in m.iter().enumerate() {
            let t = frame_time(i as u64);
            assert_eq!(v == 1, (1.0..1.1).contains(&t), "frame {i}");
        }
    }

    #[test]
    fn json_roundtrip() {
        let mut s = scenario("CQ", 20.0, 5.0);
        s.qrm.push(QrmStation {
            station: station("TEST", 25.0),
            rel_db: -3.0,
            start_s: -1.0,
        });
        s.qrn.push(Qrn::Crashes {
            rate_hz: 1.0,
            dur_ms_min: 10.0,
            dur_ms_max: 20.0,
            level_db: 3.0,
        });
        s.primary.fading = Fading::Rician {
            k_db: 3.0,
            doppler_hz: 0.5,
        };
        let json = serde_json::to_string(&s).unwrap();
        let back: Scenario = serde_json::from_str(&json).unwrap();
        assert_eq!(s, back);
        let (_, l) = render(&s);
        let lj = serde_json::to_string(&l).unwrap();
        assert_eq!(
            serde_json::from_str::<crate::scenario::Labels>(&lj).unwrap(),
            l
        );
    }

    #[test]
    fn qrm_before_clip_start() {
        let mut s = scenario("E", 30.0, 40.0);
        // dah of 1.8 s starting at -1.0 s: key-down from sample 0 until 0.8 s
        s.qrm.push(QrmStation {
            station: station("T", 2.0),
            rel_db: 0.0,
            start_s: -1.0,
        });
        let (x, _) = render(&s);
        assert!(power(&x[..80]) > 0.003, "{}", power(&x[..80]));
        assert!(power(&x[4000..6000]) > 0.003);
        assert!(power(&x[6800..7600]) < 1e-4);
    }
}
