//! `cw-cli bench --suite dxpile-v1-draft` (FUNC3.1): in how many contacts of a DX station the callsign of the station it
//! answered can be read in the pile-up, and at which frequency.
//!
//! "Read" is the ceiling of "where does the DX listen": whom the DX answered, and when, comes from the scene. "Joined" (FUNC3.2)
//! is the function itself: `DxListenTracker` with the answers `DxWatch` heard, as the program has them. The words are
//! made as the product makes them (`ChannelWords`, a tick every 0.5 s); a word carries the frequency its channel had when it
//! ended. The measures are computed from words and scene (`measure`), so they are testable without a decoder.
//! Definitions, the stop limit and the thresholds: `docs/QUESTIONS.md`, „2026-12-23 — FUNC3.1”.

use crate::cmd_bench::{git_commit, parallel, pct, BenchArgs};
use anyhow::{anyhow, bail, Context, Result};
use cw_core::rng::{mix, Rng};
use cw_core::score::bootstrap_ratio_ci;
use cw_engine::{DecoderKind, Engine, EngineConfig, EngineEvent, Mode};
use cw_lang::dxlisten::{DxLink, DxListenTracker};
use cw_lang::dxwatch::{DxWatch, DxWorked};
use cw_lang::wordfeed::{ChannelWords, Word};
use cw_sim::dxpile::{dxpile_render, dxpile_scene, DxPileScene, DXPILE_CALLERS, DXPILE_SEED};
use serde_json::json;
use std::collections::BTreeMap;
use std::time::Instant;

/// A word counts from this long before the full answer of the DX station ...
const BEFORE_S: f64 = 30.0;
/// ... to this long after its end.
const AFTER_S: f64 = 10.0;
/// A word farther than this from the station that sent the callsign gives a wrong offset.
const NEAR_HZ: f64 = 100.0;
/// An answer the DX card lists counts for the contact within this distance of its true time.
const ANSWER_SLACK_S: f64 = 3.0;
/// Channel limits measured: the engine's most, the default and the default before 2026-12-23.
const CHANNELS: [usize; 3] = [32, 16, 8];
/// Lower edges of the SNR bins of the answered station, dB (each 6 dB wide).
const SNR_BINS_DB: [f64; 4] = [-6.0, 0.0, 6.0, 12.0];
/// Bootstrap replicates of every interval (SPEC §11).
const REPS: u32 = 2000;
const FS: f64 = 8000.0;
const CHUNK: usize = 256;
/// The worker sends a status, and the trackers get a tick, this often.
const TICK_S: f64 = 0.5;

/// A finished word of a channel.
#[derive(Clone, Debug, PartialEq)]
struct Reading {
    word: Word,
    /// Stream time at which the word was there for the trackers.
    ready_s: f64,
    /// Frequency of the channel when the word was finished.
    freq_hz: f64,
}

/// One contact of the DX station as measured.
#[derive(Clone, Debug, Default, PartialEq)]
struct QsoMeasure {
    snr_db: f64,
    /// Read within [`NEAR_HZ`] of its sender, in the whole window.
    read: bool,
    /// The same, before the full answer began.
    read_before: bool,
    /// The callsign was read, but only farther than [`NEAR_HZ`] away.
    only_far: bool,
    /// Offset error of the last word with the callsign in the window, Hz, near or far.
    error_hz: Option<f64>,
    /// The DX card lists the answer.
    answer_listed: bool,
    /// The tracker gave an offset within [`NEAR_HZ`] of the true one.
    joined: bool,
    /// Offsets the tracker gave that are wrong. An offset for an answer the DX station never sent is counted in the first contact.
    joined_wrong: u64,
}

/// What the DX card had at a moment: its list of answers and whether the DX station says that it listens elsewhere.
type CardAt = (f64, Vec<DxWorked>, bool);

/// The links the program would show at the end: the words and the card in the order of time, an update at every tick.
fn join(words: &[Reading], card: &[CardAt], dx_hz: f64) -> Vec<DxLink> {
    let mut by_time: Vec<&Reading> = words.iter().collect();
    by_time.sort_by(|a, b| a.ready_s.total_cmp(&b.ready_s));
    let mut next = by_time.into_iter().peekable();
    let mut tracker = DxListenTracker::new();
    for (now, worked, split) in card {
        while let Some(w) = next.next_if(|w| w.ready_s <= *now) {
            tracker.heard(&w.word, w.freq_hz - dx_hz);
        }
        tracker.update(worked, *split, *now);
    }
    tracker.view(0.0).links
}

/// Scores the links against the scene (`joined`, `joined_wrong`).
fn score_links(scene: &DxPileScene, links: &[DxLink], out: &mut [QsoMeasure]) {
    for l in links {
        let Some(offset) = l.offset_hz else { continue };
        let hit = scene.qsos.iter().position(|q| {
            scene.callers[q.caller].call == l.call
                && l.t >= q.answer_start - ANSWER_SLACK_S
                && l.t <= q.answer_end + ANSWER_SLACK_S
        });
        let right = hit.is_some_and(|i| {
            let truth = scene.callers[scene.qsos[i].caller].freq_hz - scene.dx.freq_hz;
            (offset - truth).abs() <= NEAR_HZ
        });
        if let Some(m) = out.get_mut(hit.unwrap_or(0)) {
            m.joined |= right;
            m.joined_wrong += u64::from(!right);
        }
    }
}

fn measure(scene: &DxPileScene, words: &[Reading], worked: &[DxWorked]) -> Vec<QsoMeasure> {
    scene
        .qsos
        .iter()
        .map(|q| {
            let c = &scene.callers[q.caller];
            let (from, to) = (q.answer_start - BEFORE_S, q.answer_end + AFTER_S);
            let mut of: Vec<&Reading> = words
                .iter()
                .filter(|w| w.word.text == c.call && w.word.t_end >= from && w.word.t_end <= to)
                // the DX station sends the callsign too: its own tone says nothing about the caller
                .filter(|w| (w.freq_hz - scene.dx.freq_hz).abs() > NEAR_HZ)
                .collect();
            of.sort_by(|a, b| a.word.t_end.total_cmp(&b.word.t_end));
            let near = |w: &&Reading| (w.freq_hz - c.freq_hz).abs() <= NEAR_HZ;
            let read = of.iter().any(near);
            QsoMeasure {
                snr_db: c.snr_db,
                read,
                read_before: of.iter().any(|w| near(w) && w.word.t_end < q.answer_start),
                only_far: !of.is_empty() && !read,
                error_hz: of.last().map(|w| w.freq_hz - c.freq_hz),
                answer_listed: worked.iter().any(|w| {
                    w.call == c.call
                        && w.t >= q.answer_start - ANSWER_SLACK_S
                        && w.t <= q.answer_end + ANSWER_SLACK_S
                }),
                ..QsoMeasure::default()
            }
        })
        .collect()
}

fn engine(mode: Mode, decoder: &DecoderKind) -> Result<Engine> {
    let mut e = Engine::new(EngineConfig {
        rtty: None,
        sample_rate: 8000,
        mode,
        decoder: decoder.clone(),
        afc: true,
        emit_spectrum: false,
        capture_features: false,
        context: None,
    })
    .map_err(|e| anyhow!("{e}"))?;
    crate::engine_args::apply_bench_prosign_rule(&mut e);
    crate::engine_args::apply_bench_copy_guard(&mut e);
    crate::engine_args::apply_bench_qrn_guard(&mut e);
    Ok(e)
}

/// What one run of the engine gave.
struct Decoded {
    words: Vec<Reading>,
    /// The DX card of `dx_call`, at every tick.
    card: Vec<CardAt>,
    max_open: usize,
    decode_s: f64,
}

/// Decodes `audio`; the words of all channels, and what the DX card of `dx_call` shows from them.
fn decode(audio: &[f32], mode: Mode, decoder: &DecoderKind, dx_call: &str) -> Result<Decoded> {
    let mut e = engine(mode, decoder)?;
    let mut feed = ChannelWords::new();
    let mut watch = DxWatch::new(Some(dx_call.to_string()));
    let mut freqs: BTreeMap<u32, f64> = BTreeMap::new();
    let mut words = Vec::new();
    let mut card = Vec::new();
    let (mut max_open, mut decode_s, mut next_tick) = (0, 0.0, TICK_S);
    let mut ev = Vec::new();
    let blocks = audio.chunks(CHUNK).map(Some).chain([None]);
    let mut pushed = 0usize;
    for block in blocks {
        let t0 = Instant::now();
        match block {
            Some(b) => {
                e.push_audio(b, &mut ev);
                pushed += b.len();
            }
            None => e.finish(&mut ev),
        }
        decode_s += t0.elapsed().as_secs_f64();
        let open = e.channels();
        max_open = max_open.max(open.len());
        for c in &open {
            freqs.insert(c.channel, c.freq_hz);
        }
        let mut done = Vec::new();
        for x in ev.drain(..) {
            match x {
                EngineEvent::ChannelOpened {
                    channel, freq_hz, ..
                } => {
                    freqs.entry(channel).or_insert(freq_hz);
                }
                EngineEvent::Char { channel, ch } => {
                    watch.push(channel, &ch);
                    done.extend(feed.push(channel, &ch).into_iter().map(|w| (channel, w)));
                }
                EngineEvent::ChannelClosed { channel, .. } => {
                    watch.end_channel(channel);
                    done.extend(feed.end_channel(channel).map(|w| (channel, w)));
                }
                _ => {}
            }
        }
        let now = pushed as f64 / FS;
        if now >= next_tick || block.is_none() {
            next_tick += TICK_S;
            for c in &open {
                feed.set_key_silence(c.channel, c.key_silence_s);
                watch.set_key_silence(c.channel, c.key_silence_s);
            }
            done.extend(feed.tick(now));
            watch.tick(now);
            let v = watch.view(now);
            let split = v.says_split();
            card.push((now, v.worked, split));
        }
        words.extend(done.into_iter().map(|(channel, w)| Reading {
            word: w,
            ready_s: now,
            freq_hz: freqs.get(&channel).copied().unwrap_or(f64::NAN),
        }));
    }
    Ok(Decoded {
        words,
        card,
        max_open,
        decode_s,
    })
}

/// One clip decoded with every channel limit.
struct ClipResult {
    /// In the order of [`CHANNELS`].
    runs: Vec<(Vec<QsoMeasure>, usize, f64)>,
    audio_s: f64,
}

fn run_clip(callers: usize, clip: u32, decoder: &DecoderKind) -> Result<ClipResult> {
    let scene = dxpile_scene(callers, clip);
    let audio = dxpile_render(&scene);
    let dx = Mode::Fixed {
        freq_hz: scene.dx.freq_hz,
    };
    let card = decode(&audio, dx, decoder, &scene.dx.call)?.card;
    let worked = card.last().map_or(&[][..], |c| &c.1);
    let runs = CHANNELS
        .iter()
        .map(|&max_channels| {
            let d = decode(
                &audio,
                Mode::Multi { max_channels },
                decoder,
                &scene.dx.call,
            )?;
            let mut m = measure(&scene, &d.words, worked);
            score_links(&scene, &join(&d.words, &card, scene.dx.freq_hz), &mut m);
            Ok((m, d.max_open, d.decode_s))
        })
        .collect::<Result<_>>()?;
    Ok(ClipResult {
        runs,
        audio_s: scene.duration_s,
    })
}

/// A share over contacts with its clip bootstrap interval.
fn share(
    clips: &[&[QsoMeasure]],
    of: impl Fn(&QsoMeasure) -> bool,
    hit: impl Fn(&QsoMeasure) -> bool,
) -> serde_json::Value {
    let den: Vec<u64> = clips
        .iter()
        .map(|c| c.iter().filter(|q| of(q)).count() as u64)
        .collect();
    let num: Vec<u64> = clips
        .iter()
        .map(|c| c.iter().filter(|q| of(q) && hit(q)).count() as u64)
        .collect();
    let (n, d) = (num.iter().sum::<u64>(), den.iter().sum::<u64>());
    let mut rng = Rng::from_seed(mix(DXPILE_SEED));
    let (lo, hi) = bootstrap_ratio_ci(&num, &den, REPS, &mut rng);
    let value = (d > 0).then_some(n as f64 / d as f64);
    json!({"hits": n, "of": d, "share": value, "ci95": [lo, hi]})
}

fn summary(clips: &[&[QsoMeasure]]) -> serde_json::Value {
    let mut errors: Vec<f64> = clips
        .iter()
        .flat_map(|c| c.iter().filter_map(|q| q.error_hz.map(f64::abs)))
        .collect();
    errors.sort_by(f64::total_cmp);
    let at = |p: f64| {
        let last = errors.len().checked_sub(1)?;
        errors.get((p * last as f64).round() as usize).copied()
    };
    let wrong = errors.iter().filter(|&&e| e > NEAR_HZ).count();
    let bins: Vec<serde_json::Value> = SNR_BINS_DB
        .iter()
        .map(|&lo| {
            let mut s = share(
                clips,
                |q| q.snr_db >= lo && (q.snr_db < lo + 6.0 || lo == SNR_BINS_DB[3]),
                |q| q.read,
            );
            s["snr_from_db"] = json!(lo);
            s
        })
        .collect();
    json!({
        "read": share(clips, |_| true, |q| q.read),
        "read_before_answer": share(clips, |_| true, |q| q.read_before),
        "read_only_far": share(clips, |_| true, |q| q.only_far),
        "answer_listed": share(clips, |_| true, |q| q.answer_listed),
        "read_and_listed": share(clips, |_| true, |q| q.read && q.answer_listed),
        "joined": share(clips, |_| true, |q| q.joined),
        "joined_wrong": clips.iter().flat_map(|c| c.iter()).map(|q| q.joined_wrong).sum::<u64>(),
        "by_snr": bins,
        "offsets": errors.len(),
        "offsets_wrong": wrong,
        "error_hz_p50": at(0.5),
        "error_hz_p95": at(0.95),
    })
}

/// Run the suite.
pub(crate) fn run(
    a: &BenchArgs,
    kind: &DecoderKind,
    decoder_name: &str,
    clips: u32,
    threads: usize,
) -> Result<()> {
    if a.context || a.tune {
        bail!("--suite {} does not take --context or --tune", a.suite);
    }
    let jobs: Vec<(usize, u32)> = DXPILE_CALLERS
        .iter()
        .flat_map(|&n| (a.clip_start..a.clip_start + clips).map(move |c| (n, c)))
        .collect();
    let commit = git_commit();
    // the largest pile first, so that no worker is left with it at the end
    let results = parallel(jobs.len(), threads, |i| {
        let (callers, clip) = jobs[jobs.len() - 1 - i];
        run_clip(callers, clip, kind)
    })?;
    let results: Vec<ClipResult> = results.into_iter().rev().collect();
    println!(
        "suite {}, decoder {decoder_name}, {clips} clips per cell",
        a.suite
    );
    println!("channels callers  read % (95% CI)       before %  only far %  listed %  both %  err p50/p95 Hz  joined % (95% CI)  wrong");
    let mut cells = Vec::new();
    for (k, &channels) in CHANNELS.iter().enumerate() {
        for callers in DXPILE_CALLERS.iter().copied().map(Some).chain([None]) {
            let of: Vec<&ClipResult> = results
                .iter()
                .zip(&jobs)
                .filter(|(_, j)| callers.is_none_or(|n| n == j.0))
                .map(|(r, _)| r)
                .collect();
            let m: Vec<&[QsoMeasure]> = of.iter().map(|r| r.runs[k].0.as_slice()).collect();
            let mut s = summary(&m);
            let audio: f64 = of.iter().map(|r| r.audio_s).sum();
            let decode: f64 = of.iter().map(|r| r.runs[k].2).sum();
            s["channels"] = json!(channels);
            s["callers"] = callers.map_or(json!("all"), |n| json!(n));
            s["max_open"] = json!(of.iter().map(|r| r.runs[k].1).max());
            s["audio_s"] = json!(audio);
            s["core_percent"] = json!(100.0 * decode / audio);
            let p = |key: &str| pct(s[key]["share"].as_f64().unwrap_or(f64::NAN));
            let ci = |i: usize| pct(s["read"]["ci95"][i].as_f64().unwrap_or(f64::NAN));
            println!(
                "{channels:>8} {:>7}  {:>5} ({:>5}-{:>5})   {:>8}  {:>10}  {:>8}  {:>6}  {:.1}/{:.1}  {} ({}-{})  {}",
                callers.map_or("all".to_string(), |n| n.to_string()),
                p("read"),
                ci(0),
                ci(1),
                p("read_before_answer"),
                p("read_only_far"),
                p("answer_listed"),
                p("read_and_listed"),
                s["error_hz_p50"].as_f64().unwrap_or(f64::NAN),
                s["error_hz_p95"].as_f64().unwrap_or(f64::NAN),
                p("joined"),
                pct(s["joined"]["ci95"][0].as_f64().unwrap_or(f64::NAN)),
                pct(s["joined"]["ci95"][1].as_f64().unwrap_or(f64::NAN)),
                s["joined_wrong"],
            );
            cells.push(s);
        }
    }
    if let Some(p) = &a.out {
        let rec = json!({
            "suite": a.suite, "decoder": decoder_name, "commit": commit, "clips": clips,
            "clip_start": a.clip_start, "threads": threads, "cells": cells,
        });
        std::fs::write(p, serde_json::to_string_pretty(&rec)?)
            .with_context(|| format!("writing {}", p.display()))?;
    }
    if let Some(p) = &a.dump_clips {
        let mut rows = Vec::new();
        for (r, &(callers, clip)) in results.iter().zip(&jobs) {
            let cell = format!("callers{callers}");
            if a.dump_cell.as_ref().is_some_and(|c| !cell.contains(c)) {
                continue;
            }
            for (k, &channels) in CHANNELS.iter().enumerate() {
                for (i, q) in r.runs[k].0.iter().enumerate() {
                    rows.push(json!({
                        "cell": cell, "clip": clip, "channels": channels, "qso": i,
                        "snr_db": q.snr_db, "read": q.read, "read_before": q.read_before,
                        "only_far": q.only_far, "error_hz": q.error_hz, "answer_listed": q.answer_listed,
                        "joined": q.joined, "joined_wrong": q.joined_wrong,
                    }));
                }
            }
        }
        std::fs::write(p, serde_json::to_string(&rows)?)
            .with_context(|| format!("writing {}", p.display()))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word(text: &str, t_end: f64, freq_hz: f64) -> Reading {
        Reading {
            word: Word {
                text: text.to_string(),
                t_start: t_end - 1.0,
                t_end,
                min_conf: 0.9,
                masked: text.to_string(),
                prosign: false,
            },
            ready_s: t_end + 0.5,
            freq_hz,
        }
    }

    #[test]
    fn only_the_whole_callsign_in_the_window_and_near_its_sender_counts() {
        let s = dxpile_scene(5, 0);
        let q = &s.qsos[3];
        let c = &s.callers[q.caller];
        let one = |w: Reading| measure(&s, &[w], &[])[3].clone();
        let hit = one(word(&c.call, q.answer_start - 1.0, c.freq_hz + 40.0));
        assert!(hit.read && hit.read_before && !hit.only_far);
        assert!((hit.error_hz.unwrap() - 40.0).abs() < 1e-9);
        // with the report: read, but not before the answer
        let late = one(word(&c.call, q.answer_end + 2.0, c.freq_hz));
        assert!(late.read && !late.read_before);
        // too old, too late, a part of the callsign
        for w in [
            word(&c.call, q.answer_start - 30.1, c.freq_hz),
            word(&c.call, q.answer_end + 10.1, c.freq_hz),
            word(&c.call[1..], q.answer_start - 1.0, c.freq_hz),
        ] {
            assert_eq!(one(w).error_hz, None);
        }
        // the answer itself, on the tone of the DX station
        let own = one(word(&c.call, q.answer_end, s.dx.freq_hz + 20.0));
        assert_eq!(own.error_hz, None);
        let far = one(word(&c.call, q.answer_start - 1.0, c.freq_hz + 101.0));
        assert!(!far.read && far.only_far);
    }

    #[test]
    fn the_last_word_gives_the_offset_and_the_list_must_hold_the_answer() {
        let s = dxpile_scene(5, 0);
        let q = &s.qsos[0];
        let c = &s.callers[q.caller];
        let words = [
            word(&c.call, q.answer_start - 0.5, c.freq_hz + 300.0),
            word(&c.call, q.answer_start - 2.0, c.freq_hz),
        ];
        let at = |t: f64| DxWorked {
            call: c.call.clone(),
            t,
            t_start: t,
            partial: false,
        };
        let m = &measure(&s, &words, &[at(q.answer_end)])[0];
        assert!(m.read && !m.only_far && m.answer_listed);
        assert!((m.error_hz.unwrap() - 300.0).abs() < 1e-9);
        assert!(!measure(&s, &words, &[at(q.answer_end + 20.0)])[0].answer_listed);
        let clip = measure(&s, &words, &[]);
        let sum = summary(&[&clip]);
        assert_eq!(sum["read"]["hits"], 1);
        assert_eq!(sum["read"]["of"], s.qsos.len());
        assert_eq!(sum["offsets_wrong"], 1);
        let binned: u64 = (0..4)
            .map(|i| sum["by_snr"][i]["of"].as_u64().unwrap())
            .sum();
        assert_eq!(binned, s.qsos.len() as u64);
    }

    #[test]
    fn the_links_are_scored_against_the_scene() {
        let s = dxpile_scene(5, 0);
        let link = |i: usize, off: f64| {
            let q = &s.qsos[i];
            let c = &s.callers[q.caller];
            DxLink {
                call: c.call.clone(),
                t: q.answer_end - 0.8,
                offset_hz: Some(c.freq_hz - s.dx.freq_hz + off),
            }
        };
        let phantom = DxLink {
            call: "SP9XYZ".into(),
            ..link(5, 0.0)
        };
        let unknown = DxLink {
            offset_hz: None,
            ..link(3, 0.0)
        };
        let mut m = measure(&s, &[], &[]);
        score_links(
            &s,
            &[link(1, 90.0), link(2, 110.0), unknown, phantom],
            &mut m,
        );
        assert_eq!(m.iter().filter(|q| q.joined).count(), 1);
        assert!(m[1].joined && !m[2].joined);
        assert_eq!(m.iter().map(|q| q.joined_wrong).sum::<u64>(), 2);
    }

    #[test]
    fn a_word_joins_only_once_it_was_there() {
        let s = dxpile_scene(5, 0);
        let q = &s.qsos[0];
        let c = &s.callers[q.caller];
        let answer = DxWorked {
            call: c.call.clone(),
            t: q.answer_end - 0.8,
            t_start: q.answer_start,
            partial: false,
        };
        let w = [word(&c.call, q.answer_start - 1.0, c.freq_hz)];
        let card = |now: f64| vec![(now, vec![answer.clone()], true)];
        let at = |now: f64| join(&w, &card(now), s.dx.freq_hz)[0].offset_hz;
        assert_eq!(at(q.answer_start - 0.6), None);
        assert!((at(q.answer_end).unwrap() - (c.freq_hz - s.dx.freq_hz)).abs() < 1e-9);
    }

    #[test]
    fn a_strong_lone_caller_is_read_at_its_frequency() {
        // one caller at a time, 18 dB, machine keying: the classic decoder reads most of it
        let mut s = dxpile_scene(1, 0);
        for c in &mut s.callers {
            c.snr_db = 18.0;
            c.fading = cw_sim::fading::Fading::None;
        }
        let d = decode(
            &dxpile_render(&s),
            Mode::Multi { max_channels: 8 },
            &DecoderKind::Classic,
            &s.dx.call,
        )
        .unwrap();
        let m = measure(&s, &d.words, &[]);
        let read = m.iter().filter(|q| q.read).count();
        assert!(read * 2 >= m.len(), "{read} of {}", m.len());
        assert!(d.max_open >= 2 && d.decode_s > 0.0);
    }
}
