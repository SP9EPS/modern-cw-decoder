//! `cw-cli decode`: decode a WAV file with the engine.

use crate::engine_args::{EngineArgs, ModeArg};
use crate::spots_out::SpotsArgs;
use anyhow::{bail, Context, Result};
use clap::Args;
use cw_core::decoder::{chars_to_string, DecodedChar};
use cw_core::score::{callsign_hits, CerAccum};
use cw_core::token::decode as tokens_to_text;
use cw_core::token::{token_str, SPACE};
use cw_engine::text_sink::{check_tnc_port, tnc_port_path};
use cw_engine::utc::utc_parse;
use cw_engine::wav::{read_wav_channel, WavChannel};
use cw_engine::{Engine, EngineEvent};
use cw_engine::{EventLog, LogHeader, EVENTLOG_VERSION};
use cw_engine::{TncLink, TncNotice, TncTiming};
use cw_iq::info::iq_marks;
use cw_iq::iqfile::{IqReader, SampleFormat};
use cw_lang::revised::{takes_all, WordBorders};
use cw_sim::scenario::Labels;
use serde_json::json;
use std::path::{Path, PathBuf};

/// Arguments of `decode`.
#[derive(Args)]
pub struct DecodeArgs {
    /// Input WAV file.
    file: PathBuf,
    #[command(flatten)]
    eng: EngineArgs,
    /// Which channel of a file with several channels is decoded: `left` (the default), `right` or `mix` (the mean of all).
    #[arg(long, value_parser = ["left", "right", "mix"], default_value = "left")]
    channel: String,
    /// Score against FILE.json (labels from `gen`).
    #[arg(long)]
    score: bool,
    /// JSON output.
    #[arg(long)]
    json: bool,
    /// Also write the decoded text to this serial port for N1MM's CW Reader (TNC engine,
    /// SPEC §14): `COM16` or `\\.\COM16` on Windows, any file or FIFO path elsewhere. Plain
    /// ASCII lines ended with CRLF (also after a pause of more than 3 s); raw text (context revisions are not sent). Not with
    /// `--mode multi`.
    #[arg(long, value_name = "PORT")]
    tnc_port: Option<String>,
    /// Write the results as a JSON Lines event log (SPEC §12.5): header, characters, channels,
    /// revisions, zone warnings; times are stream times.
    #[arg(long, value_name = "FILE")]
    events_out: Option<PathBuf>,
    /// UTC of the first sample (`2026-11-28T00:00:00Z`) for `--events-out`: written as an anchor
    /// so the log's stream times can be turned into UTC. Without it the log has no UTC.
    #[arg(long, value_name = "ISO")]
    start_utc: Option<String>,
    #[command(flatten)]
    spots: SpotsArgs,
}

struct ChanOut {
    id: u32,
    freq_hz: f64,
    chars: Vec<DecodedChar>,
    revisions: Vec<RevOut>,
    /// Zone warnings: (transmission start, text, warnings).
    zone_warnings: Vec<(f64, String, Vec<cw_engine::ZoneWarning>)>,
}

/// A revision of one transmission as the engine reported it.
pub struct RevOut {
    /// Stream time of the first frame.
    pub t_start: f64,
    /// Stream time of the last frame.
    pub t_end: f64,
    /// The text decoded live.
    pub raw: String,
    /// The text with context.
    pub ctx: String,
    /// The other hypotheses.
    pub alternatives: Vec<String>,
    /// Tokens of `ctx`.
    pub ctx_tokens: Vec<u8>,
}

/// Text of the characters with the revised transmissions in place of the raw ones.
pub(crate) fn revised_text(chars: &[DecodedChar], revs: &[&RevOut]) -> String {
    tokens_to_text(&revised_tokens(chars, revs))
}

/// Tokens of the characters (in the order of time) with the revised transmissions in place of the raw ones; a space stands where one of them took a
/// whole text away between two letters, as on the screen ([`WordBorders`]).
pub fn revised_tokens(chars: &[DecodedChar], revs: &[&RevOut]) -> Vec<u8> {
    let mut taken = vec![false; chars.len()];
    // (time, order, whether a whole text is gone here, tokens): a revision comes before the characters of the same instant
    let mut items: Vec<(f64, u8, bool, Vec<u8>)> = Vec::new();
    for r in revs {
        let (before, replaced) = stretch_of(r, chars);
        let mut text: Vec<u8> = before.iter().map(|&i| chars[i].token).collect();
        text.extend(&r.ctx_tokens);
        items.push((r.t_start, 0, takes_all(&r.raw, &r.ctx), text));
        for i in before.into_iter().chain(replaced) {
            taken[i] = true;
        }
    }
    let left = chars.iter().zip(&taken).filter(|(_, taken)| !**taken);
    items.extend(left.map(|(c, _)| (c.time_s, 1, false, vec![c.token])));
    items.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    let mut borders = WordBorders::default();
    let mut out = Vec::with_capacity(chars.len());
    for (_, _, gone, tokens) in items {
        if gone {
            borders.gone();
        }
        for token in tokens {
            if borders.missing_before(token == SPACE) {
                out.push(SPACE);
            }
            out.push(token);
        }
    }
    out
}

/// The characters (their numbers; they are in the order of time) that stand before the text of a revision, and those that it replaces.
/// The space of a long pause has the time of the letter after it (T14.14) and is no part of the text that was revised: it stays, as in
/// the program and on the page.
pub(crate) fn stretch_of<'a>(
    r: &RevOut,
    chars: impl IntoIterator<Item = &'a DecodedChar>,
) -> (Vec<usize>, Vec<usize>) {
    const EPS: f64 = 1e-9;
    let mut pause = !r.raw.starts_with(' ');
    let (mut before, mut replaced) = (Vec::new(), Vec::new());
    for (i, c) in chars.into_iter().enumerate() {
        if c.time_s < r.t_start - EPS || c.time_s > r.t_end + EPS {
            continue;
        }
        pause &= c.token == SPACE;
        if pause {
            before.push(i);
        } else {
            replaced.push(i);
        }
    }
    (before, replaced)
}

impl ChanOut {
    /// The text: raw, or with the revisions applied.
    fn text(&self, revised: bool) -> String {
        if revised && !self.revisions.is_empty() {
            let revs: Vec<&RevOut> = self.revisions.iter().collect();
            tokens_to_text(&revised_tokens(&self.chars, &revs))
        } else {
            chars_to_string(&self.chars)
        }
    }
}

/// Where `--tnc-port` text goes while decoding: a [`TncLink`], so decoding never waits for the port
/// for long (T12.6). A wrong port name is an error at once; a port whose other side is not open, or
/// that stops taking text, gives a warning on stderr and the text is dropped after the time limits,
/// but decoding finishes.
pub struct TncOut {
    link: TncLink,
    name: String,
}

impl TncOut {
    /// For a file (`decode`): checks the port name, starts opening the port and waits up to the open
    /// limit for it. A file decodes faster than real time, so a full queue makes the decoder wait
    /// (at most the write limit) instead of dropping text. A port that does not answer in time is a
    /// warning, not an error (the open is tried again while decoding goes on).
    pub fn open(name: &str) -> Result<Self> {
        Self::open_with(name, true)
    }

    /// For a live stream (`listen`): like [`TncOut::open`], but a full queue never makes the decoder
    /// wait (the stream does not wait for anyone).
    pub fn open_live(name: &str) -> Result<Self> {
        Self::open_with(name, false)
    }

    fn open_with(name: &str, batch: bool) -> Result<Self> {
        check_tnc_port(name).with_context(|| {
            format!(
                "cannot open TNC port {} (is the port name right, is the virtual port pair \
                 installed, and is the port not used by another program?)",
                tnc_port_path(name, cfg!(windows)).display()
            )
        })?;
        let timing = TncTiming::default();
        let mut link = TncLink::with_timing(name, timing);
        if batch {
            link.set_backpressure(timing.write);
        }
        let mut out = TncOut {
            link,
            name: name.to_string(),
        };
        let (_, notices) = out.link.wait_open(timing.open);
        out.report(notices);
        Ok(out)
    }

    /// Whether the port is open now.
    pub fn is_open(&self) -> bool {
        self.link.is_open()
    }

    fn report(&self, notices: Vec<TncNotice>) {
        for n in notices {
            match n {
                TncNotice::OpenFailed(e) => eprintln!(
                    "warning: TNC port {}: {e}; decoding goes on, trying the port again",
                    self.name
                ),
                TncNotice::WriteFailed(e) => eprintln!(
                    "warning: TNC port {} failed: {e}; decoding goes on, trying the port again",
                    self.name
                ),
                TncNotice::NotAnswering => eprintln!(
                    "warning: TNC port {} is not answering: is the other side (N1MM) open? \
                     decoding goes on, text is dropped until it does",
                    self.name
                ),
                TncNotice::PreviousStillOpen => eprintln!(
                    "warning: TNC port {}: the previous connection of this program to the port \
                     is still busy (waiting for the other side, N1MM); waiting",
                    self.name
                ),
                TncNotice::Recovered => eprintln!("TNC port {} is open again", self.name),
            }
        }
    }

    /// Sends the text of an engine event to the port (never blocks for long; problems are warnings).
    pub fn write(&mut self, e: &EngineEvent) -> Result<()> {
        let n = self.link.event(e);
        self.report(n);
        Ok(())
    }

    /// Lets the writer flush what is due at `now_s` seconds of stream time.
    pub fn tick(&mut self, now_s: f64) -> Result<()> {
        let n = self.link.tick(now_s);
        self.report(n);
        Ok(())
    }

    /// Ends the line and waits up to the write limit for the port to take the rest; warns when it
    /// did not or when text was dropped.
    pub fn finish(&mut self) -> Result<()> {
        let done = self.link.close_and_wait(TncTiming::default().write);
        if !done {
            eprintln!(
                "warning: TNC port {} did not take the last text within {} s",
                self.name,
                TncTiming::default().write.as_secs()
            );
        }
        if self.link.dropped_bytes() > 0 {
            eprintln!(
                "warning: TNC port {} did not take {} bytes of text (not sent)",
                self.name,
                self.link.dropped_bytes()
            );
        }
        Ok(())
    }
}

/// Refuses an IQ recording with a plain message instead of reading its I channel as audio (T43.1d, SPEC §12.7).
/// A file that is not a readable two-channel IQ WAV, or has no marks of one, passes (the audio reader judges it);
/// a 24-bit stereo file, which the audio reader does not take, gets its own message.
fn refuse_iq_file(path: &Path) -> Result<()> {
    // a pipe or FIFO (`decode /dev/stdin`, `decode <(...)`) can be read once: the check must not eat its header
    if !std::fs::metadata(path).is_ok_and(|m| m.is_file()) {
        return Ok(());
    }
    let Ok(reader) = IqReader::open(path) else {
        return Ok(());
    };
    let meta = reader.meta();
    let shape = format!(
        "{} Hz, two channels, {}",
        meta.sample_rate,
        match meta.format {
            SampleFormat::S16 => "16-bit integer",
            SampleFormat::S24 => "24-bit integer",
            SampleFormat::F32 => "32-bit float",
        }
    );
    if let Some(marks) = iq_marks(meta) {
        bail!(
            "{} is an IQ recording ({shape}; it has {marks}), not audio. `decode` reads audio files (mono or stereo, one channel \
             at a time) and does not decode IQ recordings; to decode one station from it, demodulate that station to audio \
             in your SDR program, save the audio as a WAV file and decode that. The program `cw-app` and the web page open IQ \
             recordings and show what the file holds",
            path.display()
        );
    }
    if meta.format == SampleFormat::S24 {
        bail!(
            "{} is a 24-bit stereo file ({shape}), which is nearly always an IQ recording (I and Q in the two channels); \
             `decode` does not decode IQ recordings: demodulate the station to audio in your SDR program (the program \
             `cw-app` and the web page open IQ recordings). If it is audio, save it as 16-bit or as mono first (`decode` \
             reads 24-bit mono files)",
            path.display()
        );
    }
    Ok(())
}

fn decode(a: &DecodeArgs, mut tnc: Option<&mut TncOut>) -> Result<Vec<ChanOut>> {
    // checked before any work is done
    let start_utc = match &a.start_utc {
        Some(t) => Some(utc_parse(t).with_context(|| {
            format!("--start-utc must look like 2026-11-28T00:00:00Z (UTC, from 1970), got '{t}'")
        })?),
        None => None,
    };
    if a.start_utc.is_some() && a.events_out.is_none() && !a.spots.any() {
        bail!("--start-utc needs --events-out, --spots-out or --spots-port");
    }
    refuse_iq_file(&a.file)?;
    let (audio, rate) = read_wav_channel(&a.file, WavChannel::parse(&a.channel))
        .with_context(|| format!("reading {}", a.file.display()))?;
    let mut log = match &a.events_out {
        Some(path) => {
            let file = std::fs::File::create(path)
                .with_context(|| format!("creating {}", path.display()))?;
            let header = LogHeader {
                version: EVENTLOG_VERSION,
                sample_rate: rate,
                source: a
                    .file
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                mode: a.eng.mode_name().into(),
                decoder: a.eng.decoder_name().into(),
            };
            let mut log = EventLog::new(file, &header)?;
            if let Some(unix) = start_utc {
                log.anchor(0.0, unix as f64)?;
            }
            Some(log)
        }
        None => None,
    };
    a.eng
        .guard
        .check_multi(matches!(a.eng.mode, crate::engine_args::ModeArg::Multi))?;
    a.eng
        .qrn
        .check_multi(matches!(a.eng.mode, crate::engine_args::ModeArg::Multi))?;
    a.eng.prosign.check_decoder(matches!(
        a.eng.decoder,
        crate::engine_args::DecoderArg::Neural
    ))?;
    let config = a.eng.engine_config(rate)?;
    // `--rolling` acts only in the general profile; the late count is for a run that has it
    let rolling = config.context.as_ref().is_some_and(|c| c.rolling);
    let mut engine = Engine::new(config).context("creating engine")?;
    if let Some(rule) = a.eng.prosign.rule()? {
        engine.set_prosign_rule(Some(rule));
    }
    if let Some(cfg) = a.eng.guard.config()? {
        engine.set_copy_guard(Some(cfg));
    }
    if let Some(cfg) = a.eng.qrn.config()? {
        engine.set_qrn_guard(Some(cfg));
    }
    let mut spots = a.spots.open(start_utc.map_or(0.0, |u| u as f64), true)?;
    if let Some(sp) = spots.as_ref() {
        sp.wait_for_logger();
    }
    let mut events = Vec::new();
    let mut last_freq: Vec<(u32, f64)> = Vec::new();
    for block in audio.chunks(1024) {
        let first_new = events.len();
        engine.push_audio(block, &mut events);
        if rolling {
            // a file runs faster than the clock: what comes too late must not depend on the load of the machine
            engine.settle_context(&mut events);
        }
        if let Some(sp) = spots.as_mut() {
            sp.block(
                &events[first_new..],
                &engine.channels_shown(),
                engine.stream_time_s(),
            )?;
        }
        if let Some(l) = log.as_mut() {
            for e in &events[first_new..] {
                l.write(e)?;
            }
        }
        if let Some(t) = tnc.as_deref_mut() {
            for e in &events[first_new..] {
                t.write(e)?;
            }
            // a line also ends after a pause in the text (T12.4)
            t.tick(engine.stream_time_s())?;
        }
        // remember where AFC moved each open channel
        for c in engine.channels() {
            match last_freq.iter_mut().find(|x| x.0 == c.channel) {
                Some(x) => x.1 = c.freq_hz,
                None => last_freq.push((c.channel, c.freq_hz)),
            }
        }
    }
    let first_new = events.len();
    engine.finish(&mut events);
    if rolling {
        eprintln!("rolling late: {}", engine.rolling_late());
    }
    if let Some(mut sp) = spots {
        sp.block(&events[first_new..], &[], engine.stream_time_s())?;
        let file = a.spots.spots_out.is_some();
        let n = sp.finish()?;
        if file {
            eprintln!("{n} spot line(s) written");
        }
    }
    if let Some(l) = log {
        let mut l = l;
        for e in &events[first_new..] {
            l.write(e)?;
        }
        l.finish()?;
    }
    if let Some(t) = tnc {
        for e in &events[first_new..] {
            t.write(e)?;
        }
        t.finish()?;
    }
    let mut out: Vec<ChanOut> = Vec::new();
    for e in events {
        match e {
            EngineEvent::ChannelOpened {
                channel, freq_hz, ..
            } => out.push(ChanOut {
                id: channel,
                freq_hz,
                chars: Vec::new(),
                revisions: Vec::new(),
                zone_warnings: Vec::new(),
            }),
            EngineEvent::Revision {
                channel,
                t_start,
                t_end,
                raw,
                ctx,
                alternatives,
                ctx_tokens,
                ..
            } => {
                if let Some(c) = out.iter_mut().find(|c| c.id == channel) {
                    c.revisions.push(RevOut {
                        t_start,
                        t_end,
                        raw,
                        ctx,
                        alternatives,
                        ctx_tokens,
                    });
                }
            }
            EngineEvent::ZoneWarnings {
                channel,
                t_start,
                text,
                warnings,
                ..
            } => {
                if let Some(c) = out.iter_mut().find(|c| c.id == channel) {
                    c.zone_warnings.push((t_start, text, warnings));
                }
            }
            EngineEvent::Char { channel, ch } => {
                if let Some(c) = out.iter_mut().find(|c| c.id == channel) {
                    c.chars.push(ch);
                }
            }
            _ => {}
        }
    }
    for c in &mut out {
        if let Some(x) = last_freq.iter().find(|x| x.0 == c.id) {
            c.freq_hz = x.1;
        }
    }
    Ok(out)
}

/// Run the command.
pub fn run(a: &DecodeArgs) -> Result<()> {
    let mut tnc = match &a.tnc_port {
        Some(name) => {
            if matches!(a.eng.mode, ModeArg::Multi) {
                bail!("--tnc-port needs --mode fixed or single (one text stream per port)");
            }
            Some(TncOut::open(name)?)
        }
        None => None,
    };
    let channels = decode(a, tnc.as_mut())?;
    if a.json {
        let list: Vec<_> = channels
            .iter()
            .map(|c| {
                let chars: Vec<_> = c
                    .chars
                    .iter()
                    .map(|ch| {
                        json!({"t": ch.time_s, "c": token_str(ch.token).unwrap_or("?"), "conf": ch.confidence})
                    })
                    .collect();
                let revisions: Vec<_> = c
                    .revisions
                    .iter()
                    .map(|r| {
                        json!({"t_start": r.t_start, "t_end": r.t_end, "raw": r.raw, "ctx": r.ctx,
                               "alternatives": r.alternatives})
                    })
                    .collect();
                let mut v = json!({"channel": c.id, "freq_hz": c.freq_hz, "text": c.text(false), "chars": chars});
                if a.eng.ctx.context {
                    v["text_ctx"] = json!(c.text(true));
                    v["revisions"] = json!(revisions);
                    let zw: Vec<_> = c
                        .zone_warnings
                        .iter()
                        .map(|(t, text, ws)| {
                            let w: Vec<_> = ws
                                .iter()
                                .map(|w| json!({"word": w.word, "call": w.call, "zone": w.zone,
                                                "allowed": w.allowed}))
                                .collect();
                            json!({"t_start": t, "text": text, "warnings": w})
                        })
                        .collect();
                    v["zone_warnings"] = json!(zw);
                }
                v
            })
            .collect();
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({ "channels": list }))?
        );
    } else {
        for c in &channels {
            println!(
                "[{}] {:.0} Hz: {}",
                c.id,
                c.freq_hz,
                c.text(a.eng.ctx.context)
            );
            for (t, text, ws) in &c.zone_warnings {
                for w in ws {
                    println!(
                        "[{}] warning at {t:.1} s: zone {:02} does not fit {} (zones {:?}) in \"{text}\"",
                        c.id, w.zone, w.call, w.allowed
                    );
                }
            }
        }
    }
    if a.score {
        let path = a.file.with_extension("json");
        let labels: Labels = serde_json::from_str(
            &cw_core::limits::read_text_capped(&path, cw_core::limits::MAX_TEXT_FILE_BYTES)
                .with_context(|| format!("reading labels {}", path.display()))?,
        )
        .with_context(|| format!("parsing labels {}", path.display()))?;
        let want = labels.scenario.primary.tx.freq_hz;
        let text = if matches!(a.eng.mode, ModeArg::Single) {
            // single mode may hand the signal over between channel ids: join them in time order
            let mut all: Vec<DecodedChar> = channels
                .iter()
                .flat_map(|c| c.chars.iter().cloned())
                .collect();
            all.sort_by(|x, y| x.time_s.total_cmp(&y.time_s));
            if a.eng.ctx.context {
                let revs: Vec<&RevOut> = channels.iter().flat_map(|c| &c.revisions).collect();
                tokens_to_text(&revised_tokens(&all, &revs))
            } else {
                chars_to_string(&all)
            }
        } else {
            channels
                .iter()
                .min_by(|x, y| {
                    (x.freq_hz - want)
                        .abs()
                        .total_cmp(&(y.freq_hz - want).abs())
                })
                .map(|c| c.text(a.eng.ctx.context))
                .unwrap_or_default()
        };
        let mut acc = CerAccum::default();
        acc.add(&labels.text, &text);
        let (found, total) = callsign_hits(&labels.scenario.callsigns, &text);
        let line = format!(
            "CER {:.4} (errors {}, reference {}), callsigns {found}/{total}",
            acc.cer(),
            acc.errors,
            acc.ref_len
        );
        if a.json {
            eprintln!("{line}"); // keep stdout valid JSON
        } else {
            println!("{line}");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use cw_core::token::{decode, encode, SPACE};
    use cw_lang::over::RowTracker;
    use cw_lang::wf_letters::Stamp;

    fn ch(token: u8, t: f64) -> DecodedChar {
        DecodedChar::new(token, t, 1.0)
    }

    fn rev(t0: f64, t1: f64, ctx: &str) -> RevOut {
        RevOut {
            t_start: t0,
            t_end: t1,
            raw: String::new(),
            ctx: ctx.into(),
            alternatives: Vec::new(),
            ctx_tokens: encode(ctx).unwrap(),
        }
    }

    #[test]
    fn a_revision_replaces_the_characters_of_its_transmission_only() {
        let t = |s: &str| encode(s).unwrap();
        // "A" (1.0)   "BCD" (5.0 .. 5.2)   "E" (9.0)
        let chars = vec![
            ch(t("A")[0], 1.0),
            ch(t("B")[0], 5.0),
            ch(t("C")[0], 5.1),
            ch(t("D")[0], 5.2),
            ch(t("E")[0], 9.0),
        ];
        let r = rev(5.0, 5.2, "XY");
        assert_eq!(tokens_to_text(&revised_tokens(&chars, &[&r])), "AXYE");
        // no revision: the raw text
        assert_eq!(tokens_to_text(&revised_tokens(&chars, &[])), "ABCDE");
        // a revision of a transmission with no raw characters (empty raw) is inserted by time
        let r0 = rev(3.0, 3.5, "Z");
        assert_eq!(tokens_to_text(&revised_tokens(&chars, &[&r0])), "AZBCDE");
        // two revisions
        let r2 = rev(9.0, 9.0, "Q");
        assert_eq!(tokens_to_text(&revised_tokens(&chars, &[&r, &r2])), "AXYQ");
    }

    #[test]
    fn consecutive_segment_revisions_replace_their_own_stretches_only() {
        let t = |s: &str| encode(s).unwrap();
        // raw "AB CD EF GH" with a space between the words; two segments that do not overlap
        // (rolling option, M48): "AB CD" at 1.0 .. 5.0 and "EF GH" at 5.5 .. 9.0
        let chars = vec![
            ch(t("A")[0], 1.0),
            ch(t("B")[0], 2.0),
            ch(t("C")[0], 4.0),
            ch(t("D")[0], 5.0),
            ch(t("E")[0], 5.5),
            ch(t("F")[0], 6.5),
            ch(t("G")[0], 8.0),
            ch(t("H")[0], 9.0),
        ];
        let r1 = rev(1.0, 5.0, "AB XD");
        let r2 = rev(5.5, 9.0, "EF YH");
        assert_eq!(
            tokens_to_text(&revised_tokens(&chars, &[&r1, &r2])),
            "AB XDEF YH"
        );
        // the order the engine hands the revisions out in does not matter
        assert_eq!(
            tokens_to_text(&revised_tokens(&chars, &[&r2, &r1])),
            "AB XDEF YH"
        );
        // only the first one: the second stretch stays raw
        assert_eq!(tokens_to_text(&revised_tokens(&chars, &[&r1])), "AB XDEFGH");
    }

    #[test]
    fn the_space_of_a_long_pause_stays_before_a_revised_text() {
        let t = |s: &str| encode(s).unwrap()[0];
        // the decoder gives the space the time of the letter after the pause; the stretch begins with the first row of that letter
        let chars = [
            ch(t("A"), 1.0),
            ch(SPACE, 9.02),
            ch(t("B"), 9.02),
            ch(t("C"), 9.3),
        ];
        let mut r = rev(9.0, 11.0, "XY");
        r.raw = "BC".into();
        assert_eq!(tokens_to_text(&revised_tokens(&chars, &[&r])), "A XY");
        assert_eq!(stretch_of(&r, &chars), (vec![1], vec![2, 3]));
        // a space of the transmission itself goes with its text
        r.raw = " BC".into();
        assert_eq!(tokens_to_text(&revised_tokens(&chars, &[&r])), "AXY");
        // nobody sent anything after the pause
        r.raw = "BC".into();
        (r.ctx, r.ctx_tokens) = (String::new(), Vec::new());
        assert_eq!(tokens_to_text(&revised_tokens(&chars, &[&r])), "A ");
    }

    #[test]
    fn a_text_that_nobody_sent_leaves_two_words() {
        let t = |s: &str| encode(s).unwrap()[0];
        let chars = [ch(t("A"), 1.0), ch(t("E"), 3.3), ch(t("K"), 5.4)];
        let mut r = rev(3.3, 4.8, "");
        r.raw = "E".into();
        assert_eq!(tokens_to_text(&revised_tokens(&chars, &[&r])), "A K");
        assert_eq!(tokens_to_text(&revised_tokens(&chars[..2], &[&r])), "A");
        let first = rev(1.0, 2.5, "");
        assert_eq!(tokens_to_text(&revised_tokens(&chars, &[&first, &r])), "K");
    }

    #[test]
    fn channel_text_has_a_raw_and_a_revised_form() {
        let t = |s: &str| encode(s).unwrap();
        let c = ChanOut {
            id: 0,
            freq_hz: 600.0,
            chars: vec![ch(t("B")[0], 1.0)],
            revisions: vec![rev(1.0, 1.0, "8")],
            zone_warnings: Vec::new(),
        };
        assert_eq!(c.text(false), "B");
        assert_eq!(c.text(true), "8");
    }

    /// T67.84: over many made-up channels the parts of a divided revision are the whole of it: every raw letter and every revised one once and in order, no
    /// row begins inside a part, the program and the page find each part among the characters, and the text has the same letters as with the whole revision.
    #[test]
    fn the_parts_of_a_revision_over_rows_are_the_whole_of_it() {
        use cw_core::rng::Rng;
        use cw_lang::revised::{divide, place, stretch};
        let letters =
            |tokens: &[u8]| -> Vec<u8> { tokens.iter().copied().filter(|&t| t != SPACE).collect() };
        let alphabet = encode("ETKR0K2XYZ").unwrap();
        let (mut divided, mut moved, mut kept) = (0, 0, 0);
        for seed in 0..4000 {
            let mut rng = Rng::from_seed(seed);
            let mut chars: Vec<DecodedChar> = Vec::new();
            let mut time = 1.0;
            for word in 0..rng.int_range(2, 7) {
                if word > 0 {
                    let pause = *rng.pick(&[0.3, 0.6, 1.6, 3.5, 6.0]);
                    // the network writes the space after the word, or with the time of the next letter, or not at all
                    match rng.int_range(0, 3) {
                        0 => chars.push(ch(SPACE, time + 0.05)),
                        1 => chars.push(ch(SPACE, time + pause)),
                        _ => {}
                    }
                    time += pause;
                }
                for i in 0..rng.int_range(1, 5) {
                    time += if i > 0 { 0.2 } else { 0.0 };
                    chars.push(ch(*rng.pick(&alphabet), time));
                }
            }
            let mut rows = RowTracker::new(Some(Stamp::AfterEnd));
            let begins: Vec<bool> = chars.iter().map(|c| rows.on_char(c)).collect();
            // a revision of a stretch of the channel, which does not end at a space
            let from = rng.int_range(0, chars.len() as i64 - 1) as usize;
            let mut to = rng.int_range(from as i64 + 1, chars.len() as i64 + 1) as usize;
            let mut at = from;
            while at < to && chars[at].token == SPACE {
                at += 1;
            }
            while to > at && chars[to - 1].token == SPACE {
                to -= 1;
            }
            if at == to {
                continue;
            }
            let (t_start, t_end) = (chars[at].time_s, chars[to - 1].time_s);
            let mut raw: Vec<u8> = chars[at..to].iter().map(|c| c.token).collect();
            if rng.bool(0.3) {
                raw.insert(0, SPACE);
            }
            // (a space with the time of the first letter is found as the revision's own, or left alone)
            let found = stretch(&chars, t_start, t_end);
            if place(&chars, t_start, t_end, &raw, &[]).is_none() {
                continue;
            }
            let (mut ctx, mut times) = (Vec::new(), Vec::new());
            let all_gone = rng.bool(0.1);
            let mut last: f64 = t_start - 0.5;
            for i in found.clone() {
                let c = &chars[i];
                if all_gone || rng.bool(0.15) {
                    continue;
                }
                last = last.max(c.time_s + rng.range(-0.1, 0.1));
                ctx.push(if rng.bool(0.15) {
                    *rng.pick(&alphabet)
                } else {
                    c.token
                });
                times.push(last);
                while rng.bool(0.15) {
                    last += rng.range(0.0, 2.0);
                    ctx.push(if rng.bool(0.4) {
                        SPACE
                    } else {
                        *rng.pick(&alphabet)
                    });
                    times.push(last);
                }
            }
            if rng.bool(0.3) {
                times.clear();
            }
            let parts = divide(&chars, &begins, (t_start, t_end), &raw, &ctx, &times);
            let inside = found
                .clone()
                .skip_while(|&i| chars[i].token == SPACE)
                .skip(1);
            let has_row = inside.into_iter().any(|i| begins[i]);
            let Some(parts) = parts else {
                assert!(!has_row, "seed {seed}");
                kept += 1;
                continue;
            };
            assert!(has_row && parts.len() > 1, "seed {seed}");
            divided += 1;
            let (mut raw_of_parts, mut ctx_of_parts, mut revs) =
                (Vec::new(), Vec::new(), Vec::new());
            for p in &parts {
                let (raw, ctx) = (&raw[p.raw.clone()], &ctx[p.ctx.clone()]);
                raw_of_parts.extend(letters(raw));
                ctx_of_parts.extend(letters(ctx));
                moved += usize::from(p.moved);
                assert!(!p.moved || letters(ctx).is_empty(), "seed {seed}");
                let here = stretch(&chars, p.t_start, p.t_end);
                let own = here.clone().filter(|&i| chars[i].token != SPACE);
                assert!(own.skip(1).all(|i| !begins[i]), "seed {seed}");
                assert!(
                    place(&chars, p.t_start, p.t_end, raw, ctx).is_some(),
                    "seed {seed}"
                );
                revs.push((p.t_start, p.t_end, decode(raw), ctx.to_vec()));
            }
            assert_eq!(raw_of_parts, letters(&raw), "seed {seed}");
            assert_eq!(ctx_of_parts, letters(&ctx), "seed {seed}");
            assert!(parts.windows(2).all(|w| w[0].t_end < w[1].t_start
                && w[0].ctx.end <= w[1].ctx.start
                && w[0].raw.end <= w[1].raw.start));
            let out = |t_start, t_end, raw: String, ctx_tokens: Vec<u8>| RevOut {
                t_start,
                t_end,
                raw,
                ctx: decode(&ctx_tokens),
                alternatives: Vec::new(),
                ctx_tokens,
            };
            let whole = out(t_start, t_end, decode(&raw), ctx.clone());
            let revs: Vec<RevOut> = revs.into_iter().map(|r| out(r.0, r.1, r.2, r.3)).collect();
            let revs: Vec<&RevOut> = revs.iter().collect();
            assert_eq!(
                letters(&revised_tokens(&chars, &revs)),
                letters(&revised_tokens(&chars, &[&whole])),
                "seed {seed}"
            );
        }
        assert!(
            divided > 500 && moved > 50 && kept > 500,
            "{divided} {moved} {kept}"
        );
    }
}
