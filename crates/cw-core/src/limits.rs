//! Limits on data read from outside (files, bytes from the page) and helpers that enforce them.
//!
//! Every limit is generous: it exists so that a hostile or broken file cannot make the program
//! allocate without bound, never to reject a real file. The values were approved on
//! 2026-11-23.

use std::io::{Error, ErrorKind, Read, Result};
use std::path::Path;

/// Largest text/JSON/data file read whole into memory: 512 MiB. The biggest real inputs are
/// `MASTER.SCP` (0.4 MB), `cty.dat` (0.1 MB), n-gram models and event journals of a long
/// session (tens of MB); 512 MiB leaves a wide margin.
pub const MAX_TEXT_FILE_BYTES: u64 = 512 * 1024 * 1024;

/// Largest list of callsigns with weights (`active-calls.txt`, T67.68): 4 MiB. The real one has 0.6 MB.
pub const MAX_ACTIVE_CALLS_BYTES: u64 = 4 * 1024 * 1024;

/// Largest model file (`model.onnx`) read into memory: 256 MiB. The small model is 2.3 MB;
/// a medium model is expected to stay below 100 MB.
pub const MAX_MODEL_FILE_BYTES: u64 = 256 * 1024 * 1024;

/// Largest number of audio samples (all frames of the left channel) one WAV file may hold when
/// it is read whole into memory: 2^29 (about 3 hours at 48 kHz, 2 GiB of `f32`).
pub const MAX_WAV_SAMPLES_IN_MEMORY: u64 = 1 << 29;

/// Input sample rates the DSP takes (SPEC §6): the list of the resampler, the sound card capture and the audio file readers
/// (one list, so that "Open as audio" is offered only for a rate that plays).
pub const AUDIO_SAMPLE_RATES: [u32; 10] = [
    8000, 12000, 16000, 22050, 44100, 48000, 88200, 96000, 176400, 192000,
];

/// Largest settings file of the desktop program read: 16 MiB (a real one has a few kB).
pub const MAX_SETTINGS_BYTES: u64 = 16 * 1024 * 1024;

/// Largest text passed in from the page (SCP list, settings JSON, annotation text): 64 MiB.
pub const MAX_PAGE_TEXT_BYTES: usize = 64 * 1024 * 1024;

/// Reads at most `max` bytes from `r`; more is an error of kind `InvalidData`, so a hostile
/// stream cannot fill memory. The buffer grows with what actually arrives, never from a length
/// announced by the data.
pub fn read_capped<R: Read>(r: R, max: u64) -> Result<Vec<u8>> {
    let mut buf = Vec::new();
    r.take(max.saturating_add(1)).read_to_end(&mut buf)?;
    if buf.len() as u64 > max {
        return Err(Error::new(
            ErrorKind::InvalidData,
            format!("input longer than the limit of {max} bytes"),
        ));
    }
    Ok(buf)
}

/// [`read_capped`] for a file.
pub fn read_file_capped(path: &Path, max: u64) -> Result<Vec<u8>> {
    read_capped(std::fs::File::open(path)?, max)
}

/// Reads a UTF-8 text file of at most `max` bytes (invalid UTF-8 is an `InvalidData` error).
pub fn read_text_capped(path: &Path, max: u64) -> Result<String> {
    String::from_utf8(read_file_capped(path, max)?)
        .map_err(|e| Error::new(ErrorKind::InvalidData, e))
}

/// Reads UTF-8 text of at most `max` bytes from a reader.
pub fn read_string_capped<R: Read>(r: R, max: u64) -> Result<String> {
    String::from_utf8(read_capped(r, max)?).map_err(|e| Error::new(ErrorKind::InvalidData, e))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn within_the_limit_is_read_whole() {
        assert_eq!(read_capped(&b"abc"[..], 3).unwrap(), b"abc");
        assert_eq!(read_capped(&b""[..], 0).unwrap(), b"");
    }

    #[test]
    fn over_the_limit_is_an_error_and_stops_reading() {
        let e = read_capped(std::io::repeat(7), 1000).unwrap_err();
        assert_eq!(e.kind(), ErrorKind::InvalidData);
        assert!(read_capped(&b"abcd"[..], 3).is_err());
    }

    #[test]
    fn invalid_utf8_is_an_error() {
        assert!(read_string_capped(&[0xff, 0xfe][..], 10).is_err());
        assert_eq!(
            read_string_capped("zażółć".as_bytes(), 100).unwrap(),
            "zażółć"
        );
    }

    #[test]
    fn files_and_missing_files() {
        let p = cw_testkit::temp_dir().join(format!("cw-core-limits-{}", std::process::id()));
        std::fs::write(&p, b"hello").unwrap();
        assert_eq!(read_text_capped(&p, 10).unwrap(), "hello");
        assert!(read_text_capped(&p, 4).is_err());
        std::fs::remove_file(&p).ok();
        assert!(read_file_capped(&p, 10).is_err());
    }
}
