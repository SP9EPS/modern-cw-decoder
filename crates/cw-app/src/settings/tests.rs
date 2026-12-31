use super::*;

/// What a file written from `s` holds: the stored copy of the active area is up to date.
fn stored(s: &Settings) -> Settings {
    let mut e = s.clone();
    e.sync_workspace_store();
    e
}

fn tmp(name: &str) -> PathBuf {
    let d = cw_testkit::temp_dir().join(format!("cw-settings-{}-{name}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn fake_model(dir: &Path, name: &str) {
    let m = dir.join(name);
    std::fs::create_dir_all(&m).unwrap();
    std::fs::write(m.join("model.onnx"), b"x").unwrap();
    std::fs::write(m.join("model.json"), b"{}").unwrap();
}

#[test]
fn save_then_load_round_trips() {
    let d = tmp("rt");
    let p = d.join("sub/settings.json");
    let s = Settings {
        device: Some("USB Audio".into()),
        mode: "multi".into(),
        target_hz: 745.0,
        max_channels: 5,
        afc: false,
        ..Settings::default()
    };
    s.save(&p).unwrap();
    assert_eq!(Settings::load_checked(&p).0, stored(&s));
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn missing_empty_and_corrupt_files_give_defaults() {
    let d = tmp("bad");
    assert_eq!(
        Settings::load_checked(&d.join("nope.json")).0,
        Settings::default()
    );
    std::fs::write(d.join("empty.json"), "").unwrap();
    assert_eq!(
        Settings::load_checked(&d.join("empty.json")).0,
        Settings::default()
    );
    std::fs::write(d.join("bad.json"), "{ not json").unwrap();
    assert_eq!(
        Settings::load_checked(&d.join("bad.json")).0,
        Settings::default()
    );
    std::fs::write(d.join("type.json"), r#"{"target_hz": "high"}"#).unwrap();
    assert_eq!(
        Settings::load_checked(&d.join("type.json")).0,
        Settings::default()
    );
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn corrupt_file_is_reported_but_missing_or_empty_is_not() {
    let d = tmp("checked");
    assert!(Settings::load_checked(&d.join("none.json")).1.is_none());
    std::fs::write(d.join("e.json"), "  \n").unwrap();
    assert!(Settings::load_checked(&d.join("e.json")).1.is_none());
    std::fs::write(d.join("b.json"), "{ nope").unwrap();
    let (s, err) = Settings::load_checked(&d.join("b.json"));
    assert_eq!(s, Settings::default());
    assert!(err.is_some());
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn out_of_range_values_are_limited() {
    let d = tmp("range");
    std::fs::write(
        d.join("s.json"),
        r#"{"target_hz": 5000.0, "capture_hz": -3.0, "max_channels": 0}"#,
    )
    .unwrap();
    let s = Settings::load_checked(&d.join("s.json")).0;
    assert!((s.target_hz - 3500.0).abs() < 1e-9);
    assert!((s.capture_hz - 10.0).abs() < 1e-9);
    assert_eq!(s.max_channels, 1);
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn save_leaves_no_temporary_file() {
    let d = tmp("tmpfile");
    Settings::default().save(&d.join("s.json")).unwrap();
    assert!(d.join("s.json").exists());
    assert!(!d.join("s.json.tmp").exists());
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn missing_fields_take_defaults() {
    let d = tmp("partial");
    std::fs::write(d.join("s.json"), r#"{"target_hz": 700.0, "afc": false}"#).unwrap();
    let s = Settings::load_checked(&d.join("s.json")).0;
    assert!((s.target_hz - 700.0).abs() < 1e-9);
    assert!(!s.afc);
    assert_eq!(s.decoder_single, "neural-s");
    assert_eq!(s.decoder_multi, "neural-s");
    assert_eq!(s.max_channels, 16);
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn the_old_default_of_eight_channels_becomes_sixteen_once() {
    let d = tmp("channels-default");
    let p = d.join("s.json");
    let load = |text: &str| {
        std::fs::write(&p, text).unwrap();
        Settings::load_checked(&p).0
    };
    let mut s = load(r#"{"max_channels": 8}"#);
    assert_eq!(s.max_channels, 16);
    assert_eq!(load(r#"{"max_channels": 5}"#).max_channels, 5);
    // an 8 chosen after the change stays
    s.max_channels = 8;
    s.save(&p).unwrap();
    assert_eq!(Settings::load_checked(&p).0.max_channels, 8);
    std::fs::remove_dir_all(&d).ok();
}

/// T67.30: a file written while the second opinion was off by default (T67.25) stores that value, though nobody may have chosen it: it goes on
/// once, whatever the revision of the file. One switched off afterwards stays off.
#[test]
fn a_second_opinion_saved_as_off_goes_on_once() {
    let d = tmp("second-default");
    let p = d.join("s.json");
    let load = |text: &str| {
        std::fs::write(&p, text).unwrap();
        Settings::load_checked(&p).0
    };
    for rev in ["", r#""defaults_rev": 1, "#, r#""defaults_rev": 2, "#] {
        for stored in ["true", "false"] {
            let s = load(&format!(r#"{{{rev}"second_opinion": {stored}}}"#));
            assert!(s.second_opinion, "{rev}{stored}");
        }
        assert!(load(&format!(r#"{{{rev}"context": true}}"#)).second_opinion);
    }
    let mut s = load(r#"{"defaults_rev": 2, "max_channels": 8, "second_opinion": false}"#);
    assert_eq!(
        s.max_channels, 8,
        "a default taken over before is left alone"
    );
    // switched off afterwards: it stays off, also after another load and save
    s.second_opinion = false;
    for _ in 0..2 {
        s.save(&p).unwrap();
        s = Settings::load_checked(&p).0;
        assert!(!s.second_opinion);
    }
    assert!(!load(r#"{"defaults_rev": 3, "second_opinion": false}"#).second_opinion);
    // no file: the default
    std::fs::remove_file(&p).unwrap();
    assert!(Settings::load_checked(&p).0.second_opinion);
    std::fs::remove_dir_all(&d).ok();
}

fn repo_root() -> PathBuf {
    PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
}

#[test]
fn the_country_file_is_found_in_the_package_or_the_repository() {
    let root = repo_root();
    let s = Settings {
        context: true,
        lm_path: "models/lm-v1.json".into(),
        ..Settings::default()
    };
    // the repository has no data/cty.dat: the fallback databases/cty.dat
    let c = s.context_config(None, &root).unwrap();
    assert!(c.cty_path.unwrap().ends_with("databases/cty.dat"));
    // the operator's own file wins
    let own = cw_testkit::temp_dir().join(format!("cw-own-cty-{}.dat", std::process::id()));
    std::fs::write(&own, "x").unwrap();
    let s = Settings {
        cty_path: own.to_str().unwrap().into(),
        ..s
    };
    assert_eq!(
        s.context_config(None, &root).unwrap().cty_path,
        Some(own.clone())
    );
    std::fs::remove_file(&own).ok();
}

#[test]
fn a_catalogue_contest_sets_the_exchange_and_an_unknown_one_falls_back() {
    let root = repo_root();
    let cat = load_catalogue(None, &root).unwrap();
    assert!(cat.get("cqww-cw").is_some());
    let s = Settings {
        profile: ProfileChoice::Contest,
        contest_id: "cqww-cw".into(),
        exchange: ExchangeChoice::Serial,
        ..Settings::default()
    };
    let (p, note) = s.context_profile(None, &root);
    assert_eq!(
        p,
        ContextProfile::Contest {
            exchange: ExchangeFormat::RstZone
        }
    );
    assert!(note.is_none());
    // unknown id: the manual choice, and a message
    let s = Settings {
        contest_id: "no-such".into(),
        ..s
    };
    let (p, note) = s.context_profile(None, &root);
    assert_eq!(
        p,
        ContextProfile::Contest {
            exchange: ExchangeFormat::RstSerial
        }
    );
    assert!(note.is_some_and(|n| n.contains("no-such")));
    // empty id = Custom, no message
    let s = Settings {
        contest_id: String::new(),
        ..s
    };
    assert_eq!(s.context_profile(None, &root).1, None);
    // no catalogue anywhere: Custom with a message
    let s = Settings {
        contest_id: "cqww-cw".into(),
        ..s
    };
    let (p, note) = s.context_profile(None, Path::new("/nonexistent"));
    assert_eq!(
        p,
        ContextProfile::Contest {
            exchange: ExchangeFormat::RstSerial
        }
    );
    assert!(note.is_some_and(|n| n.contains("contests.json")));
    // the id is part of the profile key (a change reaches a running engine)
    assert_ne!(
        ProfileKey::of(&s),
        ProfileKey::of(&Settings {
            contest_id: "spdx".into(),
            ..s.clone()
        })
    );
}

#[test]
fn the_language_defaults_to_polish_round_trips_and_bad_values_become_polish() {
    assert_eq!(Settings::default().language, "pl");
    let dir = cw_testkit::temp_dir().join(format!("cw-app-lang-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let s = Settings {
        language: "en".into(),
        ..Settings::default()
    };
    s.save(&dir.join("s.json")).unwrap();
    assert_eq!(Settings::load_checked(&dir.join("s.json")).0.language, "en");
    std::fs::write(dir.join("old.json"), r#"{"tnc_port": "COM7"}"#).unwrap();
    assert_eq!(
        Settings::load_checked(&dir.join("old.json")).0.language,
        "pl"
    );
    std::fs::write(dir.join("bad.json"), r#"{"language": "klingon"}"#).unwrap();
    assert_eq!(
        Settings::load_checked(&dir.join("bad.json")).0.language,
        "pl"
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn session_settings_default_round_trip_and_are_limited() {
    let d = Settings::default();
    assert!(d.session_log && !d.session_audio && d.session_dir.is_empty());
    assert_eq!(d.session_keep_days, 0);
    let dir = cw_testkit::temp_dir().join(format!("cw-app-sess-set-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let s = Settings {
        session_log: false,
        session_audio: true,
        session_dir: "D:\\cw".into(),
        session_keep_days: 30,
        ..Settings::default()
    };
    s.save(&dir.join("s.json")).unwrap();
    let back = Settings::load_checked(&dir.join("s.json")).0;
    assert!(!back.session_log && back.session_audio);
    assert_eq!(
        (back.session_dir.as_str(), back.session_keep_days),
        ("D:\\cw", 30)
    );
    // an old file without the fields loads with the defaults
    std::fs::write(dir.join("old.json"), r#"{"tnc_port": "COM7"}"#).unwrap();
    let old = Settings::load_checked(&dir.join("old.json")).0;
    assert!(old.session_log && !old.session_audio);
    std::fs::write(dir.join("big.json"), r#"{"session_keep_days": 99999}"#).unwrap();
    assert_eq!(
        Settings::load_checked(&dir.join("big.json"))
            .0
            .session_keep_days,
        3650
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn tnc_port_and_contest_id_are_off_by_default_and_round_trip() {
    assert!(Settings::default().tnc_port.is_empty(), "empty = off");
    let d = tmp("tnc");
    let s = Settings {
        tnc_port: "COM16".into(),
        ..Settings::default()
    };
    s.save(&d.join("s.json")).unwrap();
    assert_eq!(
        Settings::load_checked(&d.join("s.json")).0.tnc_port,
        "COM16"
    );
    let s = Settings {
        contest_id: "spdx".into(),
        ..Settings::default()
    };
    s.save(&d.join("s.json")).unwrap();
    assert_eq!(
        Settings::load_checked(&d.join("s.json")).0.contest_id,
        "spdx"
    );
    std::fs::write(d.join("s.json"), r#"{"tnc_port": "  COM7 "}"#).unwrap();
    assert_eq!(Settings::load_checked(&d.join("s.json")).0.tnc_port, "COM7");
    // an older file without the field: off
    std::fs::write(d.join("s.json"), r#"{"target_hz": 700.0}"#).unwrap();
    assert!(Settings::load_checked(&d.join("s.json"))
        .0
        .tnc_port
        .is_empty());
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn display_thresholds_default_and_are_kept_consistent() {
    let s = Settings::default();
    assert_eq!(
        (s.uncertain_below, s.unreadable_below, s.show_unreadable),
        (0.6, 0.3, true)
    );
    let d = tmp("thresholds");
    std::fs::write(
        d.join("s.json"),
        r#"{"uncertain_below": 0.4, "unreadable_below": 0.9, "show_unreadable": false}"#,
    )
    .unwrap();
    let s = Settings::load_checked(&d.join("s.json")).0;
    // "unreadable" can never be above "uncertain"
    assert!((s.unreadable_below - 0.4).abs() < 1e-6 && !s.show_unreadable);
    std::fs::write(
        d.join("t.json"),
        r#"{"uncertain_below": 7.0, "unreadable_below": -1.0}"#,
    )
    .unwrap();
    let s = Settings::load_checked(&d.join("t.json")).0;
    assert_eq!((s.uncertain_below, s.unreadable_below), (1.0, 0.0));
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn the_rtty_receiver_gets_the_callsign_book_whatever_the_context_switch_says() {
    // T52.4: the book alone, found as for the CW context; without it no configuration
    let d = tmp("rtty-book");
    let mut s = Settings {
        context: false,
        ..Settings::default()
    };
    assert!(s.rtty_context_config(None, &d).is_none());
    assert!(s.receiver_context(true, None, &d).is_none());
    std::fs::create_dir_all(d.join("data")).unwrap();
    std::fs::write(d.join("data/MASTER.SCP"), "SP9ABC\n").unwrap();
    let c = s.rtty_context_config(None, &d).unwrap();
    assert_eq!(
        c.scp_path.as_deref(),
        Some(d.join("data/MASTER.SCP").as_path())
    );
    assert!(!c.rolling && !c.memory && c.cty_path.is_none());
    // the receiver decides which configuration the engine gets
    assert_eq!(
        s.receiver_context(true, None, &d).unwrap().scp_path,
        c.scp_path
    );
    assert!(
        s.receiver_context(false, None, &d).is_none(),
        "the CW context is off"
    );
    s.rtty_enabled = true;
    assert!(s.to_engine_config(8000).rtty.is_some());
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn the_rtty_context_is_off_by_default_and_reads_the_exchange_of_an_rtty_contest_only() {
    let d = tmp("rtty-context");
    let mut s = Settings::default();
    assert!(!s.rtty_context);
    std::fs::create_dir_all(d.join("models")).unwrap();
    std::fs::create_dir_all(d.join("data")).unwrap();
    std::fs::write(d.join("data/MASTER.SCP"), "SP9ABC\n").unwrap();
    let empty = |c: &ContextConfig| c.lm_path.as_os_str().is_empty();
    s.rtty_context = true;
    assert!(
        empty(&s.rtty_context_config(None, &d).unwrap()),
        "no language model file: the book alone"
    );
    std::fs::write(d.join("models/lm-v1.json"), "{}").unwrap();
    s.context = false;
    let c = s.rtty_context_config(None, &d).unwrap();
    assert!(!empty(&c) && c.scp_path.is_some());
    assert_eq!(c.profile, ContextProfile::General);
    // the weights are those of the measurement, whatever is set for CW
    s.call_bonus = 9.0;
    let c = s.rtty_context_config(None, &d).unwrap();
    assert!((c.call_bonus - cw_engine::RTTY_CALL_BONUS).abs() < 1e-6);

    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    std::fs::create_dir_all(d.join("contests/lists")).unwrap();
    // the exchange of some contests is a list in a file beside the catalogue
    for e in std::fs::read_dir(repo.join("contests/lists")).unwrap() {
        let e = e.unwrap();
        std::fs::copy(e.path(), d.join("contests/lists").join(e.file_name())).unwrap();
    }
    std::fs::copy(
        repo.join("contests/contests.json"),
        d.join("contests/contests.json"),
    )
    .unwrap();
    s.profile = ProfileChoice::Contest;
    let profile = |s: &Settings| s.rtty_context_config(None, &d).unwrap().profile;
    assert_eq!(profile(&s), ContextProfile::General, "no contest chosen");
    s.contest_id = "spdx".into();
    assert_eq!(profile(&s), ContextProfile::General, "a CW contest");
    s.contest_id = "arrl-rtty-ru".into();
    assert!(matches!(profile(&s), ContextProfile::Contest { .. }));
    s.profile = ProfileChoice::Dx;
    assert_eq!(profile(&s), ContextProfile::General, "another area");
    s.rtty_context = false;
    assert!(empty(&s.rtty_context_config(None, &d).unwrap()));
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn context_is_on_by_default_and_needs_an_existing_model() {
    // on in every work area since T15.13; without a language model on disk there is no
    // configuration, so the area works without context
    let d = tmp("context");
    let mut s = Settings::default();
    assert!(s.context && s.context_config(None, &d).is_none());
    s.context = false;
    assert!(s.context_config(None, &d).is_none());
    s.context = true;
    std::fs::create_dir_all(d.join("models")).unwrap();
    std::fs::write(d.join("models/lm-v1.json"), "{}").unwrap();
    let c = s.context_config(None, &d).unwrap();
    assert!(c.lm_path.ends_with("lm-v1.json") && c.scp_path.is_none());
    assert_eq!((c.lm_weight, c.call_bonus), (0.1, 4.0));
    std::fs::create_dir_all(d.join("data")).unwrap();
    std::fs::write(d.join("data/MASTER.SCP"), "SP9ABC\n").unwrap();
    assert!(s.context_config(None, &d).unwrap().scp_path.is_some());
    // the context configuration and the book probe (status, self-check) use one resolved path
    std::fs::remove_file(d.join("data/MASTER.SCP")).unwrap();
    std::fs::create_dir_all(d.join("data/scp")).unwrap();
    std::fs::write(d.join("data/scp/MASTER.SCP"), "SP9ABC\n").unwrap();
    let ctx_path = s.context_config(None, &d).unwrap().scp_path;
    let (rep, _) = crate::bookinfo::probe(&s.scp_path, None, &d);
    assert_eq!(
        ctx_path.as_deref(),
        Some(d.join("data/scp/MASTER.SCP").as_path())
    );
    assert!(matches!(
        rep,
        crate::bookinfo::BookReport::Loaded { ref path, .. } if Some(path.as_path()) == ctx_path.as_deref()
    ));
    // a user-chosen path that is missing gives no book to the context either
    s.scp_path = "data/OTHER.SCP".into();
    assert!(s.context_config(None, &d).unwrap().scp_path.is_none());
    std::fs::remove_dir_all(&d).ok();
    // out-of-range weights are limited, not trusted
    let bad = Settings {
        lm_weight: f32::NAN,
        call_bonus: 99.0,
        ..Settings::default()
    }
    .sanitized();
    assert_eq!((bad.lm_weight, bad.call_bonus), (0.1, 20.0));
}

#[test]
fn defaults_match_spec() {
    let s = Settings::default();
    assert_eq!(s.mode, "single");
    assert_eq!(s.models_dir, "models");
    assert!((s.capture_hz - 100.0).abs() < 1e-9);
    assert!(s.afc);
}

#[test]
fn engine_config_follows_mode_and_decoder_field() {
    let d = tmp("cfg");
    fake_model(&d.join("models"), "cw-v1-s-v7");
    let mut s = Settings {
        target_hz: 650.0,
        capture_hz: 80.0,
        max_channels: 3,
        decoder_single: "neural-s".into(),
        decoder_multi: "classic".into(),
        ..Settings::default()
    };
    assert_eq!(
        s.engine_mode(),
        Mode::Single {
            target_hz: 650.0,
            capture_hz: 80.0
        }
    );
    match s.decoder_kind_in(None, &d) {
        DecoderKind::Neural { model_dir } => assert!(model_dir.ends_with("cw-v1-s-v7")),
        other => panic!("{other:?}"),
    }
    s.mode = "multi".into();
    assert_eq!(s.engine_mode(), Mode::Multi { max_channels: 3 });
    assert_eq!(s.decoder_kind_in(None, &d), DecoderKind::Classic);
    let cfg = s.to_engine_config(48000);
    assert_eq!(cfg.sample_rate, 48000);
    assert!(cfg.afc);
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn unknown_decoder_or_missing_model_means_classic() {
    let d = tmp("classic");
    let mut s = Settings {
        decoder_single: "gpt".into(),
        ..Settings::default()
    };
    assert_eq!(s.decoder_kind_in(None, &d), DecoderKind::Classic);
    s.decoder_single = "neural-s".into();
    assert_eq!(s.decoder_kind_in(None, &d), DecoderKind::Classic);
    s.models_dir = "/does/not/exist".into();
    assert_eq!(s.decoder_kind_in(None, &d), DecoderKind::Classic);
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn exe_dir_is_searched_before_cwd() {
    let d = tmp("order");
    let (exe, cwd) = (d.join("exe"), d.join("cwd"));
    fake_model(&exe.join("models"), "cw-v1-s");
    fake_model(&cwd.join("models"), "cw-v1-s");
    let got = find_model("models", "cw-v1-s", Some(&exe), &cwd).unwrap();
    assert!(got.starts_with(&exe));
    std::fs::remove_dir_all(exe.join("models")).unwrap();
    let got = find_model("models", "cw-v1-s", Some(&exe), &cwd).unwrap();
    assert!(got.starts_with(&cwd));
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn default_decoder_and_labels() {
    assert_eq!(default_decoder(), DecoderChoice::NeuralSmall);
    let d = Settings::default();
    assert_eq!(d.decoder_single, "neural-s");
    assert_eq!(d.decoder_multi, "neural-s");
    assert_eq!(DecoderChoice::Classic.label(), "Klasyczny");
    assert_eq!(DecoderChoice::NeuralSmall.model_name(), Some("cw-v1-s-v7"));
    assert!(DecoderChoice::Classic.model_name().is_none());
}

#[test]
fn old_file_without_the_look_fields_loads_with_defaults() {
    let d = tmp("look-old");
    std::fs::write(d.join("s.json"), r#"{"target_hz": 700.0}"#).unwrap();
    let s = Settings::load_checked(&d.join("s.json")).0;
    assert_eq!(s.theme, "dark");
    assert!((s.text_size_pt - 24.0).abs() < 1e-6, "the ragchew default");
    assert_eq!(s.window, None);
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn old_file_without_the_alarm_fields_loads_with_defaults() {
    let d = tmp("alarm-old");
    std::fs::write(d.join("s.json"), r#"{"target_hz": 700.0}"#).unwrap();
    let s = Settings::load_checked(&d.join("s.json")).0;
    assert_eq!(s.my_call, "");
    assert!(s.alert_near && s.alert_partial && s.alert_attention);
    assert!(!s.alert_sound);
    assert!((s.alert_volume - 0.3).abs() < 1e-6 && s.alert_device.is_none());
    assert!((s.waterfall_px - 110.0).abs() < 1e-6 && (s.wf_range_db - 45.0).abs() < 1e-6);
    assert_eq!(
        s.alt_policy().mode,
        AltMode::Inline,
        "the decision of T15.14"
    );
    let alt = Settings {
        alternatives: "sideways".into(),
        alt_min_prob: 7.0,
        alt_max_conf: f32::NAN,
        ..Settings::default()
    }
    .sanitized();
    assert_eq!(
        alt.alternatives, "hover",
        "unknown text gives the safe middle mode"
    );
    assert!((alt.alt_min_prob - 1.0).abs() < 1e-6 && (alt.alt_max_conf - 0.9).abs() < 1e-6);
    let hover = Settings {
        alternatives: "hover".into(),
        ..Settings::default()
    };
    assert_eq!(hover.alt_policy().mode, AltMode::Hover);
    assert_eq!(s.compact_size, [900.0, 110.0]);
    assert!(s.compact_decorations && !s.always_on_top && s.compact_window.is_none());
    let bar = Settings {
        compact_size: [100.0, 10.0],
        compact_window: Some([0.0, 0.0, 100.0, 10.0]),
        ..Settings::default()
    }
    .sanitized();
    assert_eq!(bar.compact_size, [480.0, 80.0]);
    assert_eq!(bar.compact_window, None);
    let kept = Settings {
        compact_window: Some([10.0, 20.0, 700.0, 100.0]),
        ..Settings::default()
    }
    .sanitized();
    assert_eq!(kept.compact_window, Some([10.0, 20.0, 700.0, 100.0]));
    let odd = Settings {
        waterfall_px: 5.0,
        wf_range_db: 500.0,
        ..Settings::default()
    }
    .sanitized();
    assert!((odd.waterfall_px - 60.0).abs() < 1e-6 && (odd.wf_range_db - 70.0).abs() < 1e-6);
    let loud = Settings {
        alert_volume: 7.0,
        ..Settings::default()
    }
    .sanitized();
    assert!((loud.alert_volume - 1.0).abs() < 1e-6);
    let s = Settings {
        my_call: " sp9xyz ".into(),
        alert_near: false,
        alert_sound: true,
        ..Settings::default()
    };
    s.save(&d.join("t.json")).unwrap();
    let back = Settings::load_checked(&d.join("t.json")).0;
    assert_eq!(back.my_call, "SP9XYZ", "trimmed and upper case on load");
    assert!(!back.alert_near && back.alert_sound);
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn look_fields_round_trip_and_are_limited() {
    let d = tmp("look-rt");
    let s = Settings {
        theme: "light".into(),
        text_size_pt: 30.0,
        window: Some([10.0, 20.0, 900.0, 600.0]),
        ..Settings::default()
    };
    s.save(&d.join("s.json")).unwrap();
    assert_eq!(Settings::load_checked(&d.join("s.json")).0, stored(&s));
    let bad = Settings {
        theme: "neon".into(),
        text_size_pt: 99.0,
        window: Some([0.0, 0.0, 100.0, 100.0]),
        ..Settings::default()
    }
    .sanitized();
    assert_eq!(bad.theme, "dark");
    assert!((bad.text_size_pt - 48.0).abs() < 1e-6);
    assert_eq!(bad.window, None);
    let nan = Settings {
        text_size_pt: f32::NAN,
        ..Settings::default()
    }
    .sanitized();
    assert!((nan.text_size_pt - 20.0).abs() < 1e-6);
    let small = Settings {
        text_size_pt: 3.0,
        ..Settings::default()
    }
    .sanitized();
    assert!((small.text_size_pt - 12.0).abs() < 1e-6);
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn window_rectangles_off_the_screen_or_too_small_are_not_used() {
    let mon = Some((1920.0, 1080.0));
    assert!(window_usable([100.0, 100.0, 900.0, 600.0], mon));
    assert!(
        !window_usable([100.0, 100.0, 600.0, 600.0], mon),
        "too narrow"
    );
    assert!(!window_usable([100.0, 100.0, 900.0, 300.0], mon), "too low");
    assert!(
        !window_usable([3000.0, 100.0, 900.0, 600.0], mon),
        "right of the screen"
    );
    assert!(
        !window_usable([-2000.0, 100.0, 900.0, 600.0], mon),
        "left of the screen"
    );
    assert!(!window_usable([f32::NAN, 0.0, 900.0, 600.0], mon));
    assert!(
        window_usable([-300.0, 100.0, 900.0, 600.0], mon),
        "partly visible"
    );
    assert!(window_usable([3000.0, 100.0, 900.0, 600.0], None));
    assert!(!window_usable([1.0e9, 0.0, 900.0, 600.0], None));
}

#[test]
fn the_retired_large_model_in_an_old_settings_file_is_read_as_the_small_one() {
    assert_eq!(
        DecoderChoice::parse("neural-l"),
        Some(DecoderChoice::NeuralSmall)
    );
    let d = tmp("old-large");
    fake_model(&d.join("models"), "cw-v1-s-v7");
    let s = Settings {
        decoder_single: "neural-l".into(),
        ..Settings::default()
    };
    match s.decoder_kind_in(None, &d) {
        DecoderKind::Neural { model_dir } => assert!(model_dir.ends_with("cw-v1-s-v7")),
        other => panic!("{other:?}"),
    }
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn choice_strings_round_trip() {
    for c in [DecoderChoice::Classic, DecoderChoice::NeuralSmall] {
        assert_eq!(DecoderChoice::parse(c.as_str()), Some(c));
    }
    assert_eq!(DecoderChoice::parse("x"), None);
    assert_eq!(ModeChoice::parse("multi"), ModeChoice::Multi);
    assert_eq!(ModeChoice::parse("???"), ModeChoice::Single);
}

fn profile_dir(name: &str) -> PathBuf {
    let d = cw_testkit::temp_dir().join(format!("cw-app-profile-{}-{name}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn profile_settings_survive_a_save_and_load_and_old_files_still_load() {
    let d = profile_dir("roundtrip");
    let f = d.join("settings.json");
    let s = Settings {
        context: true,
        workspace: "dx".into(),
        profile: ProfileChoice::Dx,
        exchange: ExchangeChoice::List,
        exchange_list_path: "lists/pl.txt".into(),
        dx_call: "3Y0J".into(),
        ..Settings::default()
    };
    s.save(&f).unwrap();
    assert_eq!(Settings::load_checked(&f).0, stored(&s));
    // a file written before profiles existed keeps working: the general profile
    std::fs::write(&f, r#"{"context": true, "lm_weight": 0.2}"#).unwrap();
    let old = Settings::load_checked(&f).0;
    assert!(old.context && old.profile == ProfileChoice::General);
    assert_eq!(old.exchange, ExchangeChoice::Any);
    assert!(old.dx_call.is_empty());
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn the_profile_follows_the_work_area_even_in_an_old_file() {
    // P1 of the review of 2026-11-29: Ragchew once kept a contest profile of its own
    let d = profile_dir("area-profile");
    let f = d.join("settings.json");
    std::fs::write(
        &f,
        r#"{"workspace": "ragchew", "profile": "contest", "workspaces": {
            "ragchew": {"profile": "contest", "contest_id": "cqww"},
            "contest": {"profile": "dx"},
            "dx": {"profile": "general", "dx_call": "3Y0J"}}}"#,
    )
    .unwrap();
    let s = Settings::load_checked(&f).0;
    assert_eq!(
        s.profile,
        ProfileChoice::General,
        "Ragchew is the general profile"
    );
    let all = s.workspaces.clone().unwrap();
    assert_eq!(all.ragchew.profile, ProfileChoice::General);
    assert_eq!(all.contest.profile, ProfileChoice::Contest);
    assert_eq!(all.dx.profile, ProfileChoice::Dx);
    assert_eq!(all.dx.dx_call, "3Y0J", "the other values are kept");
    // switching takes the profile of the new area
    let mut s = s;
    s.switch_workspace(crate::workspace::Workspace::Contest);
    assert_eq!(s.profile, ProfileChoice::Contest);
    s.switch_workspace(crate::workspace::Workspace::Dx);
    assert_eq!(s.profile, ProfileChoice::Dx);
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn the_marking_presets_set_the_two_thresholds_and_are_recognised() {
    use crate::settings::MarkingChoice;
    let mut s = Settings::default();
    assert_eq!(
        s.marking(),
        MarkingChoice::Strong,
        "the defaults are the clear preset"
    );
    for p in MarkingChoice::PRESETS {
        s.set_marking(p);
        assert_eq!(s.marking(), p);
        // the limits of loading keep the preset as it is
        let again = s.clone().sanitized();
        assert_eq!(again.marking(), p, "{p:?}");
    }
    s.set_marking(MarkingChoice::Off);
    assert!(!s.show_unreadable && s.uncertain_below == 0.0);
    s.set_marking(MarkingChoice::Custom);
    assert_eq!(s.marking(), MarkingChoice::Off, "Custom changes nothing");
    s.uncertain_below = 0.52;
    assert_eq!(s.marking(), MarkingChoice::Custom);
}

#[test]
fn the_profile_follows_the_settings_and_dx_callsigns_are_checked() {
    let d = profile_dir("dx");
    let ctx = |s: &Settings| s.context_profile(None, &d);
    assert_eq!(ctx(&Settings::default()), (ContextProfile::General, None));
    // contest formats without a file
    for (choice, want) in [
        (ExchangeChoice::Zone, ExchangeFormat::RstZone),
        (ExchangeChoice::Serial, ExchangeFormat::RstSerial),
        (ExchangeChoice::Any, ExchangeFormat::RstAny),
    ] {
        let s = Settings {
            profile: ProfileChoice::Contest,
            exchange: choice,
            ..Settings::default()
        };
        assert_eq!(ctx(&s), (ContextProfile::Contest { exchange: want }, None));
    }
    // a DX callsign: trimmed and upper-cased by `sanitized`, empty means none
    let dx = |c: &str| {
        Settings {
            profile: ProfileChoice::Dx,
            dx_call: c.into(),
            ..Settings::default()
        }
        .sanitized()
    };
    assert_eq!(
        ctx(&dx(" 3y0j ")).0,
        ContextProfile::Dx {
            dx_call: Some("3Y0J".into())
        }
    );
    assert_eq!(ctx(&dx("")), (ContextProfile::Dx { dx_call: None }, None));
    for bad in ["hello world", "12", "ABC", "SP9ABC??"] {
        let (p, warning) = ctx(&dx(bad));
        assert_eq!(p, ContextProfile::Dx { dx_call: None }, "{bad}");
        assert!(
            warning.is_some_and(|w| w.contains("znak wywoławczy")),
            "{bad}"
        );
    }
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn a_missing_or_empty_exchange_list_falls_back_to_any_with_a_message() {
    let d = profile_dir("list");
    let s = Settings {
        profile: ProfileChoice::Contest,
        exchange: ExchangeChoice::List,
        exchange_list_path: "pl.txt".into(),
        ..Settings::default()
    };
    // no file
    let (p, w) = s.context_profile(None, &d);
    assert_eq!(
        p,
        ContextProfile::Contest {
            exchange: ExchangeFormat::RstAny
        }
    );
    assert!(w.is_some_and(|w| w.contains("pl.txt")));
    // an empty list
    std::fs::write(d.join("pl.txt"), "# nothing\n").unwrap();
    let (p, w) = s.context_profile(None, &d);
    assert_eq!(
        p,
        ContextProfile::Contest {
            exchange: ExchangeFormat::RstAny
        }
    );
    assert!(w.is_some_and(|w| w.contains("pusta") || w.contains("empty")));
    // a good list is used
    std::fs::write(d.join("pl.txt"), "# provinces\nMAZ\nSLK\n").unwrap();
    let (p, w) = s.context_profile(None, &d);
    assert_eq!(
        p,
        ContextProfile::Contest {
            exchange: ExchangeFormat::RstList(vec!["MAZ".into(), "SLK".into()])
        }
    );
    assert!(w.is_none());
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn the_profile_key_ignores_spacing_and_case_and_sees_real_changes() {
    let base = Settings {
        profile: ProfileChoice::Dx,
        dx_call: "3Y0J".into(),
        ..Settings::default()
    };
    let same = Settings {
        dx_call: " 3y0j ".into(),
        ..base.clone()
    };
    assert_eq!(ProfileKey::of(&base), ProfileKey::of(&same));
    for other in [
        Settings {
            dx_call: "3Y0K".into(),
            ..base.clone()
        },
        Settings {
            profile: ProfileChoice::General,
            ..base.clone()
        },
        Settings {
            exchange: ExchangeChoice::Zone,
            ..base.clone()
        },
        Settings {
            exchange_list_path: "x.txt".into(),
            ..base.clone()
        },
    ] {
        assert_ne!(ProfileKey::of(&base), ProfileKey::of(&other));
    }
}

#[test]
fn the_engine_gets_the_profile_through_the_context_configuration() {
    let d = profile_dir("cfg");
    std::fs::create_dir_all(d.join("models")).unwrap();
    std::fs::write(d.join("models/lm-v1.json"), "{}").unwrap();
    let s = Settings {
        context: true,
        profile: ProfileChoice::Dx,
        dx_call: "3Y0J".into(),
        ..Settings::default()
    };
    let c = s.context_config(None, &d).unwrap();
    assert_eq!(
        c.profile,
        ContextProfile::Dx {
            dx_call: Some("3Y0J".into())
        }
    );
    // the profile is the general one unless the user chose another
    let g = Settings {
        context: true,
        ..Settings::default()
    };
    assert_eq!(
        g.context_config(None, &d).unwrap().profile,
        ContextProfile::General
    );
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn settings_path_ends_with_file_name() {
    assert!(settings_path().ends_with("settings.json"));
}

#[test]
fn an_old_file_has_the_default_tuning_step_and_a_stored_one_is_limited() {
    let old: Settings = serde_json::from_str(r#"{"target_hz": 700.0}"#).unwrap();
    assert!((old.tune_step_hz - 10.0).abs() < 1e-9);
    let odd: Settings = serde_json::from_str(r#"{"tune_step_hz": 400.0}"#).unwrap();
    assert!((odd.sanitized().tune_step_hz - 50.0).abs() < 1e-9);
    let zero: Settings = serde_json::from_str(r#"{"tune_step_hz": 0.0}"#).unwrap();
    assert!((zero.sanitized().tune_step_hz - 1.0).abs() < 1e-9);
}

#[test]
fn rtty_presets_are_recognised_and_stay_inside_the_supported_range() {
    use crate::settings::{preset_of, RTTY_BAUD_PRESETS, RTTY_SHIFT_PRESETS};
    assert_eq!(preset_of(45.45, &RTTY_BAUD_PRESETS), Some(45.45));
    assert_eq!(preset_of(45.451, &RTTY_BAUD_PRESETS), Some(45.45));
    assert_eq!(preset_of(46.0, &RTTY_BAUD_PRESETS), None);
    assert_eq!(preset_of(170.0, &RTTY_SHIFT_PRESETS), Some(170.0));
    // every preset passes the validation of the receiver (SPEC §17: shift 50-900 Hz, rate 20-100 Bd)
    for baud in RTTY_BAUD_PRESETS {
        for shift in RTTY_SHIFT_PRESETS {
            let c = cw_rtty::RttyConfig {
                baud,
                shift_hz: shift,
                ..Default::default()
            };
            assert!(c.validate().is_ok(), "{baud} Bd {shift} Hz");
        }
    }
    // the wide shifts are offered (K3, 2026-11-30); a shift above the range is not
    assert!(RTTY_SHIFT_PRESETS.contains(&425.0) && RTTY_SHIFT_PRESETS.contains(&850.0));
    let c = cw_rtty::RttyConfig {
        shift_hz: 1000.0,
        ..Default::default()
    };
    assert!(c.validate().is_err());
}

#[test]
fn the_view_settings_have_defaults_in_old_files_and_are_limited() {
    let old: Settings = serde_json::from_str(r#"{"theme": "dark"}"#).unwrap();
    assert_eq!(old.history_chars, 4000);
    assert_eq!(old.chips_max, 12);
    assert!((old.chip_fade_s - 300.0).abs() < 1e-9);
    assert_eq!(old.session_segment_min, 60);
    assert_eq!(old.input_channel, "left");
    assert_eq!(old.wf_span, "full");
    assert!(!old.safe_colors && old.watch_calls.is_empty());
    let wild: Settings = serde_json::from_str(
        r#"{"history_chars": 1, "chips_max": 1000, "chip_fade_s": 1.0,
            "session_segment_min": 100000, "input_channel": "surround",
            "wf_span": "huge", "theme": "contrast"}"#,
    )
    .unwrap();
    let s = wild.sanitized();
    assert_eq!((s.history_chars, s.chips_max), (500, 40));
    assert!((s.chip_fade_s - 90.0).abs() < 1e-9);
    assert_eq!(s.session_segment_min, 240);
    assert_eq!(s.input_channel, "left");
    assert_eq!(s.wf_span, "full");
    assert_eq!(
        s.theme, "contrast",
        "the high-contrast palette is a valid choice"
    );
}

/// FUNC6.3: the horizontal view runs at 8 columns a second for everyone who has not changed the speed. The old
/// default 4 stands in every old file, so a 4 becomes 8 once, in a file from before the letters; any other speed stays, and a 4 chosen later.
#[test]
fn the_old_default_speed_of_the_horizontal_view_becomes_8_once() {
    let d = tmp("wf-speed");
    let file = d.join("s.json");
    let load = |text: &str| {
        std::fs::write(&file, text).unwrap();
        Settings::load_checked(&file).0
    };
    for (text, want) in [
        (r#"{"theme": "dark"}"#, 8),
        (r#"{"wf_speed": 4, "wf_speed_v": 4}"#, 8),
        (r#"{"wf_speed": 3}"#, 3),
        (r#"{"wf_speed": 12}"#, 12),
        (r#"{"wf_speed": 4, "wf_letters": true}"#, 4),
        (r#"{"wf_speed": 4, "wf_letters": false}"#, 4),
    ] {
        let s = load(text);
        assert_eq!(s.wf_speed, want, "{text}");
    }
    let mut s = load(r#"{"wf_speed": 4, "wf_speed_v": 4}"#);
    assert!(
        s.wf_letters && s.wf_speed_v == 4,
        "the vertical view keeps its speed"
    );
    // the 4 that the operator chooses after that stays
    s.wf_speed = 4;
    s.save(&file).unwrap();
    assert_eq!(Settings::load_checked(&file).0.wf_speed, 4);
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn the_watch_list_is_cleaned_and_the_dx_callsign_is_watched_too() {
    use crate::settings::{clean_watch, parse_watch};
    assert_eq!(
        parse_watch("3y0j, zl7dx;  vp8  ,"),
        ["3Y0J", "ZL7DX", "VP8"]
    );
    let long = "A".repeat(30);
    let cleaned = clean_watch(&[" 3y0j ".into(), "3Y0J".into(), String::new(), long]);
    assert_eq!(
        cleaned,
        ["3Y0J"],
        "no repeat, no empty entry, nothing too long"
    );
    let many: Vec<String> = (0..100).map(|i| format!("K{i}ABC")).collect();
    assert_eq!(clean_watch(&many).len(), 40);
    // an old file has no list; the DX callsign of the area is watched while the DX area is on
    let old: Settings = serde_json::from_str(r#"{"dx_call": "3y0j", "workspace": "dx"}"#).unwrap();
    assert!(old.watch_calls.is_empty());
    assert_eq!(old.sanitized().watch_effective(), ["3Y0J"]);
    // in the other areas the DX callsign is not watched (the page has the same rule)
    let ragchew: Settings = serde_json::from_str(r#"{"dx_call": "3y0j"}"#).unwrap();
    assert!(ragchew.sanitized().watch_effective().is_empty());
    let both = Settings {
        watch_calls: vec!["ZL7DX".into(), "3Y0J".into()],
        dx_call: "3Y0J".into(),
        workspace: "dx".into(),
        ..Settings::default()
    };
    assert_eq!(
        both.watch_effective(),
        ["ZL7DX", "3Y0J"],
        "no repeat of the DX call"
    );
    // the list is stored and read back
    let json = serde_json::to_string(&both).unwrap();
    let back: Settings = serde_json::from_str(&json).unwrap();
    assert_eq!(back.watch_calls, both.watch_calls);
}

#[test]
fn a_stored_rtty_pair_out_of_band_keeps_shift_rate_and_polarity() {
    let stored: Settings = serde_json::from_str(
        r#"{"rtty": {"center_hz": 3800.0, "shift_hz": 850.0, "baud": 50.0, "reverse": true, "usos": false}}"#,
    )
    .unwrap();
    let s = stored.sanitized();
    assert!(s.rtty.tuning_ok());
    assert!((s.rtty.center_hz - 3475.0).abs() < 1e-9);
    assert!((s.rtty.shift_hz - 850.0).abs() < 1e-9);
    assert!((s.rtty.baud - 50.0).abs() < 1e-9);
    assert!(s.rtty.reverse && !s.rtty.usos);
    // an old file with the centre of a narrow shift loads unchanged
    let old: Settings =
        serde_json::from_str(r#"{"rtty": {"center_hz": 2210.0, "shift_hz": 170.0}}"#).unwrap();
    assert!((old.sanitized().rtty.center_hz - 2210.0).abs() < 1e-9);
}

#[test]
fn the_dx_callsign_of_the_area_is_a_quiet_watched_callsign_unless_the_list_has_it_too() {
    // PD-3
    let mut s = Settings::default();
    s.normalize_workspaces();
    s.switch_workspace(crate::workspace::Workspace::Dx);
    s.dx_call = "3y0j".into();
    assert_eq!(s.watch_effective(), ["3Y0J"]);
    assert_eq!(s.watch_quiet(), ["3Y0J"]);
    // in the list the operator wrote himself it alarms as ever
    s.watch_calls = vec!["3Y0J".into()];
    assert!(s.watch_quiet().is_empty());
    // outside the DX area there is neither
    s.watch_calls.clear();
    s.switch_workspace(crate::workspace::Workspace::Contest);
    assert!(s.watch_quiet().is_empty());
}

#[test]
fn the_side_panel_width_is_limited_and_a_bad_number_takes_the_default() {
    use super::{clamp_side_px, SIDE_PX_DEFAULT, SIDE_PX_MAX, SIDE_PX_MIN};
    assert!((clamp_side_px(10.0) - SIDE_PX_MIN).abs() < 1e-6);
    assert!((clamp_side_px(9000.0) - SIDE_PX_MAX).abs() < 1e-6);
    assert!((clamp_side_px(333.0) - 333.0).abs() < 1e-6);
    assert!((clamp_side_px(f32::NAN) - SIDE_PX_DEFAULT).abs() < 1e-6);
    assert!((Settings::default().side_px - SIDE_PX_DEFAULT).abs() < 1e-6);
}

#[test]
fn radio_settings_default_to_off_and_are_limited() {
    let d = tmp("rig");
    let def = Settings::default();
    assert_eq!(def.rig_source, "off");
    assert_eq!((def.n1mm_enabled, def.n1mm_port), (false, 12060));
    assert_eq!(def.rig_addr, DEFAULT_RIG_ADDR);
    assert_eq!(def.rig_flrig_addr, DEFAULT_FLRIG_ADDR);
    assert!(!def.rig_tune && !def.rig_axis_rf);
    std::fs::write(
        d.join("s.json"),
        r#"{"rig_source": "telnet", "rig_flrig_addr": "  ", "rig_pitch_hz": 99999.0, "rig_display": "x"}"#,
    )
    .unwrap();
    let s = Settings::load_checked(&d.join("s.json")).0;
    assert_eq!(s.rig_source, "off");
    assert!((s.rig_pitch_hz - RIG_PITCH_RANGE.1).abs() < 1e-9);
    assert_eq!(s.rig_display, "signal");
    assert_eq!(s.rig_flrig_addr, DEFAULT_FLRIG_ADDR);
    std::fs::remove_dir_all(&d).ok();
}

/// `cw-lab iq product` (PP1) measures the program's path with the engine in `Mode::Single` at these two numbers
/// (`cw_iq::trackdec::PRODUCT_TARGET_HZ`, `PRODUCT_CAPTURE_HZ`) and the AFC on: the defaults of the program must stay the ones the
/// tool measures. A change of a default is a change of what the measurement means: change the constants and the runbook with it.
#[test]
fn the_default_engine_mode_is_the_one_the_product_path_tool_measures() {
    let s = Settings::default();
    let Mode::Single {
        target_hz,
        capture_hz,
    } = s.engine_mode()
    else {
        panic!(
            "the default engine mode is not Single: {:?}",
            s.engine_mode()
        );
    };
    assert!((target_hz - cw_iq::trackdec::PRODUCT_TARGET_HZ).abs() < 1e-9);
    assert!((capture_hz - cw_iq::trackdec::PRODUCT_CAPTURE_HZ).abs() < 1e-9);
    assert!(s.afc);
    // the context of the default settings has no channel memory and no mode models, as the header of the tool says
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let c = s.context_config(None, &root).unwrap();
    assert!(!c.memory && !c.lm_mode);
    // the tool refuses `--rolling`: what it measures is the context without "revise as it goes", in the general and the contest
    // profile; that one has no length bonus either (the one of the rolling configuration, T48.13, is not in it)
    let contest = Settings {
        profile: ProfileChoice::Contest,
        ..Settings::default()
    };
    for c in [
        s.context_config_plain(None, &root).unwrap(),
        contest.context_config(None, &root).unwrap(),
    ] {
        assert!(!c.rolling && !c.memory && !c.lm_mode && c.length_bonus.abs() < 1e-9);
        assert!(c.lm_path.ends_with("models/lm-v1.json"));
    }
}

/// The engine's own default of the AFC capture mode (on in `Single`) is what the program runs with: no source file of the program
/// asks for another (`cw-lab iq product` leaves the capture mode alone in the arm of the program's path).
#[test]
fn the_program_never_sets_the_afc_capture_mode() {
    fn scan(dir: &Path, hits: &mut Vec<String>, files: &mut usize) {
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                scan(&p, hits, files);
            } else if p.extension().is_some_and(|x| x == "rs") {
                *files += 1;
                let text = std::fs::read_to_string(&p).unwrap();
                if text.contains(&format!("set_afc_{}", "capture")) {
                    hits.push(p.display().to_string());
                }
            }
        }
    }
    let (mut hits, mut files) = (Vec::new(), 0);
    scan(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
        &mut hits,
        &mut files,
    );
    assert!(files > 30, "the scan found the sources: {files}");
    assert!(hits.is_empty(), "{hits:?}");
}

/// T48.5, T48.10: "revise as it goes" is on by default (only a missing value; a saved one stays), an old settings file without the
/// key reads without error, and only the general profile passes it on to the engine (a contest or DX area is bit for bit as before).
#[test]
fn revise_as_it_goes_is_on_by_default_and_only_the_general_profile_uses_it() {
    let d = repo_root();
    let old: Settings = serde_json::from_str(r#"{"context": true, "profile": "general"}"#).unwrap();
    assert!(old.context_rolling, "no saved value: the default, on");
    assert!(Settings::default().context_rolling);
    let saved_off: Settings =
        serde_json::from_str(r#"{"context": true, "context_rolling": false}"#).unwrap();
    assert!(!saved_off.context_rolling, "a saved off stays off");
    assert!(!saved_off.context_config(None, &d).unwrap().rolling);
    assert!(old.context_config(None, &d).unwrap().rolling);
    let mut s = Settings::default();
    assert_eq!(s.profile, ProfileChoice::General);
    assert!(s.context_config(None, &d).unwrap().rolling);
    s.profile = ProfileChoice::Contest;
    assert!(!s.context_config(None, &d).unwrap().rolling);
    s.profile = ProfileChoice::Dx;
    assert!(!s.context_config(None, &d).unwrap().rolling);
    // the value is stored and read back, off as well as on
    s.profile = ProfileChoice::General;
    let back: Settings = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
    assert!(back.context_rolling);
    s.context_rolling = false;
    let back: Settings = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
    assert!(!back.context_rolling);
}

/// T48.10, T48.13: the default settings give the configuration of `rolling_context` in the general profile; the contest and DX areas, the switch off,
/// and a file decoding give today's configuration; the missing files are told and leave what is there.
#[test]
fn the_default_settings_give_the_rolling_configuration_in_the_general_profile() {
    let d = repo_root();
    let s = Settings::default();
    let c = s.context_config(None, &d).unwrap();
    assert!(c.rolling && c.words_wanted());
    assert!(
        c.lm_path.ends_with("models/lm-ragchew-open-v2.json"),
        "{:?}",
        c.lm_path
    );
    assert!(c
        .words_path
        .as_ref()
        .unwrap()
        .ends_with("databases/scowl-60.txt"));
    assert!(c
        .abbrev_path
        .as_ref()
        .unwrap()
        .ends_with("databases/cw-abbrev.txt"));
    assert_eq!(
        (c.lm_weight, c.word_bonus, c.word_letter_bonus),
        (0.2, 0.25, 0.0)
    );
    assert_eq!(
        (c.length_bonus, c.beam, c.n_best, c.call_bonus),
        (0.3, 32, 3, 4.0)
    );
    assert_eq!(s.rolling_setup(None, &d), RollingSetup::Full);
    c.validate().unwrap();
    // the weight in the settings is not used while the option is in force
    let heavy = Settings {
        lm_weight: 2.0,
        ..Settings::default()
    };
    assert_eq!(heavy.context_config(None, &d).unwrap().lm_weight, 0.2);
    // today's configuration: switch off, contest, DX, a file decoding
    let plain = |c: &ContextConfig| {
        !c.rolling
            && c.lm_path.ends_with("models/lm-v1.json")
            && c.words_path.is_none()
            && c.abbrev_path.is_none()
            && c.word_bonus == 0.0
            && c.beam == cw_engine::DEFAULT_BEAM
            && c.lm_weight == s.lm_weight
    };
    for p in [ProfileChoice::Contest, ProfileChoice::Dx] {
        let o = Settings {
            profile: p,
            ..Settings::default()
        };
        assert!(plain(&o.context_config(None, &d).unwrap()));
    }
    let off = Settings {
        context_rolling: false,
        ..Settings::default()
    };
    assert!(plain(&off.context_config(None, &d).unwrap()));
    assert!(plain(&s.context_config_plain(None, &d).unwrap()));
    // an empty tree: no ragchew model, so segments with today's model; no word list: the values without the bonus
    let e = cw_testkit::temp_dir().join(format!("cw-app-t4810-{}", std::process::id()));
    std::fs::create_dir_all(e.join("models")).unwrap();
    std::fs::copy(d.join("models/lm-v1.json"), e.join("models/lm-v1.json")).unwrap();
    assert_eq!(s.rolling_setup(None, &e), RollingSetup::NoModel);
    let c = s.context_config(None, &e).unwrap();
    assert!(c.rolling && c.lm_path.ends_with("models/lm-v1.json") && !c.words_wanted());
    assert_eq!(
        (c.lm_weight, c.beam),
        (s.lm_weight, cw_engine::DEFAULT_BEAM)
    );
    std::fs::copy(
        d.join("models/lm-ragchew-open-v2.json"),
        e.join("models/lm-ragchew-open-v2.json"),
    )
    .unwrap();
    assert_eq!(s.rolling_setup(None, &e), RollingSetup::NoWordList);
    let c = s.context_config(None, &e).unwrap();
    assert!(c.rolling && c.lm_path.ends_with("lm-ragchew-open-v2.json") && !c.words_wanted());
    assert_eq!((c.lm_weight, c.beam, c.word_bonus), (0.2, 32, 0.0));
    c.validate().unwrap();
    // nor the model of the foreign conversations: nobody says a word about it
    assert!(c.second.unwrap().foreign.is_none());
    // the package layout: the lists in `data/`
    std::fs::create_dir_all(e.join("data")).unwrap();
    for f in ["scowl-60.txt", "cw-abbrev.txt"] {
        std::fs::copy(d.join("databases").join(f), e.join("data").join(f)).unwrap();
    }
    assert_eq!(s.rolling_setup(None, &e), RollingSetup::Full);
    assert!(s
        .context_config(None, &e)
        .unwrap()
        .words_path
        .unwrap()
        .ends_with("data/scowl-60.txt"));
    std::fs::remove_dir_all(&e).ok();
}

/// T74.1b: "wait longer, correct better" is off until it is switched on, also for a file without the field; it is saved, and the live engine of a
/// conversation gets it, a file and the band never do.
#[test]
fn waiting_for_later_sound_is_off_by_default_saved_and_given_to_the_live_engine() {
    let old: Settings = serde_json::from_str(r#"{"second_opinion": true}"#).unwrap();
    assert!(!old.later_sound && !Settings::default().later_sound);
    let on = Settings {
        later_sound: true,
        ..Settings::default()
    };
    let text = serde_json::to_string(&on).unwrap();
    let back: Settings = serde_json::from_str(&text).unwrap();
    assert!(back.later_sound && back.sanitized().later_sound);
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let live = |s: &Settings| s.context_config(None, &root).unwrap().second.unwrap();
    assert!(live(&on).later_sound && live(&on).talk);
    assert!(!live(&Settings::default()).later_sound);
    let learn = Settings {
        workspace: "learn".into(),
        ..on.clone()
    };
    assert!(on.waits_for_later_sound() && !learn.waits_for_later_sound());
    assert!(!live(&learn).later_sound, "the Ragchew area only");
    let plain = on.context_config_plain(None, &root).unwrap();
    assert!(!plain.second.unwrap().later_sound);
    let band = on.context_config_band(None, &root).unwrap();
    assert!(!band.second.unwrap().later_sound);
}

/// T67.7, T67.30: the second opinion is on by default (a missing value; a saved one stays), the old settings file reads without error, and the
/// configuration of the live engine, of an IQ file and of the band carry the model of the second opinion with the right limit of readings.
#[test]
fn the_second_opinion_is_on_by_default_and_every_configuration_carries_its_model() {
    let d = repo_root();
    let old: Settings = serde_json::from_str(r#"{"context": true, "profile": "general"}"#).unwrap();
    assert!(old.second_opinion, "no saved value: the default, on");
    assert!(Settings::default().second_opinion);
    let saved_off: Settings =
        serde_json::from_str(r#"{"context": true, "second_opinion": false}"#).unwrap();
    assert!(!saved_off.second_opinion, "a saved off stays off");
    // switched on in every case below that does not say otherwise
    let on = Settings {
        second_opinion: true,
        ..Settings::default()
    };
    let mut s = on.clone();
    let back: Settings = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
    assert!(back.second_opinion);
    s.second_opinion = false;
    let back: Settings = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
    assert!(!back.second_opinion);
    s.second_opinion = true;
    // a file of IQ: no limit; live: half of the threads, at least 1
    let plain = s.context_config_plain(None, &d).unwrap().second.unwrap();
    assert_eq!(plain.at_once, 0);
    assert!(plain.lm_path.ends_with("models/lm-v1.json") && !plain.talk);
    // parts, and the first reading where another station is close, are for the live engine: not for the tracks of an IQ file or of a band
    assert!(!plain.in_parts && !plain.one_station);
    let band = s.context_config_band(None, &d).unwrap().second.unwrap();
    assert!(!band.in_parts && !band.one_station);
    let live = s.context_config(None, &d).unwrap().second.unwrap();
    assert_eq!(live.at_once, live_second_readings());
    assert!(live.at_once >= 1);
    // with "revise as it goes" the second opinion knows conversations (`rolling_context` turns that on by itself); without it it is the
    // plain one
    assert!(live.talk && live.in_parts && live.one_station && live.lm_path == plain.lm_path);
    assert!(!live.later_sound, "T74.1b: off by default");
    let plain_live = Settings {
        context_rolling: false,
        ..on.clone()
    };
    assert!(
        !plain_live
            .context_config(None, &d)
            .unwrap()
            .second
            .unwrap()
            .talk
    );
    // in every area: the contest and DX areas have it too, with "revise as it goes" on or off
    for profile in [ProfileChoice::Contest, ProfileChoice::Dx] {
        let o = Settings {
            profile,
            ..on.clone()
        };
        let second = o.context_config(None, &d).unwrap().second;
        assert!(second.unwrap().in_parts);
    }
    let no_rolling = Settings {
        context_rolling: false,
        ..on.clone()
    };
    assert!(no_rolling
        .context_config(None, &d)
        .unwrap()
        .second
        .is_some());
    // the one of "revise as it goes" keeps it (its own language model is another one: the second opinion has its own file)
    let rolling = s.context_config(None, &d).unwrap();
    assert!(rolling.rolling && rolling.lm_path.ends_with("lm-ragchew-open-v2.json"));
    let second = rolling.second.unwrap();
    assert!(second.lm_path.ends_with("lm-v1.json"));
    // the model of the foreign conversations lies beside that of the English ones; only a live conversation has it
    let foreign = second.foreign.unwrap();
    assert_eq!(
        foreign,
        rolling.lm_path.with_file_name(cw_engine::FOREIGN_LM_FILE)
    );
    assert!(plain.foreign.is_none() && band.foreign.is_none());
    assert!(no_rolling
        .context_config(None, &d)
        .unwrap()
        .second
        .unwrap()
        .foreign
        .is_none());
    // off: none, and the rest is what it was
    let off = Settings {
        second_opinion: false,
        ..Settings::default()
    };
    assert!(off.context_config(None, &d).unwrap().second.is_none());
    assert!(off.context_config_plain(None, &d).unwrap().second.is_none());
    // the RTTY receiver has no second opinion, with its own context off and on
    for rtty_context in [false, true] {
        let s = Settings {
            rtty_context,
            ..on.clone()
        };
        assert!(s
            .rtty_context_config(None, &d)
            .is_none_or(|c| c.second.is_none()));
    }
    // the context off: no configuration at all
    let no_context = Settings {
        context: false,
        ..on
    };
    assert!(no_context.context_config(None, &d).is_none());
    assert!(no_context.context_config_band(None, &d).is_none());
}

/// T67.7: the readings at the same time of the live engine are half of the processor's threads, at least one.
#[test]
fn the_live_readings_of_the_second_opinion_are_half_of_the_threads_and_at_least_one() {
    assert_eq!(second_readings_for(0), 1);
    assert_eq!(second_readings_for(1), 1);
    assert_eq!(second_readings_for(2), 1);
    assert_eq!(second_readings_for(3), 1);
    assert_eq!(second_readings_for(4), 2);
    assert_eq!(second_readings_for(16), 8);
}

/// T67.7: a missing character model of the second opinion is no failed start: the context is there without it. It is looked for next to the
/// language model file, then in `models/`.
#[test]
fn a_missing_model_of_the_second_opinion_leaves_the_context_without_it() {
    let d = tmp("second-missing");
    std::fs::create_dir_all(d.join("models")).unwrap();
    std::fs::write(d.join("models/lm-v1.json"), "{}").unwrap();
    let s = Settings {
        second_opinion: true,
        ..Settings::default()
    };
    assert_eq!(
        s.second_lm_file(None, &d),
        Some(d.join("models/lm-v1.json"))
    );
    assert!(s.context_config(None, &d).unwrap().second.is_some());
    // the language model is a file of another name in another folder: the second opinion's own file stays where the models are
    std::fs::create_dir_all(d.join("mine")).unwrap();
    std::fs::write(d.join("mine/own.json"), "{}").unwrap();
    let own = Settings {
        lm_path: "mine/own.json".into(),
        ..s.clone()
    };
    assert_eq!(
        own.second_lm_file(None, &d),
        Some(d.join("models/lm-v1.json"))
    );
    std::fs::write(d.join("mine/lm-v1.json"), "{}").unwrap();
    assert_eq!(
        own.second_lm_file(None, &d),
        Some(d.join("mine/lm-v1.json"))
    );
    // no file of that name at all: the context works, the second opinion does not
    std::fs::remove_file(d.join("models/lm-v1.json")).unwrap();
    std::fs::write(d.join("models/other.json"), "{}").unwrap();
    let lone = Settings {
        lm_path: "models/other.json".into(),
        ..Settings::default()
    };
    assert!(lone.second_lm_file(None, &d).is_none());
    let c = lone.context_config(None, &d).unwrap();
    assert!(c.second.is_none() && c.lm_path.ends_with("other.json"));
    assert!(lone
        .context_config_plain(None, &d)
        .unwrap()
        .second
        .is_none());
    assert!(lone.context_config_band(None, &d).is_none());
    std::fs::remove_dir_all(&d).ok();
}

/// T67.7: the band mode has a context only with the context and the second opinion both on (else it has none, as before): that of an IQ
/// file.
#[test]
fn the_band_gets_the_plain_context_only_with_the_second_opinion_on() {
    let d = repo_root();
    let s = Settings {
        second_opinion: true,
        ..Settings::default()
    };
    let band = s.context_config_band(None, &d).unwrap();
    assert!(!band.rolling && band.words_path.is_none());
    let second = band.second.unwrap();
    // no limit of its own since T44.36: the readings run in place on the threads of the band's pool, which are the limit; a
    // smaller number of turns made a step of the band wait and then left a reading out, depending on the time
    assert_eq!(second.at_once, 0);
    assert_eq!(
        band.lm_path,
        s.context_config_plain(None, &d).unwrap().lm_path
    );
    let off = Settings {
        second_opinion: false,
        ..Settings::default()
    };
    assert!(off.context_config_band(None, &d).is_none());
    let no_context = Settings {
        context: false,
        ..s
    };
    assert!(no_context.context_config_band(None, &d).is_none());
}

#[test]
fn a_file_that_cannot_be_read_is_told_and_set_aside() {
    let d = tmp("unreadable");
    let p = d.join("s.json");
    std::fs::write(&p, b"{\"my_call\": \"\xff\"}").unwrap();
    let (s, note) = Settings::load_checked(&p);
    assert_eq!(s, Settings::default());
    assert!(note.is_some());
    assert!(set_aside(&p));
    assert!(!p.exists() && d.join("s.json.bak").exists());
    assert!(set_aside(&p), "nothing is in the way any more");
    // a directory in place of the file: a read error of another kind than "not found"
    std::fs::create_dir(&p).unwrap();
    assert!(Settings::load_checked(&p).1.is_some());
    std::fs::remove_dir_all(&d).ok();
}

/// T67.33b: a field the area does not use makes no other context.
#[test]
fn the_profile_key_in_force_has_only_the_fields_of_its_area() {
    let key = |f: &dyn Fn(&mut Settings)| {
        let mut s = Settings {
            profile: ProfileChoice::Contest,
            ..Settings::default()
        };
        f(&mut s);
        ProfileKey::of(&s).in_force()
    };
    let same = |a: &dyn Fn(&mut Settings), b: &dyn Fn(&mut Settings)| key(a) == key(b);
    let catalogue = |s: &mut Settings| s.contest_id = "a".into();
    assert!(!same(&catalogue, &|s| s.contest_id = "b".into()));
    assert!(same(&catalogue, &|s| {
        s.contest_id = "a".into();
        s.exchange = ExchangeChoice::List;
        s.exchange_list_path = "x.txt".into();
        s.dx_call = "SP9ABC".into();
    }));
    // a contest of one's own: its exchange, and the file only when the exchange is a list
    assert!(!same(&|s| s.exchange = ExchangeChoice::Zone, &|s| {
        s.exchange = ExchangeChoice::Serial
    }));
    let list = |path: &'static str, exchange| {
        move |s: &mut Settings| {
            s.exchange = exchange;
            s.exchange_list_path = path.into();
        }
    };
    let (zone, own) = (ExchangeChoice::Zone, ExchangeChoice::List);
    assert!(same(&list("x", zone), &list("y", zone)));
    assert!(!same(&list("x", own), &list("y", own)));
    // the general area uses nothing of them, the DX area its callsign
    assert!(same(&|s| s.profile = ProfileChoice::General, &|s| {
        s.profile = ProfileChoice::General;
        s.contest_id = "a".into();
        s.dx_call = "SP9ABC".into();
    }));
    let dx = |call: &'static str| {
        move |s: &mut Settings| {
            s.profile = ProfileChoice::Dx;
            s.dx_call = call.into();
        }
    };
    assert!(!same(&dx("SP9ABC"), &dx("DL1ABC")));
}

#[test]
fn the_callsigns_of_ordinary_traffic_go_to_the_decoder_in_ordinary_traffic_only() {
    let d = tmp("active-calls");
    let mut s = Settings::default();
    for dir in ["models", "data", "databases"] {
        std::fs::create_dir_all(d.join(dir)).unwrap();
    }
    std::fs::write(d.join("models/lm-v1.json"), "{}").unwrap();
    let path = |s: &Settings| s.context_config(None, &d).unwrap().active_path;
    s.profile = ProfileChoice::General;
    assert_eq!(path(&s), None, "no file");
    let [package, repository] = ["data", "databases"].map(|p| d.join(p).join("active-calls.txt"));
    std::fs::write(&repository, "* 1\nK9XYZ 40\n").unwrap();
    assert_eq!(path(&s), Some(repository));
    std::fs::write(&package, "* 1\nK9XYZ 40\n").unwrap();
    assert_eq!(path(&s), Some(package.clone()));
    // many stations at a time: the mode "All", a file of IQ and the band; one constant of the engine decides
    let many = cw_engine::ACTIVE_CALLS_FOR_MANY.then_some(package);
    assert_eq!(s.context_config_plain(None, &d).unwrap().active_path, many);
    s.mode = "multi".into();
    assert_eq!(path(&s), many);
    s.mode = "single".into();
    assert!(s
        .rtty_context_config(None, &d)
        .is_none_or(|c| c.active_path.is_none()));
    for profile in [ProfileChoice::Contest, ProfileChoice::Dx] {
        s.profile = profile;
        assert!(!s.wants_active_calls(false) && !s.wants_active_calls(true));
        assert_eq!(path(&s), None);
        assert_eq!(s.context_config_plain(None, &d).unwrap().active_path, None);
    }
    std::fs::remove_dir_all(&d).ok();
}
