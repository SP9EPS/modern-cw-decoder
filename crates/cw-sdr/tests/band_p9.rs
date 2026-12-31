#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! T44.36, threshold P9: how many different known callsigns the band mode reads in a recorded IQ file with several budgets.
//! `P9_FILE=rec.wav P9_CALLS=calls.txt cargo test -p cw-sdr --release --test band_p9 -- --ignored --nocapture`
//! `P9_BUDGETS` (list with commas, default `32,<the default of this computer>`), `P9_FROM_S` (0), `P9_SECONDS` (1800).
//! `P9_CALLS`: one callsign per line, any case.
//! Numbers only are printed, never a text or a callsign. `shown` = callsigns of the list among the candidates of the engines (the table of
//! the program), `written` = callsigns of the list that stand as a whole word in the final text of a track, `opened` = tracks, `open_mean`
//! and `open_max` = open decoders, `cpu` = seconds of processor time and `wall` = seconds on the clock, both per second of signal.

use cw_core::token;
use cw_engine::{ContextConfig, EngineEvent, SecondOpinion, DEFAULT_BEAM, DEFAULT_N_BEST};
use cw_iq::capacity::{band_workers, local_cores, Budget};
use cw_iq::live::{CloseReason, LiveConfig, LiveEvent, CONTINUOUS_HITS_KEPT};
use cw_iq::trackdec::{load_model, TrackContext};
use cw_lang::{exchange::ExchangeFormat, profile::ContextProfile};
use cw_sdr::band::BandRunner;
use cw_sdr::FileDevice;
use cw_sdr::{
    Command, DeviceError, DeviceFactory, DeviceInfo, Frame, IqDevice, LinkState, Receiver,
    ReceiverConfig, Settings,
};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// A part of a file: the frames from `skip` on, at most `left` of them.
struct Part {
    file: FileDevice,
    skip: u64,
    left: u64,
}

impl IqDevice for Part {
    fn describe(&self) -> DeviceInfo {
        self.file.describe()
    }
    fn start(&mut self, s: &Settings) -> Result<Settings, DeviceError> {
        let settings = self.file.start(s)?;
        let mut skipped = vec![Frame::default(); 4096];
        while self.skip > 0 {
            let n = skipped.len().min(self.skip as usize);
            self.skip -= self.file.read(&mut skipped[..n])? as u64;
        }
        Ok(settings)
    }
    fn read(&mut self, out: &mut [Frame]) -> Result<usize, DeviceError> {
        let n = out.len().min(self.left as usize);
        if n == 0 {
            return Err(DeviceError::EndOfStream);
        }
        let got = self.file.read(&mut out[..n])?;
        self.left -= got as u64;
        Ok(got)
    }
    fn apply(&mut self, c: &Command) -> Result<Settings, DeviceError> {
        self.file.apply(c)
    }
    fn stop(&mut self) {
        self.file.stop();
    }
}

fn number(name: &str, default: f64) -> f64 {
    std::env::var(name).map_or(default, |v| v.parse().expect("a number of seconds"))
}

/// Processor time of the process so far, seconds (Linux; -1 elsewhere).
fn cpu_s() -> f64 {
    let read = || {
        let stat = std::fs::read_to_string("/proc/self/stat").ok()?;
        let mut fields = stat.rsplit_once(')')?.1.split_whitespace().skip(11);
        let user: f64 = fields.next()?.parse().ok()?;
        let system: f64 = fields.next()?.parse().ok()?;
        Some((user + system) / 100.0)
    };
    read().unwrap_or(-1.0)
}

fn context(root: &Path) -> Arc<TrackContext> {
    let config = ContextConfig {
        lm_path: root.join("models/lm-v1.json"),
        scp_path: Some(root.join("databases/MASTER.SCP")),
        lm_weight: 0.1,
        call_bonus: 4.0,
        profile: ContextProfile::Contest {
            exchange: ExchangeFormat::RstZone,
        },
        cty_path: Some(root.join("databases/cty.dat")),
        active_path: None,
        length_bonus: 0.0,
        beam: DEFAULT_BEAM,
        n_best: DEFAULT_N_BEST,
        lm_mode: false,
        memory: false,
        rolling: false,
        words_path: None,
        abbrev_path: None,
        word_bonus: 0.0,
        word_letter_bonus: 0.0,
        second: Some(SecondOpinion {
            lm_path: root.join("models/lm-v1.json"),
            at_once: 0,
            talk: false,
            in_parts: false,
            later_sound: false,
            one_station: false,
            foreign: None,
        }),
    };
    Arc::new(TrackContext::load(config).unwrap())
}

/// What one budget read; `shown` and `written` hold callsigns of the list only.
#[derive(Default)]
struct Read {
    shown: BTreeSet<String>,
    written: BTreeSet<String>,
    /// The word of each track that is not over yet.
    words: BTreeMap<u32, String>,
    opened: u64,
}

impl Read {
    fn word(&mut self, track: u32, calls: &BTreeSet<String>) {
        if let Some(word) = self.words.remove(&track) {
            if calls.contains(&word) {
                self.written.insert(word);
            }
        }
    }

    fn take(&mut self, event: &LiveEvent, calls: &BTreeSet<String>) {
        match event {
            LiveEvent::Opened { .. } => self.opened += 1,
            LiveEvent::Engine(t) => match &t.event {
                EngineEvent::CallCandidate(c) => {
                    let text = c.text.to_uppercase();
                    if calls.contains(&text) {
                        self.shown.insert(text);
                    }
                }
                EngineEvent::FinalText { chars, .. } => {
                    for ch in chars {
                        match token::token_str(ch.token) {
                            Some(s) if !s.trim().is_empty() => self
                                .words
                                .entry(t.track)
                                .or_default()
                                .push_str(&s.to_uppercase()),
                            _ => self.word(t.track, calls),
                        }
                    }
                }
                // a word that the program cut is no callsign
                EngineEvent::WordCut { .. } => {
                    self.words.remove(&t.track);
                }
                _ => {}
            },
            // a segment break is no end of the track: its word goes on
            LiveEvent::Closed { track, reason, .. } if *reason != CloseReason::Segment => {
                self.word(*track, calls);
            }
            _ => {}
        }
    }
}

#[test]
#[ignore = "measurement on a recorded file (P9_FILE, P9_CALLS)"]
fn p9() {
    let path = PathBuf::from(std::env::var_os("P9_FILE").expect("P9_FILE: an IQ WAV"));
    let list = std::env::var_os("P9_CALLS").expect("P9_CALLS: a list of callsigns");
    let calls: BTreeSet<String> = std::fs::read_to_string(list)
        .expect("P9_CALLS can be read")
        .lines()
        .map(|l| l.trim().to_uppercase())
        .filter(|l| !l.is_empty())
        .collect();
    let cores = local_cores();
    let budgets: Vec<usize> = std::env::var("P9_BUDGETS")
        .unwrap_or_else(|_| format!("32,{}", Budget::band(cores).default))
        .split(',')
        .map(|b| b.trim().parse().expect("P9_BUDGETS: numbers"))
        .collect();
    let (from_s, seconds) = (number("P9_FROM_S", 0.0), number("P9_SECONDS", 1800.0));
    let meta = cw_iq::iqfile::IqReader::open(&path).unwrap().meta().clone();
    let rate = meta.sample_rate;
    let center = meta.center_hz.unwrap_or(0.0);
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let model = load_model(&root.join("models/cw-v1-s-v7")).unwrap();
    let context = context(&root);
    let mut counts = Vec::new();
    for &budget in &budgets {
        let settings = Settings {
            center_hz: center,
            sample_rate: rate,
            gain_db: None,
            agc: false,
            antenna: None,
        };
        let file = path.clone();
        let factory: DeviceFactory = Box::new(move || {
            let file =
                FileDevice::open(&file, false).map_err(|e| DeviceError::Other(e.to_string()))?;
            Ok(Box::new(Part {
                file,
                skip: (from_s * f64::from(rate)).round() as u64,
                left: (seconds * f64::from(rate)).round() as u64,
            }) as Box<dyn IqDevice>)
        });
        let receiver_cfg = ReceiverConfig {
            ring_frames: (4 * rate as usize).next_power_of_two().max(1 << 19),
            lossless: true,
            ..ReceiverConfig::default()
        };
        let rx = Receiver::spawn(factory, settings, receiver_cfg).unwrap();
        let mut cfg = LiveConfig::new(rate, Some(center));
        cfg.max_tracks = budget;
        cfg.hits_kept = Some(CONTINUOUS_HITS_KEPT);
        cfg.context = Some(context.clone());
        let mut r =
            BandRunner::with_workers(rx, cfg, Some(model.clone()), band_workers(cores)).unwrap();
        let (clock, cpu) = (Instant::now(), cpu_s());
        let mut read = Read::default();
        let mut events = Vec::new();
        // the open decoders are looked at on whole steps of the signal, so that two runs give the same numbers
        let step = rate as usize / 10;
        let (mut in_step, mut frames) = (0, 0_u64);
        let (mut open_sum, mut open_max, mut steps) = (0_u64, 0, 0_u64);
        loop {
            let ended = r.receiver().link_state() == LinkState::Ended;
            let n = r.pump(step - in_step, &mut events);
            events.drain(..).for_each(|e| read.take(&e, &calls));
            frames += n as u64;
            in_step += n;
            if in_step == step {
                in_step = 0;
                let open = r.band().active_tracks();
                open_sum += open as u64;
                open_max = open_max.max(open);
                steps += 1;
            }
            if n == 0 {
                if ended && r.receiver().waiting_frames() == 0 {
                    break;
                }
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        r.finish(&mut events).unwrap();
        events.drain(..).for_each(|e| read.take(&e, &calls));
        assert_eq!(r.error(), None);
        assert_eq!(r.budget(), budget, "a file is never regulated");
        assert!(frames > 0, "no frames from P9_FROM_S on");
        let file_s = frames as f64 / f64::from(rate);
        println!(
            "P9 file_s={file_s:.1} budget={budget} shown={} written={} opened={} open_mean={:.1} open_max={open_max} cpu={:.3} wall={:.3}",
            read.shown.len(),
            read.written.len(),
            read.opened,
            open_sum as f64 / steps.max(1) as f64,
            (cpu_s() - cpu) / file_s,
            clock.elapsed().as_secs_f64() / file_s,
        );
        counts.push((budget, read.shown.len(), read.written.len()));
    }
    let (first, shown, written) = counts[0];
    let ratio = |a: usize, b: usize| a as f64 / b.max(1) as f64;
    for &(budget, s, w) in &counts[1..] {
        println!(
            "P9 ratio budget={budget} to={first} shown={:.2} written={:.2}",
            ratio(s, shown),
            ratio(w, written)
        );
    }
}
