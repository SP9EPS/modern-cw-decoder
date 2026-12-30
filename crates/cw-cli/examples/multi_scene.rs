#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Many stations in one passband for the mode "many" (T67.32): makes a scene, decodes it as the program does and writes what was sent and every
//! event with the time at which it came out. The scenes are no suite: the numbers of a scene belong to the seeds of
//! `docs/results/t6732-czesci-wiele.md`.
//!
//! `cargo run --release -p cw-cli --example multi_scene -- contest|weak|run|talk SEED OUT.json [--model DIR] [the context options of cw-cli] [--live] [--wav FILE]`
//!
//! Without `--live` the searches are settled after every block, so the result does not depend on the load of the machine and the times are those
//! of the stream. With it the sound comes at its own pace, the times are those of the clock, and at most half of the processor threads read a
//! second time at once, as in the program.

use clap::Parser;
use cw_cli::engine_args::ContextArgs;
use cw_core::decoder::DecodedChar;
use cw_core::rng::Rng;
use cw_core::token::{encode_lossy, token_str};
use cw_engine::{DecoderKind, Engine, EngineConfig, EngineEvent, Mode};
use cw_rig::{Convention, DisplayKind, RigMode, RigState};
use cw_sim::dist::sample_fist;
use cw_sim::fading::{fading_gain, Fading};
use cw_sim::keying::{key_text, Fist, FistKind, Keying};
use cw_sim::noise::{add_awgn, awgn_sigma};
use cw_sim::profile_text::{gen_traffic, Traffic};
use cw_sim::ragchew_open::gen_open_text;
use cw_sim::render::PRIMARY_AMPLITUDE;
use cw_sim::rx::{apply_rx, RxParams};
use cw_sim::textgen::gen_callsign;
use cw_sim::tx::{render_station, TxParams};
use cw_spots::feed::{RfMap, SpotsFeed};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::time::{Duration, Instant};

const FS: f64 = 8000.0;

#[derive(Parser)]
struct Cli {
    /// contest | weak (contest traffic 4 dB weaker, with fading on every other station) | run (as weak, and each station has one callsign of its own in
    /// all it sends) | talk
    kind: String,
    seed: u64,
    /// The result; `-` = only the sound of `--wav`.
    out: String,
    #[arg(long, default_value_t = 16)]
    stations: usize,
    #[arg(long, default_value_t = 600.0)]
    seconds: f64,
    #[arg(long, default_value = "models/cw-v1-s-v7")]
    model: PathBuf,
    /// The most channels of the engine.
    #[arg(long, default_value_t = 16)]
    max_channels: usize,
    #[arg(long)]
    live: bool,
    /// The second opinion reads whole transmissions, as before T67.32.
    #[arg(long)]
    whole: bool,
    /// Write the sound here (16 bits, 8 kHz).
    #[arg(long)]
    wav: Option<PathBuf>,
    /// The capture step of the AFC (T67.63): on or off, whatever the program does by itself.
    #[arg(long)]
    capture: Option<bool>,
    #[command(flatten)]
    ctx: ContextArgs,
}

struct Sent {
    text: String,
    start_s: f64,
    keying: Keying,
    calls: Vec<String>,
}

struct Sender {
    freq_hz: f64,
    snr_db: f64,
    fist: Fist,
    fading: Fading,
    sent: Vec<Sent>,
}

/// The stations of a scene: 200 Hz apart from 350 Hz on (closer together when there are more than 16), each with a level, a speed and a hand of its own.
fn stations(cli: &Cli, book: &BTreeSet<String>) -> Vec<Sender> {
    let (talk, weak) = match cli.kind.as_str() {
        "contest" => (false, false),
        "weak" | "run" => (false, true),
        "talk" => (true, false),
        k => panic!("no kind {k}"),
    };
    let root = Rng::from_seed(0x0067_3200 ^ cli.seed).fork(u64::from(talk));
    let known: Vec<&String> = book.iter().collect();
    let step = (3000.0 / (cli.stations.max(2) - 1) as f64).min(200.0);
    // every level and every speed once, in an order of its own
    let n = cli.stations;
    let mut order: Vec<usize> = (0..n).collect();
    let mut r = root.fork(1);
    for i in (1..n).rev() {
        order.swap(i, r.int_range(0, i as i64 + 1) as usize);
    }
    (0..n)
        .map(|i| {
            let mut rng = root.fork(100 + i as u64);
            let snr_db =
                if weak { -12.0 } else { -8.0 } + 20.0 * order[i] as f64 / (n.max(2) - 1) as f64;
            let (wpm, fist) = if talk {
                let wpm = rng.range(14.0, 28.0);
                let kind = [
                    FistKind::Machine,
                    FistKind::Bug,
                    FistKind::Machine,
                    FistKind::Straight,
                ][i % 4];
                (wpm, sample_fist(kind, wpm, &mut rng))
            } else {
                let wpm = rng.range(22.0, 36.0);
                (wpm, Fist::machine(wpm))
            };
            let freq_hz = 350.0 + step * i as f64 + rng.range(-15.0, 15.0);
            let own = gen_callsign(&mut rng.fork(3));
            let mut at = rng.range(1.0, 10.0);
            let mut sent = Vec::new();
            for k in 0.. {
                let mut r = rng.fork(1000 + k);
                let t = if talk {
                    // a character and its share of the spaces: 12 units a letter at the speed of the word PARIS
                    let chars = r.range(20.0, 60.0) * wpm / 12.0;
                    gen_open_text(
                        (0.9 * chars) as usize,
                        (1.15 * chars) as usize,
                        &mut r,
                        &|c| book.contains(c),
                    )
                    .unwrap()
                } else {
                    let long = r.range(2.5, 8.0);
                    gen_traffic(Traffic::ContestSerial, wpm, long, long + 1.5, &mut r)
                };
                let mut words: Vec<String> = t.text.split(' ').map(str::to_string).collect();
                let mut calls = Vec::new();
                for (j, c) in t.callsigns.iter().enumerate() {
                    // half of the callsigns are in the book
                    let new = if j == 0 && cli.kind == "run" {
                        own.clone()
                    } else if r.bool(0.5) {
                        (*r.pick(&known)).clone()
                    } else {
                        std::iter::repeat_with(|| gen_callsign(&mut r))
                            .find(|c| !book.contains(c))
                            .unwrap()
                    };
                    words
                        .iter_mut()
                        .filter(|w| *w == c)
                        .for_each(|w| w.clone_from(&new));
                    calls.push(new);
                }
                let text = words.join(" ");
                let keying = key_text(&encode_lossy(&text), &fist, &mut r.fork(1));
                let end = at + keying.duration_s;
                if end > cli.seconds - 3.0 {
                    break;
                }
                sent.push(Sent {
                    text,
                    start_s: at,
                    keying,
                    calls,
                });
                at = end
                    + if talk {
                        r.range(4.0, 20.0)
                    } else {
                        r.range(2.5, 9.0)
                    };
            }
            let fading = match weak && i % 2 == 1 {
                true => Fading::Rayleigh {
                    doppler_hz: rng.fork(2).log_uniform(0.2, 1.0),
                },
                false => Fading::None,
            };
            Sender {
                freq_hz,
                snr_db,
                fist,
                fading,
                sent,
            }
        })
        .collect()
}

fn sound(cli: &Cli, stations: &[Sender]) -> Vec<f32> {
    let mut x = vec![0.0f32; (cli.seconds * FS) as usize];
    for (i, s) in stations.iter().enumerate() {
        let mut all = Keying::default();
        for t in &s.sent {
            all.marks
                .extend(t.keying.marks.iter().map(|m| cw_sim::keying::Mark {
                    t_on: m.t_on + t.start_s,
                    t_off: m.t_off + t.start_s,
                }));
        }
        let amplitude = PRIMARY_AMPLITUDE * 10f64.powf(s.snr_db / 20.0);
        let mut rng = Rng::from_seed(cli.seed ^ 0x6732_BBBB).fork(i as u64);
        let gain = fading_gain(&s.fading, x.len(), &mut rng);
        render_station(
            &mut x,
            &all,
            &TxParams::clean(s.freq_hz),
            0.0,
            amplitude,
            gain.as_deref(),
        );
    }
    add_awgn(
        &mut x,
        awgn_sigma(PRIMARY_AMPLITUDE, 0.0),
        &mut Rng::from_seed(cli.seed ^ 0x6732_AAAA),
    );
    apply_rx(&mut x, &RxParams::normalized());
    x
}

/// Processor time of this process so far (s).
fn cpu_s() -> f64 {
    let s = std::fs::read_to_string("/proc/self/stat").unwrap();
    let f: Vec<&str> = s[s.rfind(')').unwrap() + 2..].split(' ').collect();
    (f[11].parse::<f64>().unwrap() + f[12].parse::<f64>().unwrap()) / 100.0
}

fn text(t: u8) -> &'static str {
    token_str(t).unwrap_or("")
}

fn chars(c: &[DecodedChar]) -> Vec<Value> {
    c.iter().map(|c| json!([text(c.token), c.time_s])).collect()
}

fn main() {
    let cli = Cli::parse();
    let scp = std::fs::read_to_string("databases/MASTER.SCP").unwrap();
    let book: BTreeSet<String> = scp
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(str::to_string)
        .collect();
    let stations = stations(&cli, &book);
    let audio = sound(&cli, &stations);
    if let Some(p) = &cli.wav {
        cw_sim::wav::write_wav_i16(p, &audio, 8000).unwrap();
    }
    if cli.out == "-" {
        return;
    }
    let mut context = cli.ctx.config().unwrap();
    let threads = std::thread::available_parallelism().unwrap().get();
    if let Some(second) = context.as_mut().and_then(|c| c.second.as_mut()) {
        second.at_once = if cli.live { (threads / 2).max(1) } else { 0 };
        second.in_parts = !cli.whole;
    }
    let mut engine = Engine::new(EngineConfig {
        rtty: None,
        sample_rate: 8000,
        mode: Mode::Multi {
            max_channels: cli.max_channels,
        },
        decoder: DecoderKind::Neural {
            model_dir: cli.model.clone(),
        },
        afc: true,
        emit_spectrum: cli.live,
        capture_features: false,
        context,
    })
    .unwrap();
    if let Some(on) = cli.capture {
        engine.set_afc_capture(on);
    }
    let mut all: Vec<Value> = Vec::new();
    // the tones of the open channels: at every step of the AFC, and twice a second with the tone of the nearest track
    let (mut tones, mut tone_of) = (Vec::new(), BTreeMap::new());
    let mut ev = Vec::new();
    let (mut behind, mut most_open, mut longest) = (Vec::new(), 0, 0.0f64);
    // the spots, as the programs make them
    let mut feed = SpotsFeed::new("N0CALL", 0.0);
    let (mut spots, mut next_status_s) = (Vec::new(), 0.5);
    let cpu = cpu_s();
    let begin = Instant::now();
    let block = if cli.live { 256 } else { 1024 };
    let mut n = 0usize;
    for b in audio.chunks(block) {
        n += b.len();
        let stream_s = n as f64 / FS;
        if cli.live {
            std::thread::sleep(Duration::from_secs_f64(stream_s).saturating_sub(begin.elapsed()));
        }
        let from = Instant::now();
        engine.push_audio(b, &mut ev);
        if !cli.live {
            engine.settle_context(&mut ev);
        }
        longest = longest.max(from.elapsed().as_secs_f64());
        most_open = most_open.max(engine.channels().len());
        let at = if cli.live {
            begin.elapsed().as_secs_f64()
        } else {
            stream_s
        };
        behind.push(at - stream_s);
        spot(&mut feed, &ev, &mut spots);
        take(&mut ev, at, &mut all);
        for c in engine.channels() {
            if tone_of.insert(c.channel, c.freq_hz) != Some(c.freq_hz) || stream_s >= next_status_s
            {
                let tracks = engine.tracks().iter().map(|t| t.freq_hz);
                let track =
                    tracks.min_by(|a, b| (a - c.freq_hz).abs().total_cmp(&(b - c.freq_hz).abs()));
                tones.push(json!([c.channel, stream_s, c.freq_hz, track]));
            }
        }
        if stream_s >= next_status_s {
            next_status_s += 0.5;
            let status = EngineEvent::Status {
                stream_time_s: stream_s,
                channels: engine.channels(),
                recording_s: None,
                input_peak_dbfs: 0.0,
            };
            spot(&mut feed, &[status], &mut spots);
        }
    }
    engine.finish(&mut ev);
    spot(&mut feed, &ev, &mut spots);
    let at = if cli.live {
        begin.elapsed().as_secs_f64()
    } else {
        cli.seconds
    };
    take(&mut ev, at, &mut all);
    let cpu = cpu_s() - cpu;
    behind.sort_by(f64::total_cmp);
    let of = |p: f64| behind[((behind.len() - 1) as f64 * p) as usize];
    let sent: Vec<Value> = stations
        .iter()
        .map(|s| {
            json!({"freq_hz": s.freq_hz, "snr_db": s.snr_db, "wpm": s.fist.wpm, "fades": !matches!(s.fading, Fading::None), "fist": format!("{:?}", s.fist.kind).to_lowercase(),
                "sent": s.sent.iter().map(|t| json!({"text": t.text, "calls": t.calls, "in_book": t.calls.iter().map(|c| book.contains(c)).collect::<Vec<_>>(),
                    "chars": t.keying.chars.iter().map(|c| json!([text(c.token), c.t_start + t.start_s, c.t_end + t.start_s])).collect::<Vec<_>>()})).collect::<Vec<_>>()})
        })
        .collect();
    let out = json!({"kind": cli.kind, "seed": cli.seed, "seconds": cli.seconds, "live": cli.live, "threads": threads, "cpu_s": cpu,
        "wall_s": begin.elapsed().as_secs_f64(), "most_open": most_open, "rolling_late": engine.rolling_late(), "longest_push_s": longest,
        "behind_s": {"p50": of(0.5), "p99": of(0.99), "p999": of(0.999), "max": of(1.0)}, "spots": spots, "tones": tones, "stations": sent, "events": all});
    std::fs::write(&cli.out, out.to_string()).unwrap();
    println!(
        "{} {}: cpu {cpu:.1} s, at most {most_open} channels, behind p99 {:.3} s, max {:.3} s",
        cli.kind,
        cli.seed,
        of(0.99),
        of(1.0)
    );
}

/// The spots that come of these events.
fn spot(feed: &mut SpotsFeed, ev: &[EngineEvent], spots: &mut Vec<Value>) {
    let state = RigState {
        freq_hz: 14_030_000.0,
        mode: RigMode::Cw,
        ptt: None,
    };
    let conv = Convention {
        display: DisplayKind::Carrier,
        pitch_hz: 600.0,
    };
    let rf = RfMap {
        state: &state,
        conv: &conv,
    };
    for e in ev {
        for s in feed.event(e, Some(&rf), |_| false) {
            spots.push(json!({"call": s.line.call, "hz": s.line.rf_hz, "t": s.unix_s}));
        }
    }
}

fn take(ev: &mut Vec<EngineEvent>, at: f64, all: &mut Vec<Value>) {
    for e in ev.drain(..) {
        all.push(match e {
            EngineEvent::ChannelOpened { channel, freq_hz, time_s } => json!({"e": "open", "c": channel, "hz": freq_hz, "t": time_s, "at": at}),
            EngineEvent::ChannelClosed { channel, time_s } => json!({"e": "close", "c": channel, "t": time_s, "at": at}),
            EngineEvent::Char { channel, ch } => json!({"e": "char", "c": channel, "x": text(ch.token), "t": ch.time_s, "conf": ch.confidence, "at": at}),
            EngineEvent::Revision { channel, t_start, t_end, raw, ctx, ctx_tokens, ctx_times, second, .. } => {
                let tokens: Vec<_> = ctx_tokens.iter().map(|t| text(*t)).collect();
                json!({"e": "rev", "c": channel, "t0": t_start, "t1": t_end, "raw": raw, "ctx": ctx, "tokens": tokens, "times": ctx_times, "second": second, "at": at})
            }
            EngineEvent::FinalText { channel, t, chars: x, calls } => {
                // the callsigns of the program's list: with whether they are in the book (T67.66), and with when they began (T67.69)
                let list: Vec<_> = calls.iter().map(|c| json!([c.id, c.text, c.status == cw_lang::calltracker::CallStatus::Exact])).collect();
                let calls: Vec<_> = calls.iter().map(|c| json!([c.id, c.text, c.t_first])).collect();
                json!({"e": "final", "c": channel, "t": t, "chars": chars(&x), "list": list, "calls": calls, "at": at})
            }
            EngineEvent::WordCut { channel, time_s, start } => json!({"e": "cut", "c": channel, "t": time_s, "start": start, "at": at}),
            EngineEvent::CallCandidate(c) => json!({"e": "call", "c": c.channel, "id": c.id, "text": c.text, "t": c.t_first, "at": at}),
            _ => continue,
        });
    }
}
