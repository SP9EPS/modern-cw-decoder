//! `cw-cli bench --suite pause-v1` (T14.12): a station that comes back after a long break.
//!
//! Measures what the decoder writes into the noise between two callsigns of one station (false
//! characters per minute of the break) and whether the second callsign comes out as a word of its
//! own or glued to such a character. Scored from the engine events of one clip (`measure_pause`),
//! so the measures are deterministic and testable on fake events. With `--context` the characters are those the display shows in the
//! end ([`crate::bench_shown`]).

use crate::bench_pileup::{
    decode_observed, station_text, Observed, MULTI_CHANNELS, ONSET_SLACK_S, PRIMARY_TOL_HZ,
};
use crate::bench_shown::Shown;
use crate::cmd_bench::{git_commit, parallel, pct, BenchArgs};
use anyhow::{bail, Context, Result};
use cw_core::decoder::chars_to_string;
use cw_core::rng::{mix, Rng};
use cw_core::score::{bootstrap_ratio_ci, callsign_hits};
use cw_core::token::SPACE;
use cw_engine::{DecoderKind, Mode};
use cw_sim::pause::{pause_cells, pause_scenario, PauseCell, PAUSE_CLIPS, PAUSE_SEED};
use cw_sim::pileup::PileupTune;
use cw_sim::render::render;
use serde_json::json;
use std::time::Instant;

/// Bootstrap replicates of every interval (SPEC §11).
const REPS: u32 = 2000;
/// Characters later than this after the last mark of a callsign belong to the noise after it
/// (a character is reported at the start of its CTC run, a little after its last mark).
pub(crate) const AFTER_SLACK_S: f64 = 0.6;
/// A false character at or above this confidence is "confident".
pub(crate) const CONFIDENT: f32 = 0.5;

/// What a clip is scored against (stream times).
pub(crate) struct PauseTruth<'a> {
    pub(crate) first: &'a str,
    pub(crate) second: &'a str,
    pub(crate) freq_hz: f64,
    /// End of the last mark of the first callsign.
    pub(crate) t1_end: f64,
    /// Start of the first mark of the second callsign.
    pub(crate) t2_start: f64,
    /// End of the last mark of the second callsign.
    pub(crate) t2_end: f64,
    /// Clip duration.
    pub(crate) duration_s: f64,
}

/// Per-clip measurements.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct PauseMeasure {
    /// First callsign decoded as a whole word (0 or 1).
    pub(crate) first_word: u64,
    /// Second callsign decoded as a whole word (0 or 1).
    pub(crate) second_word: u64,
    /// Second callsign present in the text, glued or not (0 or 1).
    pub(crate) second_substr: u64,
    /// Non-space characters on any channel inside the break.
    pub(crate) pause_false: u64,
    /// Those with confidence >= `CONFIDENT`.
    pub(crate) pause_false_confident: u64,
    /// Length of the break window.
    pub(crate) pause_window_s: f64,
    /// Non-space characters on any channel after the second callsign.
    pub(crate) tail_false: u64,
    /// Length of that window.
    pub(crate) tail_window_s: f64,
}

/// Score one clip. The text is that of the channels opened within `PRIMARY_TOL_HZ` of the station
/// (`station_text`: per channel, channels separated by a space). The break window is `t1_end + AFTER_SLACK_S ..
/// t2_start - ONSET_SLACK_S`, the tail window `t2_end + AFTER_SLACK_S .. duration_s`.
pub(crate) fn measure_pause(obs: &[Observed], t: &PauseTruth) -> PauseMeasure {
    let text = station_text(obs, t.freq_hz);
    let hit = |call: &str| callsign_hits(&[call.to_string()], &text).0 as u64;
    let (p0, p1) = (t.t1_end + AFTER_SLACK_S, t.t2_start - ONSET_SLACK_S);
    let tail0 = t.t2_end + AFTER_SLACK_S;
    let inside =
        |o: &&Observed, a: f64, b: f64| o.ch.token != SPACE && o.ch.time_s >= a && o.ch.time_s < b;
    let in_pause: Vec<&Observed> = obs.iter().filter(|o| inside(o, p0, p1)).collect();
    PauseMeasure {
        first_word: hit(t.first),
        second_word: hit(t.second),
        second_substr: u64::from(text.contains(t.second)),
        pause_false: in_pause.len() as u64,
        pause_false_confident: in_pause
            .iter()
            .filter(|o| o.ch.confidence >= CONFIDENT)
            .count() as u64,
        pause_window_s: (p1 - p0).max(0.0),
        tail_false: obs
            .iter()
            .filter(|o| inside(o, tail0, f64::INFINITY))
            .count() as u64,
        tail_window_s: (t.duration_s - tail0).max(0.0),
    }
}

fn mode_of(tune: PileupTune, freq_hz: f64) -> Mode {
    match tune {
        PileupTune::Fixed => Mode::Fixed { freq_hz },
        PileupTune::Multi => Mode::Multi {
            max_channels: MULTI_CHANNELS,
        },
    }
}

/// What the decoder wrote for one clip, with the reference (`bench --dump-clips`).
///
/// `text` is what `measure_pause` scores (the channels opened within `PRIMARY_TOL_HZ` of the
/// station); `chars` lists every character of every channel with its time, confidence and the
/// channel it came from; `channels` gives when each channel first produced a character.
pub(crate) fn clip_dump(
    cell: &str,
    clip: u32,
    pause_s: f64,
    t: &PauseTruth,
    obs: &[Observed],
    m: &PauseMeasure,
) -> serde_json::Value {
    let mut ids: Vec<u32> = obs.iter().map(|o| o.channel).collect();
    ids.sort_unstable();
    ids.dedup();
    let channels: Vec<serde_json::Value> = ids
        .iter()
        .map(|&id| {
            let of: Vec<&Observed> = obs.iter().filter(|o| o.channel == id).collect();
            let first = of.iter().map(|o| o.ch.time_s).fold(f64::INFINITY, f64::min);
            json!({
                "channel": id, "freq_hz": of[0].freq_hz, "chars": of.len(),
                "first_char_s": first,
                "near_station": (of[0].freq_hz - t.freq_hz).abs() <= PRIMARY_TOL_HZ,
            })
        })
        .collect();
    let chars: Vec<serde_json::Value> = obs
        .iter()
        .map(|o| {
            json!({
                "t": o.ch.time_s, "text": chars_to_string(std::slice::from_ref(&o.ch)),
                "conf": o.ch.confidence, "channel": o.channel,
            })
        })
        .collect();
    json!({
        "cell": cell, "clip": clip, "pause_s": pause_s,
        "reference": format!("{} {}", t.first, t.second),
        "first": t.first, "second": t.second, "freq_hz": t.freq_hz,
        "t1_end": t.t1_end, "t2_start": t.t2_start, "t2_end": t.t2_end,
        "text": station_text(obs, t.freq_hz),
        "first_word": m.first_word, "second_word": m.second_word,
        "channels": channels, "chars": chars,
    })
}

/// (measures, audio seconds, decode seconds, dump when `dump`, second readings) of one clip.
fn run_clip(
    cell: &PauseCell,
    clip: u32,
    decoder: &DecoderKind,
    dump: bool,
    shown: Option<&Shown>,
) -> Result<(PauseMeasure, f64, f64, Option<serde_json::Value>, u64)> {
    let sc = pause_scenario(cell, clip);
    let (audio, labels) = render(&sc);
    let freq = sc.primary.tx.freq_hz;
    let mode = mode_of(cell.tune, freq);
    let (obs, dt, second) = match shown {
        Some(s) => {
            let c = s.decode(&audio, mode, decoder)?;
            (c.obs, c.seconds, c.second)
        }
        None => {
            let (obs, dt) = decode_observed(&audio, mode, decoder, None)?;
            (obs, dt, 0)
        }
    };
    let n1 = sc.callsigns[0].chars().count();
    if labels.chars.len() <= n1 || n1 == 0 {
        bail!("pause-v1 clip {clip} of {}: unexpected labels", cell.name);
    }
    let last = labels.chars[labels.chars.len() - 1];
    let truth = PauseTruth {
        first: &sc.callsigns[0],
        second: &sc.callsigns[1],
        freq_hz: freq,
        t1_end: labels.chars[n1 - 1].t_end,
        t2_start: labels.chars[n1].t_start,
        t2_end: last.t_end,
        duration_s: labels.duration_s,
    };
    let m = measure_pause(&obs, &truth);
    let d = dump.then(|| clip_dump(&cell.name, clip, cell.pause_s, &truth, &obs, &m));
    Ok((m, labels.duration_s, dt, d, second))
}

fn ratio(n: u64, d: u64) -> f64 {
    n as f64 / d.max(1) as f64
}

fn per_min(n: u64, seconds: f64) -> f64 {
    n as f64 / (seconds / 60.0).max(1e-9)
}

/// Run the suite.
pub(crate) fn run(
    a: &BenchArgs,
    kind: &DecoderKind,
    decoder_name: &str,
    clips: u32,
    threads: usize,
) -> Result<()> {
    if a.tune || a.auto_tune || a.conds.is_some() {
        bail!("--tune, --auto-tune and --conds do not apply to pause-v1");
    }
    if a.capture_override().is_some() {
        bail!("--afc-capture/--no-afc-capture do not apply to pause-v1 (mode defaults)");
    }
    let dump = a.dump_clips.is_some();
    if clips < PAUSE_CLIPS {
        eprintln!(
            "warning: {clips} clips per cell; intervals are reliable from {PAUSE_CLIPS} (use --clips {PAUSE_CLIPS})"
        );
    }
    let cells = pause_cells();
    let jobs: Vec<(usize, u32)> = (0..cells.len())
        .flat_map(|ci| (0..clips).map(move |k| (ci, k)))
        .collect();
    let wall = Instant::now();
    let shown = Shown::new(a, kind)?;
    let results = parallel(jobs.len(), threads, |i| {
        let (ci, k) = jobs[i];
        run_clip(&cells[ci], a.clip_start + k, kind, dump, shown.as_ref())
    })?;
    let mut out_cells = Vec::new();
    let mut out_clips = Vec::new();
    let mut rows = Vec::new();
    for (ci, c) in cells.iter().enumerate() {
        let r: Vec<&PauseMeasure> = results[ci * clips as usize..(ci + 1) * clips as usize]
            .iter()
            .map(|x| &x.0)
            .collect();
        let n = r.len() as u64;
        let sum = |f: fn(&PauseMeasure) -> u64| -> u64 { r.iter().map(|x| f(x)).sum() };
        let secs = |f: fn(&PauseMeasure) -> f64| -> f64 { r.iter().map(|x| f(x)).sum() };
        let ones = vec![1u64; r.len()];
        let second: Vec<u64> = r.iter().map(|x| x.second_word).collect();
        let mut rng = Rng::from_seed(mix(PAUSE_SEED ^ 0xB007)).fork(c.id);
        let ci95 = bootstrap_ratio_ci(&second, &ones, REPS, &mut rng);
        let (first, word, substr) = (
            sum(|x| x.first_word),
            sum(|x| x.second_word),
            sum(|x| x.second_substr),
        );
        let (pf, pfc, tf) = (
            sum(|x| x.pause_false),
            sum(|x| x.pause_false_confident),
            sum(|x| x.tail_false),
        );
        let (pw, tw) = (secs(|x| x.pause_window_s), secs(|x| x.tail_window_s));
        out_cells.push(json!({
            "id": c.id, "seed_id": c.seed_id, "name": c.name, "mode": c.tune.name(),
            "snr_db": c.snr_db, "pause_s": c.pause_s, "clips": n,
            "first_word": first, "first_word_acc": ratio(first, n),
            "second_word": word, "second_word_acc": ratio(word, n),
            "second_word_acc_ci": [ci95.0, ci95.1],
            "second_substr": substr, "second_substr_acc": ratio(substr, n),
            "pause_false_chars": pf, "pause_false_confident": pfc, "pause_window_s": pw,
            "pause_false_per_min": per_min(pf, pw),
            "pause_false_confident_per_min": per_min(pfc, pw),
            "tail_false_chars": tf, "tail_window_s": tw, "tail_false_per_min": per_min(tf, tw),
        }));
        for (k, x) in r.iter().enumerate() {
            out_clips.push(json!({
                "cell": c.name, "clip": a.clip_start + k as u32, "first_word": x.first_word,
                "second_word": x.second_word, "second_substr": x.second_substr,
                "pause_false_chars": x.pause_false, "tail_false_chars": x.tail_false,
            }));
        }
        rows.push(format!(
            "| {} | {} | {:+.0} | {:.0} | {} | {} [{}–{}] | {} | {:.2} | {:.2} | {:.2} |",
            c.name,
            c.tune.name(),
            c.snr_db,
            c.pause_s,
            pct(ratio(first, n)),
            pct(ratio(word, n)),
            pct(ci95.0),
            pct(ci95.1),
            pct(ratio(substr, n)),
            per_min(pf, pw),
            per_min(pfc, pw),
            per_min(tf, tw),
        ));
    }
    if let Some(p) = &a.dump_clips {
        // `audio_s` (T21.21) lets a report turn counts into rates per minute of audio
        let all: Vec<serde_json::Value> = results
            .iter()
            .filter_map(|r| r.3.as_ref().map(|d| (d, r.1)))
            .filter(|(d, _)| {
                a.dump_cell
                    .as_deref()
                    .is_none_or(|n| d["cell"].as_str().is_some_and(|c| c.contains(n)))
            })
            .map(|(d, audio_s)| {
                let mut d = d.clone();
                d["audio_s"] = json!(audio_s);
                d
            })
            .collect();
        std::fs::write(p, serde_json::to_string_pretty(&all)?)
            .with_context(|| format!("writing {}", p.display()))?;
    }
    let audio_total: f64 = results.iter().map(|r| r.1).sum();
    let decode_total: f64 = results.iter().map(|r| r.2).sum();
    let realtime = audio_total / decode_total.max(1e-9);
    let mut result = json!({
        "suite": a.suite, "decoder": decoder_name, "clips_per_cell": clips,
        "clip_start": a.clip_start,
        "multi_channels": MULTI_CHANNELS, "primary_tol_hz": PRIMARY_TOL_HZ,
        "after_slack_s": AFTER_SLACK_S, "onset_slack_s": ONSET_SLACK_S,
        "confident": CONFIDENT, "git_commit": git_commit(),
        "bootstrap": { "reps": REPS, "level": 0.95, "unit": "clip" },
        "cells": out_cells, "clips": out_clips,
        "realtime_factor": realtime, "wall_s": wall.elapsed().as_secs_f64(),
    });
    if let Some(s) = &shown {
        result["context"] = s.json(results.iter().map(|r| r.4).sum());
    }
    if let Some(p) = &a.out {
        std::fs::write(p, serde_json::to_string_pretty(&result)?)
            .with_context(|| format!("writing {}", p.display()))?;
    }
    println!(
        "\n| cell | mode | SNR dB | break s | 1st call % | 2nd call as a word % [95% CI] | 2nd call in text % | false chars/min in the break | of them confident | false chars/min after |\n|---|---|---:|---:|---:|---|---:|---:|---:|---:|"
    );
    for r in rows {
        println!("{r}");
    }
    println!("Speed: {realtime:.0}x real time");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use cw_core::decoder::DecodedChar;
    use cw_core::token::encode;

    fn word(w: &str, t0: f64, conf: f32, freq_hz: f64) -> Vec<Observed> {
        w.chars()
            .enumerate()
            .map(|(i, c)| {
                let t = t0 + 0.3 * i as f64;
                Observed {
                    channel: 0,
                    freq_hz,
                    ch: DecodedChar::new(
                        if c == ' ' {
                            SPACE
                        } else {
                            encode(&c.to_string()).unwrap()[0]
                        },
                        t,
                        conf,
                    ),
                    emit_s: t + 0.3,
                }
            })
            .collect()
    }

    fn truth() -> PauseTruth<'static> {
        PauseTruth {
            first: "SP9ABC",
            second: "DL1XYZ",
            freq_hz: 600.0,
            t1_end: 10.0,
            t2_start: 23.0,
            t2_end: 25.0,
            duration_s: 28.0,
        }
    }

    #[test]
    fn a_channel_reopened_after_the_break_is_a_new_word() {
        // T14.18 clip 5: the channel closes in the 20 s break, a second one opens at the same
        // frequency; the two texts must not be glued together
        let mut o = word("SP9ABC", 8.2, 0.99, 600.0);
        let mut b = word("DL1XYZ", 23.2, 0.99, 600.3);
        for x in &mut b {
            x.channel = 1;
        }
        o.extend(b);
        let m = measure_pause(&o, &truth());
        assert_eq!((m.first_word, m.second_word, m.second_substr), (1, 1, 1));
        assert_eq!((m.pause_false, m.tail_false), (0, 0));
        assert_eq!(station_text(&o, 600.0), "SP9ABC DL1XYZ");
        // a channel far from the station is not part of the text
        let mut far = word("K", 14.0, 0.9, 900.0);
        for x in &mut far {
            x.channel = 2;
        }
        o.extend(far);
        assert_eq!(station_text(&o, 600.0), "SP9ABC DL1XYZ");
        // channels are ordered by their first character, not by their id
        for x in &mut o {
            x.channel = 1 - x.channel.min(1);
        }
        assert_eq!(station_text(&o, 600.0), "SP9ABC DL1XYZ");
    }

    #[test]
    fn a_clean_clip_has_both_calls_and_no_false_characters() {
        let mut o = word("SP9ABC ", 8.2, 0.99, 600.0);
        o.extend(word("DL1XYZ", 23.2, 0.99, 600.0));
        let m = measure_pause(&o, &truth());
        assert_eq!((m.first_word, m.second_word, m.second_substr), (1, 1, 1));
        assert_eq!(
            (m.pause_false, m.pause_false_confident, m.tail_false),
            (0, 0, 0)
        );
        assert!((m.pause_window_s - 11.9).abs() < 1e-9);
        assert!((m.tail_window_s - 2.4).abs() < 1e-9);
    }

    #[test]
    fn a_phantom_glued_to_the_second_call_is_in_the_text_but_not_a_word() {
        // "SP9ABC 5N" then "1" at 15 s and the second call with no space before it
        let mut o = word("SP9ABC ", 8.2, 0.99, 600.0);
        o.extend(word("5N", 12.0, 0.2, 600.0));
        o.extend(word("1", 15.0, 0.6, 600.0));
        o.extend(word("DL1XYZ", 23.2, 0.99, 600.0));
        o.extend(word(" 5", 26.5, 0.2, 600.0));
        let m = measure_pause(&o, &truth());
        assert_eq!((m.first_word, m.second_word, m.second_substr), (1, 0, 1));
        assert_eq!((m.pause_false, m.pause_false_confident), (3, 1));
        assert_eq!(m.tail_false, 1);
    }

    #[test]
    fn window_edges_and_other_channels() {
        let mut o = word("SP9ABC ", 8.2, 0.99, 600.0);
        o.extend(word("E", 10.5, 0.9, 600.0)); // inside the slack after the first call
        o.extend(word("T", 22.6, 0.9, 600.0)); // inside the slack before the second call
        o.extend(word("K", 14.0, 0.9, 900.0)); // another channel: false, but not in the text
        o.extend(word(" DL1XYZ", 22.9, 0.99, 600.0));
        let m = measure_pause(&o, &truth());
        assert_eq!(m.pause_false, 1);
        assert_eq!((m.second_word, m.second_substr), (1, 1));
    }

    #[test]
    fn a_classic_clip_runs_and_is_deterministic() {
        let cells = pause_cells();
        let a = run_clip(&cells[0], 0, &DecoderKind::Classic, false, None).unwrap();
        let b = run_clip(&cells[0], 0, &DecoderKind::Classic, false, None).unwrap();
        assert_eq!(a.0, b.0);
        // +10 dB, fixed, machine keying: the classic decoder gets both callsigns
        assert_eq!((a.0.first_word, a.0.second_substr), (1, 1));
        assert!(a.0.pause_window_s > 3.0 && a.0.tail_window_s > 2.0);
    }

    #[test]
    fn the_dump_has_reference_text_channels_and_does_not_change_the_measure() {
        let mut o = word("SP9ABC ", 8.2, 0.99, 600.0);
        o.extend(word("K", 14.0, 0.9, 900.0));
        o.extend(word("DL1XYZ", 23.2, 0.99, 600.0));
        let t = truth();
        let m = measure_pause(&o, &t);
        let d = clip_dump("pause-x", 7, 20.0, &t, &o, &m);
        assert_eq!(d["reference"], "SP9ABC DL1XYZ");
        assert_eq!(d["text"], "SP9ABC DL1XYZ");
        assert_eq!(
            (d["first_word"].clone(), d["second_word"].clone()),
            (1.into(), 1.into())
        );
        assert_eq!(d["chars"].as_array().unwrap().len(), o.len());
        assert_eq!(d["channels"].as_array().unwrap().len(), 1);
        assert_eq!(d["clip"], 7);
        // the same clip with and without a dump gives the same measures
        let cells = pause_cells();
        let a = run_clip(&cells[0], 1, &DecoderKind::Classic, false, None).unwrap();
        let b = run_clip(&cells[0], 1, &DecoderKind::Classic, true, None).unwrap();
        assert_eq!(a.0, b.0);
        assert!(a.3.is_none() && b.3.is_some());
    }
}
