//! `cw-cli gen`: generate simulated clips.

use anyhow::{anyhow, Context, Result};
use clap::Args;
use cw_sim::dist::{sample_scenario, ScenarioDist};
use cw_sim::fading::Fading;
use cw_sim::keying::Fist;
use cw_sim::render::render;
use cw_sim::rx::RxParams;
use cw_sim::scenario::{Scenario, Station};
use cw_sim::tx::TxParams;
use cw_sim::wav::write_wav_i16;
use std::path::PathBuf;

/// Arguments of `gen`.
#[derive(Args)]
pub struct GenArgs {
    /// Output directory.
    #[arg(long)]
    out: PathBuf,
    /// Number of clips.
    #[arg(long, default_value_t = 1)]
    count: u64,
    /// First seed.
    #[arg(long, default_value_t = 0)]
    seed: u64,
    /// Distribution preset (train-v1, train-easy); default train-v1.
    #[arg(long, conflicts_with_all = ["scenario", "text"])]
    dist: Option<String>,
    /// Scenario JSON file; its seed is replaced by --seed + i.
    #[arg(long, conflicts_with = "text")]
    scenario: Option<PathBuf>,
    /// Fixed text (simple clean scenario).
    #[arg(long)]
    text: Option<String>,
    /// Speed for --text.
    #[arg(long, default_value_t = 25.0)]
    wpm: f64,
    /// SNR for --text, dB (negative values work: `--snr -8`).
    #[arg(long, default_value_t = 10.0, allow_negative_numbers = true)]
    snr: f64,
    /// Pitch for --text.
    #[arg(long, default_value_t = 600.0)]
    freq: f64,
}

fn simple_scenario(a: &GenArgs, text: &str, seed: u64) -> Scenario {
    Scenario {
        seed,
        lead_in_s: 1.0,
        lead_out_s: 1.0,
        min_content_s: 0.0,
        primary: Station {
            text: text.to_string(),
            fist: Fist::machine(a.wpm),
            tx: TxParams::clean(a.freq),
            fading: Fading::None,
        },
        callsigns: vec![],
        snr_db: a.snr,
        qrm: vec![],
        qrn: vec![],
        carriers: vec![],
        rx: RxParams::default(),
        tune_err_hz: 0.0,
        noise: Default::default(),
    }
}

/// Run the command.
pub fn run(a: &GenArgs) -> Result<()> {
    let dist = if a.text.is_none() && a.scenario.is_none() {
        let name = a.dist.as_deref().unwrap_or("train-v1");
        Some(ScenarioDist::preset(name).ok_or_else(|| {
            anyhow!(
                "unknown distribution '{name}' (known: {})",
                ScenarioDist::PRESET_NAMES.join(", ")
            )
        })?)
    } else {
        None
    };
    let fixed: Option<Scenario> = match &a.scenario {
        Some(p) => {
            let s = cw_core::limits::read_text_capped(p, cw_core::limits::MAX_TEXT_FILE_BYTES)
                .with_context(|| format!("reading {}", p.display()))?;
            Some(
                serde_json::from_str(&s)
                    .with_context(|| format!("parsing scenario {}", p.display()))?,
            )
        }
        None => None,
    };
    a.seed
        .checked_add(a.count)
        .ok_or_else(|| anyhow!("--seed + --count overflows u64"))?;
    std::fs::create_dir_all(&a.out).with_context(|| format!("creating {}", a.out.display()))?;
    for i in 0..a.count {
        let seed = a.seed + i;
        let scenario = if let Some(s) = &fixed {
            Scenario { seed, ..s.clone() }
        } else if let Some(t) = &a.text {
            simple_scenario(a, t, seed)
        } else if let Some(d) = &dist {
            sample_scenario(d, seed)
        } else {
            return Err(anyhow!("no scenario source"));
        };
        scenario.validate().context("invalid scenario")?;
        let (audio, labels) = render(&scenario);
        let stem = format!("clip-{seed:06}");
        let wav = a.out.join(format!("{stem}.wav"));
        write_wav_i16(&wav, &audio, 8000).with_context(|| format!("writing {}", wav.display()))?;
        let json = a.out.join(format!("{stem}.json"));
        std::fs::write(&json, serde_json::to_string_pretty(&labels)?)
            .with_context(|| format!("writing {}", json.display()))?;
        println!(
            "{}\t{:.3}\t{}",
            wav.display(),
            labels.duration_s,
            labels.text
        );
    }
    Ok(())
}
