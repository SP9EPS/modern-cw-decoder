#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! `cw-cli decode` on IQ recordings: a plain refusal instead of decoding the I channel (T43.1d).

use cw_iq::iqfile::{IqHeader, IqWriter, SampleFormat};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn tmpdir(name: &str) -> PathBuf {
    let d = cw_testkit::temp_dir().join(format!("cw-cli-iq-{}-{name}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn cli(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_cw-cli"))
        .args(args)
        .output()
        .unwrap()
}

fn stderr(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).to_string()
}

/// A short IQ file of `format`; `marked` = with the centre frequency and start time in `auxi`.
fn write_iq(path: &Path, format: SampleFormat, marked: bool, xattr: bool) {
    write_iq_at(path, 96_000, format, marked, xattr);
}

/// As [`write_iq`] at the sample rate `rate`.
fn write_iq_at(path: &Path, rate: u32, format: SampleFormat, marked: bool, xattr: bool) {
    let spec = IqHeader {
        sample_rate: rate,
        format,
        center_hz: marked.then_some(7_048_000.0),
        start_unix: marked.then_some(1_795_000_000.0),
    };
    let mut x = BTreeMap::new();
    if xattr {
        x.insert("frequency".to_string(), "7048000".to_string());
    }
    let mut w = IqWriter::create(path, &spec, x).unwrap();
    let frames: Vec<(f32, f32)> = (0..9_600)
        .map(|i| {
            let p = i as f32 * 0.05;
            (0.3 * p.cos(), 0.3 * p.sin())
        })
        .collect();
    w.write(&frames).unwrap();
    w.finish().unwrap();
}

#[test]
fn an_iq_recording_gets_a_plain_message_in_every_sample_format() {
    let d = tmpdir("marked");
    for (name, format) in [
        ("s16", SampleFormat::S16),
        ("f32", SampleFormat::F32),
        ("s24", SampleFormat::S24),
    ] {
        let p = d.join(format!("{name}.wav"));
        write_iq(&p, format, true, false);
        let o = cli(&["decode", p.to_str().unwrap()]);
        assert!(!o.status.success(), "{name}");
        let e = stderr(&o);
        assert!(e.contains("is an IQ recording"), "{name}: {e}");
        assert!(e.contains("96000 Hz, two channels"), "{name}: {e}");
        assert!(e.contains("above 48 kHz"), "{name}: {e}");
        assert!(e.contains("demodulate"), "{name}: {e}");
        // since T43.2 the message says where an IQ recording can be opened
        assert!(
            e.contains("`cw-app`") && e.contains("web page"),
            "{name}: {e}"
        );
        // the message names no tool of the laboratory
        assert!(!e.contains("cw-lab") && !e.contains("iq scan"), "{e}");
        assert!(!e.contains("unsupported wav format"), "{name}: {e}");
    }
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn the_xattr_file_and_the_pcmrecord_name_mark_an_iq_recording_too() {
    let d = tmpdir("xattr");
    let p = d.join("a.wav");
    write_iq_at(&p, 48_000, SampleFormat::S16, false, true);
    assert!(d.join("a.wav.xattr").exists());
    let o = cli(&["decode", p.to_str().unwrap()]);
    assert!(stderr(&o).contains("`.xattr` file"), "{}", stderr(&o));
    let q = d.join("20261128T000000Z_7048000_linear.wav");
    write_iq_at(&q, 48_000, SampleFormat::F32, false, false);
    let o = cli(&["decode", q.to_str().unwrap()]);
    assert!(!o.status.success());
    assert!(stderr(&o).contains("file name"), "{}", stderr(&o));
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn a_stereo_file_without_marks_is_not_refused_as_iq_but_24_bit_stereo_says_what_it_is() {
    let d = tmpdir("plain");
    // 16-bit stereo without any mark: decoded as before (its left channel), no refusal
    let p = d.join("stereo16.wav");
    write_iq_at(&p, 48_000, SampleFormat::S16, false, false);
    let o = cli(&[
        "decode",
        p.to_str().unwrap(),
        "--freq",
        "700",
        "--mode",
        "fixed",
    ]);
    assert!(o.status.success(), "{}", stderr(&o));
    assert!(!stderr(&o).contains("IQ recording"));
    // 24-bit stereo without marks: nearly always IQ, `decode` does not guess; the message says so
    let q = d.join("stereo24.wav");
    write_iq_at(&q, 48_000, SampleFormat::S24, false, false);
    let o = cli(&["decode", q.to_str().unwrap()]);
    assert!(!o.status.success());
    let e = stderr(&o);
    assert!(e.contains("24-bit stereo file"), "{e}");
    assert!(!e.contains("cw-lab"), "{e}");
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn ordinary_audio_is_untouched() {
    let d = tmpdir("audio");
    let o = cli(&[
        "gen",
        "--out",
        d.to_str().unwrap(),
        "--text",
        "CQ TEST SP9ABC",
        "--wpm",
        "22",
        "--snr",
        "20",
        "--freq",
        "700",
    ]);
    assert!(o.status.success(), "{}", stderr(&o));
    let wav = d.join("clip-000000.wav");
    let o = cli(&[
        "decode",
        wav.to_str().unwrap(),
        "--freq",
        "700",
        "--mode",
        "fixed",
    ]);
    assert!(o.status.success(), "{}", stderr(&o));
    assert!(String::from_utf8_lossy(&o.stdout).contains("CQ TEST SP9ABC"));
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn an_auxi_chunk_alone_does_not_refuse_stereo_audio_up_to_48_khz() {
    let d = tmpdir("auxi");
    for rate in [44_100u32, 48_000] {
        let p = d.join(format!("hdsdr{rate}.wav"));
        write_iq_at(&p, rate, SampleFormat::S16, true, false);
        let o = cli(&[
            "decode",
            p.to_str().unwrap(),
            "--freq",
            "700",
            "--mode",
            "fixed",
        ]);
        assert!(o.status.success(), "{rate}: {}", stderr(&o));
        assert!(!stderr(&o).contains("IQ recording"), "{rate}");
    }
    // above 48 kHz the same file is refused
    let p = d.join("fast.wav");
    write_iq_at(&p, 96_000, SampleFormat::S16, true, false);
    let o = cli(&["decode", p.to_str().unwrap()]);
    assert!(!o.status.success());
    assert!(stderr(&o).contains("is an IQ recording"), "{}", stderr(&o));
    std::fs::remove_dir_all(&d).ok();
}

/// `decode` of a pipe or a FIFO decodes like a regular file: the IQ check must not read the header out of it.
#[cfg(unix)]
#[test]
fn a_fifo_is_decoded_like_a_file() {
    use std::process::Stdio;
    let d = tmpdir("fifo");
    let o = cli(&[
        "gen",
        "--out",
        d.to_str().unwrap(),
        "--text",
        "CQ TEST SP9ABC",
        "--wpm",
        "22",
        "--snr",
        "20",
        "--freq",
        "700",
    ]);
    assert!(o.status.success(), "{}", stderr(&o));
    let wav = d.join("clip-000000.wav");
    let fifo = d.join("pipe.wav");
    assert!(Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .unwrap()
        .success());
    let child = Command::new(env!("CARGO_BIN_EXE_cw-cli"))
        .args([
            "decode",
            fifo.to_str().unwrap(),
            "--freq",
            "700",
            "--mode",
            "fixed",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // the writer opens the FIFO only when the reader does; the bytes arrive once
    let bytes = std::fs::read(&wav).unwrap();
    std::fs::write(&fifo, bytes).unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(String::from_utf8_lossy(&out.stdout).contains("CQ TEST SP9ABC"));
    std::fs::remove_dir_all(&d).ok();
}
