#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! One station as the program hears it (T67.43): a WAV of 8 kHz at its own pace, at 600 Hz, with as many second readings at once as the program allows. It says how long the
//! decoder thread was held up by one block, how far it was behind the sound, and the time of a fixed computation (whether the machine is slow).
//!
//! `cargo run --release -p cw-cli --example one_station -- FILE.wav [--model DIR] [the context options of cw-cli]`, slowed down by a cgroup:
//! `docs/results/t6743/program.sh`.

use clap::Parser;
use cw_cli::engine_args::ContextArgs;
use cw_core::token::token_str;
use cw_dsp::wav::read_wav;
use cw_engine::{DecoderKind, Engine, EngineConfig, EngineEvent, Mode};
use std::path::PathBuf;
use std::time::{Duration, Instant};

#[derive(Parser)]
struct Cli {
    wav: PathBuf,
    #[arg(long, default_value = "models/cw-v1-s-v7")]
    model: PathBuf,
    #[command(flatten)]
    ctx: ContextArgs,
}

/// The time of a computation that is always the same (ms).
fn fixed_ms() -> u128 {
    let t = Instant::now();
    let mut x = 1u32;
    for _ in 0..300_000_000u32 {
        x = std::hint::black_box(x.wrapping_mul(1_103_515_245).wrapping_add(12_345));
    }
    std::hint::black_box(x);
    t.elapsed().as_millis()
}

fn main() {
    let cli = Cli::parse();
    let audio = read_wav(&cli.wav).unwrap().0;
    let fixed = fixed_ms();
    let threads = std::thread::available_parallelism().unwrap().get();
    let mut context = cli.ctx.config().unwrap();
    if let Some(second) = context.as_mut().and_then(|c| c.second.as_mut()) {
        second.at_once = (threads / 2).max(1);
    }
    let mut engine = Engine::new(EngineConfig {
        rtty: None,
        sample_rate: 8000,
        mode: Mode::Fixed { freq_hz: 600.0 },
        decoder: DecoderKind::Neural {
            model_dir: cli.model.clone(),
        },
        afc: true,
        emit_spectrum: true,
        capture_features: false,
        context,
    })
    .unwrap();
    let (mut letters, mut second, mut late) = (String::new(), 0, Vec::new());
    let (mut longest, mut behind) = (0.0f64, 0.0f64);
    let begin = Instant::now();
    for (i, b) in audio.chunks(256).enumerate() {
        let stream_s = ((i + 1) * 256) as f64 / 8000.0;
        std::thread::sleep(Duration::from_secs_f64(stream_s).saturating_sub(begin.elapsed()));
        let (from, mut ev) = (Instant::now(), Vec::new());
        engine.push_audio(b, &mut ev);
        longest = longest.max(from.elapsed().as_secs_f64());
        let now = begin.elapsed().as_secs_f64();
        behind = behind.max(now - stream_s);
        for e in ev {
            match e {
                EngineEvent::Char { ch, .. } => letters.push_str(token_str(ch.token).unwrap_or("")),
                EngineEvent::Revision {
                    t_end,
                    second: true,
                    ..
                } => {
                    second += 1;
                    late.push(now - t_end);
                }
                _ => {}
            }
        }
    }
    late.sort_by(f64::total_cmp);
    let letters = letters.replace(' ', "");
    println!(
        "threads {threads}, fixed {fixed} ms, longest block {:.0} ms, behind {behind:.2} s, letters {}, second {second}, correction after (median, longest) {:.1} {:.1} s, dropped as late {}",
        1000.0 * longest,
        letters.len(),
        late.get(late.len() / 2).unwrap_or(&f64::NAN),
        late.last().unwrap_or(&f64::NAN),
        engine.rolling_late()
    );
}
