#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! T44.11: the rows of the picture and the live listener of `cw_iq::live`.

use cw_iq::live::{LiveBand, LiveConfig, WaterRow};
use cw_iq::trackdec::{load_model, DEFAULT_MODEL_DIR};
use std::path::PathBuf;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// A complex tone at `f` Hz of amplitude `a` plus a weak deterministic "noise" (a second tone far away), `n` frames from `from`.
fn tone(fs: f64, f: f64, a: f64, from: usize, n: usize) -> Vec<(f32, f32)> {
    (from..from + n)
        .map(|i| {
            let p = 2.0 * std::f64::consts::PI * f * i as f64 / fs;
            ((a * p.cos()) as f32, (a * p.sin()) as f32)
        })
        .collect()
}

fn band(row_hz: f64) -> LiveBand {
    let model = load_model(&root().join(DEFAULT_MODEL_DIR)).unwrap();
    let mut cfg = LiveConfig::new(96_000, Some(7_000_000.0));
    cfg.row_hz = row_hz;
    LiveBand::new(cfg, model).unwrap()
}

fn rows_of(chunk: usize, row_hz: f64) -> Vec<WaterRow> {
    let mut b = band(row_hz);
    let all = tone(96_000.0, 12_000.0, 0.1, 0, 96_000 * 3);
    let mut out = Vec::new();
    let mut rows = Vec::new();
    for c in all.chunks(chunk) {
        b.push(c, &mut out).unwrap();
        rows.extend(b.take_rows());
    }
    rows
}

#[test]
fn the_rows_show_the_tone_where_the_geometry_says_and_come_at_the_asked_rate() {
    let rows = rows_of(7_001, 10.0);
    // a group is a whole number of spectrum rows (2 of 23.4 a second): about 11.7 rows a second over 3 s
    assert!((30..=36).contains(&rows.len()), "{}", rows.len());
    let (lo, w) = band(10.0).row_geometry();
    let r = &rows[rows.len() / 2];
    let (k, peak) =
        r.db.iter()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(b.1))
            .unwrap();
    let f = lo + k as f64 * w;
    assert!(
        (f - 12_000.0).abs() <= w,
        "peak at {f} Hz, column {w} Hz wide"
    );
    // the amplitude 0.1 gives 0.01 in power: -20 dB
    assert!((*peak as f64 + 20.0).abs() < 1.5, "{peak}");
    assert!(r.db.len() <= cw_iq::live::ROW_MAX_COLUMNS);
}

#[test]
fn the_rows_do_not_depend_on_how_the_input_is_cut() {
    let a = rows_of(7_001, 10.0);
    let b = rows_of(96_000, 10.0);
    assert_eq!(a, b);
}

#[test]
fn without_a_row_rate_there_are_no_rows() {
    assert!(rows_of(10_000, 0.0).is_empty());
}

#[test]
fn the_listener_gives_a_tone_at_the_pitch_and_a_retune_ends_it() {
    let mut b = band(0.0);
    let mut out = Vec::new();
    b.listen_start(12_000.0, None, None).unwrap();
    assert_eq!(b.listening(), Some(12_000.0));
    b.push(&tone(96_000.0, 12_000.0, 0.1, 0, 96_000 * 2), &mut out)
        .unwrap();
    let mut a = Vec::new();
    b.take_listen_audio(&mut a);
    assert!(a.len() > 8_000, "{}", a.len());
    // the last second is a tone at 600 Hz: count the zero crossings
    let tail = &a[a.len() - 8_000..];
    let crossings = tail
        .windows(2)
        .filter(|w| w[0] <= 0.0 && w[1] > 0.0)
        .count();
    assert!((595..=605).contains(&crossings), "{crossings}");
    let peak = tail.iter().fold(0.0f32, |m, v| m.max(v.abs()));
    assert!(peak > 1e-4, "{peak}");
    b.retune(7_010_000.0, &mut out).unwrap();
    assert_eq!(b.listening(), None);
    let mut none = Vec::new();
    b.take_listen_audio(&mut none);
    assert!(none.is_empty());
    // a bad pitch is an error and leaves the old listener alone
    assert!(b.listen_start(12_000.0, Some(100.0), None).is_err());
}

#[test]
fn a_mean_row_has_the_average_power_at_its_frequency_and_changes_nothing_else() {
    // a tone that is on half of the time; the strongest-row picture would show it at its full level
    let fs = 96_000;
    let keyed: Vec<(f32, f32)> = tone(f64::from(fs), 12_000.0, 0.1, 0, 96_000 * 5)
        .into_iter()
        .enumerate()
        .map(|(i, x)| if (i / 9600) % 2 == 0 { x } else { (0.0, 0.0) })
        .collect();
    let run = |mean_s: f64, chunk: usize| {
        let model = load_model(&root().join(DEFAULT_MODEL_DIR)).unwrap();
        let mut cfg = LiveConfig::new(fs, Some(7_000_000.0));
        cfg.mean_s = mean_s;
        let mut b = LiveBand::new(cfg, model).unwrap();
        let (mut out, mut rows) = (Vec::new(), Vec::new());
        for c in keyed.chunks(chunk) {
            b.push(c, &mut out).unwrap();
            rows.extend(b.take_means());
        }
        (format!("{out:?}"), rows)
    };
    let (events, rows) = run(2.0, 7_001);
    assert_eq!(rows, run(2.0, 96_000).1, "however the input is cut");
    let without = run(0.0, 7_001);
    assert!(without.1.is_empty());
    assert_eq!(events, without.0, "the decoding is the same");
    assert_eq!(rows.len(), 2);
    let r = &rows[1];
    assert!((r.dt_s - 2.0).abs() < 0.03 && (30.0..50.0).contains(&r.col_hz));
    let of = |k: usize| r.first_bb_hz + k as f64 * r.col_hz;
    // a column that is not whole is left out: the middle of the outermost one is at most a column and a half from the edge
    let near = 1.5 * r.col_hz;
    assert!((of(0) + 46_080.0).abs() < near && (of(r.db.len() - 1) - 46_080.0).abs() < near);
    let (k, _) =
        r.db.iter()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(b.1))
            .unwrap();
    assert!((of(k) - 12_000.0).abs() <= r.col_hz, "{}", of(k));
    // the whole power of the signal: 0.01 in the bins of the tone (Hann: 1.5 bins), half of the time, over the bins of the columns
    let bins = f64::from(fs) / 16_384.0;
    let sum: f64 = r.db[k - 1..=k + 1]
        .iter()
        .map(|&d| 10f64.powf(f64::from(d) / 10.0) * (r.col_hz / bins).round())
        .sum();
    assert!((sum / (0.01 * 1.5 * 0.5) - 1.0).abs() < 0.15, "{sum}");
}

/// FUNC8.4, Z1: with every bin in the rows the picture and all that is reported are the same bit for bit; the bins are those the columns were pooled from.
#[test]
fn the_bins_of_a_row_change_nothing_and_are_what_the_columns_were_made_of() {
    for rate in [96_000u32, 192_000, 384_000] {
        let fs = f64::from(rate);
        let keyed = cw_sim::iq::render_iq(&cw_sim::iq::IqScene {
            seed: 84,
            sample_rate: rate,
            duration_s: 12.0,
            noise_dbfs: -50.0,
            stations: vec![cw_sim::iq::IqStation {
                text: "CQ CQ DE SP5XYZ K".into(),
                wpm: 25.0,
                offset_hz: 0.125 * fs,
                snr_db: 25.0,
                start_s: 0.5,
                repeat_gap_s: Some(1.0),
                carrier: false,
            }],
        });
        let run = |bins: bool, chunk: usize| {
            let model = load_model(&root().join(DEFAULT_MODEL_DIR)).unwrap();
            let mut cfg = LiveConfig::new(rate, Some(7_000_000.0));
            cfg.row_hz = 10.0;
            cfg.row_bins = bins;
            let mut b = LiveBand::new(cfg, model).unwrap();
            let (mut out, mut rows) = (Vec::new(), Vec::new());
            for c in keyed.chunks(chunk) {
                b.push(c, &mut out).unwrap();
                rows.extend(b.take_rows());
            }
            b.retune(7_010_000.0, &mut out).unwrap();
            b.push(&keyed[..rate as usize], &mut out).unwrap();
            rows.extend(b.take_rows());
            (format!("{out:?}"), rows)
        };
        let (events, rows) = run(true, 7_001);
        assert_eq!(rows, run(true, 96_000).1, "however the input is cut");
        let without = run(false, 7_001);
        assert_eq!(events, without.0, "the decoding is the same");
        assert!(events.contains("Opened") && events.contains("SP5XYZ"));
        assert!(rows.len() > 40 && rows.len() == without.1.len());
        for (r, w) in rows.iter().zip(&without.1) {
            assert!(w.bins.is_none());
            let bits = |r: &WaterRow| r.db.iter().map(|v| v.to_bits()).collect::<Vec<_>>();
            assert_eq!(bits(r), bits(w));
            let b = r.bins.as_ref().unwrap();
            assert_eq!(b.levels.len(), rate as usize * 16384 / 96_000);
            let pool = b.levels.len() / r.db.len();
            for (of, &db) in b.levels.chunks(pool).zip(&r.db) {
                let most = of.iter().copied().max().unwrap();
                assert!((b.db(most) - db).abs() <= 0.26, "{} {db}", b.db(most));
            }
        }
    }
}
