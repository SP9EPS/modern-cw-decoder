//! `cw-app --self-check`: checks the installed package without opening a window.
//!
//! Options: `--models-dir DIR`, `--expect-model NAME` (repeatable), `--settings FILE`, `--out FILE`
//! (the report is also written there: a program built for the Windows GUI subsystem
//! has no console, so a script reads the file and the exit code).

use crate::settings::{exe_dir, settings_path, DecoderChoice, Settings};
use cw_audio::list_input_devices;
use cw_core::decoder::chars_to_string;
use cw_decode::Model;
use cw_engine::{DecoderKind, EngineConfig, EngineEvent, FileSource, Mode, Worker};
use cw_sim::fading::Fading;
use cw_sim::keying::Fist;
use cw_sim::render::render;
use cw_sim::rx::RxParams;
use cw_sim::scenario::{Scenario, Station};
use cw_sim::tx::TxParams;
use std::path::{Path, PathBuf};

const TEXT: &str = "VVV VVV CQ TEST SP9ABC 5NN 14";
const WANT: &str = "CQ TEST SP9ABC 5NN 14";
/// Models with this name prefix are the trained ones and must decode the scenario.
const TRAINED_PREFIX: &str = "cw-v1-";

/// Parsed command line of the self-check.
#[derive(Debug, Default, PartialEq)]
pub struct Options {
    /// Overrides the models directory of the settings.
    pub models_dir: Option<String>,
    /// Models that must be present (and load).
    pub expect: Vec<String>,
    /// Also write the report to this file.
    pub out: Option<PathBuf>,
    /// Settings file to read instead of the standard one.
    pub settings: Option<PathBuf>,
}

/// Parses the arguments after the program name; `--self-check` itself is accepted.
pub fn parse_args(args: &[String]) -> Result<Options, String> {
    let mut o = Options::default();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut value = |name: &str| {
            it.next()
                .cloned()
                .ok_or_else(|| format!("{name} needs a value"))
        };
        match a.as_str() {
            "--self-check" => {}
            "--models-dir" => o.models_dir = Some(value("--models-dir")?),
            "--expect-model" => o.expect.push(value("--expect-model")?),
            "--out" => o.out = Some(PathBuf::from(value("--out")?)),
            "--settings" => o.settings = Some(PathBuf::from(value("--settings")?)),
            other => return Err(format!("unknown option {other}")),
        }
    }
    Ok(o)
}

/// Outcome of the checks: the report and whether all passed.
pub struct Report {
    /// One line per check.
    pub lines: Vec<String>,
    /// False when any check failed.
    pub ok: bool,
}

impl Report {
    fn pass(&mut self, name: &str, detail: &str) {
        self.lines.push(format!("PASS {name}: {detail}"));
    }

    fn info(&mut self, name: &str, detail: &str) {
        self.lines.push(format!("INFO {name}: {detail}"));
    }

    fn fail(&mut self, name: &str, detail: &str) {
        self.ok = false;
        self.lines.push(format!("FAIL {name}: {detail}"));
    }
}

fn scenario() -> Scenario {
    Scenario {
        seed: 1,
        lead_in_s: 1.0,
        lead_out_s: 1.5,
        min_content_s: 0.0,
        primary: Station {
            text: TEXT.into(),
            fist: Fist::machine(25.0),
            tx: TxParams::clean(600.0),
            fading: Fading::None,
        },
        callsigns: vec![],
        snr_db: 20.0,
        qrm: vec![],
        qrn: vec![],
        carriers: vec![],
        rx: RxParams::default(),
        tune_err_hz: 0.0,
        noise: Default::default(),
    }
}

/// Runs the built-in scenario through a `Worker` fed by a `FileSource`.
/// Returns the decoded text, or the errors reported by the engine.
fn decode_scenario(decoder: DecoderKind) -> Result<String, String> {
    let (audio, _) = render(&scenario());
    let cfg = EngineConfig {
        rtty: None,
        sample_rate: 8000,
        mode: Mode::Fixed { freq_hz: 600.0 },
        decoder,
        afc: true,
        emit_spectrum: false,
        capture_features: false,
        context: None,
    };
    let (_worker, rx) = Worker::spawn(cfg, Box::new(FileSource::new(audio, 8000, false)))
        .map_err(|e| e.to_string())?;
    let mut chars = Vec::new();
    let mut errors = Vec::new();
    // the channel closes when the thread ends after the source is exhausted
    for ev in rx.iter() {
        match ev {
            EngineEvent::Char { ch, .. } => chars.push(ch),
            EngineEvent::Error(e) | EngineEvent::DecoderStopped(e) => errors.push(e),
            _ => {}
        }
    }
    if errors.is_empty() {
        Ok(chars_to_string(&chars))
    } else {
        Err(errors.join("; "))
    }
}

/// Model directories (names and paths) below `models_dir`, looked up next to the
/// executable and in the working directory; the first occurrence of a name wins.
fn find_models(models_dir: &str, exe: Option<&Path>, cwd: &Path) -> Vec<(String, PathBuf)> {
    let base = Path::new(models_dir);
    let roots: Vec<PathBuf> = if base.is_absolute() {
        vec![base.to_path_buf()]
    } else {
        exe.into_iter()
            .chain(std::iter::once(cwd))
            .map(|d| d.join(base))
            .collect()
    };
    let mut out: Vec<(String, PathBuf)> = Vec::new();
    for root in roots {
        let Ok(rd) = std::fs::read_dir(&root) else {
            continue;
        };
        let mut dirs: Vec<PathBuf> = rd
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .collect();
        dirs.sort();
        for p in dirs {
            let name = p
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            // a directory with only one of the two files is a broken model, not a stranger
            if (p.join("model.json").exists() || p.join("model.onnx").exists())
                && !out.iter().any(|(n, _)| *n == name)
            {
                out.push((name, p));
            }
        }
    }
    out
}

/// Runs all checks.
pub fn run(o: &Options) -> Report {
    let mut r = Report {
        lines: Vec::new(),
        ok: true,
    };
    // settings (read only; an unreadable file is a warning, the defaults are used)
    let path = o.settings.clone().unwrap_or_else(settings_path);
    let saved = path.is_file();
    let (settings, problem) = Settings::load_checked(&path);
    // models the user's saved settings point to must exist (the window would silently fall
    // back to the classic decoder); without a settings file nothing is expected
    let mut expected: Vec<(String, &str)> =
        o.expect.iter().map(|n| (n.clone(), "expected")).collect();
    if saved && problem.is_none() {
        for field in [&settings.decoder_single, &settings.decoder_multi] {
            if let Some(name) = DecoderChoice::parse(field).and_then(DecoderChoice::model_name) {
                if !expected.iter().any(|(n, _)| n == name) {
                    expected.push((name.to_string(), "selected in the settings"));
                }
            }
        }
    }
    match problem {
        None => r.pass("settings", &format!("read ({})", path.display())),
        Some(e) => r.info("settings", &format!("unusable file, defaults used: {e}")),
    }
    // audio devices: having none is not an error
    match list_input_devices() {
        Ok(d) => r.pass("audio", &format!("{} input device(s)", d.len())),
        Err(e) => r.info("audio", &format!("no device list: {e}")),
    }
    // the classic decoder on the built-in scenario
    match decode_scenario(DecoderKind::Classic) {
        Ok(t) if t.contains(WANT) => r.pass("scenario classic", &format!("decoded {t:?}")),
        Ok(t) => r.fail("scenario classic", &format!("expected {WANT:?}, got {t:?}")),
        Err(e) => r.fail("scenario classic", &e),
    }
    // the callsign book (T24.6): found where the window looks for it?
    let cwd0 = std::env::current_dir().unwrap_or_default();
    let (book, _) = crate::bookinfo::probe(&settings.scp_path, exe_dir().as_deref(), &cwd0);
    r.info("callsign book", &crate::bookinfo::selfcheck_line(&book));
    let (list, _) = crate::bookinfo::probe_active(None, exe_dir().as_deref(), &cwd0);
    r.info(
        "callsigns of ordinary traffic",
        &crate::bookinfo::selfcheck_active(&list),
    );
    // models
    let models_dir = o.models_dir.clone().unwrap_or(settings.models_dir);
    let cwd = std::env::current_dir().unwrap_or_default();
    let found = find_models(&models_dir, exe_dir().as_deref(), &cwd);
    for (want, why) in &expected {
        if !found.iter().any(|(n, _)| n == want) {
            r.fail(
                &format!("model {want}"),
                &format!("{why}, but no directory below {models_dir:?}"),
            );
        }
    }
    if found.is_empty() && expected.is_empty() {
        r.info("models", "no model directories (classic decoder only)");
    }
    for (name, dir) in &found {
        let label = format!("model {name}");
        if let Err(e) = Model::load(dir) {
            r.fail(&label, &format!("cannot load: {e}"));
            continue;
        }
        match decode_scenario(DecoderKind::Neural {
            model_dir: dir.clone(),
        }) {
            Ok(t) if name.starts_with(TRAINED_PREFIX) && !t.contains(WANT) => {
                r.fail(&label, &format!("loaded, but expected {WANT:?}, got {t:?}"))
            }
            Ok(t) => r.pass(&label, &format!("loaded and ran, decoded {t:?}")),
            Err(e) => r.fail(&label, &e),
        }
    }
    r
}

/// Entry point from `main`: prints the report (and writes `--out`), returns the exit code.
pub fn run_from_args(args: &[String]) -> i32 {
    let o = match parse_args(args) {
        Ok(o) => o,
        Err(e) => {
            println!("FAIL arguments: {e}");
            return 1;
        }
    };
    let report = run(&o);
    let mut text = report.lines.join("\n");
    text.push('\n');
    text.push_str(if report.ok {
        "RESULT: ok\n"
    } else {
        "RESULT: FAILED\n"
    });
    print!("{text}");
    if let Some(out) = &o.out {
        if let Err(e) = std::fs::write(out, &text) {
            println!("FAIL report file {}: {e}", out.display());
            return 1;
        }
    }
    i32::from(!report.ok)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| (*x).to_string()).collect()
    }

    #[test]
    fn arguments_are_parsed() {
        let o = parse_args(&s(&[
            "--self-check",
            "--expect-model",
            "cw-v1-s",
            "--expect-model",
            "cw-v1-s-v7",
            "--models-dir",
            "m",
            "--out",
            "r.txt",
            "--settings",
            "s.json",
        ]))
        .unwrap();
        assert_eq!(o.settings, Some(PathBuf::from("s.json")));
        assert_eq!(o.expect, vec!["cw-v1-s", "cw-v1-s-v7"]);
        assert_eq!(o.models_dir.as_deref(), Some("m"));
        assert_eq!(o.out, Some(PathBuf::from("r.txt")));
        assert!(parse_args(&s(&["--self-check", "--bogus"])).is_err());
        assert!(parse_args(&s(&["--out"])).is_err());
    }

    fn tmp(name: &str) -> PathBuf {
        let d = cw_testkit::temp_dir().join(format!("cw-selfcheck-{}-{name}", std::process::id()));
        std::fs::remove_dir_all(&d).ok();
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn clean_package_without_models_passes() {
        let d = tmp("none");
        let r = run(&Options {
            models_dir: Some(d.to_string_lossy().into_owned()),
            // not the settings of whoever runs the tests (they may select a model)
            settings: Some(d.join("absent.json")),
            ..Options::default()
        });
        std::fs::remove_dir_all(&d).ok();
        assert!(r.ok, "{:?}", r.lines);
        assert!(r
            .lines
            .iter()
            .any(|l| l.starts_with("PASS scenario classic")));
        // the state of the callsign book is always reported (T24.6)
        assert!(
            r.lines
                .iter()
                .any(|l| l.starts_with("INFO callsign book: ")),
            "{:?}",
            r.lines
        );
    }

    #[test]
    fn missing_expected_model_fails() {
        let d = tmp("missing");
        let r = run(&Options {
            models_dir: Some(d.to_string_lossy().into_owned()),
            expect: vec!["cw-v1-s".into()],
            ..Options::default()
        });
        std::fs::remove_dir_all(&d).ok();
        assert!(!r.ok);
        assert!(r.lines.iter().any(|l| l.starts_with("FAIL model cw-v1-s")));
    }

    #[test]
    fn broken_model_directory_fails() {
        let d = tmp("broken");
        let m = d.join("cw-v1-s");
        std::fs::create_dir_all(&m).unwrap();
        // a valid model.json, but model.onnx removed from the package
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/model-tiny");
        std::fs::copy(src.join("model.json"), m.join("model.json")).unwrap();
        let r = run(&Options {
            models_dir: Some(d.to_string_lossy().into_owned()),
            expect: vec!["cw-v1-s".into()],
            ..Options::default()
        });
        std::fs::remove_dir_all(&d).ok();
        assert!(!r.ok);
        assert!(
            r.lines.iter().any(|l| l.contains("cannot load")),
            "{:?}",
            r.lines
        );
    }

    #[test]
    fn model_selected_in_the_settings_must_exist() {
        let d = tmp("settings");
        let file = d.join("settings.json");
        std::fs::write(
            &file,
            r#"{"decoder_single": "neural-s", "decoder_multi": "classic"}"#,
        )
        .unwrap();
        let r = run(&Options {
            models_dir: Some(d.to_string_lossy().into_owned()),
            settings: Some(file),
            ..Options::default()
        });
        std::fs::remove_dir_all(&d).ok();
        assert!(!r.ok);
        assert!(
            r.lines
                .iter()
                .any(|l| l.starts_with("FAIL model cw-v1-s-v7") && l.contains("settings")),
            "{:?}",
            r.lines
        );
        // classic everywhere, or no settings file: nothing is expected
        let d = tmp("settings-classic");
        let file = d.join("settings.json");
        std::fs::write(
            &file,
            r#"{"decoder_single": "classic", "decoder_multi": "classic"}"#,
        )
        .unwrap();
        let r = run(&Options {
            models_dir: Some(d.to_string_lossy().into_owned()),
            settings: Some(file),
            ..Options::default()
        });
        assert!(r.ok, "{:?}", r.lines);
        let r = run(&Options {
            models_dir: Some(d.to_string_lossy().into_owned()),
            settings: Some(d.join("absent.json")),
            ..Options::default()
        });
        std::fs::remove_dir_all(&d).ok();
        assert!(r.ok, "{:?}", r.lines);
    }

    #[test]
    fn model_named_like_a_trained_one_must_decode_the_text() {
        let d = tmp("prefix");
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/model-tiny");
        let dst = d.join("cw-v1-s");
        std::fs::create_dir_all(&dst).unwrap();
        for f in ["model.onnx", "model.json"] {
            std::fs::copy(src.join(f), dst.join(f)).unwrap();
        }
        let r = run(&Options {
            models_dir: Some(d.to_string_lossy().into_owned()),
            ..Options::default()
        });
        std::fs::remove_dir_all(&d).ok();
        assert!(!r.ok);
        assert!(
            r.lines.iter().any(|l| l.contains("expected")),
            "{:?}",
            r.lines
        );
    }

    #[test]
    fn tiny_model_loads_and_runs_without_decoding_text() {
        let d = tmp("tiny");
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/model-tiny");
        let dst = d.join("model-tiny");
        std::fs::create_dir_all(&dst).unwrap();
        for f in ["model.onnx", "model.json"] {
            std::fs::copy(src.join(f), dst.join(f)).unwrap();
        }
        let r = run(&Options {
            models_dir: Some(d.to_string_lossy().into_owned()),
            expect: vec!["model-tiny".into()],
            // not the settings of whoever runs the tests (they may select a model)
            settings: Some(d.join("absent.json")),
            ..Options::default()
        });
        std::fs::remove_dir_all(&d).ok();
        assert!(r.ok, "{:?}", r.lines);
        assert!(r
            .lines
            .iter()
            .any(|l| l.starts_with("PASS model model-tiny")));
    }

    #[test]
    fn report_file_and_exit_code() {
        let d = tmp("out");
        let out = d.join("report.txt");
        let code = run_from_args(&s(&[
            "--self-check",
            "--settings",
            &d.join("absent.json").to_string_lossy(),
            "--models-dir",
            &d.to_string_lossy(),
            "--out",
            &out.to_string_lossy(),
        ]));
        let text = std::fs::read_to_string(&out).unwrap();
        std::fs::remove_dir_all(&d).ok();
        assert_eq!(code, 0);
        assert!(text.contains("RESULT: ok"));
        assert_eq!(run_from_args(&s(&["--self-check", "--nope"])), 1);
    }
}
