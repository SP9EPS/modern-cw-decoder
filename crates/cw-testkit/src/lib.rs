//! Test helpers shared by all crates (use only as a dev-dependency).
//! Test-only code: panics on bad input are intentional.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use cw_core::rng::Rng;
use std::f64::consts::PI;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

const FS: f64 = 8000.0;

/// The folder of the running test for its temporary files: use it in tests instead of `std::env::temp_dir()`. Each test has a folder of
/// its own (its thread has), made at the first call and removed when the thread ends, also when the test fails. A file that several
/// tests share must not be in it, and neither may a thread that the test starts ask for it: that thread gets a folder of its own.
pub fn temp_dir() -> PathBuf {
    thread_local!(static OWN: TempDir = TempDir::new());
    OWN.with(|d| d.0.clone())
}

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> TempDir {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        loop {
            let n = NEXT.fetch_add(1, Ordering::Relaxed);
            let d = std::env::temp_dir().join(format!("cw-test-{}-{n}", std::process::id()));
            // a folder that is there is not ours: a killed run with the same process number left it
            match std::fs::create_dir(&d) {
                Ok(()) => return TempDir(d),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(e) => panic!("temp_dir: cannot make {}: {e}", d.display()),
            }
        }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        // a thread that the test left behind may still write into it for a moment
        for _ in 0..50 {
            match std::fs::remove_dir_all(&self.0) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
                _ => return,
            }
        }
        eprintln!("temp_dir: {} is left behind", self.0.display());
    }
}

/// Sine of given amplitude/frequency at 8 kHz, phase 0.
pub fn tone(freq_hz: f64, amplitude: f64, n: usize) -> Vec<f32> {
    (0..n)
        .map(|i| (amplitude * (2.0 * PI * freq_hz * i as f64 / FS).sin()) as f32)
        .collect()
}

/// White Gaussian noise with std-dev sigma (cw_core Rng).
pub fn noise(sigma: f64, n: usize, seed: u64) -> Vec<f32> {
    let mut r = Rng::from_seed(seed);
    (0..n).map(|_| (sigma * r.normal()) as f32).collect()
}

/// Splits `data` into blocks with the cyclic length pattern [1, 7, 160, 1024, 333].
pub fn blocks(data: &[f32]) -> Vec<&[f32]> {
    const PATTERN: [usize; 5] = [1, 7, 160, 1024, 333];
    let mut out = Vec::new();
    let mut pos = 0;
    let mut k = 0;
    while pos < data.len() {
        let end = (pos + PATTERN[k % PATTERN.len()]).min(data.len());
        out.push(&data[pos..end]);
        pos = end;
        k += 1;
    }
    out
}

/// Random block split: lengths uniform in 1..=max_len.
pub fn random_blocks(data: &[f32], max_len: usize, seed: u64) -> Vec<&[f32]> {
    let mut r = Rng::from_seed(seed);
    let mut out = Vec::new();
    let mut pos = 0;
    while pos < data.len() {
        let len = r.int_range(1, max_len as i64 + 1) as usize;
        let end = (pos + len).min(data.len());
        out.push(&data[pos..end]);
        pos = end;
    }
    out
}

/// Reads a little-endian f32 file from testdata/ (path relative to repo root).
pub fn read_f32(rel_path: &str) -> Vec<f32> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let bytes = std::fs::read(root.join(rel_path)).expect("read_f32: cannot read file");
    assert_eq!(bytes.len() % 4, 0, "read_f32: size not multiple of 4");
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|c| f32::from_le_bytes(*c))
        .collect()
}

/// Root-mean-square value.
pub fn rms(x: &[f32]) -> f64 {
    if x.is_empty() {
        return 0.0;
    }
    (x.iter().map(|&v| f64::from(v) * f64::from(v)).sum::<f64>() / x.len() as f64).sqrt()
}

/// Frequency (Hz) of the largest DFT bin of x (direct DFT is fine; test-only).
pub fn peak_freq(x: &[f32]) -> f64 {
    let n = x.len();
    let mut best = (0usize, -1.0f64);
    for k in 1..n / 2 {
        let w = 2.0 * PI * k as f64 / n as f64;
        let (mut re, mut im) = (0.0, 0.0);
        for (i, &v) in x.iter().enumerate() {
            re += f64::from(v) * (w * i as f64).cos();
            im -= f64::from(v) * (w * i as f64).sin();
        }
        let p = re * re + im * im;
        if p > best.1 {
            best = (k, p);
        }
    }
    best.0 as f64 * FS / n as f64
}

#[cfg(test)]
mod tests {
    use super::*;

    fn concat(b: &[&[f32]]) -> Vec<f32> {
        b.iter().flat_map(|s| s.iter().copied()).collect()
    }

    #[test]
    fn tone_rms_and_freq() {
        let t = tone(700.0, 0.5, 8000);
        assert!((rms(&t) - 0.3536).abs() < 1e-3);
        assert!((peak_freq(&t) - 700.0).abs() < 1.0);
    }

    #[test]
    fn noise_stats_and_determinism() {
        let a = noise(2.0, 20000, 1);
        assert!((rms(&a) - 2.0).abs() < 0.05);
        assert_eq!(a, noise(2.0, 20000, 1));
    }

    #[test]
    fn splitting_roundtrip() {
        let d = noise(1.0, 5000, 3);
        let b = blocks(&d);
        assert_eq!(
            b[..3].iter().map(|s| s.len()).collect::<Vec<_>>(),
            [1, 7, 160]
        );
        assert_eq!(concat(&b), d);
        let r = random_blocks(&d, 50, 4);
        assert!(r.iter().all(|s| !s.is_empty() && s.len() <= 50));
        assert_eq!(concat(&r), d);
    }

    #[test]
    fn a_test_has_its_own_temporary_folder_and_leaves_nothing_also_when_it_fails() {
        let run = |fails: bool| {
            let (tell, told) = std::sync::mpsc::channel();
            let test = std::thread::spawn(move || {
                let d = temp_dir();
                assert_eq!(d, temp_dir(), "one folder for the whole test");
                std::fs::create_dir(d.join("sub")).unwrap();
                std::fs::write(d.join("sub/file"), "x").unwrap();
                tell.send(d).unwrap();
                assert!(!fails, "(the failure that this test wants)");
            });
            let failed = test.join().is_err();
            (told.recv().unwrap(), failed)
        };
        let ((a, a_failed), (b, b_failed)) = (run(false), run(true));
        assert_eq!((a_failed, b_failed), (false, true));
        assert_ne!(a, b);
        assert!(a.starts_with(std::env::temp_dir()) && !a.exists() && !b.exists());
    }

    #[test]
    fn golden_file() {
        assert_eq!(read_f32("testdata/golden/chan_input_8k.f32").len(), 24000);
    }
}

/// Hostile-input generators for parser tests (security tasks S2). All deterministic.
pub mod hostile {
    use cw_core::rng::Rng;

    /// `n` byte strings of random length (0..=`max_len`) with random content.
    pub fn random_bytes(seed: u64, n: usize, max_len: usize) -> Vec<Vec<u8>> {
        let mut r = Rng::from_seed(seed);
        (0..n)
            .map(|_| {
                let len = r.int_range(0, max_len as i64) as usize;
                (0..len).map(|_| (r.next_u64() >> 24) as u8).collect()
            })
            .collect()
    }

    /// `n` copies of `valid` with 1–8 random bytes replaced (finds panics a valid file is one
    /// flipped field away from).
    pub fn mutations(valid: &[u8], seed: u64, n: usize) -> Vec<Vec<u8>> {
        let mut r = Rng::from_seed(seed);
        (0..n)
            .map(|_| {
                let mut v = valid.to_vec();
                if !v.is_empty() {
                    for _ in 0..r.int_range(1, 8) {
                        let i = r.int_range(0, v.len() as i64 - 1) as usize;
                        v[i] = (r.next_u64() >> 24) as u8;
                    }
                }
                v
            })
            .collect()
    }

    /// Prefixes of `valid`: every length up to 64, then about 40 evenly spread ones, and
    /// `len - 1`.
    pub fn truncations(valid: &[u8]) -> Vec<Vec<u8>> {
        let mut cuts: Vec<usize> = (0..valid.len().min(64)).collect();
        let step = (valid.len() / 40).max(1);
        cuts.extend((64..valid.len()).step_by(step));
        cuts.push(valid.len().saturating_sub(1));
        cuts.sort_unstable();
        cuts.dedup();
        cuts.into_iter().map(|c| valid[..c].to_vec()).collect()
    }

    /// `depth` opening brackets: deeply nested JSON that never closes.
    pub fn nested_json(depth: usize) -> String {
        "[".repeat(depth)
    }

    /// Nested objects `{"a":{"a":...1...}}`, closed properly.
    pub fn nested_objects(depth: usize) -> String {
        format!("{}1{}", "{\"a\":".repeat(depth), "}".repeat(depth))
    }

    /// A single line of `n` characters `c` (no newline).
    pub fn long_line(c: char, n: usize) -> String {
        std::iter::repeat_n(c, n).collect()
    }

    /// Byte strings that are not UTF-8.
    pub fn invalid_utf8() -> Vec<Vec<u8>> {
        vec![
            vec![0xff],
            vec![0xc3],
            vec![0xc0, 0x80],
            vec![0xed, 0xa0, 0x80],
            b"{\"a\":\"\xff\"}".to_vec(),
            b"SP1ABC\n\xf0\x28\x8c\x28\n".to_vec(),
        ]
    }

    /// Everything above in one list, for a parser that takes bytes: the caller adds its own
    /// valid sample as `valid`.
    pub fn all_for(valid: &[u8], seed: u64) -> Vec<Vec<u8>> {
        let mut v = vec![Vec::new()];
        v.extend(truncations(valid));
        v.extend(mutations(valid, seed, 300));
        v.extend(random_bytes(seed ^ 1, 300, 600));
        v.extend(invalid_utf8());
        v.push(nested_json(100_000).into_bytes());
        v.push(nested_objects(100_000).into_bytes());
        v.push(long_line('A', 4_000_000).into_bytes());
        v.push(vec![0u8; 100_000]);
        v.push(vec![0xffu8; 100_000]);
        v
    }
}

/// Captures what is written to a named pipe (the stand-in for a serial port in tests: a TNC
/// port must be a device or a pipe, never a plain file, `cw_engine::text_sink::open_tnc_port`).
#[cfg(unix)]
#[derive(Debug)]
pub struct FifoCapture {
    path: PathBuf,
    reader: std::thread::JoinHandle<Vec<u8>>,
}

#[cfg(unix)]
const FIFO_END: &[u8] = b"\0\0end-of-capture\0\0";

#[cfg(unix)]
impl FifoCapture {
    /// Creates the pipe at `path` (with `mkfifo`) and starts reading it. The reader holds the
    /// pipe open for reading and writing, so writers neither block nor see a closed pipe and
    /// may open and close it any number of times.
    pub fn new(path: impl Into<PathBuf>) -> Self {
        use std::io::Read;
        let path = path.into();
        let status = std::process::Command::new("mkfifo")
            .arg(&path)
            .status()
            .unwrap();
        assert!(status.success(), "mkfifo failed");
        let mut f = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&path)
            .unwrap();
        let reader = std::thread::spawn(move || {
            let mut acc = Vec::new();
            let mut buf = [0u8; 4096];
            while !acc.ends_with(FIFO_END) {
                let n = f.read(&mut buf).unwrap();
                assert!(n > 0, "pipe closed");
                acc.extend_from_slice(&buf[..n]);
            }
            acc.truncate(acc.len() - FIFO_END.len());
            acc
        });
        FifoCapture { path, reader }
    }

    /// The path of the pipe.
    pub fn path(&self) -> &std::path::Path {
        &self.path
    }

    /// The path as text, for a port name.
    pub fn name(&self) -> &str {
        self.path.to_str().unwrap()
    }

    /// Everything written to the pipe so far (call after the writers are done).
    pub fn finish(self) -> Vec<u8> {
        use std::io::Write;
        let mut w = std::fs::OpenOptions::new()
            .write(true)
            .open(&self.path)
            .unwrap();
        w.write_all(FIFO_END).unwrap();
        self.reader.join().unwrap()
    }
}

#[cfg(all(test, unix))]
mod fifo_tests {
    use super::*;

    #[test]
    fn fifo_capture_collects_several_opens() {
        let d = std::env::temp_dir().join(format!("cw-testkit-fifo-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let cap = FifoCapture::new(d.join("p"));
        for part in [&b"one"[..], b"two\r\n"] {
            use std::io::Write;
            let mut w = std::fs::OpenOptions::new()
                .write(true)
                .open(cap.path())
                .unwrap();
            w.write_all(part).unwrap();
        }
        assert_eq!(cap.finish(), b"onetwo\r\n");
        std::fs::remove_dir_all(&d).ok();
    }
}
