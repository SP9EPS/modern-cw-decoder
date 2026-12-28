//! Spots from the engine's characters, for `decode` and `listen` (T41.2c, T41.4b): to a file
//! (`--spots-out`, the measurement path: one spot per line in the format of SPEC §12.11) and/or to
//! a local telnet node (`--spots-port`, [`cw_spots::server`]) for a logger.
//!
//! Decoded characters go through [`LiveReadings`] (a fresh `CallTracker` per transmission, no
//! callsign book: D3 variant a) and [`SpotStream`]; with a second opinion they are those of the
//! final text (T67.16). The radio frequency is `--qrg` plus the tone of the channel by the rule of
//! `cw-rig` (CW, display shows the signal, pitch `--pitch`).

use anyhow::{bail, Context, Result};
use clap::Args;
use cw_engine::{ChannelInfo, EngineEvent};
use cw_rig::{audio_to_rf, Convention, DisplayKind, RigMode, RigState};
use cw_spots::server::{ServerConfig, SpotServer};
use cw_spots::{clean_node, LiveReadings, PublishRule, Published, Reading, SpotStream};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// The spot options of `decode` and `listen`.
#[derive(Args, Clone, Debug, Default)]
pub struct SpotsArgs {
    /// Write the spots the product would publish (SPEC §12.11, one spot per line, merged values at
    /// the time of publication) so `tools/cqww/spots_score.py` can score the product's path. Needs
    /// `--qrg`; `--start-utc` sets the times (else they count from 0).
    #[arg(long, value_name = "FILE", requires = "qrg")]
    pub spots_out: Option<PathBuf>,
    /// Serve the spots to a logger as a DX-cluster node on `127.0.0.1:PORT` (telnet; 0 = any free
    /// port, printed on stderr). Needs `--qrg` and `--spots-node`. Off by default: no socket is
    /// opened without this option.
    #[arg(long, value_name = "PORT", requires_all = ["qrg", "spots_node"])]
    pub spots_port: Option<u16>,
    /// Dial frequency of the radio the audio came from, Hz (turns the tone of a channel into the
    /// radio frequency of a spot).
    #[arg(long, value_name = "HZ")]
    pub qrg: Option<f64>,
    /// Pitch of the listening tone for `--qrg`, Hz.
    #[arg(long, value_name = "HZ", default_value_t = 600.0)]
    pub pitch: f64,
    /// Name of this node in the spot lines (your callsign; `-#` is added).
    #[arg(long, value_name = "CALL")]
    pub spots_node: Option<String>,
    /// Spots with fewer independent readings are not published (default: 2 with `--spots-port`,
    /// the provisional rule of the product, else 1).
    #[arg(long, value_name = "N")]
    pub spots_min_reads: Option<u32>,
    /// Spots with a lower confidence (0..1) are not published.
    #[arg(long, value_name = "P", default_value_t = 0.0)]
    pub spots_min_confidence: f64,
    /// Only spots of stations that were calling CQ (or TEST) are published.
    #[arg(long)]
    pub spots_cq_only: bool,
    /// With a file as input: seconds to wait for a logger to log in before decoding starts.
    #[arg(long, value_name = "S", default_value_t = 30.0)]
    pub spots_wait: f64,
    /// Seconds the server stays up after the end of the input, so the logger gets the last spots.
    #[arg(long, value_name = "S", default_value_t = 1.0)]
    pub spots_linger: f64,
}

impl SpotsArgs {
    /// `true` when any spot output was asked for.
    pub fn any(&self) -> bool {
        self.spots_out.is_some() || self.spots_port.is_some()
    }

    /// Checks the combination and opens the outputs; `None` when no spot output was asked for.
    /// `replay` is true for a file as input (faster than real time: the spots-per-minute limit is
    /// lifted and the spots are paced instead).
    pub fn open(&self, start_unix: f64, replay: bool) -> Result<Option<SpotsOut>> {
        if !self.any() {
            if self.qrg.is_some() {
                bail!("--qrg needs --spots-out or --spots-port");
            }
            return Ok(None);
        }
        let Some(qrg_hz) = self.qrg else {
            bail!("--spots-out and --spots-port need --qrg");
        };
        if !qrg_hz.is_finite() || !self.pitch.is_finite() {
            bail!("--qrg and --pitch must be finite numbers");
        }
        if !(100_000.0..=60_000_000.0).contains(&qrg_hz) {
            bail!("--qrg {qrg_hz} is outside 100000 to 60000000 Hz (the dial frequency in Hz)");
        }
        if !(150.0..=3850.0).contains(&self.pitch) {
            bail!("--pitch {} is outside 150 to 3850 Hz", self.pitch);
        }
        if !(0.0..=1.0).contains(&self.spots_min_confidence) {
            bail!(
                "--spots-min-confidence {} is outside 0 to 1",
                self.spots_min_confidence
            );
        }
        let node = match (&self.spots_port, &self.spots_node) {
            (Some(_), Some(n)) => clean_node(n).with_context(|| {
                format!("--spots-node must be a callsign of letters, digits and `/` (up to 15), got '{n}'")
            })?,
            (Some(_), None) => bail!("--spots-port needs --spots-node"),
            _ => String::new(),
        };
        let rule = PublishRule {
            min_confidence: self.spots_min_confidence,
            min_reads: self
                .spots_min_reads
                .unwrap_or(if self.spots_port.is_some() { 2 } else { 1 }),
            cq_only: self.spots_cq_only,
        };
        let file = match &self.spots_out {
            Some(path) => Some(std::io::BufWriter::new(
                std::fs::File::create(path)
                    .with_context(|| format!("creating {}", path.display()))?,
            )),
            None => None,
        };
        let server = match self.spots_port {
            Some(port) => {
                let mut cfg = ServerConfig {
                    port,
                    ..ServerConfig::default()
                };
                if replay {
                    cfg.spots_per_minute = 1_000_000;
                }
                let s = SpotServer::start(cfg)?;
                eprintln!(
                    "spots: node {node}-# listening on 127.0.0.1:{} (telnet; log in with any callsign)",
                    s.port()
                );
                Some(ServerPart {
                    server: s,
                    node,
                    pace: replay.then_some(Duration::from_millis(60)),
                })
            }
            None => None,
        };
        for (name, v) in [
            ("--spots-wait", self.spots_wait),
            ("--spots-linger", self.spots_linger),
        ] {
            if !v.is_finite() || !(0.0..=3600.0).contains(&v) {
                anyhow::bail!("{name} must be a number of seconds from 0 to 3600");
            }
        }
        Ok(Some(SpotsOut {
            cfg: SpotsOutConfig {
                qrg_hz,
                pitch_hz: self.pitch,
                start_unix,
                rule,
            },
            live: LiveReadings::new(start_unix),
            stream: SpotStream::new(rule),
            file,
            server,
            known: BTreeMap::new(),
            written: 0,
            wait: self.spots_wait,
            linger: self.spots_linger,
        }))
    }
}

/// Settings of [`SpotsOut`].
#[derive(Clone, Debug)]
pub struct SpotsOutConfig {
    /// Dial frequency of the radio the audio came from, Hz.
    pub qrg_hz: f64,
    /// Pitch of the listening tone, Hz.
    pub pitch_hz: f64,
    /// Unix time of stream time 0.
    pub start_unix: f64,
    /// When a spot is published.
    pub rule: PublishRule,
}

struct ServerPart {
    server: SpotServer,
    node: String,
    pace: Option<Duration>,
}

/// The spot outputs of one run.
pub struct SpotsOut {
    cfg: SpotsOutConfig,
    live: LiveReadings,
    stream: SpotStream,
    file: Option<std::io::BufWriter<std::fs::File>>,
    server: Option<ServerPart>,
    /// The last known frequency, SNR and speed of each channel (a channel's last characters come
    /// in the events of the block that closes it).
    known: BTreeMap<u32, ChannelInfo>,
    written: usize,
    wait: f64,
    linger: f64,
}

impl SpotsOut {
    /// With a server: waits until a logger has logged in (at most `--spots-wait` seconds), so a file
    /// is not decoded before anyone listens. No-op without a server.
    pub fn wait_for_logger(&self) {
        let Some(s) = &self.server else { return };
        let t0 = Instant::now();
        while t0.elapsed().as_secs_f64() < self.wait && s.server.stats().logged_in == 0 {
            std::thread::sleep(Duration::from_millis(50));
        }
        if s.server.stats().logged_in == 0 {
            eprintln!(
                "spots: no logger logged in within {} s; decoding goes on",
                self.wait
            );
        }
    }

    /// Takes the events of one block (`channels` is `Engine::channels_shown()` after the block;
    /// `now_s` the stream time) and publishes the spots that became due.
    pub fn block(
        &mut self,
        events: &[EngineEvent],
        channels: &[ChannelInfo],
        now_s: f64,
    ) -> Result<()> {
        for c in channels {
            self.known.insert(c.channel, c.clone());
        }
        let state = RigState {
            freq_hz: self.cfg.qrg_hz,
            mode: RigMode::Cw,
            ptt: None,
        };
        let conv = Convention {
            display: DisplayKind::Signal,
            pitch_hz: self.cfg.pitch_hz,
        };
        let mut readings: Vec<Reading> = Vec::new();
        for e in events {
            match e {
                EngineEvent::Char { channel, ch } => {
                    let Some(info) = self.known.get(channel) else {
                        continue;
                    };
                    // a tone the conversion refuses (outside the radio's range) is no spot
                    if let Ok(rf) = audio_to_rf(&state, info.freq_hz, &conv) {
                        readings.extend(self.live.push_char(
                            *channel,
                            ch,
                            rf,
                            info.snr_db,
                            info.wpm,
                        ));
                    }
                }
                // the spots of a channel with a second opinion are made of the text that it has judged (T67.16)
                EngineEvent::FinalText {
                    channel, t, chars, ..
                } => readings.extend(self.live.final_text(*channel, *t, chars)),
                EngineEvent::WordCut { channel, .. } => self.live.cut_word(*channel),
                EngineEvent::ChannelClosed { channel, .. } => {
                    readings.extend(self.live.close_channel(*channel));
                    self.known.remove(channel);
                }
                _ => {}
            }
        }
        readings.extend(self.live.tick(now_s));
        self.push(readings)
    }

    fn push(&mut self, mut readings: Vec<Reading>) -> Result<()> {
        // readings reach the stream in the order of their start
        readings.sort_by(|a, b| a.t_first.total_cmp(&b.t_first));
        for r in readings {
            for p in self.stream.push_reading(r) {
                self.emit(&p)?;
            }
        }
        Ok(())
    }

    fn emit(&mut self, p: &Published) -> Result<()> {
        if let Some(f) = self.file.as_mut() {
            serde_json::to_writer(&mut *f, &p.spot)?;
            f.write_all(b"\n")?;
            self.written += 1;
        }
        if let Some(s) = &self.server {
            if let Some(line) = cw_spots::format_spot_unix(&p.line, &s.node, p.spot.t_last) {
                s.server.publish(&line);
            }
            if let Some(pace) = s.pace {
                std::thread::sleep(pace);
            }
        }
        Ok(())
    }

    /// Ends the run: the open transmissions are closed, the file is flushed and the server stays up
    /// for `--spots-linger` seconds, then stops. Returns how many spot lines were written to the file.
    pub fn finish(mut self) -> Result<usize> {
        self.block(&[], &[], f64::INFINITY)?;
        let rest = self.live.finish();
        self.push(rest)?;
        if let Some(f) = self.file.as_mut() {
            f.flush()?;
        }
        if let Some(s) = self.server.take() {
            std::thread::sleep(Duration::from_secs_f64(self.linger.clamp(0.0, 60.0)));
            let st = s.server.stats();
            eprintln!(
                "spots: {} line(s) sent, {} dropped by the limits, {} client(s) turned away",
                st.sent,
                st.dropped_rate + st.dropped_queue + st.dropped_invalid,
                st.rejected
            );
            s.server.stop();
        }
        Ok(self.written)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn the_live_transmission_rule_is_the_one_of_annotate() {
        assert_eq!(cw_spots::TX_GAP_S, cw_engine::annotation::ANN_GAP_S);
        assert_eq!(cw_spots::TX_MIN_CHARS, cw_engine::annotation::ANN_MIN_CHARS);
    }

    #[test]
    fn a_file_that_cannot_be_created_is_an_error_not_a_panic() {
        let a = SpotsArgs {
            spots_out: Some(Path::new("/nonexistent-dir/x/spots.jsonl").into()),
            qrg: Some(7.01e6),
            pitch: 600.0,
            ..SpotsArgs::default()
        };
        assert!(a.open(0.0, false).is_err());
    }

    /// Two transmissions whose first reading has a wrong callsign; the second opinion has it right.
    #[test]
    fn with_a_second_opinion_the_spots_are_those_of_the_final_text() {
        use cw_core::decoder::DecodedChar;
        use cw_core::token::encode;
        let typed = |text: &str, t0: f64| -> Vec<DecodedChar> {
            let of = |(i, &k): (usize, &u8)| DecodedChar::new(k, t0 + 0.1 * i as f64, 0.9);
            encode(text).unwrap().iter().enumerate().map(of).collect()
        };
        let spots = |second: bool| {
            let dir = cw_testkit::temp_dir();
            let path = dir.join(format!(
                "cw-cli-spots-{}-{second}.jsonl",
                std::process::id()
            ));
            let args = SpotsArgs {
                spots_out: Some(path.clone()),
                qrg: Some(7.01e6),
                pitch: 600.0,
                ..SpotsArgs::default()
            };
            let mut out = args.open(0.0, true).unwrap().unwrap();
            let open = [ChannelInfo {
                channel: 0,
                freq_hz: 600.0,
                wpm: Some(25.0),
                key_silence_s: None,
                snr_db: Some(12.0),
            }];
            let judged = |t: f64, chars: Vec<DecodedChar>| EngineEvent::FinalText {
                channel: 0,
                t,
                chars,
                calls: Vec::new(),
            };
            let mut events = vec![EngineEvent::ChannelOpened {
                channel: 0,
                freq_hz: 600.0,
                time_s: 1.0,
            }];
            if second {
                events.push(judged(1.0, Vec::new()));
            }
            out.block(&events, &open, 1.0).unwrap();
            for t0 in [1.0, 11.0] {
                let raw = typed("CQ TEST DL1ABE DL1ABE TEST ", t0);
                let block: Vec<EngineEvent> = raw
                    .iter()
                    .map(|ch| EngineEvent::Char {
                        channel: 0,
                        ch: ch.clone(),
                    })
                    .collect();
                out.block(&block, &open, t0 + 3.0).unwrap();
                if second {
                    let text = typed("CQ TEST DL1ABC DL1ABC TEST ", t0);
                    out.block(&[judged(t0 + 4.5, text)], &open, t0 + 4.5)
                        .unwrap();
                }
            }
            let closed = EngineEvent::ChannelClosed {
                channel: 0,
                time_s: 25.0,
            };
            out.block(&[closed], &[], 25.0).unwrap();
            assert!(out.finish().unwrap() > 0);
            let text = std::fs::read_to_string(&path).unwrap();
            std::fs::remove_file(&path).ok();
            text
        };
        let (first, last) = (spots(false), spots(true));
        assert!(
            first.contains("DL1ABE") && !first.contains("DL1ABC"),
            "{first}"
        );
        assert!(
            last.contains("DL1ABC") && !last.contains("DL1ABE"),
            "{last}"
        );
        // the same places and times: only the letters differ
        assert_eq!(first.replace("DL1ABE", "DL1ABC"), last);
    }

    #[test]
    fn the_options_must_agree() {
        let none = SpotsArgs::default();
        assert!(none.open(0.0, false).unwrap().is_none());
        let qrg_only = SpotsArgs {
            qrg: Some(7e6),
            ..SpotsArgs::default()
        };
        assert!(qrg_only.open(0.0, false).is_err());
        let no_node = SpotsArgs {
            spots_port: Some(0),
            qrg: Some(7e6),
            pitch: 600.0,
            ..SpotsArgs::default()
        };
        assert!(no_node.open(0.0, false).is_err());
        let bad_node = SpotsArgs {
            spots_node: Some("BAD NODE".into()),
            ..no_node.clone()
        };
        assert!(bad_node.open(0.0, false).is_err());
        let nan = SpotsArgs {
            qrg: Some(f64::NAN),
            spots_node: Some("SP0XXX".into()),
            ..no_node
        };
        assert!(nan.open(0.0, false).is_err());
    }

    #[test]
    fn a_wait_or_linger_that_is_not_a_sane_number_of_seconds_is_an_error() {
        for (wait, linger) in [
            (f64::NAN, 1.0),
            (30.0, f64::NAN),
            (f64::INFINITY, 1.0),
            (30.0, -1.0),
            (30.0, 1e9),
        ] {
            let a = SpotsArgs {
                spots_port: Some(0),
                qrg: Some(7.01e6),
                spots_node: Some("SP0XXX".into()),
                pitch: 600.0,
                spots_wait: wait,
                spots_linger: linger,
                ..SpotsArgs::default()
            };
            assert!(a.open(0.0, false).is_err(), "{wait} {linger}");
        }
    }

    #[test]
    fn a_qrg_pitch_or_confidence_out_of_range_is_an_error() {
        let ok = SpotsArgs {
            spots_port: Some(0),
            qrg: Some(7.01e6),
            pitch: 600.0,
            spots_node: Some("SP0XXX".into()),
            ..SpotsArgs::default()
        };
        assert!(ok.open(0.0, false).is_ok());
        for (qrg, pitch, conf) in [
            (0.0, 600.0, 0.0),
            (7.0e9, 600.0, 0.0),
            (7.01e6, 0.0, 0.0),
            (7.01e6, 5000.0, 0.0),
            (7.01e6, 600.0, 5.0),
            (7.01e6, 600.0, -0.1),
            (7.01e6, 600.0, f64::NAN),
        ] {
            let a = SpotsArgs {
                qrg: Some(qrg),
                pitch,
                spots_min_confidence: conf,
                ..ok.clone()
            };
            assert!(a.open(0.0, false).is_err(), "{qrg} {pitch} {conf}");
        }
    }
}
