//! A library of real band noise (T17.5, T7.2): stretches of recordings without a confirmed
//! signal, listed in an index, that the renderer can use instead of Gaussian noise.

use crate::error::SimError;
use cw_dsp::resample::Resampler;
use cw_dsp::spectrum::{SpectrumAnalyzer, SPEC_BINS, SPEC_BIN_HZ};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

/// Where the noise of a clip comes from.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum NoiseSource {
    /// White Gaussian noise (the default, and what every earlier scenario uses).
    #[default]
    Awgn,
    /// A stretch of a recording of band noise.
    File {
        /// The WAV file.
        path: String,
        /// Start of the stretch in the file, seconds.
        t_start: f64,
        /// End of the stretch, seconds (a longer clip repeats the stretch); `0` = to the end of
        /// the file.
        #[serde(default)]
        t_end: f64,
        /// Lower edge of the band the receiver passed, Hz.
        pass_lo_hz: f64,
        /// Upper edge of that band, Hz.
        pass_hi_hz: f64,
    },
}

impl NoiseSource {
    /// True for [`NoiseSource::Awgn`] (so the default is left out of the JSON).
    pub fn is_awgn(&self) -> bool {
        matches!(self, NoiseSource::Awgn)
    }
}

/// One stretch of a recording without a confirmed signal.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NoiseSegment {
    /// The WAV file.
    pub file: String,
    /// Start, seconds.
    pub t_start: f64,
    /// End, seconds.
    pub t_end: f64,
    /// Lower edge of the passband, Hz.
    pub pass_lo_hz: f64,
    /// Upper edge of the passband, Hz.
    pub pass_hi_hz: f64,
    /// Mean power per spectrum bin in the passband, dB (units of `SpectrumAnalyzer`).
    pub n0_db: f64,
}

/// The index of the library (`noise-index.json`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct NoiseIndex {
    /// The stretches.
    pub segments: Vec<NoiseSegment>,
}

impl NoiseIndex {
    /// Reads an index file.
    pub fn load(path: &Path) -> Result<NoiseIndex, SimError> {
        let text = cw_core::limits::read_text_capped(path, cw_core::limits::MAX_TEXT_FILE_BYTES)
            .map_err(|e| SimError::Invalid(format!("{}: {e}", path.display())))?;
        serde_json::from_str(&text)
            .map_err(|e| SimError::Invalid(format!("{}: {e}", path.display())))
    }

    /// Writes the index.
    pub fn save(&self, path: &Path) -> Result<(), SimError> {
        let text =
            serde_json::to_string_pretty(self).map_err(|e| SimError::Invalid(e.to_string()))?;
        std::fs::write(path, text + "\n")
            .map_err(|e| SimError::Invalid(format!("{}: {e}", path.display())))
    }

    /// Checks that every stretch can be used (T37.2): its file reads as audio and the stretch
    /// holds more than 0.1 s of it inside the file (the same condition as [`file_noise`]), times
    /// and band edges are finite and ordered. A stretch that fails would silently turn into
    /// Gaussian noise when rendered, so a run that is meant to use real noise must stop instead.
    /// The error names the number of bad stretches and the first five.
    pub fn check(&self) -> Result<(), SimError> {
        if self.segments.is_empty() {
            return Err(SimError::Invalid("the noise index has no stretches".into()));
        }
        let mut bad: Vec<String> = Vec::new();
        for (i, s) in self.segments.iter().enumerate() {
            let what = format!("stretch {i} ({}, {}-{} s)", s.file, s.t_start, s.t_end);
            let ordered = s.t_start.is_finite()
                && s.t_end.is_finite()
                && s.t_start >= 0.0
                && s.t_end > s.t_start
                && s.pass_lo_hz.is_finite()
                && s.pass_hi_hz.is_finite()
                && s.pass_hi_hz > s.pass_lo_hz;
            if !ordered {
                bad.push(format!("{what}: times or band edges out of order"));
                continue;
            }
            match cached_8k(&s.file) {
                Err(e) => bad.push(format!("{what}: {e}")),
                Ok(x) => {
                    let a = (s.t_start * 8000.0) as usize;
                    let b = ((s.t_end * 8000.0) as usize).min(x.len());
                    if b <= a + 800 {
                        bad.push(format!(
                            "{what}: the file holds {:.1} s, the stretch has no audio in it",
                            x.len() as f64 / 8000.0
                        ));
                    }
                }
            }
        }
        if bad.is_empty() {
            return Ok(());
        }
        let n = bad.len();
        bad.truncate(5);
        Err(SimError::Invalid(format!(
            "{n} of {} noise stretches cannot be used: {}",
            self.segments.len(),
            bad.join("; ")
        )))
    }

    /// The index at `path`, read once per process; `None` when it cannot be read or is empty.
    pub fn cached(path: &str) -> Option<Arc<NoiseIndex>> {
        static CACHE: OnceLock<Mutex<HashMap<String, Option<Arc<NoiseIndex>>>>> = OnceLock::new();
        let mut m = CACHE.get_or_init(Default::default).lock().ok()?;
        m.entry(path.to_string())
            .or_insert_with(|| {
                NoiseIndex::load(Path::new(path))
                    .ok()
                    .filter(|i| !i.segments.is_empty())
                    .map(Arc::new)
            })
            .clone()
    }
}

/// Reads a WAV file (first channel) as 8 kHz audio.
pub fn read_8k(path: &Path) -> Result<Vec<f32>, SimError> {
    let mut r = hound::WavReader::open(path)?;
    let spec = r.spec();
    if u64::from(r.duration()) > cw_core::limits::MAX_WAV_SAMPLES_IN_MEMORY {
        return Err(SimError::Unsupported(format!(
            "{} frames, more than the limit of {}",
            r.duration(),
            cw_core::limits::MAX_WAV_SAMPLES_IN_MEMORY
        )));
    }
    let ch = usize::from(spec.channels.max(1));
    let x: Vec<f32> = match (spec.sample_format, spec.bits_per_sample) {
        (hound::SampleFormat::Int, 16) => r
            .samples::<i16>()
            .step_by(ch)
            .map(|s| s.map(|v| f32::from(v) / 32768.0))
            .collect::<Result<_, _>>()?,
        (hound::SampleFormat::Float, 32) => {
            r.samples::<f32>().step_by(ch).collect::<Result<_, _>>()?
        }
        (f, b) => return Err(SimError::Unsupported(format!("{f:?} {b}-bit"))),
    };
    if spec.sample_rate == 8000 {
        return Ok(x);
    }
    let mut rs = Resampler::new(spec.sample_rate)
        .map_err(|e| SimError::Unsupported(format!("sample rate {}: {e}", spec.sample_rate)))?;
    let mut out = Vec::new();
    rs.process(&x, &mut out);
    Ok(out)
}

/// The file as 8 kHz audio, read once per process.
pub fn cached_8k(path: &str) -> Result<Arc<Vec<f32>>, SimError> {
    static CACHE: OnceLock<Mutex<HashMap<String, Arc<Vec<f32>>>>> = OnceLock::new();
    let mut m = CACHE
        .get_or_init(Default::default)
        .lock()
        .map_err(|_| SimError::Invalid("noise cache poisoned".into()))?;
    if let Some(x) = m.get(path) {
        return Ok(x.clone());
    }
    let x = Arc::new(read_8k(Path::new(path))?);
    m.insert(path.to_string(), x.clone());
    Ok(x)
}

/// How many rendered clips took their noise from a file in this process (T37.2).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FileNoiseCounts {
    /// Clips whose noise came from the file.
    pub used: u64,
    /// Clips that asked for file noise but got Gaussian noise (unreadable file, empty stretch,
    /// no power around the station).
    pub failed: u64,
}

static FILE_NOISE_USED: AtomicU64 = AtomicU64::new(0);
static FILE_NOISE_FAILED: AtomicU64 = AtomicU64::new(0);

/// Counts one clip that asked for file noise; `ok` = it got it.
pub(crate) fn note_file_noise(ok: bool) {
    let c = if ok {
        &FILE_NOISE_USED
    } else {
        &FILE_NOISE_FAILED
    };
    c.fetch_add(1, Ordering::Relaxed);
}

/// The counts of clips with file noise rendered so far in this process (all threads). They
/// only count: rendering does not depend on them.
pub fn file_noise_counts() -> FileNoiseCounts {
    FileNoiseCounts {
        used: FILE_NOISE_USED.load(Ordering::Relaxed),
        failed: FILE_NOISE_FAILED.load(Ordering::Relaxed),
    }
}

/// Mean spectrum of 8 kHz audio: linear power per bin averaged over all rows (`None` when the
/// audio is shorter than one row).
pub fn mean_spectrum(x: &[f32]) -> Option<Vec<f64>> {
    let mut an = SpectrumAnalyzer::new();
    let mut acc = vec![0.0f64; SPEC_BINS];
    let mut n = 0u64;
    an.process(x, &mut |_, p| {
        for (a, v) in acc.iter_mut().zip(p) {
            *a += f64::from(*v);
        }
        n += 1;
    });
    (n > 0).then(|| acc.into_iter().map(|a| a / n as f64).collect())
}

fn bin_range(lo_hz: f64, hi_hz: f64) -> std::ops::RangeInclusive<usize> {
    let lo = (lo_hz / SPEC_BIN_HZ).ceil().max(0.0) as usize;
    let hi = ((hi_hz / SPEC_BIN_HZ).floor() as usize).min(SPEC_BINS - 1);
    lo..=hi.max(lo)
}

/// Mean power per bin of a spectrum between two frequencies.
pub fn band_power(spec: &[f64], lo_hz: f64, hi_hz: f64) -> f64 {
    let r = bin_range(lo_hz, hi_hz);
    let n = r.clone().count().max(1);
    r.filter_map(|i| spec.get(i)).sum::<f64>() / n as f64
}

/// Mean power per bin that white noise of unit variance gives (the analyzer's own scale),
/// measured once on fixed pseudo-random noise.
pub fn white_bin_power() -> f64 {
    static C: OnceLock<f64> = OnceLock::new();
    *C.get_or_init(|| {
        let mut rng = cw_core::rng::Rng::from_seed(12345);
        let mut x = vec![0.0f32; 8000 * 20];
        crate::noise::add_awgn(&mut x, 1.0, &mut rng);
        mean_spectrum(&x).map_or(1.0, |s| band_power(&s, 300.0, 2700.0))
    })
}

/// `n` samples of file noise from the stretch `[t_start, t_end)` (repeated when the clip is
/// longer), scaled so that its power in `centre_hz ± 150 Hz` equals that of white noise of
/// standard deviation `sigma`. `None` when the file cannot be read or the stretch is empty.
pub fn file_noise(
    path: &str,
    t_start: f64,
    t_end: f64,
    n: usize,
    centre_hz: f64,
    sigma: f64,
) -> Option<Vec<f32>> {
    let x = cached_8k(path).ok()?;
    let a = ((t_start.max(0.0)) * 8000.0) as usize;
    let b = if t_end > t_start {
        ((t_end * 8000.0) as usize).min(x.len())
    } else {
        x.len()
    };
    if b <= a + 800 {
        return None;
    }
    let seg = &x[a..b];
    let mut out: Vec<f32> = (0..n).map(|i| seg[i % seg.len()]).collect();
    let spec = mean_spectrum(&out)?;
    let p = band_power(&spec, centre_hz - 150.0, centre_hz + 150.0);
    if !(p.is_finite() && p > 0.0) {
        return None;
    }
    let sigma_eq = (p / white_bin_power()).sqrt();
    let g = (sigma / sigma_eq) as f32;
    for v in &mut out {
        *v *= g;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cw_core::rng::Rng;

    fn tmp(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("cw-noiselib-{}-{name}", std::process::id()))
    }

    #[test]
    fn awgn_is_the_default_and_stays_out_of_the_json() {
        assert!(NoiseSource::default().is_awgn());
        let f = NoiseSource::File {
            path: "a.wav".into(),
            t_start: 1.0,
            t_end: 0.0,
            pass_lo_hz: 300.0,
            pass_hi_hz: 2700.0,
        };
        assert!(!f.is_awgn());
        let back: NoiseSource = serde_json::from_str(&serde_json::to_string(&f).unwrap()).unwrap();
        assert_eq!(back, f);
        // a file entry written before `t_end` existed still reads
        let old =
            r#"{"File":{"path":"a.wav","t_start":1.0,"pass_lo_hz":300.0,"pass_hi_hz":2700.0}}"#;
        assert!(matches!(
            serde_json::from_str::<NoiseSource>(old).unwrap(),
            NoiseSource::File { t_end, .. } if t_end == 0.0
        ));
    }

    #[test]
    fn white_noise_scales_to_the_requested_sigma() {
        let path = tmp("white.wav");
        let mut x = vec![0.0f32; 8000 * 12];
        crate::noise::add_awgn(&mut x, 0.2, &mut Rng::from_seed(5));
        crate::wav::write_wav_i16(&path, &x, 8000).unwrap();
        let p = path.to_str().unwrap();
        let y = file_noise(p, 0.0, 0.0, 8000 * 5, 600.0, 0.05).unwrap();
        let rms = (y.iter().map(|v| f64::from(*v).powi(2)).sum::<f64>() / y.len() as f64).sqrt();
        assert!((rms / 0.05 - 1.0).abs() < 0.1, "{rms}");
        // a clip longer than the stretch repeats it
        let z = file_noise(p, 2.0, 4.0, 8000 * 5, 600.0, 0.05).unwrap();
        assert_eq!(z.len(), 40_000);
        assert_eq!(z[0], z[16_000]);
        // an empty stretch or a missing file gives nothing
        assert!(file_noise(p, 3.0, 3.01, 100, 600.0, 0.05).is_none());
        assert!(file_noise("/nonexistent.wav", 0.0, 0.0, 100, 600.0, 0.05).is_none());
        std::fs::remove_file(path).ok();
    }

    fn segment(file: &str, t_start: f64, t_end: f64) -> NoiseSegment {
        NoiseSegment {
            file: file.into(),
            t_start,
            t_end,
            pass_lo_hz: 300.0,
            pass_hi_hz: 2700.0,
            n0_db: -50.0,
        }
    }

    #[test]
    fn check_accepts_usable_stretches_and_names_the_bad_ones() {
        let path = tmp("check.wav");
        let mut x = vec![0.0f32; 8000 * 6];
        crate::noise::add_awgn(&mut x, 0.2, &mut Rng::from_seed(9));
        crate::wav::write_wav_i16(&path, &x, 8000).unwrap();
        let p = path.to_str().unwrap();
        let good = NoiseIndex {
            segments: vec![segment(p, 0.0, 6.0), segment(p, 1.0, 3.0)],
        };
        assert!(good.check().is_ok());
        // a missing file, a stretch past the end of the file, reversed times
        let bad = NoiseIndex {
            segments: vec![
                segment(p, 0.0, 6.0),
                segment("/nonexistent/noise.wav", 0.0, 8.0),
                segment(p, 7.0, 9.0),
                segment(p, 3.0, 2.0),
            ],
        };
        let e = bad.check().unwrap_err().to_string();
        assert!(e.contains("3 of 4"), "{e}");
        assert!(e.contains("/nonexistent/noise.wav"), "{e}");
        assert!(e.contains("7-9 s"), "{e}");
        assert!(e.contains("out of order"), "{e}");
        assert!(NoiseIndex::default().check().is_err());
        std::fs::remove_file(path).ok();
    }

    #[test]
    fn file_noise_counts_follow_the_rendered_clips() {
        let before = file_noise_counts();
        note_file_noise(true);
        note_file_noise(false);
        let after = file_noise_counts();
        // other tests may render at the same time: the counts only grow
        assert!(after.used > before.used, "{before:?} {after:?}");
        assert!(after.failed > before.failed, "{before:?} {after:?}");
    }

    #[test]
    fn the_index_round_trips_and_a_missing_one_is_none() {
        let idx = NoiseIndex {
            segments: vec![NoiseSegment {
                file: "a.wav".into(),
                t_start: 2.0,
                t_end: 14.0,
                pass_lo_hz: 300.0,
                pass_hi_hz: 2700.0,
                n0_db: -50.0,
            }],
        };
        let path = tmp("index.json");
        idx.save(&path).unwrap();
        assert_eq!(NoiseIndex::load(&path).unwrap(), idx);
        assert!(NoiseIndex::cached(path.to_str().unwrap()).is_some());
        assert!(NoiseIndex::cached("/nonexistent/index.json").is_none());
        std::fs::remove_file(path).ok();
    }
}
