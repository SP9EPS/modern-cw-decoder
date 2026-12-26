//! `cw-cli rtty`: RTTY decoding and the draft RTTY benchmark (M36, T36.7, SPEC §17.11).

use anyhow::{bail, Context, Result};
use clap::{Args, Subcommand, ValueEnum};
use cw_cli::cmd_decode::{revised_tokens, RevOut};
use cw_core::score::{callsign_hits, CerAccum};
use cw_core::token;
use cw_dsp::resample::Resampler;
use cw_engine::wav::read_wav;
use cw_engine::{
    rtty_context, ContextProfile, DecoderKind, Engine, EngineConfig, EngineEvent, EngineParts, Mode,
};
use cw_lang::{
    CallBook, CallScorer, CombinedScorer, ExchangeFormat, ExchangeScorer, NgramModel, NgramScorer,
};
use cw_rtty::search::{decode_with_context, SearchConfig, CONTEST_FLIP_ANYWHERE, GUARD_MEAN_CONF};
use cw_rtty::{decode_clip, decode_clip_opts, tokens_of, Decision, RttyChar, RttyConfig};
use cw_sim::rtty::render;
use cw_sim::rtty_sets::{
    rtty_book, rtty_cells, rtty_clip_seeded, RttyCell, RttyClip, RttyExchangeKind, RttySet,
    RTTY_CLIPS_PER_CELL, RTTY_SET_SEED, RTTY_SNRS, RTTY_VAL_SEED,
};
use serde::Serialize;
use std::path::PathBuf;
use std::sync::Arc;

/// Arguments of `rtty`.
#[derive(Args)]
pub struct RttyArgs {
    #[command(subcommand)]
    cmd: RttyCmd,
}

#[derive(Subcommand)]
enum RttyCmd {
    /// Decode a WAV file (one channel at a fixed frequency).
    Decode(DecodeArgs),
    /// Measure the classic RTTY decoder on a draft set.
    Bench(BenchArgs),
    /// Write clips of a draft set as WAV + manifest, for outside decoders (T36.15, T36.18).
    Export(crate::cmd_rtty_cmp::ExportArgs),
    /// Score texts of outside decoders (and ours) on exported clips (T36.15, T36.18).
    Score(crate::cmd_rtty_cmp::ScoreArgs),
    /// Score hand-copied texts of a pack (`export --concat`), one text per cell (T36.15).
    ScorePack(crate::cmd_rtty_cmp::ScorePackArgs),
}

/// How the tones are combined.
#[derive(Clone, Copy, ValueEnum)]
enum DecisionArg {
    /// Automatic threshold control.
    Atc,
    /// Plain comparison of the two tones (the rule of the programs until 2026-12-24).
    Plain,
    /// Data bits by the level of each tone, which follows the fading (default, the rule of the programs; T69.6).
    Level,
}

/// Name of a rule in the output of `bench`.
fn decision_name(d: Decision) -> &'static str {
    match d {
        Decision::Atc => "atc",
        Decision::Plain => "plain",
        Decision::Level => "level",
    }
}

impl DecisionArg {
    fn get(self) -> Decision {
        match self {
            DecisionArg::Atc => Decision::Atc,
            DecisionArg::Plain => Decision::Plain,
            DecisionArg::Level => Decision::Level,
        }
    }
}

#[derive(Args)]
struct RttyParams {
    /// Centre of the tone pair, Hz.
    #[arg(long, default_value_t = cw_rtty::config::RTTY_CENTER_HZ)]
    center: f64,
    /// Shift, Hz.
    #[arg(long, default_value_t = cw_rtty::config::RTTY_SHIFT_HZ)]
    shift: f64,
    /// Baud rate.
    #[arg(long, default_value_t = cw_rtty::config::RTTY_BAUD)]
    baud: f64,
    /// Mark is the upper tone.
    #[arg(long)]
    reverse: bool,
    /// Do not return to letters after a space.
    #[arg(long)]
    no_usos: bool,
    /// Tone rule.
    #[arg(long, value_enum, default_value_t = DecisionArg::Level)]
    decision: DecisionArg,
}

impl RttyParams {
    fn config(&self) -> RttyConfig {
        RttyConfig {
            center_hz: self.center,
            shift_hz: self.shift,
            baud: self.baud,
            reverse: self.reverse,
            usos: !self.no_usos,
        }
    }
}

#[derive(Args)]
struct DecodeArgs {
    /// Input WAV file (any sample rate; resampled to 8 kHz).
    file: PathBuf,
    #[command(flatten)]
    p: RttyParams,
    /// JSON output (characters with times and confidences).
    #[arg(long)]
    json: bool,
}

#[derive(Args)]
struct BenchArgs {
    /// Set: rtty-awgn-v1, rtty-contest-v1 or rtty-oov-v1.
    #[arg(long)]
    set: String,
    /// Clips per cell (at most 30).
    #[arg(long, default_value_t = RTTY_CLIPS_PER_CELL)]
    clips: u32,
    /// Tone rule.
    #[arg(long, value_enum, default_value_t = DecisionArg::Level)]
    decision: DecisionArg,
    /// Validation clips (other seeds) instead of the set, for tuning.
    #[arg(long)]
    val: bool,
    /// Write the JSON result here.
    #[arg(long)]
    out: Option<PathBuf>,
    /// Worker threads (default: all cores).
    #[arg(long)]
    threads: Option<usize>,
    /// Also decode with context (T36.9): n-grams + the set's callsign book + the clip's exchange.
    #[arg(long)]
    ctx: bool,
    /// With `--ctx`: the columns with context come from the program's engine (T69.2), which gets the audio of the clip and revises
    /// the text after its end; a live text that differs from the decoder's is an error. The search and squelch options are the engine's own.
    #[arg(long, requires = "ctx")]
    engine: bool,
    #[command(flatten)]
    cx: CtxArgs,
    #[command(flatten)]
    sq: SqArgs,
}

/// Squelch options shared by `bench` and `score-pack`.
#[derive(Args)]
pub(crate) struct SqArgs {
    /// No squelch (every framed character is output).
    #[arg(long)]
    no_squelch: bool,
    /// Squelch opens above this tone-to-reference ratio, dB.
    #[arg(long, default_value_t = 4.0)]
    sq_open_db: f64,
    /// Squelch closes below this ratio, dB.
    #[arg(long, default_value_t = 2.0)]
    sq_close_db: f64,
    /// Squelch averaging time constant, seconds.
    #[arg(long, default_value_t = 0.15)]
    sq_tau_s: f64,
    /// Squelch hold before a character is released, seconds.
    #[arg(long, default_value_t = 0.5)]
    sq_hold_s: f64,
    /// No fade flywheel (T36.19).
    #[arg(long)]
    no_fade_flywheel: bool,
    /// Fade flywheel: forced frames in a row.
    #[arg(long, default_value_t = 3)]
    fw_max_forced: u32,
    /// Fade flywheel: largest start-bit LLR of a forced frame.
    #[arg(long, default_value_t = 1.0, allow_hyphen_values = true)]
    fw_start_max: f32,
    /// Fade flywheel: smallest stop-bit LLR of a timed frame.
    #[arg(long, default_value_t = -2.0, allow_hyphen_values = true)]
    fw_weak_stop: f32,
}

impl SqArgs {
    pub(crate) fn flywheel(&self) -> Option<cw_rtty::sync::FadeFlywheel> {
        (!self.no_fade_flywheel).then_some(cw_rtty::sync::FadeFlywheel {
            max_forced: self.fw_max_forced,
            start_max: self.fw_start_max,
            weak_stop: self.fw_weak_stop,
        })
    }

    pub(crate) fn config(&self) -> Option<cw_rtty::squelch::SquelchConfig> {
        (!self.no_squelch).then_some(cw_rtty::squelch::SquelchConfig {
            tau_s: self.sq_tau_s,
            open_db: self.sq_open_db,
            close_db: self.sq_close_db,
            hold_s: self.sq_hold_s,
        })
    }
}

/// Context options shared by `bench` and `score`.
#[derive(Args)]
pub(crate) struct CtxArgs {
    /// N-gram model for `--ctx`.
    #[arg(long, default_value = "models/lm-v1.json")]
    lm: PathBuf,
    /// Weight of the n-gram model.
    #[arg(long, default_value_t = 0.1)]
    lm_weight: f32,
    /// Bonus for a callsign from the book.
    #[arg(long, default_value_t = 2.0)]
    call_bonus: f32,
    /// Penalty for reading a character in the opposite shift (negative).
    #[arg(long, default_value_t = -1.0, allow_hyphen_values = true)]
    flip_penalty: f32,
    /// Beam width.
    #[arg(long, default_value_t = 16)]
    beam: usize,
    /// Context profile: `contest` (exchange scorer, flips also without a gap) or `general`
    /// (no exchange scorer, flips only after a gap).
    #[arg(long, default_value = "contest")]
    profile: String,
    /// Penalty of a flip without a gap in the contest profile (negative).
    #[arg(long, default_value_t = CONTEST_FLIP_ANYWHERE, allow_hyphen_values = true)]
    flip_anywhere_penalty: f32,
    /// Keep the hard text for a clip whose mean frame confidence is below this (0 = off).
    #[arg(long, default_value_t = GUARD_MEAN_CONF)]
    min_mean_conf: f32,
}

/// The context scorers of the bench, one per exchange kind.
pub(crate) struct Ctx {
    zone: Arc<CombinedScorer>,
    serial: Arc<CombinedScorer>,
    either: Arc<CombinedScorer>,
    cfg: SearchConfig,
    contest: bool,
}

impl Ctx {
    /// Context decoding of one clip (one transmission) with the scorer of its exchange kind.
    pub(crate) fn tokens(&self, chars: &[RttyChar], kind: Option<RttyExchangeKind>) -> Vec<u8> {
        decode_with_context(chars, self.scorer(kind).as_ref(), &self.cfg, f64::INFINITY)
    }

    fn scorer(&self, kind: Option<RttyExchangeKind>) -> &Arc<CombinedScorer> {
        match kind {
            Some(RttyExchangeKind::Serial) => &self.serial,
            _ => &self.zone,
        }
    }

    /// The clip read by the engine of the programs: the live text and the text with its revisions (T69.2).
    fn by_engine(
        &self,
        audio: &[f32],
        rtty: &RttyConfig,
        kind: Option<RttyExchangeKind>,
        decision: Decision,
    ) -> Result<(String, String)> {
        let exchange = match kind {
            Some(RttyExchangeKind::Serial) => ExchangeFormat::RstSerial,
            _ => ExchangeFormat::RstZone,
        };
        let profile = if self.contest {
            ContextProfile::Contest { exchange }
        } else {
            ContextProfile::General
        };
        let config = EngineConfig {
            sample_rate: 8000,
            mode: Mode::Fixed {
                freq_hz: rtty.center_hz,
            },
            decoder: DecoderKind::Classic,
            afc: false,
            emit_spectrum: false,
            capture_features: false,
            context: Some(rtty_context(PathBuf::new(), None, profile)),
            rtty: Some(rtty.clone()),
        };
        let scorer: Arc<dyn cw_lang::Scorer> = self.scorer(kind).clone();
        let parts = EngineParts {
            scorer: Some(scorer),
            ..EngineParts::default()
        };
        let mut e = Engine::with_parts(config, parts)?;
        e.set_rtty_decision(decision)?;
        let mut events = Vec::new();
        for block in audio.chunks(512) {
            e.push_audio(block, &mut events);
        }
        e.finish(&mut events);
        let (mut chars, mut revs) = (Vec::new(), Vec::new());
        for ev in events {
            match ev {
                EngineEvent::Char { ch, .. } => chars.push(ch),
                EngineEvent::Revision {
                    t_start,
                    t_end,
                    raw,
                    ctx,
                    alternatives,
                    ctx_tokens,
                    ..
                } => revs.push(RevOut {
                    t_start,
                    t_end,
                    raw,
                    ctx,
                    alternatives,
                    ctx_tokens,
                }),
                _ => {}
            }
        }
        let live: Vec<u8> = chars.iter().map(|c| c.token).collect();
        let revs: Vec<&RevOut> = revs.iter().collect();
        Ok((
            token::decode(&live),
            token::decode(&revised_tokens(&chars, &revs)),
        ))
    }

    /// Context decoding of a stream: transmissions split at gaps longer than `gap_s`; the exchange
    /// may be a zone or a serial number.
    pub(crate) fn tokens_split(&self, chars: &[RttyChar], gap_s: f64) -> Vec<u8> {
        decode_with_context(chars, self.either.as_ref(), &self.cfg, gap_s)
    }
}

impl Ctx {
    pub(crate) fn new(a: &CtxArgs, book: &[String]) -> Result<Self> {
        cw_cli::engine_args::check_context_weights(a.lm_weight, a.call_bonus)?;
        let contest = match a.profile.as_str() {
            "contest" => true,
            "general" => false,
            p => bail!("unknown profile {p} (contest, general)"),
        };
        let lm = NgramModel::load(&a.lm).with_context(|| format!("reading {}", a.lm.display()))?;
        let cb = CallBook::from_calls(book.iter().cloned());
        let build = |f: ExchangeFormat| {
            let mut parts: Vec<Box<dyn cw_lang::Scorer>> = vec![
                Box::new(NgramScorer {
                    lm: lm.clone(),
                    weight: a.lm_weight,
                }),
                Box::new(CallScorer {
                    book: cb.clone(),
                    bonus: a.call_bonus,
                }),
            ];
            if contest {
                parts.push(Box::new(ExchangeScorer::new(f)));
            }
            Arc::new(CombinedScorer(parts))
        };
        Ok(Ctx {
            zone: build(ExchangeFormat::RstZone),
            serial: build(ExchangeFormat::RstSerial),
            either: build(ExchangeFormat::OneOf(vec![
                ExchangeFormat::RstZone,
                ExchangeFormat::RstSerial,
            ])),
            contest,
            cfg: SearchConfig {
                beam: a.beam,
                flip_penalty: a.flip_penalty,
                flip_anywhere_penalty: contest.then_some(a.flip_anywhere_penalty),
                min_mean_conf: a.min_mean_conf,
                ..SearchConfig::default()
            },
        })
    }
}

/// Runs `rtty`.
pub fn run(args: &RttyArgs) -> Result<()> {
    match &args.cmd {
        RttyCmd::Decode(a) => run_decode(a),
        RttyCmd::Bench(a) => run_bench(a),
        RttyCmd::Export(a) => crate::cmd_rtty_cmp::run_export(a),
        RttyCmd::Score(a) => crate::cmd_rtty_cmp::run_score(a),
        RttyCmd::ScorePack(a) => crate::cmd_rtty_cmp::run_score_pack(a),
    }
}

fn run_decode(a: &DecodeArgs) -> Result<()> {
    let (x, sr) = read_wav(&a.file).with_context(|| format!("reading {}", a.file.display()))?;
    let audio = if sr == 8000 {
        x
    } else {
        let mut r = Resampler::new(sr).map_err(|e| anyhow::anyhow!("{e}"))?;
        let mut out = Vec::new();
        r.process(&x, &mut out);
        out
    };
    let (chars, st) = decode_clip(&audio, &a.p.config(), a.p.decision.get())
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    let text = token::decode(&tokens_of(&chars));
    if a.json {
        let cs: Vec<serde_json::Value> = chars
            .iter()
            .filter_map(|c| {
                c.token.map(|t| {
                    serde_json::json!({
                        "t": c.time_s,
                        "token": t,
                        "text": token::token_str(t).unwrap_or(""),
                        "conf": c.confidence,
                    })
                })
            })
            .collect();
        let v = serde_json::json!({
            "text": text,
            "frames": st.frames,
            "framing_errors": st.framing_errors,
            "dropped": st.dropped,
            "chars": cs,
        });
        println!("{}", serde_json::to_string_pretty(&v)?);
    } else {
        println!("{text}");
    }
    Ok(())
}

/// Counts of one cell.
#[derive(Clone, Debug, Default, Serialize)]
struct CellCounts {
    clips: u32,
    cer_errors: u64,
    cer_ref: u64,
    bits: u64,
    bit_errors: u64,
    label_chars: u64,
    missed_chars: u64,
    framing_errors: u64,
    calls_found: u64,
    calls_total: u64,
    exchanges_ok: u64,
    exchanges_total: u64,
    ctx_cer_errors: u64,
    ctx_calls_found: u64,
    ctx_exchanges_ok: u64,
    search_ns: u64,
    audio_ms: u64,
}

impl CellCounts {
    fn add(&mut self, o: &CellCounts) {
        self.clips += o.clips;
        self.cer_errors += o.cer_errors;
        self.cer_ref += o.cer_ref;
        self.bits += o.bits;
        self.bit_errors += o.bit_errors;
        self.label_chars += o.label_chars;
        self.missed_chars += o.missed_chars;
        self.framing_errors += o.framing_errors;
        self.calls_found += o.calls_found;
        self.calls_total += o.calls_total;
        self.exchanges_ok += o.exchanges_ok;
        self.exchanges_total += o.exchanges_total;
        self.ctx_cer_errors += o.ctx_cer_errors;
        self.ctx_calls_found += o.ctx_calls_found;
        self.ctx_exchanges_ok += o.ctx_exchanges_ok;
        self.search_ns += o.search_ns;
        self.audio_ms += o.audio_ms;
    }
}

/// Reported row of one cell.
#[derive(Clone, Debug, Serialize)]
struct CellRow {
    cell: String,
    cond: String,
    snr_db: f64,
    cer: f64,
    ber: f64,
    ber_bound: f64,
    cer_bound: f64,
    missed: f64,
    call_success: Option<f64>,
    exchange_ok: Option<f64>,
    ctx_cer: Option<f64>,
    ctx_call_success: Option<f64>,
    ctx_exchange_ok: Option<f64>,
    counts: CellCounts,
}

/// The bound of SPEC §17.6: `Pb = ½ exp(−Eb/2N0)`, `Eb/N0 = SNR · 2500 / baud`.
fn ber_bound(snr_db: f64, baud: f64) -> f64 {
    let ebn0 = 10f64.powf(snr_db / 10.0) * 2500.0 / baud;
    0.5 * (-ebn0 / 2.0).exp()
}

/// Whole exchange present: the report and the field as consecutive words.
pub(crate) fn exchange_ok(hyp: &str, report: &str, field: &str) -> bool {
    let w: Vec<&str> = hyp.split(' ').collect();
    w.windows(2).any(|p| p[0] == report && p[1] == field)
}

/// Scores one clip.
fn score_clip(
    c: &RttyClip,
    decision: Decision,
    ctx: Option<&Ctx>,
    engine: bool,
    sq: Option<cw_rtty::squelch::SquelchConfig>,
    fw: Option<cw_rtty::sync::FadeFlywheel>,
) -> Result<CellCounts> {
    let (audio, l) = render(&c.scenario).map_err(|e| anyhow::anyhow!("{e}"))?;
    let cfg = RttyConfig {
        usos: c.scenario.tx.usos,
        ..RttyConfig::default()
    };
    let (chars, st) =
        decode_clip_opts(&audio, &cfg, decision, sq, fw).map_err(|e| anyhow::anyhow!("{e}"))?;
    let reference = token::decode(&l.tokens);
    let hyp = token::decode(&tokens_of(&chars));
    let mut acc = CerAccum::default();
    acc.add(&reference, &hyp);
    let tb = 1.0 / cfg.baud;
    let mut k = CellCounts {
        clips: 1,
        cer_errors: acc.errors,
        cer_ref: acc.ref_len,
        framing_errors: st.framing_errors,
        ..CellCounts::default()
    };
    for lc in &l.chars {
        k.label_chars += 1;
        let hit: Option<&RttyChar> = chars
            .iter()
            .filter(|f| (f.time_s - lc.t_start).abs() < 0.5 * tb)
            .min_by(|a, b| {
                (a.time_s - lc.t_start)
                    .abs()
                    .total_cmp(&(b.time_s - lc.t_start).abs())
            });
        match hit {
            Some(f) => {
                k.bits += 5;
                k.bit_errors += u64::from((f.code ^ lc.code).count_ones());
            }
            None => k.missed_chars += 1,
        }
    }
    let (found, total) = callsign_hits(&c.callsigns, &hyp);
    k.calls_found = found as u64;
    k.calls_total = total as u64;
    if let Some(ex) = &c.exchange {
        k.exchanges_total = 1;
        k.exchanges_ok = u64::from(exchange_ok(&hyp, &ex.report, &ex.field));
    }
    k.audio_ms = (l.duration_s * 1000.0) as u64;
    if let Some(cx) = ctx {
        let t0 = std::time::Instant::now();
        // one clip is one transmission
        let kind = c.exchange.as_ref().map(|e| e.kind);
        let toks = cx.tokens(&chars, kind);
        k.search_ns = t0.elapsed().as_nanos() as u64;
        let chyp = if engine {
            let (live, revised) = cx.by_engine(&audio, &cfg, kind, decision)?;
            anyhow::ensure!(live == hyp, "the engine read {live:?}, the decoder {hyp:?}");
            revised
        } else {
            token::decode(&toks)
        };
        let mut acc = CerAccum::default();
        acc.add(&reference, &chyp);
        k.ctx_cer_errors = acc.errors;
        k.ctx_calls_found = callsign_hits(&c.callsigns, &chyp).0 as u64;
        if let Some(ex) = &c.exchange {
            k.ctx_exchanges_ok = u64::from(exchange_ok(&chyp, &ex.report, &ex.field));
        }
    }
    Ok(k)
}

fn ratio(a: u64, b: u64) -> f64 {
    a as f64 / b.max(1) as f64
}

/// SNR at which `y` (decreasing in SNR) crosses `target`, by linear interpolation of `f(y)` over
/// SNR; `None` when the curve does not cross inside the grid.
fn crossing(points: &[(f64, f64)], target: f64, f: impl Fn(f64) -> f64) -> Option<f64> {
    for w in points.windows(2) {
        let ((s0, y0), (s1, y1)) = (w[0], w[1]);
        if y0 >= target && y1 <= target && y0 > 0.0 {
            let (a, b, t) = (f(y0), f(y1.max(1e-12)), f(target));
            if (a - b).abs() < 1e-12 {
                return Some(s0);
            }
            return Some(s0 + (a - t) / (a - b) * (s1 - s0));
        }
    }
    None
}

fn run_bench(a: &BenchArgs) -> Result<()> {
    let Some(set) = RttySet::from_name(&a.set) else {
        bail!(
            "unknown set {} (rtty-awgn-v1, rtty-contest-v1, rtty-oov-v1)",
            a.set
        );
    };
    if a.clips == 0 || a.clips > RTTY_CLIPS_PER_CELL {
        bail!("--clips must be 1..={RTTY_CLIPS_PER_CELL}");
    }
    let base = if a.val { RTTY_VAL_SEED } else { RTTY_SET_SEED };
    let book = rtty_book();
    let cells = rtty_cells(set);
    let jobs: Vec<(usize, RttyCell, u32)> = cells
        .iter()
        .enumerate()
        .flat_map(|(i, c)| (0..a.clips).map(move |k| (i, *c, k)))
        .collect();
    let threads = a
        .threads
        .or_else(|| std::thread::available_parallelism().ok().map(Into::into))
        .unwrap_or(1)
        .max(1);
    let decision = a.decision.get();
    let ctx = if a.ctx {
        Some(Ctx::new(&a.cx, &book)?)
    } else {
        None
    };
    let ctx_ref = ctx.as_ref();
    let sq_cfg = a.sq.config();
    let fw_cfg = a.sq.flywheel();
    let next = std::sync::atomic::AtomicUsize::new(0);
    let results: Vec<Vec<(usize, CellCounts)>> = std::thread::scope(|s| {
        let hs: Vec<_> = (0..threads)
            .map(|_| {
                s.spawn(|| -> Result<Vec<(usize, CellCounts)>> {
                    let mut out = Vec::new();
                    loop {
                        let j = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let Some(&(ci, cell, k)) = jobs.get(j) else {
                            break;
                        };
                        let clip = rtty_clip_seeded(&cell, k, &book, base);
                        out.push((
                            ci,
                            score_clip(
                                &clip,
                                decision,
                                ctx_ref,
                                a.engine,
                                sq_cfg.clone(),
                                fw_cfg.clone(),
                            )?,
                        ));
                    }
                    Ok(out)
                })
            })
            .collect();
        hs.into_iter()
            .map(|h| h.join().map_err(|_| anyhow::anyhow!("worker panicked"))?)
            .collect::<Result<Vec<_>>>()
    })?;
    let mut per_cell = vec![CellCounts::default(); cells.len()];
    for (ci, k) in results.into_iter().flatten() {
        per_cell[ci].add(&k);
    }
    let baud = cw_rtty::config::RTTY_BAUD;
    let rows: Vec<CellRow> = cells
        .iter()
        .zip(&per_cell)
        .map(|(c, k)| {
            let pb = ber_bound(c.snr_db(), baud);
            CellRow {
                cell: c.name(),
                cond: c.cond.name().to_string(),
                snr_db: c.snr_db(),
                cer: ratio(k.cer_errors, k.cer_ref),
                ber: ratio(k.bit_errors, k.bits),
                ber_bound: pb,
                cer_bound: 1.0 - (1.0 - pb).powi(5),
                missed: ratio(k.missed_chars, k.label_chars),
                call_success: (k.calls_total > 0).then(|| ratio(k.calls_found, k.calls_total)),
                exchange_ok: (k.exchanges_total > 0)
                    .then(|| ratio(k.exchanges_ok, k.exchanges_total)),
                ctx_cer: a.ctx.then(|| ratio(k.ctx_cer_errors, k.cer_ref)),
                ctx_call_success: (a.ctx && k.calls_total > 0)
                    .then(|| ratio(k.ctx_calls_found, k.calls_total)),
                ctx_exchange_ok: (a.ctx && k.exchanges_total > 0)
                    .then(|| ratio(k.ctx_exchanges_ok, k.exchanges_total)),
                counts: k.clone(),
            }
        })
        .collect();
    let mut summary = Vec::new();
    for cond in ["awgn", "fade"] {
        let pts: Vec<&CellRow> = rows.iter().filter(|r| r.cond == cond).collect();
        if pts.is_empty() {
            continue;
        }
        let ber: Vec<(f64, f64)> = pts.iter().map(|r| (r.snr_db, r.ber)).collect();
        let cer: Vec<(f64, f64)> = pts.iter().map(|r| (r.snr_db, r.cer)).collect();
        summary.push(serde_json::json!({
            "cond": cond,
            "snr_at_ber_1e-3": crossing(&ber, 1e-3, f64::log10),
            "snr_at_cer_5pct": crossing(&cer, 0.05, |v| v),
        }));
    }
    println!(
        "{} ({} clips/cell, {}, {})",
        set.name(),
        a.clips,
        if a.val {
            "validation seeds"
        } else {
            "set seeds"
        },
        decision_name(decision)
    );
    println!(
        "cell        CER%   BER      bound    missed%  calls%  exch% | ctxCER% ctxCalls% ctxExch%"
    );
    for r in &rows {
        let pct = |v: Option<f64>| v.map_or("-".to_string(), |x| format!("{:.1}", 100.0 * x));
        println!(
            "{:<10} {:>6.2} {:>8.2e} {:>8.2e} {:>7.2} {:>7} {:>6} | {:>7} {:>9} {:>8}",
            r.cell,
            100.0 * r.cer,
            r.ber,
            r.ber_bound,
            100.0 * r.missed,
            pct(r.call_success),
            pct(r.exchange_ok),
            r.ctx_cer
                .map_or("-".to_string(), |x| format!("{:.2}", 100.0 * x)),
            pct(r.ctx_call_success),
            pct(r.ctx_exchange_ok)
        );
    }
    if a.ctx {
        let mut all = CellCounts::default();
        let mut mid = CellCounts::default();
        for k in &per_cell {
            all.add(k);
            let raw = ratio(k.exchanges_ok, k.exchanges_total);
            if k.exchanges_total > 0 && (0.2..=0.9).contains(&raw) {
                mid.add(k);
            }
        }
        summary.push(serde_json::json!({
            "ctx_pooled": {
                "cer_raw": ratio(all.cer_errors, all.cer_ref),
                "cer_ctx": ratio(all.ctx_cer_errors, all.cer_ref),
                "calls_raw": ratio(all.calls_found, all.calls_total),
                "calls_ctx": ratio(all.ctx_calls_found, all.calls_total),
                "exch_raw": ratio(all.exchanges_ok, all.exchanges_total),
                "exch_ctx": ratio(all.ctx_exchanges_ok, all.exchanges_total),
                "exch_raw_cells_20_90": ratio(mid.exchanges_ok, mid.exchanges_total),
                "exch_ctx_cells_20_90": ratio(mid.ctx_exchanges_ok, mid.exchanges_total),
                "exch_count_cells_20_90": mid.exchanges_total,
                "search_cpu_share": all.search_ns as f64 * 1e-9 / (all.audio_ms as f64 * 1e-3).max(1e-9),
            }
        }));
    }
    for s in &summary {
        println!("{s}");
    }
    if let Some(p) = &a.out {
        let v = serde_json::json!({
            "set": set.name(),
            "seed_base": base,
            "clips_per_cell": a.clips,
            "decision": decision_name(decision),
            "snrs": RTTY_SNRS,
            "cells": rows,
            "summary": summary,
        });
        std::fs::write(p, serde_json::to_string_pretty(&v)?)
            .with_context(|| format!("writing {}", p.display()))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bound_matches_spec_control_value() {
        // SPEC §17.6: Pb = 1e-3 at about -6.46 dB
        let pb = ber_bound(-6.459_6, 45.45);
        assert!((pb - 1e-3).abs() < 1e-5, "{pb}");
    }

    #[test]
    fn crossing_interpolates() {
        let pts = [(-10.0, 0.2), (-8.0, 0.1), (-6.0, 0.0)];
        let s = crossing(&pts, 0.05, |v| v).unwrap();
        assert!((s + 7.0).abs() < 1e-9);
        assert!(crossing(&pts, 0.5, |v| v).is_none());
    }

    #[test]
    fn exchange_needs_consecutive_words() {
        assert!(exchange_ok("SP9ABC 599 15 15 DL1AA", "599", "15"));
        assert!(!exchange_ok("SP9ABC 599 TOO", "599", "15"));
        assert!(!exchange_ok("15 599", "599", "15"));
    }

    #[test]
    fn one_clip_scores() {
        let book = rtty_book();
        let cell = rtty_cells(RttySet::Contest)[9]; // awgn +4 dB
        let clip = rtty_clip_seeded(&cell, 0, &book, RTTY_VAL_SEED);
        let k = score_clip(&clip, Decision::Atc, None, false, None, None).unwrap();
        assert_eq!(k.clips, 1);
        assert_eq!(k.cer_errors, 0);
        assert_eq!(k.bit_errors, 0);
        assert_eq!(k.calls_found, k.calls_total);
    }
}
