//! The configuration file `skimmer.toml` (SPEC §32): a small strict reader of the part of TOML the file needs. Anything it
//! does not know is an error with the number of the line, never ignored.

use crate::collect::{corrected_hz, CollectorBand};
use crate::config::{BandConfig, SkimSetConfig, DEFAULT_WORKERS};
use cw_iq::capacity::{local_cores, Budget};
use std::collections::BTreeSet;

/// Longest configuration file read, bytes.
pub const MAX_SETTINGS_BYTES: u64 = 64 * 1024;
/// Most bands in a file.
pub const MAX_BANDS: usize = 32;
/// Most worker threads a file may ask for.
pub const MAX_WORKERS: usize = 64;
/// Largest correction of the frequency, ppm.
pub const MAX_PPM: f64 = 200.0;
/// Where the output goes when the file does not say.
pub const DEFAULT_OUT_DIR: &str = "data/skim";
/// Longest name of a band.
const MAX_NAME: usize = 16;

/// What is wrong with a configuration file.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum SettingsError {
    /// A line cannot be used.
    #[error("line {line}: {what}")]
    Line {
        /// Number of the line, from 1.
        line: usize,
        /// What is wrong with it.
        what: String,
    },
    /// The file as a whole cannot be used.
    #[error("{0}")]
    File(String),
}

/// One `[[band]]` of the file.
#[derive(Clone, Debug, PartialEq)]
pub struct FileBand {
    /// Name, unique: letters, digits, `-` and `_`.
    pub name: String,
    /// Centre of the stream as the source gives it, Hz.
    pub center_hz: f64,
    /// Frames per second.
    pub sample_rate: u32,
    /// True radio frequencies `(lo, hi)` this band decodes, Hz.
    pub owned_hz: Option<(f64, f64)>,
    /// Correction for this band; `None` = the one of the whole receiver.
    pub ppm: Option<f64>,
    /// The source, as `cw-cli sdr --device` takes it (needed to work live).
    pub device: Option<String>,
}

/// A configuration file.
#[derive(Clone, Debug, PartialEq)]
pub struct SkimFile {
    /// Budget of decoders of all bands.
    pub max_tracks: usize,
    /// True for an exclusively RTTY skimmer.
    pub rtty: bool,
    per_band_max: usize,
    /// Threads beside the calling one.
    pub workers: usize,
    /// Weaker tracks are not decoded.
    pub min_snr_db: Option<f64>,
    /// Correction of the whole receiver, ppm ([`corrected_hz`]).
    pub ppm: f64,
    /// Model directory.
    pub model: Option<String>,
    /// Directory of the output files.
    pub out_dir: String,
    /// The bands, in the order of the file.
    pub bands: Vec<FileBand>,
}

enum Value {
    Text(String),
    Integer(i64),
    Float(f64),
    Boolean,
    Pair(f64, f64),
}

impl Value {
    fn kind(&self) -> &'static str {
        match self {
            Value::Text(_) => "a string",
            Value::Integer(_) => "an integer",
            Value::Float(_) => "a number",
            Value::Boolean => "a boolean",
            Value::Pair(..) => "an array",
        }
    }
}

fn number(v: &Value) -> Result<f64, String> {
    match v {
        Value::Integer(i) => Ok(*i as f64),
        Value::Float(f) => Ok(*f),
        o => Err(format!("a number is needed, not {}", o.kind())),
    }
}

fn integer(v: &Value, max: u64) -> Result<u64, String> {
    match v {
        Value::Integer(i) => u64::try_from(*i)
            .ok()
            .filter(|i| *i <= max)
            .ok_or_else(|| format!("{i} is not from 0 to {max}")),
        o => Err(format!("an integer is needed, not {}", o.kind())),
    }
}

fn text(v: Value) -> Result<String, String> {
    match v {
        Value::Text(t) if !t.is_empty() => Ok(t),
        Value::Text(_) => Err("an empty string".into()),
        o => Err(format!("a string is needed, not {}", o.kind())),
    }
}

/// The number written as `s` (TOML: digits with `_` between them, a sign, a fraction, an exponent).
fn parse_number(s: &str) -> Result<Value, String> {
    let bad = || format!("`{s}` is not a value");
    let body = s.strip_prefix(['+', '-']).unwrap_or(s);
    let b = body.as_bytes();
    let underscores_ok = b.iter().enumerate().all(|(i, &c)| {
        c != b'_'
            || (i > 0 && b[i - 1].is_ascii_digit() && b.get(i + 1).is_some_and(u8::is_ascii_digit))
    });
    let shape_ok = body.starts_with(|c: char| c.is_ascii_digit())
        && body
            .bytes()
            .all(|c| c.is_ascii_digit() || matches!(c, b'_' | b'.' | b'e' | b'E' | b'+' | b'-'))
        && !body.ends_with('.')
        && !body.contains(".e")
        && !body.contains(".E")
        && !(b.len() > 1 && b[0] == b'0' && b[1].is_ascii_digit());
    if !(underscores_ok && shape_ok) {
        return Err(bad());
    }
    let plain = s.replace('_', "");
    if body.contains(['.', 'e', 'E']) {
        let f: f64 = plain.parse().map_err(|_| bad())?;
        f.is_finite().then_some(Value::Float(f)).ok_or_else(bad)
    } else {
        plain.parse().map(Value::Integer).map_err(|_| bad())
    }
}

/// A basic string that starts `s`; the rest of the line comes back.
fn parse_string(s: &str) -> Result<(String, &str), String> {
    let mut out = String::new();
    let mut chars = s.char_indices().skip(1);
    while let Some((i, c)) = chars.next() {
        match c {
            '"' => return Ok((out, &s[i + 1..])),
            '\\' => match chars.next() {
                Some((_, e @ ('"' | '\\'))) => out.push(e),
                _ => return Err("only \\\" and \\\\ are known escapes".into()),
            },
            c if c.is_control() => return Err("a control character in a string".into()),
            c => out.push(c),
        }
    }
    Err("a string without its closing quote".into())
}

/// Nothing but space or a comment may follow a value.
fn end_of_line(rest: &str) -> Result<(), String> {
    let rest = rest.trim_start();
    if rest.is_empty() || rest.starts_with('#') {
        Ok(())
    } else {
        Err(format!("unexpected `{}` after the value", rest.trim_end()))
    }
}

fn parse_value(s: &str) -> Result<Value, String> {
    if s.starts_with('"') {
        let (t, rest) = parse_string(s)?;
        end_of_line(rest)?;
        return Ok(Value::Text(t));
    }
    if let Some(body) = s.strip_prefix('[') {
        let Some((inner, rest)) = body.split_once(']') else {
            return Err("an array must close on its line".into());
        };
        end_of_line(rest)?;
        let mut items: Vec<&str> = inner.split(',').map(str::trim).collect();
        if items.last() == Some(&"") {
            items.pop();
        }
        let [a, b] = items[..] else {
            return Err("an array of two numbers is needed".into());
        };
        return Ok(Value::Pair(
            number(&parse_number(a)?)?,
            number(&parse_number(b)?)?,
        ));
    }
    let word = s.split('#').next().unwrap_or_default().trim_end();
    match word {
        "true" | "false" => Ok(Value::Boolean),
        _ => parse_number(word),
    }
}

/// The band being read: what has been given so far.
#[derive(Default)]
struct Draft {
    line: usize,
    name: Option<String>,
    center_hz: Option<f64>,
    sample_rate: Option<u32>,
    owned_hz: Option<(f64, f64)>,
    ppm: Option<f64>,
    device: Option<String>,
}

impl Draft {
    fn set(&mut self, key: &str, v: Value) -> Result<(), String> {
        match key {
            "name" => {
                let n = text(v)?;
                if n.len() > MAX_NAME
                    || !n
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
                {
                    return Err(format!(
                        "a name is 1 to {MAX_NAME} letters, digits, `-` or `_`"
                    ));
                }
                self.name = Some(n);
            }
            "center_hz" => {
                let c = number(&v)?;
                if !(c > 0.0 && c < 1e11) {
                    return Err(format!("centre {c} Hz"));
                }
                self.center_hz = Some(c);
            }
            "sample_rate" => self.sample_rate = Some(integer(&v, u64::from(u32::MAX))? as u32),
            "owned_hz" => match v {
                Value::Pair(lo, hi) => self.owned_hz = Some((lo, hi)),
                o => return Err(format!("[low, high] is needed, not {}", o.kind())),
            },
            "ppm" => self.ppm = Some(ppm(&v)?),
            "device" => self.device = Some(text(v)?),
            _ => return Err(format!("unknown key `{key}` in [[band]]")),
        }
        Ok(())
    }

    fn done(self) -> Result<FileBand, SettingsError> {
        let missing = |what: &str| SettingsError::Line {
            line: self.line,
            what: format!("[[band]] without `{what}`"),
        };
        Ok(FileBand {
            name: self.name.clone().ok_or_else(|| missing("name"))?,
            center_hz: self.center_hz.ok_or_else(|| missing("center_hz"))?,
            sample_rate: self.sample_rate.ok_or_else(|| missing("sample_rate"))?,
            owned_hz: self.owned_hz,
            ppm: self.ppm,
            device: self.device,
        })
    }
}

fn ppm(v: &Value) -> Result<f64, String> {
    let p = number(v)?;
    if p.abs() <= MAX_PPM {
        Ok(p)
    } else {
        Err(format!("ppm {p} is not within ±{MAX_PPM}"))
    }
}

impl SkimFile {
    /// Reads the text of a configuration file.
    pub fn parse(text_of_file: &str) -> Result<SkimFile, SettingsError> {
        Self::parse_for_cores(text_of_file, local_cores())
    }

    fn parse_for_cores(text_of_file: &str, cores: usize) -> Result<SkimFile, SettingsError> {
        let budget = Budget::skimmer(cores);
        if text_of_file.len() as u64 > MAX_SETTINGS_BYTES {
            return Err(SettingsError::File(format!(
                "the file is longer than {MAX_SETTINGS_BYTES} bytes"
            )));
        }
        let mut file = SkimFile {
            max_tracks: budget.default,
            rtty: false,
            per_band_max: if cores >= 8 { 512 } else { budget.max.min(384) },
            workers: cores.saturating_sub(1).clamp(DEFAULT_WORKERS, MAX_WORKERS),
            min_snr_db: None,
            ppm: 0.0,
            model: None,
            out_dir: DEFAULT_OUT_DIR.to_string(),
            bands: Vec::new(),
        };
        let mut band: Option<Draft> = None;
        let mut seen = BTreeSet::new();
        for (i, raw) in text_of_file.lines().enumerate() {
            let line = i + 1;
            let bad = |what: String| SettingsError::Line { line, what };
            let s = raw.trim();
            if s.is_empty() || s.starts_with('#') {
                continue;
            }
            if let Some(rest) = s.strip_prefix('[') {
                let Some(rest) = rest.strip_prefix("[band]]") else {
                    return Err(bad(format!("the only table is [[band]], not `{s}`")));
                };
                end_of_line(rest).map_err(bad)?;
                if let Some(d) = band.take() {
                    file.bands.push(d.done()?);
                }
                if file.bands.len() >= MAX_BANDS {
                    return Err(bad(format!("more than {MAX_BANDS} bands")));
                }
                band = Some(Draft {
                    line,
                    ..Draft::default()
                });
                seen.clear();
                continue;
            }
            let Some((key, value)) = s.split_once('=') else {
                return Err(bad(format!("`{s}` is not `key = value`")));
            };
            let key = key.trim();
            if key.is_empty()
                || !key
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
            {
                return Err(bad(format!("`{key}` is not a key")));
            }
            if !seen.insert(key.to_string()) {
                return Err(bad(format!("`{key}` is given twice")));
            }
            let v = parse_value(value.trim_start()).map_err(bad)?;
            match band.as_mut() {
                Some(d) => d.set(key, v).map_err(bad)?,
                None => file.set(key, v).map_err(bad)?,
            }
        }
        if let Some(d) = band.take() {
            file.bands.push(d.done()?);
        }
        file.max_tracks = file.max_tracks.min(budget.max);
        // names, rates and ranges by the rules of the set
        file.set_config()
            .validate()
            .map_err(|e| SettingsError::File(e.to_string()))?;
        Ok(file)
    }

    fn set(&mut self, key: &str, v: Value) -> Result<(), String> {
        match key {
            "max_tracks" => self.max_tracks = integer(&v, 100_000)? as usize,
            "mode" => {
                self.rtty = match text(v)?.as_str() {
                    "cw" => false,
                    "rtty" => true,
                    _ => return Err("mode must be \"cw\" or \"rtty\"".into()),
                };
            }
            "workers" => self.workers = integer(&v, MAX_WORKERS as u64)? as usize,
            "min_snr_db" => self.min_snr_db = Some(number(&v)?),
            "ppm" => self.ppm = ppm(&v)?,
            "model" => self.model = Some(text(v)?),
            "out_dir" => self.out_dir = text(v)?,
            _ => return Err(format!("unknown key `{key}`")),
        }
        Ok(())
    }

    /// The correction of a band: its own, else the receiver's.
    pub fn ppm_of(&self, band: &FileBand) -> f64 {
        band.ppm.unwrap_or(self.ppm)
    }

    /// The settings of the set, without a context. The owned ranges, given in true frequencies, are turned into the
    /// frequencies of the receiver.
    pub fn set_config(&self) -> SkimSetConfig {
        let bands = self
            .bands
            .iter()
            .map(|b| {
                let scale = corrected_hz(1.0, self.ppm_of(b));
                BandConfig {
                    name: b.name.clone(),
                    center_hz: b.center_hz,
                    sample_rate: b.sample_rate,
                    owned_hz: b.owned_hz.map(|(lo, hi)| (lo / scale, hi / scale)),
                }
            })
            .collect();
        let mut cfg = SkimSetConfig::new(bands);
        cfg.max_tracks = self.max_tracks;
        cfg.workers = self.workers;
        cfg.rtty = self.rtty;
        cfg.per_band_max = Some(self.per_band_max);
        cfg.min_snr_db = self.min_snr_db;
        cfg
    }

    /// The bands of a [`crate::Collector`] for this file.
    pub fn collector_bands(&self) -> Vec<CollectorBand> {
        self.bands
            .iter()
            .map(|b| CollectorBand {
                name: b.name.clone(),
                ppm: self.ppm_of(b),
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: &str = r#"
# a comment
max_tracks = 1_00
workers = 0
min_snr_db = 6.5
ppm = 23.5   # of the receiver
model = "models/x \"y\" \\"
out_dir = "out # not a comment"

[[band]]
name = "20m"
center_hz = 14_030_000
sample_rate = 72000
owned_hz = [14_000_000, 14_060_000.0]
device = "helper:cw-sdr-radiod"

[[band]]  # second
name = "40m"
center_hz = 7.02e6
sample_rate = 48000
ppm = -1
"#;

    #[test]
    fn a_file_is_read_with_its_defaults() {
        let f = SkimFile::parse(GOOD).unwrap();
        assert_eq!((f.max_tracks, f.workers), (100, 0));
        assert_eq!(f.model.as_deref(), Some("models/x \"y\" \\"));
        assert_eq!(f.out_dir, "out # not a comment");
        assert_eq!(f.bands.len(), 2);
        assert!((f.bands[1].center_hz - 7_020_000.0).abs() < 1e-6);
        assert!((f.ppm_of(&f.bands[0]) - 23.5).abs() < 1e-12);
        assert!((f.ppm_of(&f.bands[1]) + 1.0).abs() < 1e-12);
        let c = f.set_config();
        let (lo, hi) = c.bands[0].owned_hz.unwrap();
        assert!((corrected_hz(lo, 23.5) - 14_000_000.0).abs() < 1e-6);
        assert!((corrected_hz(hi, 23.5) - 14_060_000.0).abs() < 1e-6);
        assert_eq!(f.collector_bands()[1].name, "40m");
        let small =
            SkimFile::parse_for_cores("[[band]]\nname=\"a\"\ncenter_hz=1\nsample_rate=16000", 2)
                .unwrap();
        assert_eq!((small.max_tracks, small.workers), (226, DEFAULT_WORKERS));
        assert_eq!(small.out_dir, DEFAULT_OUT_DIR);
        assert!(small.bands[0].device.is_none() && small.bands[0].owned_hz.is_none());
    }

    /// T44.36: the sample is installed beside the recorder, so it does not grow with the machine.
    #[test]
    fn the_sample_keeps_its_budget_on_a_large_machine() {
        let sample = include_str!("../skimmer.toml");
        let f = SkimFile::parse_for_cores(sample, 16).unwrap();
        assert_eq!((f.max_tracks, f.workers), (226, 2));
    }

    #[test]
    fn files_obey_the_machine_ceiling_in_either_emission() {
        let band = "[[band]]\nname = \"a\"\ncenter_hz = 7000000\nsample_rate = 96000\n";
        for (cores, default, max, per_band) in
            [(2, 226, 226, 226), (4, 512, 768, 384), (8, 1024, 1536, 512)]
        {
            let normal = SkimFile::parse_for_cores(band, cores).unwrap();
            assert_eq!(normal.max_tracks, default);
            assert!(!normal.rtty);
            let config = format!("mode = \"rtty\"\nmax_tracks = 1536\n{band}");
            let rtty = SkimFile::parse_for_cores(&config, cores)
                .unwrap()
                .set_config();
            assert!(rtty.rtty);
            assert_eq!(rtty.max_tracks, max);
            assert_eq!(rtty.per_band_max, Some(per_band));
        }
    }

    #[test]
    fn every_mistake_has_its_line() {
        let band = "[[band]]\nname = \"a\"\ncenter_hz = 7000000\nsample_rate = 48000\n";
        let cases: &[(&str, usize, &str)] = &[
            ("colour = 1", 1, "unknown key `colour`"),
            ("workers = 1\nworkers = 2", 2, "twice"),
            ("workers = -1", 1, "from 0"),
            ("workers = 1.5", 1, "integer is needed"),
            ("workers = true", 1, "integer is needed"),
            ("max_tracks = 01", 1, "not a value"),
            ("max_tracks = 1__0", 1, "not a value"),
            ("min_snr_db = inf", 1, "not a value"),
            ("min_snr_db = 1.", 1, "not a value"),
            ("ppm = 500", 1, "within"),
            ("out_dir = out", 1, "not a value"),
            ("out_dir = \"a", 1, "closing quote"),
            ("out_dir = \"a\\n\"", 1, "escapes"),
            ("out_dir = \"a\" b", 1, "unexpected"),
            ("out_dir = \"\"", 1, "empty"),
            ("[band]", 1, "[[band]]"),
            ("[[band]] x", 1, "unexpected"),
            ("just words", 1, "key = value"),
            ("a b = 1", 1, "not a key"),
            ("[[band]]\nname = \"a b\"", 2, "letters"),
            ("[[band]]\nname = \"a\"", 1, "without `center_hz`"),
            ("[[band]]\ngain = 1", 2, "unknown key `gain` in [[band]]"),
            ("[[band]]\nowned_hz = [1]", 2, "two numbers"),
            ("[[band]]\nowned_hz = [1, 2", 2, "close"),
            ("[[band]]\nowned_hz = 5", 2, "[low, high]"),
        ];
        for (text, line, word) in cases {
            match SkimFile::parse(text) {
                Err(SettingsError::Line { line: l, what }) => {
                    assert_eq!(l, *line, "{text}: {what}");
                    assert!(what.contains(word), "{text}: {what}");
                }
                o => panic!("{text}: {o:?}"),
            }
        }
        let whole = |text: String, word: &str| {
            let e = SkimFile::parse(&text).unwrap_err().to_string();
            assert!(e.contains(word), "{e}");
        };
        whole(String::new(), "no bands");
        whole(format!("{band}{band}"), "used twice");
        whole(band.replace("48000", "44100"), "44100");
        whole(format!("{band}owned_hz = [1, 2]"), "owned");
        whole(format!("max_tracks = 0\n{band}"), "decoders");
        whole("#".repeat(70_000), "longer");
        let many: String = (0..MAX_BANDS + 1)
            .map(|i| band.replace("\"a\"", &format!("\"b{i}\"")))
            .collect();
        whole(many, "more than");
    }
}
