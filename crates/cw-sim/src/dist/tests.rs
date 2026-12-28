use super::*;
use crate::render::render;
use cw_core::token::encode;

#[test]
fn every_preset_name_is_a_preset() {
    for name in ScenarioDist::PRESET_NAMES {
        assert!(ScenarioDist::preset(name).is_some(), "{name}");
    }
    assert!(ScenarioDist::preset("train-v12").is_none());
}

#[test]
fn presets() {
    assert_eq!(
        ScenarioDist::preset("train-v1"),
        Some(ScenarioDist::train_v1())
    );
    assert_eq!(
        ScenarioDist::preset("train-easy"),
        Some(ScenarioDist::train_easy())
    );
    assert!(ScenarioDist::preset("x").is_none());
}

#[test]
fn dist_json_roundtrip() {
    let d = ScenarioDist::train_v1();
    let s = serde_json::to_string(&d).unwrap();
    assert_eq!(serde_json::from_str::<ScenarioDist>(&s).unwrap(), d);
}

#[test]
fn determinism() {
    let d = ScenarioDist::train_v1();
    for s in 0..20 {
        assert_eq!(sample_scenario(&d, s), sample_scenario(&d, s));
    }
    assert_ne!(sample_scenario(&d, 1), sample_scenario(&d, 2));
    assert_eq!(sample_scenario(&d, 7).seed, 7);
}

#[test]
fn renders_finite() {
    let d = ScenarioDist::train_v1();
    for s in 0..200 {
        let sc = sample_scenario(&d, s);
        let (x, l) = render(&sc);
        assert!(
            x.iter().all(|v| v.is_finite() && v.abs() <= 1.0),
            "seed {s}"
        );
        assert_eq!(l.text.is_empty(), sc.primary.text.is_empty());
    }
}

#[test]
fn train_v2_draws_short_and_long_lead_ins_and_the_old_presets_are_unchanged() {
    let d = ScenarioDist::train_v2();
    let mut long = 0;
    let n = 600;
    for s in 0..n {
        let sc = sample_scenario(&d, s);
        let main = within(sc.lead_in_s, d.lead_in_s);
        let alt = within(sc.lead_in_s, d.lead_in_alt_s);
        assert!(main || alt, "seed {s}: {}", sc.lead_in_s);
        if sc.lead_in_s > d.lead_in_s.1 {
            long += 1;
        }
    }
    let share = long as f64 / n as f64;
    assert!((0.2..0.4).contains(&share), "long share {share}");
    for d in [ScenarioDist::train_v1(), ScenarioDist::train_easy()] {
        assert!(d.p_lead_in_alt == 0.0 && d.p_crop_start == 0.0);
        assert!((0..100).all(|s| within(sample_scenario(&d, s).lead_in_s, d.lead_in_s)));
    }
}

#[test]
fn old_json_distributions_without_the_new_fields_still_load() {
    let mut v: serde_json::Value = serde_json::to_value(ScenarioDist::train_v1()).unwrap();
    for k in [
        "p_crop_start",
        "crop_start_s",
        "p_lead_in_alt",
        "lead_in_alt_s",
    ] {
        v.as_object_mut().unwrap().remove(k);
    }
    let d: ScenarioDist = serde_json::from_value(v).unwrap();
    assert_eq!(d, ScenarioDist::train_v1());
}

fn within(v: f64, r: (f64, f64)) -> bool {
    v >= r.0 && v <= r.1
}

#[test]
fn ranges_and_frequencies() {
    let d = ScenarioDist::train_v1();
    let n = 2000u64;
    let (mut empty, mut non_empty, mut with_qrm) = (0, 0, 0);
    let mut kinds = [0usize; 4];
    for s in 0..n {
        let sc = sample_scenario(&d, s);
        assert!(encode(&sc.primary.text).is_ok());
        assert!(within(sc.lead_in_s, d.lead_in_s) && within(sc.lead_out_s, d.lead_out_s));
        assert!(within(sc.primary.tx.freq_hz, d.freq_hz));
        assert!(within(sc.tune_err_hz, d.tune_err_hz));
        assert!(within(sc.snr_db, (-14.0, 25.0)) || within(sc.snr_db, (25.0, 40.0)));
        assert!(sc.qrm.len() <= 4);
        assert!(within(sc.primary.tx.chirp_hz, (-30.0, 30.0)));
        assert!(sc.primary.tx.chirp_hz == 0.0 || within(sc.primary.tx.chirp_tau_ms, (5.0, 20.0)));
        assert!(within(sc.primary.tx.drift_hz_per_s, (-2.0, 2.0)));
        match &sc.primary.fading {
            Fading::None => {}
            Fading::Sine {
                depth_db,
                period_s,
                phase,
            } => {
                assert!(within(*depth_db, (6.0, 30.0)) && within(*period_s, (1.0, 10.0)));
                assert!(within(*phase, (0.0, 2.0 * PI)));
            }
            Fading::Rayleigh { doppler_hz } => assert!(within(*doppler_hz, (0.05, 1.5))),
            Fading::Rician { k_db, doppler_hz } => {
                assert!(within(*k_db, (0.0, 12.0)) && within(*doppler_hz, (0.05, 1.5)));
            }
        }
        for q in &sc.qrn {
            match q {
                Qrn::Impulses {
                    rate_hz,
                    level_db,
                    level_sigma_db,
                } => {
                    assert!(within(*rate_hz, (0.5, 20.0)) && within(*level_db, (10.0, 35.0)));
                    assert!(within(*level_sigma_db, (0.0, 6.0)));
                }
                Qrn::Crashes {
                    rate_hz,
                    dur_ms_min,
                    dur_ms_max,
                    level_db,
                } => {
                    assert!(within(*rate_hz, (0.1, 2.0)) && within(*level_db, (5.0, 25.0)));
                    assert!(
                        (*dur_ms_min - 20.0).abs() < 1e-12 && within(*dur_ms_max, (50.0, 300.0))
                    );
                }
            }
        }
        for c in &sc.carriers {
            let off = (c.freq_hz - sc.primary.tx.freq_hz).abs();
            assert!(within(off, (100.0, 600.0)) && within(c.rel_db, (-10.0, 20.0)));
        }
        if let Some(f) = &sc.rx.filter {
            assert!(RX_FILTER_WIDTHS[1..].contains(&f.width_hz));
        }
        if let Some(a) = &sc.rx.agc {
            assert!((a.target - 0.1).abs() < 1e-12 && within(a.max_gain_db, (20.0, 50.0)));
            let fast = within(a.attack_ms, (1.0, 5.0)) && within(a.decay_ms, (50.0, 200.0));
            let slow = within(a.attack_ms, (2.0, 10.0)) && within(a.decay_ms, (500.0, 2000.0));
            assert!(fast || slow);
        }
        assert!(within(sc.primary.tx.rise_ms, d.rise_ms));
        assert!(within(
            sc.primary.tx.fall_ms / sc.primary.tx.rise_ms,
            (0.7, 1.5)
        ));
        assert!(within(sc.primary.fist.wpm, d.wpm_wide));
        assert!(within(sc.rx.out_rms_dbfs.unwrap(), d.out_rms_dbfs));
        if let Some(f) = &sc.rx.filter {
            assert!(within(
                f.center_hz - sc.primary.tx.freq_hz,
                (-0.4 * f.width_hz, 0.4 * f.width_hz)
            ));
        }
        for q in &sc.qrm {
            assert!(within(q.rel_db, (-25.0, 10.0)));
            let o = (q.station.tx.freq_hz - sc.primary.tx.freq_hz).abs();
            assert!(o <= 150.0 + 1e-9);
            let content = if sc.primary.text.is_empty() {
                sc.min_content_s
            } else {
                nominal_duration_s(&sc.primary.text, sc.primary.fist.wpm)
            };
            let total = sc.lead_in_s + content + sc.lead_out_s;
            assert!(within(q.start_s, (-3.0, total * 0.7)), "seed {s}");
            assert!(within(q.station.fist.wpm, d.wpm_wide));
            assert!(
                q.station.tx.chirp_hz.abs() < 1e-12 && q.station.tx.drift_hz_per_s.abs() < 1e-12
            );
            assert!(within(q.station.tx.rise_ms, d.rise_ms));
            let off = q.station.tx.freq_hz - sc.primary.tx.freq_hz;
            assert!(off.abs() <= 150.0 + 1e-9);
        }
        kinds[match sc.primary.fist.kind {
            FistKind::Machine => 0,
            FistKind::Paddle => 1,
            FistKind::Bug => 2,
            FistKind::Straight => 3,
        }] += 1;
        if sc.primary.text.is_empty() {
            empty += 1;
            assert!(within(sc.min_content_s, (3.0, 8.0)));
        } else {
            non_empty += 1;
            // regular QRM stations are >= 20 Hz away; zero-beat ones are closer
            if sc
                .qrm
                .iter()
                .any(|q| (q.station.tx.freq_hz - sc.primary.tx.freq_hz).abs() >= 20.0)
            {
                with_qrm += 1;
            }
        }
    }
    let fe = f64::from(empty) / n as f64;
    assert!((fe - 0.05).abs() < 0.02, "empty {fe}");
    let fq = f64::from(with_qrm) / f64::from(non_empty);
    assert!((fq - 0.40).abs() < 0.05, "qrm {fq}");
    for (i, w) in d.fist_weights.iter().enumerate() {
        let f = kinds[i] as f64 / n as f64;
        assert!((f - w).abs() < 0.05, "fist {i}: {f}");
    }
}

#[test]
fn easy_is_easy() {
    let d = ScenarioDist::train_easy();
    for s in 0..300 {
        let sc = sample_scenario(&d, s);
        assert!(sc.qrm.is_empty() && sc.qrn.is_empty() && sc.carriers.is_empty());
        assert_eq!(sc.primary.fading, Fading::None);
        assert!(sc.snr_db >= 5.0);
    }
}

#[test]
fn fist_ranges() {
    let mut rng = Rng::from_seed(3);
    for _ in 0..200 {
        let p = sample_fist(FistKind::Paddle, 20.0, &mut rng);
        assert!(within(p.dah_ratio, (2.8, 3.3)) && within(p.char_gap, (2.5, 5.0)));
        assert!(within(p.word_gap, (6.0, 12.0)) && within(p.jitter_gap, (0.02, 0.15)));
        assert!(within(p.wpm_drift, (0.0, 0.01)));
        assert!((p.intra_gap - 1.0).abs() < 1e-12 && p.jitter_mark.abs() < 1e-12);
        let b = sample_fist(FistKind::Bug, 20.0, &mut rng);
        assert!(within(b.dah_ratio, (2.8, 5.0)) && within(b.intra_gap, (0.8, 1.2)));
        assert!(within(b.char_gap, (2.5, 6.0)) && within(b.word_gap, (6.0, 14.0)));
        assert!(within(b.jitter_mark, (0.08, 0.2)) && within(b.jitter_gap, (0.08, 0.2)));
        assert!(within(b.wpm_drift, (0.0, 0.02)));
        let s = sample_fist(FistKind::Straight, 20.0, &mut rng);
        assert!(within(s.dah_ratio, (2.5, 4.0)) && within(s.intra_gap, (0.8, 1.5)));
        assert!(within(s.char_gap, (2.5, 6.0)) && within(s.word_gap, (6.0, 14.0)));
        assert!(within(s.jitter_mark, (0.1, 0.25)) && within(s.jitter_gap, (0.1, 0.3)));
        assert!(within(s.wpm_drift, (0.0, 0.03)));
        assert_eq!(
            sample_fist(FistKind::Machine, 20.0, &mut rng),
            Fist::machine(20.0)
        );
    }
}
/// Scenarios 0..n of a preset (no rendering).
fn draw(d: &ScenarioDist, n: u64) -> Vec<Scenario> {
    (0..n).map(|s| sample_scenario(d, s)).collect()
}

fn keyed(sc: &Scenario) -> f64 {
    let f = &sc.primary.fist;
    keyed_duration_s(&sc.primary.text, f.wpm, f.char_gap, f.word_gap)
}

#[test]
fn train_v3_is_a_preset_and_roundtrips() {
    let d = ScenarioDist::train_v3();
    assert_eq!(ScenarioDist::preset("train-v3"), Some(d.clone()));
    let s = serde_json::to_string(&d).unwrap();
    assert_eq!(serde_json::from_str::<ScenarioDist>(&s).unwrap(), d);
}

#[test]
fn train_v4_is_train_v3_with_long_lead_outs_and_pauses() {
    let d = ScenarioDist::train_v4();
    assert_eq!(ScenarioDist::preset("train-v4"), Some(d.clone()));
    let s = serde_json::to_string(&d).unwrap();
    assert_eq!(serde_json::from_str::<ScenarioDist>(&s).unwrap(), d);
    // only the four new fields differ from train-v3, which itself has them off
    let v3 = ScenarioDist::train_v3();
    assert_eq!((v3.p_lead_out_alt, v3.p_pause), (0.0, 0.0));
    assert_eq!(
        ScenarioDist {
            p_lead_out_alt: 0.0,
            lead_out_alt_s: (0.0, 0.0),
            p_pause: 0.0,
            pause_s: (0.0, 0.0),
            noise_index: None,
            p_real_noise: 0.0,
            ..d.clone()
        },
        v3
    );
    let n = 3000;
    let (mut long_out, mut paused, mut can_pause) = (0, 0, 0);
    for seed in 0..n {
        let sc = sample_scenario(&d, seed);
        assert_eq!(sc, sample_scenario(&d, seed), "seed {seed}");
        if sc.lead_out_s > d.lead_out_s.1 {
            assert!(within(sc.lead_out_s, d.lead_out_alt_s), "seed {seed}");
            long_out += 1;
        } else {
            // 1.0 s is in both ranges
            assert!(within(sc.lead_out_s, (d.lead_out_s.0, d.lead_out_alt_s.0)));
        }
        let gaps = sc.primary.text.split_whitespace().count().saturating_sub(1);
        can_pause += usize::from(gaps > 0);
        if let Some(p) = &sc.primary.fist.pause {
            assert!(p.word < gaps && within(p.seconds, d.pause_s), "seed {seed}");
            paused += 1;
        }
    }
    let f_out = long_out as f64 / n as f64;
    let f_pause = paused as f64 / can_pause as f64;
    assert!((f_out - 0.3).abs() < 0.03, "long lead-outs {f_out}");
    assert!((f_pause - 0.2).abs() < 0.03, "pauses {f_pause}");
}

#[test]
fn train_v4_pause_is_rendered_as_silence_inside_the_keying() {
    let d = ScenarioDist::train_v4();
    let seed = (0..500)
        .find(|&s| sample_scenario(&d, s).primary.fist.pause.is_some())
        .unwrap();
    let sc = sample_scenario(&d, seed);
    let p = sc.primary.fist.pause.clone().unwrap();
    let (audio, labels) = crate::render::render(&sc);
    assert!(audio.iter().all(|v| v.is_finite()));
    let mut plain = sc.clone();
    plain.primary.fist.pause = None;
    let (audio_plain, labels_plain) = crate::render::render(&plain);
    assert_eq!(labels.text, labels_plain.text);
    let extra = (audio.len() as f64 - audio_plain.len() as f64) / 8000.0;
    assert!((extra - p.seconds).abs() < 0.01, "{extra} vs {}", p.seconds);
}

#[test]
fn old_presets_have_the_new_features_off_and_old_json_loads() {
    for name in ["train-v1", "train-v2", "train-easy"] {
        let d = ScenarioDist::preset(name).unwrap();
        assert_eq!(
            (
                d.p_habit,
                d.p_farnsworth,
                d.p_short_word_gap,
                d.p_long_content,
                d.p_plain_text,
                d.p_lead_out_alt,
                d.p_pause
            ),
            (0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0),
            "{name}"
        );
        // a JSON saved before T11.2/T11.3 has none of the new keys
        let mut v = serde_json::to_value(&d).unwrap();
        for k in [
            "p_habit",
            "habit_corr",
            "habit_dit_scale",
            "p_farnsworth",
            "farn_char_gap",
            "p_short_word_gap",
            "short_word_gap",
            "p_long_content",
            "content_long_s",
            "p_plain_text",
            "p_lead_out_alt",
            "lead_out_alt_s",
            "p_pause",
            "pause_s",
        ] {
            v.as_object_mut().unwrap().remove(k);
        }
        assert_eq!(
            serde_json::from_value::<ScenarioDist>(v).unwrap(),
            d,
            "{name}"
        );
    }
}

#[test]
fn train_v3_draws_are_deterministic_and_render_finite() {
    let d = ScenarioDist::train_v3();
    for s in 0..40 {
        assert_eq!(sample_scenario(&d, s), sample_scenario(&d, s));
    }
    for s in 0..60 {
        let sc = sample_scenario(&d, s);
        assert!(sc.validate().is_ok(), "seed {s}");
        let (x, _) = render(&sc);
        assert!(
            x.iter().all(|v| v.is_finite() && v.abs() <= 1.0),
            "seed {s}"
        );
    }
}

#[test]
fn train_v3_histograms_match_the_definition() {
    let d = ScenarioDist::train_v3();
    let n = 4000u64;
    let all = draw(&d, n);
    let non_empty: Vec<&Scenario> = all.iter().filter(|s| !s.primary.text.is_empty()).collect();
    let frac = |k: usize, of: usize| k as f64 / of as f64;
    // speeds inside the product range and some in the slow tail
    assert!(all
        .iter()
        .all(|s| (8.0..=50.0).contains(&s.primary.fist.wpm)));
    assert!(all.iter().any(|s| s.primary.fist.wpm < 9.0));
    // tuning errors up to +-27 Hz and some beyond +-20 Hz
    assert!(all.iter().all(|s| s.tune_err_hz.abs() <= 27.0));
    let big = all.iter().filter(|s| s.tune_err_hz.abs() > 20.0).count();
    assert!(frac(big, all.len()) > 0.15, "{big}");
    // long clips: the share of clips with more than 25 s of keying rises by about 10% of the
    // clips that were not above it before (`train-v2` already has some: the first message may
    // exceed the maximum and hand-keying gaps stretch the text)
    let share = |dist: &ScenarioDist| {
        let v: Vec<Scenario> = draw(dist, n);
        let ne: Vec<&Scenario> = v.iter().filter(|s| !s.primary.text.is_empty()).collect();
        frac(ne.iter().filter(|s| keyed(s) > 25.0).count(), ne.len())
    };
    let without = ScenarioDist {
        p_long_content: 0.0,
        ..ScenarioDist::train_v3()
    };
    let (with_long, no_long) = (share(&d), share(&without));
    let rise = with_long - no_long;
    assert!(
        (rise - 0.1 * (1.0 - no_long)).abs() < 0.03,
        "share {no_long} -> {with_long}"
    );
    // the long clips spread over the whole range (a mean near the middle, some above 80 s)
    let longs: Vec<f64> = non_empty
        .iter()
        .map(|s| keyed(s))
        .filter(|&k| k > 25.0)
        .collect();
    assert!(longs.iter().any(|&k| k > 80.0), "no clip above 80 s");
    let mean_long = longs.iter().sum::<f64>() / longs.len() as f64;
    assert!(mean_long > 35.0, "mean of the long clips {mean_long}");
    // Farnsworth: word gap exactly 7/3 of the character gap
    let farn = non_empty
        .iter()
        .filter(|s| {
            let f = &s.primary.fist;
            (f.word_gap - f.char_gap * 7.0 / 3.0).abs() < 1e-9 && f.char_gap >= 4.5
        })
        .count();
    let p = frac(farn, non_empty.len());
    assert!((p - 0.08).abs() < 0.03, "farnsworth {p}");
    // habits: about 60% of the hand-keying operators
    let hand: Vec<&&Scenario> = non_empty
        .iter()
        .filter(|s| s.primary.fist.kind != FistKind::Machine)
        .collect();
    let with = hand
        .iter()
        .filter(|s| s.primary.fist.habit.is_some())
        .count();
    let p = frac(with, hand.len());
    assert!((p - 0.6).abs() < 0.05, "habit {p}");
    assert!(non_empty
        .iter()
        .filter(|s| s.primary.fist.kind == FistKind::Machine)
        .all(|s| s.primary.fist.habit.is_none()));
    // plain text: about 15% of the clips consist only of words from the list
    let words: std::collections::HashSet<&str> = crate::plain::plain_words().into_iter().collect();
    let plain = non_empty
        .iter()
        .filter(|s| s.primary.text.split(' ').all(|w| words.contains(w)))
        .count();
    let p = frac(plain, non_empty.len());
    assert!((p - 0.15).abs() < 0.04, "plain {p}");
}

#[test]
fn train_v3_costs_less_than_twice_the_audio_of_train_v2() {
    let mean = |d: &ScenarioDist| {
        let v = draw(d, 3000);
        v.iter()
            .map(|s| s.lead_in_s + keyed(s) + s.lead_out_s)
            .sum::<f64>()
            / v.len() as f64
    };
    let (a, b) = (
        mean(&ScenarioDist::train_v2()),
        mean(&ScenarioDist::train_v3()),
    );
    eprintln!(
        "mean clip length: train-v2 {a:.2} s, train-v3 {b:.2} s, ratio {:.2}",
        b / a
    );
    // training cost grows with the audio length: the long clips must not double it
    assert!(b / a > 1.2 && b / a < 2.0, "ratio {}", b / a);
}

#[test]
fn farnsworth_clips_are_stretched_by_the_gaps() {
    let d = ScenarioDist {
        p_farnsworth: 1.0,
        farn_char_gap: (15.0, 15.0),
        ..ScenarioDist::train_v3()
    };
    for s in 0..20 {
        let sc = sample_scenario(&d, s);
        let f = &sc.primary.fist;
        assert!((f.char_gap - 15.0).abs() < 1e-9 && (f.word_gap - 35.0).abs() < 1e-9);
    }
}

fn v5_alone() -> ScenarioDist {
    ScenarioDist {
        mix: None,
        ..ScenarioDist::train_v5()
    }
}

#[test]
fn train_v5_is_train_v4_plus_its_fixes_and_the_older_presets_do_not_change() {
    let d = ScenarioDist::train_v5();
    assert_eq!(ScenarioDist::preset("train-v5"), Some(d.clone()));
    assert_eq!(
        ScenarioDist {
            qrm_from_centre: false,
            train_plain_list: false,
            crop_on_gap: false,
            mix: None,
            p_real_noise: 0.0,
            ..d.clone()
        },
        ScenarioDist::train_v4()
    );
    // none of the new fields appears in the JSON of an earlier preset
    for v in [ScenarioDist::train_v3(), ScenarioDist::train_v4()] {
        let j = serde_json::to_string(&v).unwrap();
        for key in [
            "qrm_from_centre",
            "train_plain_list",
            "crop_on_gap",
            "mix",
            "noise_index",
        ] {
            assert!(!j.contains(key), "{key}");
        }
    }
    assert_eq!(
        serde_json::from_str::<ScenarioDist>(&serde_json::to_string(&d).unwrap()).unwrap(),
        d
    );
    // without an index `train-v5` draws as `train-v3`-style audio would: no file noise
    assert!((0..300).all(|s| sample_scenario(&d, s).noise.is_awgn()));
}

#[test]
fn train_v5_takes_thirty_percent_of_its_clips_from_train_v2() {
    let (v5, v2) = (ScenarioDist::train_v5(), ScenarioDist::train_v2());
    let n = 3000;
    let from_v2 = (0..n)
        .filter(|&s| sample_scenario(&v5, s) == sample_scenario(&v2, s))
        .count();
    let p = from_v2 as f64 / n as f64;
    assert!((p - 0.3).abs() < 0.03, "{p}");
    // a clip drawn from v2 is cropped by the rule of v2
    assert!((0..n).any(|s| std::ptr::eq(v5.effective(s), &v5.mix.as_ref().unwrap().with)));
}

#[test]
fn with_qrm_from_the_centre_the_labelled_station_is_always_the_nearest() {
    let d = v5_alone();
    let (mut with_qrm, mut zero_beat) = (0, 0);
    for seed in 0..3000 {
        let sc = sample_scenario(&d, seed);
        let centre = sc.primary.tx.freq_hz + sc.tune_err_hz;
        let own = (sc.primary.tx.freq_hz - centre).abs();
        for q in &sc.qrm {
            let dist = (q.station.tx.freq_hz - centre).abs();
            assert!(dist > own, "seed {seed}: qrm {dist} Hz, primary {own} Hz");
        }
        with_qrm += usize::from(!sc.qrm.is_empty());
        zero_beat += usize::from(
            sc.qrm
                .iter()
                .any(|q| (q.station.tx.freq_hz - sc.primary.tx.freq_hz).abs() < 20.0),
        );
    }
    assert!(with_qrm > 500 && zero_beat > 50, "{with_qrm} {zero_beat}");
    // the old rule does not have this property (that is what the new one fixes)
    let old = ScenarioDist::train_v4();
    let wrong = (0..3000)
        .filter(|&seed| {
            let sc = sample_scenario(&old, seed);
            let centre = sc.primary.tx.freq_hz + sc.tune_err_hz;
            let own = (sc.primary.tx.freq_hz - centre).abs();
            sc.qrm
                .iter()
                .any(|q| (q.station.tx.freq_hz - centre).abs() <= own)
        })
        .count();
    eprintln!("MEASURE qrm: {with_qrm} v5 clips with QRM, 0 with a nearer station; train-v4: {wrong} of 3000 clips have a station at least as near as the label");
    assert!(wrong > 10, "{wrong}");
}

#[test]
fn the_plain_text_of_train_v5_uses_its_own_words() {
    use std::collections::HashSet;
    let test: HashSet<&str> = crate::plain::plain_words().into_iter().collect();
    let train: HashSet<&str> = train_plain_words().into_iter().collect();
    let (mut plain, mut leaked) = (0, 0);
    for seed in 0..1500 {
        let sc = sample_scenario(&v5_alone(), seed);
        let words: Vec<&str> = sc.primary.text.split(' ').collect();
        if !words.is_empty() && words.iter().all(|w| train.contains(w)) {
            plain += 1;
        }
        if words.iter().all(|w| test.contains(w)) && !sc.primary.text.is_empty() {
            leaked += 1;
        }
    }
    assert!(plain > 100, "{plain}");
    assert_eq!(leaked, 0, "a clip made of `stress-v1` words");
}

fn index_file(name: &str, segs: &[(f64, f64, f64, f64)]) -> String {
    let path = cw_testkit::temp_dir().join(format!("cw-dist-{}-{name}", std::process::id()));
    let idx = NoiseIndex {
        segments: segs
            .iter()
            .map(|&(a, b, lo, hi)| crate::noise_lib::NoiseSegment {
                file: "n.wav".into(),
                t_start: a,
                t_end: b,
                pass_lo_hz: lo,
                pass_hi_hz: hi,
                n0_db: -50.0,
            })
            .collect(),
    };
    idx.save(&path).unwrap();
    path.to_str().unwrap().to_string()
}

#[test]
fn real_noise_is_drawn_from_the_index_and_without_it_the_preset_is_train_v3() {
    let v3 = ScenarioDist::train_v3();
    let noisy = ScenarioDist::train_v3_noise();
    assert_eq!(noisy.p_real_noise, 0.5);
    assert_eq!(ScenarioDist::preset("train-v3-noise"), Some(noisy.clone()));
    // no index: every scenario is the one of `train-v3`, bit for bit
    for seed in 0..50 {
        assert_eq!(sample_scenario(&noisy, seed), sample_scenario(&v3, seed));
    }
    // with an index about half of the clips use it; the station stays inside the band
    let path = index_file(
        "wide.json",
        &[(0.0, 40.0, 400.0, 2000.0), (50.0, 90.0, 300.0, 400.0)],
    );
    let d = ScenarioDist {
        noise_index: Some(path.clone()),
        ..noisy
    };
    let (mut files, n) = (0, 2000);
    for seed in 0..n {
        let sc = sample_scenario(&d, seed);
        if let NoiseSource::File {
            t_start,
            t_end,
            pass_lo_hz,
            pass_hi_hz,
            ..
        } = sc.noise
        {
            files += 1;
            assert!(t_start >= 0.0 && t_start < t_end);
            let f = sc.primary.tx.freq_hz;
            if pass_hi_hz - pass_lo_hz < 250.0 {
                assert!((f - (pass_lo_hz + pass_hi_hz) / 2.0).abs() < 1e-9, "{f}");
            } else {
                assert!(f >= pass_lo_hz + 100.0 && f <= pass_hi_hz - 100.0, "{f}");
            }
        }
    }
    assert!((files as f64 / n as f64 - 0.5).abs() < 0.05, "{files}");
    std::fs::remove_file(path).ok();
}

fn v6_scenarios(n: u64) -> Vec<Scenario> {
    let d = ScenarioDist::train_v6();
    (0..n).map(|s| sample_scenario(&d, 7000 + s)).collect()
}

#[test]
fn train_v6_is_train_v5_plus_the_data_fixes() {
    let d = ScenarioDist::train_v6();
    assert_eq!(ScenarioDist::preset("train-v6"), Some(d.clone()));
    assert!(d.v6_text && d.fist_wpm_ranges && d.qrm_from_centre);
    assert!((d.p_no_noise - 0.02).abs() < 1e-12 && d.p_zero_beat == 0.0);
    assert_eq!(d.snr_clean_db, (25.0, 80.0));
    // the clips mixed in from `train-v2` follow the same rules
    let m = d
        .mix
        .as_ref()
        .map(|m| &m.with)
        .cloned()
        .unwrap_or_else(ScenarioDist::train_v1);
    assert!(m.v6_text && m.fist_wpm_ranges && m.qrm_from_centre && m.p_zero_beat == 0.0);
    assert_eq!(m.lead_in_alt_s, ScenarioDist::train_v2().lead_in_alt_s);
    // the earlier presets keep the new switches off and out of their JSON
    let old = serde_json::to_string(&ScenarioDist::train_v5()).unwrap_or_default();
    assert!(!old.contains("v6_text") && !old.contains("p_no_noise"));
    assert!(!ScenarioDist::train_v5().v6_text);
}

#[test]
fn train_v6_speeds_stay_in_the_range_of_the_keying_kind() {
    let mut kinds = [0usize; 4];
    for sc in v6_scenarios(3000) {
        let f = &sc.primary.fist;
        let (i, (_, lo, hi)) = FIST_WPM_RANGES
            .iter()
            .enumerate()
            .find(|(_, r)| r.0 == f.kind)
            .map(|(i, r)| (i, *r))
            .unwrap_or((0, FIST_WPM_RANGES[0]));
        kinds[i] += 1;
        assert!(
            f.wpm >= lo - 1e-9 && f.wpm <= hi + 1e-9,
            "{:?} {}",
            f.kind,
            f.wpm
        );
    }
    assert!(kinds.iter().all(|&k| k > 100), "{kinds:?}");
}

#[test]
fn train_v6_has_no_qrm_nearer_than_35_hz_to_the_centre_and_no_zero_beat() {
    let (mut empty, mut empty_with_qrm) = (0, 0);
    for sc in v6_scenarios(3000) {
        let centre = sc.primary.tx.freq_hz + sc.tune_err_hz;
        assert!(sc.tune_err_hz.abs() <= 27.0 + 1e-9);
        if sc.primary.text.is_empty() {
            empty += 1;
            empty_with_qrm += usize::from(!sc.qrm.is_empty());
        }
        for q in &sc.qrm {
            let off = (q.station.tx.freq_hz - centre).abs();
            assert!(off >= 35.0 - 1e-9, "seed {}: {off}", sc.seed);
        }
    }
    assert!(
        empty > 100 && empty_with_qrm > 10,
        "{empty} {empty_with_qrm}"
    );
}

#[test]
fn train_v6_snr_reaches_80_db_and_two_percent_of_clips_have_no_noise() {
    let sc = v6_scenarios(3000);
    let none = sc.iter().filter(|s| s.snr_db >= NO_NOISE_SNR_DB).count();
    assert!((none as f64 / 3000.0 - 0.02).abs() < 0.01, "{none}");
    let high = sc
        .iter()
        .filter(|s| s.snr_db > 60.0 && s.snr_db <= 80.0)
        .count();
    assert!(high > 30, "{high}");
    assert!(sc
        .iter()
        .all(|s| s.snr_db <= 80.0 || s.snr_db >= NO_NOISE_SNR_DB));
}

#[test]
fn train_v6_texts_have_every_token_and_every_digit_before_a_longer_word() {
    let mut tokens = [0u32; 49];
    let mut digit = [0u32; 10];
    for sc in v6_scenarios(3000) {
        for t in cw_core::token::encode_lossy(&sc.primary.text) {
            tokens[usize::from(t)] += 1;
        }
        let w: Vec<&str> = sc.primary.text.split_whitespace().collect();
        for p in w.windows(2) {
            if p[0].len() == 1 && p[1].chars().count() > 1 {
                if let Some(d) = p[0].chars().next().and_then(|c| c.to_digit(10)) {
                    digit[d as usize] += 1;
                }
            }
        }
    }
    for (t, n) in tokens.iter().enumerate().skip(1) {
        assert!(*n >= 30, "token {t}: {n}");
    }
    for (d, n) in digit.iter().enumerate().skip(1) {
        assert!(*n >= 30, "digit {d}: {n}");
    }
}

#[test]
fn train_v6_corrections_only_in_hand_keyed_clips() {
    let mut err_machine = 0;
    let mut err_hand = 0;
    for sc in v6_scenarios(3000) {
        if sc.primary.text.contains("<ERR>") {
            if sc.primary.fist.kind == FistKind::Machine {
                err_machine += 1;
            } else {
                err_hand += 1;
            }
        }
    }
    assert_eq!(err_machine, 0);
    assert!(err_hand > 100, "{err_hand}");
}

fn v7_pairs(n: u64) -> Vec<(Scenario, Scenario)> {
    let (v6, v7) = (ScenarioDist::train_v6(), ScenarioDist::train_v7());
    (0..n)
        .map(|s| {
            (
                sample_scenario(&v6, 9000 + s),
                sample_scenario(&v7, 9000 + s),
            )
        })
        .collect()
}

#[test]
fn train_v7_is_train_v6_plus_the_medium_word_gap() {
    let d = ScenarioDist::train_v7();
    assert_eq!(ScenarioDist::preset("train-v7"), Some(d.clone()));
    assert!((d.p_gap_mid - 0.18).abs() < 1e-12 && d.gap_mid == (3.5, 6.0));
    // the 4% of 5-7 dits and every other field stay as in train-v6
    let v6 = ScenarioDist::train_v6();
    assert_eq!((d.p_short_word_gap, d.short_word_gap), (0.04, (5.0, 7.0)));
    let strip = |x: &ScenarioDist| ScenarioDist {
        p_gap_mid: 0.0,
        gap_mid: (0.0, 0.0),
        mix: None,
        ..x.clone()
    };
    assert_eq!(strip(&d), strip(&v6));
    // the clips mixed in from train-v2 follow the same rule, and are otherwise train-v6's
    let (m7, m6) = (d.mix.as_ref(), v6.mix.as_ref());
    let (m7, m6) = (m7.map(|m| (m.p, &m.with)), m6.map(|m| (m.p, &m.with)));
    assert_eq!(m7.map(|m| m.0), m6.map(|m| m.0));
    assert_eq!(
        m7.map(|m| (m.1.p_gap_mid, m.1.gap_mid)),
        Some((0.18, (3.5, 6.0)))
    );
    assert_eq!(m7.map(|m| strip(m.1)), m6.map(|m| strip(m.1)));
    // train-v6 has the new switch off and out of its JSON
    assert_eq!(v6.p_gap_mid, 0.0);
    let old = serde_json::to_string(&v6).unwrap_or_default();
    assert!(!old.contains("p_gap_mid") && !old.contains("gap_mid"));
}

#[test]
fn train_v7_draws_a_medium_word_gap_in_18_percent_of_the_clips() {
    let n = 8000u64;
    let pairs = v7_pairs(n);
    // below 5 dits only the new draw can land: 18% x (5 - 3.5) / (6 - 3.5) = 10.8% of the clips
    let below5 = pairs
        .iter()
        .filter(|p| p.1.primary.fist.word_gap < 5.0)
        .count();
    assert!(
        (below5 as f64 / n as f64 - 0.108).abs() < 0.012,
        "below 5: {below5}"
    );
    assert_eq!(
        pairs
            .iter()
            .filter(|p| p.0.primary.fist.word_gap < 5.0)
            .count(),
        0,
        "train-v6 has no word gap below 5 dits"
    );
    // the clips with a medium gap are 18% of all: those whose fist differs from train-v6's
    let changed = pairs
        .iter()
        .filter(|p| p.0.primary.fist != p.1.primary.fist)
        .count();
    assert!(
        (changed as f64 / n as f64 - 0.18).abs() < 0.015,
        "changed: {changed}"
    );
    // and every one of them has a word gap in 3.5-6 and a longer word gap than character gap
    for (a, b) in &pairs {
        if a.primary.fist == b.primary.fist {
            continue;
        }
        let f = &b.primary.fist;
        assert!((3.5..6.0).contains(&f.word_gap), "{}", f.word_gap);
        assert!(f.word_gap >= f.char_gap * MID_GAP_RATIO - 1e-9);
        assert!(f.char_gap <= a.primary.fist.char_gap + 1e-12);
    }
}

#[test]
fn train_v7_leaves_the_other_clips_bit_for_bit_as_in_train_v6() {
    let (mut same, mut other) = (0, 0);
    for (a, b) in v7_pairs(1500) {
        if a.primary.fist == b.primary.fist {
            same += 1;
            let ja = serde_json::to_string(&a).unwrap_or_default();
            let jb = serde_json::to_string(&b).unwrap_or_default();
            assert_eq!(ja, jb, "seed {}", a.seed);
        } else {
            // the text length follows the spacing, so the later draws differ: no comparison
            other += 1;
        }
    }
    assert!(same > 1000 && other > 150, "{same} {other}");
}

#[test]
fn train_v7_labels_keep_every_space_and_the_hand_jitter_stays_per_gap() {
    let mut hand_mid = 0;
    let mut checked = 0;
    for (a, b) in v7_pairs(600) {
        if a.primary.fist == b.primary.fist || b.primary.text.is_empty() {
            continue;
        }
        let spaces = b.primary.text.matches(' ').count();
        if spaces == 0 {
            continue;
        }
        if b.primary.fist.kind != FistKind::Machine {
            hand_mid += 1;
            assert!(b.primary.fist.jitter_gap > 0.0);
        }
        if checked < 12 {
            let (_, labels) = render(&b);
            assert_eq!(labels.text.matches(' ').count(), spaces);
            assert_eq!(labels.text, b.primary.text);
            checked += 1;
        }
    }
    assert!(checked == 12 && hand_mid > 20, "{checked} {hand_mid}");
}

#[test]
fn train_v7_is_deterministic() {
    let d = ScenarioDist::train_v7();
    for seed in [1u64, 77, 9000] {
        let a = serde_json::to_string(&sample_scenario(&d, seed)).unwrap_or_default();
        let b = serde_json::to_string(&sample_scenario(&d, seed)).unwrap_or_default();
        assert_eq!(a, b);
    }
}

fn v8_pairs(n: u64) -> Vec<(Scenario, Scenario)> {
    let (v7, v8) = (ScenarioDist::train_v7(), ScenarioDist::train_v8());
    (0..n)
        .map(|s| {
            (
                sample_scenario(&v7, 9000 + s),
                sample_scenario(&v8, 9000 + s),
            )
        })
        .collect()
}

#[test]
fn train_v8_is_train_v7_plus_fused_letters_and_short_dahs() {
    let d = ScenarioDist::train_v8();
    assert_eq!(ScenarioDist::preset("train-v8"), Some(d.clone()));
    assert!((d.p_fuse - 0.10).abs() < 1e-12 && (d.fuse_boundary_p - 0.25).abs() < 1e-12);
    assert_eq!(d.fuse_gap, (1.0, 2.0));
    assert!((d.p_short_dah - 0.08).abs() < 1e-12 && d.short_dah == (2.0, 2.5));
    let v7 = ScenarioDist::train_v7();
    let strip = |x: &ScenarioDist| ScenarioDist {
        p_fuse: 0.0,
        fuse_boundary_p: 0.0,
        fuse_gap: (0.0, 0.0),
        p_short_dah: 0.0,
        short_dah: (0.0, 0.0),
        mix: None,
        ..x.clone()
    };
    assert_eq!(strip(&d), strip(&v7));
    let (m8, m7) = (d.mix.as_ref(), v7.mix.as_ref());
    let (m8, m7) = (m8.map(|m| (m.p, &m.with)), m7.map(|m| (m.p, &m.with)));
    assert_eq!(m8.map(|m| m.0), m7.map(|m| m.0));
    assert_eq!(
        m8.map(|m| (m.1.p_fuse, m.1.p_short_dah)),
        Some((0.10, 0.08))
    );
    assert_eq!(m8.map(|m| strip(m.1)), m7.map(|m| strip(m.1)));
    // train-v7 has the switches off and out of its JSON
    let old = serde_json::to_string(&v7).unwrap_or_default();
    assert!(!old.contains("fuse") && !old.contains("short_dah"));
}

#[test]
fn train_v8_shares_of_fused_and_short_dah_clips() {
    let n = 4000u64;
    let pairs = v8_pairs(n);
    let fused = pairs
        .iter()
        .filter(|p| p.1.primary.fist.fuse.is_some())
        .count();
    let short = pairs
        .iter()
        .filter(|p| p.1.primary.fist.dah_ratio != p.0.primary.fist.dah_ratio)
        .count();
    // binomial sigma at n = 4000: 0.0047 (p = 0.10), 0.0043 (p = 0.08); tolerance 0.02 is > 4 sigma
    assert!(
        (fused as f64 / n as f64 - 0.10).abs() < 0.02,
        "fused {fused}"
    );
    assert!(
        (short as f64 / n as f64 - 0.08).abs() < 0.02,
        "short {short}"
    );
    for (a, b) in &pairs {
        let (fa, fb) = (&a.primary.fist, &b.primary.fist);
        if let Some(fu) = &fb.fuse {
            assert_ne!(fb.kind, FistKind::Machine);
            assert_eq!((fu.p, fu.gap), (0.25, (1.0, 2.0)));
        }
        if fb.dah_ratio != fa.dah_ratio {
            assert!((2.0..2.5).contains(&fb.dah_ratio), "{}", fb.dah_ratio);
        }
    }
}

#[test]
fn train_v8_leaves_the_other_clips_bit_for_bit_as_in_train_v7() {
    let (mut same, mut fused, mut short) = (0, 0, 0);
    for (a, b) in v8_pairs(1500) {
        let ja = serde_json::to_string(&a).unwrap_or_default();
        let jb = serde_json::to_string(&b).unwrap_or_default();
        if a.primary.fist == b.primary.fist {
            same += 1;
            assert_eq!(ja, jb, "seed {}", a.seed);
        } else {
            // only the fist differs: the text, the label and every later draw are train-v7's
            let strip = |s: &Scenario| {
                let mut s = s.clone();
                s.primary.fist.fuse = None;
                s.primary.fist.dah_ratio = 0.0;
                serde_json::to_string(&s).unwrap_or_default()
            };
            assert_eq!(strip(&a), strip(&b), "seed {}", a.seed);
            assert_eq!(a.primary.text, b.primary.text);
            fused += b.primary.fist.fuse.is_some() as u32;
            short += (a.primary.fist.dah_ratio != b.primary.fist.dah_ratio) as u32;
        }
    }
    assert!(
        same > 1100 && fused > 80 && short > 60,
        "{same} {fused} {short}"
    );
}

#[test]
fn train_v8_fused_gaps_lie_in_the_range_and_word_gaps_are_untouched() {
    let (mut fused_gaps, mut clips) = (0, 0);
    for (_, b) in v8_pairs(600) {
        // no jitter and no drift: every gap is exactly its nominal number of dits
        let f = Fist {
            jitter_gap: 0.0,
            jitter_mark: 0.0,
            wpm_drift: 0.0,
            habit: None,
            pause: None,
            ..b.primary.fist.clone()
        };
        if f.fuse.is_none() || b.primary.text.is_empty() {
            continue;
        }
        let tokens = cw_core::token::encode(&b.primary.text).unwrap_or_default();
        let k = crate::keying::key_text(&tokens, &f, &mut Rng::from_seed(1));
        let mut ends = Vec::new(); // true when a space follows the character
        let mut iter = tokens.iter().peekable();
        while let Some(&t) = iter.next() {
            if t == cw_core::token::SPACE {
                continue;
            }
            ends.push(iter.peek().is_some_and(|&&n| n == cw_core::token::SPACE));
        }
        let d = 1.2 / f.wpm;
        clips += 1;
        for (w, &word_end) in k.chars.windows(2).zip(&ends) {
            let g = (w[1].t_start - w[0].t_end) / d;
            if word_end {
                assert!((g - f.word_gap).abs() < 1e-6, "word gap {g}");
            } else if (g - f.char_gap).abs() > 1e-6 {
                assert!((1.0 - 1e-6..=2.0 + 1e-6).contains(&g), "fused gap {g}");
                fused_gaps += 1;
            }
        }
    }
    assert!(clips > 30 && fused_gaps > 30, "{clips} {fused_gaps}");
}

#[test]
fn train_v8_is_deterministic() {
    let d = ScenarioDist::train_v8();
    for seed in [1u64, 77, 9000] {
        let a = serde_json::to_string(&sample_scenario(&d, seed)).unwrap_or_default();
        let b = serde_json::to_string(&sample_scenario(&d, seed)).unwrap_or_default();
        assert_eq!(a, b);
    }
}

fn v9_pairs(n: u64) -> Vec<(Scenario, Scenario)> {
    let (v8, v9) = (ScenarioDist::train_v8(), ScenarioDist::train_v9());
    (0..n)
        .map(|s| {
            (
                sample_scenario(&v8, 9000 + s),
                sample_scenario(&v9, 9000 + s),
            )
        })
        .collect()
}

#[test]
fn train_v9_is_train_v8_with_fewer_corrections() {
    let d = ScenarioDist::train_v9();
    assert_eq!(ScenarioDist::preset("train-v9"), Some(d.clone()));
    assert!((d.p_correction - 0.05).abs() < 1e-12);
    let v8 = ScenarioDist::train_v8();
    let strip = |x: &ScenarioDist| ScenarioDist {
        p_correction: 0.0,
        mix: None,
        ..x.clone()
    };
    assert_eq!(strip(&d), strip(&v8));
    let (m9, m8) = (d.mix.as_ref(), v8.mix.as_ref());
    assert_eq!(m9.map(|m| m.p), m8.map(|m| m.p));
    assert_eq!(m9.map(|m| m.with.p_correction), Some(0.05));
    assert_eq!(m9.map(|m| strip(&m.with)), m8.map(|m| strip(&m.with)));
    // train-v8 keeps the switch off and out of its JSON
    assert_eq!(v8.p_correction, 0.0);
    let old = serde_json::to_string(&v8).unwrap_or_default();
    assert!(!old.contains("p_correction"));
}

#[test]
fn train_v9_correction_share_among_hand_clips_is_005_against_015() {
    let n = 4000u64;
    let (mut hand, mut e8, mut e9) = (0u32, 0u32, 0u32);
    for (a, b) in v9_pairs(n) {
        if b.primary.fist.kind == FistKind::Machine || b.primary.text.is_empty() {
            continue;
        }
        hand += 1;
        e8 += a.primary.text.contains("<ERR>") as u32;
        e9 += b.primary.text.contains("<ERR>") as u32;
    }
    // the plain text and the original texts never contain `<ERR>`; hand > 1800, so the binomial
    // sigma is <= 0.0084 (p = 0.15) and <= 0.0051 (p = 0.05): tolerance 0.03 is > 4 sigma
    assert!(hand > 1800, "{hand}");
    let (s8, s9) = (e8 as f64 / hand as f64, e9 as f64 / hand as f64);
    assert!((s8 - 0.15).abs() < 0.03, "v8 {s8}");
    assert!((s9 - 0.05).abs() < 0.03, "v9 {s9}");
    assert!(s9 < s8 / 2.0, "{s9} {s8}");
}

#[test]
fn train_v9_differs_from_train_v8_only_in_clips_that_lose_the_correction() {
    let (mut same, mut lost, mut kept) = (0, 0, 0);
    for (a, b) in v9_pairs(1500) {
        let (ja, jb) = (
            serde_json::to_string(&a).unwrap_or_default(),
            serde_json::to_string(&b).unwrap_or_default(),
        );
        let (ea, eb) = (
            a.primary.text.contains("<ERR>"),
            b.primary.text.contains("<ERR>"),
        );
        if ja == jb {
            same += 1;
        } else {
            // a correction in train-v9 is also one in train-v8 (same draw, lower threshold)
            assert!(ea && !eb, "seed {}", a.seed);
            lost += 1;
        }
        if ea && eb {
            // kept corrections are identical clips
            assert_eq!(ja, jb, "seed {}", a.seed);
            kept += 1;
        }
    }
    assert!(
        same > 1200 && lost > 40 && kept > 20,
        "{same} {lost} {kept}"
    );
}

#[test]
fn train_v9_is_deterministic() {
    let d = ScenarioDist::train_v9();
    for seed in [1u64, 77, 9000] {
        let a = serde_json::to_string(&sample_scenario(&d, seed)).unwrap_or_default();
        let b = serde_json::to_string(&sample_scenario(&d, seed)).unwrap_or_default();
        assert_eq!(a, b);
    }
}

// ---- `train-v10-draft` (T47.9) ----

mod v10 {
    use super::*;
    use crate::plain::{gen_plain_text_v10, short_words};
    use crate::ragchew_open::corpus;
    use crate::textgen::{keyed_duration_s, RAGCHEW_V10, RAGCHEW_V6};
    use std::collections::{BTreeMap, HashSet};

    /// A word without the comma or period `punctuate` may add.
    fn bare(w: &str) -> &str {
        w.trim_end_matches([',', '.'])
    }

    /// Longest run of at least three consecutive words without a slot in a template (`None` if
    /// there is none): a phrase that the text of a clip keeps verbatim.
    fn longest_literal_run(template: &str) -> Option<String> {
        let (mut best, mut cur): (Vec<&str>, Vec<&str>) = (vec![], vec![]);
        for w in template.split(' ').chain(std::iter::once("{end}")) {
            if w.contains('{') {
                if cur.len() > best.len() {
                    best = std::mem::take(&mut cur);
                }
                cur.clear();
            } else {
                cur.push(w);
            }
        }
        (best.len() >= 3).then(|| best.join(" "))
    }

    /// Everything counted by the measurement of the text of a distribution.
    #[derive(Default)]
    struct Stats {
        n: usize,
        empty: usize,
        plain: usize,
        ragchew: usize,
        other: usize,
        /// Words of 1, 2, 3 and 4+ characters (comma and period not counted).
        len: [usize; 4],
        /// The same over the plain clips only.
        len_plain: [usize; 4],
        /// Words without a letter or digit (`=`).
        signs: usize,
        /// Word boundaries after a word of 1, 2, 3+ characters, and after a sign.
        after: [usize; 4],
        short: BTreeMap<String, usize>,
        /// Word boundaries after each word (the word is followed by another one).
        before_space: BTreeMap<String, usize>,
        /// Words longer than one character that start with `A`, `I`, `U` (the context in which the
        /// letter is not followed by a word boundary).
        starts_aiu: usize,
        sum_dur_s: f64,
        sum_chars: f64,
        sum_words: f64,
        sum_wpm: f64,
        sum_lead_in: f64,
        sum_lead_out: f64,
        hand: usize,
        qrm: usize,
        with_snr: usize,
        sum_snr: f64,
    }

    fn len_class(n: usize) -> usize {
        n.clamp(1, 4) - 1
    }

    /// `d` with the probability of plain text so small that no clip gets it, but still above zero:
    /// the draw of `p_plain_text` happens as in `d`, so the other clips are drawn exactly as there.
    fn without_plain(d: &ScenarioDist) -> ScenarioDist {
        let off = |p: f64| if p > 0.0 { f64::MIN_POSITIVE } else { p };
        let mut out = d.clone();
        out.p_plain_text = off(out.p_plain_text);
        if let Some(m) = out.mix.as_mut() {
            m.with.p_plain_text = off(m.with.p_plain_text);
        }
        out
    }

    /// Whether the clip of `seed` took the plain-text branch of `sample_scenario` (its text changes
    /// when that branch is switched off).
    fn is_plain_clip(off: &ScenarioDist, seed: u64, text: &str) -> bool {
        !text.is_empty() && sample_scenario(off, seed).primary.text != text
    }

    fn measure(d: &ScenarioDist, n: u64) -> Stats {
        let short: HashSet<&str> = short_words().into_iter().map(|x| x.1).collect();
        let off = without_plain(d);
        let runs: Vec<String> = RAGCHEW_V6
            .iter()
            .chain(RAGCHEW_V10)
            .filter_map(|t| longest_literal_run(t.1))
            .collect();
        let mut s = Stats::default();
        for seed in 0..n {
            let sc = sample_scenario(d, seed);
            let text = sc.primary.text.as_str();
            s.n += 1;
            let fist = &sc.primary.fist;
            let content = if text.is_empty() {
                sc.min_content_s
            } else if d.effective(seed).p_farnsworth > 0.0 {
                keyed_duration_s(text, fist.wpm, fist.char_gap, fist.word_gap)
            } else {
                crate::textgen::nominal_duration_s(text, fist.wpm)
            };
            let pause = fist.pause.as_ref().map_or(0.0, |p| p.seconds);
            s.sum_dur_s += sc.lead_in_s + content + pause + sc.lead_out_s;
            s.sum_chars += text.len() as f64;
            s.sum_wpm += fist.wpm;
            s.sum_lead_in += sc.lead_in_s;
            s.sum_lead_out += sc.lead_out_s;
            s.hand += usize::from(fist.kind != crate::keying::FistKind::Machine);
            s.qrm += usize::from(!sc.qrm.is_empty());
            if sc.snr_db < 100.0 {
                s.with_snr += 1;
                s.sum_snr += sc.snr_db;
            }
            let words: Vec<&str> = text.split_whitespace().collect();
            s.sum_words += words.len() as f64;
            if words.is_empty() {
                s.empty += 1;
                continue;
            }
            let is_plain = is_plain_clip(&off, seed, text);
            if is_plain {
                s.plain += 1;
            } else if runs.iter().any(|r| text.contains(r.as_str())) {
                s.ragchew += 1;
            } else {
                s.other += 1;
            }
            for (i, w) in words.iter().enumerate() {
                let b = bare(w);
                let alnum = b.chars().any(|c| c.is_ascii_alphanumeric());
                if !alnum {
                    s.signs += 1;
                } else {
                    let c = len_class(b.chars().count());
                    s.len[c] += 1;
                    if is_plain {
                        s.len_plain[c] += 1;
                    }
                    if short.contains(b) {
                        *s.short.entry(b.to_string()).or_insert(0) += 1;
                    }
                    if b.len() > 1 && b.starts_with(['A', 'I', 'U']) {
                        s.starts_aiu += 1;
                    }
                }
                if i + 1 < words.len() {
                    *s.before_space.entry(b.to_string()).or_insert(0) += 1;
                    let c = if alnum {
                        len_class(b.chars().count()).min(2)
                    } else {
                        3
                    };
                    s.after[c] += 1;
                }
            }
        }
        s
    }

    fn pct(a: usize, b: usize) -> f64 {
        100.0 * a as f64 / b.max(1) as f64
    }

    fn report(name: &str, s: &Stats) {
        let words: usize = s.len.iter().sum();
        let bounds: usize = s.after.iter().sum();
        eprintln!(
            "MEASURE {name} clips={} empty={:.2}% plain={:.2}% ragchew={:.2}% other={:.2}%",
            s.n,
            pct(s.empty, s.n),
            pct(s.plain, s.n),
            pct(s.ragchew, s.n),
            pct(s.other, s.n)
        );
        eprintln!(
            "MEASURE {name} words={words} len1={:.2}% len2={:.2}% len3={:.2}% len4+={:.2}% signs(=)={} of all tokens {:.2}%",
            pct(s.len[0], words),
            pct(s.len[1], words),
            pct(s.len[2], words),
            pct(s.len[3], words),
            s.signs,
            pct(s.signs, words + s.signs)
        );
        let wp: usize = s.len_plain.iter().sum();
        eprintln!(
            "MEASURE {name} plain-clips words={wp} len1={:.2}% len2={:.2}% len3={:.2}% len4+={:.2}%",
            pct(s.len_plain[0], wp),
            pct(s.len_plain[1], wp),
            pct(s.len_plain[2], wp),
            pct(s.len_plain[3], wp)
        );
        eprintln!(
            "MEASURE {name} boundaries={bounds} after1={:.2}% after2={:.2}% after3+={:.2}% after-sign={:.2}% (n1={} n2={} n3+={})",
            pct(s.after[0], bounds),
            pct(s.after[1], bounds),
            pct(s.after[2], bounds),
            pct(s.after[3], bounds),
            s.after[0],
            s.after[1],
            s.after[2]
        );
        let mut top: Vec<(&String, &usize)> = s.short.iter().collect();
        top.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
        let line: Vec<String> = top
            .iter()
            .take(40)
            .map(|(w, c)| format!("{w}={c}"))
            .collect();
        eprintln!("MEASURE {name} top40-short-words {}", line.join(" "));
        let after: Vec<String> = [
            "A", "I", "U", "AM", "WE", "IT", "DO", "IS", "MY", "TO", "UR", "ES", "HR", "TU", "R",
        ]
        .iter()
        .map(|w| format!("{w}={}", s.before_space.get(*w).copied().unwrap_or(0)))
        .collect();
        eprintln!(
            "MEASURE {name} boundaries-after-word {} longer-words-starting-with-A/I/U={}",
            after.join(" "),
            s.starts_aiu
        );
        let n = s.n as f64;
        eprintln!(
            "MEASURE {name} mean-clip-s={:.3} mean-text-chars={:.2} mean-words={:.2} mean-wpm={:.3} mean-lead-in={:.3} mean-lead-out={:.3} hand={:.2}% qrm={:.2}% mean-snr-db={:.3}",
            s.sum_dur_s / n,
            s.sum_chars / n,
            s.sum_words / n,
            s.sum_wpm / n,
            s.sum_lead_in / n,
            s.sum_lead_out / n,
            pct(s.hand, s.n),
            pct(s.qrm, s.n),
            s.sum_snr / s.with_snr.max(1) as f64
        );
    }

    /// Keying time of a clip's content (as `sample_scenario` reckons it) and of the whole clip.
    fn clip_seconds(d: &ScenarioDist, sc: &Scenario) -> (f64, f64) {
        let (f, text) = (&sc.primary.fist, sc.primary.text.as_str());
        let content = if text.is_empty() {
            sc.min_content_s
        } else if d.effective(sc.seed).p_farnsworth > 0.0 {
            keyed_duration_s(text, f.wpm, f.char_gap, f.word_gap)
        } else {
            crate::textgen::nominal_duration_s(text, f.wpm)
        };
        let pause = f.pause.as_ref().map_or(0.0, |p| p.seconds);
        (content, sc.lead_in_s + content + pause + sc.lead_out_s)
    }

    /// Seed-by-seed comparison of `train-v9` and `train-v10-draft`. Classes: 0 empty, 1 plain text,
    /// 2 the same text in both, 3 another text (a ragchew message was drawn). Per class: clips,
    /// sums of content and clip seconds in `train-v9` and in the draft, and the clips whose whole
    /// scenario is equal in both. Asserts what the draft keeps: everything drawn before the text
    /// (empty or not, branch, speed, fist) is equal for every seed, and a clip with the same text
    /// is the same scenario.
    fn paired(n: u64) -> [(usize, f64, f64, f64, f64, usize); 4] {
        paired_with(n, &[])
    }

    /// The seeds of the first 20 000 whose clip has the same text in `train-v9` and the draft but
    /// another scenario. Traced (review of T47.13, both seeds): the text is extended message by
    /// message (`gen_text_with`); a ragchew message drawn while extending and REJECTED as too long
    /// takes its template from another set in the two presets (`RAGCHEW_V6` against
    /// `RAGCHEW_V6` + `RAGCHEW_V10`), so it consumes another number of random values (slots, digits)
    /// and the following draws differ; the text stays equal because the next accepted message
    /// happens to be the same (16895: `5NN TU`) or because every remaining attempt is rejected too
    /// (19249). The random stream after the text is then at another place, and lead-in, lead-out
    /// and the rest are drawn from the same distributions there. The mechanism exists since the
    /// draft has `RAGCHEW_V10` (T47.9); the template set of T47.13 only moved which seeds show it.
    /// The dimensions drawn before the text are still equal (asserted for every seed).
    const SAME_TEXT_OTHER_DRAWS: [u64; 2] = [16_895, 19_249];

    /// [`paired`] where a clip with the same text but another scenario is allowed for the seeds of
    /// `allowed` only (any other such seed fails); the clips of those seeds are counted as not equal
    /// in the table. The unit test allows none (2000 seeds); the measurements over 20 000 seeds
    /// allow exactly [`SAME_TEXT_OTHER_DRAWS`], so a new case still fails.
    fn paired_with(n: u64, allowed: &[u64]) -> [(usize, f64, f64, f64, f64, usize); 4] {
        let (v9, v10) = (ScenarioDist::train_v9(), ScenarioDist::train_v10_draft());
        let (off9, off10) = (without_plain(&v9), without_plain(&v10));
        let mut out = [(0usize, 0.0, 0.0, 0.0, 0.0, 0usize); 4];
        for seed in 0..n {
            let (a, b) = (sample_scenario(&v9, seed), sample_scenario(&v10, seed));
            let (ta, tb) = (a.primary.text.as_str(), b.primary.text.as_str());
            assert_eq!(ta.is_empty(), tb.is_empty(), "seed {seed}");
            let plain = is_plain_clip(&off9, seed, ta);
            assert_eq!(plain, is_plain_clip(&off10, seed, tb), "seed {seed}");
            assert_eq!(a.primary.fist.kind, b.primary.fist.kind, "seed {seed}");
            assert_eq!(a.primary.fist.wpm, b.primary.fist.wpm, "seed {seed}");
            assert_eq!(a.min_content_s, b.min_content_s, "seed {seed}");
            let class = if ta.is_empty() {
                0
            } else if plain {
                1
            } else if ta == tb {
                2
            } else {
                3
            };
            if class == 0 || (class == 2 && !allowed.contains(&seed)) {
                assert_eq!(a, b, "seed {seed}");
            }
            let ((ca, da), (cb, db)) = (clip_seconds(&v9, &a), clip_seconds(&v10, &b));
            let o = &mut out[class];
            o.0 += 1;
            o.1 += ca;
            o.2 += cb;
            o.3 += da;
            o.4 += db;
            o.5 += usize::from(a == b);
        }
        out
    }

    #[test]
    fn draft_draws_everything_but_the_text_as_train_v9() {
        let p = paired(2000);
        // the clips with a new text are the plain and the ragchew ones only
        assert!(p[2].0 > 1500, "{p:?}");
        assert!(p[1].0 > 100 && p[3].0 > 50, "{p:?}");
    }

    /// The measurement of T47.9: 20 000 scenarios of `train-v9` and `train-v10-draft`. Run with
    /// `cargo test -p cw-sim --release measure_text_v9_v10 -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn measure_text_v9_v10() {
        report("train-v9", &measure(&ScenarioDist::train_v9(), 20_000));
        report(
            "train-v10-draft",
            &measure(&ScenarioDist::train_v10_draft(), 20_000),
        );
        let names = ["empty", "plain", "same-text", "other-text"];
        for (name, (n, ca, cb, da, db, equal)) in names
            .iter()
            .zip(paired_with(20_000, &SAME_TEXT_OTHER_DRAWS))
        {
            let k = n.max(1) as f64;
            eprintln!(
                "MEASURE paired {name} clips={n} equal-scenarios={equal} mean-content-s v9={:.3} v10={:.3} mean-clip-s v9={:.3} v10={:.3}",
                ca / k,
                cb / k,
                da / k,
                db / k
            );
        }
    }

    /// Position of the one-letter words `I`, `A`, `U` in the text of a clip (T47.13): clips whose
    /// first word is one of them (all clips, non-empty clips, and of the first `n_crop` clips the
    /// uncropped ones: the cut of `sample_crop` leaves the first character), the word after a first
    /// `I`, counts of the three letters at word position 1, 2-4 and 5 and later, and the mean keying
    /// time of the content.
    fn iau_start(name: &str, d: &ScenarioDist, n: u64, n_crop: u64) {
        let is_iau = |w: &str| ["I", "A", "U"].contains(&bare(w));
        let (mut nonempty, mut first_iau) = (0usize, 0usize);
        let mut by_letter: BTreeMap<String, usize> = BTreeMap::new();
        let mut after_i: BTreeMap<String, usize> = BTreeMap::new();
        let mut pos = [[0usize; 3]; 3];
        let (mut content_sum, mut one_letter_first) = (0.0, 0usize);
        for seed in 0..n {
            let sc = sample_scenario(d, seed);
            content_sum += clip_seconds(d, &sc).0;
            let ws: Vec<&str> = sc.primary.text.split_whitespace().collect();
            if ws.is_empty() {
                continue;
            }
            nonempty += 1;
            one_letter_first += usize::from(bare(ws[0]).chars().count() == 1);
            if is_iau(ws[0]) {
                first_iau += 1;
                *by_letter.entry(bare(ws[0]).to_string()).or_default() += 1;
                if bare(ws[0]) == "I" {
                    if let Some(w) = ws.get(1) {
                        *after_i.entry(bare(w).to_string()).or_default() += 1;
                    }
                }
            }
            for (i, w) in ws.iter().enumerate() {
                if is_iau(w) {
                    let col = match bare(w) {
                        "I" => 0,
                        "A" => 1,
                        _ => 2,
                    };
                    pos[col][if i == 0 {
                        0
                    } else if i < 4 {
                        1
                    } else {
                        2
                    }] += 1;
                }
            }
        }
        let p = |a: usize, b: usize| 100.0 * a as f64 / b.max(1) as f64;
        eprintln!(
            "MEASURE-IAU {name} clips={n} nonempty={nonempty} first-word I/A/U={first_iau} ({:.2}% of all, {:.2}% of non-empty) by letter {by_letter:?} one-letter-first={:.2}% of non-empty mean-content-s={:.3}",
            p(first_iau, n as usize),
            p(first_iau, nonempty),
            p(one_letter_first, nonempty),
            content_sum / n as f64
        );
        let mut top: Vec<(&String, &usize)> = after_i.iter().collect();
        top.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
        let total: usize = after_i.values().sum();
        let tops: Vec<String> = top
            .iter()
            .take(30)
            .map(|(w, c)| format!("{w}:{c}"))
            .collect();
        eprintln!(
            "MEASURE-IAU {name} word after a first I ({total} clips, {} distinct): {}",
            after_i.len(),
            tops.join(" ")
        );
        eprintln!(
            "MEASURE-IAU {name} counts at word position [1, 2-4, 5+]: I {:?} A {:?} U {:?}",
            pos[0], pos[1], pos[2]
        );
        let (mut seen, mut uncropped, mut uncropped_iau) = (0usize, 0usize, 0usize);
        for seed in 0..n_crop {
            let sc = sample_scenario(d, seed);
            if sc.primary.text.is_empty() {
                continue;
            }
            seen += 1;
            let (_, labels) = render(&sc);
            let cut = crate::crop::sample_crop(d.effective(seed), &labels, seed);
            let first_gone = labels.chars.first().is_some_and(|c| cut > c.t_start);
            if !first_gone {
                uncropped += 1;
                let first = sc.primary.text.split_whitespace().next().unwrap_or("");
                uncropped_iau += usize::from(is_iau(first));
            }
        }
        eprintln!(
            "MEASURE-IAU {name} first {n_crop} seeds: non-empty {seen}, uncropped {uncropped}, uncropped with first word I/A/U {uncropped_iau} ({:.2}% of uncropped, {:.2}% of all {n_crop})",
            p(uncropped_iau, uncropped),
            p(uncropped_iau, n_crop as usize)
        );
    }

    /// The measurement of T47.13. Run with
    /// `cargo test -p cw-sim --release measure_iau_start_v10 -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn measure_iau_start_v10() {
        iau_start("train-v9", &ScenarioDist::train_v9(), 20_000, 4_000);
        iau_start(
            "train-v10-draft",
            &ScenarioDist::train_v10_draft(),
            20_000,
            4_000,
        );
        let names = ["empty", "plain", "same-text", "other-text"];
        for (name, (n, ca, cb, da, db, equal)) in names
            .iter()
            .zip(paired_with(20_000, &SAME_TEXT_OTHER_DRAWS))
        {
            let k = n.max(1) as f64;
            eprintln!(
                "MEASURE-IAU paired {name} clips={n} equal-scenarios={equal} mean-content-s v9={:.3} v10={:.3} mean-clip-s v9={:.3} v10={:.3}",
                ca / k,
                cb / k,
                da / k,
                db / k
            );
        }
    }

    #[test]
    fn the_iau_measurement_runs_on_a_small_sample() {
        iau_start("train-v10-draft", &ScenarioDist::train_v10_draft(), 60, 10);
    }

    #[test]
    fn draft_is_a_preset_and_older_presets_do_not_serialise_the_flag() {
        assert_eq!(
            ScenarioDist::preset("train-v10-draft"),
            Some(ScenarioDist::train_v10_draft())
        );
        assert!(ScenarioDist::PRESET_NAMES.contains(&"train-v10-draft"));
        for name in ScenarioDist::PRESET_NAMES {
            let d = ScenarioDist::preset(name).unwrap();
            let json = serde_json::to_string(&d).unwrap();
            assert_eq!(
                json.contains("v10_text"),
                name == "train-v10-draft" || name == "train-v10" || name == "train-v11",
                "{name}"
            );
            assert_eq!(serde_json::from_str::<ScenarioDist>(&json).unwrap(), d);
            // the scenarios of a preset without the flag do not depend on it
            if name != "train-v10-draft" && name != "train-v10" && name != "train-v11" {
                assert!(!d.v10_text && d.mix.as_ref().is_none_or(|m| !m.with.v10_text));
            }
        }
    }

    #[test]
    fn draft_differs_from_train_v9_only_in_the_text_flag() {
        let (v9, v10) = (ScenarioDist::train_v9(), ScenarioDist::train_v10_draft());
        assert!(v10.v10_text && v10.v6_text);
        let mix = v10.mix.as_ref().unwrap();
        assert!(mix.with.v10_text);
        // clearing the flag everywhere gives `train-v9` back, field by field
        let mut back = v10.clone();
        back.v10_text = false;
        if let Some(m) = back.mix.as_mut() {
            m.with.v10_text = false;
        }
        assert_eq!(back, v9);
        // and the interesting fields are what `train-v9` has
        assert_eq!(v10.p_empty, v9.p_empty);
        assert_eq!(v10.wpm_core, v9.wpm_core);
        assert_eq!(v10.snr_db, v9.snr_db);
        assert_eq!(v10.fist_weights, v9.fist_weights);
        assert_eq!(v10.msg_weights, v9.msg_weights);
        assert_eq!(v10.content_s, v9.content_s);
        assert_eq!(v10.p_plain_text, v9.p_plain_text);
        assert_eq!(v10.p_correction, v9.p_correction);
    }

    #[test]
    fn draft_is_deterministic_and_its_text_can_be_keyed() {
        let d = ScenarioDist::train_v10_draft();
        for seed in 0..300 {
            let a = sample_scenario(&d, seed);
            let b = sample_scenario(&d, seed);
            assert_eq!(a, b, "seed {seed}");
            assert!(encode(&a.primary.text).is_ok(), "{}", a.primary.text);
        }
    }

    #[test]
    fn stretch_variant_adds_counter_examples_and_changes_nothing_else() {
        let (base, var) = (
            ScenarioDist::train_v10_draft(),
            ScenarioDist::train_v10_draft_stretch(),
        );
        assert!(ScenarioDist::preset("train-v10-draft-stretch").is_some());
        // the fourth arm of the trial: `train-v9` with the same stretch fields and nothing else
        let v9s = ScenarioDist::train_v9_stretch();
        assert_eq!(ScenarioDist::preset("train-v9-stretch"), Some(v9s.clone()));
        assert_eq!(
            (v9s.p_stretch, v9s.stretch_boundary_p, v9s.stretch_gap),
            (var.p_stretch, var.stretch_boundary_p, var.stretch_gap)
        );
        assert!(!v9s.v10_text);
        for seed in 0..500 {
            let mut x = sample_scenario(&v9s, seed);
            x.primary.fist.stretch = None;
            assert_eq!(
                x,
                sample_scenario(&ScenarioDist::train_v9(), seed),
                "{seed}"
            );
        }
        assert!(!ScenarioDist::PRESET_NAMES.contains(&"train-v10-draft-stretch"));
        // the flag is not written for the draft, and the variant round-trips
        let jb = serde_json::to_string(&base).unwrap();
        assert!(!jb.contains("stretch"));
        let jv = serde_json::to_string(&var).unwrap();
        assert_eq!(serde_json::from_str::<ScenarioDist>(&jv).unwrap(), var);
        let n = 20_000u64;
        let mut stretched = 0u64;
        for seed in 0..n {
            let a = sample_scenario(&base, seed);
            let mut b = sample_scenario(&var, seed);
            if let Some(st) = b.primary.fist.stretch.take() {
                stretched += 1;
                assert!(matches!(
                    b.primary.fist.kind,
                    FistKind::Straight | FistKind::Bug
                ));
                assert_eq!((st.p, st.gap), (0.08, (5.0, 9.0)));
            }
            // every other draw is the one of the draft
            assert_eq!(a, b, "seed {seed}");
        }
        let share = stretched as f64 / n as f64;
        // 15 % of the 70 % of clips that are not mixed in from `train-v2`: 0.105; binomial sigma at
        // n = 20 000 is 0.0022, tolerance 0.01
        assert!((share - 0.105).abs() < 0.01, "share {share}");
    }

    fn spec(s: &str) -> ScenarioDist {
        ScenarioDist::preset_with_params(s).unwrap().unwrap()
    }

    #[test]
    fn spec_without_parameters_is_the_preset_and_explicit_defaults_draw_the_same() {
        for name in ["train-v9", "train-v10-draft", "train-v10-draft-stretch"] {
            assert_eq!(
                ScenarioDist::preset_with_params(name).unwrap(),
                ScenarioDist::preset(name)
            );
        }
        assert_eq!(ScenarioDist::preset_with_params("nope").unwrap(), None);
        // no parameter is written to the serialised form of the presets (no digest changes)
        for name in ScenarioDist::PRESET_NAMES {
            let j = serde_json::to_string(&ScenarioDist::preset(name).unwrap()).unwrap();
            assert!(
                !j.contains("v10_p_short") && !j.contains("p_ratio") && !j.contains("ratio_gap"),
                "{name}"
            );
        }
        // short=0.38 is the constant: the same draws, clip by clip
        let (a, b) = (
            ScenarioDist::train_v10_draft(),
            spec("train-v10-draft@short=0.38"),
        );
        assert_ne!(a, b);
        for seed in 0..400 {
            assert_eq!(
                sample_scenario(&a, seed),
                sample_scenario(&b, seed),
                "{seed}"
            );
        }
    }

    #[test]
    fn v11_draft_changes_only_the_snr_of_the_clips_of_the_law() {
        let (a, b) = (
            ScenarioDist::preset("train-v10").unwrap(),
            spec("train-v11-draft"),
        );
        assert_eq!(b, spec("train-v11-draft@near=0.35@lo=-1@hi=7"));
        assert_eq!((b.snr_near_p, b.snr_near_margin), (0.35, (-1.0, 7.0)));
        let (mut changed, mut noisy, mut near) = (0, 0, 0);
        for seed in 0..3000 {
            let (x, mut y) = (sample_scenario(&a, seed), sample_scenario(&b, seed));
            if x.snr_db < NO_NOISE_SNR_DB {
                noisy += 1;
                let m = y.snr_db - snr_bound_db(y.primary.fist.wpm);
                near += usize::from((-1.0..=7.0).contains(&m));
                changed += usize::from(x.snr_db != y.snr_db);
            } else {
                assert_eq!(x.snr_db, y.snr_db, "no-noise clips keep their SNR");
            }
            // everything but the SNR is what `train-v10` draws
            y.snr_db = x.snr_db;
            assert_eq!(x, y, "{seed}");
        }
        let share = near as f64 / noisy as f64;
        assert!(
            (0.38..0.54).contains(&share),
            "share near the bound {share}"
        );
        assert!(changed as f64 / noisy as f64 > 0.25);
        // the earlier presets and `train-v10` write no field of the law
        for name in ScenarioDist::PRESET_NAMES {
            let j = serde_json::to_string(&ScenarioDist::preset(name).unwrap()).unwrap();
            assert_eq!(j.contains("snr_near"), name == "train-v11", "{name}");
        }
        assert!(serde_json::to_string(&b).unwrap().contains("snr_near_p"));
        let r: ScenarioDist = serde_json::from_str(&serde_json::to_string(&b).unwrap()).unwrap();
        assert_eq!(r, b);
    }

    #[test]
    fn v11_draft_law_matches_the_bound_fit() {
        assert!((snr_bound_db(28.0) + 12.18).abs() < 1e-12);
        assert!((snr_bound_db(14.0) + 12.18 + 3.0103).abs() < 1e-3);
        // near=0.9 at lo = hi - 0.5: the clips of the law sit in a narrow band over the bound
        let d = spec("train-v11-draft@near=0.9@lo=2@hi=2.5");
        let (mut inside, mut n) = (0, 0);
        for seed in 0..600 {
            let s = sample_scenario(&d, seed);
            if s.snr_db < NO_NOISE_SNR_DB {
                n += 1;
                let m = s.snr_db - snr_bound_db(s.primary.fist.wpm);
                inside += usize::from((2.0..=2.5).contains(&m));
            }
        }
        assert!(inside as f64 / n as f64 > 0.85);
    }

    #[test]
    fn v11_draft_measurement_arms_narrow_speed_and_conditions() {
        let d = spec("train-v11-draft@wlo=14@whi=16@clean=1");
        for seed in 0..300 {
            let s = sample_scenario(&d, seed);
            assert!(s.qrm.is_empty() && s.qrn.is_empty() && s.carriers.is_empty());
            assert_eq!(s.primary.fist.kind, FistKind::Machine);
            assert!(matches!(s.primary.fading, Fading::None));
            assert!((14.0..=16.0).contains(&s.primary.fist.wpm), "{seed}");
        }
        // without the narrowing parameters the arm is the law only
        assert_eq!(spec("train-v11-draft").wpm_core, spec("train-v10").wpm_core);
    }

    #[test]
    fn v11_spec_errors() {
        for bad in [
            "train-v11-draft@near=0",
            "train-v11-draft@near=1.5",
            "train-v11-draft@wlo=4@whi=16",
            "train-v11-draft@wlo=30@whi=60",
            "train-v11-draft@lo=3@hi=2",
            "train-v11-draft@lo=x",
            "train-v11-draft@lo=-99",
            "train-v11-draft@near=0.2@near=0.3",
            "train-v11-draft@wlo=14",
            "train-v11-draft@wlo=16@whi=14",
            "train-v11-draft@clean=0",
            "train-v11-draft@foo=1",
            "train-v10@near=0.3",
            "train-v10-draft@lo=1",
        ] {
            assert!(ScenarioDist::preset_with_params(bad).is_err(), "{bad}");
        }
        assert_eq!(ScenarioDist::preset("train-v11-draft"), None);
        // the frozen `train-v11` is the draft without parameters (the two streams are equal, pinned in tests/frozen.rs)
        assert_eq!(
            ScenarioDist::preset("train-v11").unwrap(),
            spec("train-v11-draft")
        );
        // `near=1`: every clip with noise (the arms S1 and S2 of T64.5); order of lo/hi is free
        let d = spec("train-v11-draft@hi=6@lo=-2@near=1");
        assert_eq!((d.snr_near_p, d.snr_near_margin), (1.0, (-2.0, 6.0)));
        let m = &d.mix.as_ref().unwrap().with;
        assert_eq!((m.snr_near_p, m.snr_near_margin), (1.0, (-2.0, 6.0)));
        for seed in 0..200 {
            let s = sample_scenario(&d, seed);
            if s.snr_db < NO_NOISE_SNR_DB {
                let m = s.snr_db - snr_bound_db(s.primary.fist.wpm);
                assert!((-2.0..=6.0).contains(&m), "{seed} {m}");
            }
        }
    }

    #[test]
    fn v11_check_refuses_a_bad_law_from_a_file() {
        let mut d = spec("train-v11-draft");
        assert_eq!(d.check_ratio(), Ok(()));
        d.snr_near_margin = (0.0, 0.0);
        assert_eq!(d.check_ratio(), Err(SpecError::BadSnrNear));
        let mut d = spec("train-v11-draft");
        d.snr_near_p = 1.5;
        assert_eq!(d.check_ratio(), Err(SpecError::BadSnrNear));
        let mut d = spec("train-v10");
        d.mix.as_mut().unwrap().with.snr_near_p = 0.3;
        assert_eq!(d.check_ratio(), Err(SpecError::BadSnrNear));
    }

    #[test]
    fn spec_errors() {
        for bad in [
            "train-v10-draft@short",
            "train-v10-draft@short=0",
            "train-v10-draft@short=1",
            "train-v10-draft@short=x",
            "train-v10-draft@foo=0.2",
            "train-v10-draft@short=0.2@short=0.3",
            "train-v10-draft@ratio=0.1@ratio=0.1",
            "train-v9@short=0.2",
            "train-v1@ratio=0.2",
        ] {
            assert!(ScenarioDist::preset_with_params(bad).is_err(), "{bad}");
        }
        let d = spec("train-v10-draft@short=0.20@ratio=0.15");
        assert!((d.v10_p_short - 0.20).abs() < 1e-12 && (d.p_ratio - 0.15).abs() < 1e-12);
        assert_eq!(d.ratio_gap, RATIO_GAP_RANGE);
        let mixed = d.mix.as_ref().map(|m| m.with.v10_p_short).unwrap_or(0.0);
        assert!((mixed - 0.20).abs() < 1e-12);
        assert!((spec("train-v9@ratio=0.15").p_ratio - 0.15).abs() < 1e-12);
        // the ratio fields are checked: an empty range and the combination with stretch are errors
        let mut bad = ScenarioDist::train_v10_draft();
        bad.p_ratio = 0.15;
        assert_eq!(bad.check_ratio(), Err(SpecError::BadRatioRange));
        bad.ratio_gap = (1.3, 2.0);
        assert_eq!(bad.check_ratio(), Ok(()));
        bad.p_stretch = 0.1;
        assert_eq!(bad.check_ratio(), Err(SpecError::RatioWithStretch));
        assert_eq!(
            ScenarioDist::preset_with_params("train-v10-draft-stretch@ratio=0.1"),
            Err(SpecError::RatioWithStretch)
        );
        let j = serde_json::to_string(&d).unwrap();
        assert_eq!(serde_json::from_str::<ScenarioDist>(&j).unwrap(), d);
    }

    #[test]
    fn short_word_share_follows_the_parameter() {
        let long = train_plain_words();
        let shorts = short_words();
        let set: HashSet<&str> = shorts.iter().map(|x| x.1).collect();
        let dur = |t: &str| t.len() as f64 * 0.1;
        let share = |p: f64| {
            let (mut n, mut k) = (0usize, 0usize);
            for seed in 0..600 {
                let mut rng = Rng::from_seed(seed);
                let m = gen_plain_text_v10_with(&long, &shorts, p, &dur, 12.0, 15.0, &mut rng);
                for w in m.text.split(' ') {
                    n += 1;
                    k += usize::from(set.contains(w));
                }
            }
            k as f64 / n as f64
        };
        let (lo, hi) = (share(0.20), share(0.38));
        assert!(hi - lo > 0.10, "{lo} {hi}");
        // the unparametrised text is the one at the constant
        let mut r1 = Rng::from_seed(5);
        let mut r2 = Rng::from_seed(5);
        assert_eq!(
            gen_plain_text_v10(&long, &shorts, &dur, 12.0, 15.0, &mut r1),
            gen_plain_text_v10_with(&long, &shorts, V10_P_SHORT, &dur, 12.0, 15.0, &mut r2)
        );
        // and in whole clips the parameter changes plain texts only
        let (a, b) = (
            spec("train-v10-draft@short=0.20"),
            ScenarioDist::train_v10_draft(),
        );
        let diff = (0..2000)
            .filter(|&s| sample_scenario(&a, s).primary.text != sample_scenario(&b, s).primary.text)
            .count();
        assert!(diff > 20, "{diff}");
    }

    #[test]
    fn ratio_clips_have_a_small_word_gap_ratio_and_change_nothing_else() {
        let base = ScenarioDist::train_v10_draft();
        let var = spec("train-v10-draft@ratio=0.15");
        let n = 20_000u64;
        let mut hit = 0u64;
        for seed in 0..n {
            let a = sample_scenario(&base, seed);
            let mut b = sample_scenario(&var, seed);
            assert_eq!(b, sample_scenario(&var, seed), "determinism {seed}");
            if b.primary.fist.word_gap != a.primary.fist.word_gap {
                hit += 1;
                assert!(matches!(
                    b.primary.fist.kind,
                    FistKind::Straight | FistKind::Bug
                ));
                let r = b.primary.fist.word_gap / b.primary.fist.char_gap;
                assert!((1.3 - 1e-9..=2.0 + 1e-9).contains(&r), "ratio {r}");
                // the text, the SNR and the primary station are the draft's; only the keying gap
                // (and through the clip length the interferers, which are drawn for that length,
                // and the draws after them) moves
                b.primary.fist.word_gap = a.primary.fist.word_gap;
                assert_eq!(a.primary, b.primary, "seed {seed}");
                assert_eq!((a.snr_db, a.noise), (b.snr_db, b.noise), "{seed}");
            } else {
                // every other draw is the one of the draft
                assert_eq!(a, b, "seed {seed}");
            }
        }
        // 15 % of the 70 % of clips of the main part: 0.105 (sigma 0.0022 at n = 20 000)
        let share = hit as f64 / n as f64;
        assert!((share - 0.105).abs() < 0.01, "share {share}");
    }

    #[test]
    fn longest_literal_run_stops_at_slots() {
        assert_eq!(
            longest_literal_run("A B {c} C D E F {n} G"),
            Some("C D E F".to_string())
        );
        assert_eq!(longest_literal_run("A B {c} C"), None);
        assert_eq!(
            longest_literal_run("HW DO U COPY ME?"),
            Some("HW DO U COPY ME?".to_string())
        );
    }

    #[test]
    fn draft_has_more_short_words_and_more_spaces_after_them_than_train_v9() {
        let (a, b) = (
            measure(&ScenarioDist::train_v9(), 3000),
            measure(&ScenarioDist::train_v10_draft(), 3000),
        );
        report("test train-v9", &a);
        report("test train-v10-draft", &b);
        let words = |s: &Stats| s.len.iter().sum::<usize>();
        let pl = |s: &Stats| s.len_plain.iter().sum::<usize>();
        // the plain clips: the target of 40-50 % short words (1-3 characters) in the text
        let short_share = |s: &Stats| pct(s.len_plain[..3].iter().sum(), pl(s));
        assert!(
            short_share(&b) > 40.0 && short_share(&b) < 60.0,
            "{}",
            short_share(&b)
        );
        assert!(short_share(&a) < 5.0, "{}", short_share(&a));
        // the one-letter words of ordinary text (A, I, U): absent before, frequent now
        let aiu = |s: &Stats| {
            ["A", "I", "U"]
                .iter()
                .map(|w| s.short.get(*w).copied().unwrap_or(0))
                .sum::<usize>()
        };
        assert!(aiu(&a) < 5 && aiu(&b) > 150, "{} {}", aiu(&a), aiu(&b));
        assert!(pct(b.len[0], words(&b)) > 1.1 * pct(a.len[0], words(&a)));
        // boundaries after a one-letter and a two-letter word (all clips: plain text is about 10 %
        // of them and the ragchew messages 5 %, so the rise is modest)
        let bounds = |s: &Stats| s.after.iter().sum::<usize>();
        assert!(pct(b.after[0], bounds(&b)) > 1.15 * pct(a.after[0], bounds(&a)));
        assert!(pct(b.after[1], bounds(&b)) > 1.15 * pct(a.after[1], bounds(&a)));
        // the share of the kinds of clips and the empty clips did not move (same kinds, same draws)
        assert!((pct(a.empty, a.n) - pct(b.empty, b.n)).abs() < 1.5);
        assert!((pct(a.plain, a.n) - pct(b.plain, b.n)).abs() < 2.0);
        // the non-text dimensions did not move
        let (na, nb) = (a.n as f64, b.n as f64);
        assert!((a.sum_wpm / na - b.sum_wpm / nb).abs() < 0.6);
        assert!((a.sum_snr / a.with_snr as f64 - b.sum_snr / b.with_snr as f64).abs() < 0.7);
        assert!((a.sum_lead_in / na - b.sum_lead_in / nb).abs() < 0.1);
        assert!((pct(a.hand, a.n) - pct(b.hand, b.n)).abs() < 2.5);
        assert!((pct(a.qrm, a.n) - pct(b.qrm, b.n)).abs() < 2.5);
        assert!((a.sum_dur_s / na - b.sum_dur_s / nb).abs() < 1.5);
    }

    /// Length of the word sequences compared with the evaluation corpus: no `EVAL_NGRAM` consecutive
    /// words of a sentence of `ragchew_open_sentences.txt` may occur in a template or a clip.
    const EVAL_NGRAM: usize = 4;

    /// The words of `text` in runs broken at the slots (`{...}`) and at `=` (a phrase boundary), each
    /// word without the `,` `.` `?` after it. A correction prefix (`WO<ERR>`) is left out, so the
    /// corrected text is what is compared.
    fn runs(text: &str) -> Vec<Vec<&str>> {
        let mut out = vec![Vec::new()];
        for w in text.split_whitespace() {
            if w.contains('{') || w == "=" {
                out.push(Vec::new());
            } else if !w.ends_with("<ERR>") {
                if let Some(run) = out.last_mut() {
                    run.push(w.trim_end_matches([',', '.', '?']));
                }
            }
        }
        out
    }

    /// Every window of [`EVAL_NGRAM`] consecutive words inside one run of `text`.
    fn ngrams(text: &str) -> Vec<String> {
        runs(text)
            .iter()
            .flat_map(|r| r.windows(EVAL_NGRAM).map(|w| w.join(" ")))
            .collect()
    }

    /// All [`EVAL_NGRAM`]-word windows of the evaluation corpus.
    fn evaluation_ngrams() -> HashSet<String> {
        let out: HashSet<String> = corpus()
            .categories
            .iter()
            .flat_map(|c| c.1.iter())
            .flat_map(|t| ngrams(t))
            .collect();
        assert!(out.len() > 1000, "{}", out.len());
        out
    }

    /// The first window of `text` that is a window of the evaluation corpus.
    fn copied_ngram(text: &str, eval: &HashSet<String>) -> Option<String> {
        ngrams(text).into_iter().find(|g| eval.contains(g))
    }

    #[test]
    fn the_copy_check_finds_a_part_of_a_corpus_sentence() {
        let eval = evaluation_ngrams();
        // four words from the middle of a longer run of the corpus, between other words, next to
        // a slot and with punctuation: the earlier check (the whole run between slots) missed this
        let sentence = corpus()
            .categories
            .iter()
            .flat_map(|c| c.1.iter())
            .find(|t| runs(t).iter().any(|r| r.len() >= 6))
            .copied()
            .unwrap_or_default();
        let run = runs(sentence)
            .into_iter()
            .find(|r| r.len() >= 6)
            .unwrap_or_default();
        let part = run[1..1 + EVAL_NGRAM].join(" ");
        for text in [
            format!("{{n}} OK {part}? HR"),
            format!("SO {part} {{q}}"),
            format!("= {part}, ES"),
        ] {
            assert_eq!(
                copied_ngram(&text, &eval),
                Some(part.replace(',', "")),
                "{text}"
            );
        }
        // a correction inside the copied words does not hide them
        let mut w: Vec<String> = part.split(' ').map(str::to_string).collect();
        w[1] = format!("{}<ERR> {}", &w[1][..1], w[1]);
        assert!(copied_ngram(&w.join(" "), &eval).is_some());
        // ordinary short sequences are not flagged
        assert_eq!(copied_ngram("I AM {n} = MY QTH IS {q}", &eval), None);
    }

    #[test]
    fn templates_do_not_copy_the_evaluation_corpus() {
        let eval = evaluation_ngrams();
        for (_, t) in RAGCHEW_V10 {
            assert_eq!(copied_ngram(t, &eval), None, "template {t:?}");
        }
    }

    /// Review of T47.13: how often the plain text of the draft (200 000 texts of 20 to 60 s at 25 WPM)
    /// and the first ragchew message (200 000) contain a 4-word window of the evaluation corpus, and
    /// how many of the first 40 000 clips do. The plain text joins random words, so a window can
    /// arise by chance (`I WENT` + `TO THE`); the count is printed, only the first messages (whole
    /// templates) must have none. Run with
    /// `cargo test -p cw-sim --release --lib measure_copy_rate_v10 -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn measure_copy_rate_v10() {
        let eval = evaluation_ngrams();
        let (long, short) = (crate::plain::train_plain_words(), short_words());
        let (mut plain, mut plain_open, mut first) = (0usize, 0usize, 0usize);
        let mut seen: BTreeMap<String, usize> = BTreeMap::new();
        for seed in 0..200_000u64 {
            let dur = |t: &str| crate::textgen::nominal_duration_s(t, 25.0);
            let m = crate::plain::gen_plain_text_v10(
                &long,
                &short,
                &dur,
                20.0,
                60.0,
                &mut cw_core::rng::Rng::from_seed(seed),
            );
            if let Some(g) = copied_ngram(&m.text, &eval) {
                plain += 1;
                plain_open += usize::from(m.text.starts_with(&g));
                *seen.entry(g).or_default() += 1;
            }
            let f = crate::textgen::gen_first_message_v10(
                crate::textgen::MessageKind::Ragchew,
                &mut cw_core::rng::Rng::from_seed(seed),
            );
            first += usize::from(copied_ngram(&f.text, &eval).is_some());
        }
        let d = ScenarioDist::train_v10_draft();
        let clips = (0..40_000)
            .filter(|&seed| copied_ngram(&sample_scenario(&d, seed).primary.text, &eval).is_some())
            .count();
        eprintln!(
            "MEASURE-COPY plain texts with a window {plain} of 200000 ({plain_open} at the start of the text) {seen:?}; \
             first ragchew messages {first} of 200000; clips {clips} of 40000"
        );
        assert_eq!(first, 0);
    }

    #[test]
    fn no_clip_of_the_draft_contains_a_sentence_of_the_evaluation_corpus() {
        let eval = evaluation_ngrams();
        let d = ScenarioDist::train_v10_draft();
        for seed in 0..4000 {
            let sc = sample_scenario(&d, seed);
            assert_eq!(
                copied_ngram(&sc.primary.text, &eval),
                None,
                "seed {seed}: {:?}",
                sc.primary.text
            );
        }
    }
}

/// T47.11: what the clip start of a training distribution looks like (speed of the keying, lead-in,
/// crop, the first word of the text). Measurement only: no assertion on the numbers, one on the
/// bookkeeping.
mod start_v11 {
    use super::*;
    use crate::crop::sample_crop;
    use crate::keying::FistKind;
    use std::collections::BTreeMap;

    fn pct(a: usize, b: usize) -> f64 {
        100.0 * a as f64 / b.max(1) as f64
    }

    /// Prints the `MEASURE` lines of `d` over `n` scenarios; the crop is measured on the first
    /// `n_crop` of them (it needs the rendered labels).
    fn measure_start(name: &str, d: &ScenarioDist, n: u64, n_crop: u64) {
        let (mut empty, mut hand) = (0usize, 0usize);
        // speed of the primary station in bins of 5 WPM from 5 (the last bin is 50+)
        let mut wpm_bins = [0usize; 10];
        let mut wpm_machine_bins = [0usize; 10];
        let (mut ge36, mut ge40, mut ge45, mut in40_45) = (0usize, 0usize, 0usize, 0usize);
        let mut machine_ge40 = 0usize;
        let mut machine = 0usize;
        // lead-in: <0.5, 0.5-1, 1-1.4, 1.4-1.6, 1.6-2, 2-5, 5-20
        let edges = [0.5, 1.0, 1.4, 1.6, 2.0, 5.0, 20.1];
        let mut lead = [0usize; 7];
        let mut lead_sum = 0.0;
        let mut words = [0usize; 4];
        let mut later = [0usize; 4];
        let mut first_chars: BTreeMap<char, usize> = BTreeMap::new();
        let mut first_words: BTreeMap<String, usize> = BTreeMap::new();
        // one-character words after the first one (review of T47.11: which letters they are)
        let mut later_one: BTreeMap<String, usize> = BTreeMap::new();
        let (mut one_letter_first, mut t_first, mut e_first, mut t_first_fast) = (0, 0, 0, 0);
        let mut nonempty = 0usize;
        for seed in 0..n {
            let sc = sample_scenario(d, seed);
            let f = &sc.primary.fist;
            if sc.primary.text.is_empty() {
                empty += 1;
                continue;
            }
            nonempty += 1;
            let is_machine = f.kind == FistKind::Machine;
            hand += usize::from(!is_machine);
            machine += usize::from(is_machine);
            let b = ((f.wpm / 5.0).floor() as usize).clamp(1, 10) - 1;
            wpm_bins[b] += 1;
            wpm_machine_bins[b] += usize::from(is_machine);
            ge36 += usize::from(f.wpm >= 36.0);
            ge40 += usize::from(f.wpm >= 40.0);
            ge45 += usize::from(f.wpm >= 45.0);
            in40_45 += usize::from(f.wpm >= 40.0 && f.wpm <= 45.0);
            machine_ge40 += usize::from(is_machine && f.wpm >= 40.0);
            lead_sum += sc.lead_in_s;
            lead[edges.iter().position(|e| sc.lead_in_s < *e).unwrap_or(6)] += 1;
            let ws: Vec<&str> = sc.primary.text.split_whitespace().collect();
            let class = |w: &str| w.trim_end_matches([',', '.']).chars().count().clamp(1, 4) - 1;
            words[class(ws[0])] += 1;
            for w in &ws[1..] {
                later[class(w)] += 1;
                if class(w) == 0 {
                    *later_one
                        .entry(w.trim_end_matches([',', '.']).to_string())
                        .or_default() += 1;
                }
            }
            let c0 = ws[0].chars().next().unwrap_or(' ');
            *first_chars.entry(c0).or_default() += 1;
            *first_words
                .entry(ws[0].trim_end_matches([',', '.']).to_string())
                .or_default() += 1;
            one_letter_first += usize::from(class(ws[0]) == 0);
            t_first += usize::from(c0 == 'T');
            e_first += usize::from(c0 == 'E');
            t_first_fast += usize::from(c0 == 'T' && f.wpm >= 40.0);
        }
        eprintln!(
            "MEASURE {name} clips={n} empty={:.2}% nonempty={nonempty} hand={:.2}% machine={machine}",
            pct(empty, n as usize),
            pct(hand, nonempty)
        );
        eprintln!(
            "MEASURE {name} wpm>=36 {:.2}% wpm>=40 {:.2}% wpm>=45 {:.2}% wpm40-45 {:.2}% machine&wpm>=40 {:.2}% of machine",
            pct(ge36, nonempty),
            pct(ge40, nonempty),
            pct(ge45, nonempty),
            pct(in40_45, nonempty),
            pct(machine_ge40, machine)
        );
        let bins: Vec<String> = wpm_bins
            .iter()
            .zip(&wpm_machine_bins)
            .enumerate()
            .map(|(i, (a, m))| {
                format!(
                    "{}-{}:{:.1}%({:.1}%)",
                    5 * (i + 1),
                    5 * (i + 2),
                    pct(*a, nonempty),
                    pct(*m, machine)
                )
            })
            .collect();
        eprintln!(
            "MEASURE {name} wpm bins (all, machine only): {}",
            bins.join(" ")
        );
        let ls: Vec<String> = lead
            .iter()
            .enumerate()
            .map(|(i, c)| format!("<{}:{:.2}%", edges[i], pct(*c, nonempty)))
            .collect();
        eprintln!(
            "MEASURE {name} lead-in mean {:.3} s, bins {}",
            lead_sum / nonempty.max(1) as f64,
            ls.join(" ")
        );
        let (nw, nl) = (words.iter().sum::<usize>(), later.iter().sum::<usize>());
        eprintln!(
            "MEASURE {name} first word len1={:.2}% len2={:.2}% len3={:.2}% len4+={:.2}% | later words len1={:.2}% len2={:.2}% len3={:.2}% len4+={:.2}%",
            pct(words[0], nw), pct(words[1], nw), pct(words[2], nw), pct(words[3], nw),
            pct(later[0], nl), pct(later[1], nl), pct(later[2], nl), pct(later[3], nl)
        );
        eprintln!(
            "MEASURE {name} text starts with: one-letter word {:.2}%, T {:.2}%, E {:.2}%; T at wpm>=40: {t_first_fast} clips ({:.3}% of nonempty)",
            pct(one_letter_first, nonempty),
            pct(t_first, nonempty),
            pct(e_first, nonempty),
            pct(t_first_fast, nonempty)
        );
        let mut top: Vec<(&String, &usize)> = first_words.iter().collect();
        top.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
        let tops: Vec<String> = top
            .iter()
            .take(25)
            .map(|(w, c)| format!("{w}:{:.2}%", pct(**c, nonempty)))
            .collect();
        eprintln!("MEASURE {name} first words: {}", tops.join(" "));
        let iau: Vec<String> = ["I", "A", "U", "E"]
            .iter()
            .map(|w| format!("{w}:{}", first_words.get(*w).copied().unwrap_or(0)))
            .collect();
        eprintln!(
            "MEASURE {name} first word I/A/U/E (clips): {}",
            iau.join(" ")
        );
        let n_later_one: usize = later_one.values().sum();
        let mut lo: Vec<(&String, &usize)> = later_one.iter().collect();
        lo.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
        let los: Vec<String> = lo
            .iter()
            .take(24)
            .map(|(w, c)| format!("{w}:{:.2}%", pct(**c, n_later_one)))
            .collect();
        eprintln!(
            "MEASURE {name} later one-character words ({n_later_one}, share of them): {}",
            los.join(" ")
        );
        let mut fc: Vec<(&char, &usize)> = first_chars.iter().collect();
        fc.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
        let fcs: Vec<String> = fc
            .iter()
            .take(12)
            .map(|(w, c)| format!("{w}:{:.1}%", pct(**c, nonempty)))
            .collect();
        eprintln!("MEASURE {name} first chars: {}", fcs.join(" "));
        // crop: needs the rendered labels
        let (mut cropped, mut crop_sum, mut seen) = (0usize, 0.0, 0usize);
        let mut crop_hits_first_word = 0usize;
        for seed in 0..n_crop {
            let sc = sample_scenario(d, seed);
            if sc.primary.text.is_empty() {
                continue;
            }
            seen += 1;
            let (_, labels) = render(&sc);
            let cut = sample_crop(d.effective(seed), &labels, seed);
            if cut > 0.0 {
                cropped += 1;
                crop_sum += cut;
                // the first character of the text is gone when the cut is later than its start
                if labels.chars.first().is_some_and(|c| cut > c.t_start) {
                    crop_hits_first_word += 1;
                }
            }
        }
        eprintln!(
            "MEASURE {name} crop over {seen} non-empty clips: cropped {:.2}% mean cut {:.2} s, first character removed {:.2}%",
            pct(cropped, seen),
            crop_sum / cropped.max(1) as f64,
            pct(crop_hits_first_word, seen)
        );
    }

    /// The measurement of T47.11. Run with
    /// `cargo test -p cw-sim --release measure_start_v9 -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn measure_start_v9() {
        measure_start("train-v9", &ScenarioDist::train_v9(), 20_000, 2_000);
        measure_start(
            "train-v10-draft",
            &ScenarioDist::train_v10_draft(),
            20_000,
            2_000,
        );
    }

    #[test]
    fn the_measurement_runs_on_a_small_sample() {
        measure_start("train-v9", &ScenarioDist::train_v9(), 60, 10);
    }
}
