//! `cw-cli perf`: CPU cost of the whole decoding path (DSP + decoder) on one thread.

use crate::perf_soak::{self, SoakKind};
use anyhow::{anyhow, bail, Result};
use clap::{Args, ValueEnum};
use cw_cli::engine_args::ContextArgs;
use cw_engine::{ContextConfig, Engine, EngineConfig, EngineEvent, Mode};
use cw_sim::fading::Fading;
use cw_sim::keying::Fist;
use cw_sim::render::render;
use cw_sim::rx::RxParams;
use cw_sim::scenario::{QrmStation, Scenario, Station};
use cw_sim::tx::TxParams;
use std::path::PathBuf;
use std::time::Instant;

/// Arguments of `perf`.
#[derive(Args)]
pub struct PerfArgs {
    /// Decoder to measure (classic or neural).
    #[arg(long, default_value = "classic")]
    decoder: String,
    /// Model directory for `--decoder neural`.
    #[arg(long, default_value = "models/cw-v1-s-v7")]
    model: PathBuf,
    /// Number of simultaneous stations (channels).
    #[arg(long, default_value_t = 1)]
    channels: usize,
    /// Seconds of scene audio to process.
    #[arg(long, default_value_t = 120.0)]
    seconds: f64,
    /// Print one JSON object instead of text (for `perf-compare`).
    #[arg(long)]
    json: bool,
    /// Channel mode of the engine (T48.1): `multi` (default, one channel per detected station) or
    /// `single` (one channel on the station at `--base-hz`; needs `--channels 1`). The result JSON
    /// has a `mode` key only when this is given or with `--context`.
    #[arg(long, value_enum)]
    mode: Option<PerfMode>,
    /// Frequency of the first station in Hz (default 400; T48.1).
    #[arg(long)]
    base_hz: Option<f64>,
    /// Distance between the stations in Hz (default 150; T48.1). The highest station may not be
    /// above 3600 Hz.
    #[arg(long)]
    spacing_hz: Option<f64>,
    /// The options of `--context` (T48.1): measure with the revision of finished transmissions
    /// (general profile; needs `--decoder neural`). `--lm` defaults to `models/lm-v1.json` and
    /// `--scp` to `databases/MASTER.SCP` here. Off by default: without it nothing changes. With
    /// `--rolling` (T48.4) the result JSON also has `"rolling": true`, with `--second-lm` (T67.7) `"second": true`, and
    /// `perf-compare` refuses to compare it with a result without the option.
    #[command(flatten)]
    ctx: ContextArgs,
    /// A long run (T67.35): this many hours of changing sound in place of `--seconds`, faster than real time; a row with memory, threads, processor time and
    /// the lateness of the corrections for every ten minutes of sound. All profiles of the context are allowed.
    #[arg(long, value_name = "HOURS", conflicts_with = "json")]
    soak_hours: Option<f64>,
    /// The sound of `--soak-hours`.
    #[arg(long, value_enum, default_value_t = SoakKind::Contest, requires = "soak_hours")]
    soak: SoakKind,
    /// With `--soak-hours`: only writes the sound, as WAV files of ten minutes, into this directory (for `tools/web/soak-page.mjs`).
    #[arg(long, value_name = "DIR", requires = "soak_hours")]
    soak_out: Option<PathBuf>,
}

/// `perf --soak-hours`: the engine of the other options over the sound of [`perf_soak`].
fn run_soak(a: &PerfArgs, hours: f64) -> Result<()> {
    let single = a.mode == Some(PerfMode::Single);
    if a.channels == 0 || a.channels > 16 || (single && a.channels != 1) {
        bail!("--soak-hours needs --channels in 1..=16, and 1 with --mode single");
    }
    let mut ctx = a.ctx.clone();
    if ctx.context {
        ctx.lm.get_or_insert_with(|| PathBuf::from(DEFAULT_LM));
        ctx.scp.get_or_insert_with(|| PathBuf::from(DEFAULT_SCP));
    }
    let context = ctx.config()?;
    let book = match &ctx.scp {
        Some(p) => cw_lang::calls::CallBook::load(p).map_err(|e| anyhow!("{e}"))?,
        None => cw_lang::calls::CallBook::from_calls([]),
    };
    let calls: Vec<String> = book.iter().map(str::to_string).collect();
    if let Some(dir) = &a.soak_out {
        return perf_soak::write_sound(dir, a.soak, a.channels, &calls, hours);
    }
    let cfg = EngineConfig {
        rtty: None,
        sample_rate: 8000,
        mode: if single {
            Mode::Single {
                target_hz: 600.0,
                capture_hz: 100.0,
            }
        } else {
            Mode::Multi {
                max_channels: a.channels,
            }
        },
        decoder: cw_cli::engine_args::resolve_decoder(&a.decoder, Some(&a.model))?.kind,
        afc: true,
        emit_spectrum: true,
        capture_features: false,
        context,
    };
    perf_soak::run(cfg, a.soak, a.channels, &calls, hours)
}

/// Channel mode of `perf --mode`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
enum PerfMode {
    /// One channel per detected station.
    Multi,
    /// One channel on the station at `--base-hz`.
    Single,
}

impl PerfMode {
    fn name(self) -> &'static str {
        match self {
            PerfMode::Multi => "multi",
            PerfMode::Single => "single",
        }
    }
}

/// Default frequency of the first station in Hz.
const DEFAULT_BASE_HZ: f64 = 400.0;
/// Default distance between stations in Hz.
const DEFAULT_SPACING_HZ: f64 = 150.0;
/// The highest station frequency `perf` accepts, in Hz.
const MAX_STATION_HZ: f64 = 3600.0;
/// Default language model and callsign book of `perf --context`.
const DEFAULT_LM: &str = "models/lm-v1.json";
const DEFAULT_SCP: &str = "databases/MASTER.SCP";

/// Arguments of `perf-compare`.
#[derive(Args)]
pub struct PerfCompareArgs {
    /// Current measurement (`perf --json`).
    current: PathBuf,
    /// Stored measurement to compare with.
    baseline: PathBuf,
    /// Absolute budget in percent of one core per channel (error when exceeded).
    #[arg(long)]
    budget: Option<f64>,
}

/// Growth of the per-channel cost that only warns / that fails (CI machines are noisy).
const WARN_RATIO: f64 = 1.5;
const FAIL_RATIO: f64 = 3.0;

/// Compares two `perf --json` results; returns (warnings, errors).
///
/// The per-channel core share may grow up to 1.5x unnoticed, up to 3x with a warning, and fails
/// beyond; `budget` (percent of one core per channel) is an absolute limit.
pub fn compare_perf(
    current: &serde_json::Value,
    baseline: &serde_json::Value,
    budget: Option<f64>,
) -> (Vec<String>, Vec<String>) {
    let (mut warnings, mut errors) = (Vec::new(), Vec::new());
    if let Some(b) = budget {
        if !(b.is_finite() && b > 0.0) {
            errors.push(format!("the budget must be a positive number, got {b}"));
            return (warnings, errors);
        }
    }
    let get = |v: &serde_json::Value| {
        v["core_percent_per_channel"]
            .as_f64()
            .filter(|x| x.is_finite())
    };
    let (Some(now), Some(base)) = (get(current), get(baseline)) else {
        errors.push("both files need a finite `core_percent_per_channel`".to_string());
        return (warnings, errors);
    };
    for key in [
        "decoder",
        "model_name",
        "channels",
        "context",
        "rolling",
        "second",
    ] {
        if current[key] != baseline[key] {
            errors.push(format!(
                "{key} differs: {} vs {}",
                current[key], baseline[key]
            ));
        }
    }
    if base <= 0.0 {
        errors.push(format!("the baseline cost {base} must be positive"));
    } else {
        let ratio = now / base;
        if ratio > FAIL_RATIO {
            errors.push(format!(
                "{now:.3} % per channel is {ratio:.1}x the baseline {base:.3} %"
            ));
        } else if ratio > WARN_RATIO {
            warnings.push(format!(
                "{now:.3} % per channel is {ratio:.1}x the baseline {base:.3} %"
            ));
        }
    }
    if let Some(b) = budget {
        if now > b {
            errors.push(format!(
                "{now:.3} % per channel exceeds the budget of {b} %"
            ));
        }
    }
    (warnings, errors)
}

/// Run `perf-compare`.
pub fn run_compare(a: &PerfCompareArgs) -> Result<()> {
    let read = |p: &PathBuf| -> Result<serde_json::Value> {
        let text = cw_core::limits::read_text_capped(p, cw_core::limits::MAX_TEXT_FILE_BYTES)
            .map_err(|e| anyhow!("reading {}: {e}", p.display()))?;
        serde_json::from_str(&text).map_err(|e| anyhow!("parsing {}: {e}", p.display()))
    };
    let (cur, base) = (read(&a.current)?, read(&a.baseline)?);
    let (warnings, errors) = compare_perf(&cur, &base, a.budget);
    println!(
        "per channel: {:.3} % of one core (baseline {:.3} %)",
        cur["core_percent_per_channel"].as_f64().unwrap_or(f64::NAN),
        base["core_percent_per_channel"]
            .as_f64()
            .unwrap_or(f64::NAN)
    );
    for w in &warnings {
        println!("warning: {w}");
    }
    if errors.is_empty() {
        println!("perf: PASS");
        Ok(())
    } else {
        for e in &errors {
            eprintln!("error: {e}");
        }
        bail!("perf: FAIL ({} problems)", errors.len())
    }
}

/// CPU model (Linux) for the record of the reference machine.
fn cpu_model() -> String {
    std::fs::read_to_string("/proc/cpuinfo")
        .ok()
        .and_then(|s| {
            s.lines()
                .find(|l| l.starts_with("model name"))
                .and_then(|l| l.split(':').nth(1))
                .map(|v| v.trim().to_string())
        })
        .unwrap_or_default()
}

/// Most channels (the engine's multi mode tracks at most 32 stations); the highest station
/// frequency is limited by [`MAX_STATION_HZ`].
const MAX_CHANNELS: usize = 32;

const WORDS: [&str; 4] = [
    "CQ TEST SP9ABC 5NN 14 ",
    "DE DL1XYZ K 599 07 ",
    "QRZ DX F5ABC UR 5NN ",
    "TNX 73 EE W1AW 579 ",
];

fn station(i: usize, wpm: f64, seconds: f64, base_hz: f64, spacing_hz: f64) -> Station {
    // about 2 characters per second at 25 WPM; 3.0 leaves margin, the scene is cut to length
    // every station has its own callsign, so no two texts are equal
    let call = format!("SP{}ABC ", i + 1);
    let mut text = String::new();
    let mut k = i;
    while (text.len() as f64) < seconds * 3.0 * wpm / 25.0 {
        text.push_str(&call);
        text.push_str(WORDS[k % WORDS.len()]);
        k += 1;
    }
    Station {
        text,
        fist: Fist::machine(wpm),
        tx: TxParams::clean(base_hz + spacing_hz * i as f64),
        fading: Fading::None,
    }
}

/// The context `perf --context` measures (`None` without the flag): the general profile with the
/// weights of `bench --context`, the language model and callsign book of the defaults unless given.
fn perf_context(ctx: &ContextArgs) -> Result<Option<ContextConfig>> {
    let mut c = ctx.clone();
    if c.context {
        if !c.profile.eq_ignore_ascii_case("general") || c.exchange.is_some() || c.contest.is_some()
        {
            bail!("perf --context measures the general profile only");
        }
        c.lm.get_or_insert_with(|| PathBuf::from(DEFAULT_LM));
        c.scp.get_or_insert_with(|| PathBuf::from(DEFAULT_SCP));
    }
    c.config()
}

/// Peak resident memory in KiB (Linux only).
fn peak_rss_kib() -> Option<u64> {
    let s = std::fs::read_to_string("/proc/self/status").ok()?;
    let l = s.lines().find(|l| l.starts_with("VmHWM:"))?;
    l.split_whitespace().nth(1)?.parse().ok()
}

/// Run the command.
pub fn run(a: &PerfArgs) -> Result<()> {
    if let Some(hours) = a.soak_hours {
        return run_soak(a, hours);
    }
    if a.channels == 0 || a.channels > MAX_CHANNELS || !(a.seconds > 0.0 && a.seconds <= 3600.0) {
        bail!("--channels must be in 1..={MAX_CHANNELS} and --seconds in (0, 3600]");
    }
    let base_hz = a.base_hz.unwrap_or(DEFAULT_BASE_HZ);
    let spacing_hz = a.spacing_hz.unwrap_or(DEFAULT_SPACING_HZ);
    if !(base_hz.is_finite() && spacing_hz.is_finite() && base_hz >= 100.0 && spacing_hz > 0.0) {
        bail!("--base-hz must be at least 100 and --spacing-hz positive");
    }
    let highest = base_hz + spacing_hz * (a.channels - 1) as f64;
    if highest > MAX_STATION_HZ {
        bail!(
            "the highest station would be at {highest} Hz, above {MAX_STATION_HZ} Hz: \
             lower --channels, --base-hz or --spacing-hz"
        );
    }
    let mode = a.mode.unwrap_or(PerfMode::Multi);
    if mode == PerfMode::Single && a.channels != 1 {
        bail!("--mode single needs --channels 1");
    }
    let context = perf_context(&a.ctx)?;
    if context.is_some() && a.decoder != "neural" {
        bail!("--context needs --decoder neural");
    }
    let resolved = cw_cli::engine_args::resolve_decoder(&a.decoder, Some(&a.model))?;
    let model_name = resolved.model_name.clone().unwrap_or_default();
    let kind = resolved.kind;
    let sc = Scenario {
        seed: 1,
        lead_in_s: 1.0,
        lead_out_s: 1.0,
        min_content_s: a.seconds,
        primary: station(0, 25.0, a.seconds, base_hz, spacing_hz),
        callsigns: vec![],
        snr_db: 20.0,
        qrm: (1..a.channels)
            .map(|i| QrmStation {
                station: station(i, 22.0 + i as f64, a.seconds, base_hz, spacing_hz),
                rel_db: 0.0,
                start_s: 0.0,
            })
            .collect(),
        qrn: vec![],
        carriers: vec![],
        rx: RxParams::default(),
        tune_err_hz: 0.0,
        noise: Default::default(),
    };
    let (mut audio, _labels) = render(&sc);
    audio.truncate((a.seconds * 8000.0) as usize);
    let audio_s = audio.len() as f64 / 8000.0;
    // `--rolling` (T48.4, general profile only): the result says so and is not comparable without
    let rolling = context.as_ref().is_some_and(|c| c.rolling);
    let mut engine = Engine::new(EngineConfig {
        rtty: None,
        sample_rate: 8000,
        mode: match mode {
            PerfMode::Multi => Mode::Multi {
                max_channels: a.channels,
            },
            PerfMode::Single => Mode::Single {
                target_hz: base_hz,
                capture_hz: 100.0,
            },
        },
        decoder: kind,
        afc: true,
        emit_spectrum: false,
        capture_features: false,
        context,
    })
    .map_err(|e| anyhow!("{e}"))?;
    let t0 = Instant::now();
    let mut ev = Vec::new();
    let mut chars = 0usize;
    let mut max_open = 0usize;
    let mut count = |ev: &mut Vec<EngineEvent>| {
        for e in ev.drain(..) {
            if matches!(e, EngineEvent::Char { .. }) {
                chars += 1;
            }
        }
    };
    for b in audio.chunks(1024) {
        engine.push_audio(b, &mut ev);
        max_open = max_open.max(engine.channels().len());
        count(&mut ev);
    }
    engine.finish(&mut ev);
    count(&mut ev);
    let wall = t0.elapsed().as_secs_f64();
    let factor = audio_s / wall;
    if a.json {
        let core = 100.0 / factor;
        let mut report = serde_json::json!({
            "decoder": a.decoder,
            "model": if a.decoder == "neural" { a.model.display().to_string() } else { String::new() },
            "model_name": model_name,
            "channels": a.channels,
            "max_channels_open": max_open,
            "audio_s": audio_s,
            "wall_s": wall,
            "realtime_factor": factor,
            "core_percent": core,
            "core_percent_per_channel": core / max_open.max(1) as f64,
            "peak_memory_mib": peak_rss_kib().map(|k| k as f64 / 1024.0),
            "cpu": cpu_model(),
        });
        // the keys of the new flags are there only with the flags
        if let Some(o) = report.as_object_mut() {
            if a.ctx.context {
                o.insert("context".to_string(), serde_json::json!(true));
            }
            if rolling {
                o.insert("rolling".to_string(), serde_json::json!(true));
            }
            if a.ctx.second_lm.is_some() {
                o.insert("second".to_string(), serde_json::json!(true));
            }
            if a.ctx.context || a.mode.is_some() {
                o.insert("mode".to_string(), serde_json::json!(mode.name()));
            }
            if a.base_hz.is_some() || a.spacing_hz.is_some() {
                o.insert("base_hz".to_string(), serde_json::json!(base_hz));
                o.insert("spacing_hz".to_string(), serde_json::json!(spacing_hz));
            }
        }
        println!("{}", serde_json::to_string_pretty(&report)?);
        return Ok(());
    }
    println!("decoder: {}  channels requested: {}", a.decoder, a.channels);
    println!("audio: {audio_s:.1} s, max channels open at once: {max_open}, characters: {chars}");
    println!("wall time: {wall:.2} s");
    println!("real-time factor: {factor:.1}x");
    println!("one core needed for live use: {:.2} %", 100.0 / factor);
    if let Some(k) = peak_rss_kib() {
        println!(
            "peak process memory: {:.1} MiB (includes the generated scene audio)",
            k as f64 / 1024.0
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn p(decoder: &str, per_channel: f64) -> serde_json::Value {
        json!({"decoder": decoder, "model_name": "s", "channels": 1, "core_percent_per_channel": per_channel})
    }

    #[test]
    fn growth_warns_above_1_5x_and_fails_above_3x() {
        let base = p("neural", 1.0);
        assert_eq!(
            compare_perf(&p("neural", 1.4), &base, None),
            (vec![], vec![])
        );
        let (w, e) = compare_perf(&p("neural", 1.6), &base, None);
        assert_eq!((w.len(), e.len()), (1, 0));
        let (w, e) = compare_perf(&p("neural", 3.5), &base, None);
        assert_eq!((w.len(), e.len()), (0, 1));
        // an improvement is not a problem
        assert_eq!(
            compare_perf(&p("neural", 0.2), &base, None),
            (vec![], vec![])
        );
    }

    #[test]
    fn a_context_result_is_not_comparable_with_one_without() {
        let base = p("neural", 1.0);
        let mut ctx = p("neural", 1.0);
        ctx["context"] = json!(true);
        assert_eq!(compare_perf(&ctx, &base, None).1.len(), 1);
        assert_eq!(compare_perf(&ctx, &ctx, None), (vec![], vec![]));
        // nor one with the rolling option (T48.4) with one without it
        let mut rolled = ctx.clone();
        rolled["rolling"] = json!(true);
        assert_eq!(compare_perf(&rolled, &ctx, None).1.len(), 1);
        assert_eq!(compare_perf(&rolled, &rolled, None), (vec![], vec![]));
        // nor one with the second opinion (T67.7)
        let mut second = ctx.clone();
        second["second"] = json!(true);
        assert_eq!(compare_perf(&second, &ctx, None).1.len(), 1);
        assert_eq!(compare_perf(&second, &second, None), (vec![], vec![]));
    }

    #[test]
    fn budget_is_absolute() {
        let base = p("neural", 2.0);
        assert!(compare_perf(&p("neural", 2.5), &base, Some(3.0))
            .1
            .is_empty());
        assert_eq!(compare_perf(&p("neural", 2.5), &base, Some(2.0)).1.len(), 1);
    }

    #[test]
    fn different_model_or_channel_count_is_an_error() {
        let base = p("neural", 1.0);
        let mut other = p("neural", 1.0);
        other["model_name"] = json!("l");
        assert_eq!(compare_perf(&other, &base, None).1.len(), 1);
        let mut eight = p("neural", 1.0);
        eight["channels"] = json!(8);
        assert_eq!(compare_perf(&eight, &base, None).1.len(), 1);
    }

    #[test]
    fn zero_baseline_and_bad_budget_are_errors_not_passes() {
        assert_eq!(
            compare_perf(&p("neural", 1.0), &p("neural", 0.0), None)
                .1
                .len(),
            1
        );
        for b in [f64::NAN, -1.0, 0.0, f64::INFINITY] {
            assert_eq!(
                compare_perf(&p("neural", 1.0), &p("neural", 1.0), Some(b))
                    .1
                    .len(),
                1,
                "{b}"
            );
        }
    }

    #[test]
    fn mismatched_or_broken_input_is_an_error() {
        let base = p("neural", 1.0);
        assert_eq!(compare_perf(&p("classic", 1.0), &base, None).1.len(), 1);
        assert_eq!(compare_perf(&json!({}), &base, None).1.len(), 1);
        assert_eq!(
            compare_perf(&json!({"core_percent_per_channel": null}), &base, None)
                .1
                .len(),
            1
        );
    }
}
