//! "Replay of the DX" (FUNC5.4, FUNC5.5), the part that both editions share: the films of the contacts of a session with their sound. What is in
//! a film is worked out by `cw_lang::replay`; here are the sound of the session ([`FilmSound`]) and the reader of its events ([`FilmDesk`]) with
//! a search for the callsign of its own: the alarm leaves out what is decoded while the operator transmits with half a second to spare, and so
//! the last letter of a DX that is answered at once.

use crate::EngineEvent;
use cw_dsp::resample::Resampler;
use cw_lang::owncall::{OwnCallConfig, OwnCallHit, OwnCallMatcher};
use cw_lang::replay::{Recorder, Script};
use cw_lang::txgate::TxGate;
use cw_lang::wf_letters::Stamp;
use cw_lang::CallBook;
use serde::Serialize;
use std::collections::{BTreeSet, VecDeque};

/// The rate of the sound of a film, Hz.
pub const RATE: u32 = 8000;
/// The sound kept, seconds (as the letters of the recorder and the buffer of the monitor).
const KEEP_S: usize = 300;

/// The last five minutes of the input of a session at [`RATE`], while a callsign is set.
pub struct FilmSound {
    resampler: Option<Resampler>,
    kept: VecDeque<i16>,
    on: bool,
    /// The stream time of the first sample kept since the last start, and how many have gone since.
    base_s: f64,
    gone: usize,
    /// The stream time of the first sample of the input, its rate, and the samples of it that came: the clock of the engine goes in steps
    /// of a spectrum, a few ms behind.
    start_s: f64,
    rate: u32,
    came: u64,
    block: Vec<f32>,
}

impl FilmSound {
    /// Of an input with the rate `rate` that begins at the stream time `start_s`. Nothing is kept until [`FilmSound::restart`].
    pub fn new(rate: u32, start_s: f64) -> Self {
        FilmSound {
            resampler: Resampler::new(rate).ok(),
            kept: VecDeque::new(),
            on: false,
            base_s: start_s,
            gone: 0,
            start_s,
            rate: rate.max(1),
            came: 0,
            block: Vec::new(),
        }
    }

    /// The input begins at the stream time `start_s` (known only when its session has started).
    pub fn start_at(&mut self, start_s: f64) {
        self.base_s += start_s - self.start_s;
        self.start_s = start_s;
    }

    /// Forgets the sound and keeps (`on`) or does not keep what comes from now on.
    pub fn restart(&mut self, on: bool) {
        self.on = on && self.resampler.is_some();
        self.kept = VecDeque::new();
        self.gone = 0;
        self.base_s = self.start_s + self.came as f64 / f64::from(self.rate);
    }

    /// A block of the input.
    pub fn push(&mut self, audio: &[f32]) {
        self.came += audio.len() as u64;
        let (true, Some(resampler)) = (self.on, &mut self.resampler) else {
            return;
        };
        self.block.clear();
        resampler.process(audio, &mut self.block);
        let clean = |x: &f32| if x.is_finite() { *x } else { 0.0 };
        self.kept.extend(
            self.block
                .iter()
                .map(|x| (clean(x).clamp(-1.0, 1.0) * 32767.0) as i16),
        );
        let over = self.kept.len().saturating_sub(KEEP_S * RATE as usize);
        self.kept.drain(..over);
        self.gone += over;
    }

    /// The stream time of the oldest sound kept.
    pub fn oldest_s(&self) -> f64 {
        self.base_s + self.gone as f64 / f64::from(RATE)
    }

    /// The sound of the pieces of `script`, one after another; `None` when no sound came (the played results of an IQ file).
    pub fn cut(&self, script: &Script) -> Option<Vec<i16>> {
        if self.kept.is_empty() {
            return None;
        }
        let at = |t: f64| ((t - self.oldest_s()) * f64::from(RATE)).round() as i64;
        let sample = |i: i64| usize::try_from(i).ok().and_then(|i| self.kept.get(i));
        let pieces = script.pieces.iter();
        Some(
            pieces
                .flat_map(|&(a, b)| at(a)..at(b))
                // silence past the end of the stream
                .map(|i| sample(i).copied().unwrap_or(0))
                .collect(),
        )
    }
}

/// Reads the events of a session and gives its films.
#[derive(Default)]
pub struct FilmDesk {
    /// How the decoder stamps its letters; `None`: RTTY, which has no films.
    stamp: Option<Stamp>,
    call: String,
    matcher: Option<OwnCallMatcher>,
    recorder: Recorder,
    /// The channels open now, also while there is no callsign: a callsign may be set in the middle of a contact.
    open: BTreeSet<u32>,
}

impl FilmDesk {
    /// A desk that keeps nothing until [`FilmDesk::configure`].
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether [`FilmDesk::configure`] with these would start the letters over: the films made so far are to be taken before
    /// ([`FilmDesk::finish`]), or a contact that has just ended would lose its own.
    pub fn changes(&self, call: &str, stamp: Option<Stamp>) -> bool {
        call.trim().to_uppercase() != self.call || stamp != self.stamp
    }

    /// The callsign of the films, in capitals.
    pub fn call(&self) -> &str {
        &self.call
    }

    /// The operator's callsign (empty: no films) and how the decoder stamps its letters (`None`: no films). True when that changed: the
    /// letters start over, and so must the sound ([`FilmSound::restart`] with [`FilmDesk::is_on`]).
    pub fn configure(&mut self, call: &str, stamp: Option<Stamp>, book: Option<&CallBook>) -> bool {
        if !self.changes(call, stamp) {
            return false;
        }
        let call = call.trim().to_uppercase();
        self.matcher = match stamp {
            Some(_) => OwnCallMatcher::new(OwnCallConfig::with_call(&call), book).ok(),
            None => None,
        };
        self.call = call;
        self.stamp = stamp;
        self.recorder.clear();
        if let Some(stamp) = stamp {
            for &channel in &self.open {
                self.recorder.on_opened(channel, stamp);
            }
        }
        true
    }

    /// Whether there can be films: a callsign is set and the decoder reads CW.
    pub fn is_on(&self) -> bool {
        self.matcher.is_some()
    }

    /// An event of the engine; `hz` gives the tone of a channel.
    pub fn event(&mut self, e: &EngineEvent, hz: impl Fn(u32) -> f64) {
        match e {
            EngineEvent::ChannelOpened { channel, .. } => {
                self.open.insert(*channel);
            }
            EngineEvent::ChannelClosed { channel, .. } => {
                self.open.remove(channel);
            }
            _ => {}
        }
        let (Some(matcher), Some(stamp)) = (&mut self.matcher, self.stamp) else {
            return;
        };
        let hit = match e {
            EngineEvent::ChannelOpened { channel, .. } => {
                self.recorder.on_opened(*channel, stamp);
                None
            }
            EngineEvent::Char { channel, ch } => {
                self.recorder.on_char(*channel, ch, hz(*channel));
                matcher.push(*channel, ch)
            }
            EngineEvent::ChannelClosed { channel, .. } => {
                let hit = matcher.channel_closed(*channel);
                self.recorder.on_closed(*channel);
                hit
            }
            _ => None,
        };
        self.hit(hit, hz);
    }

    fn hit(&mut self, hit: Option<OwnCallHit>, hz: impl Fn(u32) -> f64) {
        if let Some(h) = hit {
            let tone = hz(h.channel);
            self.recorder.on_call(h, tone);
        }
    }

    /// The clock of the stream; gives the films of the contacts that are over, each once. `oldest_s` is [`FilmSound::oldest_s`].
    pub fn tick(
        &mut self,
        now_s: f64,
        oldest_s: f64,
        tx: &TxGate,
        hz: impl Fn(u32) -> f64,
    ) -> Vec<Script> {
        let Some(matcher) = &mut self.matcher else {
            return Vec::new();
        };
        let hit = matcher.tick(now_s);
        self.hit(hit, hz);
        self.recorder.poll(&self.call, tx, oldest_s, now_s)
    }

    /// The stream has ended: the films not given out yet, also of a contact that was still going on.
    pub fn finish(&mut self, now_s: f64, oldest_s: f64, tx: &TxGate) -> Vec<Script> {
        self.recorder.finish(&self.call, tx, oldest_s, now_s)
    }

    /// The film of the latest contact as it is now, also while it is going on.
    pub fn latest(&self, now_s: f64, oldest_s: f64, tx: &TxGate) -> Option<Script> {
        self.recorder.latest(&self.call, tx, oldest_s, now_s)
    }
}

/// The page of a film (made by `tools/web/film-file.mjs`), with [`MARK`] where the film goes.
const TEMPLATE: &str = include_str!("../assets/film.html");
const MARK: &str = "@FILM@";

/// What the program knows of a contact beside its film.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct FilmFacts {
    /// The language of the texts (`pl`); an unknown one is English.
    pub lang: String,
    /// The operator's callsign.
    pub me: String,
    /// The callsign of the DX, or empty.
    pub dx: String,
    /// The band (`20 m`), or empty.
    pub band: String,
    /// The date (`2026-12-23 17:42 UTC`), or empty.
    pub when: String,
    /// The contact was still going on: the film says that it is not complete.
    pub partial: bool,
}

/// The HTML file of a film: one page that plays and saves it, from the disk and without the network (FUNC5.5). `font` holds the letters of a
/// language that a computer may not have. The callsigns and the letters come from the air: they go in as JSON without `<`, `>` and `&`, so
/// that no text can end the block they are in, and the rule of the page runs its own script only.
pub fn film_file(facts: &FilmFacts, script: &Script, sound: &[i16], font: Option<&[u8]>) -> String {
    #[derive(Serialize)]
    struct Out<'a> {
        #[serde(flatten)]
        facts: &'a FilmFacts,
        cuts: Vec<f64>,
        script: &'a Script,
        sound: String,
        font: Option<String>,
    }
    let bytes: Vec<u8> = sound.iter().flat_map(|x| x.to_le_bytes()).collect();
    let json = serde_json::to_string(&Out {
        facts,
        cuts: script.cuts(),
        script,
        sound: base64(&bytes),
        font: font.map(base64),
    })
    // plain structures of numbers and texts: they always serialize
    .unwrap_or_default()
    .replace('<', "\\u003c")
    .replace('>', "\\u003e")
    .replace('&', "\\u0026");
    TEMPLATE.replacen(MARK, &json, 1)
}

/// Base64 with padding (RFC 4648).
fn base64(bytes: &[u8]) -> String {
    const SET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for c in bytes.chunks(3) {
        let at = |i: usize| u32::from(c.get(i).copied().unwrap_or(0));
        let n = at(0) << 16 | at(1) << 8 | at(2);
        for k in 0..4 {
            let digit = SET[(n >> (18 - 6 * k)) as usize & 63];
            out.push(if k > c.len() { '=' } else { char::from(digit) });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_is_the_one_of_the_standard() {
        for (a, b) in [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foobar", "Zm9vYmFy"),
        ] {
            assert_eq!(base64(a.as_bytes()), b);
        }
        assert_eq!(base64(&[0xff, 0xef, 0xbe]), "/+++");
    }

    #[test]
    fn a_text_from_the_air_cannot_leave_its_block() {
        let evil = "</script><script>alert(1)</script><!--&@FILM@";
        let facts = FilmFacts {
            lang: "pl".into(),
            me: evil.into(),
            dx: evil.into(),
            ..FilmFacts::default()
        };
        let clean = film_file(&FilmFacts::default(), &Script::default(), &[1, -1], None);
        let html = film_file(&facts, &Script::default(), &[1, -1], Some(b"font"));
        assert_eq!(html.matches('<').count(), clean.matches('<').count());
        assert_eq!(html.matches('>').count(), clean.matches('>').count());
        let block = html.split("id=\"film\">").nth(1).unwrap_or_default();
        let json = block.split("</script>").next().unwrap_or_default();
        let v: serde_json::Value = serde_json::from_str(json).unwrap_or_default();
        assert_eq!(v["me"], evil);
        assert_eq!(
            (&v["sound"], &v["font"]),
            (&"AQD//w==".into(), &"Zm9udA==".into())
        );
    }

    #[test]
    fn the_sound_is_kept_from_the_restart_on_and_five_minutes_of_it() {
        let mut s = FilmSound::new(RATE, 100.0);
        s.push(&[0.5; 8000]);
        assert!((s.oldest_s() - 100.0).abs() < 1e-9);
        s.start_at(50.0);
        assert!((s.oldest_s() - 50.0).abs() < 1e-9);
        s.start_at(100.0);
        let script = |a: f64, b: f64| Script {
            pieces: vec![(a, b)],
            ..Script::default()
        };
        assert!(s.cut(&script(100.0, 100.5)).is_none(), "nothing kept yet");
        s.restart(true);
        s.push(&[0.25; 8000]);
        assert!((s.oldest_s() - 101.0).abs() < 1e-9);
        let cut = s.cut(&script(101.5, 102.5)).unwrap_or_default();
        assert_eq!(cut.len(), 8000);
        assert!(cut[100] > 8000 && cut[7999] == 0, "silence past the end");
        for _ in 0..310 {
            s.push(&[0.0; 8000]);
        }
        assert!((s.oldest_s() - 112.0).abs() < 1e-9);
        s.push(&[f32::NAN; 10]);
        s.restart(false);
        s.push(&[0.5; 8000]);
        assert!(s.cut(&script(101.5, 102.5)).is_none());
    }

    #[test]
    fn a_desk_says_when_the_sound_must_start_over() {
        let mut d = FilmDesk::new();
        assert!(!d.is_on());
        assert!(d.configure(" sp9qso ", Some(Stamp::Start), None) && d.is_on());
        assert!(!d.configure("SP9QSO", Some(Stamp::Start), None));
        assert!(d.configure("SP9QSO", None, None) && !d.is_on(), "RTTY");
        assert!(d.configure("", Some(Stamp::Start), None) && !d.is_on());
        assert!(d.latest(10.0, 0.0, &TxGate::new()).is_none());
        assert!(d.finish(10.0, 0.0, &TxGate::new()).is_empty());
    }
}
