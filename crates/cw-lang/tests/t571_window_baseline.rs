#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! T57.1 and T57.2 baseline (measurement only, no fix): the "possible window" of the Radar queue (`sap::Group::Window`, the countdown
//! `window_left_s`) on a time-driven run of one CQ station, in the way the engine feeds the board: audio chunks of 1024 samples at
//! 8000 Hz (0.128 s), a status (`RadarBoard::tick`) every 0.5 s of stream time, a character handed over at the stream time its
//! decoder would emit it (the end of the letter plus a latency, never earlier than the previous character).
//!
//! * T57.1: the number of openings of the window that happen while the station is still keying (the true end of its last letter is
//!   later than the stream time of the opening), per hour of track (numerator and denominator separately), per transmission, and the
//!   seconds of the transmission that remained.
//! * T57.2: the number of windows in which the countdown rises after it has dropped (the integer `window_left_s` of one run of the
//!   group `Window` is larger than the one before), per window.
//!
//! Latency model (`t501` rows): the latency of a character is `lat_p99(wpm) * (0.2 + 0.8 u^2)`, `u` uniform in 0..1 (median 0.4 and
//! maximum 1.0 of `lat_p99`), with `lat_p99` taken from the measurement of T50.1 (`docs/QUESTIONS.md`, entry "T50.1 i T50.2: pomiar
//! bazowy", the p99 of the latency 0.58 / 0.89 / 1.21 / 1.43 s at 14 / 20 / 28 / 35 WPM, interpolated). The `ideal` rows have latency 0
//! (the cause test). The time of a character (`DecodedChar::time_s`) is the end of its letter (`end`) or the middle of it (`mid`).
//!
//! `T571_PRINT=1 cargo test -p cw-lang --test t571_window_baseline -- --nocapture` prints the tables
//! (`docs/results/t571-baza.md`). The tests assert only determinism and the counting rules; the thresholds of the fix are in
//! `docs/QUESTIONS.md` (entry "T57.1 i T57.2: baza i progi (przed kodem)"); W1-W4 are asserted after the fix (`T571_NO_KEY=1` prints the run without the key silence in the status).

use cw_core::decoder::DecodedChar;
use cw_core::rng::Rng;
use cw_core::token::{encode, SPACE};
use cw_lang::radar::{PhaseKind, RadarBoard};
use cw_lang::sap::{score_row, Group, Profile};

/// One chunk of the engine: 1024 samples at 8000 Hz.
const CHUNK_S: f64 = 1024.0 / 8000.0;
/// The status period of the engine.
const STATUS_S: f64 = 0.5;
/// Track length of one cell, seconds (one hour).
const TRACK_S: f64 = 3600.0;

fn morse(c: char) -> &'static str {
    match c {
        'A' => ".-",
        'B' => "-...",
        'C' => "-.-.",
        'D' => "-..",
        'E' => ".",
        'F' => "..-.",
        'G' => "--.",
        'H' => "....",
        'I' => "..",
        'J' => ".---",
        'K' => "-.-",
        'L' => ".-..",
        'M' => "--",
        'N' => "-.",
        'O' => "---",
        'P' => ".--.",
        'Q' => "--.-",
        'R' => ".-.",
        'S' => "...",
        'T' => "-",
        'U' => "..-",
        'V' => "...-",
        'W' => ".--",
        'X' => "-..-",
        'Y' => "-.--",
        'Z' => "--..",
        '0' => "-----",
        '1' => ".----",
        '2' => "..---",
        '3' => "...--",
        '4' => "....-",
        '5' => ".....",
        '6' => "-....",
        '7' => "--...",
        '8' => "---..",
        '9' => "----.",
        _ => "",
    }
}

/// The p99 latency of a decoded character at `wpm` (T50.1 table, interpolated).
fn lat_max(wpm: f64) -> f64 {
    let pts = [(14.0, 0.58), (20.0, 0.89), (28.0, 1.21), (35.0, 1.43)];
    if wpm <= pts[0].0 {
        return pts[0].1;
    }
    for w in pts.windows(2) {
        if wpm <= w[1].0 {
            let f = (wpm - w[0].0) / (w[1].0 - w[0].0);
            return w[0].1 + f * (w[1].1 - w[0].1);
        }
    }
    pts[3].1
}

/// One transmission: the stream times of its start and of the true end of its last letter.
#[derive(Clone, Copy, Debug)]
struct Tx {
    start: f64,
    end: f64,
}

/// Events `(emit stream time, character)`, transmissions, key-down stretches.
type Track = (Vec<(f64, DecodedChar)>, Vec<Tx>, Vec<(f64, f64)>);

/// The events of one track: `(emit stream time, character)` in emission order, and the transmissions.
fn build_track(wpm: f64, call: &str, ideal: bool, mid: bool, seed: u64) -> Track {
    let mut rng = Rng::from_seed(seed);
    let dit = 1.2 / wpm;
    let text = format!("CQ TEST {call} {call} TEST");
    let lmax = lat_max(wpm);
    let mut events: Vec<(f64, DecodedChar)> = Vec::new();
    let mut txs: Vec<Tx> = Vec::new();
    // the key-down stretch of every letter (its elements and the gaps inside the letter count as keyed)
    let mut keys: Vec<(f64, f64)> = Vec::new();
    let mut t = 2.0 + rng.range(0.0, 3.0);
    let mut last_emit = 0.0f64;
    while t < TRACK_S {
        let start = t;
        let mut pending_space = false;
        let mut first = true;
        for word in text.split(' ') {
            if !first {
                t += 7.0 * dit;
                pending_space = true;
            }
            first = false;
            for (i, c) in word.chars().enumerate() {
                if i > 0 {
                    t += 3.0 * dit;
                }
                let pat = morse(c);
                let mut dur = 0.0;
                for (k, e) in pat.chars().enumerate() {
                    if k > 0 {
                        dur += dit;
                    }
                    dur += if e == '.' { dit } else { 3.0 * dit };
                }
                let letter_start = t;
                t += dur;
                keys.push((letter_start, t));
                let lat = if ideal {
                    0.0
                } else {
                    let u = rng.f64();
                    lmax * (0.2 + 0.8 * u * u)
                };
                let emit = (t + lat).max(last_emit);
                last_emit = emit;
                if pending_space {
                    let sp = DecodedChar::new(SPACE, letter_start, 1.0);
                    events.push((emit, sp));
                    pending_space = false;
                }
                let tok = encode(&c.to_string()).unwrap()[0];
                let ct = if mid { 0.5 * (letter_start + t) } else { t };
                events.push((emit, DecodedChar::new(tok, ct, 0.9)));
            }
        }
        txs.push(Tx { start, end: t });
        t += rng.range(4.0, 10.0);
    }
    (events, txs, keys)
}

/// Counts of one cell.
#[derive(Clone, Debug, Default, PartialEq)]
struct Cell {
    hours: f64,
    txs: u64,
    /// all openings of the group `Window`
    windows: u64,
    /// openings while the station was still keying
    false_openings: u64,
    /// ... of which the phase was older than the newest character (the phase is worked out at the status, the age at the character)
    false_stale: u64,
    /// transmissions with at least one false opening
    txs_with_false: u64,
    /// seconds of the transmission that remained at each false opening
    remaining: Vec<f64>,
    /// windows with at least one rise of the countdown
    windows_with_rise: u64,
    /// all rises of the countdown
    rises: u64,
    /// rises at the stale phase (see `false_stale`)
    rises_stale: u64,
    /// transmissions that got a window opened after the true end of the last letter (a genuine window)
    txs_with_genuine: u64,
    /// seconds from the true end of the transmission to the first genuine opening
    genuine_delay: Vec<f64>,
    /// samples of the row (the check of the counting)
    samples: u64,
    /// the age of the newest character at each sample while the station keys (stream time minus its time), for the check of the
    /// latency model against the age measured in T50.1
    ages: Vec<f64>,
}

/// The key silence the engine would report at stream time `t` (seconds since the key was last down; `None` before the first key-down).
fn key_silence(keys: &[(f64, f64)], t: f64) -> Option<f64> {
    let k = keys.iter().rposition(|x| x.0 <= t)?;
    Some((t - keys[k].1).max(0.0))
}

/// `with_key`: the status carries the key silence (the neural decoder); without it the board has only the characters (the classic one).
fn run_cell(wpm: f64, call: &str, ideal: bool, mid: bool, seed: u64, with_key: bool) -> Cell {
    let (events, txs, keys) = build_track(wpm, call, ideal, mid, seed);
    let mut b = RadarBoard::new();
    b.on_opened(1, 700.0, 0.0);
    let profile = Profile::default();
    let mut cell = Cell {
        hours: TRACK_S / 3600.0,
        txs: txs.len() as u64,
        ..Cell::default()
    };
    let mut next_ev = 0usize;
    let mut next_status = STATUS_S;
    let mut t = 0.0f64;
    let mut prev_left: Option<u32> = None;
    let mut window_has_rise = false;
    let mut tx_false = vec![false; txs.len()];
    let mut tx_genuine = vec![false; txs.len()];
    while t <= TRACK_S + 30.0 {
        t += CHUNK_S;
        while next_ev < events.len() && events[next_ev].0 <= t {
            b.on_char(1, &events[next_ev].1);
            next_ev += 1;
        }
        if t >= next_status {
            let sil = if with_key {
                key_silence(&keys, t)
            } else {
                None
            };
            b.on_status(t, [(1, 700.0, None, None, sil)]);
            next_status += STATUS_S;
        }
        let rows = b.rows(t, true);
        let Some(row) = rows.first() else {
            prev_left = None;
            continue;
        };
        cell.samples += 1;
        if let (Some(k), Some(a)) = (txs.iter().rposition(|x| x.start <= t), row.age_s) {
            if t < txs[k].end && row.last_read_s.is_some_and(|l| l >= txs[k].start) {
                cell.ages.push(a);
            }
        }
        let sc = score_row(row, &profile);
        let in_window = sc.group == Group::Window;
        let left = sc.window_left_s;
        // the transmission of the moment: the last one that started
        let k = txs.iter().rposition(|x| x.start <= t);
        let stale = match (row.phase.as_ref(), k) {
            (Some(p), Some(_)) => p.t_end < row.last_read_s.unwrap_or(0.0) - 1e-9,
            _ => false,
        };
        if in_window {
            match prev_left {
                None => {
                    // an opening
                    cell.windows += 1;
                    window_has_rise = false;
                    if let Some(k) = k {
                        if t < txs[k].end {
                            cell.false_openings += 1;
                            cell.remaining.push(txs[k].end - t);
                            if stale {
                                cell.false_stale += 1;
                            }
                            tx_false[k] = true;
                        } else if !tx_genuine[k] {
                            tx_genuine[k] = true;
                            cell.genuine_delay.push(t - txs[k].end);
                        }
                    }
                }
                Some(p) => {
                    if left.unwrap_or(0) > p {
                        cell.rises += 1;
                        if stale {
                            cell.rises_stale += 1;
                        }
                        if !window_has_rise {
                            window_has_rise = true;
                            cell.windows_with_rise += 1;
                        }
                    }
                }
            }
            prev_left = left;
        } else {
            prev_left = None;
        }
        // the phase kind is read only to keep the row type in use of the public API
        let _ = row.phase.as_ref().map(|p| p.kind == PhaseKind::Cq);
    }
    cell.txs_with_genuine = tx_genuine.iter().filter(|x| **x).count() as u64;
    cell.txs_with_false = tx_false.iter().filter(|x| **x).count() as u64;
    cell
}

fn quant(v: &[f64], q: f64) -> f64 {
    if v.is_empty() {
        return f64::NAN;
    }
    let mut s = v.to_vec();
    s.sort_by(f64::total_cmp);
    s[((s.len() - 1) as f64 * q).round() as usize]
}

fn median(v: &[f64]) -> f64 {
    if v.is_empty() {
        return f64::NAN;
    }
    let mut s = v.to_vec();
    s.sort_by(f64::total_cmp);
    s[s.len() / 2]
}

/// One measured cell: wpm, call, ideal, mid, counts.
type CellRow = (f64, &'static str, bool, bool, Cell);

fn cells(with_key: bool) -> Vec<CellRow> {
    let mut out = Vec::new();
    for (ideal, mid) in [(true, false), (false, false), (false, true)] {
        for wpm in [18.0, 25.0, 32.0] {
            for call in ["OK1ABC", "S52AB"] {
                let seed = 5710 + wpm as u64 * 10 + call.len() as u64;
                out.push((
                    wpm,
                    call,
                    ideal,
                    mid,
                    run_cell(wpm, call, ideal, mid, seed, with_key),
                ));
            }
        }
    }
    out
}

#[test]
fn the_measurement_is_deterministic_and_counts_are_consistent() {
    let a = run_cell(18.0, "OK1ABC", false, false, 5710, true);
    let b = run_cell(18.0, "OK1ABC", false, false, 5710, true);
    assert_eq!(a, b);
    assert!(a.txs > 100, "a track of one hour holds many transmissions");
    assert!(a.windows >= a.false_openings);
    assert!(a.false_stale <= a.false_openings);
    assert!(a.windows_with_rise <= a.windows);
    assert!(a.rises >= a.windows_with_rise);
    assert_eq!(a.remaining.len() as u64, a.false_openings);
    assert!(a.txs_with_false <= a.txs);
}

#[test]
fn a_new_transmission_after_a_closed_window_does_not_show_the_old_phase_with_a_fresh_age() {
    // T57.2 in the smallest case: a CQ ended, its window (8 s) is over, a new character arrives before the next status; the row must
    // not be a window with 8 s
    let mut b = RadarBoard::new();
    b.on_opened(1, 700.0, 0.0);
    let mut t = 1.0;
    for w in ["CQ", "TEST", "OK1ABC"] {
        for tok in encode(w).unwrap() {
            b.on_char(1, &DecodedChar::new(tok, t, 0.9));
            t += 0.25;
        }
        b.on_char(1, &DecodedChar::new(SPACE, t, 1.0));
    }
    let end = t;
    b.tick(end + 2.0);
    let p = Profile::default();
    let at = |b: &RadarBoard, now: f64| score_row(&b.rows(now, true)[0], &p);
    assert_eq!(at(&b, end + 2.0).group, Group::Window);
    assert_eq!(at(&b, end + 5.0).window_left_s, Some(3));
    let c = encode("C").unwrap()[0];
    b.on_char(1, &DecodedChar::new(c, end + 6.0, 0.9));
    let s = at(&b, end + 6.1);
    assert_ne!(s.group, Group::Window);
    assert_eq!(s.window_left_s, None);
    b.tick(end + 6.5);
    assert_ne!(at(&b, end + 6.6).group, Group::Window);
}

/// The thresholds W1-W4 of `docs/QUESTIONS.md` (entry "T57.1 i T57.2: baza i progi (przed kodem)"), asserted on every cell of the
/// time-driven run with the key silence in the status.
#[test]
fn thresholds_w1_to_w4_hold_in_every_cell_and_variant() {
    let all = cells(true);
    for (ideal, mid, name) in [
        (true, false, "ideal"),
        (false, false, "t501-end"),
        (false, true, "t501-mid"),
    ] {
        let (mut txs, mut with_false, mut genuine) = (0u64, 0u64, 0u64);
        let mut delays: Vec<f64> = Vec::new();
        for (wpm, call, i, m, c) in &all {
            if *i != ideal || *m != mid {
                continue;
            }
            // W1: no false opening per hour of track, in each of the six cells
            assert_eq!(c.false_openings, 0, "W1 {name} {wpm} {call}");
            // W3: the countdown never rises
            assert_eq!(c.rises, 0, "W3 {name} {wpm} {call}");
            assert_eq!(c.windows_with_rise, 0, "W3 {name} {wpm} {call}");
            txs += c.txs;
            with_false += c.txs_with_false;
            genuine += c.txs_with_genuine;
            delays.extend(c.genuine_delay.iter().cloned());
        }
        assert!(
            with_false as f64 <= 0.01 * txs as f64,
            "W2 {name}: {with_false} / {txs}"
        );
        assert!(
            genuine as f64 >= 0.99 * txs as f64,
            "W4 {name}: {genuine} / {txs}"
        );
        assert!(
            median(&delays) <= 3.0,
            "W4 {name}: delay {}",
            median(&delays)
        );
    }
}

#[test]
fn print_the_baseline() {
    if std::env::var("T571_PRINT").is_err() {
        return;
    }
    println!("cell;latency;wpm;call;hours;tx;windows;false_open;false_stale;tx_with_false;rem_med_s;rem_max_s;win_with_rise;rises;rises_stale;tx_genuine;genuine_delay_med_s");
    let with_key = std::env::var("T571_NO_KEY").is_err();
    println!("with_key;{with_key}");
    let all = cells(with_key);
    let mut tot = std::collections::BTreeMap::<&str, Cell>::new();
    for (wpm, call, ideal, mid, c) in &all {
        let label = if *ideal {
            "ideal"
        } else if *mid {
            "t501-mid"
        } else {
            "t501-end"
        };
        println!(
            "cell;{};{};{};{:.1};{};{};{};{};{};{:.1};{:.1};{};{};{};{};{:.2}",
            label,
            wpm,
            call,
            c.hours,
            c.txs,
            c.windows,
            c.false_openings,
            c.false_stale,
            c.txs_with_false,
            median(&c.remaining),
            c.remaining.iter().cloned().fold(0.0, f64::max),
            c.windows_with_rise,
            c.rises,
            c.rises_stale,
            c.txs_with_genuine,
            median(&c.genuine_delay)
        );
        let t = tot.entry(label).or_default();
        t.hours += c.hours;
        t.txs += c.txs;
        t.windows += c.windows;
        t.false_openings += c.false_openings;
        t.false_stale += c.false_stale;
        t.txs_with_false += c.txs_with_false;
        t.remaining.extend(c.remaining.iter().cloned());
        t.windows_with_rise += c.windows_with_rise;
        t.rises += c.rises;
        t.rises_stale += c.rises_stale;
        t.txs_with_genuine += c.txs_with_genuine;
        t.genuine_delay.extend(c.genuine_delay.iter().cloned());
    }
    // the check of the latency model: the age of the newest character while the station keys, a call without digits (T50.1 table:
    // 20 WPM machine age p50 0.73, p95 1.29, p99 1.51, max 1.90 s; 14 WPM 0.87 / 1.69 / 1.95 / 2.20; 28 WPM 0.62 / 1.02 / 1.19 / 1.31)
    for wpm in [14.0, 20.0, 28.0] {
        let c = run_cell(wpm, "KDEGAB", false, false, 5799, true);
        println!(
            "age_check;{wpm};no digits;p50 {:.2};p95 {:.2};p99 {:.2};max {:.2};n {}",
            quant(&c.ages, 0.5),
            quant(&c.ages, 0.95),
            quant(&c.ages, 0.99),
            quant(&c.ages, 1.0),
            c.ages.len()
        );
    }
    for wpm in [18.0, 25.0, 32.0] {
        for call in ["OK1ABC", "S52AB"] {
            let c = run_cell(
                wpm,
                call,
                false,
                false,
                5710 + wpm as u64 * 10 + call.len() as u64,
                true,
            );
            println!(
                "age_cell;{wpm};{call};p50 {:.2};p95 {:.2};p99 {:.2};max {:.2}",
                quant(&c.ages, 0.5),
                quant(&c.ages, 0.95),
                quant(&c.ages, 0.99),
                quant(&c.ages, 1.0)
            );
        }
    }
    for (label, t) in &tot {
        println!(
            "total;{};hours {:.1};tx {};windows {};false_open {};false_stale {};tx_with_false {};rem_med {:.1};rem_max {:.1};win_with_rise {};rises {};rises_stale {};tx_genuine {};genuine_delay_med {:.2}",
            label,
            t.hours,
            t.txs,
            t.windows,
            t.false_openings,
            t.false_stale,
            t.txs_with_false,
            median(&t.remaining),
            t.remaining.iter().cloned().fold(0.0, f64::max),
            t.windows_with_rise,
            t.rises,
            t.rises_stale,
            t.txs_with_genuine,
            median(&t.genuine_delay)
        );
    }
}
