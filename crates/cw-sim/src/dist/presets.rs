//! The named training distributions `train-v1` … `train-v9`, `train-easy` and the draft `train-v10-draft` (frozen: see
//! `tests/frozen.rs`).

use super::*;

impl ScenarioDist {
    /// The main training distribution.
    pub fn train_v1() -> Self {
        ScenarioDist {
            p_empty: 0.05,
            wpm_core: (18.0, 38.0),
            wpm_wide: (10.0, 50.0),
            p_wpm_core: 0.7,
            fist_weights: [0.45, 0.30, 0.10, 0.15],
            content_s: (3.0, 12.0),
            msg_weights: [3.0, 3.0, 3.0, 1.5, 1.0, 0.7, 0.8, 1.0],
            lead_in_s: (0.5, 2.0),
            lead_out_s: (0.5, 1.0),
            freq_hz: (300.0, 1200.0),
            tune_err_hz: (-15.0, 15.0),
            p_clean_snr: 0.1,
            snr_db: (-14.0, 25.0),
            snr_clean_db: (25.0, 40.0),
            rise_ms: (1.0, 10.0),
            p_chirp: 0.1,
            p_drift: 0.1,
            fading_weights: [0.35, 0.15, 0.40, 0.10],
            p_qrm: 0.40,
            p_zero_beat: 0.05,
            p_impulses: 0.25,
            p_crashes: 0.15,
            p_carrier: 0.05,
            rx_filter_weights: [0.2, 0.1, 0.1, 0.15, 0.2, 0.1, 0.1, 0.05],
            agc_weights: [0.30, 0.35, 0.35],
            out_rms_dbfs: (-40.0, -10.0),
            p_crop_start: 0.0,
            crop_start_s: (0.0, 0.0),
            p_lead_in_alt: 0.0,
            lead_in_alt_s: (0.0, 0.0),
            p_habit: 0.0,
            habit_corr: (0.0, 0.0),
            habit_dit_scale: (0.0, 0.0),
            p_farnsworth: 0.0,
            farn_char_gap: (0.0, 0.0),
            p_short_word_gap: 0.0,
            short_word_gap: (0.0, 0.0),
            p_gap_mid: 0.0,
            gap_mid: (0.0, 0.0),
            p_stretch: 0.0,
            stretch_boundary_p: 0.0,
            stretch_gap: (0.0, 0.0),
            v10_p_short: 0.0,
            p_ratio: 0.0,
            ratio_gap: (0.0, 0.0),
            snr_near_p: 0.0,
            snr_near_margin: (0.0, 0.0),
            p_fuse: 0.0,
            fuse_boundary_p: 0.0,
            fuse_gap: (0.0, 0.0),
            p_short_dah: 0.0,
            short_dah: (0.0, 0.0),
            p_long_content: 0.0,
            content_long_s: (0.0, 0.0),
            p_plain_text: 0.0,
            p_lead_out_alt: 0.0,
            lead_out_alt_s: (0.0, 0.0),
            p_pause: 0.0,
            pause_s: (0.0, 0.0),
            qrm_from_centre: false,
            train_plain_list: false,
            crop_on_gap: false,
            mix: None,
            noise_index_required: false,
            noise_index: None,
            p_real_noise: 0.0,
            v6_text: false,
            fist_wpm_ranges: false,
            p_no_noise: 0.0,
            qrm_min_hz: 0.0,
            p_correction: 0.0,
            v10_text: false,
        }
    }

    /// Easy distribution for overfitting tests and first training runs.
    pub fn train_easy() -> Self {
        ScenarioDist {
            p_empty: 0.02,
            snr_db: (5.0, 30.0),
            fist_weights: [0.7, 0.3, 0.0, 0.0],
            fading_weights: [1.0, 0.0, 0.0, 0.0],
            p_qrm: 0.0,
            p_zero_beat: 0.0,
            p_impulses: 0.0,
            p_crashes: 0.0,
            p_carrier: 0.0,
            p_chirp: 0.0,
            p_drift: 0.0,
            rx_filter_weights: [1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
            agc_weights: [1.0, 0.0, 0.0],
            ..Self::train_v1()
        }
    }

    /// `train-v1` plus the start conditions a live stream has (T4.9 follow-up). A model that only
    /// ever saw 0.5-2 s of noise before the signal learns the *timing* of the start and decodes
    /// nothing otherwise. Here the lead-in is 0-2 s (70%) or 2-20 s (30%), and 30% of the clips
    /// also lose their first 0-12 s, so the signal may already be on when the clip begins.
    pub fn train_v2() -> Self {
        ScenarioDist {
            lead_in_s: (0.0, 2.0),
            p_lead_in_alt: 0.3,
            lead_in_alt_s: (2.0, 20.0),
            p_crop_start: 0.3,
            crop_start_s: (0.0, 12.0),
            ..Self::train_v1()
        }
    }

    /// `train-v2` widened to what operators actually send (T11.3, SPEC §15): speeds from
    /// 8 WPM, Farnsworth spacing, a short word gap, hand keying with persistent habits, decoder
    /// tuning errors up to ±27 Hz, plain English text, more random groups and some long clips
    /// (30-90 s of text) so that errors do not build up over a long stream. Every new probability
    /// and range is *(tuned)*; see the SPEC for the reasons and the measured cost.
    pub fn train_v3() -> Self {
        ScenarioDist {
            wpm_wide: (8.0, 50.0),
            p_wpm_core: 0.6,
            msg_weights: [3.0, 3.0, 3.0, 1.5, 1.0, 0.7, 2.0, 1.0],
            tune_err_hz: (-27.0, 27.0),
            p_habit: 0.6,
            habit_corr: (0.3, 0.9),
            habit_dit_scale: (0.85, 1.15),
            p_farnsworth: 0.08,
            farn_char_gap: (4.5, 15.0),
            p_short_word_gap: 0.04,
            short_word_gap: (5.0, 7.0),
            p_long_content: 0.1,
            content_long_s: (30.0, 90.0),
            p_plain_text: 0.15,
            ..Self::train_v2()
        }
    }

    /// `train-v3` plus what follows a transmission on a live band (SPEC §15.3): long
    /// noise after the text (lead-out 1-20 s in 30% of the clips) and one long break (2-20 s) at
    /// a word gap in 20% of the texts. A model that never saw more than 1 s of noise after a text
    /// keeps writing low-confidence characters into the noise.
    /// Every new value is *(tuned)*.
    pub fn train_v4() -> Self {
        ScenarioDist {
            p_lead_out_alt: 0.3,
            lead_out_alt_s: (1.0, 20.0),
            p_pause: 0.2,
            pause_s: (2.0, 20.0),
            ..Self::train_v3()
        }
    }

    /// `train-v3` with half of the clips taking their noise from the library of real band noise
    /// (T17.5). Without a noise index (`noise_index` is set from `--noise-index`) it draws exactly
    /// like `train-v3`.
    pub fn train_v3_noise() -> Self {
        ScenarioDist {
            p_real_noise: 0.5,
            noise_index_required: true,
            ..Self::train_v3()
        }
    }

    /// `train-v4` with the fixes known since the review of 2026-11-21 (SPEC §15.4):
    /// QRM stations drawn around the centre of the channel, a crop that never cuts through a
    /// character, plain words from their own list, 30% of the clips from `train-v2`, and (with a
    /// noise index) half of the clips with real band noise. Every new value is *(tuned)*.
    pub fn train_v5() -> Self {
        ScenarioDist {
            qrm_from_centre: true,
            train_plain_list: true,
            crop_on_gap: true,
            mix: Some(Box::new(DistMix {
                p: 0.3,
                with: Self::train_v2(),
            })),
            p_real_noise: 0.5,
            ..Self::train_v4()
        }
    }

    /// `train-v5` with the data fixes of T21.3 (SPEC §15.6): rare tokens (`.`, `,`, `-`,
    /// `<AS>`, `<ERR>`, more `=`), digits 1-9 as one-character words before a longer word, keying
    /// speed ranges per kind, SNR up to 80 dB and 2% of clips without noise, and no QRM nearer
    /// than 35 Hz to the centre of the channel (no zero-beat station). The clips mixed in from
    /// `train-v2` follow the same rules (one rule for the whole preset). Every new value is
    /// *(preliminary)*.
    pub fn train_v6() -> Self {
        let fixes = |d: Self| Self {
            v6_text: true,
            fist_wpm_ranges: true,
            p_no_noise: 0.02,
            snr_clean_db: (25.0, 80.0),
            qrm_from_centre: true,
            qrm_min_hz: 35.0,
            p_zero_beat: 0.0,
            ..d
        };
        let v5 = Self::train_v5();
        Self {
            mix: Some(Box::new(DistMix {
                p: 0.3,
                with: fixes(Self::train_v2()),
            })),
            ..fixes(v5)
        }
    }

    /// `train-v6` with the word-gap fix of T21.18 (SPEC §15.9): in 18% of all clips a word
    /// gap of 3.5-6 dits (`p_gap_mid`, `gap_mid`; one draw per clip, the jitter of the gaps of
    /// the keying kind stays per gap); everything else, the 4% of 5-7 dits included, as in
    /// `train-v6`. The clips mixed in from `train-v2` get the same rule (one rule for the whole
    /// preset, as in `train-v6`). Every new value is *(preliminary)*.
    pub fn train_v7() -> Self {
        let gap = |d: Self| Self {
            p_gap_mid: 0.18,
            gap_mid: (3.5, 6.0),
            ..d
        };
        let v6 = Self::train_v6();
        let mix = v6.mix.clone().map(|m| {
            Box::new(DistMix {
                p: m.p,
                with: gap(m.with),
            })
        });
        Self { mix, ..gap(v6) }
    }

    /// `train-v7` plus two keying defects heard on real recordings (T21.20, SPEC §15.10): in 10% of all clips the operator fuses letters (each boundary inside a word with
    /// probability 0.25 gets a gap of 1-2 dits; hand fists only) and in 8% of all clips the dahs
    /// are short (2-2.5 dits). The clips mixed in from `train-v2` get the same rule. Every new
    /// value is *(preliminary)*.
    pub fn train_v8() -> Self {
        let add = |d: Self| Self {
            p_fuse: 0.10,
            fuse_boundary_p: 0.25,
            fuse_gap: (1.0, 2.0),
            p_short_dah: 0.08,
            short_dah: (2.0, 2.5),
            ..d
        };
        let v7 = Self::train_v7();
        let mix = v7.mix.clone().map(|m| {
            Box::new(DistMix {
                p: m.p,
                with: add(m.with),
            })
        });
        Self { mix, ..add(v7) }
    }

    /// `train-v8` with fewer operator corrections (T21.23, SPEC §15.14): the share of
    /// hand-keyed clips with one `<ERR>` correction is 0.05 instead of 0.15 (`p_correction`; the
    /// same draw as before with a lower threshold). The clips mixed in from `train-v2` have
    /// `v6_text` too, so they get the same rule (one rule for the whole preset). The value is
    /// *(preliminary)*.
    pub fn train_v9() -> Self {
        let set = |d: Self| Self {
            p_correction: 0.05,
            ..d
        };
        let v8 = Self::train_v8();
        let mix = v8.mix.clone().map(|m| {
            Box::new(DistMix {
                p: m.p,
                with: set(m.with),
            })
        });
        Self { mix, ..set(v8) }
    }

    /// DRAFT `train-v10-draft` (T47.9, SPEC §15.15): `train-v9` with a different text only. The
    /// plain text carries short words (`A`, `I`, `U`, `AM`, `IT` ... about 47 % of the words) and the
    /// ragchew messages have the templates of `RAGCHEW_V10` besides the five of `train-v6`
    /// (`v10_text`). Every other value is the one of `train-v9`; the clips mixed in from `train-v2`
    /// get the flag too (one rule for the whole preset). Not frozen (no digest): it may change until
    /// a training run depends on it.
    pub fn train_v10_draft() -> Self {
        let set = |d: Self| Self {
            v10_text: true,
            ..d
        };
        let v9 = Self::train_v9();
        let mix = v9.mix.clone().map(|m| {
            Box::new(DistMix {
                p: m.p,
                with: set(m.with),
            })
        });
        Self { mix, ..set(v9) }
    }

    /// `train-v10` (T47.19, SPEC §15.15): FROZEN 2026-12-15 the decision as exactly the
    /// stream of [`ScenarioDist::train_v10_draft`] without `@short=`/`@ratio=` parameters (arm
    /// `s38` of the grid). Built by the same function, so the two streams are identical bit for
    /// bit (pinned in `tests/frozen.rs`); a change = a new preset name.
    pub fn train_v10() -> Self {
        Self::train_v10_draft()
    }

    /// `train-v11` (T64.6, SPEC §15.16): FROZEN at the start of the night of M64: exactly
    /// [`ScenarioDist::train_v10`] with the near-bound SNR law of T64.3 (`near = 0.35`, margin `-1 ..= 7` dB over
    /// the bound of the clip's speed), built by the same function as `train-v11-draft` without parameters, so the two
    /// streams are identical bit for bit (pinned in `tests/frozen.rs`). A change = a new preset name.
    pub fn train_v11() -> Self {
        let mut d = Self::train_v10();
        d.set_snr_near(V11_NEAR_DEFAULT.0, (V11_NEAR_DEFAULT.1, V11_NEAR_DEFAULT.2));
        d
    }

    /// DRAFT variant of `train-v10-draft` with counter-examples (T47.15, SPEC §15.15): in 15 % of
    /// the clips of the main part, i.e. 10.5 % of all (primary station, straight key or bug only) 8 % of the character boundaries inside
    /// words are stretched to 5-9 dits, the length of a word gap, so a long gap alone does not
    /// mean a space. Every other value is the one of `train-v10-draft`; the clips mixed in from
    /// `train-v2` keep `p_stretch = 0` (they have no hand-fist draws of `train-v6`). The values
    /// are *(preliminary)*; not a preset name in `PRESET_NAMES` (a variant for one trial).
    pub fn train_v10_draft_stretch() -> Self {
        Self {
            p_stretch: 0.15,
            stretch_boundary_p: 0.08,
            stretch_gap: (5.0, 9.0),
            ..Self::train_v10_draft()
        }
    }

    /// DRAFT variant of `train-v9` with the same counter-examples as
    /// [`ScenarioDist::train_v10_draft_stretch`] (T47.15, fourth arm of the trial: it separates the
    /// effect of the stretched gaps from the effect of the short words). Not a preset name in
    /// `PRESET_NAMES`.
    pub fn train_v9_stretch() -> Self {
        Self {
            p_stretch: 0.15,
            stretch_boundary_p: 0.08,
            stretch_gap: (5.0, 9.0),
            ..Self::train_v9()
        }
    }
}
