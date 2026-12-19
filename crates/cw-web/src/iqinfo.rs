//! The header of an IQ file for the page (T43.2): the page hands over the start of the file, and this module says whether
//! it is an IQ recording and what to show about it. The decision and the texts are those of the program
//! ([`cw_iq::info`]); this is only the shape of the call (bytes in, JSON out).

use cw_iq::info::{probe_reader_as, OpenMode, Probe, HEADER_PROBE_BYTES, PAGE_FRAGMENT_MAX_BYTES};
use std::io::Cursor;

/// The answer for a file of `file_len` bytes whose first bytes are `header` (at most [`HEADER_PROBE_BYTES`] are used), named
/// `name`; `xattr` is the content of its `<file>.xattr` dump if there is one (at most 1 MiB + 1 bytes of it). JSON, see [`Probe`]; the file is cut at the limit of
/// the page ([`PAGE_FRAGMENT_MAX_BYTES`]) and `info.fragment` says so. A size that is not a number is the size of `header`.
/// `as_iq` is "Open as IQ": a file with two channels opens as an IQ recording whatever its marks.
pub fn probe_json(
    header: &[u8],
    file_len: f64,
    name: &str,
    xattr: Option<&[u8]>,
    as_iq: bool,
) -> String {
    let probe = probe_bytes(header, file_len, name, xattr, as_iq);
    serde_json::to_string(&probe).unwrap_or_else(|_| r#"{"kind":"audio"}"#.to_string())
}

/// [`probe_json`] before the text.
pub fn probe_bytes(
    header: &[u8],
    file_len: f64,
    name: &str,
    xattr: Option<&[u8]>,
    as_iq: bool,
) -> Probe {
    let head = &header[..header.len().min(HEADER_PROBE_BYTES as usize)];
    // 2^53 is the most a JavaScript number holds exactly; a larger or odd size is not a file
    let len = if file_len.is_finite()
        && file_len >= head.len() as f64
        && file_len < 9_007_199_254_740_992.0
    {
        file_len as u64
    } else {
        head.len() as u64
    };
    probe_reader_as(
        Cursor::new(head),
        head.len() as u64,
        len,
        name,
        xattr,
        Some(PAGE_FRAGMENT_MAX_BYTES),
        if as_iq {
            OpenMode::AsIq
        } else {
            OpenMode::Auto
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use cw_iq::iqfile::{header_bytes, IqHeader, SampleFormat};

    fn header(rate: u32, format: SampleFormat, frames: u64) -> Vec<u8> {
        header_bytes(
            &IqHeader {
                sample_rate: rate,
                format,
                center_hz: Some(7_048_000.0),
                start_unix: Some(1_795_824_000.0),
            },
            Some(frames),
        )
        .to_vec()
    }

    #[test]
    fn a_header_of_a_large_file_gives_the_fragment_of_the_page() {
        // 1.2 GiB of 24-bit frames; only the header is given
        let frames = (1200u64 << 20) / 6;
        let h = header(96_000, SampleFormat::S24, frames);
        let len = (h.len() as u64 + frames * 6) as f64;
        let json = probe_json(&h, len, "big.wav", None, false);
        let v: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(v["kind"], "iq");
        assert_eq!(v["info"]["sample_rate"], 96_000);
        assert_eq!(v["info"]["size_text"], "1.2 GiB");
        assert_eq!(v["info"]["center_text"], "7048 kHz (40 m)");
        assert_eq!(v["info"]["fragment"]["bytes_text"], "256 MiB");
        assert_eq!(v["info"]["fragment"]["duration_text"], "0:07:46");
    }

    #[test]
    fn audio_refusals_and_odd_sizes() {
        assert_eq!(
            probe_json(b"", 0.0, "a.wav", None, false),
            r#"{"kind":"audio","problem":{"code":"empty"}}"#
        );
        assert_eq!(
            probe_json(b"RIFF....", f64::NAN, "a.wav", None, false),
            r#"{"kind":"audio","problem":{"code":"truncated"}}"#
        );
        let h = header(500, SampleFormat::S24, 100);
        let v: serde_json::Value = serde_json::from_str(&probe_json(
            &h,
            h.len() as f64 + 600.0,
            "a.wav",
            None,
            false,
        ))
        .unwrap();
        assert_eq!(v["kind"], "refused");
        assert_eq!(v["refusal"]["code"], "rate_range");
        // a size that is not a number or not a file: the size of the bytes given
        for bad in [f64::NAN, f64::INFINITY, -5.0, 1e300] {
            let h = header(96_000, SampleFormat::F32, 10);
            let mut all = h.clone();
            all.extend(vec![0u8; 80]);
            let v: serde_json::Value = serde_json::from_str(&probe_json(
                &all,
                bad,
                "20261128T000000Z_7048000_x.wav",
                None,
                false,
            ))
            .unwrap();
            assert_eq!(v["kind"], "iq", "{bad}");
            assert_eq!(v["info"]["frames"], 10, "{bad}");
        }
    }

    #[test]
    fn a_stereo_audio_file_offers_iq_and_can_be_opened_as_iq() {
        // a 16-bit stereo file at 48 kHz without marks: audio with the offer, and IQ when asked
        let h = header(48_000, SampleFormat::S16, 4800);
        let mut all = h.clone();
        all.extend(vec![0u8; 4800 * 4]);
        let plain = |as_iq| {
            serde_json::from_str::<serde_json::Value>(&probe_json(
                &all,
                all.len() as f64,
                "CWSkimmer.wav",
                None,
                as_iq,
            ))
            .unwrap()
        };
        // the header carries a centre frequency here, so it is only the rate that makes it audio
        let v = plain(false);
        assert_eq!(v["kind"], "audio");
        assert_eq!(v["iq_offer"], true);
        let v = plain(true);
        assert_eq!(v["kind"], "iq");
        assert_eq!(v["info"]["sample_rate"], 48_000);
        // this header is the layout of a recorder (a `fmt ` chunk of 40 bytes with a plain PCM code): the program's reader takes
        // it for 16-bit samples (T43.2b review), so there is a way back; a float one is not taken by it (`audio_layout_ok`)
        assert_eq!(v["info"]["audio_offer"], true);
        let float = header(48_000, SampleFormat::F32, 4800);
        let mut all = float.clone();
        all.extend(vec![0u8; 4800 * 8]);
        let v: serde_json::Value = serde_json::from_str(&probe_json(
            &all,
            all.len() as f64,
            "CWSkimmer.wav",
            None,
            true,
        ))
        .unwrap();
        assert_eq!(v["info"]["audio_offer"], false);
    }

    #[test]
    fn hostile_bytes_never_panic() {
        for n in [0usize, 1, 11, 12, 44, 100, 251, 252, 4096] {
            for fill in [0u8, 0xFF, 0x52] {
                let v = vec![fill; n];
                let _ = probe_json(&v, n as f64, "x.wav", None, n % 2 == 0);
                let _ = probe_json(&v, 1e12, "x.wav", Some(b"junk"), true);
            }
        }
        // a real header cut at every length
        let h = header(96_000, SampleFormat::S24, 1000);
        for cut in 0..h.len() {
            let _ = probe_json(&h[..cut], 10_000.0, "x.wav", None, cut % 2 == 0);
        }
    }
}
