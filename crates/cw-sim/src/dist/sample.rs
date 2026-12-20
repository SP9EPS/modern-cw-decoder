//! Drawing one scenario from a distribution.

use super::*;

pub(super) fn uni(r: (f64, f64), rng: &mut Rng) -> f64 {
    rng.range(r.0, r.1)
}

pub(super) fn fist_kind(i: usize) -> FistKind {
    [
        FistKind::Machine,
        FistKind::Paddle,
        FistKind::Bug,
        FistKind::Straight,
    ][i]
}

/// Fist parameters for a kind (used by `sample_scenario` and the benchmark).
pub fn sample_fist(kind: FistKind, wpm: f64, rng: &mut Rng) -> Fist {
    let mut f = Fist::machine(wpm);
    f.kind = kind;
    match kind {
        FistKind::Machine => {}
        FistKind::Paddle => {
            f.dah_ratio = rng.range(2.8, 3.3);
            f.char_gap = rng.range(2.5, 5.0);
            f.word_gap = rng.range(6.0, 12.0);
            f.jitter_gap = rng.range(0.02, 0.15);
            f.wpm_drift = rng.range(0.0, 0.01);
        }
        FistKind::Bug => {
            f.dah_ratio = rng.range(2.8, 5.0);
            f.intra_gap = rng.range(0.8, 1.2);
            f.char_gap = rng.range(2.5, 6.0);
            f.word_gap = rng.range(6.0, 14.0);
            f.jitter_mark = rng.range(0.08, 0.2);
            f.jitter_gap = rng.range(0.08, 0.2);
            f.wpm_drift = rng.range(0.0, 0.02);
        }
        FistKind::Straight => {
            f.dah_ratio = rng.range(2.5, 4.0);
            f.intra_gap = rng.range(0.8, 1.5);
            f.char_gap = rng.range(2.5, 6.0);
            f.word_gap = rng.range(6.0, 14.0);
            f.jitter_mark = rng.range(0.1, 0.25);
            f.jitter_gap = rng.range(0.1, 0.3);
            f.wpm_drift = rng.range(0.0, 0.03);
        }
    }
    f
}

pub(super) fn sample_fading(weights: &[f64; 4], rng: &mut Rng) -> Fading {
    match rng.choose_weighted(weights) {
        0 => Fading::None,
        1 => Fading::Sine {
            depth_db: rng.range(6.0, 30.0),
            period_s: rng.range(1.0, 10.0),
            phase: rng.range(0.0, 2.0 * PI),
        },
        2 => Fading::Rayleigh {
            doppler_hz: rng.log_uniform(0.05, 1.5),
        },
        _ => Fading::Rician {
            k_db: rng.range(0.0, 12.0),
            doppler_hz: rng.log_uniform(0.05, 1.5),
        },
    }
}

pub(super) fn sample_wpm(d: &ScenarioDist, rng: &mut Rng) -> f64 {
    if rng.bool(d.p_wpm_core) {
        uni(d.wpm_core, rng)
    } else {
        uni(d.wpm_wide, rng)
    }
}

pub(super) fn sample_fist_full(d: &ScenarioDist, wpm: f64, mid_gap: bool, rng: &mut Rng) -> Fist {
    let kind = fist_kind(rng.choose_weighted(&d.fist_weights));
    let mut f = sample_fist(kind, wpm, rng);
    if kind == FistKind::Machine && rng.bool(0.3) {
        f.char_gap = rng.range(3.0, 5.0);
        f.word_gap = rng.range(7.0, 12.0);
    }
    apply_operator_traits(d, &mut f, mid_gap, rng);
    f
}

/// Habits, Farnsworth spacing and a short word gap (T11.2, T11.3). Each draw happens only when its
/// probability is above zero, so the original presets draw exactly what they always drew.
pub(super) fn apply_operator_traits(d: &ScenarioDist, f: &mut Fist, primary: bool, rng: &mut Rng) {
    let mid_gap = primary;
    if d.p_habit > 0.0 && f.kind != FistKind::Machine && rng.bool(d.p_habit) {
        f.habit = Some(Habit {
            corr: uni(d.habit_corr, rng),
            dit_scale: uni(d.habit_dit_scale, rng),
        });
    }
    let mut stretched = false;
    if d.p_farnsworth > 0.0 && rng.bool(d.p_farnsworth) {
        f.char_gap = uni(d.farn_char_gap, rng);
        f.word_gap = f.char_gap * 7.0 / 3.0;
        stretched = true;
    } else if d.p_short_word_gap > 0.0 && rng.bool(d.p_short_word_gap) {
        f.word_gap = uni(d.short_word_gap, rng);
        stretched = true;
    }
    // `train-v7`: a medium word gap, only for the clips the draws above left alone; the
    // conditional probability makes `p_gap_mid` the share of all clips.
    if mid_gap && d.p_gap_mid > 0.0 && !stretched {
        let free = (1.0 - d.p_farnsworth) * (1.0 - d.p_short_word_gap);
        // an own stream (`fork` takes nothing from `rng`): the clips that do not get a medium
        // gap are drawn exactly as in `train-v6`
        let mut g = rng.fork(GAP_MID_STREAM);
        if free > 0.0 && g.bool((d.p_gap_mid / free).min(1.0)) {
            f.word_gap = uni(d.gap_mid, &mut g);
            f.char_gap = f.char_gap.min(f.word_gap / MID_GAP_RATIO);
        }
    }
    // `train-v8`: fused letters and short dahs, primary station only, each from its own stream
    // (`fork` takes nothing from `rng`), so the clips that get neither are drawn as in `train-v7`.
    if primary && d.p_fuse > 0.0 && f.kind != FistKind::Machine {
        // hand fists are the share `hand` of all clips: the conditional probability makes
        // `p_fuse` the share of all clips
        let total: f64 = d.fist_weights.iter().sum();
        let hand = (total - d.fist_weights[0]) / total;
        let mut g = rng.fork(FUSE_STREAM);
        if hand > 0.0 && g.bool((d.p_fuse / hand).min(1.0)) {
            f.fuse = Some(Fuse {
                p: d.fuse_boundary_p,
                gap: d.fuse_gap,
                seed: g.next_u64(),
            });
        }
    }
    // `train-v10-draft` counter-examples (T47.15): stretched gaps inside words, straight key and bug
    // only, from an own stream, so the clips without them are drawn as in `train-v10-draft`.
    if primary && d.p_stretch > 0.0 && matches!(f.kind, FistKind::Straight | FistKind::Bug) {
        let total: f64 = d.fist_weights.iter().sum();
        let share = (d.fist_weights[2] + d.fist_weights[3]) / total;
        let mut g = rng.fork(STRETCH_STREAM);
        if share > 0.0 && g.bool((d.p_stretch / share).min(1.0)) {
            f.stretch = Some(Fuse {
                p: d.stretch_boundary_p,
                gap: d.stretch_gap,
                seed: g.next_u64(),
            });
        }
    }
    // T47.19: a small ratio word gap / character gap (hand keying, correct label), from an own
    // stream; the character gap is kept and the word gap is set last, after every other rule.
    if primary && d.p_ratio > 0.0 && matches!(f.kind, FistKind::Straight | FistKind::Bug) {
        let total: f64 = d.fist_weights.iter().sum();
        let share = (d.fist_weights[2] + d.fist_weights[3]) / total;
        let mut g = rng.fork(RATIO_STREAM);
        if share > 0.0 && g.bool((d.p_ratio / share).min(1.0)) {
            f.word_gap = f.char_gap * uni(d.ratio_gap, &mut g);
        }
    }
    if primary && d.p_short_dah > 0.0 {
        let mut g = rng.fork(SHORT_DAH_STREAM);
        if g.bool(d.p_short_dah) {
            f.dah_ratio = uni(d.short_dah, &mut g);
        }
    }
}

pub(super) fn sample_tx(d: &ScenarioDist, freq_hz: f64, rng: &mut Rng) -> TxParams {
    let rise = uni(d.rise_ms, rng);
    let fall = rise * rng.range(0.7, 1.5);
    TxParams {
        rise_ms: rise,
        fall_ms: fall,
        ..TxParams::clean(freq_hz)
    }
}

pub(super) fn sample_qrm(
    d: &ScenarioDist,
    freq_offset: f64,
    rel_db: f64,
    f0: f64,
    total_s: f64,
    rng: &mut Rng,
) -> QrmStation {
    let wpm = uni(d.wpm_wide, rng);
    // an interfering station keeps the spacing of `train-v6` (the medium gap is for the labelled one)
    let fist = sample_fist_full(d, wpm, false, rng);
    let fading = sample_fading(&d.fading_weights, rng);
    let text = gen_text_for_duration(&d.msg_weights, wpm, total_s, total_s + 5.0, rng).text;
    let start_s = rng.range(-3.0, total_s * 0.7);
    let tx = sample_tx(d, f0 + freq_offset, rng);
    QrmStation {
        station: Station {
            text,
            fist,
            tx,
            fading,
        },
        rel_db,
        start_s,
    }
}

/// Draw a scenario; all parameters come from `Rng::from_seed(seed).fork(900)`.
pub fn sample_scenario(d: &ScenarioDist, seed: u64) -> Scenario {
    let d = d.effective(seed);
    let mut rng = Rng::from_seed(seed).fork(900);
    let rng = &mut rng;
    let empty = rng.bool(d.p_empty);
    let min_content_s = if empty { rng.range(3.0, 8.0) } else { 0.0 };
    let mut wpm = sample_wpm(d, rng);
    let mut fist = sample_fist_full(d, wpm, true, rng);
    if d.fist_wpm_ranges {
        let (_, lo, hi) = FIST_WPM_RANGES
            .iter()
            .copied()
            .find(|r| r.0 == fist.kind)
            .unwrap_or((FistKind::Machine, 8.0, 50.0));
        if wpm < lo || wpm > hi {
            wpm = rng.range(lo, hi);
            fist.wpm = wpm;
        }
    }
    // Farnsworth and wide gaps stretch the keying: target the text length at an effective speed
    // (a text of 12 dits per character at nominal gaps; only when the preset uses Farnsworth)
    let text_wpm = if d.p_farnsworth > 0.0 {
        wpm * 12.0 / (9.0 + fist.char_gap)
    } else {
        wpm
    };
    // A long clip draws its target length uniformly from `content_long_s` and aims at it (the
    // text generator stops as soon as it reaches the minimum, so a plain (min, max) range would
    // give clips of about `min` only).
    let (content_min, content_max) =
        if !empty && d.p_long_content > 0.0 && rng.bool(d.p_long_content) {
            let target = uni(d.content_long_s, rng);
            (target, target + 5.0)
        } else {
            d.content_s
        };
    let (text, callsigns) = if empty {
        (String::new(), vec![])
    } else if d.p_plain_text > 0.0 && rng.bool(d.p_plain_text) {
        let dur = |t: &str| nominal_duration_s(t, text_wpm);
        let mut m = if d.v10_text {
            gen_plain_text_v10_with(
                &train_plain_words(),
                &short_words(),
                if d.v10_p_short > 0.0 {
                    d.v10_p_short
                } else {
                    V10_P_SHORT
                },
                &dur,
                content_min,
                content_max,
                rng,
            )
        } else if d.train_plain_list {
            gen_plain_text_from(&train_plain_words(), &dur, content_min, content_max, rng)
        } else {
            gen_plain_text(&dur, content_min, content_max, rng)
        };
        if d.v6_text {
            m.text = punctuate(&m.text, rng);
        }
        (m.text, m.callsigns)
    } else if d.v6_text {
        let m = if d.v10_text {
            gen_text_for_duration_v10(&d.msg_weights, text_wpm, content_min, content_max, rng)
        } else {
            gen_text_for_duration_v6(&d.msg_weights, text_wpm, content_min, content_max, rng)
        };
        (m.text, m.callsigns)
    } else {
        let m = gen_text_for_duration(&d.msg_weights, text_wpm, content_min, content_max, rng);
        (m.text, m.callsigns)
    };
    let p_correction = if d.p_correction > 0.0 {
        d.p_correction
    } else {
        P_CORRECTION
    };
    let text = if d.v6_text && !empty && fist.kind != FistKind::Machine && rng.bool(p_correction) {
        add_correction(&text, rng)
    } else {
        text
    };
    let lead_in_s = if d.p_lead_in_alt > 0.0 && rng.bool(d.p_lead_in_alt) {
        uni(d.lead_in_alt_s, rng)
    } else {
        uni(d.lead_in_s, rng)
    };
    let lead_out_s = if d.p_lead_out_alt > 0.0 && rng.bool(d.p_lead_out_alt) {
        uni(d.lead_out_alt_s, rng)
    } else {
        uni(d.lead_out_s, rng)
    };
    let word_gaps = text.split_whitespace().count().saturating_sub(1);
    if d.p_pause > 0.0 && word_gaps > 0 && rng.bool(d.p_pause) {
        fist.pause = Some(Pause {
            word: rng.int_range(0, word_gaps as i64) as usize,
            seconds: uni(d.pause_s, rng),
        });
    }
    let pause_s = fist.pause.as_ref().map_or(0.0, |p| p.seconds);
    let mut freq_hz = uni(d.freq_hz, rng);
    let mut noise = NoiseSource::Awgn;
    // real band noise: the draws happen only with an index and `p_real_noise > 0`, so every
    // earlier preset draws exactly as before
    if d.p_real_noise > 0.0 {
        if let Some(idx) = d.noise_index.as_deref().and_then(NoiseIndex::cached) {
            if rng.bool(d.p_real_noise) {
                let seg = &idx.segments[rng.int_range(0, idx.segments.len() as i64) as usize];
                let width = seg.pass_hi_hz - seg.pass_lo_hz;
                freq_hz = if width < 250.0 {
                    (seg.pass_lo_hz + seg.pass_hi_hz) / 2.0
                } else {
                    rng.range(seg.pass_lo_hz + 100.0, seg.pass_hi_hz - 100.0)
                };
                let len = (seg.t_end - seg.t_start - 5.0).max(0.0);
                let t_start = if len > 0.0 {
                    seg.t_start + rng.range(0.0, len)
                } else {
                    seg.t_start
                };
                noise = NoiseSource::File {
                    path: seg.file.clone(),
                    t_start,
                    t_end: seg.t_end,
                    pass_lo_hz: seg.pass_lo_hz,
                    pass_hi_hz: seg.pass_hi_hz,
                };
            }
        }
    }
    let tune_err_hz = uni(d.tune_err_hz, rng);
    let snr_db = if d.p_no_noise > 0.0 && rng.bool(d.p_no_noise) {
        NO_NOISE_SNR_DB
    } else if rng.bool(d.p_clean_snr) {
        uni(d.snr_clean_db, rng)
    } else {
        uni(d.snr_db, rng)
    };
    // `train-v11-draft` (T64.6): near the bound of the clip's speed; an own stream, so the clips
    // outside the law (and every later draw) are what `train-v10` draws
    let snr_db = if d.snr_near_p > 0.0 && snr_db < NO_NOISE_SNR_DB {
        let mut g = rng.fork(SNR_NEAR_STREAM);
        if g.bool(d.snr_near_p) {
            snr_bound_db(wpm) + g.range(d.snr_near_margin.0, d.snr_near_margin.1)
        } else {
            snr_db
        }
    } else {
        snr_db
    };
    let mut tx = sample_tx(d, freq_hz, rng);
    if rng.bool(d.p_chirp) {
        tx.chirp_hz = rng.range(-30.0, 30.0);
        tx.chirp_tau_ms = rng.range(5.0, 20.0);
    }
    if rng.bool(d.p_drift) {
        tx.drift_hz_per_s = rng.range(-2.0, 2.0);
    }
    let fading = sample_fading(&d.fading_weights, rng);

    let content = if empty {
        min_content_s
    } else if d.p_farnsworth > 0.0 {
        keyed_duration_s(&text, wpm, fist.char_gap, fist.word_gap)
    } else {
        nominal_duration_s(&text, wpm)
    };
    let content = content + pause_s;
    let total_s = lead_in_s + content + lead_out_s;
    let mut qrm = Vec::new();
    // the decoder listens at the centre of its channel; with `qrm_from_centre` the stations are
    // drawn around it, and none is as near to it as the labelled station
    let centre = freq_hz + tune_err_hz;
    let qrm_min = if d.qrm_min_hz > 0.0 {
        d.qrm_min_hz
    } else {
        20.0
    };
    if rng.bool(d.p_qrm) {
        let count = rng.choose_weighted(&[0.6, 0.3, 0.1]) + 1;
        for _ in 0..count {
            let sign = if rng.bool(0.5) { 1.0 } else { -1.0 };
            let rel = |rng: &mut Rng| rng.range(-20.0, 10.0);
            if d.qrm_from_centre {
                let off = sign * rng.range(qrm_min.max(tune_err_hz.abs() + 5.0), 150.0);
                let r = rel(rng);
                qrm.push(sample_qrm(d, off, r, centre, total_s, rng));
            } else {
                let off = sign * rng.range(20.0, 150.0);
                let r = rel(rng);
                qrm.push(sample_qrm(d, off, r, freq_hz, total_s, rng));
            }
        }
    }
    if rng.bool(d.p_zero_beat) {
        let mut off = rng.range(-20.0, 20.0);
        if d.qrm_from_centre && off * tune_err_hz > 0.0 {
            // on the far side of the transmitter from the centre, so that it is not nearer to it
            off = -off;
        }
        let rel = rng.range(-25.0, -6.0);
        qrm.push(sample_qrm(d, off, rel, freq_hz, total_s, rng));
    }
    let mut qrn = Vec::new();
    if rng.bool(d.p_impulses) {
        qrn.push(Qrn::Impulses {
            rate_hz: rng.log_uniform(0.5, 20.0),
            level_db: rng.range(10.0, 35.0),
            level_sigma_db: rng.range(0.0, 6.0),
        });
    }
    if rng.bool(d.p_crashes) {
        qrn.push(Qrn::Crashes {
            rate_hz: rng.log_uniform(0.1, 2.0),
            dur_ms_min: 20.0,
            dur_ms_max: rng.range(50.0, 300.0),
            level_db: rng.range(5.0, 25.0),
        });
    }
    let mut carriers = Vec::new();
    if rng.bool(d.p_carrier) {
        let sign = if rng.bool(0.5) { 1.0 } else { -1.0 };
        carriers.push(Carrier {
            freq_hz: freq_hz + sign * rng.range(100.0, 600.0),
            rel_db: rng.range(-10.0, 20.0),
        });
    }
    let w = RX_FILTER_WIDTHS[rng.choose_weighted(&d.rx_filter_weights)];
    let filter = (w > 0.0).then(|| RxFilter {
        center_hz: freq_hz + rng.range(-0.4, 0.4) * w,
        width_hz: w,
    });
    let agc = match rng.choose_weighted(&d.agc_weights) {
        0 => None,
        1 => Some(Agc {
            attack_ms: rng.range(1.0, 5.0),
            decay_ms: rng.range(50.0, 200.0),
            target: 0.1,
            max_gain_db: rng.range(20.0, 50.0),
        }),
        _ => Some(Agc {
            attack_ms: rng.range(2.0, 10.0),
            decay_ms: rng.range(500.0, 2000.0),
            target: 0.1,
            max_gain_db: rng.range(20.0, 50.0),
        }),
    };
    let out_rms_dbfs = Some(uni(d.out_rms_dbfs, rng));
    Scenario {
        seed,
        lead_in_s,
        lead_out_s,
        min_content_s,
        primary: Station {
            text,
            fist,
            tx,
            fading,
        },
        callsigns,
        snr_db,
        qrm,
        qrn,
        carriers,
        rx: RxParams {
            filter,
            agc,
            out_rms_dbfs,
        },
        tune_err_hz,
        noise,
    }
}
