//! `cw-cli bench --context` / `--tune` and the `oov-v1` suite (T8.6): every measure twice, raw and
//! revised with context, plus the guard conditions and the tuning of the context weights.

use crate::cmd_bench::{parallel, BenchArgs};
use crate::cmd_decode::{revised_text, RevOut};
use crate::corpus::{corpus, mode_corpus, parse_scp};
use anyhow::{anyhow, bail, Context, Result};
use cw_core::decoder::{chars_to_string, DecodedChar};
use cw_core::score::{callsign_hits, CerAccum};
use cw_core::token::encode_lossy;
use cw_engine::{
    effective_lm_path, load_context_parts, ContextConfig, ContextProfile, DecoderKind, Engine,
    EngineConfig, EngineError, EngineEvent, EngineParts, LmMode, Mode,
};
use cw_lang::qsonotes::{NoteField, QsoNotes};
use cw_sim::bench::{
    oov_scenario, profile_scenario, seeded_scenario, BenchCond, BENCH_SEED, BENCH_SNRS, BENCH_WPMS,
    OOV_SEED, PROFILE_SEED, VAL_SEED,
};
use cw_sim::fist::{fist_cells, fist_scenario};
use cw_sim::profile_text::{Traffic, DX_CALL};
use cw_sim::ragchew_long::{long_scenario, LONG_SEED_MACHINE, LONG_SNR_IDX, LONG_SUITE, LONG_WPMS};
use cw_sim::ragchew_open::{
    open_lead_in_s, open_scenario, open_scenario_v1, own_scenario, Place, PlaceKind,
    OPEN_LEAD_IN_BASE_S, OPEN_SEED_MACHINE, OPEN_SUITE, OPEN_SUITE_V1, OPEN_WPMS,
};
use cw_sim::render::render;
use cw_sim::scenario::Scenario;
use serde_json::json;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Tuning grid of T8.6.
pub(crate) const LM_WEIGHTS: [f32; 4] = [0.1, 0.2, 0.3, 0.5];
/// Tuning grid of T8.6.
pub(crate) const CALL_BONUSES: [f32; 3] = [1.0, 2.0, 4.0];
/// On `oov-v1` the context may cost at most this much CER (1 percentage point).
pub(crate) const OOV_GUARD: f64 = 0.01;
const TUNE_SNR_IDX: [usize; 4] = [0, 2, 4, 6];
const TUNE_WPM_IDX: [usize; 2] = [1, 3];
const TUNE_CLIPS: u32 = 4;
const EPS: f64 = 1e-12;

/// Which clips are measured.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Family {
    /// `synthetic-v1` conditions with callsigns that are all in the callsign book.
    InBook,
    /// `oov-v1`: AWGN, callsigns neither in the book nor in the language-model corpus.
    Oov,
    /// A profile suite (`contest-zone-v1`, `contest-serial-v1`, `dx-v1`, `ragchew-v1`): AWGN,
    /// text of one kind of traffic, station callsigns unknown to the book.
    Profile(Traffic),
    /// The draft suite `ragchew-open-v1-draft` (T47.2): AWGN, open conversational text, speeds of
    /// `OPEN_WPMS`; the condition says the keying (`Awgn` = machine, `Hand` = a hand fist).
    RagchewOpen,
    /// The suite `ragchew-open-v1` (T47.17): the clips of `RagchewOpen` with the lead-in phase
    /// rotated by the clip number (`open_scenario_v1`); everything else as `RagchewOpen`.
    RagchewOpenV1,
    /// The draft suite `ragchew-long-v1-draft` (T48.1): the text of `RagchewOpen` as long
    /// transmissions (120 to 240 s), the SNRs of `LONG_SNR_IDX`, speeds of `LONG_WPMS`; the
    /// condition says the keying as for `RagchewOpen`.
    RagchewLong,
}

/// The profile suites by name.
pub(crate) fn profile_suite(name: &str) -> Option<Traffic> {
    match name {
        "contest-zone-v1" => Some(Traffic::ContestZone),
        "contest-serial-v1" => Some(Traffic::ContestSerial),
        "dx-v1" => Some(Traffic::Dx),
        "ragchew-v1" => Some(Traffic::Ragchew),
        _ => None,
    }
}

/// Whether `name` is `ragchew-open-v1-draft` or `ragchew-open-v1` (profile suites with their own grid).
pub(crate) fn is_open_suite(name: &str) -> bool {
    name == OPEN_SUITE || name == OPEN_SUITE_V1
}

/// The family of an open suite: `RagchewOpenV1` for `ragchew-open-v1`, else `RagchewOpen`.
fn open_family(name: &str) -> Family {
    if is_open_rotated_suite(name) {
        Family::RagchewOpenV1
    } else {
        Family::RagchewOpen
    }
}

/// Whether `name` is `ragchew-open-v1`: the clips of the draft with the lead-in phase rotated by
/// the clip number (T47.17), so it always rotates and takes no lead-in option.
pub(crate) fn is_open_rotated_suite(name: &str) -> bool {
    name == OPEN_SUITE_V1
}

/// Whether `name` is the draft suite `ragchew-long-v1-draft` (a profile suite with its own grid).
pub(crate) fn is_long_suite(name: &str) -> bool {
    name == LONG_SUITE
}

/// The name of a clip's cell part that tells the keying: `awgn` and `hand` for the other
/// suites, `machine` and `fist` for `ragchew-open-v1-draft` and `ragchew-long-v1-draft`.
fn cond_name(family: Family, cond: BenchCond) -> String {
    match (family, cond) {
        (Family::RagchewOpen | Family::RagchewOpenV1 | Family::RagchewLong, BenchCond::Hand) => {
            "fist".to_string()
        }
        (Family::RagchewOpen | Family::RagchewOpenV1 | Family::RagchewLong, _) => {
            "machine".to_string()
        }
        _ => format!("{cond:?}").to_lowercase(),
    }
}

/// Number of whole-word occurrences of `word` in `text`.
fn count_word(text: &str, word: &str) -> usize {
    text.split(' ').filter(|w| *w == word).count()
}

/// Callsigns of stations that the raw text has as a whole word and the revised text does not,
/// counted only while the revised text holds more expedition callsigns than the raw text: those
/// are the callers the context turned into the expedition. A caller lost for another reason, or
/// an expedition callsign the context repaired (more of them, no caller lost), counts nothing.
fn dx_swaps(callers: &[String], raw: &str, revised: &str) -> usize {
    let surplus = count_word(revised, DX_CALL).saturating_sub(count_word(raw, DX_CALL));
    if surplus == 0 {
        return 0;
    }
    let lost = callers
        .iter()
        .filter(|c| count_word(raw, c) > 0 && count_word(revised, c) == 0)
        .count();
    lost.min(surplus)
}

/// The exchange fields of a text: the word after every report word (`5NN`, `599`, `ENN`) and, when
/// the field is sent twice in a row, the repeat as well.
fn report_fields(text: &str) -> Vec<String> {
    let w: Vec<&str> = text.split(' ').collect();
    let mut out = Vec::new();
    for i in 0..w.len() {
        if matches!(w[i], "5NN" | "599" | "ENN") && i + 1 < w.len() {
            out.push(w[i + 1].to_string());
            if i + 2 < w.len() && w[i + 2] == w[i + 1] {
                out.push(w[i + 2].to_string());
            }
        }
    }
    out
}

/// Size of the multiset intersection of two lists of words.
fn multiset_hits(expected: &[String], got: &[String]) -> usize {
    let mut rest: Vec<&String> = got.iter().collect();
    let mut hits = 0;
    for e in expected {
        if let Some(i) = rest.iter().position(|g| *g == e) {
            rest.swap_remove(i);
            hits += 1;
        }
    }
    hits
}

/// `(found, expected)`: for contest traffic the fields after a report in the reference that the
/// decoded text has after a report as well (each occurrence counts, so a field sent twice is
/// worth two and a lucky copy elsewhere is worth nothing); for DX the occurrences of the
/// expedition's callsign; nothing for ragchew.
fn field_hits(traffic: Traffic, reference: &str, decoded: &str) -> (usize, usize) {
    match traffic {
        Traffic::ContestZone | Traffic::ContestSerial => {
            let expected = report_fields(reference);
            (
                multiset_hits(&expected, &report_fields(decoded)),
                expected.len(),
            )
        }
        Traffic::Dx => {
            let n = count_word(reference, DX_CALL);
            (n.min(count_word(decoded, DX_CALL)), n)
        }
        Traffic::Ragchew => (0, 0),
    }
}

/// One clip to decode.
pub(crate) struct Clip {
    snr_idx: usize,
    /// The clip's index in its suite (counted from `--clip-start`); with the cell (condition,
    /// SNR, speed) it names the clip, since the same index recurs in every cell.
    clip: u32,
    /// The condition of the clip's cell as written in `--clips-out` and in the cell names (see [`cond_name`]).
    cond_name: String,
    wpm: f64,
    sc: Scenario,
    /// The kind of traffic of a profile-suite clip (what `field_hits` scores).
    traffic: Option<Traffic>,
    /// Whether `--dump-clips` writes the keying of the clip (`ragchew-open-v1-draft` and
    /// `ragchew-long-v1-draft` only).
    note_fist: bool,
    /// Where the callsigns, names and towns of its text stand, for `--dump-clips` (`ragchew-open` only).
    places: Option<Vec<Place>>,
}

/// Raw and revised result of one clip.
#[derive(Clone, Default, Debug, PartialEq)]
pub(crate) struct ClipRes {
    snr_idx: usize,
    /// The clip's index in its suite (from `--clip-start`). `--clips-out` writes it with the
    /// cell's condition, SNR and speed; the index alone does not name a clip.
    clip: u32,
    /// Condition of the clip's cell, in lower case (`awgn`, `hand`, ...), for `--clips-out`.
    cond: String,
    /// Speed of the clip's cell in words per minute, for `--clips-out`.
    wpm: f64,
    raw_errors: u64,
    ctx_errors: u64,
    ref_len: u64,
    raw_found: usize,
    ctx_found: usize,
    total: usize,
    raw_fields: usize,
    ctx_fields: usize,
    field_total: usize,
    /// Expedition callsigns in the raw text that are not in the reference, and station
    /// callsigns that the raw text had right and the revised text lost while an expedition
    /// callsign appeared (a caller turned into the expedition: the guard of T10.6).
    raw_dx_false: usize,
    ctx_dx_swaps: usize,
    /// The text sent, the raw decoded text and the revised one (for `--dump-clips`; no measure
    /// reads them).
    reference: String,
    raw: String,
    revised: String,
    /// The keying of a `ragchew-open-v1-draft` clip for `--dump-clips` (`None` for the other
    /// suites, whose dumps are unchanged; no measure reads it).
    fist: Option<FistNote>,
    /// The places of a `ragchew-open` clip for `--dump-clips` ([`Clip::places`]; no measure of the benchmark reads them).
    places: Option<Vec<Place>>,
    /// The record of `--timeline-out` for the clip (`None` without the flag; no measure reads it).
    timeline: Option<serde_json::Value>,
    /// With `--rolling` (and the general profile): the revisions the engine dropped as late in the
    /// clip and the `Settled` events it sent (`None` without the option; no measure reads them).
    rolling: Option<RollingCount>,
    /// With `--second-lm`: how many revisions have the text of the second opinion (no measure reads it).
    second: Option<u64>,
    /// With `--second-foreign`: how many second readings were made with the knowledge of foreign conversations.
    foreign: Option<u64>,
}

/// The counts of the rolling option for one clip.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub(crate) struct RollingCount {
    /// `Engine::rolling_late()` at the end of the clip.
    late: u64,
    /// Number of `Settled` events (a lower bound of the number of segments searched).
    settled: u64,
}

/// The keying of a clip as `--dump-clips` writes it for `ragchew-open-v1-draft`: the kind
/// (`machine`, `bug`, `straight`) and the gaps between characters and between words in dots.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct FistNote {
    kind: String,
    char_gap: f64,
    word_gap: f64,
}

/// Per-SNR sums of a set of clips.
#[derive(Clone, Default, Debug, PartialEq)]
pub(crate) struct SnrAgg {
    pub(crate) snr_db: f64,
    pub(crate) raw_errors: u64,
    pub(crate) ctx_errors: u64,
    pub(crate) ref_len: u64,
    pub(crate) raw_found: usize,
    pub(crate) ctx_found: usize,
    pub(crate) total: usize,
    pub(crate) raw_fields: usize,
    pub(crate) ctx_fields: usize,
    pub(crate) field_total: usize,
    pub(crate) raw_dx_false: usize,
    pub(crate) ctx_dx_swaps: usize,
}

fn ratio(n: u64, d: u64) -> f64 {
    if d == 0 {
        0.0
    } else {
        n as f64 / d as f64
    }
}

impl SnrAgg {
    pub(crate) fn raw_cer(&self) -> f64 {
        ratio(self.raw_errors, self.ref_len)
    }
    pub(crate) fn ctx_cer(&self) -> f64 {
        ratio(self.ctx_errors, self.ref_len)
    }
    fn call_acc(found: usize, total: usize) -> f64 {
        ratio(found as u64, total as u64)
    }
}

/// Sums clip results per SNR index (ascending); SNRs without clips are left out.
pub(crate) fn aggregate(res: &[ClipRes]) -> Vec<SnrAgg> {
    let mut out = Vec::new();
    for (si, &snr) in BENCH_SNRS.iter().enumerate() {
        let mut a = SnrAgg {
            snr_db: snr,
            ..SnrAgg::default()
        };
        let mut any = false;
        for r in res.iter().filter(|r| r.snr_idx == si) {
            any = true;
            a.raw_errors += r.raw_errors;
            a.ctx_errors += r.ctx_errors;
            a.ref_len += r.ref_len;
            a.raw_found += r.raw_found;
            a.ctx_found += r.ctx_found;
            a.total += r.total;
            a.raw_fields += r.raw_fields;
            a.ctx_fields += r.ctx_fields;
            a.field_total += r.field_total;
            a.raw_dx_false += r.raw_dx_false;
            a.ctx_dx_swaps += r.ctx_dx_swaps;
        }
        if any {
            out.push(a);
        }
    }
    out
}

/// Guard conditions of T8.6: on `oov-v1` the context costs at most 1 point of CER at every SNR; on
/// `synthetic-v1` (callsigns from the book) it is never worse. Returns one message per violation.
pub(crate) fn guard_violations(family: Family, aggs: &[SnrAgg]) -> Vec<String> {
    let tol = match family {
        Family::Oov
        | Family::Profile(_)
        | Family::RagchewOpen
        | Family::RagchewOpenV1
        | Family::RagchewLong => OOV_GUARD,
        Family::InBook => 0.0,
    };
    aggs.iter()
        .filter(|a| a.ctx_cer() > a.raw_cer() + tol + EPS)
        .map(|a| {
            format!(
                "{:+.0} dB: CER raw {:.2}% -> ctx {:.2}% (allowed increase {:.0} pp)",
                a.snr_db,
                100.0 * a.raw_cer(),
                100.0 * a.ctx_cer(),
                100.0 * tol
            )
        })
        .collect()
}

/// Words of the regenerated language-model corpus that look like callsigns (a letter and a digit).
fn callsign_like_words(tokens: &[u8]) -> HashSet<String> {
    cw_core::token::decode(tokens)
        .split(' ')
        .map(|w| w.trim_end_matches('?'))
        .filter(|w| {
            w.len() >= 3
                && w.chars().any(|c| c.is_ascii_digit())
                && w.chars().any(|c| c.is_ascii_alphabetic())
                && !matches!(*w, "5NN" | "9NN")
        })
        .map(str::to_string)
        .collect()
}

/// Callsigns that `oov-v1` must avoid: the callsign book and the corpus the language model was
/// trained on (regenerated from `tokens` and `seed`, with the book when `lm_used_scp`, as `lm-train` does).
pub(crate) fn known_callsigns(
    scp: &[String],
    corpus_tokens: usize,
    corpus_seed: u64,
    lm_used_scp: bool,
) -> HashSet<String> {
    let mut known: HashSet<String> = scp.iter().cloned().collect();
    if corpus_tokens > 0 {
        let book: &[String] = if lm_used_scp { scp } else { &[] };
        known.extend(callsign_like_words(&corpus(
            corpus_tokens,
            corpus_seed,
            book,
        )));
    }
    known
}

/// The callsigns of the mode model's corpus for `profile` (T38.4, stage 3). Regenerated from the
/// same seed and `tokens` as `lm-train --traffic` (no book, as there).
pub(crate) fn mode_known_callsigns(profile: &ContextProfile, tokens: usize) -> HashSet<String> {
    if tokens == 0 {
        return HashSet::new();
    }
    callsign_like_words(&mode_corpus(LmMode::of_profile(profile), tokens))
}

/// Whether the mode corpus callsigns are known to `oov-v1` and the profile suites: with
/// `--lm-mode` (the model is the mode model) or `--known-mode-calls` (only the set changes).
pub(crate) fn known_mode_calls(a: &BenchArgs) -> bool {
    a.lm_mode || a.known_mode_calls
}

/// The callsigns the context run must avoid: the book and the corpus of `--lm`, and with
/// `mode_calls` the callsigns of the mode corpus for `profile` as well. The language model is
/// not chosen here, so the flag alone changes only this set.
pub(crate) fn run_known_set(
    scp: &[String],
    corpus_tokens: usize,
    corpus_seed: u64,
    lm_used_scp: bool,
    mode_calls: bool,
    profile: &ContextProfile,
) -> HashSet<String> {
    let mut known = known_callsigns(scp, corpus_tokens, corpus_seed, lm_used_scp);
    if mode_calls {
        known.extend(mode_known_callsigns(profile, corpus_tokens));
    }
    known
}

/// Largest `--lead-in-s`: a bound against typing errors (the range proposed before freezing the
/// suite is 0.3 to 6 s; `MAX_CLIP_S` itself is far above).
const MAX_LEAD_IN_S: f64 = 20.0;

/// The lead-in of `ragchew-open-v1-draft` clips (s), the base of `--lead-in-rotate` without `--lead-in-s`.
const OPEN_LEAD_IN_S: f64 = OPEN_LEAD_IN_BASE_S;

/// `--lead-in-s` and `--lead-in-rotate`: set the silence before the first mark of every clip of
/// `ragchew-open-v1-draft` (nothing to do without both). With `rotate` the lead-in of a clip is
/// `base + 0.004 * (clip mod 4)`, `base` being `lead_in_s` or the suite's 1.5 s; otherwise it is
/// `lead_in_s`. An error for another suite or a final value outside `0..=MAX_LEAD_IN_S`.
fn apply_lead_in(
    clips: &mut [Clip],
    family: Family,
    lead_in_s: Option<f64>,
    rotate: bool,
) -> Result<()> {
    if lead_in_s.is_none() && !rotate {
        return Ok(());
    }
    let opt = if rotate {
        "--lead-in-rotate"
    } else {
        "--lead-in-s"
    };
    if !matches!(family, Family::RagchewOpen) {
        bail!("{opt} applies to --suite ragchew-open-v1-draft only");
    }
    let base = lead_in_s.unwrap_or(OPEN_LEAD_IN_S);
    for c in clips {
        let l = if rotate {
            open_lead_in_s(base, c.clip)
        } else {
            base
        };
        if !(l.is_finite() && (0.0..=MAX_LEAD_IN_S).contains(&l)) {
            bail!("the lead-in ({opt}) must be between 0 and {MAX_LEAD_IN_S} seconds, got {l}");
        }
        c.sc.lead_in_s = l;
    }
    Ok(())
}

/// `--open-texts`: the clips of `ragchew-open-v1-draft` with the texts of a file, a few sentences a line ([`own_scenario`]); the speeds, the SNRs
/// and the seeds stay. An error for another suite and for a file without a text.
fn apply_open_texts(
    clips: &mut [Clip],
    family: Family,
    file: Option<&Path>,
    known: &HashSet<String>,
) -> Result<()> {
    let Some(file) = file else {
        return Ok(());
    };
    if family != Family::RagchewOpen {
        bail!("--open-texts applies to --suite {OPEN_SUITE} only");
    }
    let texts = cw_core::limits::read_text_capped(file, cw_core::limits::MAX_TEXT_FILE_BYTES)
        .with_context(|| format!("reading {}", file.display()))?;
    let lines = texts.lines().map(str::trim);
    let texts: Vec<String> = lines
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(str::to_string)
        .collect();
    if texts.is_empty() {
        bail!("{} has no text", file.display());
    }
    for c in clips {
        let is_speed = |w: &f64| (w - c.wpm).abs() < 1e-9;
        let wpm_idx = OPEN_WPMS.iter().position(is_speed).unwrap_or(0);
        let hand = c.sc.primary.fist.kind != cw_sim::keying::FistKind::Machine;
        let is_known = |w: &str| known.contains(w);
        let (sc, text) = own_scenario(&texts, hand, c.snr_idx, wpm_idx, c.clip, &is_known)
            .ok_or_else(|| anyhow!("no text for a clip in {}", file.display()))?;
        (c.sc, c.places) = (sc, Some(text.places));
        if let Err(e) = cw_core::token::encode(&c.sc.primary.text) {
            bail!("{}: {:?}: {e}", file.display(), c.sc.primary.text);
        }
    }
    Ok(())
}

fn clips_for(
    family: Family,
    seed_base: u64,
    conds: &[BenchCond],
    snr_idx: &[usize],
    wpm_idx: &[usize],
    clip_range: std::ops::Range<u32>,
    known: &HashSet<String>,
) -> Result<Vec<Clip>> {
    let mut v = Vec::new();
    for &cond in conds {
        for &si in snr_idx {
            for &wi in wpm_idx {
                for clip in clip_range.clone() {
                    let wpm = match family {
                        Family::RagchewOpen | Family::RagchewOpenV1 => {
                            *OPEN_WPMS.get(wi).ok_or_else(|| {
                                anyhow!("speed index {wi} is not in the grid of {OPEN_SUITE}")
                            })?
                        }
                        Family::RagchewLong => *LONG_WPMS.get(wi).ok_or_else(|| {
                            anyhow!("speed index {wi} is not in the grid of {LONG_SUITE}")
                        })?,
                        _ => BENCH_WPMS[wi],
                    };
                    let mut traffic = None;
                    let mut places = None;
                    let sc = match family {
                        Family::RagchewOpen | Family::RagchewOpenV1 => {
                            let scenario = match family {
                                Family::RagchewOpen => open_scenario,
                                _ => open_scenario_v1,
                            };
                            let is_known = |c: &str| known.contains(c);
                            let (sc, text) =
                                scenario(cond == BenchCond::Hand, si, wi, clip, &is_known)
                                    .ok_or_else(|| {
                                        anyhow!("no unknown callsign found for a profile clip")
                                    })?;
                            places = Some(text.places);
                            sc
                        }
                        Family::RagchewLong => {
                            long_scenario(cond == BenchCond::Hand, si, wi, clip, &|c| {
                                known.contains(c)
                            })
                            .ok_or_else(|| anyhow!("no unknown callsign found for a profile clip"))?
                            .0
                        }
                        Family::Profile(t) => {
                            traffic = Some(t);
                            profile_scenario(seed_base, t, si, wi, clip, &|c| known.contains(c))
                                .ok_or_else(|| {
                                    anyhow!("no unknown callsign found for a profile clip")
                                })?
                                .0
                        }
                        Family::InBook => seeded_scenario(seed_base, cond, si, wi, clip),
                        Family::Oov => {
                            oov_scenario(seed_base, si, wi, clip, &|c| known.contains(c))
                                .ok_or_else(|| {
                                    anyhow!("no unknown callsign found for an oov-v1 clip")
                                })?
                        }
                    };
                    v.push(Clip {
                        snr_idx: si,
                        clip,
                        cond_name: cond_name(family, cond),
                        wpm,
                        sc,
                        traffic,
                        note_fist: matches!(
                            family,
                            Family::RagchewOpen | Family::RagchewOpenV1 | Family::RagchewLong
                        ),
                        places,
                    });
                }
            }
        }
    }
    Ok(v)
}

/// Writes the callsign book used for a run: the user's list plus, for `InBook`, the callsigns of
/// the clips themselves (the "callsigns from the book" case). Returns the file.
fn write_book(dir: &Path, name: &str, scp: &[String], clips: &[Clip]) -> Result<PathBuf> {
    let mut calls: Vec<&str> = scp.iter().map(String::as_str).collect();
    for c in clips {
        calls.extend(c.sc.callsigns.iter().map(String::as_str));
    }
    calls.sort_unstable();
    calls.dedup();
    let p = dir.join(name);
    std::fs::write(&p, calls.join("\n") + "\n")
        .with_context(|| format!("writing {}", p.display()))?;
    Ok(p)
}

/// A clip of a profile suite, of `ragchew-open-v1-draft`, `ragchew-long-v1-draft` or of `fist-v1` exactly as `bench --context` renders it
/// (same scenario, same index), for the tools that decode it in their own way (`cw-lab decode-trace`,
/// T47.2c). Nothing here is read by `bench`.
#[derive(Clone, Debug)]
pub struct SuiteClip {
    /// The clip's index in its suite (counted from `--clip-start`).
    pub clip: u32,
    /// SNR of the clip's cell in dB.
    pub snr_db: f64,
    /// Speed of the clip's cell in words per minute (the speed the clip is keyed at).
    pub wpm: f64,
    /// The cell name as `--dump-clips` writes it (`machine-snr-3-wpm22`).
    pub cell: String,
    /// What was sent and how: the scenario `bench` renders.
    pub scenario: Scenario,
    /// The keying (`machine`, `bug`, `straight`, `paddle`) and the gaps between characters and
    /// words in dots, for `ragchew-open-v1-draft`, `ragchew-long-v1-draft` and `fist-v1`; `None` for the other suites.
    pub fist: Option<(String, f64, f64)>,
}

/// The clips `bench --suite S --context ... --clips N` renders for a profile suite or for
/// `ragchew-open-v1-draft` or `ragchew-open-v1` (the latter with the lead-in phase rotated by the
/// clip number, `open_scenario_v1`), in the order of `--dump-clips`; for `fist-v1` the clips of every cell
/// (`fist_scenario`, the fist's kind as the keying) in the order of that suite's dump. The callsign set the clips avoid comes
/// from `--scp`, `--lm-corpus-tokens`, `--lm-corpus-seed`, `--lm-scp`, `--lm-mode`,
/// `--known-mode-calls` and `--profile`, as in `bench`. `clips_n` clips per cell from `--clip-start`.
pub fn suite_clips(a: &BenchArgs, clips_n: u32) -> Result<Vec<SuiteClip>> {
    if a.suite == "fist-v1" {
        let mut v = Vec::new();
        for cell in fist_cells() {
            for k in 0..clips_n {
                let clip = a.clip_start + k;
                let sc = fist_scenario(&cell, clip);
                let f = &sc.primary.fist;
                v.push(SuiteClip {
                    clip,
                    snr_db: cell.snr_db,
                    wpm: cell.wpm,
                    cell: cell.name.clone(),
                    fist: Some((
                        format!("{:?}", f.kind).to_lowercase(),
                        f.char_gap,
                        f.word_gap,
                    )),
                    scenario: sc,
                });
            }
        }
        return Ok(v);
    }
    let scp = read_scp(&a.scp)?;
    let profile =
        ContextProfile::from_options(&a.profile, a.exchange.as_deref(), a.dx_call.as_deref())
            .map_err(|e| anyhow!("{e}"))?;
    let known = run_known_set(
        &scp,
        a.lm_corpus_tokens,
        a.lm_corpus_seed,
        a.lm_scp,
        known_mode_calls(a),
        &profile,
    );
    let mut all_snr: Vec<usize> = (0..BENCH_SNRS.len()).collect();
    let (family, seed, conds, all_wpm): (Family, u64, Vec<BenchCond>, Vec<usize>) =
        if let Some(t) = profile_suite(&a.suite) {
            (
                Family::Profile(t),
                PROFILE_SEED,
                vec![BenchCond::Awgn],
                (0..BENCH_WPMS.len()).collect(),
            )
        } else if is_open_suite(&a.suite) {
            (
                open_family(&a.suite),
                OPEN_SEED_MACHINE,
                vec![BenchCond::Awgn, BenchCond::Hand],
                (0..OPEN_WPMS.len()).collect(),
            )
        } else if is_long_suite(&a.suite) {
            all_snr = LONG_SNR_IDX.to_vec();
            (
                Family::RagchewLong,
                LONG_SEED_MACHINE,
                vec![BenchCond::Awgn, BenchCond::Hand],
                (0..LONG_WPMS.len()).collect(),
            )
        } else {
            bail!(
                "suite {} is not a profile suite, {OPEN_SUITE} or {LONG_SUITE}",
                a.suite
            );
        };
    let range = a.clip_start..a.clip_start.saturating_add(clips_n);
    let clips = clips_for(family, seed, &conds, &all_snr, &all_wpm, range, &known)?;
    Ok(clips
        .into_iter()
        .map(|c| SuiteClip {
            clip: c.clip,
            snr_db: BENCH_SNRS[c.snr_idx],
            wpm: c.wpm,
            cell: format!("{}-snr{}-wpm{}", c.cond_name, BENCH_SNRS[c.snr_idx], c.wpm),
            fist: c.note_fist.then(|| {
                (
                    format!("{:?}", c.sc.primary.fist.kind).to_lowercase(),
                    c.sc.primary.fist.char_gap,
                    c.sc.primary.fist.word_gap,
                )
            }),
            scenario: c.sc,
        })
        .collect())
}

/// Rounds to 1e-6, for the timeline file.
fn r6(x: f64) -> f64 {
    (x * 1e6).round() / 1e6
}

/// The text of a token for the timeline file (empty for a token without a text, which
/// `cw_core::token::decode` leaves out of `decoded` as well).
fn token_text(t: u8) -> &'static str {
    cw_core::token::token_str(t).unwrap_or("")
}

/// The record of `--timeline-out` for one clip: what was sent (`reference`, `ref_chars`), every
/// `Char` and `Revision` event with the stream time at which the engine handed it out (`emit_s`),
/// and the texts the clip ends with. `emit_s` of an event is the time of the stream after the block
/// of audio that was pushed when it came out (blocks of 1024 samples, the context searches settled
/// after each block), the length of the audio for the events of `finish`. With the rolling option
/// (`rolling` is `Some`) the record also has `settled`, one `{t, late, emit_s}` per `Settled`
/// event, and `rolling_late`; without it the record is as it was before M48.
fn timeline_record(
    clip: &Clip,
    labels: &cw_sim::scenario::Labels,
    ev: &[EngineEvent],
    emit: &[f64],
    decoded: &str,
    decoded_raw: &str,
    rolling: Option<RollingCount>,
) -> serde_json::Value {
    let mut chars = Vec::new();
    let mut revisions = Vec::new();
    let mut settled = Vec::new();
    for (x, &t) in ev.iter().zip(emit) {
        match x {
            EngineEvent::Char { ch, .. } => {
                chars.push(json!([token_text(ch.token), r6(ch.time_s), r6(t)]));
            }
            EngineEvent::Revision {
                t_start,
                t_end,
                raw,
                ctx,
                ctx_tokens,
                ..
            } => revisions.push(json!({
                "t_start": r6(*t_start), "t_end": r6(*t_end), "raw": raw, "ctx": ctx,
                "ctx_tokens": ctx_tokens,
                "ctx_chars": ctx_tokens.iter().map(|&k| token_text(k)).collect::<Vec<_>>(),
                "emit_s": r6(t),
            })),
            EngineEvent::Settled { t: st, late, .. } => {
                settled.push(json!({"t": r6(*st), "late": late, "emit_s": r6(t)}));
            }
            _ => {}
        }
    }
    let ref_chars: Vec<serde_json::Value> = labels
        .chars
        .iter()
        .map(|c| json!([token_text(c.token), r6(c.t_start), r6(c.t_end)]))
        .collect();
    let mut v = json!({
        "cell": format!("{}-snr{}-wpm{}", clip.cond_name, BENCH_SNRS[clip.snr_idx], clip.wpm),
        "clip": clip.clip, "snr_db": BENCH_SNRS[clip.snr_idx], "wpm": clip.wpm,
        "duration_s": r6(labels.duration_s), "reference": labels.text,
        "ref_chars": ref_chars, "chars": chars, "revisions": revisions,
        "decoded": decoded, "decoded_raw": decoded_raw,
    });
    if let (Some(r), Some(o)) = (rolling, v.as_object_mut()) {
        o.insert("settled".to_string(), json!(settled));
        o.insert("rolling_late".to_string(), json!(r.late));
    }
    if let (true, Some(o)) = (clip.note_fist, v.as_object_mut()) {
        let f = &clip.sc.primary.fist;
        o.insert(
            "fist".to_string(),
            json!(format!("{:?}", f.kind).to_lowercase()),
        );
        o.insert("char_gap".to_string(), json!(f.char_gap));
        o.insert("word_gap".to_string(), json!(f.word_gap));
    }
    v
}

fn decode_clip(
    clip: &Clip,
    auto_tune: bool,
    decoder: &DecoderKind,
    context: Option<&ContextConfig>,
    parts: EngineParts,
    timeline: bool,
) -> Result<ClipRes> {
    let sc = &clip.sc;
    let (audio, labels) = render(sc);
    let mode = if auto_tune {
        Mode::Single {
            target_hz: sc.primary.tx.freq_hz,
            capture_hz: 100.0,
        }
    } else {
        Mode::Fixed {
            freq_hz: sc.primary.tx.freq_hz + sc.tune_err_hz,
        }
    };
    let mut e = Engine::with_parts(
        EngineConfig {
            rtty: None,
            sample_rate: 8000,
            mode,
            decoder: decoder.clone(),
            afc: true,
            emit_spectrum: false,
            capture_features: false,
            context: context.cloned(),
        },
        parts,
    )
    .map_err(|e| anyhow!("{e}"))?;
    let mut ev = Vec::new();
    // the rolling option (only in a context that has it on): the searches are settled after every
    // block as with a timeline, so the point at which a revision comes out is the same on every run
    let rolling = context.is_some_and(|c| c.rolling);
    // with a timeline: the stream time at which each event came out (`settle_context` after every
    // block makes it independent of the load of the machine)
    let mut emit: Vec<f64> = Vec::new();
    let mut pushed = 0usize;
    for b in audio.chunks(1024) {
        e.push_audio(b, &mut ev);
        if timeline || rolling {
            e.settle_context(&mut ev);
        }
        if timeline {
            pushed += b.len();
            emit.resize(ev.len(), pushed as f64 / 8000.0);
        }
    }
    e.finish(&mut ev);
    if timeline {
        emit.resize(ev.len(), audio.len() as f64 / 8000.0);
    }
    let timeline_events = timeline.then(|| (ev.clone(), emit));
    let (mut settled, mut again) = (0u64, 0u64);
    let mut chars: Vec<DecodedChar> = Vec::new();
    let mut revs: Vec<RevOut> = Vec::new();
    for x in ev {
        match x {
            EngineEvent::Settled { .. } => settled += 1,
            EngineEvent::Char { ch, .. } => chars.push(ch),
            EngineEvent::Revision {
                t_start,
                t_end,
                raw,
                ctx,
                alternatives,
                ctx_tokens,
                second,
                ..
            } => {
                again += u64::from(second);
                revs.push(RevOut {
                    t_start,
                    t_end,
                    raw,
                    ctx,
                    alternatives,
                    ctx_tokens,
                });
            }
            _ => {}
        }
    }
    chars.sort_by(|a, b| a.time_s.total_cmp(&b.time_s));
    let raw = chars_to_string(&chars);
    let revised = if revs.is_empty() {
        raw.clone()
    } else {
        let r: Vec<&RevOut> = revs.iter().collect();
        revised_text(&chars, &r)
    };
    let rolling_count = rolling.then(|| RollingCount {
        late: e.rolling_late(),
        settled,
    });
    let timeline_rec = timeline_events.map(|(ev, emit)| {
        timeline_record(clip, &labels, &ev, &emit, &revised, &raw, rolling_count)
    });
    let (mut a_raw, mut a_ctx) = (CerAccum::default(), CerAccum::default());
    a_raw.add(&labels.text, &raw);
    a_ctx.add(&labels.text, &revised);
    let (raw_found, total) = callsign_hits(&sc.callsigns, &raw);
    let (ctx_found, _) = callsign_hits(&sc.callsigns, &revised);
    let (raw_fields, field_total) = clip
        .traffic
        .map_or((0, 0), |t| field_hits(t, &labels.text, &raw));
    let ctx_fields = clip
        .traffic
        .map_or(0, |t| field_hits(t, &labels.text, &revised).0);
    let in_ref = count_word(&labels.text, DX_CALL);
    Ok(ClipRes {
        snr_idx: clip.snr_idx,
        clip: clip.clip,
        cond: clip.cond_name.clone(),
        wpm: clip.wpm,
        raw_errors: a_raw.errors,
        ctx_errors: a_ctx.errors,
        ref_len: a_raw.ref_len,
        raw_found,
        ctx_found,
        total,
        raw_fields,
        ctx_fields,
        field_total,
        raw_dx_false: count_word(&raw, DX_CALL).saturating_sub(in_ref),
        ctx_dx_swaps: dx_swaps(&sc.callsigns, &raw, &revised),
        reference: labels.text,
        raw,
        revised,
        fist: clip.note_fist.then(|| FistNote {
            kind: format!("{:?}", sc.primary.fist.kind).to_lowercase(),
            char_gap: sc.primary.fist.char_gap,
            word_gap: sc.primary.fist.word_gap,
        }),
        places: clip.places.clone(),
        timeline: timeline_rec,
        rolling: rolling_count,
        second: context.and_then(|c| c.second.as_ref()).map(|_| again),
        foreign: (context.and_then(|c| c.second.as_ref()))
            .and_then(|s| s.foreign.as_ref())
            .map(|_| e.foreign_readings()),
    })
}

fn measure(
    clips: &[Clip],
    auto_tune: bool,
    decoder: &DecoderKind,
    context: &ContextConfig,
    threads: usize,
) -> Result<Vec<SnrAgg>> {
    Ok(aggregate(&measure_clips(
        clips,
        auto_tune,
        decoder,
        Some(context),
        false,
        threads,
    )?))
}

/// The context of `--context` for a suite that takes the callsign book as it is (its own callsigns are not added to it).
pub(crate) fn context_config(a: &BenchArgs) -> Result<ContextConfig> {
    let lm_path = a.lm.clone().context("--context needs --lm FILE")?;
    let profile =
        ContextProfile::from_options(&a.profile, a.exchange.as_deref(), a.dx_call.as_deref())
            .map_err(|e| anyhow!("{e}"))?;
    // `--rolling` acts in the general profile only (a warning otherwise, the run as without)
    let rolling = a.rolling && crate::engine_args::rolling_applies(&profile);
    let mut c = ContextConfig {
        cty_path: None,
        lm_path,
        scp_path: a.scp.clone(),
        active_path: a.active_list()?,
        lm_weight: a.lm_weight,
        call_bonus: a.call_bonus,
        profile,
        length_bonus: a.length_bonus,
        beam: a.beam,
        n_best: a.n_best,
        lm_mode: a.lm_mode,
        memory: a.memory,
        rolling,
        words_path: None,
        abbrev_path: None,
        word_bonus: 0.0,
        word_letter_bonus: 0.0,
        second: crate::engine_args::second_opinion(
            a.second_lm.as_deref(),
            rolling,
            a.second_foreign.as_deref(),
            a.later_sound,
        ),
    };
    // the word scorer (T48.7) acts in the general profile only (a warning otherwise, the run
    // as without)
    a.words.apply(&mut c);
    c.validate().map_err(|e| anyhow!("{e}"))?;
    Ok(c)
}

/// The model and the context data of [`decode_clip`], as `Engine::new` reads them, but once for all the clips.
pub(crate) fn clip_parts(
    decoder: &DecoderKind,
    context: Option<&ContextConfig>,
) -> Result<EngineParts> {
    let model = match decoder {
        DecoderKind::Classic => None,
        DecoderKind::Neural { model_dir } => Some(Arc::new(
            cw_decode::Model::load(model_dir).map_err(|e| anyhow!("{}", EngineError::from(e)))?,
        )),
    };
    let parts = match (context, &model) {
        (Some(c), Some(_)) => load_context_parts(c).map_err(|e| anyhow!("{e}"))?,
        _ => EngineParts::default(),
    };
    Ok(EngineParts { model, ..parts })
}

/// The result of every clip, in the order of `clips` (for `--clips-out`). Without `context` the
/// engine has none (only `--timeline-out` runs so); with `timeline` every result holds the clip's
/// record of the timeline file.
fn measure_clips(
    clips: &[Clip],
    auto_tune: bool,
    decoder: &DecoderKind,
    context: Option<&ContextConfig>,
    timeline: bool,
    threads: usize,
) -> Result<Vec<ClipRes>> {
    let parts = clip_parts(decoder, context)?;
    parallel(clips.len(), threads, |i| {
        decode_clip(
            &clips[i],
            auto_tune,
            decoder,
            context,
            parts.clone(),
            timeline,
        )
    })
}

/// One record per clip for `--clips-out`: the clip's index in the run and the counts of
/// [`ClipRes`]; `snr_db` names its SNR. Two runs of the same suite list the same clips in the
/// same order, so the records can be paired.
fn clips_json(res: &[ClipRes]) -> serde_json::Value {
    let recs: Vec<serde_json::Value> = res
        .iter()
        .map(|r| {
            let mut v = json!({
                "clip": r.clip, "cond": r.cond, "wpm": r.wpm,
                "snr_db": BENCH_SNRS[r.snr_idx],
                "raw_errors": r.raw_errors, "ctx_errors": r.ctx_errors, "ref_len": r.ref_len,
                "raw_found": r.raw_found, "ctx_found": r.ctx_found, "total": r.total,
                "raw_fields": r.raw_fields, "ctx_fields": r.ctx_fields, "field_total": r.field_total,
                "raw_dx_false": r.raw_dx_false, "ctx_dx_swaps": r.ctx_dx_swaps,
            });
            if let (Some(c), Some(o)) = (r.rolling, v.as_object_mut()) {
                o.insert("rolling_late".to_string(), json!(c.late));
                o.insert("rolling_settled".to_string(), json!(c.settled));
            }
            if let (Some(n), Some(o)) = (r.second, v.as_object_mut()) {
                o.insert("second".to_string(), json!(n));
            }
            if let (Some(n), Some(o)) = (r.foreign, v.as_object_mut()) {
                o.insert("foreign".to_string(), json!(n));
            }
            v
        })
        .collect();
    serde_json::Value::Array(recs)
}

/// One record per clip for `--dump-clips` (profile suites): the same keys as the other suites'
/// dumps (`cell`, `clip`, `errors`, `reference`, `decoded`) with the cell named by condition,
/// SNR and speed. `decoded` is the text revised with context (what the program shows) and
/// `errors` its edit count; `decoded_raw` and `errors_raw` are the raw text's. `--dump-cell`
/// keeps the cells whose name contains the text. Same clips and order as `--clips-out`. For
/// `ragchew-open-v1-draft` a record also has `fist`, `char_gap` and `word_gap` (the keying), `places` (the callsigns, names and towns that
/// the generator put into the text: `kind`, `start` = the first character, `len`, `value`), and what the QSO notes take from the text sent
/// and from the decoded one ([`notes_json`]).
fn dump_json(res: &[ClipRes], cell_filter: Option<&str>) -> serde_json::Value {
    let recs: Vec<serde_json::Value> = res
        .iter()
        .map(|r| {
            (
                format!("{}-snr{}-wpm{}", r.cond, BENCH_SNRS[r.snr_idx], r.wpm),
                r,
            )
        })
        .filter(|(cell, _)| cell_filter.is_none_or(|n| cell.contains(n)))
        .map(|(cell, r)| {
            let mut v = json!({
                "cell": cell, "clip": r.clip, "snr_db": BENCH_SNRS[r.snr_idx], "wpm": r.wpm,
                "errors": r.ctx_errors, "reference": r.reference, "decoded": r.revised,
                "errors_raw": r.raw_errors, "decoded_raw": r.raw,
            });
            if let (Some(f), Some(o)) = (&r.fist, v.as_object_mut()) {
                o.insert("fist".to_string(), json!(f.kind));
                o.insert("char_gap".to_string(), json!(f.char_gap));
                o.insert("word_gap".to_string(), json!(f.word_gap));
            }
            if let (Some(p), Some(o)) = (&r.places, v.as_object_mut()) {
                o.insert("places".to_string(), places_json(p));
                o.insert("notes_sent".to_string(), notes_json(&r.reference));
                o.insert("notes_read".to_string(), notes_json(&r.revised));
            }
            if let (Some(n), Some(o)) = (r.foreign, v.as_object_mut()) {
                o.insert("foreign".to_string(), json!(n));
            }
            v
        })
        .collect();
    serde_json::Value::Array(recs)
}

/// The places of a text for `--dump-clips`.
fn places_json(places: &[Place]) -> serde_json::Value {
    let one = |p: &Place| {
        let kind = match p.kind {
            PlaceKind::Call => "call",
            PlaceKind::Name => "name",
            PlaceKind::Town => "town",
        };
        json!({"kind": kind, "start": p.start, "len": p.value.chars().count(), "value": p.value})
    };
    places.iter().map(one).collect()
}

/// The callsign, the name and the town that the QSO notes take from a text, with nothing but its letters: as if one station had sent it
/// evenly (0.1 s a character).
fn notes_json(text: &str) -> serde_json::Value {
    let mut notes = QsoNotes::new(None);
    for (i, token) in encode_lossy(&format!("{text} ")).into_iter().enumerate() {
        notes.push(0, &DecodedChar::new(token, 1.0 + 0.1 * i as f64, 0.99));
    }
    notes.end_channel(0);
    let view = notes.view();
    json!({
        "call": view.text(NoteField::TheirCall), "name": view.text(NoteField::Name), "town": view.text(NoteField::Qth),
    })
}

/// The file of `--timeline-out`: one JSON line per clip in the order of `--dump-clips` (the same
/// clips, and with `--dump-cell` the same cells).
fn timeline_jsonl(res: &[ClipRes], cell_filter: Option<&str>) -> String {
    let mut out = String::new();
    for r in res {
        let cell = format!("{}-snr{}-wpm{}", r.cond, BENCH_SNRS[r.snr_idx], r.wpm);
        if cell_filter.is_some_and(|n| !cell.contains(n)) {
            continue;
        }
        if let Some(t) = &r.timeline {
            out.push_str(&t.to_string());
            out.push('\n');
        }
    }
    out
}

fn pct(v: f64) -> String {
    format!("{:.1}", 100.0 * v)
}

fn print_table(title: &str, aggs: &[SnrAgg]) {
    let fields = aggs.iter().any(|a| a.field_total > 0);
    let extra = if fields {
        " exchange acc raw -> ctx [%] |"
    } else {
        ""
    };
    let extra_sep = if fields { "---:|" } else { "" };
    println!("\n{title}\n\n| SNR dB | CER raw -> ctx [%] | callsign acc raw -> ctx [%] |{extra}\n|---:|---:|---:|{extra_sep}");
    for a in aggs {
        let mut row = format!(
            "| {:+.0} | {} -> {} | {} -> {} |",
            a.snr_db,
            pct(a.raw_cer()),
            pct(a.ctx_cer()),
            pct(SnrAgg::call_acc(a.raw_found, a.total)),
            pct(SnrAgg::call_acc(a.ctx_found, a.total)),
        );
        if fields {
            row += &format!(
                " {} -> {} |",
                pct(SnrAgg::call_acc(a.raw_fields, a.field_total)),
                pct(SnrAgg::call_acc(a.ctx_fields, a.field_total)),
            );
        }
        println!("{row}");
    }
}

fn aggs_json(aggs: &[SnrAgg]) -> serde_json::Value {
    aggs.iter()
        .map(|a| {
            json!({
                "snr_db": a.snr_db, "raw_cer": a.raw_cer(), "ctx_cer": a.ctx_cer(),
                "raw_call_acc": SnrAgg::call_acc(a.raw_found, a.total),
                "ctx_call_acc": SnrAgg::call_acc(a.ctx_found, a.total),
                "ref_tokens": a.ref_len,
                "raw_field_acc": SnrAgg::call_acc(a.raw_fields, a.field_total),
                "ctx_field_acc": SnrAgg::call_acc(a.ctx_fields, a.field_total),
                "field_total": a.field_total,
                "raw_dx_false": a.raw_dx_false, "ctx_dx_swaps": a.ctx_dx_swaps,
                "callers": a.total,
            })
        })
        .collect()
}

/// Mean character accuracy (1 - CER) over all tokens of the aggregates.
fn accuracy(aggs: &[SnrAgg]) -> f64 {
    let (e, n) = aggs
        .iter()
        .fold((0u64, 0u64), |s, a| (s.0 + a.ctx_errors, s.1 + a.ref_len));
    1.0 - ratio(e, n)
}

fn scratch_dir() -> Result<PathBuf> {
    let d = std::env::temp_dir().join(format!("cw-bench-ctx-{}", std::process::id()));
    std::fs::create_dir_all(&d).with_context(|| format!("creating {}", d.display()))?;
    Ok(d)
}

fn read_scp(path: &Option<PathBuf>) -> Result<Vec<String>> {
    match path {
        None => Ok(Vec::new()),
        Some(p) => Ok(parse_scp(
            &cw_core::limits::read_text_capped(p, cw_core::limits::MAX_TEXT_FILE_BYTES)
                .with_context(|| format!("reading {}", p.display()))?,
        )),
    }
}

/// Runs `bench` for the context suites (`--context`, `--tune`, `--suite oov-v1`).
pub(crate) fn run(
    a: &BenchArgs,
    decoder: &DecoderKind,
    conds: &[BenchCond],
    clips_n: u32,
    threads: usize,
) -> Result<()> {
    if !matches!(decoder, DecoderKind::Neural { .. }) {
        bail!("context benchmarks need --decoder neural");
    }
    if a.tune && a.dump_clips.is_some() {
        bail!("--dump-clips does not apply to --tune");
    }
    // `--timeline-out` alone (no `--context`) runs the profile suites without a context: no
    // revisions, so no language model is needed
    let with_context = a.context || a.tune;
    let lm_path = if with_context {
        Some(a.lm.clone().context("context benchmarks need --lm FILE")?)
    } else {
        None
    };
    let scp = read_scp(&a.scp)?;
    let profile =
        ContextProfile::from_options(&a.profile, a.exchange.as_deref(), a.dx_call.as_deref())
            .map_err(|e| anyhow!("{e}"))?;
    // `--rolling` acts in the general profile only (a warning otherwise, and the run is as without)
    let rolling = a.rolling && crate::engine_args::rolling_applies(&profile);
    if with_context {
        cw_engine::check_search(a.length_bonus, a.beam, a.n_best).map_err(|e| anyhow!("{e}"))?;
    }
    let dir = scratch_dir()?;
    let known = run_known_set(
        &scp,
        a.lm_corpus_tokens,
        a.lm_corpus_seed,
        a.lm_scp,
        known_mode_calls(a),
        &profile,
    );
    let all_snr: Vec<usize> = if is_long_suite(&a.suite) {
        LONG_SNR_IDX.to_vec()
    } else {
        (0..BENCH_SNRS.len()).collect()
    };
    let all_wpm: Vec<usize> = if is_open_suite(&a.suite) {
        (0..OPEN_WPMS.len()).collect()
    } else if is_long_suite(&a.suite) {
        (0..LONG_WPMS.len()).collect()
    } else {
        (0..BENCH_WPMS.len()).collect()
    };
    let result = if a.tune {
        tune(
            a,
            decoder,
            lm_path.as_deref().unwrap_or(Path::new("")),
            &scp,
            &known,
            &dir,
            threads,
            &all_snr,
            &all_wpm,
            &profile,
        )
    } else {
        let (family, seed, conds): (Family, u64, Vec<BenchCond>) =
            if let Some(t) = profile_suite(&a.suite) {
                (Family::Profile(t), PROFILE_SEED, vec![BenchCond::Awgn])
            } else if is_open_suite(&a.suite) {
                // machine keying first, then the hand fist; `open_scenario` has its own seed bases
                // (the one given here is not used)
                (
                    open_family(&a.suite),
                    OPEN_SEED_MACHINE,
                    vec![BenchCond::Awgn, BenchCond::Hand],
                )
            } else if is_long_suite(&a.suite) {
                (
                    Family::RagchewLong,
                    LONG_SEED_MACHINE,
                    vec![BenchCond::Awgn, BenchCond::Hand],
                )
            } else if a.suite == "oov-v1" {
                (Family::Oov, OOV_SEED, vec![BenchCond::Awgn])
            } else {
                (Family::InBook, BENCH_SEED, conds.to_vec())
            };
        let clips_range = a.clip_start..a.clip_start.saturating_add(clips_n);
        let mut clips = clips_for(
            family,
            seed,
            &conds,
            &all_snr,
            &all_wpm,
            clips_range,
            &known,
        )?;
        apply_open_texts(&mut clips, family, a.open_texts.as_deref(), &known)?;
        apply_lead_in(&mut clips, family, a.lead_in_s, a.lead_in_rotate)?;
        let scp_path = match family {
            Family::InBook => Some(write_book(&dir, "book.txt", &scp, &clips)?),
            Family::Oov
            | Family::Profile(_)
            | Family::RagchewOpen
            | Family::RagchewOpenV1
            | Family::RagchewLong => match &a.scp {
                Some(_) => Some(write_book(&dir, "book.txt", &scp, &[])?),
                None => None,
            },
        };
        let active_path = a.active_list()?;
        let mut cfg = lm_path.map(|lm_path| ContextConfig {
            cty_path: None,
            lm_path,
            scp_path,
            active_path,
            lm_weight: a.lm_weight,
            call_bonus: a.call_bonus,
            profile: profile.clone(),
            length_bonus: a.length_bonus,
            beam: a.beam,
            n_best: a.n_best,
            lm_mode: a.lm_mode,
            memory: a.memory,
            rolling,
            words_path: None,
            abbrev_path: None,
            word_bonus: 0.0,
            word_letter_bonus: 0.0,
            second: crate::engine_args::second_opinion(
                a.second_lm.as_deref(),
                rolling,
                a.second_foreign.as_deref(),
                a.later_sound,
            ),
        });
        if let Some(c) = cfg.as_mut() {
            a.words.apply(c);
            c.validate().map_err(|e| anyhow!("{e}"))?;
        }
        let res = measure_clips(
            &clips,
            a.auto_tune,
            decoder,
            cfg.as_ref(),
            a.timeline_out.is_some(),
            threads,
        )?;
        if let Some(p) = &a.timeline_out {
            std::fs::write(p, timeline_jsonl(&res, a.dump_cell.as_deref()))
                .with_context(|| format!("writing {}", p.display()))?;
        }
        let aggs = aggregate(&res);
        if let Some(p) = &a.clips_out {
            std::fs::write(p, serde_json::to_string(&clips_json(&res))?)
                .with_context(|| format!("writing {}", p.display()))?;
        }
        if let Some(p) = &a.dump_clips {
            std::fs::write(
                p,
                serde_json::to_string_pretty(&dump_json(&res, a.dump_cell.as_deref()))?,
            )
            .with_context(|| format!("writing {}", p.display()))?;
        }
        // with the benchmark's own callsigns added to the book, the callsign results are circular
        let in_book = family == Family::InBook;
        print_table(
            &format!(
                "{}{} with context (lm_weight {}, call_bonus {}, length_bonus {}, beam {}, n_best {}){}",
                a.suite,
                match (a.lead_in_s, a.lead_in_rotate) {
                    (Some(l), false) => format!(" (lead-in {l} s)"),
                    (l, true) => format!(
                        " (lead-in {} s + 0.004 s x (clip mod 4), rotated)",
                        l.unwrap_or(OPEN_LEAD_IN_S)
                    ),
                    (None, false) => String::new(),
                },
                a.lm_weight,
                a.call_bonus,
                a.length_bonus,
                a.beam,
                a.n_best,
                if in_book {
                    " [circular: the suite's callsigns are in the book]"
                } else {
                    ""
                }
            ),
            &aggs,
        );
        let v = guard_violations(family, &aggs);
        let rolling_totals = rolling.then(|| {
            res.iter()
                .filter_map(|r| r.rolling)
                .fold((0u64, 0u64), |s, c| (s.0 + c.late, s.1 + c.settled))
        });
        if let Some((late, settled)) = rolling_totals {
            println!("\nrolling: late {late}, settled {settled}");
        }
        let again: Option<u64> = res.iter().map(|r| r.second).sum();
        if let Some(n) = again {
            println!("\nsecond opinion: {n} transmissions or parts of one read again");
        }
        if let Some(p) = &a.out {
            let mut j = json!({
                "suite": a.suite, "lm_weight": a.lm_weight, "call_bonus": a.call_bonus,
                "length_bonus": a.length_bonus, "beam": a.beam, "n_best": a.n_best,
                "lm_mode": cfg.as_ref().map_or(a.lm_mode, |c| c.lm_mode),
                "lm_path": cfg.as_ref().map(|c| effective_lm_path(c).display().to_string()),
                "memory": cfg.as_ref().map_or(a.memory, |c| c.memory),
                "known_mode_calls": known_mode_calls(a),
                "clip_start": a.clip_start, "clips_per_cell": clips_n, "by_snr": aggs_json(&aggs), "guard_violations": v,
                "callsigns_in_book": in_book,
            });
            // only with the option, so that a run without it writes the same file as before
            if let (Some(l), Some(o)) = (a.lead_in_s, j.as_object_mut()) {
                o.insert("lead_in_s".to_string(), json!(l));
            }
            if let (true, Some(o)) = (a.lead_in_rotate, j.as_object_mut()) {
                o.insert("lead_in_rotate".to_string(), json!(true));
            }
            if let (Some(p), Some(o)) = (&a.open_texts, j.as_object_mut()) {
                o.insert("open_texts".to_string(), json!(p.display().to_string()));
            }
            if let (Some((late, settled)), Some(o)) = (rolling_totals, j.as_object_mut()) {
                o.insert("rolling".to_string(), json!(true));
                o.insert("rolling_late".to_string(), json!(late));
                o.insert("rolling_settled".to_string(), json!(settled));
            }
            if let (Some(n), Some(o)) = (again, j.as_object_mut()) {
                o.insert("second".to_string(), json!(n));
            }
            if let Some(o) = j.as_object_mut() {
                crate::engine_args::words_json(cfg.as_ref(), o);
            }
            std::fs::write(p, serde_json::to_string_pretty(&j)?)
                .with_context(|| format!("writing {}", p.display()))?;
        }
        if v.is_empty() {
            println!("\nGuard condition: OK");
            Ok(())
        } else {
            for m in &v {
                println!("GUARD FAILED: {m}");
            }
            Err(anyhow!("guard condition violated at {} SNR(s)", v.len()))
        }
    };
    let _ = std::fs::remove_dir_all(&dir);
    result
}

#[allow(clippy::too_many_arguments)]
fn tune(
    a: &BenchArgs,
    decoder: &DecoderKind,
    lm_path: &Path,
    scp: &[String],
    known: &HashSet<String>,
    dir: &Path,
    threads: usize,
    _all_snr: &[usize],
    _all_wpm: &[usize],
    profile: &ContextProfile,
) -> Result<()> {
    let n = if a.quick { 2 } else { TUNE_CLIPS };
    let inbook = clips_for(
        Family::InBook,
        VAL_SEED,
        &[BenchCond::Awgn],
        &TUNE_SNR_IDX,
        &TUNE_WPM_IDX,
        0..n,
        known,
    )?;
    let oov = clips_for(
        Family::Oov,
        VAL_SEED,
        &[BenchCond::Awgn],
        &TUNE_SNR_IDX,
        &TUNE_WPM_IDX,
        0..n,
        known,
    )?;
    let book_in = write_book(dir, "book-val.txt", scp, &inbook)?;
    let book_oov = a
        .scp
        .as_ref()
        .map(|_| write_book(dir, "book-oov.txt", scp, &[]))
        .transpose()?;
    let mut rows = Vec::new();
    let mut best: Option<(f64, f32, f32)> = None;
    println!("| lm_weight | call_bonus | acc in-book [%] | acc oov [%] | guard |\n|---:|---:|---:|---:|:---|");
    for &w in &LM_WEIGHTS {
        for &b in &CALL_BONUSES {
            let cfg = |scp_path: Option<PathBuf>| ContextConfig {
                cty_path: None,
                lm_path: lm_path.to_path_buf(),
                scp_path,
                active_path: a.active_calls.clone(),
                lm_weight: w,
                call_bonus: b,
                profile: profile.clone(),
                length_bonus: a.length_bonus,
                beam: a.beam,
                n_best: a.n_best,
                lm_mode: a.lm_mode,
                memory: a.memory,
                rolling: false,
                words_path: None,
                abbrev_path: None,
                word_bonus: 0.0,
                word_letter_bonus: 0.0,
                second: None,
            };
            let ai = measure(
                &inbook,
                a.auto_tune,
                decoder,
                &cfg(Some(book_in.clone())),
                threads,
            )?;
            let ao = measure(&oov, a.auto_tune, decoder, &cfg(book_oov.clone()), threads)?;
            let mut v = guard_violations(Family::InBook, &ai);
            v.extend(guard_violations(Family::Oov, &ao));
            let score = (accuracy(&ai) + accuracy(&ao)) / 2.0;
            println!(
                "| {w} | {b} | {} | {} | {} |",
                pct(accuracy(&ai)),
                pct(accuracy(&ao)),
                if v.is_empty() { "ok" } else { "FAIL" }
            );
            rows.push(json!({
                "lm_weight": w, "call_bonus": b, "acc_inbook": accuracy(&ai),
                "acc_oov": accuracy(&ao), "guard_ok": v.is_empty(), "violations": v,
            }));
            if v.is_empty() && best.is_none_or(|x| score > x.0) {
                best = Some((score, w, b));
            }
        }
    }
    if let Some(p) = &a.out {
        let j = json!({"validation_seed": VAL_SEED, "clips_per_cell": n, "grid": rows,
            "length_bonus": a.length_bonus, "beam": a.beam, "n_best": a.n_best,
            "best": best.map(|x| json!({"lm_weight": x.1, "call_bonus": x.2}))});
        std::fs::write(p, serde_json::to_string_pretty(&j)?)
            .with_context(|| format!("writing {}", p.display()))?;
    }
    match best {
        Some((_, w, b)) => {
            println!("\nBest passing the guards: lm_weight {w}, call_bonus {b}");
            Ok(())
        }
        None => bail!(
            "no parameter combination meets the guard conditions: context stays off by default"
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn agg(snr: f64, raw: u64, ctx: u64) -> SnrAgg {
        SnrAgg {
            snr_db: snr,
            raw_errors: raw,
            ctx_errors: ctx,
            ref_len: 1000,
            ..SnrAgg::default()
        }
    }

    #[test]
    fn oov_guard_allows_one_point_and_no_more() {
        assert!(guard_violations(Family::Oov, &[agg(0.0, 100, 110)]).is_empty());
        assert_eq!(
            guard_violations(Family::Oov, &[agg(0.0, 100, 111)]).len(),
            1
        );
        assert!(guard_violations(Family::Oov, &[agg(0.0, 100, 50)]).is_empty());
    }

    #[test]
    fn in_book_guard_requires_no_loss_at_any_snr() {
        assert!(
            guard_violations(Family::InBook, &[agg(0.0, 100, 100), agg(3.0, 80, 20)]).is_empty()
        );
        let v = guard_violations(Family::InBook, &[agg(0.0, 100, 50), agg(3.0, 80, 81)]);
        assert_eq!(v.len(), 1);
        assert!(v[0].starts_with("+3 dB"));
    }

    #[test]
    fn aggregate_sums_per_snr_and_skips_empty_ones() {
        let r = |snr_idx, raw, ctx| ClipRes {
            snr_idx,
            raw_errors: raw,
            ctx_errors: ctx,
            ref_len: 10,
            raw_found: 1,
            ctx_found: 2,
            total: 2,
            ..ClipRes::default()
        };
        let a = aggregate(&[r(4, 3, 1), r(2, 5, 5), r(4, 2, 0)]);
        assert_eq!(a.len(), 2);
        assert!((a[0].snr_db - BENCH_SNRS[2]).abs() < 1e-12);
        assert_eq!((a[1].raw_errors, a[1].ctx_errors, a[1].ref_len), (5, 1, 20));
        assert_eq!((a[1].raw_found, a[1].ctx_found, a[1].total), (2, 4, 4));
        assert!((a[1].raw_cer() - 0.25).abs() < 1e-12);
        assert!((accuracy(&a) - (1.0 - 6.0 / 30.0)).abs() < 1e-12);
    }

    #[test]
    fn a_swap_is_a_caller_lost_while_an_expedition_call_appears() {
        let callers = vec!["K1ABC".to_string(), "DL1XYZ".to_string()];
        // K1ABC became 3Y0J: one swap
        assert_eq!(
            dx_swaps(&callers, "CQ K1ABC TU DL1XYZ", "CQ 3Y0J TU DL1XYZ"),
            1
        );
        // the expedition call was repaired (3YTJ -> 3Y0J) and every caller is still there: none
        assert_eq!(dx_swaps(&callers, "CQ 3YTJ K1ABC", "CQ 3Y0J K1ABC"), 0);
        // a caller lost without any expedition call appearing: not a swap
        assert_eq!(dx_swaps(&callers, "CQ K1ABC", "CQ K1AB"), 0);
        // a repair and an unrelated loss at the same time: capped by what appeared
        assert_eq!(dx_swaps(&callers, "3Y0J K1ABC DL1XYZ", "3Y0J 3Y0J DL1X"), 1);
        assert_eq!(dx_swaps(&[], "3Y0J", "3Y0J 3Y0J"), 0);
    }

    #[test]
    fn exchange_fields_are_counted_in_place_and_per_occurrence() {
        let reference = "CQ TEST K1ABC 5NN 15 15 TU 599 AT";
        assert_eq!(report_fields(reference), vec!["15", "15", "AT"]);
        // all right
        assert_eq!(
            field_hits(Traffic::ContestZone, reference, reference),
            (3, 3)
        );
        // one copy of a doubled field right, the other wrong: 2 of 3
        assert_eq!(
            field_hits(Traffic::ContestZone, reference, "5NN 15 1H TU 599 AT"),
            (2, 3)
        );
        // the right value, but not after a report: nothing (a lucky copy elsewhere is worth nothing)
        assert_eq!(
            field_hits(Traffic::ContestZone, "TU 5NN 15", "15 TU 5NN"),
            (0, 1)
        );
        // missing text: nothing found, the total stays
        assert_eq!(field_hits(Traffic::ContestZone, reference, ""), (0, 3));
        // DX: occurrences of the expedition's callsign, never more found than sent
        assert_eq!(
            field_hits(Traffic::Dx, "CQ 3Y0J UP 3Y0J", "CQ 3Y0J UP"),
            (1, 2)
        );
        assert_eq!(
            field_hits(Traffic::Dx, "CQ 3Y0J UP", "3Y0J 3Y0J 3Y0J"),
            (1, 1)
        );
        assert_eq!(field_hits(Traffic::Ragchew, "R 5NN 15", "R 5NN 15"), (0, 0));
        assert_eq!(multiset_hits(&["A".into(), "A".into()], &["A".into()]), 1);
    }

    #[test]
    fn a_clip_range_gives_the_clips_of_those_indices_and_a_decoded_clip_keeps_them() {
        let known = HashSet::new();
        let cond = BenchCond::Awgn;
        let range = clips_for(
            Family::InBook,
            BENCH_SEED,
            &[cond],
            &[4],
            &[1],
            1000..1003,
            &known,
        )
        .unwrap();
        assert_eq!(range.len(), 3);
        let first = clips_for(
            Family::InBook,
            BENCH_SEED,
            &[cond],
            &[4],
            &[1],
            0..3,
            &known,
        )
        .unwrap();
        for (i, c) in range.iter().enumerate() {
            assert_eq!(c.clip, 1000 + i as u32);
            assert_eq!(
                c.sc,
                seeded_scenario(BENCH_SEED, cond, 4, 1, 1000 + i as u32)
            );
            assert_ne!(c.sc, first[i].sc, "clip {i} is the clip of index 0");
        }
        // the decoded clip carries its index, its cell's condition and speed
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let kind = DecoderKind::Neural {
            model_dir: root.join("models/cw-v1-s-v6"),
        };
        let cfg = ContextConfig {
            cty_path: None,
            lm_path: root.join("models/lm-v1.json"),
            scp_path: None,
            active_path: None,
            lm_weight: 0.1,
            call_bonus: 4.0,
            profile: ContextProfile::General,
            length_bonus: 0.0,
            beam: cw_engine::DEFAULT_BEAM,
            n_best: cw_engine::DEFAULT_N_BEST,
            lm_mode: false,
            memory: false,
            rolling: false,
            words_path: None,
            abbrev_path: None,
            word_bonus: 0.0,
            word_letter_bonus: 0.0,
            second: None,
        };
        let one = clips_for(
            Family::InBook,
            BENCH_SEED,
            &[cond],
            &[4],
            &[1],
            1002..1003,
            &known,
        )
        .unwrap();
        let r = decode_clip(
            &one[0],
            false,
            &kind,
            Some(&cfg),
            clip_parts(&kind, Some(&cfg)).unwrap(),
            false,
        )
        .unwrap();
        assert_eq!(r.clip, 1002);
        assert_eq!(r.cond, "awgn");
        assert_eq!(r.wpm, BENCH_WPMS[1]);
        assert_eq!(r.snr_idx, 4);
    }

    #[test]
    fn the_rolling_option_adds_its_counts_and_leaves_a_short_clip_as_it_was() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let kind = DecoderKind::Neural {
            model_dir: root.join("models/cw-v1-s-v6"),
        };
        let cfg = |rolling| ContextConfig {
            cty_path: None,
            lm_path: root.join("models/lm-v1.json"),
            scp_path: None,
            active_path: None,
            lm_weight: 0.1,
            call_bonus: 4.0,
            profile: ContextProfile::General,
            length_bonus: 0.0,
            beam: cw_engine::DEFAULT_BEAM,
            n_best: cw_engine::DEFAULT_N_BEST,
            lm_mode: false,
            memory: false,
            rolling,
            words_path: None,
            abbrev_path: None,
            word_bonus: 0.0,
            word_letter_bonus: 0.0,
            second: None,
        };
        let one = clips_for(
            Family::InBook,
            BENCH_SEED,
            &[BenchCond::Awgn],
            &[4],
            &[1],
            1002..1003,
            &HashSet::new(),
        )
        .unwrap();
        let plain = decode_clip(
            &one[0],
            false,
            &kind,
            Some(&cfg(false)),
            clip_parts(&kind, Some(&cfg(false))).unwrap(),
            true,
        )
        .unwrap();
        let rolled = decode_clip(
            &one[0],
            false,
            &kind,
            Some(&cfg(true)),
            clip_parts(&kind, Some(&cfg(true))).unwrap(),
            true,
        )
        .unwrap();
        // without the option: no counts, no list in the timeline, nothing in the clip record
        assert!(plain.rolling.is_none());
        let t = plain.timeline.as_ref().unwrap();
        assert!(t.get("settled").is_none() && t.get("rolling_late").is_none());
        let rec = clips_json(std::slice::from_ref(&plain));
        assert!(rec[0].get("rolling_late").is_none() && rec[0].get("rolling_settled").is_none());
        // with it: a clip shorter than the segment has the same texts, nothing was late, and the
        // timeline lists the `Settled` events with the time they came out at
        let c = rolled.rolling.unwrap();
        assert_eq!(
            (rolled.raw.as_str(), rolled.revised.as_str()),
            (plain.raw.as_str(), plain.revised.as_str())
        );
        assert_eq!(c.late, 0);
        assert!(c.settled >= 1, "the end of the transmission settles it");
        let t = rolled.timeline.as_ref().unwrap();
        let list = t["settled"].as_array().unwrap();
        assert_eq!(list.len() as u64, c.settled);
        assert!(list
            .iter()
            .all(|x| x["t"].is_number() && x["late"] == 0 && x["emit_s"].is_number()));
        assert_eq!(t["rolling_late"], 0);
        let rec = clips_json(std::slice::from_ref(&rolled));
        assert_eq!(rec[0]["rolling_late"], 0);
        assert_eq!(rec[0]["rolling_settled"], c.settled);
        // the rest of the timeline record is the one without the option
        let (mut a, mut b) = (t.clone(), plain.timeline.clone().unwrap());
        for k in ["settled", "rolling_late"] {
            a.as_object_mut().unwrap().remove(k);
        }
        // the emit times of the events can differ by nothing: both runs settle after every block
        assert_eq!(a, b.take());
    }

    #[test]
    fn the_dump_holds_both_texts_names_the_cell_and_honours_the_filter() {
        let res = vec![
            ClipRes {
                snr_idx: 1,
                clip: 3,
                cond: "awgn".to_string(),
                wpm: BENCH_WPMS[0],
                raw_errors: 2,
                ctx_errors: 1,
                reference: "CQ DE W1AW".to_string(),
                raw: "CQ DE W1A".to_string(),
                revised: "CQ DE W1AW K".to_string(),
                ..ClipRes::default()
            },
            ClipRes {
                snr_idx: 4,
                clip: 0,
                cond: "awgn".to_string(),
                wpm: BENCH_WPMS[1],
                ..ClipRes::default()
            },
        ];
        let v = dump_json(&res, None);
        let a = v.as_array().expect("an array");
        assert_eq!(a.len(), 2);
        assert_eq!(a[0]["clip"], 3);
        assert_eq!(a[0]["errors"], 1);
        assert_eq!(a[0]["errors_raw"], 2);
        assert_eq!(a[0]["reference"], "CQ DE W1AW");
        assert_eq!(a[0]["decoded"], "CQ DE W1AW K");
        assert_eq!(a[0]["decoded_raw"], "CQ DE W1A");
        let cell = a[0]["cell"].as_str().expect("a string");
        assert!(cell.starts_with("awgn-snr"), "{cell}");
        assert_ne!(a[0]["cell"], a[1]["cell"]);
        let only = dump_json(&res, Some(cell));
        assert_eq!(only.as_array().map(Vec::len), Some(1));
        assert_eq!(
            dump_json(&res, Some("nope")).as_array().map(Vec::len),
            Some(0)
        );
        // the other suites' records have no keying keys
        assert!(a[0].get("fist").is_none() && a[0].get("word_gap").is_none());
    }

    #[test]
    fn the_open_suite_dump_names_the_keying_of_each_clip() {
        let res = vec![ClipRes {
            cond: "fist".to_string(),
            fist: Some(FistNote {
                kind: "bug".to_string(),
                char_gap: 3.5,
                word_gap: 9.25,
            }),
            ..ClipRes::default()
        }];
        let v = dump_json(&res, None);
        let a = v.as_array().expect("an array");
        assert_eq!(a[0]["fist"], "bug");
        let g = |k: &str| a[0][k].as_f64().expect("a number");
        assert!((g("char_gap") - 3.5).abs() < 1e-12 && (g("word_gap") - 9.25).abs() < 1e-12);
        // decoding a clip of the suite fills it from the scenario; other families leave it out
        let known = HashSet::new();
        for (family, cond, kind) in [
            (Family::RagchewOpen, BenchCond::Hand, None),
            (Family::RagchewOpen, BenchCond::Awgn, Some("machine")),
        ] {
            let clips =
                clips_for(family, OPEN_SEED_MACHINE, &[cond], &[8], &[0], 0..3, &known).unwrap();
            for c in &clips {
                assert!(c.note_fist);
                if let Some(k) = kind {
                    assert_eq!(format!("{:?}", c.sc.primary.fist.kind).to_lowercase(), k);
                }
            }
        }
        let other = clips_for(
            Family::Profile(Traffic::Ragchew),
            PROFILE_SEED,
            &[BenchCond::Awgn],
            &[8],
            &[0],
            0..2,
            &known,
        )
        .unwrap();
        assert!(other.iter().all(|c| !c.note_fist));
    }

    /// T74.6: a place leads to its value in the text sent, for the corpus and for the texts of a file.
    #[test]
    fn the_open_suite_dump_gives_the_places_and_what_the_notes_take() {
        let known = HashSet::new();
        let clips = |file: Option<&Path>| {
            let (f, cond) = (Family::RagchewOpen, [BenchCond::Awgn]);
            let mut c = clips_for(f, OPEN_SEED_MACHINE, &cond, &[8], &[0], 0..30, &known).unwrap();
            apply_open_texts(&mut c, f, file, &known).unwrap();
            c
        };
        let file = std::env::temp_dir().join(format!("cw-bench-places-{}.txt", std::process::id()));
        std::fs::write(&file, "{call} DE {mycall} = NAME {myname} = QTH {myqth}\n").unwrap();
        for file in [None, Some(file.as_path())] {
            let mut found = 0;
            for c in clips(file) {
                let sent = cw_core::token::decode(&encode_lossy(&c.sc.primary.text));
                let res = ClipRes {
                    reference: sent.clone(),
                    revised: "NAME TIM = QTH YORK".to_string(),
                    places: c.places,
                    ..ClipRes::default()
                };
                let v = dump_json(&[res], None);
                assert_eq!(v[0]["notes_read"]["name"], "TIM");
                assert_eq!(v[0]["notes_read"]["town"], "YORK");
                for p in v[0]["places"].as_array().unwrap() {
                    let at = |k: &str| p[k].as_u64().unwrap() as usize;
                    let end = at("start") + at("len");
                    assert_eq!(p["value"], sent[at("start")..end], "{sent}");
                    found += 1;
                }
            }
            assert!(found > 5, "{found}");
        }
        std::fs::remove_file(file).unwrap();
        let none = dump_json(&[ClipRes::default()], None);
        assert!(none[0].get("places").is_none() && none[0].get("notes_read").is_none());
    }

    #[test]
    fn lead_in_option_changes_only_the_lead_in_of_the_open_suite() {
        let known = HashSet::new();
        let make = |family: Family, seed: u64| {
            clips_for(
                family,
                seed,
                &[BenchCond::Hand],
                &[8],
                &[0, 1],
                0..3,
                &known,
            )
            .unwrap()
        };
        let base = make(Family::RagchewOpen, OPEN_SEED_MACHINE);
        // no option: nothing changes (the clips of the suite stay as they are)
        let mut same = make(Family::RagchewOpen, OPEN_SEED_MACHINE);
        apply_lead_in(&mut same, Family::RagchewOpen, None, false).unwrap();
        assert!(same.iter().zip(&base).all(|(a, b)| a.sc == b.sc));
        assert!(base.iter().all(|c| (c.sc.lead_in_s - 1.5).abs() < 1e-12));
        // an option: only the lead-in differs
        let mut long = make(Family::RagchewOpen, OPEN_SEED_MACHINE);
        apply_lead_in(&mut long, Family::RagchewOpen, Some(6.0), false).unwrap();
        for (a, b) in long.iter().zip(&base) {
            assert!((a.sc.lead_in_s - 6.0).abs() < 1e-12);
            let mut x = a.sc.clone();
            x.lead_in_s = b.sc.lead_in_s;
            assert_eq!(x, b.sc);
        }
        // refused: another suite, a negative or a too long lead-in
        let mut other = make(Family::Profile(Traffic::Ragchew), PROFILE_SEED);
        assert!(apply_lead_in(
            &mut other,
            Family::Profile(Traffic::Ragchew),
            Some(3.0),
            false
        )
        .is_err());
        for bad in [-0.1, f64::NAN, MAX_LEAD_IN_S + 1.0] {
            let mut c = make(Family::RagchewOpen, OPEN_SEED_MACHINE);
            assert!(apply_lead_in(&mut c, Family::RagchewOpen, Some(bad), false).is_err());
        }
        // zero is allowed
        let mut c = make(Family::RagchewOpen, OPEN_SEED_MACHINE);
        apply_lead_in(&mut c, Family::RagchewOpen, Some(0.0), false).unwrap();
        assert!(c.iter().all(|x| x.sc.lead_in_s == 0.0));
    }

    #[test]
    fn lead_in_rotate_adds_four_ms_phases_by_clip_index() {
        let known = HashSet::new();
        let make = |family: Family, seed: u64| {
            clips_for(
                family,
                seed,
                &[BenchCond::Hand],
                &[8],
                &[0, 1],
                0..9,
                &known,
            )
            .unwrap()
        };
        let base = make(Family::RagchewOpen, OPEN_SEED_MACHINE);
        assert!((base[0].sc.lead_in_s - OPEN_LEAD_IN_S).abs() < 1e-12);
        let want = [1.5, 1.504, 1.508, 1.512, 1.5, 1.504, 1.508, 1.512, 1.5];
        let mut rot = make(Family::RagchewOpen, OPEN_SEED_MACHINE);
        apply_lead_in(&mut rot, Family::RagchewOpen, None, true).unwrap();
        assert_eq!(rot.len(), base.len());
        for (a, b) in rot.iter().zip(&base) {
            assert!((a.sc.lead_in_s - want[a.clip as usize]).abs() < 1e-12);
            // nothing else of the scenario changes
            let mut x = a.sc.clone();
            x.lead_in_s = b.sc.lead_in_s;
            assert_eq!(x, b.sc);
            assert_eq!(a.clip, b.clip);
        }
        // with --lead-in-s the base moves, the phases stay
        let mut six = make(Family::RagchewOpen, OPEN_SEED_MACHINE);
        apply_lead_in(&mut six, Family::RagchewOpen, Some(6.0), true).unwrap();
        for c in &six {
            assert!((c.sc.lead_in_s - (6.0 + 0.004 * f64::from(c.clip % 4))).abs() < 1e-12);
        }
        // bit for bit the value a literal `--lead-in-s` gives (the plan compares the rotated suite
        // with the runs of 1.5, 1.504, 1.508 and 1.512: the clip length is `ceil(d * 8000)` and
        // the signal starts at the lead-in, so one ulp could move a sample), and phase 0 is the
        // base itself, with or without `--lead-in-s 1.5`
        let literal = [1.5f64, 1.504, 1.508, 1.512];
        for c in &rot {
            assert_eq!(
                c.sc.lead_in_s.to_bits(),
                literal[(c.clip % 4) as usize].to_bits()
            );
        }
        let mut rot15 = make(Family::RagchewOpen, OPEN_SEED_MACHINE);
        apply_lead_in(&mut rot15, Family::RagchewOpen, Some(1.5), true).unwrap();
        assert!(rot15
            .iter()
            .zip(&rot)
            .all(|(a, b)| a.sc.lead_in_s.to_bits() == b.sc.lead_in_s.to_bits()));
        assert!(six
            .iter()
            .filter(|c| c.clip % 4 == 0)
            .all(|c| c.sc.lead_in_s.to_bits() == 6.0f64.to_bits()));
        // --lead-in-s alone is unchanged: the same value for every clip
        let mut flat = make(Family::RagchewOpen, OPEN_SEED_MACHINE);
        apply_lead_in(&mut flat, Family::RagchewOpen, Some(1.504), false).unwrap();
        assert!(flat.iter().all(|c| (c.sc.lead_in_s - 1.504).abs() < 1e-12));
        // the index counts from --clip-start (clip 5 is phase 1)
        let mut shifted = clips_for(
            Family::RagchewOpen,
            OPEN_SEED_MACHINE,
            &[BenchCond::Hand],
            &[8],
            &[0],
            5..7,
            &known,
        )
        .unwrap();
        apply_lead_in(&mut shifted, Family::RagchewOpen, None, true).unwrap();
        assert!((shifted[0].sc.lead_in_s - 1.504).abs() < 1e-12);
        assert!((shifted[1].sc.lead_in_s - 1.508).abs() < 1e-12);
        // refused: another suite; the final value of a clip above the maximum (base + 0.012)
        let mut other = make(Family::Profile(Traffic::Ragchew), PROFILE_SEED);
        assert!(apply_lead_in(&mut other, Family::Profile(Traffic::Ragchew), None, true).is_err());
        let mut c = make(Family::RagchewOpen, OPEN_SEED_MACHINE);
        let high = MAX_LEAD_IN_S - 0.011;
        assert!(apply_lead_in(&mut c, Family::RagchewOpen, Some(high), true).is_err());
        let mut c = make(Family::RagchewOpen, OPEN_SEED_MACHINE);
        let ok = MAX_LEAD_IN_S - 0.012;
        assert!(apply_lead_in(&mut c, Family::RagchewOpen, Some(ok), true).is_ok());
        let mut c = make(Family::RagchewOpen, OPEN_SEED_MACHINE);
        assert!(apply_lead_in(&mut c, Family::RagchewOpen, Some(-0.001), true).is_err());
    }

    #[test]
    fn the_clip_records_hold_the_index_the_snr_and_the_counts() {
        let res = vec![
            ClipRes::default(),
            ClipRes {
                snr_idx: 1,
                clip: 1,
                raw_errors: 2,
                ctx_errors: 1,
                ref_len: 10,
                ..ClipRes::default()
            },
        ];
        let v = clips_json(&res);
        let a = v.as_array().expect("an array");
        assert_eq!(a.len(), 2);
        assert_eq!(a[1]["clip"], 1);
        let snr = a[1]["snr_db"].as_f64().expect("a number");
        assert!((snr - BENCH_SNRS[1]).abs() < 1e-12, "{snr}");
        assert_eq!(a[1]["raw_errors"], 2);
        assert_eq!(a[1]["ctx_errors"], 1);
        assert_eq!(a[1]["ref_len"], 10);
    }

    #[test]
    fn the_open_draft_suite_has_its_own_grid_and_names_the_keying_in_the_cell() {
        assert!(is_open_suite("ragchew-open-v1-draft") && is_open_suite("ragchew-open-v1"));
        assert!(
            is_open_rotated_suite("ragchew-open-v1")
                && !is_open_rotated_suite("ragchew-open-v1-draft")
        );
        assert!(!is_open_suite("ragchew-v1") && profile_suite("ragchew-open-v1-draft").is_none());
        let all_snr: Vec<usize> = (0..BENCH_SNRS.len()).collect();
        let all_wpm: Vec<usize> = (0..OPEN_WPMS.len()).collect();
        let known = HashSet::new();
        let clips = clips_for(
            Family::RagchewOpen,
            OPEN_SEED_MACHINE,
            &[BenchCond::Awgn, BenchCond::Hand],
            &all_snr,
            &all_wpm,
            0..2,
            &known,
        )
        .unwrap();
        assert_eq!(clips.len(), 2 * 9 * 4 * 2);
        let mut cells = HashSet::new();
        for c in &clips {
            assert!(c.cond_name == "machine" || c.cond_name == "fist");
            assert!(OPEN_WPMS.contains(&c.wpm));
            assert!((c.sc.primary.fist.wpm - c.wpm).abs() < 1e-9);
            assert_eq!(
                c.cond_name == "fist",
                c.sc.primary.fist.kind != cw_sim::keying::FistKind::Machine
            );
            cells.insert(format!(
                "{}-snr{}-wpm{}",
                c.cond_name, BENCH_SNRS[c.snr_idx], c.wpm
            ));
        }
        assert_eq!(cells.len(), 72);
        assert!(cells.contains("fist-snr-6-wpm22") && cells.contains("machine-snr20-wpm35"));
        // a speed index outside the grid is an error, not a panic
        assert!(clips_for(
            Family::RagchewOpen,
            OPEN_SEED_MACHINE,
            &[BenchCond::Awgn],
            &[0],
            &[4],
            0..1,
            &known
        )
        .is_err());
        // the other families keep their condition names
        assert_eq!(
            cond_name(Family::Profile(Traffic::Ragchew), BenchCond::Awgn),
            "awgn"
        );
        assert_eq!(cond_name(Family::InBook, BenchCond::Hand), "hand");
    }

    #[test]
    fn profile_suites_are_named_and_counted() {
        assert_eq!(profile_suite("dx-v1"), Some(Traffic::Dx));
        assert_eq!(profile_suite("contest-zone-v1"), Some(Traffic::ContestZone));
        assert_eq!(
            profile_suite("contest-serial-v1"),
            Some(Traffic::ContestSerial)
        );
        assert_eq!(profile_suite("ragchew-v1"), Some(Traffic::Ragchew));
        assert_eq!(profile_suite("synthetic-v1"), None);
        assert_eq!(count_word("CQ 3Y0J UP 3Y0J? 3Y0J", "3Y0J"), 2);
        assert_eq!(count_word("", "3Y0J"), 0);
        // field and false-DX counts add up per SNR
        let r = |f: usize, d: usize| ClipRes {
            snr_idx: 4,
            ref_len: 10,
            field_total: 2,
            raw_fields: f,
            ctx_fields: 2,
            ctx_dx_swaps: d,
            ..ClipRes::default()
        };
        let a = aggregate(&[r(1, 0), r(0, 2)]);
        assert_eq!(
            (a[0].field_total, a[0].raw_fields, a[0].ctx_fields),
            (4, 1, 4)
        );
        assert_eq!(a[0].ctx_dx_swaps, 2);
    }

    #[test]
    fn lm_mode_adds_the_callsigns_of_the_mode_corpus_for_the_profile() {
        let general = known_callsigns(&[], 20_000, 1, false);
        let ragchew = mode_known_callsigns(&ContextProfile::General, 20_000);
        assert!(!ragchew.is_empty());
        // another stream than the general corpus: its callsigns are new to the set
        assert!(ragchew.iter().any(|c| !general.contains(c)));
        assert!(mode_known_callsigns(&ContextProfile::General, 0).is_empty());
        // the same tokens and profile give the same set (the guard is reproducible)
        assert_eq!(
            ragchew,
            mode_known_callsigns(&ContextProfile::General, 20_000)
        );
        let contest = mode_known_callsigns(
            &ContextProfile::Contest {
                exchange: cw_lang::ExchangeFormat::RstZone,
            },
            20_000,
        );
        assert_ne!(contest, ragchew, "each mode has its own corpus");
    }

    #[test]
    fn suite_clips_are_the_clips_bench_renders_in_the_order_of_its_dump() {
        #[derive(clap::Parser)]
        struct Wrap {
            #[command(flatten)]
            b: BenchArgs,
        }
        use clap::Parser;
        let args = |argv: &[&str]| Wrap::parse_from(argv).b;
        let open = args(&["bench", "--suite", "ragchew-open-v1-draft", "--clips", "2"]);
        assert_eq!(open.clips_per_cell(), 2);
        assert!(!open.auto_tune());
        assert_eq!(args(&["bench", "--quick"]).clips_per_cell(), 2);
        let clips = suite_clips(&open, open.clips_per_cell()).unwrap();
        // 2 keyings x 9 SNRs x 4 speeds x 2 clips, machine half first
        assert_eq!(clips.len(), 2 * 9 * 4 * 2);
        assert_eq!(clips[0].cell, "machine-snr-12-wpm16");
        assert_eq!(clips[0].clip, 0);
        assert_eq!(clips[1].clip, 1);
        assert_eq!(
            clips[0].fist.as_ref().map(|f| f.0.as_str()),
            Some("machine")
        );
        assert!(clips[clips.len() - 1].cell.starts_with("fist-"));
        // the same arguments give the same scenarios
        let again = suite_clips(&open, 2).unwrap();
        assert!(clips
            .iter()
            .zip(&again)
            .all(|(a, b)| a.scenario == b.scenario));
        // a profile suite has no keying note; other suites are refused
        let zone = args(&["bench", "--suite", "contest-zone-v1"]);
        let z = suite_clips(&zone, 1).unwrap();
        assert!(z.iter().all(|c| c.fist.is_none()) && z.len() == 9 * 5);
        assert!(suite_clips(&args(&["bench", "--suite", "synthetic-v1"]), 1).is_err());
        // `fist-v1`: every cell, the clips counted from `--clip-start`
        let fist = args(&["bench", "--suite", "fist-v1", "--clip-start", "3"]);
        let f = suite_clips(&fist, 2).unwrap();
        assert_eq!(f.len(), fist_cells().len() * 2);
        assert_eq!((f[0].clip, f[1].clip), (3, 4));
        assert!(f[0].fist.is_some() && f[0].cell == fist_cells()[0].name);
    }

    #[test]
    fn open_v1_clips_of_suite_clips_and_bench_are_open_scenario_v1() {
        #[derive(clap::Parser)]
        struct Wrap {
            #[command(flatten)]
            b: BenchArgs,
        }
        use clap::Parser;
        let v1 = Wrap::parse_from([
            "bench",
            "--suite",
            "ragchew-open-v1",
            "--clip-start",
            "5",
            "--clips",
            "2",
        ])
        .b;
        assert!(is_open_suite(&v1.suite) && is_open_rotated_suite(&v1.suite));
        assert_eq!(open_family(&v1.suite), Family::RagchewOpenV1);
        assert_eq!(open_family("ragchew-open-v1-draft"), Family::RagchewOpen);
        let clips = suite_clips(&v1, 2).unwrap();
        assert_eq!(clips.len(), 2 * 9 * 4 * 2);
        let known = run_known_set(
            &[],
            v1.lm_corpus_tokens,
            v1.lm_corpus_seed,
            v1.lm_scp,
            known_mode_calls(&v1),
            &ContextProfile::General,
        );
        // the clips `bench` renders: the same function with the same family
        let bench = clips_for(
            open_family(&v1.suite),
            OPEN_SEED_MACHINE,
            &[BenchCond::Awgn, BenchCond::Hand],
            &(0..BENCH_SNRS.len()).collect::<Vec<_>>(),
            &[0, 1, 2, 3],
            5..7,
            &known,
        )
        .unwrap();
        assert_eq!(bench.len(), clips.len());
        let mut phases = std::collections::BTreeSet::new();
        for (c, b) in clips.iter().zip(&bench) {
            let hand = c.cell.starts_with("fist-");
            let si = b.snr_idx;
            let wi = OPEN_WPMS.iter().position(|w| *w == c.wpm).unwrap();
            let want = open_scenario_v1(hand, si, wi, c.clip, &|x| known.contains(x))
                .unwrap()
                .0;
            assert_eq!(c.scenario, want, "{}", c.cell);
            assert_eq!(b.sc, want, "{}", c.cell);
            assert!((c.scenario.lead_in_s - open_lead_in_s(1.5, c.clip)).abs() < 1e-12);
            phases.insert(c.clip % 4);
        }
        assert_eq!(phases.len(), 2, "clips 5 and 6 are phases 1 and 2");
        // the draft keeps the constant 1.5 s
        let d = Wrap::parse_from(["bench", "--suite", "ragchew-open-v1-draft", "--clips", "2"]).b;
        assert!(suite_clips(&d, 2)
            .unwrap()
            .iter()
            .all(|c| (c.scenario.lead_in_s - 1.5).abs() < 1e-12));
    }

    #[test]
    fn suite_clips_of_the_long_suite_follow_its_grid() {
        #[derive(clap::Parser)]
        struct Wrap {
            #[command(flatten)]
            b: BenchArgs,
        }
        use clap::Parser;
        let long = Wrap::parse_from([
            "bench",
            "--suite",
            "ragchew-long-v1-draft",
            "--clip-start",
            "2",
        ])
        .b;
        assert!(is_long_suite("ragchew-long-v1-draft") && !is_long_suite("ragchew-open-v1-draft"));
        assert!(profile_suite("ragchew-long-v1-draft").is_none());
        let clips = suite_clips(&long, 1).unwrap();
        // machine half first, then the hand fist: 4 SNRs x 4 speeds each
        assert_eq!(clips.len(), 2 * 4 * 4);
        assert_eq!(clips[0].cell, "machine-snr-9-wpm16");
        assert_eq!(clips[0].clip, 2);
        assert_eq!(clips[15].cell, "machine-snr10-wpm35");
        assert_eq!(clips[16].cell, "fist-snr-9-wpm16");
        let snrs: std::collections::BTreeSet<i64> = clips.iter().map(|c| c.snr_db as i64).collect();
        assert_eq!(snrs.into_iter().collect::<Vec<_>>(), [-9, -3, 3, 10]);
        assert_eq!(
            clips[0].fist.as_ref().map(|f| f.0.as_str()),
            Some("machine")
        );
        let (kind, _, word_gap) = clips[16].fist.clone().unwrap();
        assert!(kind == "bug" || kind == "straight");
        assert!(word_gap > 0.0);
        // the clips are long: 120 s of keying at least
        assert!(clips.iter().all(|c| c.scenario.primary.text.len() > 150));
        // `bench` renders the same scenarios as `suite_clips` lists (the same function)
        let known = run_known_set(
            &[],
            long.lm_corpus_tokens,
            long.lm_corpus_seed,
            long.lm_scp,
            known_mode_calls(&long),
            &ContextProfile::General,
        );
        let again = clips_for(
            Family::RagchewLong,
            LONG_SEED_MACHINE,
            &[BenchCond::Awgn, BenchCond::Hand],
            &LONG_SNR_IDX,
            &[0, 1, 2, 3],
            2..3,
            &known,
        )
        .unwrap();
        assert!(clips.iter().zip(&again).all(|(a, b)| a.scenario == b.sc));
        // a speed index outside the grid is an error
        assert!(clips_for(
            Family::RagchewLong,
            LONG_SEED_MACHINE,
            &[BenchCond::Awgn],
            &[1],
            &[4],
            0..1,
            &known
        )
        .is_err());
        assert_eq!(cond_name(Family::RagchewLong, BenchCond::Hand), "fist");
        assert_eq!(cond_name(Family::RagchewLong, BenchCond::Awgn), "machine");
    }

    #[test]
    fn known_mode_calls_gives_the_same_reference_clips_with_and_without_lm_mode() {
        #[derive(clap::Parser)]
        struct Wrap {
            #[command(flatten)]
            b: BenchArgs,
        }
        let parse = |extra: &[&str]| {
            use clap::Parser;
            let mut argv = vec!["bench", "--context"];
            argv.extend_from_slice(extra);
            Wrap::parse_from(argv).b
        };
        let flag_only = parse(&["--known-mode-calls"]);
        let with_lm_mode = parse(&["--lm-mode"]);
        let plain = parse(&[]);
        assert!(known_mode_calls(&flag_only) && known_mode_calls(&with_lm_mode));
        assert!(!known_mode_calls(&plain), "off by default");
        let profile = ContextProfile::General;
        // `--lm-mode` implies `--known-mode-calls`: the same known set, hence the same reference
        // texts of a profile suite (the language model is not a part of this)
        let known_a = run_known_set(
            &[],
            20_000,
            1,
            false,
            known_mode_calls(&flag_only),
            &profile,
        );
        let known_b = run_known_set(
            &[],
            20_000,
            1,
            false,
            known_mode_calls(&with_lm_mode),
            &profile,
        );
        assert_eq!(known_a, known_b);
        let texts = |known: &HashSet<String>| -> Vec<String> {
            clips_for(
                Family::Profile(Traffic::Ragchew),
                PROFILE_SEED,
                &[BenchCond::Awgn],
                &[4],
                &[1],
                0..6,
                known,
            )
            .unwrap()
            .iter()
            .map(|c| c.sc.primary.text.clone())
            .collect()
        };
        assert_eq!(texts(&known_a), texts(&known_b));
        // without the flag the known set is the one of before
        let known_plain = run_known_set(&[], 20_000, 1, false, known_mode_calls(&plain), &profile);
        assert_eq!(known_plain, known_callsigns(&[], 20_000, 1, false));
    }

    #[test]
    fn no_reference_clip_with_a_station_is_the_start_of_a_mode_corpus() {
        // Short texts without a station (a report such as `5NN 29 29`) coincide by chance, so the
        // check is on the clips that name a station: their text is not a start of the corpus
        let none = |_: &str| false;
        for (traffic, mode) in [
            (Traffic::ContestZone, LmMode::Contest),
            (Traffic::Ragchew, LmMode::Ragchew),
            (Traffic::Dx, LmMode::Dx),
        ] {
            // the first five clips of the mode corpus, as `traffic_corpus` generates them
            let (kind, seed) = crate::corpus::mode_traffic(mode);
            let mut rng = cw_core::rng::Rng::from_seed(seed);
            let starts: Vec<String> = crate::corpus::TRAFFIC_CORPUS_WPMS
                .iter()
                .map(|&w| cw_sim::profile_text::gen_traffic(kind, w, 6.0, 10.0, &mut rng).text)
                .collect();
            let mut checked = 0usize;
            for range in [0u32..50, 1000..1020] {
                for si in 0..BENCH_SNRS.len() {
                    for wi in 0..BENCH_WPMS.len() {
                        for clip in range.clone() {
                            let (_, t) =
                                profile_scenario(PROFILE_SEED, traffic, si, wi, clip, &none)
                                    .expect("a profile clip");
                            if t.callsigns.is_empty() {
                                continue;
                            }
                            checked += 1;
                            assert!(
                                !starts.contains(&t.text),
                                "{traffic:?} clip {clip} ({si}, {wi}) text {:?} starts the {mode:?} corpus",
                                t.text
                            );
                        }
                    }
                }
            }
            assert!(
                checked > 1000,
                "{checked} clips with a station checked for {traffic:?}"
            );
        }
    }

    #[test]
    fn known_set_holds_book_and_corpus_callsigns() {
        let k = known_callsigns(&["SP9ZZZ".to_string()], 20_000, 1, false);
        assert!(k.contains("SP9ZZZ"));
        assert!(k.len() > 10);
        assert!(k
            .iter()
            .all(|w| w.len() >= 3 && w != "5NN" && !w.ends_with('?')));
        assert_eq!(
            k,
            known_callsigns(&["SP9ZZZ".to_string()], 20_000, 1, false)
        );
        assert_eq!(known_callsigns(&[], 0, 1, false).len(), 0);
    }

    #[test]
    fn known_set_has_three_char_and_question_mark_callsigns() {
        let toks = cw_core::token::encode_lossy("K1A EA8JMH? 5NN CQ 73 SP9ABC");
        let k = callsign_like_words(&toks);
        assert!(k.contains("K1A") && k.contains("EA8JMH") && k.contains("SP9ABC"));
        assert!(!k.contains("5NN") && !k.contains("CQ") && !k.contains("73"));
    }

    #[test]
    fn corpus_with_the_book_is_a_different_stream() {
        let scp: Vec<String> = ["AA1AA", "BB2BB", "CC3CC"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let a = known_callsigns(&scp, 30_000, 1, false);
        let b = known_callsigns(&scp, 30_000, 1, true);
        assert_ne!(a, b);
    }

    #[test]
    fn oov_clips_avoid_the_known_set_and_in_book_clips_are_in_the_book() {
        let known = known_callsigns(&[], 50_000, 1, false);
        let oov = clips_for(
            Family::Oov,
            VAL_SEED,
            &[BenchCond::Awgn],
            &[4],
            &[1],
            0..3,
            &known,
        )
        .unwrap();
        assert_eq!(oov.len(), 3);
        for c in &oov {
            assert!(c.sc.callsigns.iter().all(|x| !known.contains(x)));
        }
        let inb = clips_for(
            Family::InBook,
            VAL_SEED,
            &[BenchCond::Awgn],
            &[4],
            &[1],
            0..3,
            &known,
        )
        .unwrap();
        let dir = cw_testkit::temp_dir().join(format!("cw-bench-ctx-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = write_book(&dir, "b.txt", &["AA1AA".to_string()], &inb).unwrap();
        let lines: Vec<String> = parse_scp(&std::fs::read_to_string(&p).unwrap());
        assert!(lines.contains(&"AA1AA".to_string()));
        for c in &inb {
            assert!(c.sc.callsigns.iter().all(|x| lines.contains(x)));
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
