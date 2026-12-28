//! `cw-cli selftest`: one command to check that the program works (Q4).

use anyhow::{bail, Result};
use clap::Args;
use cw_core::decoder::{chars_to_string, FeatFrame};
use cw_core::rng::{mix, Rng};
use cw_dsp::channelizer::{Channelizer, Cplx};
use cw_dsp::features::FeatureExtractor;
use cw_engine::{DecoderKind, Engine, EngineConfig, EngineEvent, Mode};
use cw_sim::fading::Fading;
use cw_sim::keying::Fist;
use cw_sim::render::render;
use cw_sim::rx::RxParams;
use cw_sim::scenario::{Scenario, Station};
use cw_sim::tx::TxParams;
use std::path::PathBuf;
use std::time::Instant;

const CHAN_INPUT: &[u8] = include_bytes!("../../../testdata/golden/chan_input_8k.f32");
const CHAN_EXPECTED: &[u8] = include_bytes!("../../../testdata/golden/chan_bb_expected.f32");
const FEAT_EXPECTED: &[u8] = include_bytes!("../../../testdata/golden/feat_v1_expected.f32");

const TEXT: &str = "VVV VVV CQ TEST SP9ABC 5NN 14";
const WANT: &str = "CQ TEST SP9ABC 5NN 14";

/// Arguments of `selftest`.
#[derive(Args)]
pub struct SelftestArgs {
    /// Neural model directory to check (repeatable).
    #[arg(long)]
    model: Vec<PathBuf>,
}

struct Check {
    name: String,
    ok: bool,
    detail: String,
}

fn f32s(bytes: &[u8]) -> Vec<f32> {
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|c| f32::from_le_bytes(*c))
        .collect()
}

fn rng_vectors_ok() -> bool {
    // SplitMix64 from state 0: three consecutive outputs (mix(0), then the same chain)
    let mut st = 0u64;
    let mut sm = [0u64; 3];
    for v in &mut sm {
        *v = mix(st);
        st = st.wrapping_add(0x9E37_79B9_7F4A_7C15);
    }
    let mut r0 = Rng::from_seed(0);
    let mut r = Rng::from_seed(42);
    let mut f = Rng::from_seed(42).fork(7);
    sm == [
        0xE220_A839_7B1D_CDAF,
        0x6E78_9E6A_A1B9_65F4,
        0x06C4_5D18_8009_454F,
    ] && [r0.next_u64(), r0.next_u64(), r0.next_u64()]
        == [
            0x99EC_5F36_CB75_F2B4,
            0xBF6E_1F78_4956_452A,
            0x1A5F_849D_4933_E6E0,
        ]
        && [r.next_u64(), r.next_u64(), r.next_u64()]
            == [
                0x1578_0B2E_0C2E_C716,
                0x6104_D986_6D11_3A7E,
                0xAE17_5332_39E4_99A1,
            ]
        && r.f64().to_bits() == 0.924_692_945_325_387_6_f64.to_bits()
        && f.seed() == 0x6EAB_8625_DF26_8FBC
        && f.next_u64() == 0x03ED_AC21_2096_32E8
        && (Rng::from_seed(1).normal() - (-1.545_222_837_140_294_3)).abs() < 1e-12
}

fn check_rng() -> (bool, String) {
    (rng_vectors_ok(), "SPEC §4 test vectors".to_string())
}

fn check_golden() -> (bool, String) {
    let input = f32s(CHAN_INPUT);
    let want_bb = f32s(CHAN_EXPECTED);
    let want_feat = f32s(FEAT_EXPECTED);
    let mut bb: Vec<Cplx> = Vec::new();
    Channelizer::new(605.0).process(&input, &mut bb);
    let mut max_bb = 0.0f32;
    for (i, b) in bb.iter().enumerate() {
        max_bb = max_bb
            .max((b.0 - want_bb[2 * i]).abs())
            .max((b.1 - want_bb[2 * i + 1]).abs());
    }
    let mut frames: Vec<FeatFrame> = Vec::new();
    FeatureExtractor::new().process(&bb, &mut frames);
    let mut max_feat = 0.0f32;
    for (i, f) in frames.iter().enumerate() {
        for (j, v) in f.iter().enumerate() {
            max_feat = max_feat.max((v - want_feat[i * 23 + j]).abs());
        }
    }
    let ok = bb.len() == 1500 && frames.len() == 735 && max_bb <= 2e-5 && max_feat <= 2e-3;
    (
        ok,
        format!("baseband max err {max_bb:.1e}, features max err {max_feat:.1e}"),
    )
}

fn scenario(text: &str, wpm: f64, snr: f64, min_content_s: f64) -> Scenario {
    Scenario {
        seed: 7,
        lead_in_s: 1.0,
        lead_out_s: 1.5,
        min_content_s,
        primary: Station {
            text: text.into(),
            fist: Fist::machine(wpm),
            tx: TxParams::clean(600.0),
            fading: Fading::None,
        },
        callsigns: vec![],
        snr_db: snr,
        qrm: vec![],
        qrn: vec![],
        carriers: vec![],
        rx: RxParams::default(),
        tune_err_hz: 0.0,
        noise: Default::default(),
    }
}

/// Decode with a fixed channel at 600 Hz; returns (text, seconds spent).
fn run_engine(audio: &[f32], rate: u32) -> Result<(String, f64)> {
    run_engine_with(audio, rate, DecoderKind::Classic)
}

/// Like [`run_engine`] with a chosen decoder.
fn run_engine_with(audio: &[f32], rate: u32, decoder: DecoderKind) -> Result<(String, f64)> {
    let t0 = Instant::now();
    let mut e = Engine::new(EngineConfig {
        rtty: None,
        sample_rate: rate,
        mode: Mode::Fixed { freq_hz: 600.0 },
        decoder,
        afc: true,
        emit_spectrum: false,
        capture_features: false,
        context: None,
    })
    .map_err(|e| anyhow::anyhow!("{e}"))?;
    let mut ev = Vec::new();
    for b in audio.chunks(1024) {
        e.push_audio(b, &mut ev);
    }
    e.finish(&mut ev);
    let chars: Vec<_> = ev
        .into_iter()
        .filter_map(|x| match x {
            EngineEvent::Char { ch, .. } => Some(ch),
            _ => None,
        })
        .collect();
    Ok((chars_to_string(&chars), t0.elapsed().as_secs_f64()))
}

fn check_clean() -> Result<(bool, String)> {
    let (audio, _) = render(&scenario(TEXT, 25.0, 20.0, 0.0));
    let (text, _) = run_engine(&audio, 8000)?;
    Ok((text.contains(WANT), format!("decoded {:?}", text.trim())))
}

/// Loads a model directory and runs the clean scenario through the engine with it.
/// Trained models (`cw-v1-*`) must decode the text; others (e.g. a test model) only have to run.
/// Parity with PyTorch, speed and the corrupted-model test are still to do (T5.5/Q7/Q8).
fn check_model(dir: &std::path::Path) -> Result<(bool, String)> {
    let model = cw_decode::Model::load(dir).map_err(|e| anyhow::anyhow!("cannot load: {e}"))?;
    let name = model.meta().name.clone();
    let (audio, _) = render(&scenario(TEXT, 25.0, 20.0, 0.0));
    let (text, _) = run_engine_with(
        &audio,
        8000,
        DecoderKind::Neural {
            model_dir: dir.to_path_buf(),
        },
    )?;
    let trained = dir
        .file_name()
        .is_some_and(|n| n.to_string_lossy().starts_with("cw-v1-"));
    let ok = !trained || text.contains(WANT);
    // which form of the model the decoders use (SPEC §10; `CW_MODEL_WINDOWED` forces windowed)
    let form = if model.has_stream() {
        "streaming"
    } else {
        "windowed"
    };
    Ok((
        ok,
        format!("model {name} ({form} form), decoded {:?}", text.trim()),
    ))
}

/// Streams that do not begin with a short stretch of noise: the signal already on, a long lead-in,
/// the first seconds cut off. A trained model must decode the callsign in each; a model that only
/// works when the signal starts 0.5-2 s after the start (the first `cw-v1-s`) fails here. Models
/// that are not trained (`cw-v1-*`) only have to run.
fn check_model_start(dir: &std::path::Path) -> Result<(bool, String)> {
    let trained = dir
        .file_name()
        .is_some_and(|n| n.to_string_lossy().starts_with("cw-v1-"));
    let text = format!("{TEXT} {TEXT} {TEXT}");
    let decoder = || DecoderKind::Neural {
        model_dir: dir.to_path_buf(),
    };
    let mut results = Vec::new();
    for (label, lead_in, cut_s) in [
        ("no lead-in", 0.0, 0.0),
        ("12 s lead-in", 12.0, 0.0),
        ("cut 3 s", 1.0, 3.0),
    ] {
        let mut sc = scenario(&text, 25.0, 20.0, 0.0);
        sc.lead_in_s = lead_in;
        let (mut audio, _) = render(&sc);
        audio.drain(..((cut_s * 8000.0) as usize).min(audio.len()));
        let (got, _) = run_engine_with(&audio, 8000, decoder())?;
        results.push((label, got.contains(WANT)));
    }
    let ok = !trained || results.iter().all(|r| r.1);
    let detail = results
        .iter()
        .map(|(l, g)| format!("{l}: {}", if *g { "ok" } else { "nothing decoded" }))
        .collect::<Vec<_>>()
        .join(", ");
    Ok((ok, detail))
}

/// The model's documentation must carry the SHA-256 of `model.onnx`: changing the model without
/// updating the document fails. The document is `CARD.md` (private tree) or, if that is absent,
/// `MODEL.md` (public zip). When both exist, both are checked, so a stale `MODEL.md` cannot ship.
/// Trained models (`cw-v1-*`) must have a document; others may omit it. A document that exists but
/// cannot be read is an error, not "missing".
fn check_card(dir: &std::path::Path) -> Result<(bool, String)> {
    if !dir.is_dir() {
        return Ok((false, format!("{} is not a directory", dir.display())));
    }
    let trained = dir
        .file_name()
        .is_some_and(|n| n.to_string_lossy().starts_with("cw-v1-"));
    let names: Vec<&str> = ["CARD.md", "MODEL.md"]
        .into_iter()
        .filter(|n| dir.join(n).is_file())
        .collect();
    if names.is_empty() {
        return Ok((!trained, "no CARD.md or MODEL.md".to_string()));
    }
    let sum = cw_cli::sha256::sha256_hex(&std::fs::read(dir.join("model.onnx"))?);
    let problems: Vec<String> = names
        .iter()
        .filter_map(|n| card_mismatch(dir, n, &sum).transpose())
        .collect::<Result<_>>()?;
    if problems.is_empty() {
        Ok((
            true,
            format!("{}: SHA-256 {}…", names.join(" and "), &sum[..12]),
        ))
    } else {
        Ok((false, problems.join("; ")))
    }
}

/// Compares the SHA-256 line of one document (`file`, a name in `dir`) with `sum` (the hash of
/// `model.onnx`). Returns `None` when it matches, otherwise the reason it does not.
fn card_mismatch(dir: &std::path::Path, file: &str, sum: &str) -> Result<Option<String>> {
    let text = std::fs::read_to_string(dir.join(file))
        .map_err(|e| anyhow::anyhow!("cannot read {file}: {e}"))?;
    Ok(match card_sha256(&text) {
        Some(l) if l == sum => None,
        Some(l) => Some(format!(
            "{file} lists SHA-256 {}… but model.onnx is {}…",
            &l[..12],
            &sum[..12]
        )),
        None => Some(format!("{file} has no SHA-256 line")),
    })
}

/// The 64-hex-digit value on the first line of a card that mentions SHA-256.
fn card_sha256(card: &str) -> Option<String> {
    let sha_lines: Vec<&str> = card
        .lines()
        .filter(|l| {
            let l = l.to_ascii_lowercase();
            l.contains("sha-256") || l.contains("sha256")
        })
        .collect();
    // a line that names model.onnx wins over other checksums (e.g. of the training data)
    let named = sha_lines.iter().filter(|l| l.contains("model.onnx"));
    named.chain(sha_lines.iter()).find_map(|l| {
        l.split(|c: char| !c.is_ascii_hexdigit())
            .find(|t| t.len() == 64)
            .map(str::to_ascii_lowercase)
    })
}

/// The Rust inference must reproduce the PyTorch outputs stored next to the model.
fn check_parity(dir: &std::path::Path) -> Result<(bool, String)> {
    let model = std::sync::Arc::new(
        cw_decode::Model::load(dir).map_err(|e| anyhow::anyhow!("cannot load: {e}"))?,
    );
    let r = cw_decode::parity_check(dir, model).map_err(|e| anyhow::anyhow!("{e}"))?;
    Ok((
        r.max_abs_diff <= 1e-4,
        format!(
            "{} output frames, max abs diff {:.1e}",
            r.frames, r.max_abs_diff
        ),
    ))
}

fn check_noise() -> Result<(bool, String)> {
    let (audio, _) = render(&scenario("", 20.0, 0.0, 30.0));
    let (text, _) = run_engine(&audio, 8000)?;
    Ok((
        text.is_empty(),
        format!("{} characters from 30 s of noise", text.len()),
    ))
}

fn check_48k() -> Result<(bool, String)> {
    let (a8, _) = render(&scenario(TEXT, 25.0, 20.0, 0.0));
    let mut a48 = Vec::with_capacity(a8.len() * 6);
    for w in a8.windows(2) {
        for k in 0..6 {
            a48.push(w[0] + (w[1] - w[0]) * k as f32 / 6.0);
        }
    }
    let (text, _) = run_engine(&a48, 48000)?;
    Ok((text.contains(WANT), format!("decoded {:?}", text.trim())))
}

fn check_speed() -> Result<(bool, String)> {
    let (audio, labels) = render(&scenario(TEXT, 25.0, 10.0, 30.0));
    let (_, secs) = run_engine(&audio, 8000)?;
    let factor = labels.duration_s / secs.max(1e-9);
    Ok((
        factor >= 20.0,
        format!("{factor:.0}x real time (needs >= 20)"),
    ))
}

fn cpu_name() -> String {
    if let Ok(s) = std::fs::read_to_string("/proc/cpuinfo") {
        if let Some(l) = s.lines().find(|l| l.starts_with("model name")) {
            return l.split(':').nth(1).unwrap_or("").trim().to_string();
        }
    }
    std::env::var("PROCESSOR_IDENTIFIER").unwrap_or_else(|_| "unknown CPU".to_string())
}

/// Run the command.
pub fn run(a: &SelftestArgs) -> Result<()> {
    let mut checks: Vec<Check> = Vec::new();
    let mut add = |name: &str, r: Result<(bool, String)>| {
        let (ok, detail) = r.unwrap_or_else(|e| (false, format!("error: {e}")));
        checks.push(Check {
            name: name.to_string(),
            ok,
            detail,
        });
    };
    add("rng", Ok(check_rng()));
    add("dsp-golden", Ok(check_golden()));
    add("classic-clean", check_clean());
    add("classic-noise", check_noise());
    add("engine-48k", check_48k());
    add("speed", check_speed());
    for m in &a.model {
        add(&format!("model {}", m.display()), check_model(m));
        add(
            &format!("model-start {}", m.display()),
            check_model_start(m),
        );
        add(&format!("model-parity {}", m.display()), check_parity(m));
        add(&format!("model-card {}", m.display()), check_card(m));
    }
    println!("| name | result | details |");
    println!("|---|---|---|");
    for c in &checks {
        println!(
            "| {} | {} | {} |",
            c.name,
            if c.ok { "PASS" } else { "FAIL" },
            c.detail
        );
    }
    println!(
        "\ncw-cli {} (commit {}), {} {}, {}",
        env!("CARGO_PKG_VERSION"),
        option_env!("CW_GIT_COMMIT")
            .filter(|s| !s.is_empty())
            .unwrap_or("unknown"),
        std::env::consts::OS,
        std::env::consts::ARCH,
        cpu_name()
    );
    let failed = checks.iter().filter(|c| !c.ok).count();
    if failed > 0 {
        bail!("selftest: {failed} check(s) FAILED");
    }
    if a.model.is_empty() {
        println!(
            "note: no --model given, the neural decoder was not checked (add --model models/cw-v1-s-v6)"
        );
    }
    println!("selftest: all checks PASS");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tiny() -> std::path::PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/model-tiny")
    }

    #[test]
    fn test_model_loads_and_runs() {
        let (ok, detail) = check_model(&tiny()).unwrap();
        assert!(ok, "{detail}");
        assert!(detail.contains("model tiny"));
    }

    #[test]
    fn parity_passes_for_the_test_model_and_fails_without_data() {
        let (ok, detail) = check_parity(&tiny()).unwrap();
        assert!(ok, "{detail}");
        let d = cw_testkit::temp_dir().join(format!("cw-selftest-par-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        for f in ["model.onnx", "model.json"] {
            std::fs::copy(tiny().join(f), d.join(f)).unwrap();
        }
        assert!(check_parity(&d).is_err()); // parity data missing
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn card_checksum_must_match_the_model() {
        let d = cw_testkit::temp_dir().join(format!("cw-selftest-card-{}", std::process::id()));
        let m = d.join("cw-v1-s");
        std::fs::create_dir_all(&m).unwrap();
        for f in ["model.onnx", "model.json"] {
            std::fs::copy(tiny().join(f), m.join(f)).unwrap();
        }
        // a trained model without a card fails
        assert!(!check_card(&m).unwrap().0);
        let sum = cw_cli::sha256::sha256_hex(&std::fs::read(m.join("model.onnx")).unwrap());
        std::fs::write(
            m.join("CARD.md"),
            format!("# card\n\n- SHA-256 of model.onnx: `{sum}`\n"),
        )
        .unwrap();
        assert!(check_card(&m).unwrap().0);
        // the model changes, the card does not: FAIL
        let mut bytes = std::fs::read(m.join("model.onnx")).unwrap();
        let n = bytes.len();
        bytes[n / 2] ^= 1;
        std::fs::write(m.join("model.onnx"), bytes).unwrap();
        let (ok, detail) = check_card(&m).unwrap();
        assert!(!ok && detail.contains("model.onnx is"), "{detail}");
        // a card without any checksum line fails
        std::fs::write(m.join("CARD.md"), "# card\n").unwrap();
        assert!(!check_card(&m).unwrap().0);
        std::fs::remove_dir_all(&d).ok();
        // a test model needs no card
        assert!(check_card(&tiny()).unwrap().0);
    }

    /// Copies the test model into a fresh directory named `cw-v1-<tag>` (the name decides whether
    /// the model counts as trained) and returns the directory and the SHA-256 of its `model.onnx`.
    fn card_fixture(tag: &str) -> (std::path::PathBuf, std::path::PathBuf, String) {
        let root =
            cw_testkit::temp_dir().join(format!("cw-selftest-doc-{tag}-{}", std::process::id()));
        std::fs::remove_dir_all(&root).ok();
        let m = root.join("cw-v1-s");
        std::fs::create_dir_all(&m).unwrap();
        for f in ["model.onnx", "model.json"] {
            std::fs::copy(tiny().join(f), m.join(f)).unwrap();
        }
        let sum = cw_cli::sha256::sha256_hex(&std::fs::read(m.join("model.onnx")).unwrap());
        (root, m, sum)
    }

    #[test]
    fn model_md_alone_is_checked_when_there_is_no_card() {
        let (root, m, sum) = card_fixture("alone");
        // no document at all: a trained model fails and the detail says what is missing
        let (ok, detail) = check_card(&m).unwrap();
        assert!(!ok && detail == "no CARD.md or MODEL.md", "{detail}");
        // MODEL.md with the right hash passes, and the detail names the file used
        std::fs::write(
            m.join("MODEL.md"),
            format!("# model\n\n## Model file\n\n- SHA-256: `{sum}`\n"),
        )
        .unwrap();
        let (ok, detail) = check_card(&m).unwrap();
        assert!(ok && detail.contains("MODEL.md"), "{detail}");
        // MODEL.md with a wrong hash fails, and the detail names MODEL.md
        let wrong = "0".repeat(64);
        std::fs::write(
            m.join("MODEL.md"),
            format!("# model\n\n- SHA-256: `{wrong}`\n"),
        )
        .unwrap();
        let (ok, detail) = check_card(&m).unwrap();
        assert!(!ok && detail.starts_with("MODEL.md lists"), "{detail}");
        // MODEL.md without any SHA-256 line fails
        std::fs::write(m.join("MODEL.md"), "# model\n").unwrap();
        let (ok, detail) = check_card(&m).unwrap();
        assert!(!ok && detail == "MODEL.md has no SHA-256 line", "{detail}");
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn stale_model_md_fails_even_when_card_md_matches() {
        let (root, m, sum) = card_fixture("both");
        std::fs::write(
            m.join("CARD.md"),
            format!("# card\n\n- SHA-256 of model.onnx: `{sum}`\n"),
        )
        .unwrap();
        let wrong = "1".repeat(64);
        std::fs::write(
            m.join("MODEL.md"),
            format!("# model\n\n- SHA-256: `{wrong}`\n"),
        )
        .unwrap();
        let (ok, detail) = check_card(&m).unwrap();
        assert!(!ok, "{detail}");
        assert!(
            detail.contains("MODEL.md lists") && !detail.contains("CARD.md"),
            "{detail}"
        );
        // once MODEL.md is brought up to date, both documents pass
        std::fs::write(
            m.join("MODEL.md"),
            format!("# model\n\n- SHA-256: `{sum}`\n"),
        )
        .unwrap();
        let (ok, detail) = check_card(&m).unwrap();
        assert!(ok && detail.starts_with("CARD.md and MODEL.md"), "{detail}");
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn card_line_parsing() {
        let h = "a".repeat(64);
        assert_eq!(card_sha256(&format!("x\nSHA256: {h}\n")), Some(h.clone()));
        assert_eq!(
            card_sha256(&format!("sha-256 = `{}`", h.to_uppercase())),
            Some(h)
        );
        // the checksum of model.onnx is preferred over another one listed earlier
        let other = "c".repeat(64);
        let card = format!(
            "SHA-256 of the data: {other}\nSHA-256 (model.onnx): {}\n",
            "d".repeat(64)
        );
        assert_eq!(card_sha256(&card), Some("d".repeat(64)));
        assert_eq!(card_sha256("SHA-256: too short"), None);
        assert_eq!(card_sha256(&format!("commit {}", "b".repeat(64))), None);
    }

    #[test]
    fn missing_model_is_an_error() {
        assert!(check_model(std::path::Path::new("no/such/model")).is_err());
    }

    #[test]
    fn untrained_model_named_like_a_trained_one_fails() {
        let d = cw_testkit::temp_dir().join(format!("cw-selftest-{}", std::process::id()));
        let m = d.join("cw-v1-s");
        std::fs::create_dir_all(&m).unwrap();
        for f in ["model.onnx", "model.json"] {
            std::fs::copy(tiny().join(f), m.join(f)).unwrap();
        }
        let (ok, detail) = check_model(&m).unwrap();
        std::fs::remove_dir_all(&d).ok();
        assert!(!ok, "{detail}");
    }

    #[test]
    fn start_check_needs_a_trained_model_to_decode_but_lets_a_test_model_run() {
        let ok = check_model_start(&tiny()).unwrap();
        assert!(ok.0, "{}", ok.1); // `tiny` is not named cw-v1-*: it only has to run
        assert!(
            ok.1.contains("no lead-in")
                && ok.1.contains("12 s lead-in")
                && ok.1.contains("cut 3 s")
        );
        let d = cw_testkit::temp_dir().join(format!("cw-selftest-start-{}", std::process::id()));
        let m = d.join("cw-v1-s");
        std::fs::create_dir_all(&m).unwrap();
        for f in std::fs::read_dir(tiny()).unwrap() {
            let f = f.unwrap();
            std::fs::copy(f.path(), m.join(f.file_name())).unwrap();
        }
        let bad = check_model_start(&m).unwrap(); // random weights under a trained name: fails
        std::fs::remove_dir_all(&d).ok();
        assert!(!bad.0, "{}", bad.1);
    }

    #[test]
    fn rng_vectors_pass() {
        assert!(rng_vectors_ok());
    }

    #[test]
    fn golden_check_passes_and_detects_breakage() {
        assert!(check_golden().0);
        // a broken vector must make the real comparison fail
        let mut want = f32s(CHAN_EXPECTED);
        want[10] += 1e-3;
        let input = f32s(CHAN_INPUT);
        let mut bb: Vec<Cplx> = Vec::new();
        Channelizer::new(605.0).process(&input, &mut bb);
        assert!((bb[5].0 - want[10]).abs() > 2e-5);
    }
}
