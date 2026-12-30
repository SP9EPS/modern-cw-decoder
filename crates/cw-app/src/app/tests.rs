use super::*;
use crate::settings::ExchangeChoice;
use crate::settings_ui::SettingsTab;

fn app_in(dir: &str, settings: Settings) -> CwApp {
    let d = cw_testkit::temp_dir().join(format!("cw-app-{}-{dir}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    CwApp::with_settings(settings, d.join("settings.json"))
}

#[test]
fn the_panel_says_why_there_are_no_marks_of_the_callsign_book() {
    use crate::bookinfo::BookReport;
    let mut app = app_in("marks-note", Settings::default());
    let book = BookReport::Loaded {
        path: "data/MASTER.SCP".into(),
        count: 3,
        release: None,
    };
    app.book_report = book.clone();
    app.lm_available = true;
    app.extra.context = true;
    app.decoder_by_mode = [DecoderChoice::NeuralSmall; 2];
    app.model = Some(PathBuf::from("models/cw-v1-s-v7"));
    assert_eq!(app.marks_note(), None, "the whole chain is there");
    app.model = None; // the model directory was not found: the classic decoder runs
    assert_eq!(app.marks_note().as_deref(), Some(txt().marks_off_classic));
    app.model = Some(PathBuf::from("models/cw-v1-s-v7"));
    app.lm_available = false;
    assert_eq!(app.marks_note().as_deref(), Some(txt().marks_off_lm));
    app.lm_available = true;
    app.extra.context = false;
    assert_eq!(app.marks_note().as_deref(), Some(txt().marks_off_context));
    app.extra.context = true;
    app.book_report = BookReport::NotFound {
        wanted: "data/MASTER.SCP".into(),
    };
    let note = app.marks_note().unwrap();
    assert!(note.contains("data/MASTER.SCP"), "{note}");
}

#[test]
fn dimming_applies_to_the_neural_cw_decoder_in_the_single_mode_only() {
    // B2.7 (D-6): `dim_applicable` is what the setting, the drawing and the grey-out of the switch rest on
    let mut app = app_in("dim-applicable", Settings::default());
    app.decoder_by_mode = [DecoderChoice::NeuralSmall; 2];
    app.model = Some(PathBuf::from("models/cw-v1-s-v7"));
    app.mode = ModeChoice::Single;
    app.extra.rtty_enabled = false;
    assert!(app.dim_applicable(), "neural CW, one signal");
    app.extra.rtty_enabled = true;
    assert!(!app.dim_applicable(), "RTTY");
    assert_eq!(app.dim_inactive_reason(), txt().dim_inactive_tip);
    app.extra.rtty_enabled = false;
    app.mode = ModeChoice::Multi;
    assert!(!app.dim_applicable(), "the Multi mode shows channels");
    assert_eq!(app.dim_inactive_reason(), txt().dim_multi_tip);
    app.mode = ModeChoice::Single;
    app.model = None; // the model was not found: the classic decoder runs
    assert!(!app.dim_applicable(), "the classic decoder");
    assert_eq!(app.dim_inactive_reason(), txt().dim_inactive_tip);
    app.decoder_by_mode = [DecoderChoice::Classic; 2];
    assert!(!app.dim_applicable(), "the classic decoder, chosen");
}

/// Width taken from the content area by the side panel of `app` in a 1000x600 window.
fn side_panel_width(app: &mut CwApp) -> f32 {
    let ctx = egui::Context::default();
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1000.0, 600.0),
        )),
        ..Default::default()
    };
    let mut taken = 0.0;
    let mut out = ctx.run_ui(input, |ui| {
        let before = ui.available_width();
        app.side_panel(ui);
        taken = before - ui.available_width();
    });
    out.textures_delta.clear();
    taken
}

/// T67.38a: the notes made the panel as narrow as they are, that width was stored as if it had been dragged, and the exchange card came up in it.
#[test]
fn each_card_has_the_width_of_its_area_and_no_card_makes_its_panel_narrower() {
    let mut app = app_in("side-widths", Settings::default());
    let ctx = egui::Context::default();
    crate::glyphs::install(&ctx);
    let width = |app: &mut CwApp, card: &str, px: f32| {
        app.extra.side_card = card.into();
        app.extra.side_px = px;
        let mut taken = 0.0;
        for _ in 0..5 {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1100.0, 700.0),
                )),
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                let before = ui.available_width();
                app.side_panel(ui);
                taken = before - ui.available_width();
            });
            out.textures_delta.clear();
        }
        assert!(
            (app.extra.side_px - px).abs() < 0.6,
            "{card}: stored {}",
            app.extra.side_px
        );
        taken
    };
    let usual = crate::settings::SIDE_PX_DEFAULT;
    for (card, px) in [
        ("qso", usual),
        ("exchange", 340.0),
        ("dx", usual),
        ("qso", usual),
    ] {
        let w = width(&mut app, card, px);
        assert!((w - px).abs() < 0.6, "{card}: {w} and not {px}");
    }
}

#[test]
fn the_qso_notes_are_shown_in_ragchew_by_default_and_a_stored_choice_is_kept() {
    // a settings file without the field (never chosen) shows the card; so do the defaults
    let fresh: Settings = serde_json::from_str("{\"side_card\": \"qso\"}").unwrap();
    assert!(fresh.show_qso_notes && Settings::default().show_qso_notes);
    // a stored choice of "hidden" is kept
    let old: Settings =
        serde_json::from_str("{\"side_card\": \"qso\", \"show_qso_notes\": false}").unwrap();
    assert!(!old.show_qso_notes);
    let mut app = app_in("qso-notes", old);
    assert_eq!(app.extra.side_card, "qso");
    assert!(side_panel_width(&mut app) < 1.0, "hidden: no panel");
    // switched on in the settings window: the card is drawn as before
    app.change(crate::settings_ui::Setting::ShowQsoNotes(true));
    assert!(app.extra.show_qso_notes);
    assert!(side_panel_width(&mut app) > 100.0, "shown");
    // the data is collected while it is hidden
    app.change(crate::settings_ui::Setting::ShowQsoNotes(false));
    assert!(side_panel_width(&mut app) < 1.0);
    // the other cards do not depend on the setting
    app.extra.side_card = "dx".into();
    assert!(side_panel_width(&mut app) > 100.0, "the DX card stays");
}

#[test]
fn a_port_picked_from_the_list_is_stored_like_a_typed_one() {
    let mut app = app_in("tnc-pick", Settings::default());
    app.pick_tnc_port(" COM16 ");
    assert_eq!(app.tnc_edit, "COM16");
    assert_eq!(app.extra.tnc_port, "COM16");
    assert_eq!(app.current_settings().tnc_port, "COM16");
    app.pick_tnc_port("COM3");
    assert_eq!(app.extra.tnc_port, "COM3");
}

#[test]
fn the_mode_switch_of_the_bar_does_what_the_settings_window_does() {
    let mut app = app_in("mode-switch", Settings::default());
    assert_eq!(app.mode, ModeChoice::Single);
    app.pending_mode_send = false;
    app.set_mode(ModeChoice::Single);
    assert!(!app.pending_mode_send, "no change, nothing to send");
    // the same function as the checkbox of the settings window: the engine gets the new
    // mode through `pending_mode_send`, the file gets it through the settings
    app.set_mode(ModeChoice::Multi);
    assert!(app.pending_mode_send);
    assert!(matches!(app.engine_mode(), Mode::Multi { .. }));
    assert_eq!(app.current_settings().mode, "multi");
    assert_eq!(app.mode_label(), txt().mode_multi);
    app.pending_mode_send = false;
    app.set_mode(ModeChoice::Single);
    assert!(app.pending_mode_send);
    assert!(matches!(app.engine_mode(), Mode::Single { .. }));
    assert_eq!(app.current_settings().mode, "single");
    // the warning about the many-signals mode in a single-op contest follows the mode
    let s = Settings {
        mode: "multi".into(),
        ..Settings::default()
    };
    let app = app_in("mode-switch-2", s);
    assert_eq!(app.mode, ModeChoice::Multi);
}

#[test]
fn ctrl_t_flips_the_remembered_on_top_state_of_the_full_window() {
    let mut app = app_in("on-top", Settings::default());
    let ctx = egui::Context::default();
    assert!(!app.on_top_state().0);
    app.toggle_always_on_top(&ctx);
    assert!(app.on_top_state().0);
    assert!(
        app.current_settings().always_on_top,
        "saved with the settings"
    );
    app.toggle_always_on_top(&ctx);
    assert!(!app.on_top_state().0 && !app.current_settings().always_on_top);
}

#[test]
fn the_status_bar_warns_only_for_the_many_signals_mode_of_a_single_ok_contest() {
    let mut app = app_in("rule-warn", Settings::default());
    let entry = |id: &str, rule| cw_lang::contest::ContestEntry {
        mode: cw_lang::contest::ContestMode::Cw,
        id: id.into(),
        name: id.into(),
        exchange: cw_lang::ExchangeFormat::RstAny,
        source: "https://x".into(),
        verified: None,
        notes: String::new(),
        decoder_rule: rule,
        decoder_rule_note: String::new(),
        decoder_rule_source: String::new(),
        decoder_rule_kind: None,
        decoder_rule_date: None,
    };
    app.contest_entries = vec![
        entry("arrl", cw_lang::contest::DecoderRule::SingleOk),
        entry("cqww", cw_lang::contest::DecoderRule::Assisted),
        entry("qrp", cw_lang::contest::DecoderRule::Forbidden),
    ];
    app.extra.profile = ProfileChoice::Contest;
    app.extra.contest_id = "arrl".into();
    app.mode = ModeChoice::Single;
    assert_eq!(app.rule_warning(), None);
    app.mode = ModeChoice::Multi;
    assert!(app.rule_warning().is_some());
    app.extra.contest_id = "cqww".into();
    assert_eq!(app.rule_warning(), None);
    assert!(!app.decoder_forbidden());
    // a contest that forbids decoders says so in every mode, and is no Assisted category
    app.extra.contest_id = "qrp".into();
    app.switch_workspace(crate::workspace::Workspace::Contest);
    app.extra.contest_id = "qrp".into();
    for mode in [ModeChoice::Single, ModeChoice::Multi] {
        app.mode = mode;
        assert!(app.decoder_forbidden() && !app.assisted_tag_shown());
        assert_eq!(app.rule_warning(), None);
    }
    app.extra.rtty_enabled = true;
    assert!(!app.decoder_forbidden());
    app.extra.rtty_enabled = false;
    // the rule is about CW decoders: with the RTTY receiver on there is no warning about the many-signals mode (L7-U6)
    app.extra.contest_id = "arrl".into();
    assert!(app.rule_warning().is_some());
    app.extra.rtty_enabled = true;
    assert_eq!(app.rule_warning(), None);
    app.extra.rtty_enabled = false;
    app.extra.profile = ProfileChoice::General;
    assert_eq!(app.rule_warning(), None);
}

#[test]
fn a_mark_goes_to_the_transcript_and_to_the_session_log() {
    use cw_engine::eventlog::{read_log, LogRecord};
    let d = cw_testkit::temp_dir().join(format!("cw-app-mark-{}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    let mut app = app_in("mark", Settings::default());
    // no session log: it is marked in the window, and the bar says that nothing is written
    app.state.stream_time_s = 40.0;
    app.mark_bad("");
    assert_eq!(app.state.marks, vec![40.0]);
    assert_eq!(app.mark_notice_text(), Some(txt().marked_no_log));
    // with a session log the mark is written with the text
    app.session = Some(
        crate::session::SessionLog::open(&d, 1_700_000_000.0, 8000, "single", "classic").unwrap(),
    );
    app.state.stream_time_s = 55.0;
    app.mark_bad("CQ TEST");
    assert_eq!(app.mark_notice_text(), Some(txt().marked));
    let path = app.session.as_ref().unwrap().path().to_path_buf();
    let recs = read_log(std::io::BufReader::new(std::fs::File::open(path).unwrap())).unwrap();
    assert!(recs.iter().any(|r| matches!(
        r,
        LogRecord::Mark { t, kind, text } if (*t - 55.0).abs() < 1e-9 && kind == "bad" && text == "CQ TEST"
    )));
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn a_session_folder_that_cannot_be_written_is_a_message_and_nothing_else() {
    // a folder below a regular file cannot be created on any system (a made-up absolute
    // path can: on Windows "/proc/..." is a creatable folder on the current drive)
    let blocker = cw_testkit::temp_dir().join(format!("cw-app-{}-no-such-dir", std::process::id()));
    std::fs::write(&blocker, b"").unwrap();
    let unwritable = blocker.join("sessions").to_string_lossy().into_owned();
    let mut app = app_in(
        "sess-err",
        Settings {
            session_dir: unwritable.clone(),
            ..Settings::default()
        },
    );
    app.start_session(8000);
    assert!(app.session.is_none());
    assert!(app
        .ui_error
        .as_deref()
        .is_some_and(|e| e.contains("no-such-dir")));
    // switched off: nothing is tried, nothing is said
    let mut app = app_in(
        "sess-off",
        Settings {
            session_log: false,
            session_dir: unwritable,
            ..Settings::default()
        },
    );
    app.start_session(8000);
    assert!(app.session.is_none() && app.ui_error.is_none());
    std::fs::remove_file(&blocker).ok();
}

#[test]
fn an_alarm_is_written_to_the_session_log() {
    use cw_engine::eventlog::{read_log, LogRecord};
    let d = cw_testkit::temp_dir().join(format!("cw-app-alarm-{}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    let mut app = app_in(
        "alarm",
        Settings {
            my_call: "SP9XYZ".into(),
            ..Settings::default()
        },
    );
    app.configure_alerts();
    app.session = Some(
        crate::session::SessionLog::open(&d, 1_700_000_000.0, 8000, "single", "classic").unwrap(),
    );
    app.apply_event(EngineEvent::ChannelOpened {
        channel: 1,
        freq_hz: 600.0,
        time_s: 0.0,
    });
    for (i, tok) in cw_core::token::encode("SP9XYZ ")
        .unwrap()
        .into_iter()
        .enumerate()
    {
        app.apply_event(EngineEvent::Char {
            channel: 1,
            ch: cw_core::decoder::DecodedChar::new(tok, 1.0 + 0.1 * i as f64, 0.9),
        });
    }
    app.apply_event(EngineEvent::Status {
        stream_time_s: 5.0,
        channels: Vec::new(),
        recording_s: None,
        input_peak_dbfs: -30.0,
    });
    let path = app.session.as_ref().unwrap().path().to_path_buf();
    let recs = read_log(std::io::BufReader::new(std::fs::File::open(path).unwrap())).unwrap();
    assert!(
        recs.iter().any(|r| matches!(r, LogRecord::Mycall { kind, heard, .. } if kind == "exact" && heard == "SP9XYZ")),
        "{recs:?}"
    );
    std::fs::remove_dir_all(&d).ok();
}

/// The callsign that only the second opinion has, and after it the similar one of the first reading: the session log has each as what it is (T67.16).
#[test]
fn both_readings_of_a_call_are_in_the_session_log() {
    use cw_core::decoder::DecodedChar;
    use cw_core::token::{encode, SPACE};
    use cw_engine::eventlog::{read_log, LogRecord};
    let d = cw_testkit::temp_dir().join(format!("cw-app-two-alarms-{}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    let settings = Settings {
        my_call: "SP9XYZ".into(),
        ..Settings::default()
    };
    let mut app = app_in("two-alarms", settings);
    app.configure_alerts();
    app.session = Some(
        crate::session::SessionLog::open(&d, 1_700_000_000.0, 8000, "single", "classic").unwrap(),
    );
    let text = |text: &str| -> Vec<DecodedChar> {
        let of = |(i, token)| DecodedChar::new(token, 1.0 + 0.1 * i as f64, 0.9);
        let tokens = encode(text).unwrap();
        tokens.into_iter().enumerate().map(of).collect()
    };
    let last = |t: f64, chars| EngineEvent::FinalText {
        channel: 1,
        t,
        chars,
        calls: vec![],
    };
    app.apply_event(EngineEvent::ChannelOpened {
        channel: 1,
        freq_hz: 600.0,
        time_s: 0.0,
    });
    app.apply_event(last(0.0, vec![]));
    let raw = |ch| EngineEvent::Char { channel: 1, ch };
    for ch in text("TEST SP9XYG") {
        app.apply_event(raw(ch));
    }
    app.apply_event(last(4.0, text("TEST SP9XYZ")));
    // the end of the last word of the first reading is known only after the final text
    app.apply_event(raw(DecodedChar::new(SPACE, 6.0, 1.0)));
    let path = app.session.as_ref().unwrap().path().to_path_buf();
    let recs = read_log(std::io::BufReader::new(std::fs::File::open(path).unwrap())).unwrap();
    let alarm = |r: &LogRecord| match r {
        LogRecord::Mycall { kind, heard, .. } => Some(format!("{kind} {heard}")),
        _ => None,
    };
    let alarms: Vec<String> = recs.iter().filter_map(alarm).collect();
    assert_eq!(alarms, ["exact SP9XYZ", "near SP9XYG"]);
    std::fs::remove_dir_all(&d).ok();
}

/// The TNC port opens in a helper thread (T12.6): frames go on until it is open (at most 5 s).
#[cfg(unix)]
fn wait_tnc_open(app: &mut CwApp) {
    let t0 = std::time::Instant::now();
    app.drain_events();
    while !app.tnc.is_open() && t0.elapsed() < std::time::Duration::from_secs(5) {
        std::thread::sleep(std::time::Duration::from_millis(5));
        app.drain_events();
    }
}

#[cfg(unix)]
#[test]
fn tnc_port_is_open_only_while_decoding_in_single_mode() {
    let d = cw_testkit::temp_dir().join(format!("cw-app-tnc-wire-{}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    std::fs::create_dir_all(&d).unwrap();
    let port = cw_testkit::FifoCapture::new(d.join("com16"));
    let settings = Settings {
        tnc_port: port.name().into(),
        decoder_single: "classic".into(),
        ..Settings::default()
    };
    let mut app = app_in("tnc-wire", settings);
    app.drain_events();
    assert!(!app.tnc.is_open(), "not decoding: closed");
    // 2 s of silence from a file, paced like a real source
    let wav = d.join("silence.wav");
    cw_sim::wav::write_wav_i16(&wav, &vec![0.0; 16000], 8000).unwrap();
    app.wav_path = wav.to_str().unwrap().into();
    app.start_file();
    app.wait_for_engine();
    assert!(app.worker.is_some(), "{:?}", app.ui_error);
    wait_tnc_open(&mut app);
    assert!(app.tnc.is_open(), "{:?}", app.ui_error);
    // multi-signal mode: closed
    app.mode = ModeChoice::Multi;
    app.drain_events();
    assert!(!app.tnc.is_open());
    app.mode = ModeChoice::Single;
    wait_tnc_open(&mut app);
    assert!(app.tnc.is_open());
    app.stop();
    assert!(!app.tnc.is_open(), "stopped: closed");
    assert!(app.ui_error.is_none(), "{:?}", app.ui_error);
    port.finish();
    std::fs::remove_dir_all(&d).ok();
}

#[cfg(unix)]
#[test]
fn disconnect_closes_the_port_at_once_and_connect_opens_it_again() {
    use crate::tnc::TncState;
    let d = cw_testkit::temp_dir().join(format!("cw-app-tnc-btn-{}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    std::fs::create_dir_all(&d).unwrap();
    let port = cw_testkit::FifoCapture::new(d.join("com17"));
    let settings = Settings {
        tnc_port: port.name().into(),
        decoder_single: "classic".into(),
        ..Settings::default()
    };
    let mut app = app_in("tnc-btn", settings);
    assert_eq!(app.tnc_state(), TncState::Waiting);
    let wav = d.join("silence.wav");
    cw_sim::wav::write_wav_i16(&wav, &vec![0.0; 16000], 8000).unwrap();
    app.wav_path = wav.to_str().unwrap().into();
    app.start_file();
    app.wait_for_engine();
    wait_tnc_open(&mut app);
    assert_eq!(app.tnc_state(), TncState::Connected(port.name().into()));
    // Disconnect: closed now, and the following frames do not open it again
    app.tnc_disconnect();
    assert!(!app.tnc.is_open());
    assert_eq!(app.tnc_state(), TncState::Disconnected);
    for _ in 0..3 {
        app.drain_events();
    }
    assert!(!app.tnc.is_open(), "stays closed while decoding goes on");
    // other settings changes do not bring it back
    app.change(crate::settings_ui::Setting::Afc(false));
    app.change(crate::settings_ui::Setting::CaptureHz(150.0));
    app.drain_events();
    assert_eq!(app.tnc_state(), TncState::Disconnected);
    // Connect: open again in the next frame
    app.tnc_connect();
    wait_tnc_open(&mut app);
    assert_eq!(app.tnc_state(), TncState::Connected(port.name().into()));
    app.stop();
    port.finish();
    // a port that cannot be opened is an error with the message, until Connect retries
    let mut bad = app_in(
        "tnc-btn-bad",
        Settings {
            tnc_port: d.join("missing").to_str().unwrap().into(),
            decoder_single: "classic".into(),
            ..Settings::default()
        },
    );
    bad.wav_path = wav.to_str().unwrap().into();
    bad.start_file();
    bad.wait_for_engine();
    let t0 = std::time::Instant::now();
    while !matches!(bad.tnc_state(), TncState::Error(_)) && t0.elapsed().as_secs() < 5 {
        std::thread::sleep(std::time::Duration::from_millis(5));
        bad.drain_events();
    }
    assert!(
        matches!(bad.tnc_state(), TncState::Error(_)),
        "{:?}",
        bad.tnc_state()
    );
    bad.tnc_disconnect();
    assert_eq!(bad.tnc_state(), TncState::Disconnected);
    bad.stop();
    std::fs::remove_dir_all(&d).ok();
}

/// T12.6 review, W1 UX 2026-12-08: a silent TNC port (N1MM not open yet) is the waiting state ("waiting for
/// N1MM", amber in the bar and the tab), not a red banner, and it goes away by itself when the other side comes back.
#[cfg(unix)]
#[test]
fn the_banner_of_a_silent_tnc_port_goes_away_when_the_other_side_comes_back() {
    use crate::error_ui::Fix;
    use crate::tnc::TncState;
    let d = cw_testkit::temp_dir().join(format!("cw-app-tnc-back-{}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    std::fs::create_dir_all(&d).unwrap();
    let fifo = d.join("com15");
    assert!(std::process::Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .unwrap()
        .success());
    let settings = Settings {
        tnc_port: fifo.to_str().unwrap().into(),
        decoder_single: "classic".into(),
        ..Settings::default()
    };
    let mut app = app_in("tnc-back", settings);
    let wav = d.join("silence.wav");
    cw_sim::wav::write_wav_i16(&wav, &vec![0.0; 16000], 8000).unwrap();
    app.wav_path = wav.to_str().unwrap().into();
    app.start_file();
    app.wait_for_engine();
    // nobody reads the pipe: after the open limit the port is "not answering"
    let t0 = std::time::Instant::now();
    while app.tnc_error.is_none() && t0.elapsed() < std::time::Duration::from_secs(8) {
        std::thread::sleep(std::time::Duration::from_millis(10));
        app.drain_events();
    }
    assert!(app.tnc_error.is_some(), "no message about the silent port");
    assert!(
        app.ui_error.is_none(),
        "not an interface error: {:?}",
        app.ui_error
    );
    // N1MM is opened after the decoder as a rule: no banner over the waterfall, a state in the bar
    assert!(app.tnc_waiting());
    assert!(app.banner_errors().is_empty(), "{:?}", app.banner_errors());
    assert_eq!(app.tnc_state(), TncState::WaitingForN1mm);
    let (label, _) = app.tnc_state_now();
    assert!(
        label.starts_with('◐') && label.ends_with(crate::strings::s().tnc_waiting_word),
        "{label}"
    );
    assert!(app.tnc_wait_hover().is_some_and(|h| h.contains("N1MM")));
    // a port that cannot be opened is an error, with the banner
    app.tnc_error = Some("TNC port x: No such file".into());
    app.tnc.sync(None);
    let errors = app.banner_errors();
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert_eq!(errors[0].fix, Fix::None, "no \"pick input\" for a port");
    assert!(matches!(app.tnc_state(), TncState::Error(_)));
    app.tnc_error = None;
    // N1MM opens its side: the port opens by itself and the message goes
    let _other_side = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&fifo)
        .unwrap();
    wait_tnc_open(&mut app);
    assert!(app.tnc.is_open());
    assert!(app.tnc_error.is_none(), "{:?}", app.tnc_error);
    assert!(app.banner_errors().is_empty());
    assert!(matches!(app.tnc_state(), TncState::Connected(_)));
    app.stop();
    std::fs::remove_dir_all(&d).ok();
}

/// T12.6 review: an old TNC error does not stay when the port is not wanted (not decoding, many signals).
#[test]
fn a_tnc_error_is_forgotten_when_the_port_is_not_wanted() {
    let mut app = app_in("tnc-forget", Settings::default());
    app.extra.tnc_port = "COM16".into();
    app.tnc_error = Some("TNC port COM16 not answering".into());
    app.drain_events();
    assert!(app.tnc_error.is_none(), "not decoding: no port, no error");
    assert_eq!(app.tnc_state(), crate::tnc::TncState::Waiting);
}

/// S8: with the window minimized eframe calls only `logic`; it must receive the events.
#[test]
fn events_are_received_without_the_ui_running() {
    let mut app = app_in("hidden-drain", Settings::default());
    let wav = cw_testkit::temp_dir().join(format!("cw-app-hidden-{}.wav", std::process::id()));
    cw_sim::wav::write_wav_i16(&wav, &vec![0.0; 8000 * 4], 8000).unwrap();
    app.wav_path = wav.to_str().unwrap().into();
    app.start_file();
    app.wait_for_engine();
    assert!(app.worker.is_some(), "{:?}", app.ui_error);
    let ctx = egui::Context::default();
    let t0 = std::time::Instant::now();
    // only `drain_while_hidden` (what `logic` does) is called: never `ui` or `drain_events`
    while app.state.stream_time_s <= 0.0 && t0.elapsed() < Duration::from_secs(10) {
        app.drain_while_hidden(&ctx);
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(app.state.stream_time_s > 0.0, "no event was received");
    assert!(
        app.state.waterfall.version() > 0,
        "no spectrum row was received"
    );
    app.stop();
    assert!(app.ui_error.is_none(), "{:?}", app.ui_error);
    std::fs::remove_file(&wav).ok();
}

#[test]
fn the_exchange_card_knows_the_format_without_the_settings_window() {
    let d = cw_testkit::temp_dir().join(format!("cw-app-exch-fmt-{}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    let mut s = Settings::default();
    s.normalize_workspaces();
    s.switch_workspace(crate::workspace::Workspace::Contest);
    s.contest_id = "cqww-cw".into();
    s.exchange = ExchangeChoice::Zone;
    let mut app = CwApp::with_settings(s, d.join("settings.json"));
    assert_eq!(
        app.exchange_format(),
        cw_lang::exchange::ExchangeFormat::RstAny
    );
    app.ensure_profile_note();
    assert_eq!(
        app.exchange_format(),
        cw_lang::exchange::ExchangeFormat::RstZone
    );
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn switching_the_area_gives_the_profile_of_that_area_and_keeps_the_text() {
    let d = cw_testkit::temp_dir().join(format!("cw-app-ws-switch-{}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    let mut s = Settings::default();
    s.normalize_workspaces();
    s.switch_workspace(crate::workspace::Workspace::Contest);
    s.contest_id = "cqww-cw".into();
    s.switch_workspace(crate::workspace::Workspace::Dx);
    s.dx_call = "ZL7DX".into();
    s.switch_workspace(crate::workspace::Workspace::Ragchew);
    let mut app = CwApp::with_settings(s, d.join("settings.json"));
    app.state.apply(EngineEvent::ChannelOpened {
        channel: 0,
        freq_hz: 600.0,
        time_s: 0.0,
    });
    app.state.apply(EngineEvent::Char {
        channel: 0,
        ch: cw_core::decoder::DecodedChar::new(6, 1.0, 1.0),
    });
    let profile = |a: &CwApp| a.current_settings().context_profile(None, &a.cwd).0;
    assert_eq!(profile(&app), cw_engine::ContextProfile::General);
    app.switch_workspace(crate::workspace::Workspace::Dx);
    assert_eq!(
        profile(&app),
        cw_engine::ContextProfile::Dx {
            dx_call: Some("ZL7DX".into())
        }
    );
    app.switch_workspace(crate::workspace::Workspace::Contest);
    assert!(matches!(
        profile(&app),
        cw_engine::ContextProfile::Contest { .. }
    ));
    assert_eq!(app.extra.contest_id, "cqww-cw");
    // the text stays and every switch leaves a line in the transcript
    assert_eq!(app.state.channels[0].chars.len(), 1);
    assert_eq!(app.state.dividers.len(), 2);
    assert!(
        app.state.dividers[0].text.contains("DX") && app.state.dividers[0].text.contains("ZL7DX")
    );
    assert!(app.state.dividers[1].text.contains("Contest"));
    // switching to the area that is active changes nothing
    app.switch_workspace(crate::workspace::Workspace::Contest);
    assert_eq!(app.state.dividers.len(), 2);
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn size_keys_step_by_two_within_the_range() {
    assert!((SizeKey::Bigger.apply(20.0) - 22.0).abs() < 1e-6);
    assert!((SizeKey::Smaller.apply(20.0) - 18.0).abs() < 1e-6);
    assert!((SizeKey::Smaller.apply(12.0) - 12.0).abs() < 1e-6);
    assert!((SizeKey::Bigger.apply(48.0) - 48.0).abs() < 1e-6);
    assert!((SizeKey::Reset.apply(40.0) - 20.0).abs() < 1e-6);
}

#[test]
fn decoder_choice_is_remembered_per_mode() {
    let mut app = app_in("remember", Settings::default());
    app.decoder_by_mode[0] = DecoderChoice::Classic;
    app.mode = ModeChoice::Multi;
    let s = app.current_settings();
    assert_eq!(s.decoder_single, "classic");
    assert_eq!(s.decoder_multi, "neural-s");
    assert_eq!(s.mode, "multi");
}

#[test]
fn default_settings_without_models_say_so_and_with_small_model_use_it() {
    let d = cw_testkit::temp_dir().join(format!("cw-app-t151-{}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    let m = d.join("models").join("cw-v1-s-v7");
    std::fs::create_dir_all(&m).unwrap();
    std::fs::write(m.join("model.onnx"), b"x").unwrap();
    std::fs::write(m.join("model.json"), b"{}").unwrap();
    let mut app = app_in(
        "t151",
        Settings {
            models_dir: d.join("models").to_str().unwrap().into(),
            ..Settings::default()
        },
    );
    app.exe_dir = None;
    app.refresh_models();
    assert!(app.missing_model_message().is_none());
    match app.effective_decoder() {
        DecoderKind::Neural { model_dir } => assert!(model_dir.ends_with("cw-v1-s-v7")),
        other => panic!("{other:?}"),
    }
    // an old file with neural-l (the retired large model) loads as the small model
    let old = Settings {
        decoder_single: "neural-l".into(),
        models_dir: "/nonexistent".into(),
        ..Settings::default()
    };
    let app = app_in("t151-old", old);
    assert_eq!(app.decoder_by_mode[0], DecoderChoice::NeuralSmall);
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn missing_model_falls_back_to_classic() {
    let mut app = app_in(
        "fallback",
        Settings {
            models_dir: "/nonexistent".into(),
            ..Settings::default()
        },
    );
    app.exe_dir = None;
    app.refresh_models();
    assert!(!app.available(DecoderChoice::NeuralSmall));
    assert!(app.available(DecoderChoice::Classic));
    assert!(app.missing_model_message().unwrap().contains("cw-v1-s-v7"));
    assert_eq!(app.effective_decoder(), DecoderKind::Classic);
}

#[test]
fn settings_are_restored_into_the_window() {
    let s = Settings {
        device: Some("USB".into()),
        mode: "multi".into(),
        target_hz: 745.0,
        decoder_multi: "classic".into(),
        max_channels: 4,
        ..Settings::default()
    };
    let app = app_in("restore", s.clone());
    assert_eq!(app.current_settings(), s);
    assert_eq!(app.engine_mode(), Mode::Multi { max_channels: 4 });
}

#[test]
fn changes_are_saved_once() {
    let mut app = app_in("save", Settings::default());
    app.save_if_changed();
    assert!(
        !app.settings_path.exists(),
        "unchanged settings are not written"
    );
    app.freq_hz = 720.0;
    app.save_if_changed();
    assert!((Settings::load_checked(&app.settings_path).0.target_hz - 720.0).abs() < 1e-9);
    std::fs::remove_file(&app.settings_path).unwrap();
    app.save_if_changed();
    assert!(!app.settings_path.exists(), "nothing new, nothing written");
}

#[test]
fn a_local_rtty_wav_reaches_the_desktop_transcript() {
    use cw_sim::rtty::{render, RttyScenario};
    let text = "CQ TEST RTTY CQ TEST RTTY";
    let (audio, _) = render(&RttyScenario::clean(text, 21)).unwrap();
    let wav = cw_testkit::temp_dir().join(format!("cw-app-rtty-{}.wav", std::process::id()));
    cw_sim::wav::write_wav_i16(&wav, &audio, 8000).unwrap();
    let mut app = app_in(
        "rtty-file",
        Settings {
            rtty_enabled: true,
            ..Settings::default()
        },
    );
    app.wav_path = wav.to_string_lossy().into_owned();
    app.start_file();
    app.wait_for_engine();
    assert!(app.worker.is_some(), "{:?}", app.ui_error);
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    while std::time::Instant::now() < deadline {
        app.drain_events();
        if app.state.channels.iter().any(|c| c.closed) {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    app.stop();
    std::fs::remove_file(wav).unwrap();
    let channel = &app.state.channels[0];
    assert_eq!(cw_core::decoder::chars_to_string(&channel.chars), text);
    assert_eq!(channel.freq_hz, 2210.0);
    app.set_mode(ModeChoice::Single);
    assert!(app.effective_rtty().is_none());
}

/// One frame of the waterfall panel in a 1000x600 window with the given pointer events.
fn waterfall_frame(app: &mut CwApp, ctx: &egui::Context, events: Vec<egui::Event>) {
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1000.0, 600.0),
        )),
        events,
        ..Default::default()
    };
    let mut out = ctx.run_ui(input, |ui| app.waterfall_panel(ui));
    out.textures_delta.clear();
}

#[test]
fn rtty_and_cw_switch_both_ways_and_the_mode_label_follows() {
    let mut app = app_in("rtty-toggle", Settings::default());
    assert!(!app.extra.rtty_enabled);
    assert!(app.effective_rtty().is_none());
    app.set_mode(ModeChoice::Multi);
    app.set_rtty(true);
    assert!(app.extra.rtty_enabled);
    assert_eq!(app.mode, ModeChoice::Single, "RTTY is a one-signal view");
    assert_eq!(app.mode_label(), txt().mode_rtty);
    assert!(app.effective_rtty().is_some());
    assert!(app.missing_model_message().is_none(), "no model in RTTY");
    // T52.4: RTTY marks need the book alone, no context and no model
    app.book_report = crate::bookinfo::BookReport::Loaded {
        path: "data/MASTER.SCP".into(),
        count: 3,
        release: None,
    };
    assert_eq!(
        app.marks_note(),
        None,
        "the book is there: the marks can appear"
    );
    assert_eq!(app.extra.alt_policy().mode, crate::textpanel::AltMode::Off);
    app.set_rtty(false);
    assert!(app.effective_rtty().is_none());
    assert_eq!(app.mode_label(), txt().mode_single);
    // the CW buttons of the bar leave RTTY too
    app.set_rtty(true);
    app.set_mode(ModeChoice::Multi);
    assert!(!app.extra.rtty_enabled);
    assert_eq!(app.mode, ModeChoice::Multi);
}

#[test]
fn rtty_settings_survive_a_save_and_load_and_a_bad_file_is_repaired() {
    let mut app = app_in("rtty-save", Settings::default());
    app.set_rtty(true);
    app.extra.rtty = cw_rtty::RttyConfig {
        center_hz: 1500.0,
        shift_hz: 200.0,
        baud: 50.0,
        reverse: true,
        usos: false,
    };
    app.save_now();
    let loaded = Settings::load_checked(&app.settings_path).0;
    assert!(loaded.rtty_enabled);
    assert_eq!(loaded.rtty, app.extra.rtty);
    assert!(!loaded.rtty.usos && loaded.rtty.reverse);
    let restored = CwApp::with_settings(loaded, app.settings_path.clone());
    assert_eq!(restored.current_settings().rtty, app.extra.rtty);
    // a file from outside the supported ranges: the centre is fitted, a rate that is not accepted falls back
    // to the default, the rest stays
    let bad: Settings = serde_json::from_str(
        r#"{"rtty_enabled": true, "mode": "multi", "rtty": {"center_hz": 99999.0, "baud": -5.0, "shift_hz": 425.0}}"#,
    )
    .unwrap();
    let bad = bad.sanitized();
    assert!(bad.rtty.tuning_ok());
    assert!((bad.rtty.shift_hz - 425.0).abs() < 1e-9);
    assert!((bad.rtty.baud - cw_rtty::config::RTTY_BAUD).abs() < 1e-9);
    assert_eq!(bad.mode, "single", "RTTY is a one-signal view");
    // an old file without the fields means CW
    let old: Settings = serde_json::from_str(r#"{"mode": "single"}"#).unwrap();
    assert!(!old.rtty_enabled && old.rtty == cw_rtty::RttyConfig::default());
}

#[test]
fn a_change_that_puts_a_rtty_tone_out_of_band_is_rejected_by_every_path() {
    let mut app = app_in("rtty-range", Settings::default());
    app.set_rtty(true);
    app.extra.rtty.shift_hz = 850.0;
    app.extra.rtty.center_hz = 2210.0;
    let before = app.extra.rtty.clone();
    // the click at 3700 Hz (the mark there, the space 850 Hz higher), the wheel and the shortcut steps far out
    app.listen_to(3700.0);
    let untouched = |a: &cw_rtty::RttyConfig, b: &cw_rtty::RttyConfig| {
        (a.center_hz - b.center_hz).abs() < 1e-9
            && (a.shift_hz - b.shift_hz).abs() < 1e-9
            && (a.baud - b.baud).abs() < 1e-9
            && a.reverse == b.reverse
    };
    assert!(untouched(&app.extra.rtty, &before), "click rejected");
    assert!(app.rtty_note_text().is_some(), "the status bar says why");
    assert!(!app.set_rtty_center(app.extra.rtty.center_hz + 10_000.0));
    assert!(!app.set_rtty_center(f64::NAN));
    app.listen_to(f64::NAN);
    assert!(!app.set_rtty_mark(50.0));
    app.extra.rtty.center_hz = 3475.0;
    assert!(
        !app.set_rtty_shift(900.0),
        "a wider shift at the edge is rejected"
    );
    assert!((app.extra.rtty.shift_hz - 850.0).abs() < 1e-9);
    // a click inside the band is taken, and the mark is there
    app.extra.rtty.center_hz = 2210.0;
    app.listen_to(1000.0);
    assert!((app.extra.rtty.mark_hz() - 1000.0).abs() < 1e-9);
    assert!(app.extra.rtty.tuning_ok());
    assert!(!app.pending_mode_send, "CW target is not touched");
}

#[test]
fn a_narrow_preset_at_the_band_edge_fits_the_centre_too() {
    let mut app = app_in("rtty-preset-narrow", Settings::default());
    app.set_rtty(true);
    assert!(app.set_rtty_mark(3715.0), "mark 3715 Hz at 170 Hz is legal");
    app.pick_rtty_shift(240.0);
    assert!(app.extra.rtty.tuning_ok());
    assert!(
        app.rtty_note_text().is_some(),
        "the mark moved: a note says so"
    );
    assert!(
        app.set_rtty_center(app.extra.rtty.center_hz - 10.0),
        "the wheel works again"
    );
}

#[test]
fn a_typed_mark_of_1500_is_taken_whole() {
    let mut app = app_in("rtty-typed", Settings::default());
    app.set_rtty(true);
    assert!(app.set_rtty_mark(1500.0));
    assert!((app.extra.rtty.mark_hz() - 1500.0).abs() < 1e-9);
}

#[test]
fn a_shift_preset_fits_the_centre_and_says_so() {
    let mut app = app_in("rtty-preset", Settings::default());
    app.set_rtty(true);
    app.extra.rtty.center_hz = 3800.0;
    app.pick_rtty_shift(850.0);
    assert!(app.extra.rtty.tuning_ok());
    assert!((app.extra.rtty.center_hz - 3475.0).abs() < 1e-9);
    let note = app.rtty_note_text().expect("a note");
    assert!(
        note.contains("1050") || note.contains("3475") || note.contains("3050"),
        "{note}"
    );
    // a preset that does not move the centre says nothing
    let mut app = app_in("rtty-preset2", Settings::default());
    app.set_rtty(true);
    app.pick_rtty_shift(425.0);
    assert!(app.rtty_note_text().is_none());
}

#[test]
fn the_mark_is_at_the_click_for_both_polarities() {
    let mut app = app_in("rtty-mark", Settings::default());
    app.set_rtty(true);
    app.listen_to(1500.0);
    assert!((app.extra.rtty.mark_hz() - 1500.0).abs() < 1e-9);
    assert!(
        (app.extra.rtty.space_hz() - 1670.0).abs() < 1e-9,
        "NOR: space above the mark"
    );
    app.extra.rtty.reverse = true;
    app.listen_to(1500.0);
    assert!((app.extra.rtty.mark_hz() - 1500.0).abs() < 1e-9);
    assert!(
        (app.extra.rtty.space_hz() - 1330.0).abs() < 1e-9,
        "REV: space below the mark"
    );
}

#[test]
fn a_click_in_the_waterfall_puts_the_rtty_mark_there_and_the_cw_target_stays() {
    let ctx = egui::Context::default();
    crate::glyphs::install(&ctx);
    let mut app = app_in("rtty-click", Settings::default());
    app.set_rtty(true);
    let cw_target = app.freq_hz;
    waterfall_frame(&mut app, &ctx, vec![]);
    let pos = egui::pos2(500.0, 100.0);
    let button = |pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    waterfall_frame(&mut app, &ctx, vec![egui::Event::PointerMoved(pos)]);
    waterfall_frame(&mut app, &ctx, vec![button(true)]);
    waterfall_frame(&mut app, &ctx, vec![button(false)]);
    let middle = crate::waterfall::hover_freq(0.5);
    let mark = app.extra.rtty.mark_hz();
    assert!(
        (mark - middle).abs() < 80.0 && (mark - 2125.0).abs() > 1.0,
        "mark {mark}, middle of the image {middle}"
    );
    assert_eq!(app.freq_hz, cw_target, "the CW target is not touched");
    assert!(app.extra.rtty.validate().is_ok());
}

#[test]
fn the_waterfall_shows_both_rtty_tones_of_the_default_pair() {
    use crate::waterfall::{hover_freq, hz_to_frac};
    let c = cw_rtty::RttyConfig::default();
    for hz in [
        c.center_hz - c.shift_hz / 2.0,
        c.center_hz + c.shift_hz / 2.0,
    ] {
        let f = hz_to_frac(hz);
        assert!((0.0..=1.0).contains(&f), "{hz} Hz is off the image: {f}");
        assert!((hover_freq(f) - hz).abs() < 8.0);
    }
    assert!((c.center_hz - c.shift_hz / 2.0 - 2125.0).abs() < 1e-9);
    assert!((c.center_hz + c.shift_hz / 2.0 - 2295.0).abs() < 1e-9);
}

#[test]
fn the_tnc_is_not_opened_in_rtty() {
    let settings = Settings {
        tnc_port: "COM16".into(),
        ..Settings::default()
    };
    let mut app = app_in("rtty-tnc", settings);
    // a running engine is what `tnc_wanted` looks at: start one on 2 s of silence
    let wav = cw_testkit::temp_dir().join(format!("cw-app-rtty-tnc-{}.wav", std::process::id()));
    cw_sim::wav::write_wav_i16(&wav, &vec![0.0; 16000], 8000).unwrap();
    app.wav_path = wav.to_string_lossy().into_owned();
    app.start_file();
    app.wait_for_engine();
    assert!(app.worker.is_some(), "{:?}", app.ui_error);
    assert_eq!(app.tnc_wanted().as_deref(), Some("COM16"));
    app.set_rtty(true);
    assert_eq!(app.tnc_wanted(), None, "text of RTTY does not go to N1MM");
    app.stop();
    std::fs::remove_file(wav).ok();
}

#[test]
fn a_drag_of_the_rtty_centre_retunes_the_engine_only_when_it_ends() {
    let mut app = app_in("rtty-drag", Settings::default());
    app.set_rtty(true);
    app.rtty_applied = app.extra.rtty.clone();
    let before = app.effective_rtty();
    app.freq_editing = true;
    app.extra.rtty.center_hz = 1900.0;
    app.sync_engine(app.effective_decoder());
    assert_eq!(app.effective_rtty(), before, "still dragging: not applied");
    app.freq_editing = false;
    app.sync_engine(app.effective_decoder());
    assert_eq!(app.effective_rtty().map(|c| c.center_hz), Some(1900.0));
}

#[test]
fn the_engine_gets_the_rtty_receiver_through_the_config_and_the_command() {
    let mut app = app_in("rtty-cfg", Settings::default());
    assert!(app.current_settings().to_engine_config(8000).rtty.is_none());
    app.set_rtty(true);
    let cfg = app.current_settings().to_engine_config(8000);
    assert_eq!(cfg.rtty, Some(app.extra.rtty.clone()));
    assert!(matches!(
        cfg.decoder,
        DecoderKind::Classic | DecoderKind::Neural { .. }
    ));
}

#[test]
fn rtty_text_keeps_the_confidence_of_the_decoder_and_has_no_runner_up_marks() {
    use crate::revision::DChar;
    use crate::textpanel::{display_spans, Policy};
    let ch = |t: &str, confidence: f32| DChar {
        text: t.into(),
        confidence,
        rev: None,
        changed: false,
        mark: None,
        alarm: None,
        unsettled: false,
        turned: false,
        begins: false,
        alt: None,
        second: None,
    };
    let chars = vec![ch("C", 0.95), ch("Q", 0.30)];
    let spans = display_spans(&chars, &[], &Policy::default());
    assert!(spans
        .iter()
        .any(|s| s.low_confidence && s.text.contains('Q')));
    assert!(spans
        .iter()
        .any(|s| !s.low_confidence && s.text.contains('C')));
    assert!(spans.iter().all(|s| s.alt_mark.is_none()));
}

#[test]
fn the_about_is_a_tab_of_the_settings_and_has_no_window_of_its_own() {
    let mut app = app_in("about", Settings::default());
    let ctx = egui::Context::default();
    crate::glyphs::install(&ctx);
    assert!(SettingsTab::ALL.contains(&SettingsTab::About));
    assert_eq!(SettingsTab::parse("about"), Some(SettingsTab::About));
    assert!(!crate::strings::s().about_btn.is_empty() && !crate::strings::s().about_tip.is_empty());
    app.settings_open = true;
    app.settings_tab = SettingsTab::About;
    for _ in 0..2 {
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1000.0, 700.0),
                )),
                ..Default::default()
            },
            |ui| {
                let c = ui.ctx().clone();
                app.settings_window(&c);
            },
        );
        out.textures_delta.clear();
    }
    assert!(
        app.settings_open,
        "drawing the About tab keeps the settings open"
    );
    assert!(
        app.tutorial.is_none(),
        "the tutorial starts only from its button"
    );
}

#[test]
fn one_decoder_choice_sets_both_modes_until_the_many_mode_is_set_apart() {
    let mut app = app_in("decoder-linked", Settings::default());
    app.decoder_by_mode = [DecoderChoice::NeuralSmall; 2];
    app.choose_decoder(0, DecoderChoice::Classic);
    assert_eq!(
        app.decoder_by_mode,
        [DecoderChoice::Classic; 2],
        "linked: both change"
    );
    // the separate choice of the many-signal mode (advanced) unlinks them
    app.choose_decoder(1, DecoderChoice::NeuralSmall);
    assert_eq!(
        app.decoder_by_mode,
        [DecoderChoice::Classic, DecoderChoice::NeuralSmall]
    );
    app.choose_decoder(0, DecoderChoice::NeuralSmall);
    assert_eq!(
        app.decoder_by_mode,
        [DecoderChoice::NeuralSmall; 2],
        "equal again: linked again"
    );
    app.choose_decoder(0, DecoderChoice::Classic);
    app.choose_decoder(1, DecoderChoice::NeuralSmall);
    app.choose_decoder(0, DecoderChoice::NeuralSmall);
    assert_eq!(app.decoder_by_mode[0], app.decoder_by_mode[1]);
}

#[test]
fn ctrl_m_toggles_one_and_many_and_ctrl_y_toggles_rtty() {
    let mut app = app_in("cycle-mode", Settings::default());
    assert!(app.mode == ModeChoice::Single && !app.extra.rtty_enabled);
    app.toggle_one_many();
    assert!(app.mode == ModeChoice::Multi && !app.extra.rtty_enabled);
    app.toggle_one_many();
    assert!(
        app.mode == ModeChoice::Single && !app.extra.rtty_enabled,
        "Ctrl+M never passes through RTTY (it would pass through the Assisted receiver)"
    );
    app.toggle_rtty();
    assert!(app.extra.rtty_enabled, "Ctrl+Y: RTTY");
    app.toggle_one_many();
    assert!(
        app.mode == ModeChoice::Single && !app.extra.rtty_enabled,
        "Ctrl+M from RTTY: one signal"
    );
    app.toggle_one_many();
    app.toggle_rtty();
    assert!(app.extra.rtty_enabled);
    app.toggle_rtty();
    assert!(
        app.mode == ModeChoice::Single && !app.extra.rtty_enabled,
        "Ctrl+Y again: CW"
    );
}

#[test]
fn every_tab_draws_with_the_advanced_sections_open_and_closed() {
    use crate::settings_ui::SettingsTab;
    for open in [false, true] {
        for rtty in [false, true] {
            let mut app = app_in("tabs-advanced", Settings::default());
            app.advanced_open = open;
            app.extra.rtty_enabled = rtty;
            app.settings_open = true;
            let ctx = egui::Context::default();
            crate::glyphs::install(&ctx);
            for tab in SettingsTab::ALL {
                app.settings_tab = tab;
                for _ in 0..2 {
                    let mut out = ctx.run_ui(
                        egui::RawInput {
                            screen_rect: Some(egui::Rect::from_min_size(
                                egui::Pos2::ZERO,
                                egui::vec2(1000.0, 700.0),
                            )),
                            ..Default::default()
                        },
                        |ui| {
                            let c = ui.ctx().clone();
                            app.settings_window(&c);
                        },
                    );
                    out.textures_delta.clear();
                }
                assert!(app.settings_open);
            }
        }
    }
}

#[test]
fn the_alarm_follows_the_dx_callsign_the_list_and_the_work_area() {
    let mut app = app_in(
        "watch-follows",
        Settings {
            my_call: "SP9XYZ".into(),
            ..Settings::default()
        },
    );
    app.configure_alerts();
    assert!(app.state.alert.watched().is_empty());
    // outside the DX area the DX callsign is not watched
    app.extra.dx_call = "3Y0J".into();
    app.sync_watch();
    assert!(app.state.alert.watched().is_empty());
    // in the DX area it is, as it is typed or accepted from a suggestion
    app.extra.workspace = "dx".into();
    app.sync_watch();
    assert_eq!(app.state.alert.watched(), ["3Y0J"]);
    // the callsign changes (a new expedition): the old one is not watched any more
    app.extra.dx_call = "ZL7DX".into();
    app.sync_watch();
    assert_eq!(app.state.alert.watched(), ["ZL7DX"]);
    // the list and the DX callsign together
    app.extra.watch_calls = vec!["DL1ABC".into()];
    app.sync_watch();
    assert_eq!(app.state.alert.watched(), ["DL1ABC", "ZL7DX"]);
    // each work area has its own DX callsign: the alarm follows the area that is switched to
    app.switch_workspace(crate::workspace::Workspace::Ragchew);
    app.sync_watch();
    assert_eq!(app.state.alert.watched(), ["DL1ABC"]);
    app.switch_workspace(crate::workspace::Workspace::Dx);
    app.sync_watch();
    assert_eq!(app.state.alert.watched(), ["DL1ABC", "ZL7DX"]);
    app.extra.dx_call = "VP8DX".into();
    app.sync_watch();
    assert_eq!(app.state.alert.watched(), ["DL1ABC", "VP8DX"]);
    // nothing changed: the matchers are left alone (no rebuild every frame)
    let builds = app.alert_builds;
    for _ in 0..5 {
        app.sync_watch();
    }
    assert_eq!(app.alert_builds, builds, "no rebuild without a change");
    app.extra.dx_call = "ZL7DX".into();
    app.sync_watch();
    assert_eq!(app.alert_builds, builds + 1, "one rebuild for one change");
}

#[test]
fn the_rtty_tones_are_never_hidden_by_a_narrow_span() {
    let mut app = app_in(
        "rtty-span",
        Settings {
            wf_span: "cw".into(),
            ..Settings::default()
        },
    );
    assert_eq!(
        app.shown_view().name(),
        Some("cw"),
        "CW draws the chosen span"
    );
    app.extra.rtty_enabled = true;
    assert_eq!(
        app.shown_view().name(),
        Some("full"),
        "the tones are above the narrow span"
    );
    app.extra.wf_span = "wide".into();
    assert_eq!(app.shown_view().name(), Some("full"));
    app.extra.rtty_enabled = false;
    assert_eq!(app.shown_view().name(), Some("wide"));
}

#[test]
fn a_change_of_receiver_puts_a_line_into_the_text() {
    let mut app = app_in("rx-divider", Settings::default());
    app.utc_anchor = Some(1_700_000_000.0.into());
    app.state.stream_time_s = 12.0;
    app.note_receiver_change(true);
    app.state.stream_time_s = 40.0;
    app.note_receiver_change(false);
    let lines: Vec<&str> = app.state.dividers.iter().map(|d| d.text.as_str()).collect();
    assert_eq!(lines.len(), 2);
    assert!(
        lines[0].contains("RTTY") && lines[0].contains("22:13:32"),
        "{lines:?}"
    );
    assert!(
        lines[1].contains("CW") && lines[1].contains("22:14:00"),
        "{lines:?}"
    );
    assert!((app.state.dividers[0].t_s - 12.0).abs() < 1e-9);
    assert!(
        app.state.dividers[0].t_s < app.state.dividers[1].t_s,
        "in time order"
    );
}

#[test]
fn a_narrow_window_shows_the_exchange_as_one_line() {
    let mut app = app_in(
        "narrow-exchange",
        Settings {
            my_call: "SP9XYZ".into(),
            ..Settings::default()
        },
    );
    app.extra.side_card = "exchange".into();
    app.apply_event(EngineEvent::ChannelOpened {
        channel: 1,
        freq_hz: 600.0,
        time_s: 0.0,
    });
    for (i, tok) in cw_core::token::encode("DL1ABC 5NN 14 DL1ABC 5NN 14 ")
        .unwrap()
        .into_iter()
        .enumerate()
    {
        app.apply_event(EngineEvent::Char {
            channel: 1,
            ch: cw_core::decoder::DecodedChar::new(tok, 1.0 + 0.1 * i as f64, 0.9),
        });
    }
    app.apply_event(EngineEvent::Status {
        stream_time_s: 12.0,
        channels: Vec::new(),
        recording_s: None,
        input_peak_dbfs: -20.0,
    });
    // a window wide enough for the side panel has no line, a narrow one has it
    assert_eq!(app.narrow_exchange_line(1000.0), None);
    let line = app
        .narrow_exchange_line(800.0)
        .expect("the exchange was heard");
    assert!(line.contains("5NN") && line.contains("14"), "{line}");
    // only in the Contest area
    app.extra.side_card = "dx".into();
    assert_eq!(app.narrow_exchange_line(800.0), None);
}

#[test]
fn the_status_names_the_callsign_book_when_it_is_the_reason() {
    use crate::bookinfo::BookReport;
    let mut app = app_in("marks-status", Settings::default());
    app.lm_available = true;
    app.extra.context = true;
    app.decoder_by_mode = [DecoderChoice::NeuralSmall; 2];
    app.model = Some(PathBuf::from("models/cw-v1-s-v7"));
    app.book_report = BookReport::NotFound {
        wanted: "data/MASTER.SCP".into(),
    };
    assert_eq!(app.marks_status_text(), txt().marks_off_book_status);
    // another reason: the general text
    app.extra.context = false;
    assert_eq!(app.marks_status_text(), txt().marks_off_status);
}

#[test]
fn the_context_tab_note_has_no_path_in_its_body_but_in_its_tooltip() {
    use crate::bookinfo::BookReport;
    let mut app = app_in("marks-short", Settings::default());
    app.lm_available = true;
    app.extra.context = true;
    app.decoder_by_mode = [DecoderChoice::NeuralSmall; 2];
    app.model = Some(PathBuf::from("models/cw-v1-s-v7"));
    app.book_report = BookReport::NotFound {
        wanted: "data/MASTER.SCP".into(),
    };
    let short = app.marks_note_short().unwrap();
    assert!(!short.contains("MASTER.SCP"), "{short}");
    assert!(app.marks_note().unwrap().contains("data/MASTER.SCP"));
    assert_eq!(short, txt().marks_off_book_short);
    // other reasons keep their one sentence
    app.extra.context = false;
    assert_eq!(app.marks_note_short(), app.marks_note());
}

#[test]
fn in_rtty_only_the_callsign_book_stands_between_the_callsigns_and_their_marks() {
    use crate::bookinfo::BookReport;
    let mut app = app_in("marks-rtty", Settings::default());
    app.set_rtty(true);
    // the CW chain does not apply: no context, no language model, no neural decoder
    app.extra.context = false;
    app.lm_available = false;
    app.book_report = BookReport::Loaded {
        path: "data/MASTER.SCP".into(),
        count: 3,
        release: None,
    };
    assert_eq!(app.marks_note(), None);
    app.book_report = BookReport::NotFound {
        wanted: "data/MASTER.SCP".into(),
    };
    assert!(app.marks_note().unwrap().contains("data/MASTER.SCP"));
    assert_eq!(
        app.marks_note_short().as_deref(),
        Some(txt().marks_off_book_short)
    );
    assert_eq!(app.marks_status_text(), txt().marks_off_book_status);
    app.book_report = BookReport::Unreadable {
        path: "data/MASTER.SCP".into(),
        error: "bad".into(),
    };
    assert!(app.marks_note().unwrap().contains("bad"));
    // back to CW: the whole chain counts again
    app.set_rtty(false);
    assert_eq!(app.marks_note().as_deref(), Some(txt().marks_off_context));
}

#[test]
fn clearing_the_text_can_be_undone_for_ten_seconds() {
    use cw_core::decoder::DecodedChar;
    let mut app = app_in("clear-undo", Settings::default());
    app.state.apply(EngineEvent::ChannelOpened {
        channel: 0,
        freq_hz: 600.0,
        time_s: 0.0,
    });
    app.state.apply(EngineEvent::Char {
        channel: 0,
        ch: DecodedChar::new(5, 1.0, 1.0),
    });
    app.clear_text();
    assert!(app.state.channels[0].chars.is_empty());
    assert!(app.clear_undo.is_some(), "the notice is offered");
    app.undo_clear_text();
    assert_eq!(app.state.channels[0].chars.len(), 1, "the text is back");
    assert!(app.clear_undo.is_none());
    // T51.1: a second clear of the empty text keeps the first snapshot; the text decoded since stays after the undo
    app.clear_text();
    app.clear_text();
    app.state.apply(EngineEvent::Char {
        channel: 0,
        ch: DecodedChar::new(6, 2.0, 1.0),
    });
    app.undo_clear_text();
    assert_eq!(
        app.state.channels[0].chars.len(),
        2,
        "A, then B, no duplicates"
    );
    // after the ten seconds nothing comes back
    app.clear_text();
    if let Some(past) = Instant::now().checked_sub(std::time::Duration::from_secs(11)) {
        app.clear_undo.as_mut().unwrap().1 = past;
        app.undo_clear_text();
        assert!(app.state.channels[0].chars.is_empty(), "too late");
    }
    // the shortcut is Ctrl+Backspace and it clears the same way
    assert_eq!(
        crate::shortcuts::action_for(egui::Key::Backspace, egui::Modifiers::COMMAND, false),
        Some(crate::shortcuts::Action::ClearText)
    );
}

#[test]
fn a_signal_that_a_clear_took_away_is_not_the_picked_one_of_the_table() {
    let mut app = app_in("picked-signal", Settings::default());
    assert!(!app.picked_signal_is_there(), "none is picked");
    app.state.apply(EngineEvent::ChannelOpened {
        channel: 0,
        freq_hz: 600.0,
        time_s: 0.0,
    });
    app.multi_selected = Some(0);
    assert!(app.picked_signal_is_there());
    app.state.apply(EngineEvent::ChannelClosed {
        channel: 0,
        time_s: 5.0,
    });
    assert!(app.picked_signal_is_there(), "its text is still there");
    app.clear_text();
    assert!(!app.picked_signal_is_there());
    app.undo_clear_text();
    assert!(app.picked_signal_is_there());
}

/// T67.33c: the window itself: with no signal picked, or one that a Clear took away, all the signals are in sight.
#[test]
fn the_window_shows_the_whole_table_while_no_signal_is_picked() {
    fn texts(shape: &egui::Shape, clip: egui::Rect, out: &mut Vec<String>) {
        match shape {
            egui::Shape::Text(t) if clip.contains_rect(t.visual_bounding_rect()) => {
                out.push(t.galley.text().into());
            }
            egui::Shape::Vec(v) => v.iter().for_each(|s| texts(s, clip, out)),
            _ => {}
        }
    }
    let mut app = app_in("whole-table", Settings::default());
    app.mode = ModeChoice::Multi;
    let ctx = egui::Context::default();
    crate::glyphs::install(&ctx);
    let tones: Vec<u32> = (0..16).map(|k| 505 + 111 * k).collect();
    let in_sight = |app: &mut CwApp| {
        let mut all = Vec::new();
        for _ in 0..3 {
            let size = egui::vec2(1366.0, 768.0);
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| app.main_layout(ui, app.effective_decoder()));
            out.textures_delta.clear();
            all.clear();
            let shapes = out.shapes.iter();
            shapes.for_each(|c| texts(&c.shape, c.clip_rect, &mut all));
        }
        let shown = |hz: &&u32| all.iter().any(|t| *t == hz.to_string());
        tones.iter().filter(shown).count()
    };
    let hear = |app: &mut CwApp, at: f64| {
        for (channel, hz) in (0..).zip(&tones) {
            channel_opens(app, channel, f64::from(*hz));
            channel_says(app, channel, at, "CQ TEST DL5QSL TEST ");
        }
    };
    hear(&mut app, 1.0);
    assert_eq!(in_sight(&mut app), tones.len(), "none is picked");
    app.multi_selected = Some(0);
    let picked = in_sight(&mut app);
    assert!((1..tones.len()).contains(&picked), "{picked}");
    for channel in 0..16 {
        channel_closes(&mut app, channel, 20.0);
    }
    app.clear_text();
    for (channel, hz) in (20..).zip(&tones) {
        channel_opens(&mut app, channel, f64::from(*hz));
    }
    assert_eq!(in_sight(&mut app), tones.len(), "the picked one is gone");
}

/// T67.33c: the undo of a Clear and the picked signal end with their session. The channels of the next one have the same numbers, so its first station got
/// the text and the card of the one from before.
#[test]
fn a_new_session_has_nothing_of_the_undo_and_of_the_picked_signal_before() {
    let mut app = app_in("undo-session", Settings::default());
    let wav = std::env::temp_dir().join(format!("cw-app-undo-session-{}.wav", std::process::id()));
    cw_sim::wav::write_wav_i16(&wav, &vec![0.0; 16000], 8000).unwrap();
    channel_opens(&mut app, 0, 600.0);
    channel_says(&mut app, 0, 1.0, "CQ TEST DL5QSL DL5QSL TEST ");
    app.multi_selected = Some(0);
    app.clear_text();
    app.wav_path = wav.to_string_lossy().into_owned();
    app.start_file();
    app.wait_for_engine();
    assert!(app.worker.is_some(), "{:?}", app.ui_error);
    channel_opens(&mut app, 0, 700.0);
    assert!(!app.picked_signal_is_there());
    app.undo_clear_text();
    assert!(app.state.text_is_empty());
    assert!(app.state.exch.areas(None).run.call.is_none());
}

/// T67.33c: a playback that begins anew (a jump back in an IQ file) gives the text again, and the undo of a Clear put the same text beside it.
#[test]
fn a_playback_that_begins_anew_ends_the_undo() {
    let mut app = app_in("undo-playback", Settings::default());
    for anew in [false, true] {
        app.state.reset_playback();
        channel_opens(&mut app, 0, 600.0);
        channel_says(&mut app, 0, 1.0, "CQ TEST DL5QSL DL5QSL TEST ");
        app.clear_text();
        if anew {
            app.state.reset_playback();
        }
        app.drop_old_undo();
        assert_eq!(app.clear_undo.is_none(), anew);
        app.undo_clear_text();
        assert_eq!(app.state.text_is_empty(), anew);
    }
}

#[test]
fn a_file_chosen_in_the_dialog_or_dropped_plays_at_once() {
    let mut app = app_in("wav-dialog", Settings::default());
    app.play_chosen_file(None);
    app.wait_for_engine();
    assert!(
        app.ui_error.is_none() && app.wav_path.is_empty(),
        "nothing chosen, nothing played"
    );
    // the dialog answers (a file that does not exist: the start stops at reading it)
    let missing = cw_testkit::temp_dir().join("cw-app-no-such-file.wav");
    let answer = missing.clone();
    app.wav_picker
        .open_with(Box::new(move || Some(answer)), || {});
    let t0 = Instant::now();
    while app.wav_picker.is_open()
        && app.ui_error.is_none()
        && t0.elapsed() < Duration::from_secs(5)
    {
        app.play_chosen_file(None);
        app.wait_for_engine();
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(app.wav_path, missing.display().to_string());
    assert!(
        app.ui_error
            .as_deref()
            .is_some_and(|e| e.contains("cw-app-no-such-file.wav")),
        "{:?}",
        app.ui_error
    );
    assert!(app.worker.is_none(), "a bad file starts nothing");
    // a dropped file takes the same road
    app.ui_error = None;
    app.play_chosen_file(Some(PathBuf::from("dropped-no-such.wav")));
    app.wait_for_engine();
    assert_eq!(app.wav_path, "dropped-no-such.wav");
    assert!(app.ui_error.is_some());
}

#[test]
fn the_afc_checkbox_reaches_a_running_engine_without_a_restart() {
    let mut app = app_in("afc-live", Settings::default());
    let wav = cw_testkit::temp_dir().join(format!("cw-app-afc-live-{}.wav", std::process::id()));
    cw_sim::wav::write_wav_i16(&wav, &vec![0.0; 16000], 8000).unwrap();
    app.wav_path = wav.to_string_lossy().into_owned();
    app.start_file();
    app.wait_for_engine();
    assert!(app.worker.is_some(), "{:?}", app.ui_error);
    assert!(app.afc_sent && app.extra.afc);
    // nothing changed: nothing is sent
    app.sync_engine(app.effective_decoder());
    assert!(app.afc_sent);
    // the checkbox: the command goes out at the next sync and the engine keeps running
    app.extra.afc = false;
    app.sync_engine(app.effective_decoder());
    assert!(!app.afc_sent);
    assert!(app.worker.is_some());
    app.extra.afc = true;
    app.sync_engine(app.effective_decoder());
    assert!(app.afc_sent);
    // a new start takes the current value
    app.stop();
    app.extra.afc = false;
    app.start_file();
    app.wait_for_engine();
    assert!(!app.afc_sent);
    app.stop();
    std::fs::remove_file(wav).ok();
}

#[test]
fn a_file_dialog_that_does_not_open_is_said_in_the_window() {
    let mut app = app_in("no-dialog", Settings::default());
    // the dialog returns at once without a choice (no portal, no zenity)
    app.wav_picker.open_with(Box::new(|| None), || {});
    let t0 = std::time::Instant::now();
    while app.wav_picker.is_open() && t0.elapsed() < std::time::Duration::from_secs(5) {
        app.play_chosen_file(None);
        app.wait_for_engine();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(!app.wav_picker.is_open());
    assert_eq!(
        app.ui_error.as_deref(),
        Some(crate::strings::s().no_file_dialog)
    );
    // a cancel after a real look says nothing
    let mut app = app_in("cancelled-dialog", Settings::default());
    app.play_chosen_file(None);
    app.wait_for_engine();
    assert!(app.ui_error.is_none());
}

#[test]
fn the_arrows_choose_inside_a_group_and_tune_nowhere_else() {
    let ctx = egui::Context::default();
    crate::glyphs::install(&ctx);
    let arrow = |key| egui::Event::Key {
        key,
        physical_key: Some(key),
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    let screen = Some(egui::Rect::from_min_size(
        egui::Pos2::ZERO,
        egui::vec2(800.0, 400.0),
    ));
    let mut app = app_in("arrows-group", Settings::default());
    let f0 = app.freq_hz;
    let step = app.extra.tune_step_hz;
    // no group button has the focus: the arrow tunes
    let mut out = ctx.run_ui(
        egui::RawInput {
            screen_rect: screen,
            events: vec![arrow(egui::Key::ArrowRight)],
            ..Default::default()
        },
        |ui| app.handle_shortcuts(ui.ctx()),
    );
    out.textures_delta.clear();
    assert!((app.freq_hz - (f0 + step)).abs() < 1e-9, "{}", app.freq_hz);
    // a group button has the focus: the arrow is the group's
    let ids = std::cell::RefCell::new(Vec::new());
    let draw = |ctx: &egui::Context, events: Vec<egui::Event>, app: &mut CwApp| {
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: screen,
                events,
                ..Default::default()
            },
            |ui| {
                app.handle_shortcuts(ui.ctx());
                let mut g = crate::group::Group::new(Some(0));
                ids.borrow_mut().clear();
                for name in ["A", "B"] {
                    ids.borrow_mut().push(g.button(ui, true, name).id);
                }
            },
        );
        out.textures_delta.clear();
    };
    draw(&ctx, vec![], &mut app);
    let first = ids.borrow()[0];
    ctx.memory_mut(|m| m.request_focus(first));
    draw(&ctx, vec![], &mut app);
    let before = app.freq_hz;
    draw(&ctx, vec![arrow(egui::Key::ArrowRight)], &mut app);
    assert!(
        (app.freq_hz - before).abs() < 1e-9,
        "the arrow chose inside the group and did not tune: {} -> {}",
        before,
        app.freq_hz
    );
    // End on a group button chooses the last button and does not scroll the transcript
    app.transcript.jump = false;
    draw(&ctx, vec![arrow(egui::Key::End)], &mut app);
    assert!(!app.transcript.jump, "End belongs to the group");
    // Esc on a group button gives the focus back; the arrow tunes again
    draw(&ctx, vec![arrow(egui::Key::Escape)], &mut app);
    assert!(ctx
        .memory(|m| m.focused())
        .is_none_or(|f| !ids.borrow().contains(&f)));
    let before = app.freq_hz;
    draw(&ctx, vec![arrow(egui::Key::ArrowRight)], &mut app);
    assert!(app.freq_hz > before, "tunes after Esc");
}

#[test]
fn a_second_file_over_the_text_of_a_capture_keeps_that_text_and_its_clock() {
    // a file was started over a capture (the state has its earlier session); a second file replaces the first, and the
    // text, the times of the capture and the place in the file stay (L5-3, L5-4)
    let mut app = app_in("second-file", Settings::default());
    app.utc_anchor = Some(1_700_000_000.0.into());
    app.apply_event(EngineEvent::ChannelOpened {
        channel: 0,
        freq_hz: 600.0,
        time_s: 0.0,
    });
    app.apply_event(EngineEvent::Char {
        channel: 0,
        ch: cw_core::decoder::DecodedChar::new(1, 3.0, 0.9),
    });
    app.state.stream_time_s = 20.0;
    app.state.begin_session();
    let d = cw_testkit::temp_dir().join(format!("cw-app-{}-second-file-wav", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    let wav = d.join("silence.wav");
    cw_sim::wav::write_wav_i16(&wav, &vec![0.0; 16000], 8000).unwrap();
    app.wav_path = wav.to_str().unwrap().into();
    app.start_file();
    app.wait_for_engine();
    assert!(app.worker.is_some(), "{:?}", app.ui_error);
    assert_eq!(app.state.channels.len(), 1, "the capture text stays");
    assert_eq!(app.state.channels[0].chars.len(), 1);
    assert_eq!(
        app.utc_anchor,
        Some(1_700_000_000.0.into()),
        "its UTC times stay"
    );
    assert!(app.state.has_earlier_session());
    assert_eq!(app.state.dividers.len(), 1, "the line of the file");
    // the second file
    app.start_file();
    app.wait_for_engine();
    assert_eq!(
        app.state.channels[0].chars.len(),
        1,
        "still there: {:?}",
        app.ui_error
    );
    assert_eq!(app.state.dividers.len(), 2);
    assert!(app.state.dividers[0].t_s < app.state.dividers[1].t_s);
    // the status bar counts from the start of the file
    app.state.stream_time_s = app.state.dividers[1].t_s + 2.5;
    assert!(app.time_status_text().contains("2.5") || app.time_status_text().contains("2,5"));
    app.stop();
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn the_system_cjk_font_stays_after_look_tick_in_japanese_and_goes_with_another_language() {
    use crate::strings::Lang;
    let fonts = crate::glyphs::load_this_system_fonts(Lang::Ja);
    if fonts.is_empty() {
        return; // no Noto CJK on this machine: nothing to check (L6-1)
    }
    crate::strings::with_lang(Lang::Pl, || fonts_after_look_tick(fonts));
}

fn fonts_after_look_tick(fonts: Vec<crate::glyphs::SystemFont>) {
    use crate::strings::Lang;
    crate::glyphs::set_test_system_fonts(Some(fonts));
    let has = |ctx: &egui::Context, c: char| {
        ctx.fonts_mut(|f| f.has_glyph(&egui::FontId::proportional(14.0), c))
    };
    let frame = |ctx: &egui::Context| {
        let mut out = ctx.run_ui(egui::RawInput::default(), |_| {});
        out.textures_delta.clear();
    };
    let ctx = egui::Context::default();
    let mut app = app_in("look-tick-fonts", Settings::default());
    app.extra.language = "ja".into();
    // a name the interface subsets do not have (東京, Tokyo)
    app.look_tick(&ctx);
    frame(&ctx);
    assert!(has(&ctx, '東'), "the system font is there after look_tick");
    app.look_tick(&ctx);
    frame(&ctx);
    assert!(has(&ctx, '京'), "and after the next frame");
    crate::glyphs::set_test_system_fonts(None);
    assert!(crate::glyphs::wanted_scripts(Lang::Pl).is_empty());
}

#[test]
fn a_file_opened_long_after_the_earlier_one_has_the_wall_clock_of_its_start() {
    // L6-4: capture at 12:00:00 for 20 s, a file over it, then 10 minutes later another file: its times are of the
    // moment it was opened (as on the page), not 1 s after the end of the first
    let mut app = app_in("later-file-clock", Settings::default());
    let anchor = 1_700_000_000.0;
    app.utc_anchor = Some(anchor.into());
    app.apply_event(EngineEvent::ChannelOpened {
        channel: 0,
        freq_hz: 600.0,
        time_s: 0.0,
    });
    app.apply_event(EngineEvent::Char {
        channel: 0,
        ch: cw_core::decoder::DecodedChar::new(1, 3.0, 0.9),
    });
    app.state.stream_time_s = 20.0;
    let d = cw_testkit::temp_dir().join(format!("cw-app-{}-later-file-wav", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    let wav = d.join("silence.wav");
    cw_sim::wav::write_wav_i16(&wav, &vec![0.0; 16000], 8000).unwrap();
    app.wav_path = wav.to_str().unwrap().into();
    // the capture ended at 20 s; the file is opened when the wall clock stands at 12:10:00
    crate::app::TEST_NOW.with(|n| n.set(Some(anchor + 600.0)));
    app.state.begin_session();
    app.start_file();
    app.wait_for_engine();
    assert!(app.worker.is_some(), "{:?}", app.ui_error);
    let at = app.state.dividers.last().expect("the line of the file").t_s;
    assert!(
        (at - 600.0).abs() < 1e-6,
        "the file starts at the 600th second of the clock, not at 21 s: {at}"
    );
    assert_eq!(
        app.clock_text(at),
        crate::cards::clock_for(Some(&anchor.into()), 600.0)
    );
    // and when the next file comes at once, the 1 s after the end still holds
    app.stop();
    crate::app::TEST_NOW.with(|n| n.set(Some(anchor + 21.0)));
    app.state.stream_time_s = at + 5.0;
    app.start_file();
    app.wait_for_engine();
    let again = app.state.dividers.last().expect("the second line").t_s;
    assert!(
        (again - (at + 6.0)).abs() < 1e-6 || again > at + 5.0,
        "{again}"
    );
    app.stop();
    crate::app::TEST_NOW.with(|n| n.set(None));
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn esc_closes_the_settings_and_about_windows_unless_a_field_is_edited() {
    let ctx = egui::Context::default();
    crate::glyphs::install(&ctx);
    let esc = egui::Event::Key {
        key: egui::Key::Escape,
        physical_key: Some(egui::Key::Escape),
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    let screen = Some(egui::Rect::from_min_size(
        egui::Pos2::ZERO,
        egui::vec2(800.0, 400.0),
    ));
    let frame = |ctx: &egui::Context, events: Vec<egui::Event>, app: &mut CwApp| {
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: screen,
                events,
                ..Default::default()
            },
            |ui| app.handle_shortcuts(ui.ctx()),
        );
        out.textures_delta.clear();
    };
    let mut app = app_in("esc-closes", Settings::default());
    app.settings_open = true;
    app.settings_tab = SettingsTab::About;
    frame(&ctx, vec![], &mut app);
    assert!(app.settings_open, "nothing closes by itself");
    frame(&ctx, vec![esc.clone()], &mut app);
    assert!(
        !app.settings_open,
        "Esc closes the settings on their About tab"
    );
    // Esc with no window open does nothing
    frame(&ctx, vec![esc.clone()], &mut app);
    assert!(!app.settings_open);
}

#[test]
fn a_quick_ctrl_key_is_read_with_the_modifiers_of_its_own_event() {
    // L8-b1: Ctrl down, the key down and up and Ctrl up all arrive in one frame; the frame ends with no modifier held
    let ctx = egui::Context::default();
    crate::glyphs::install(&ctx);
    let key = |pressed, modifiers| egui::Event::Key {
        key: egui::Key::M,
        physical_key: Some(egui::Key::M),
        pressed,
        repeat: false,
        modifiers,
    };
    let mut app = app_in("quick-ctrl", Settings::default());
    app.set_mode(ModeChoice::Single);
    let mut out = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(800.0, 400.0),
            )),
            events: vec![
                key(true, egui::Modifiers::COMMAND),
                key(false, egui::Modifiers::COMMAND),
            ],
            ..Default::default()
        },
        |ui| {
            assert_eq!(
                pressed_keys(ui.ctx()),
                vec![(egui::Key::M, egui::Modifiers::COMMAND)]
            );
            app.handle_shortcuts(ui.ctx());
        },
    );
    out.textures_delta.clear();
    assert_eq!(app.mode, ModeChoice::Multi, "Ctrl+M toggled One/All");
}

#[test]
fn shortcuts_work_while_a_button_has_the_focus_and_not_while_a_text_field_does() {
    // L8-e1: after a click on any control the keys went dead; only a text field being edited keeps them
    let ctx = egui::Context::default();
    crate::glyphs::install(&ctx);
    let screen = Some(egui::Rect::from_min_size(
        egui::Pos2::ZERO,
        egui::vec2(800.0, 400.0),
    ));
    let ctrl_m = vec![egui::Event::Key {
        key: egui::Key::M,
        physical_key: Some(egui::Key::M),
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::COMMAND,
    }];
    let mut text = String::new();
    let ids = std::cell::RefCell::new((None, None));
    let mut app = app_in("focus-keys", Settings::default());
    let mut draw = |app: &mut CwApp, events: Vec<egui::Event>| {
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: screen,
                events,
                ..Default::default()
            },
            |ui| {
                app.handle_shortcuts(ui.ctx());
                let b = ui.button("a button").id;
                let t = ui.text_edit_singleline(&mut text).id;
                *ids.borrow_mut() = (Some(b), Some(t));
            },
        );
        out.textures_delta.clear();
    };
    draw(&mut app, vec![]);
    let (button, field) = (
        ids.borrow().0.expect("button"),
        ids.borrow().1.expect("field"),
    );
    ctx.memory_mut(|m| m.request_focus(button));
    draw(&mut app, vec![]);
    let before = app.mode;
    draw(&mut app, ctrl_m.clone());
    assert_ne!(
        app.mode, before,
        "a focused button does not stop the shortcut"
    );
    ctx.memory_mut(|m| m.request_focus(field));
    draw(&mut app, vec![]);
    draw(&mut app, vec![]);
    let before = app.mode;
    draw(&mut app, ctrl_m);
    assert_eq!(app.mode, before, "a text field being edited keeps the keys");
}

#[test]
fn the_settings_window_takes_the_keyboard_focus_when_it_opens() {
    // L8-e6: the controls of the bar behind it must not be the first Tab stops
    let ctx = egui::Context::default();
    crate::glyphs::install(&ctx);
    let mut app = app_in("settings-focus", Settings::default());
    app.settings_open = true;
    for _ in 0..4 {
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1000.0, 700.0),
                )),
                ..Default::default()
            },
            |ui| app.settings_window(ui.ctx()),
        );
        out.textures_delta.clear();
    }
    assert!(
        ctx.memory(|m| m.focused()).is_some(),
        "a control of the window has the focus"
    );
    // closed and opened again, it takes the focus again
    app.settings_open = false;
    let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
        app.settings_window(ui.ctx())
    });
    out.textures_delta.clear();
    ctx.memory_mut(|m| m.surrender_focus(m.focused().unwrap_or(egui::Id::NULL)));
    app.settings_open = true;
    for _ in 0..4 {
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1000.0, 700.0),
                )),
                ..Default::default()
            },
            |ui| app.settings_window(ui.ctx()),
        );
        out.textures_delta.clear();
    }
    assert!(ctx.memory(|m| m.focused()).is_some());
}

#[test]
fn tab_stays_inside_the_settings_modal() {
    // item 6 of the short round after loop 8: the bar behind the modal is not in the Tab order
    let ctx = egui::Context::default();
    crate::glyphs::install(&ctx);
    let mut app = app_in("settings-modal-tab", Settings::default());
    app.settings_open = true;
    let behind = std::cell::Cell::new(None::<egui::Id>);
    let tab = egui::Event::Key {
        key: egui::Key::Tab,
        physical_key: Some(egui::Key::Tab),
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    let frame = |events: Vec<egui::Event>, app: &mut CwApp| {
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1000.0, 700.0),
                )),
                events,
                ..Default::default()
            },
            |ui| {
                // a control of the bar, drawn before the dialog as the bar is
                behind.set(Some(ui.button("behind").id));
                app.settings_window(ui.ctx());
            },
        );
        out.textures_delta.clear();
        ctx.memory(|m| m.focused())
    };
    for _ in 0..3 {
        frame(vec![], &mut app);
    }
    // Tab goes round the controls of the dialog: after the last one no control has the focus (egui's own rule), and
    // the next Tab is the dialog's first control again; the bar behind it is never reached
    let mut seen = std::collections::HashSet::new();
    for _ in 0..40 {
        let focused = frame(vec![tab.clone()], &mut app);
        assert!(
            focused.is_none() || focused != behind.get(),
            "Tab reached the bar behind the dialog"
        );
        if let Some(f) = focused {
            seen.insert(f);
        }
    }
    assert!(
        seen.len() >= 3,
        "Tab goes round the dialog: {} stops",
        seen.len()
    );
    assert!(app.settings_open, "Tab does not close the dialog");
}

#[test]
fn tab_reaches_the_transcript_before_the_side_cards() {
    // item 7 of the short round after loop 8: the left part (Clear, the transcript) comes before the cards on the right
    let ctx = egui::Context::default();
    crate::glyphs::install(&ctx);
    let mut app = app_in("tab-order", Settings::default());
    app.extra.side_card = "exchange".into();
    let width = 1100.0;
    let tab = egui::Event::Key {
        key: egui::Key::Tab,
        physical_key: Some(egui::Key::Tab),
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    let mut frame = |events: Vec<egui::Event>| {
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(width, 700.0),
                )),
                events,
                ..Default::default()
            },
            |ui| {
                let eff = app.effective_decoder();
                app.main_layout(ui, eff);
            },
        );
        out.textures_delta.clear();
    };
    for _ in 0..4 {
        frame(vec![]);
    }
    let mut stops = Vec::new();
    for _ in 0..60 {
        frame(vec![tab.clone()]);
        if let Some(id) = ctx.memory(|m| m.focused()) {
            if let Some(r) = ctx.read_response(id) {
                stops.push((r.rect.min.x, r.rect.min.y));
            }
        }
    }
    // one pass through the stops: the first one comes back at its second turn
    let first = stops[0];
    let pass: Vec<(f32, f32)> = stops[1..]
        .iter()
        .scan(false, |done, s| {
            let out = if *done { None } else { Some(*s) };
            *done = *done || *s == first;
            Some(out)
        })
        .flatten()
        .collect();
    // below the bar: the left part (x left of the cards, which are the right 290 px of the window) comes before the cards
    let split = width - crate::settings::SIDE_PX_DEFAULT - 10.0;
    // below the waterfall (its bar, T39.25, is part of the waterfall's panel and comes before the text)
    let wf_bottom = app.wf_anchor.y.max(100.0);
    let below: Vec<(f32, f32)> = pass.into_iter().filter(|(_, y)| *y > wf_bottom).collect();
    let left_stops = below.iter().filter(|(x, _)| *x < split).count();
    let right_stops = below.iter().filter(|(x, _)| *x >= split).count();
    assert!(left_stops >= 3 && right_stops >= 2, "{below:?}");
    let last_left = below.iter().rposition(|(x, _)| *x < split).unwrap_or(0);
    let first_right = below
        .iter()
        .position(|(x, _)| *x >= split)
        .unwrap_or(usize::MAX);
    assert!(
        last_left < first_right,
        "the cards come before the left part: {below:?}"
    );
}

#[test]
fn the_notes_and_the_dx_watch_know_the_callsigns_whatever_card_is_drawn() {
    // L8-b11: set with the events, not with the card; Clear keeps them
    let mut app = app_in("callsigns-for-lists", Settings::default());
    app.extra.dx_call = "zl7dx".into();
    app.extra.my_call = "sp9xyz".into();
    app.apply_event(cw_engine::EngineEvent::Status {
        stream_time_s: 1.0,
        channels: Vec::new(),
        recording_s: None,
        input_peak_dbfs: -30.0,
    });
    assert_eq!(app.state.dx.dx_call(), Some("ZL7DX"));
    app.state.clear_text();
    assert_eq!(app.state.dx.dx_call(), None, "Clear builds a fresh watch");
    app.apply_event(cw_engine::EngineEvent::Status {
        stream_time_s: 2.0,
        channels: Vec::new(),
        recording_s: None,
        input_peak_dbfs: -30.0,
    });
    assert_eq!(
        app.state.dx.dx_call(),
        Some("ZL7DX"),
        "back with the next event"
    );
}

#[test]
fn the_cards_per_channel_follow_the_mode_of_now_and_not_rtty() {
    // RC-1: the program used to read the mode it STARTED in
    let s = Settings {
        per_channel_cards: true,
        ..Settings::default()
    };
    let mut app = app_in("per-channel-live-mode", s);
    app.set_mode(ModeChoice::Single);
    assert!(!app.per_channel_wanted());
    app.set_mode(ModeChoice::Multi);
    assert!(
        app.per_channel_wanted(),
        "switched to many signals in the session"
    );
    app.set_mode(ModeChoice::Single);
    assert!(!app.per_channel_wanted(), "and back to one signal");
    app.set_mode(ModeChoice::Multi);
    app.extra.rtty_enabled = true;
    assert!(!app.per_channel_wanted(), "RTTY has no channel list");
    app.extra.rtty_enabled = false;
    app.extra.per_channel_cards = false;
    assert!(!app.per_channel_wanted(), "the switch is off");
}

/// One frame of the main layout at `w` x `h` points with eight callsigns heard; the probe says what was painted.
fn layout_at(w: f32, h: f32, name: &str) -> LayoutProbe {
    let mut app = app_in(
        name,
        Settings {
            my_call: "SP9XYZ".into(),
            ..Settings::default()
        },
    );
    app.apply_event(EngineEvent::ChannelOpened {
        channel: 0,
        freq_hz: 600.0,
        time_s: 0.0,
    });
    for (i, c) in [
        "DL1ABC", "K3LR", "S52AB", "OK1ABC", "G3XYZ", "F5ABC", "JA1XYZ", "W1AW",
    ]
    .iter()
    .enumerate()
    {
        app.apply_event(EngineEvent::CallCandidate(cw_engine::CallCandidate {
            id: i as u32,
            text: (*c).into(),
            min_conf: 0.9,
            mean_conf: 0.95,
            seen: 3,
            agree: 3,
            pos_conf: Vec::new(),
            t_first: 1.0,
            t_last: 2.0 + i as f64,
            status: cw_engine::CallStatus::Unknown,
            matches: Vec::new(),
            alts: Vec::new(),
            freq_min_hz: 600.0,
            freq_max_hz: 600.0,
            channel: 0,
        }));
    }
    let ctx = egui::Context::default();
    crate::glyphs::install(&ctx);
    let mut out = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(w, h),
            )),
            ..Default::default()
        },
        |ui| app.main_layout(ui, DecoderKind::Classic),
    );
    out.textures_delta.clear();
    app.layout_probe
}

#[test]
fn the_callsigns_take_a_third_of_a_small_window_and_the_text_keeps_three_rows() {
    // RU6-1: at 800x480 the chips and the alarms pushed the text out of the window
    let row = 16.0;
    for (w, h) in [(800.0, 480.0), (1366.0, 768.0)] {
        let p = layout_at(w, h, &format!("calls-third-{w}"));
        assert!(p.calls_h > 40.0, "{w}x{h}: the chips are painted: {p:?}");
        assert!(
            p.calls_h <= h / 3.0 + 1.0,
            "{w}x{h}: the callsigns take at most a third of the window: {p:?}"
        );
        assert!(
            p.text_h >= 3.0 * row,
            "{w}x{h}: the text keeps at least three rows: {p:?}"
        );
    }
    // the cap itself: a third, between the least and the most
    assert!((crate::callpanel::calls_max_height(450.0) - 150.0).abs() < 1e-3);
    assert_eq!(
        crate::callpanel::calls_max_height(100.0),
        crate::callpanel::CALLS_MIN_HEIGHT
    );
    assert_eq!(
        crate::callpanel::calls_max_height(5000.0),
        crate::callpanel::CALLS_MAX_HEIGHT
    );
}

#[test]
fn the_compact_bar_takes_the_exchange_line_of_the_channel_of_its_text() {
    // RU6-12: with the cards per channel the line beside the text is the card of that channel, with its frequency in front
    let mut app = app_in(
        "compact-line-channel",
        Settings {
            my_call: "SP9XYZ".into(),
            ..Settings::default()
        },
    );
    app.mode = crate::settings::ModeChoice::Multi;
    app.extra.per_channel_cards = true;
    for (ch, hz, text, t0) in [
        (0u32, 600.0, "SP9XYZ DE OK1ABC 5NN 14 ", 1.0),
        (1, 900.0, "SP9XYZ DE G3XYZ 5NN 05 ", 4.0),
    ] {
        app.apply_event(EngineEvent::ChannelOpened {
            channel: ch,
            freq_hz: hz,
            time_s: 0.0,
        });
        for (i, tok) in cw_core::token::encode(text)
            .unwrap()
            .into_iter()
            .enumerate()
        {
            app.apply_event(EngineEvent::Char {
                channel: ch,
                ch: cw_core::decoder::DecodedChar::new(tok, t0 + 0.1 * i as f64, 0.9),
            });
        }
    }
    app.apply_event(EngineEvent::Status {
        stream_time_s: 12.0,
        channels: Vec::new(),
        recording_s: None,
        input_peak_dbfs: -20.0,
    });
    let l0 = app.exchange_line_of(Some(0)).expect("channel 0 has a card");
    let l1 = app.exchange_line_of(Some(1)).expect("channel 1 has a card");
    assert!(l0.starts_with("600: ") && l0.contains("OK1ABC"), "{l0}");
    assert!(l1.starts_with("900: ") && l1.contains("G3XYZ"), "{l1}");
    // a channel with no card (or none named): the selected card, as before
    assert_eq!(app.exchange_line_of(None), app.exchange_line());
    assert_eq!(app.exchange_line_of(Some(7)), app.exchange_line());
    // what the bar draws, and the channel whose line it puts beside it
    let bar = |app: &mut CwApp| {
        let ctx = egui::Context::default();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1400.0, 90.0),
            )),
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| app.compact_ui(ui));
        out.textures_delta.clear();
        let text = ctx.data(|d| d.get_temp::<String>(crate::compact::bar_tail_id()));
        (app.bar_channel, text.unwrap_or_default())
    };
    let (channel, text) = bar(&mut app);
    assert_eq!(channel, Some(1), "the channel of the newest paragraph");
    assert!(text.contains("G3XYZ 5NN 05"), "{text}");
    // T67.7: the second opinion says that nobody was sending there: not an empty line, but the newest paragraph that has a text, and the
    // line of its channel; the bar has no sign
    app.extra.context = true;
    let raw = "SP9XYZ DE G3XYZ 5NN 05";
    app.apply_event(EngineEvent::Revision {
        channel: 1,
        t_start: 4.0,
        t_end: 6.4,
        raw: raw.into(),
        ctx: String::new(),
        alternatives: Vec::new(),
        raw_tokens: cw_core::token::encode(raw).unwrap(),
        ctx_tokens: Vec::new(),
        ctx_times: Vec::new(),
        second: true,
        apart: false,
    });
    let (channel, text) = bar(&mut app);
    assert_eq!(channel, Some(0), "{text}");
    assert!(text.contains("OK1ABC 5NN 14"), "{text}");
    assert!(!text.contains(crate::revision::GONE_SIGN), "{text}");
}

/// T39.36: in the single mode the one open channel (the main track) is labelled with the call heard on it, at its tone; with the cards per
/// channel off nothing else is labelled.
#[test]
fn the_single_mode_labels_its_channel_with_the_call_it_heard() {
    let mut app = app_in("single-label", Settings::default());
    app.mode = ModeChoice::Single;
    app.extra.wf_labels = true;
    app.apply_event(EngineEvent::ChannelOpened {
        channel: 3,
        freq_hz: 700.0,
        time_s: 0.0,
    });
    for (i, tok) in cw_core::token::encode("CQ CQ DE SP9XYZ SP9XYZ K ")
        .unwrap()
        .into_iter()
        .enumerate()
    {
        app.apply_event(EngineEvent::Char {
            channel: 3,
            ch: cw_core::decoder::DecodedChar::new(tok, 1.0 + 0.1 * i as f64, 0.9),
        });
    }
    let labels = app.channel_call_labels();
    assert_eq!(labels, vec![(3, "CQ SP9XYZ".to_string())], "{labels:?}");
    // the Learn area names no callsign on the waterfall: it would give the answer away (T49.19)
    app.extra
        .switch_workspace(crate::workspace::Workspace::Learn);
    assert!(app.channel_call_labels().is_empty(), "Learn area");
    app.extra
        .switch_workspace(crate::workspace::Workspace::Ragchew);
    assert_eq!(app.channel_call_labels().len(), 1);
    app.mode = ModeChoice::Multi;
    assert!(
        app.channel_call_labels().is_empty(),
        "multi without the cards per channel"
    );
}

/// The events of a channel that opens, closes, or gives `text` from `t0` on (one character every 0.1 s, the space that ends the text too).
fn channel_opens(app: &mut CwApp, channel: u32, freq_hz: f64) {
    app.apply_event(EngineEvent::ChannelOpened {
        channel,
        freq_hz,
        time_s: 0.0,
    });
}

fn channel_closes(app: &mut CwApp, channel: u32, time_s: f64) {
    app.apply_event(EngineEvent::ChannelClosed { channel, time_s });
}

fn channel_says(app: &mut CwApp, channel: u32, t0: f64, text: &str) {
    let mut tokens = cw_core::token::encode(text).unwrap();
    if text.ends_with(' ') {
        tokens.push(cw_core::token::SPACE);
    }
    for (i, tok) in tokens.into_iter().enumerate() {
        let ch = cw_core::decoder::DecodedChar::new(tok, t0 + 0.1 * i as f64, 0.9);
        app.apply_event(EngineEvent::Char { channel, ch });
    }
}

/// The label at a tone is the callsign heard on that tone (found in FUNC6.3): after a click on one of many stations the exchange card still shows
/// the last QSO heard, of another station, and its callsign stood at the tone of the station that was clicked.
#[test]
fn a_station_picked_from_many_keeps_its_own_label() {
    let label = |channel, text: &str| (channel, text.to_string());
    let mut app = app_in("label-from-many", Settings::default());
    app.mode = ModeChoice::Multi;
    channel_opens(&mut app, 0, 460.0);
    channel_opens(&mut app, 1, 820.0);
    channel_says(&mut app, 0, 1.0, "CQ CQ DE DL5QSL DL5QSL K ");
    channel_says(&mut app, 1, 5.0, "CQ CQ DE G4QRN G4QRN K ");
    let both = [label(0, "CQ DL5QSL"), label(1, "CQ G4QRN")];
    assert_eq!(app.channel_call_labels(), both);
    // the click at 455 Hz: the window follows one signal before the engine has closed the channels
    app.mode = ModeChoice::Single;
    assert_eq!(app.channel_call_labels(), both, "before the engine answers");
    channel_closes(&mut app, 0, 9.0);
    channel_closes(&mut app, 1, 9.0);
    channel_opens(&mut app, 2, 455.0);
    let clicked = [label(2, "CQ DL5QSL")];
    assert_eq!(app.channel_call_labels(), clicked, "at once");
    channel_says(&mut app, 2, 10.0, "TEST ");
    assert_eq!(app.channel_call_labels(), clicked, "after its next words");
    // the signal comes back on a new channel, a little off: the same station
    channel_closes(&mut app, 2, 12.0);
    channel_opens(&mut app, 3, 470.0);
    assert_eq!(app.channel_call_labels(), [label(3, "CQ DL5QSL")], "15 Hz");
    // a tone where nothing was read has no callsign (its frequency is written there) until one is read on it
    channel_closes(&mut app, 3, 13.0);
    channel_opens(&mut app, 4, 640.0);
    assert!(app.channel_call_labels().is_empty(), "another tone");
    channel_says(&mut app, 4, 14.0, "CQ CQ DE OH2QTH OH2QTH K ");
    assert_eq!(app.channel_call_labels(), [label(4, "CQ OH2QTH")]);
}

/// The review of T39.36: no tuning gives a signal the callsign of the station that was at its tone. "Tune radio here" moves every tone; a turn of the
/// knob is not known here, so with one signal a click even a few hertz away can be on another station: the callsign has a `?` until one is read.
#[test]
fn a_tuning_takes_no_callsign_of_another_station_to_the_tone() {
    let label = |channel, text: &str| (channel, text.to_string());
    let mut app = app_in("label-tuned", Settings::default());
    app.mode = ModeChoice::Multi;
    // a running engine is what gets the mode: one on 2 s of silence
    let wav = cw_testkit::temp_dir().join(format!("cw-app-label-tuned-{}.wav", std::process::id()));
    cw_sim::wav::write_wav_i16(&wav, &vec![0.0; 16000], 8000).unwrap();
    app.wav_path = wav.to_string_lossy().into_owned();
    app.start_file();
    app.wait_for_engine();
    assert!(app.worker.is_some(), "{:?}", app.ui_error);
    let click = |app: &mut CwApp, hz: f64| {
        app.mode = ModeChoice::Single;
        app.freq_hz = hz;
        app.pending_mode_send = true;
        app.sync_engine(app.effective_decoder());
    };
    channel_opens(&mut app, 0, 600.0);
    channel_opens(&mut app, 1, 1400.0);
    channel_says(&mut app, 0, 1.0, "CQ CQ DE DL5QSL DL5QSL K ");
    channel_says(&mut app, 1, 5.0, "CQ CQ DE G4QRN G4QRN K ");
    click(&mut app, 1400.0);
    channel_closes(&mut app, 0, 9.0);
    channel_closes(&mut app, 1, 9.0);
    channel_opens(&mut app, 2, 1400.0);
    // the radio is tuned before its next word: G4QRN comes to 600 Hz, where DL5QSL was
    app.shift_spectrum(-800.0);
    assert!((app.freq_hz - 600.0).abs() < 1e-9 && (app.sent_freq_hz - 600.0).abs() < 1e-9);
    let tuned = [label(2, "CQ G4QRN")];
    assert_eq!(app.channel_call_labels(), tuned);
    app.state.exch.set_channel_freq(2, 600.0); // as the next status of the engine says
    assert_eq!(app.channel_call_labels(), tuned, "at its new tone");
    channel_says(&mut app, 2, 10.0, "TEST ");
    assert_eq!(app.channel_call_labels(), tuned, "after its next word");
    // the same tone again is no tuning, one 10 Hz away is; the characters of the old channel that were on the way change nothing
    for (hz, left, next, want) in [
        (600.0, 2, 3, [label(3, "CQ G4QRN")]),
        (610.0, 3, 4, [label(4, "CQ G4QRN?")]),
    ] {
        click(&mut app, hz);
        channel_says(&mut app, left, 20.0, "DE G4QRN ");
        channel_closes(&mut app, left, 22.0);
        channel_opens(&mut app, next, hz);
        assert_eq!(app.channel_call_labels(), want, "a click at {hz} Hz");
        channel_says(&mut app, next, 23.0, "TEST ");
        assert_eq!(app.channel_call_labels(), want, "{hz} Hz, after a word");
    }
    channel_says(&mut app, 4, 25.0, "CQ CQ DE DL5QSL DL5QSL K ");
    assert_eq!(app.channel_call_labels(), [label(4, "CQ DL5QSL")]);
    // a tone where nothing was heard has no callsign
    click(&mut app, 900.0);
    channel_closes(&mut app, 4, 30.0);
    channel_opens(&mut app, 5, 900.0);
    assert!(app.channel_call_labels().is_empty());
    app.stop();
    std::fs::remove_file(wav).ok();
}

/// The review of T39.36: after a Clear a new session, and a playback from the start, count their channels from below the old numbers. A signal tuned to
/// then counted as left, so after a step of the tuning its callsign had a `?`.
#[test]
fn a_new_session_does_not_take_its_channels_for_those_of_the_old_one() {
    type Start = fn(&mut crate::state::AppState);
    let starts: [(&str, u32, Start); 2] = [
        ("a session", 4, |state| {
            state.begin_session();
        }),
        ("a playback", 0, |state| state.reset_playback()),
    ];
    for (name, first, start) in starts {
        let mut app = app_in("label-session", Settings::default());
        app.mode = ModeChoice::Multi;
        for channel in 0..10 {
            channel_opens(&mut app, channel, 400.0 + 100.0 * f64::from(channel));
        }
        for channel in 4..10 {
            channel_closes(&mut app, channel, 5.0);
        }
        app.state.clear_text();
        start(&mut app.state);
        app.mode = ModeChoice::Single;
        app.state.exch.tune_signal(400.0, 0.0);
        channel_opens(&mut app, 0, 600.0);
        channel_says(&mut app, 0, 1.0, "CQ CQ DE DL5QSL DL5QSL K ");
        app.state.exch.tune_signal(10.0, 10.0);
        channel_closes(&mut app, 0, 9.0);
        channel_opens(&mut app, 1, 610.0);
        let want = [(first + 1, "CQ DL5QSL".to_string())];
        assert_eq!(app.channel_call_labels(), want, "{name}");
    }
}

/// T67.33c: the exchange card follows a tuning in the window: it hides the station before when that one is out of reach, and one that can still be heard stays.
#[test]
fn the_exchange_card_is_of_the_station_that_was_tuned_to() {
    for (hz, reach, stays) in [
        (640.0, 100.0, true),
        (900.0, 100.0, false),
        (900.0, 400.0, true),
    ] {
        let mut app = app_in("card-tuned", Settings::default());
        app.extra.capture_hz = reach;
        app.mode = ModeChoice::Single;
        app.freq_hz = 600.0;
        app.note_sent_mode();
        channel_opens(&mut app, 0, 600.0);
        channel_says(&mut app, 0, 1.0, "CQ TEST DL5QSL DL5QSL TEST ");
        let run = |app: &CwApp| app.state.exch.areas(None).run.call;
        assert_eq!(run(&app).as_deref(), Some("DL5QSL"));
        app.freq_hz = hz;
        app.tune_cards(hz, hz - 600.0, 0.0);
        assert_eq!(
            run(&app).is_some(),
            stays,
            "{hz} {reach}, before a signal is there"
        );
        app.note_sent_mode();
        channel_closes(&mut app, 0, 6.0);
        channel_opens(&mut app, 1, hz);
        assert_eq!(run(&app).is_some(), stays, "{hz} {reach}");
        // the radio on another band: nobody from before is there
        app.state.leave();
        channel_closes(&mut app, 1, 7.0);
        channel_opens(&mut app, 2, hz);
        assert!(run(&app).is_none());
    }
}

/// An app with a silent file that plays, for what only a running engine is told.
fn app_that_runs(name: &str) -> CwApp {
    let mut app = app_in(name, Settings::default());
    let wav = std::env::temp_dir().join(format!("cw-app-{name}-{}.wav", std::process::id()));
    cw_sim::wav::write_wav_i16(&wav, &vec![0.0; 16000], 8000).unwrap();
    app.wav_path = wav.to_string_lossy().into_owned();
    app.start_file();
    app.wait_for_engine();
    assert!(app.worker.is_some(), "{:?}", app.ui_error);
    app
}

/// The same with the pair of RTTY, which is tuned by its own setting.
#[test]
fn the_exchange_card_follows_the_tuning_of_the_rtty_pair() {
    for (from, by, stays) in [
        (ModeChoice::Single, 30.0, true),
        (ModeChoice::Single, 250.0, false),
        (ModeChoice::Multi, 30.0, true),
        (ModeChoice::Multi, 400.0, false),
    ] {
        let mut app = app_that_runs("card-tuned-rtty");
        // the capture range of CW is none of RTTY
        app.extra.capture_hz = 300.0;
        app.set_mode(from);
        app.sync_engine(app.effective_decoder());
        app.set_rtty(true);
        app.sync_engine(app.effective_decoder());
        let hz = app.extra.rtty.center_hz;
        channel_opens(&mut app, 0, hz);
        channel_says(&mut app, 0, 1.0, "CQ TEST DE DL5QSL DL5QSL CQ ");
        let run = |app: &CwApp| app.state.exch.areas(None).run.call;
        assert_eq!(run(&app).as_deref(), Some("DL5QSL"));
        assert!(app.set_rtty_center(hz - by));
        app.sync_engine(app.effective_decoder());
        channel_closes(&mut app, 0, 6.0);
        channel_opens(&mut app, 1, hz - by);
        assert_eq!(run(&app).is_some(), stays, "{from:?} {by}");
    }
}

/// From many signals to RTTY and back the window has one signal, and so has the engine: it is told when RTTY goes on, for it keeps its last mode.
#[test]
fn rtty_from_many_signals_leaves_the_engine_with_one() {
    let mut app = app_that_runs("rtty-from-many");
    app.set_mode(ModeChoice::Multi);
    app.sync_engine(app.effective_decoder());
    assert!(!app.sent_one_signal);
    app.set_rtty(true);
    app.sync_engine(app.effective_decoder());
    assert!(app.sent_one_signal && !app.pending_mode_send);
    app.set_rtty(false);
    app.sync_engine(app.effective_decoder());
    assert!(app.sent_one_signal && app.mode == ModeChoice::Single);
}

/// T67.33c: a change between CW and RTTY empties the exchange card, also at the very tone of the station before.
#[test]
fn the_exchange_card_is_not_of_the_other_receiver() {
    let mut app = app_that_runs("card-receiver");
    let run = |app: &CwApp| app.state.exch.areas(None).run.call;
    let hz = app.freq_hz;
    for (channel, rtty) in [(0, true), (1, false)] {
        channel_opens(&mut app, channel, hz);
        let t0 = 1.0 + 20.0 * f64::from(channel);
        channel_says(&mut app, channel, t0, "CQ TEST DE DL5QSL DL5QSL CQ ");
        assert_eq!(run(&app).as_deref(), Some("DL5QSL"), "{rtty}");
        app.toggle_rtty();
        assert_eq!(app.extra.rtty_enabled, rtty);
        app.sync_engine(app.effective_decoder());
        channel_closes(&mut app, channel, t0 + 5.0);
        channel_opens(&mut app, channel + 1, hz);
        assert!(run(&app).is_none(), "{rtty}");
    }
}

/// The UX review of T39.36: a step of the arrow keys or of the wheel is fine tuning and leaves the callsign at the tone. In a long QSO it would be gone
/// until the station gives it again, and with it the mark of the DX station.
#[test]
fn a_step_of_the_keys_or_of_the_wheel_leaves_the_callsign_at_the_tone() {
    use egui::{Key, Modifiers};
    let mut app = app_in("label-step", Settings::default());
    let wav = cw_testkit::temp_dir().join(format!("cw-app-label-step-{}.wav", std::process::id()));
    cw_sim::wav::write_wav_i16(&wav, &vec![0.0; 16000], 8000).unwrap();
    app.wav_path = wav.to_string_lossy().into_owned();
    app.start_file();
    app.wait_for_engine();
    assert!(app.worker.is_some(), "{:?}", app.ui_error);
    let ctx = egui::Context::default();
    crate::glyphs::install(&ctx);
    let size = egui::vec2(900.0, 150.0);
    let frame = |app: &mut CwApp, events: Vec<egui::Event>| {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            events,
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| {
            app.handle_shortcuts(ui.ctx());
            app.waterfall_panel(ui);
        });
        out.textures_delta.clear();
        app.sync_engine(app.effective_decoder());
    };
    let wheel = |y: f32| egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Line,
        delta: egui::vec2(0.0, y),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Wheel,
        modifiers: Modifiers::NONE,
    };
    channel_opens(&mut app, 0, 600.0);
    channel_says(&mut app, 0, 1.0, "CQ CQ DE DL5QSL DL5QSL K ");
    // the pointer rests on the picture
    for _ in 0..2 {
        let over = egui::Event::PointerMoved((size * 0.5).to_pos2());
        frame(&mut app, vec![over]);
    }
    let right = key_event(Key::ArrowRight, Modifiers::NONE);
    let far_left = key_event(Key::ArrowLeft, Modifiers::SHIFT);
    let tunings = [
        ("a key", right, 610.0, true),
        ("the wheel", wheel(1.0), 620.0, true),
        ("the wheel back", wheel(-1.0), 610.0, true),
        ("five steps at once", far_left, 560.0, false),
    ];
    for (n, (name, event, hz, kept)) in (0..).zip(tunings) {
        frame(&mut app, vec![event]);
        assert!((app.freq_hz - hz).abs() < 1e-9, "{name}: {}", app.freq_hz);
        channel_closes(&mut app, n, 10.0 + f64::from(n));
        channel_opens(&mut app, n + 1, hz);
        let want = kept.then(|| (n + 1, "CQ DL5QSL".to_string()));
        let want: Vec<_> = want.into_iter().collect();
        assert_eq!(app.channel_call_labels(), want, "{name}");
    }
    app.stop();
    std::fs::remove_file(wav).ok();
}

/// Deterministic text for the frame-time measurement (T39.55): words of a QSO, a paragraph break every eight words.
fn long_transcript_events(chars: usize) -> Vec<cw_engine::EngineEvent> {
    const WORDS: [&str; 14] = [
        "CQ", "DE", "DL1ABC", "5NN", "14", "TU", "73", "UR", "RST", "599", "K", "SP9XYZ", "NAME",
        "HANS",
    ];
    let mut seed: u64 = 0x2545_F491_4F6C_DD1D;
    let mut out = Vec::with_capacity(chars);
    let mut t = 1.0_f64;
    let mut n_words = 0;
    while out.len() < chars {
        seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        let word = WORDS[(seed >> 33) as usize % WORDS.len()];
        for c in word.chars().chain(std::iter::once(' ')) {
            let tok = if c == ' ' {
                cw_core::token::SPACE
            } else {
                cw_core::token::encode(&c.to_string()).expect("a letter or digit")[0]
            };
            out.push(cw_engine::EngineEvent::Char {
                channel: 0,
                ch: cw_core::decoder::DecodedChar::new(tok, t, 0.9),
            });
            t += 0.1;
        }
        n_words += 1;
        if n_words % 8 == 0 {
            t += 2.0;
        }
    }
    out.truncate(chars);
    out
}

/// T39.55: the frame time of the main window with a long transcript, before and after a change of the history limit.
/// A measurement, not a check: it prints the median and the 95th percentile of the frames, so it is ignored by default.
/// `flock /tmp/cw-cargo.lock cargo test --release -p cw-app frame_time_of_a_long_transcript -- --ignored --nocapture`
#[test]
#[ignore = "measurement (T39.55): prints frame times, run with --ignored --nocapture"]
fn frame_time_of_a_long_transcript() {
    let frames: usize = 120;
    for limit in [4000_usize, 20_000, 100_000] {
        let d =
            cw_testkit::temp_dir().join(format!("cw-app-frametime-{limit}-{}", std::process::id()));
        std::fs::remove_dir_all(&d).ok();
        let mut s = Settings::default();
        s.normalize_workspaces();
        s.history_chars = limit;
        let mut app = CwApp::with_settings(s, d.join("settings.json"));
        app.state.apply(cw_engine::EngineEvent::ChannelOpened {
            channel: 0,
            freq_hz: 600.0,
            time_s: 0.0,
        });
        // more text than either limit keeps, so the transcript is full at the limit
        for ev in long_transcript_events(120_000) {
            app.state.apply(ev);
        }
        app.drain_events();
        let kept = app.state.channels.first().map_or(0, |c| c.chars.len());
        let ctx = egui::Context::default();
        crate::glyphs::install(&ctx);
        let kind = app.effective_decoder();
        let mut times = Vec::with_capacity(frames);
        for i in 0..frames {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1200.0, 800.0),
                )),
                ..Default::default()
            };
            let start = std::time::Instant::now();
            let mut out = ctx.run_ui(input, |ui| app.main_layout(ui, kind.clone()));
            out.textures_delta.clear();
            if i >= 10 {
                times.push(start.elapsed().as_secs_f64() * 1000.0);
            }
        }
        times.sort_by(f64::total_cmp);
        let median = times[times.len() / 2];
        let p95 = times[(times.len() * 95) / 100];
        println!(
            "T39.55 history_chars={limit} kept_chars={kept} frames={} median_ms={median:.2} p95_ms={p95:.2}",
            times.len()
        );
    }
}

#[test]
fn a_new_session_or_file_keeps_the_picture_speed_of_the_setting() {
    // T38.16: the state of a new session or file takes the speed of the setting, not the old one column per decoder row
    let mut app = app_in("wf-speed-fresh", Settings::default());
    // the horizontal picture: its own speed (D-4; the vertical one is the default 8 rows a second)
    app.extra.wf_orient = "horizontal".into();
    app.extra.wf_speed = 4;
    let state = app.fresh_state();
    assert_eq!(state.waterfall.column_s(), 0.25);
    app.state = state;
    assert_eq!(app.state.waterfall.column_s(), 0.25);
    app.extra.wf_speed = 0;
    assert_ne!(app.fresh_state().waterfall.column_s(), 0.25);
}

/// T67.20: the cards know the callsign book after the models are read and in the state of every new session or file, and Clear keeps it. The card and the text
/// for the clipboard have the callsign of the list then.
#[test]
fn the_cards_know_the_callsign_book_in_every_new_session() {
    use cw_core::decoder::DecodedChar;
    let d = std::env::temp_dir().join(format!("cw-app-t6720-book-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    let scp = d.join("MASTER.SCP");
    std::fs::write(&scp, "SP8ABC\nDL1ABC\n").unwrap();
    let settings = Settings {
        scp_path: scp.to_str().unwrap().into(),
        workspace: "contest".into(),
        ..Settings::default()
    };
    let mut app = app_in("t6720", settings);
    let contact = |app: &mut CwApp, t0: f64| {
        let state = &mut app.state;
        state.apply(EngineEvent::ChannelOpened {
            channel: 0,
            freq_hz: 600.0,
            time_s: t0,
        });
        // the callsigns of the list, and then two letters of the first one are read wrong
        for (i, call) in ["DL1ABC", "SP8ABC"].into_iter().enumerate() {
            let c = cw_lang::CallCandidate {
                id: i as u32,
                t_first: t0,
                t_last: t0,
                ..cw_lang::CallCandidate::named(call, 0)
            };
            state.apply(EngineEvent::CallCandidate(c));
        }
        let text = cw_core::token::encode("CQ TEST DK1AXC TEST").unwrap();
        for (i, token) in text.into_iter().chain([cw_core::token::SPACE]).enumerate() {
            let ch = DecodedChar::new(token, t0 + 1.0 + 0.1 * i as f64, 0.9);
            state.apply(EngineEvent::Char { channel: 0, ch });
        }
        app.state.exch.set_tone_calls(Vec::new(), true);
        let areas = app.exchange_areas();
        let read = app.state.exch.read_on(None, &areas);
        (areas.run.call, read[0].clone())
    };
    let listed = (Some("DL1ABC".to_string()), Some("DK1AXC".to_string()));
    app.state.radar_on = true;
    assert_eq!(contact(&mut app, 1.0), listed, "at the start");
    // the queue has what was read, and is told what the card shows for that station; the lines of text know it too
    let rows = app.radar_frame().queue_rows;
    let row = rows.first().and_then(|r| r.call.as_ref());
    assert_eq!(row.map(|c| c.text.as_str()), Some("DK1AXC"));
    let of_card = app.listed_of(None);
    assert_eq!(of_card[1], None);
    let station = app.listed_stations(&rows, &[]);
    assert_eq!(station.get(&0), of_card[0].as_ref());
    assert_eq!(station.get(&0).map(|l| l.shown.as_str()), Some("DL1ABC"));
    app.state = app.fresh_state();
    assert_eq!(contact(&mut app, 1.0), listed, "a new session");
    app.state.clear_text();
    assert_eq!(contact(&mut app, 60.0), listed, "after a Clear");
    app.extra.scp_path = d.join("NONE.SCP").to_str().unwrap().into();
    app.exe_dir = None;
    app.cwd = d.clone();
    app.refresh_models();
    app.state = app.fresh_state();
    let read = (Some("DK1AXC".to_string()), None);
    assert_eq!(contact(&mut app, 1.0), read, "without a book");
    std::fs::remove_dir_all(&d).ok();
}

/// T67.20, an app in the area `workspace` whose card shows two callsigns of the list: DL1ABC, which it has read as DK1AXC, and the caller SP8ABC, read as
/// SM8AEC, who sent a report. Returns it with the folder of its callsign book.
fn app_with_listed_calls(dir: &str, workspace: crate::workspace::Workspace) -> (CwApp, PathBuf) {
    let d = std::env::temp_dir().join(format!("cw-app-t6720-{dir}-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    let scp = d.join("MASTER.SCP");
    std::fs::write(&scp, "SP8ABC\nDL1ABC\n").unwrap();
    let settings = Settings {
        scp_path: scp.to_str().unwrap().into(),
        ..Settings::default()
    };
    let mut app = app_in(dir, settings);
    app.switch_workspace(workspace);
    let dx = workspace == crate::workspace::Workspace::Dx;
    app.extra.side_card = if dx { "dx" } else { "exchange" }.into();
    app.state.radar_on = true;
    // a session that hears silence: a list of a stopped receiver proposes nothing
    let mut cfg = Settings::default().to_engine_config(8000);
    cfg.decoder = DecoderKind::Classic;
    let silence = crate::demo::DemoSource::with_rate(vec![0.0; 80_000], 1.0, 8000);
    app.worker = Some(Worker::spawn(cfg, Box::new(silence)).unwrap().0);
    let state = &mut app.state;
    state.apply(EngineEvent::ChannelOpened {
        channel: 0,
        freq_hz: 600.0,
        time_s: 0.0,
    });
    for (id, call) in (0..).zip(["DL1ABC", "SP8ABC"]) {
        let call = cw_lang::CallCandidate {
            id,
            t_first: 0.5,
            t_last: 0.5,
            ..cw_lang::CallCandidate::named(call, 0)
        };
        state.apply(EngineEvent::CallCandidate(call));
    }
    state.exch.set_tone_calls(Vec::new(), true);
    for (t0, text) in [
        (1.0, "CQ TEST DK1AXC DK1AXC TEST"),
        (6.0, "SM8AEC 5NN 14"),
        (10.0, "5NN 15"),
        (14.0, "TU DK1AXC TEST"),
    ] {
        let text = cw_core::token::encode(text).unwrap();
        for (i, token) in text.into_iter().chain([cw_core::token::SPACE]).enumerate() {
            let ch = cw_core::decoder::DecodedChar::new(token, t0 + 0.1 * i as f64, 0.9);
            state.apply(EngineEvent::Char { channel: 0, ch });
        }
        state.exch.tick(t0 + 3.0);
        state.stream_time_s = t0 + 3.0;
    }
    (app, d)
}

/// A frame of the panel beside the text: its texts and the middles of its circles.
type SideShapes = (Vec<(String, egui::Rect)>, Vec<egui::Pos2>);

fn side_shapes(app: &mut CwApp, ctx: &egui::Context, events: Vec<egui::Event>) -> SideShapes {
    fn all(shape: &egui::Shape, out: &mut SideShapes) {
        match shape {
            egui::Shape::Text(t) => {
                let at = t.visual_bounding_rect();
                out.0.push((t.galley.text().into(), at));
            }
            egui::Shape::Circle(c) => out.1.push(c.center),
            egui::Shape::Vec(v) => v.iter().for_each(|s| all(s, out)),
            _ => {}
        }
    }
    let size = egui::vec2(1366.0, 1000.0);
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
        events,
        ..Default::default()
    };
    let mut out = ctx.run_ui(input, |ui| app.side_panel(ui));
    out.textures_delta.clear();
    let mut shapes = SideShapes::default();
    out.shapes.iter().for_each(|c| all(&c.shape, &mut shapes));
    shapes
}

/// T67.20: the DX card has the report of the DX station by the callsign that stands on the exchange card and by the one that it has read.
#[test]
fn the_dx_card_has_the_report_of_a_station_whose_callsign_is_of_the_list() {
    let (mut app, d) = app_with_listed_calls("dx", crate::workspace::Workspace::Dx);
    let ctx = egui::Context::default();
    crate::glyphs::install(&ctx);
    for (dx, sent) in [("SP8ABC", true), ("SM8AEC", true), ("SP8ABD", false)] {
        app.extra.dx_call = dx.into();
        side_shapes(&mut app, &ctx, vec![]);
        let (texts, _) = side_shapes(&mut app, &ctx, vec![]);
        let report = texts.iter().any(|t| t.0.contains("5NN"));
        assert_eq!(report, sent, "{dx}: {texts:?}");
    }
    std::fs::remove_dir_all(&d).ok();
}

/// T67.20: on the panel of the Contest area a callsign of the list has its dots and its tooltip, and the chip of its station, which the Radar knows by the
/// callsign that was read.
#[test]
fn the_side_panel_marks_a_callsign_of_the_list_and_finds_its_station() {
    let (mut app, d) = app_with_listed_calls("side", crate::workspace::Workspace::Contest);
    let ctx = egui::Context::default();
    crate::glyphs::install(&ctx);
    ctx.global_style_mut(|s| s.interaction.tooltip_delay = 0.0);
    side_shapes(&mut app, &ctx, vec![]);
    let (texts, dots) = side_shapes(&mut app, &ctx, vec![]);
    let mut calls = texts.iter().filter(|t| t.0 == "DL1ABC").map(|t| t.1);
    // the chip stands in the caption of the area, over the callsign
    let (chip, call) = (calls.next().unwrap(), calls.next().unwrap());
    assert!(chip.bottom() < call.top() && chip.height() < call.height());
    let under = egui::Rect::from_min_max(call.left_center(), call.right_bottom()).expand(8.0);
    let of_call = dots.iter().filter(|p| under.contains(**p)).count();
    assert!(of_call > 8, "{call:?} {dots:?}");
    let over = |at: egui::Rect| vec![egui::Event::PointerMoved(at.center())];
    side_shapes(&mut app, &ctx, over(call));
    side_shapes(&mut app, &ctx, vec![]);
    let (texts, _) = side_shapes(&mut app, &ctx, vec![]);
    let tip = crate::listed::tip("DK1AXC");
    assert!(texts.iter().any(|t| t.0.contains(&tip)), "{texts:?}");
    std::fs::remove_dir_all(&d).ok();
}

/// T67.20: the quiz asks about the callsign that stands in the text, not about that of the list.
#[test]
fn the_quiz_asks_about_the_callsign_that_was_read() {
    let (mut app, d) = app_with_listed_calls("quiz", crate::workspace::Workspace::Learn);
    app.extra.learn_quiz = true;
    app.learn_quiz_step(true, true);
    for (t0, text) in [(20.0, "SM8AEC 5NN 14 "), (24.0, "5NN 15 ")] {
        for (t, token) in (0..).zip(cw_core::token::encode(text).unwrap()) {
            let ch = cw_core::decoder::DecodedChar::new(token, t0 + 0.1 * f64::from(t), 0.9);
            app.state.apply(EngineEvent::Char { channel: 0, ch });
        }
        app.state.exch.tick(t0 + 3.0);
    }
    app.state.exch.tick(30.0);
    app.state.stream_time_s = 30.0;
    assert_eq!(app.exchange_areas().caller.call.as_deref(), Some("SP8ABC"));
    app.learn_quiz_step(true, true);
    let asked = app.state.quiz.hold_call();
    assert!(matches!(asked, Some("SM8AEC" | "DK1AXC")), "{asked:?}");
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn the_speed_keys_work_only_while_the_waterfall_is_on_the_screen() {
    // T38.16: the page changes the speed only while the waterfall is shown; the program the same (the compact bar has no picture)
    let mut app = app_in("wf-keys", Settings::default());
    assert!(app.wf_speed_key_applies());
    app.window_mode = crate::compact::WindowMode::Compact;
    assert!(!app.wf_speed_key_applies(), "the bar mode has no waterfall");
    app.window_mode = crate::compact::WindowMode::Full;
    app.settings_open = true;
    assert!(
        !app.wf_speed_key_applies(),
        "no change while a settings window is open"
    );
}

#[test]
fn the_swap_of_the_card_holds_across_the_frames_of_the_same_format() {
    // T38.19: the card hands its format to the tracker in every frame (`sync_exchange`); the operator's swap must survive those
    // frames, and only a change of the format starts over
    let mut app = app_in("swap-frames", Settings::default());
    app.profile_note = Some((
        cw_engine::ContextProfile::Contest {
            exchange: cw_lang::exchange::ExchangeFormat::RstZone,
        },
        None,
    ));
    let heard = |app: &mut CwApp, t0: f64, text: &str| {
        let mut toks = cw_core::token::encode(text.trim_end()).unwrap();
        if text.ends_with(' ') {
            toks.push(cw_core::token::SPACE);
        }
        for (i, t) in toks.into_iter().enumerate() {
            app.state.exch.push(
                0,
                &cw_core::decoder::DecodedChar::new(t, t0 + 0.1 * i as f64, 0.9),
            );
        }
        app.state.exch.tick(t0 + 10.0);
    };
    // the format is set before the first word, as the frames do
    app.sync_exchange();
    heard(&mut app, 1.0, "CQ TEST DL1ABC TEST ");
    heard(&mut app, 8.0, "S52AB 5NN 14 ");
    let before = app.state.exch.areas(None);
    assert!(
        before.caller.call.is_some() || before.run.call.is_some(),
        "{before:?}"
    );
    app.swap_exchange_roles();
    let swapped = app.state.exch.areas(None);
    assert_ne!(swapped, before, "the swap changes the card");
    for _ in 0..3 {
        app.sync_exchange();
    }
    assert_eq!(
        app.state.exch.areas(None),
        swapped,
        "the frames with the same format keep the swap"
    );
}

#[test]
fn a_two_row_bar_clears_the_exchange_line_flag_so_x_does_nothing_without_the_line() {
    // CR38b-1 (D-6): the bar of two rows draws no exchange line; the flag of an earlier frame must not let X work there
    let mut app = app_in("bar-flag", Settings::default());
    app.window_mode = crate::compact::WindowMode::Compact;
    app.bar_exchange_shown = true; // what a one-row frame with the line left behind
    let ctx = egui::Context::default();
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1000.0, 110.0),
        )),
        ..Default::default()
    };
    let mut out = ctx.run_ui(input, |ui| app.compact_ui(ui));
    out.textures_delta.clear();
    assert!(
        !app.bar_exchange_shown,
        "a frame of the two-row bar (no line) clears the flag"
    );
    assert!(
        !app.swap_key_applies(),
        "X does nothing without a line on the screen"
    );
}

#[test]
fn a_typed_cw_tone_outside_200_to_3500_is_refused_with_a_note() {
    let mut app = app_in("cw-tone-range", Settings::default());
    app.freq_hz = 600.0;
    // the whole range is taken, including the old edges and beyond
    for hz in [200.0, 1500.0, 1800.0, 3400.0, 3500.0] {
        assert!(app.take_cw_tone(hz, false), "{hz}");
        assert!((app.freq_hz - hz).abs() < 1e-9);
    }
    assert!(
        app.rtty_note_text().is_none(),
        "no note for a value in range"
    );
    // a typed value outside is not taken: the old tuning stays and the note names the range
    app.freq_hz = 2000.0;
    for hz in [199.0, 3501.0, 5000.0, 0.0, -10.0, f64::NAN] {
        assert!(!app.take_cw_tone(hz, false), "{hz}");
        assert!((app.freq_hz - 2000.0).abs() < 1e-9);
    }
    let note = app.rtty_note_text().expect("a note");
    assert!(note.contains("200") && note.contains("3500"), "{note}");
    assert!(
        note.contains("2000"),
        "the note says which tuning stays: {note}"
    );
    // the note goes when a later tuning is taken: the field, a click or the menu (`listen_to`), the arrow keys of the window
    assert!(app.rtty_note_text().is_some());
    assert!(app.take_cw_tone(1500.0, false));
    assert!(app.rtty_note_text().is_none(), "the field took a tone");
    app.note_cw_out_of_range();
    app.listen_to(1800.0);
    assert!(app.rtty_note_text().is_none(), "listen here took a tone");
    app.note_cw_out_of_range();
    app.freq_hz = 2000.0;
    app.note_cw_out_of_range();
    // a note about the tuning does not outlive a change of the receiver
    app.set_mode(ModeChoice::Multi);
    assert!(app.rtty_note_text().is_none());
    app.set_mode(ModeChoice::Single);
    app.note_cw_out_of_range();
    assert!(app.rtty_note_text().is_some());
    app.set_rtty(true);
    assert!(app.rtty_note_text().is_none());
    app.set_rtty(false);
    // a drag past an edge stops at the edge
    assert!(app.take_cw_tone(4000.0, true));
    assert!((app.freq_hz - 3500.0).abs() < 1e-9);
    assert!(app.take_cw_tone(50.0, true));
    assert!((app.freq_hz - 200.0).abs() < 1e-9);
}

#[test]
fn a_tuning_saved_in_the_old_range_stays_valid_and_the_new_range_is_kept() {
    let with = |hz: f64| {
        Settings {
            target_hz: hz,
            ..Settings::default()
        }
        .sanitized()
        .target_hz
    };
    assert!((with(1500.0) - 1500.0).abs() < 1e-9);
    assert!((with(300.0) - 300.0).abs() < 1e-9);
    assert!((with(2600.0) - 2600.0).abs() < 1e-9);
    assert!((with(9000.0) - 3500.0).abs() < 1e-9);
    assert!((with(10.0) - 200.0).abs() < 1e-9);
}

/// Writes a synthetic IQ file (silence) with the given rate and format; `frames` frames, with a centre frequency and a start
/// time in the header when `center` is given.
fn write_iq_file(
    path: &std::path::Path,
    rate: u32,
    format: cw_iq::iqfile::SampleFormat,
    frames: usize,
    center: Option<f64>,
) {
    let spec = cw_iq::iqfile::IqHeader {
        sample_rate: rate,
        format,
        center_hz: center,
        start_unix: center.map(|_| 1_795_824_000.0),
    };
    let mut w =
        cw_iq::iqfile::IqWriter::create(path, &spec, std::collections::BTreeMap::new()).unwrap();
    w.write(&vec![(0.0f32, 0.0f32); frames]).unwrap();
    w.finish().unwrap();
}

#[test]
fn an_iq_file_opens_in_its_panel_and_a_wav_or_a_capture_takes_the_place_back() {
    use cw_iq::iqfile::SampleFormat;
    let d = cw_testkit::temp_dir().join(format!("cw-app-iq-open-{}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    std::fs::create_dir_all(&d).unwrap();
    let mut app = app_in("iq-open", Settings::default());
    // a 24-bit IQ file with its centre frequency and start time
    let iq = d.join("band.wav");
    write_iq_file(
        &iq,
        96_000,
        SampleFormat::S24,
        96_000 * 3,
        Some(7_048_000.0),
    );
    app.wav_path = iq.to_str().unwrap().into();
    app.start_file();
    app.wait_for_engine();
    assert!(app.worker.is_none(), "an IQ file is not played");
    assert!(app.ui_error.is_none(), "{:?}", app.ui_error);
    let open = app.iq_file.as_ref().expect("the IQ file is open");
    assert_eq!(open.info.name, "band.wav");
    assert_eq!(open.info.rate_text, "96 kHz");
    assert_eq!(open.info.duration_text, "0:00:03");
    assert_eq!(open.info.center_text.as_deref(), Some("7048 kHz (40 m)"));
    assert!(open.info.decodable);
    // the panel draws in the place of the waterfall (and nothing else is wrong with a frame)
    let ctx = egui::Context::default();
    waterfall_frame(&mut app, &ctx, vec![]);
    waterfall_frame(&mut app, &ctx, vec![]);
    assert!(app.iq_file.is_some());
    // a WAV file takes the place back
    let wav = d.join("silence.wav");
    cw_sim::wav::write_wav_i16(&wav, &vec![0.0; 16000], 8000).unwrap();
    app.wav_path = wav.to_str().unwrap().into();
    app.start_file();
    app.wait_for_engine();
    assert!(app.worker.is_some(), "{:?}", app.ui_error);
    assert!(app.iq_file.is_none(), "the audio file closes the IQ panel");
    // and an IQ file opened over the playing file stops it
    app.wav_path = iq.to_str().unwrap().into();
    app.start_file();
    app.wait_for_engine();
    assert!(app.worker.is_none(), "the playing file stops");
    assert!(app.iq_file.is_some());
    // close
    app.close_iq_file();
    assert!(app.iq_file.is_none());
    std::fs::remove_dir_all(&d).ok();
}

/// T67.19: a file opened while the band is received ends the band mode, as it ends a capture (the picture of the band would cover its text); the
/// band started over an open IQ file takes the place of that file's view until Stop.
#[test]
fn a_file_opened_while_the_band_is_received_ends_the_band() {
    use cw_iq::iqfile::SampleFormat;
    let d = cw_testkit::temp_dir().join(format!("cw-app-band-file-{}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    std::fs::create_dir_all(&d).unwrap();
    let mut s = Settings {
        session_log: false,
        ..Settings::default()
    };
    s.sdr.use_sdr = true;
    s.sdr.mode = crate::sdr::MODE_BAND.into();
    let mut app = app_in("band-file", s);
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    app.model = Some(root.join(cw_iq::trackdec::DEFAULT_MODEL_DIR));
    let wav = d.join("silence.wav");
    cw_sim::wav::write_wav_i16(&wav, &vec![0.0; 16000], 8000).unwrap();
    let iq = d.join("band.wav");
    let center = Some(7_048_000.0);
    write_iq_file(&iq, 96_000, SampleFormat::S24, 96_000 * 3, center);
    for (path, audio) in [(&wav, true), (&iq, false)] {
        app.start_band_with(false);
        app.wait_for_start();
        assert!(app.band.is_some(), "{:?}", app.ui_error);
        app.wav_path = path.to_str().unwrap().into();
        app.start_file();
        app.wait_for_engine();
        assert!(app.band.is_none(), "audio {audio}");
        assert_eq!(app.worker.is_some(), audio, "{:?}", app.ui_error);
        assert_eq!(app.iq_panel_shown(), !audio);
        app.stop();
    }
    app.start_band_with(false);
    app.wait_for_start();
    assert!(app.band.is_some() && !app.iq_panel_shown());
    app.stop();
    assert!(app.band.is_none() && app.iq_panel_shown());
    // the last table of the band is read before the file that stayed open, and a file that is opened takes its place (T67.50a)
    app.band_ui.stopped = true;
    assert!(app.band_shown() && !app.iq_panel_shown());
    app.start_file();
    app.wait_for_engine();
    assert!(!app.band_shown() && app.iq_panel_shown());
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn a_file_that_does_not_open_says_why_in_the_words_of_the_page() {
    let d = cw_testkit::temp_dir().join(format!("cw-app-bad-wav-{}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    std::fs::create_dir_all(&d).unwrap();
    let mut app = app_in("bad-wav", Settings::default());
    // a good file, cut inside its data
    let good = d.join("good.wav");
    cw_sim::wav::write_wav_i16(&good, &vec![0.0; 16000], 8000).unwrap();
    let bytes = std::fs::read(&good).unwrap();
    let cases: [(&str, Vec<u8>, &str); 3] = [
        ("empty.wav", vec![], txt().wav_why_empty),
        (
            "text.wav",
            b"this is not a wav file at all".to_vec(),
            txt().wav_why_not_wav,
        ),
        ("cut.wav", bytes[..1000].to_vec(), txt().wav_why_truncated),
    ];
    for (name, content, reason) in cases {
        let path = d.join(name);
        std::fs::write(&path, content).unwrap();
        app.wav_path = path.to_str().unwrap().into();
        app.start_file();
        app.wait_for_engine();
        assert!(app.worker.is_none() && app.iq_file.is_none());
        let e = app.ui_error.clone().expect(name);
        assert!(e.contains(name) && e.contains(reason), "{name}: {e}");
        // the raw words of the reader do not reach the person
        assert!(!e.contains("Failed to read") && !e.contains("RIFF"), "{e}");
    }
    // a file that is not there: the reader's text in brackets
    app.wav_path = d.join("absent.wav").to_str().unwrap().into();
    app.start_file();
    app.wait_for_engine();
    let e = app.ui_error.clone().expect("missing");
    assert!(e.contains("absent.wav") && e.contains('('), "{e}");
    std::fs::remove_dir_all(&d).ok();
}

/// A plain two-channel WAV file (the layout of CW Skimmer and HDSDR: a `fmt ` chunk of 16 bytes) of silence.
fn plain_stereo_wav(code: u16, bits: u16, rate: u32, frames: usize) -> Vec<u8> {
    let block = 2 * bits / 8;
    let data = frames * usize::from(block);
    let mut v = b"RIFF".to_vec();
    v.extend(((36 + data) as u32).to_le_bytes());
    v.extend(b"WAVEfmt ");
    v.extend(16u32.to_le_bytes());
    v.extend(code.to_le_bytes());
    v.extend(2u16.to_le_bytes());
    v.extend(rate.to_le_bytes());
    v.extend((rate * u32::from(block)).to_le_bytes());
    v.extend(block.to_le_bytes());
    v.extend(bits.to_le_bytes());
    v.extend(b"data");
    v.extend((data as u32).to_le_bytes());
    v.extend(vec![0u8; data]);
    v
}

#[test]
fn a_stereo_audio_file_can_be_opened_as_iq_and_an_iq_file_as_audio() {
    use cw_iq::iqfile::SampleFormat;
    let d = cw_testkit::temp_dir().join(format!("cw-app-iq-both-{}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    std::fs::create_dir_all(&d).unwrap();
    let mut app = app_in("iq-both", Settings::default());
    // stereo 16-bit at 48 kHz without marks (CW Skimmer, HDSDR): plays as audio, and offers "Open as IQ"
    let skimmer = d.join("CWSkimmer.wav");
    std::fs::write(&skimmer, plain_stereo_wav(1, 16, 48_000, 48_000 * 2)).unwrap();
    app.wav_path = skimmer.to_str().unwrap().into();
    app.start_file();
    app.wait_for_engine();
    assert!(app.worker.is_some(), "{:?}", app.ui_error);
    assert!(app.iq_file.is_none());
    assert_eq!(app.iq_offer.as_deref(), Some(skimmer.as_path()));
    // the status bar draws the offer and says when it is clicked
    let ctx = egui::Context::default();
    waterfall_frame(&mut app, &ctx, vec![]);
    // "Open as IQ": the same file opens in the IQ panel, the centre frequency is typed by hand, the player stops, the offer goes
    app.open_offered_as_iq();
    app.wait_for_engine();
    assert!(app.worker.is_none(), "the file stops playing");
    assert!(app.iq_offer.is_none());
    let open = app.iq_file.as_ref().expect("the IQ panel");
    assert_eq!(open.info.center_hz, None);
    assert_eq!(open.info.rate_text, "48 kHz");
    assert!(open.info.audio_offer, "and it can go back to audio");
    waterfall_frame(&mut app, &ctx, vec![]);
    // "Open as audio" from the panel: plays as sound again, with the offer to open it as IQ
    app.open_iq_as_audio();
    app.wait_for_engine();
    assert!(app.worker.is_some(), "{:?}", app.ui_error);
    assert!(app.iq_file.is_none());
    assert_eq!(app.iq_offer.as_deref(), Some(skimmer.as_path()));
    app.stop();
    // a mono file has nothing to offer
    let mono = d.join("mono.wav");
    cw_sim::wav::write_wav_i16(&mono, &vec![0.0; 16000], 8000).unwrap();
    app.wav_path = mono.to_str().unwrap().into();
    app.start_file();
    app.wait_for_engine();
    assert!(app.worker.is_some());
    assert!(app.iq_offer.is_none());
    app.stop();
    // 96 kHz stereo float without marks is IQ by its rate, and can be played as audio (left channel)
    let fast = d.join("fast.wav");
    std::fs::write(&fast, plain_stereo_wav(3, 32, 96_000, 96_000 * 2)).unwrap();
    app.wav_path = fast.to_str().unwrap().into();
    app.start_file();
    app.wait_for_engine();
    assert!(app.worker.is_none() && app.iq_file.as_ref().is_some_and(|o| o.info.audio_offer));
    app.open_iq_as_audio();
    app.wait_for_engine();
    assert!(app.worker.is_some(), "{:?}", app.ui_error);
    assert!(app.iq_offer.is_some());
    app.stop();
    // a recorder's file name is IQ beyond doubt (no offer in the panel); a 24-bit stereo file is IQ by default and can be played as audio
    let named = d.join("20261128T000000Z_7048000_linear.wav");
    write_iq_file(&named, 96_000, SampleFormat::F32, 96_000, Some(7_048_000.0));
    app.wav_path = named.to_str().unwrap().into();
    app.start_file();
    app.wait_for_engine();
    assert!(app.iq_file.as_ref().is_some_and(|o| !o.info.audio_offer));
    let s24 = d.join("s24.wav");
    write_iq_file(&s24, 96_000, SampleFormat::S24, 96_000, None);
    app.wav_path = s24.to_str().unwrap().into();
    app.start_file();
    app.wait_for_engine();
    // T55.2: the audio readers take 24-bit, so "Open as audio" is offered (the file has no recorder's marks)
    assert!(app.iq_file.as_ref().is_some_and(|o| o.info.audio_offer));
    app.open_iq_as_audio();
    app.wait_for_engine();
    assert!(app.worker.is_some(), "{:?}", app.ui_error);
    app.stop();
    app.wav_path = s24.to_str().unwrap().into();
    app.start_file_as(crate::app::FileOpen::AsAudio);
    app.wait_for_engine();
    assert!(app.worker.is_some(), "{:?}", app.ui_error);
    app.stop();
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn the_offer_of_iq_follows_every_attempt_to_open_a_file() {
    let d = cw_testkit::temp_dir().join(format!("cw-app-iq-offer-{}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    std::fs::create_dir_all(&d).unwrap();
    let mut app = app_in("iq-offer", Settings::default());
    let good = d.join("good.wav");
    std::fs::write(&good, plain_stereo_wav(1, 16, 48_000, 48_000 * 2)).unwrap();
    app.wav_path = good.to_str().unwrap().into();
    app.start_file();
    app.wait_for_engine();
    assert_eq!(app.iq_offer.as_deref(), Some(good.as_path()));
    // a file that is not there: the offer of the file before is gone, not left standing for the wrong file
    app.wav_path = d.join("absent.wav").to_str().unwrap().into();
    app.start_file();
    app.wait_for_engine();
    assert!(app.ui_error.is_some() && app.iq_offer.is_none());
    // a stereo file whose audio does not play (a rate off the list: 32 kHz) says why and still offers IQ, without reading it
    let odd = d.join("odd.wav");
    std::fs::write(&odd, plain_stereo_wav(1, 16, 32_000, 32_000)).unwrap();
    app.wav_path = odd.to_str().unwrap().into();
    app.start_file();
    app.wait_for_engine();
    let e = app.ui_error.clone().expect("a rate that does not play");
    assert!(e.contains("32000") && e.contains("odd.wav"), "{e}");
    assert_eq!(app.iq_offer.as_deref(), Some(odd.as_path()));
    // a data chunk that promises more than the file has (cut short): the audio reader refuses it, the offer stays
    // (a header left open by a writer, RIFF and data 0xFFFFFFFF, is read to the end of the file since T55.3)
    let mut open = plain_stereo_wav(1, 16, 48_000, 4800);
    let len = open.len();
    open[40..44].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(len > 44);
    let unclosed = d.join("unclosed.wav");
    std::fs::write(&unclosed, &open).unwrap();
    app.wav_path = unclosed.to_str().unwrap().into();
    app.start_file();
    app.wait_for_engine();
    assert!(app.ui_error.is_some());
    assert_eq!(app.iq_offer.as_deref(), Some(unclosed.as_path()));
    app.stop();
    // "Open as IQ" on it: the panel opens and the next frame puts the focus on the frequency
    app.open_offered_as_iq();
    app.wait_for_engine();
    if let Some(open) = app.iq_file.as_ref() {
        assert_eq!(open.focus_center, open.info.center_hz.is_none());
    }
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn the_frequency_typed_survives_the_way_to_audio_and_back() {
    let d = cw_testkit::temp_dir().join(format!("cw-app-iq-typed-{}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    std::fs::create_dir_all(&d).unwrap();
    let mut app = app_in("iq-typed", Settings::default());
    let f = d.join("fast.wav");
    std::fs::write(&f, plain_stereo_wav(3, 32, 96_000, 96_000 * 2)).unwrap();
    app.wav_path = f.to_str().unwrap().into();
    app.start_file();
    app.wait_for_engine();
    app.iq_file.as_mut().expect("IQ by its rate").center_text = "7048".into();
    app.open_iq_as_audio();
    app.wait_for_engine();
    assert!(app.worker.is_some(), "{:?}", app.ui_error);
    assert!(app.focus_start, "the keyboard goes on to Start");
    app.open_offered_as_iq();
    app.wait_for_engine();
    let open = app.iq_file.as_ref().expect("IQ again");
    assert_eq!(open.center_text, "7048");
    assert!(open.focus_center);
    // another file does not get it
    let g = d.join("other.wav");
    std::fs::write(&g, plain_stereo_wav(3, 32, 96_000, 96_000 * 2)).unwrap();
    app.open_iq_as_audio();
    app.wait_for_engine();
    app.stop();
    app.wav_path = g.to_str().unwrap().into();
    app.start_file();
    app.wait_for_engine();
    assert_eq!(app.iq_file.as_ref().unwrap().center_text, "");
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn the_compact_bar_names_an_open_iq_file_in_both_forms_and_the_lists_of_rates_agree() {
    use cw_iq::iqfile::SampleFormat;
    let d = cw_testkit::temp_dir().join(format!("cw-app-iq-bar-{}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    std::fs::create_dir_all(&d).unwrap();
    let mut app = app_in("iq-bar", Settings::default());
    let named = d.join("20261128T000000Z_7028000_linear.wav");
    write_iq_file(&named, 96_000, SampleFormat::F32, 9600, Some(7_028_000.0));
    app.wav_path = named.to_str().unwrap().into();
    app.start_file();
    app.wait_for_engine();
    assert!(app.iq_file.is_some());
    assert_eq!(app.stopped_bar_text(true).0, "IQ 7028 kHz");
    assert_eq!(app.stopped_bar_text(false).0, "IQ 7028 kHz");
    app.close_iq_file();
    assert_eq!(app.stopped_bar_text(false).0, txt().bar_stopped);
    // the capture and the engine take the same rates as the readers
    assert_eq!(
        cw_audio::SUPPORTED_RATES,
        cw_core::limits::AUDIO_SAMPLE_RATES
    );
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn an_iq_file_without_a_centre_frequency_takes_one_typed() {
    use cw_iq::iqfile::SampleFormat;
    let d = cw_testkit::temp_dir().join(format!("cw-app-iq-center-{}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    std::fs::create_dir_all(&d).unwrap();
    let mut app = app_in("iq-center", Settings::default());
    let iq = d.join("plain.wav");
    write_iq_file(&iq, 192_000, SampleFormat::F32, 19_200, None);
    app.wav_path = iq.to_str().unwrap().into();
    app.start_file();
    app.wait_for_engine();
    let open = app.iq_file.as_mut().expect("open");
    assert_eq!(open.info.center_text, None);
    assert_eq!(open.info.start_text, None);
    assert_eq!(open.center_hz(), None);
    open.center_text = "3573".into();
    assert!(open
        .center_hz()
        .is_some_and(|c| (c - 3_573_000.0).abs() < 1e-6));
    let ctx = egui::Context::default();
    waterfall_frame(&mut app, &ctx, vec![]);
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn an_iq_file_the_view_cannot_take_is_refused_with_its_reason_and_one_the_decoder_cannot_take_opens(
) {
    use cw_iq::iqfile::SampleFormat;
    let d = cw_testkit::temp_dir().join(format!("cw-app-iq-refuse-{}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    std::fs::create_dir_all(&d).unwrap();
    let mut app = app_in("iq-refuse", Settings::default());
    // 500 Hz is below the 1 kHz the view takes
    let slow = d.join("slow.wav");
    write_iq_file(&slow, 500, SampleFormat::S24, 1000, None);
    app.wav_path = slow.to_str().unwrap().into();
    app.start_file();
    app.wait_for_engine();
    assert!(app.iq_file.is_none());
    let e = app.ui_error.clone().expect("refused");
    assert!(e.contains("slow.wav") && e.contains("500"), "{e}");
    // 44.1 kHz in 24 bits: shown, decoding off
    let odd = d.join("odd.wav");
    write_iq_file(&odd, 44_100, SampleFormat::S24, 44_100, Some(14_025_000.0));
    app.wav_path = odd.to_str().unwrap().into();
    app.start_file();
    app.wait_for_engine();
    assert!(app.ui_error.is_none(), "{:?}", app.ui_error);
    let open = app.iq_file.as_ref().expect("opens");
    assert!(!open.info.decodable);
    assert_eq!(open.info.rate_text, "44.1 kHz");
    // a file that is no WAV at all goes the audio way and says so as before
    let junk = d.join("junk.wav");
    std::fs::write(&junk, vec![7u8; 5000]).unwrap();
    app.wav_path = junk.to_str().unwrap().into();
    app.start_file();
    app.wait_for_engine();
    assert!(app.ui_error.is_some());
    std::fs::remove_dir_all(&d).ok();
}

/// A file of IQ frames with one tone: `tone_hz` from the centre, full of noise-free silence otherwise (a tone is enough to find its
/// column).
fn write_tone_file(
    path: &std::path::Path,
    rate: u32,
    seconds: usize,
    tone_hz: f64,
    center: Option<f64>,
) {
    let spec = cw_iq::iqfile::IqHeader {
        sample_rate: rate,
        format: cw_iq::iqfile::SampleFormat::F32,
        center_hz: center,
        start_unix: center.map(|_| 1_795_824_000.0),
    };
    let mut w =
        cw_iq::iqfile::IqWriter::create(path, &spec, std::collections::BTreeMap::new()).unwrap();
    let fs = f64::from(rate);
    let mut state = 12_345u32;
    let mut noise = move || {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (f64::from(state >> 8) / 16_777_216.0 - 0.5) as f32 * 0.002
    };
    for sec in 0..seconds {
        let block: Vec<(f32, f32)> = (0..rate as usize)
            .map(|i| {
                let n = (sec * rate as usize + i) as f64;
                let ph = 2.0 * std::f64::consts::PI * tone_hz * n / fs;
                (
                    0.1 * ph.cos() as f32 + noise(),
                    0.1 * ph.sin() as f32 + noise(),
                )
            })
            .collect();
        w.write(&block).unwrap();
    }
    w.finish().unwrap();
}

/// Opens an IQ file in an app and runs frames until the index is built and the picture is drawn (at most 30 s).
fn open_wide(app: &mut CwApp, path: &std::path::Path) -> egui::Context {
    app.wide_cache = path.parent().unwrap().join("wfcache");
    app.wav_path = path.to_str().unwrap().into();
    app.start_file();
    app.wait_for_engine();
    assert!(app.iq_file.is_some(), "{:?}", app.ui_error);
    let ctx = egui::Context::default();
    crate::glyphs::install(&ctx);
    let t0 = std::time::Instant::now();
    loop {
        waterfall_frame(app, &ctx, vec![]);
        let ready = app.wide.as_ref().is_some_and(|w| {
            w.wf.snapshot().phase == crate::wide_wf::Phase::Done && w.picture_ready()
        });
        if ready {
            // one more frame: the picture of the finished index
            waterfall_frame(app, &ctx, vec![]);
            return ctx;
        }
        assert!(
            t0.elapsed().as_secs() < 30,
            "the index was not built in 30 s"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

#[test]
fn an_iq_file_is_drawn_as_the_wide_view_and_a_tone_is_in_its_column() {
    let d = cw_testkit::temp_dir().join(format!("cw-app-wide-{}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    std::fs::create_dir_all(&d).unwrap();
    // the cache of the indexes of this test is its own folder (not the user's)
    let mut app = app_in("wide-tone", Settings::default());
    let iq = d.join("tone.wav");
    write_tone_file(&iq, 96_000, 10, 6_000.0, Some(14_025_000.0));
    let _ctx = open_wide(&mut app, &iq);
    assert!(app.wide_view_shown());
    let w = app.wide.as_ref().unwrap();
    // the whole file × the whole band, the mean plane
    assert!((w.wf.view.span_t() - 10.0).abs() < 0.01, "{:?}", w.wf.view);
    assert!((w.wf.view.span_f() - 96_000.0).abs() < 1e-6);
    assert_eq!(w.wf.plane, cw_iq::pyramid::Plane::Mean);
    assert_eq!(w.wf.follow, crate::wide_wf::FOLLOW_AVAILABLE);
    // the column with the most power is the tone (vertical view: columns are frequencies from the lowest)
    let grid = w.wf.drawn().expect("a grid").grid.clone();
    let mid = grid.h / 2;
    let row = &grid.codes[mid * grid.w..(mid + 1) * grid.w];
    let best = row.iter().enumerate().max_by_key(|(_, c)| **c).unwrap().0;
    let hz = w.wf.view.f0 + (best as f64 + 0.5) * w.wf.view.span_f() / grid.w as f64;
    assert!(
        (hz - 6_000.0).abs() < 2.0 * 96_000.0 / grid.w as f64 + 20.0,
        "{hz}"
    );
    // the axes are those of the radio frequency: the centre plus the tone
    let e = app.wide_extent(&w.wf.snapshot()).unwrap();
    assert_eq!(e.center_hz, Some(14_025_000.0));
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn a_zoom_of_the_time_while_the_playback_follows_the_marker_keeps_the_following_and_the_marker_where_it_is(
) {
    let d = cw_testkit::temp_dir().join(format!("cw-app-widezoomfollow-{}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    std::fs::create_dir_all(&d).unwrap();
    let mut app = app_in("wide-zoom-follow", Settings::default());
    let iq = d.join("tone.wav");
    write_tone_file(&iq, 96_000, 24, 3_000.0, Some(7_028_000.0));
    open_wide(&mut app, &iq);
    let none = egui::Modifiers::NONE;
    {
        let w = app.wide.as_mut().unwrap();
        w.bar.playing = true;
        w.wf.follow = true;
        w.wf.cursor_s = 6.0;
    }
    let before = app.wide.as_ref().unwrap().wf.view;
    let at = (6.0 - before.t0) / before.span_t();
    assert!(app.wide_key(egui::Key::Plus, none, 1.0));
    let w = app.wide.as_ref().unwrap();
    assert!(w.wf.follow, "the zoom keeps the following");
    assert!(w.wf.view.span_t() < before.span_t());
    let after = (6.0 - w.wf.view.t0) / w.wf.view.span_t();
    assert!(
        (after - at).abs() < 1e-6,
        "the marker stays where it was on the screen: {at} -> {after}"
    );
    // with nothing playing the zoom is about the middle and stops the following (the keys test above)
    app.wide.as_mut().unwrap().bar.playing = false;
    assert!(app.wide_key(egui::Key::Plus, none, 1.0));
    assert!(!app.wide.as_ref().unwrap().wf.follow);
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn the_keys_of_an_iq_file_move_the_view_and_the_tuning_keys_do_nothing_there() {
    let d = cw_testkit::temp_dir().join(format!("cw-app-widekeys-{}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    std::fs::create_dir_all(&d).unwrap();
    let mut app = app_in("wide-keys", Settings::default());
    let iq = d.join("tone.wav");
    write_tone_file(&iq, 96_000, 24, 3_000.0, Some(7_028_000.0));
    let ctx = open_wide(&mut app, &iq);
    let none = egui::Modifiers::NONE;
    let whole = app.wide.as_ref().unwrap().wf.view;
    // + zooms the time about the middle and stops the following (nothing plays)
    assert!(app.wide_key(egui::Key::Plus, none, 1.0));
    let v = app.wide.as_ref().unwrap().wf.view;
    assert!(v.span_t() < whole.span_t() && (v.span_f() - whole.span_f()).abs() < 1e-9);
    assert!(!app.wide.as_ref().unwrap().wf.follow);
    // Shift changes nothing for + (the layouts differ in whether a plus needs it); ] zooms the band, an arrow moves it
    assert!(app.wide_key(egui::Key::Plus, egui::Modifiers::SHIFT, 1.0));
    assert!((app.wide.as_ref().unwrap().wf.view.span_f() - whole.span_f()).abs() < 1e-9);
    assert!(app.wide_key(egui::Key::CloseBracket, none, 1.0));
    assert!(app.wide.as_ref().unwrap().wf.view.span_f() < whole.span_f());
    let before = app.wide.as_ref().unwrap().wf.view;
    assert!(app.wide_key(egui::Key::ArrowRight, none, 1.0));
    assert!(app.wide.as_ref().unwrap().wf.view.f0 > before.f0);
    // End goes to the marker; following it needs a playing file (T43.8), so it stays off; 0 shows the whole file
    assert!(app.wide_key(egui::Key::End, none, 1.0));
    assert_eq!(
        app.wide.as_ref().unwrap().wf.follow,
        crate::wide_wf::FOLLOW_AVAILABLE
    );
    assert!(app.wide_key(egui::Key::Num0, none, 1.0));
    assert_eq!(app.wide.as_ref().unwrap().wf.view, whole);
    // a letter is not the view's
    assert!(!app.wide_key(egui::Key::A, none, 1.0));
    // the arrow does not tune in this view: the shortcuts of the frame leave the tuning as it was
    let f0 = app.freq_hz;
    let mut out = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1000.0, 600.0),
            )),
            events: vec![egui::Event::Key {
                key: egui::Key::ArrowRight,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: none,
            }],
            ..Default::default()
        },
        |ui| app.handle_shortcuts(ui.ctx()),
    );
    out.textures_delta.clear();
    assert_eq!(app.freq_hz, f0, "the arrow moves the view, not the tuning");
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn the_settings_of_the_audio_waterfall_are_inactive_while_an_iq_file_is_shown() {
    let d = cw_testkit::temp_dir().join(format!("cw-app-widesettings-{}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    std::fs::create_dir_all(&d).unwrap();
    let mut app = app_in("wide-settings", Settings::default());
    let ctx = egui::Context::default();
    let mut seen = Vec::new();
    // no IQ file: the rows are active
    let mut run = |app: &mut CwApp| {
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(600.0, 400.0),
                )),
                ..Default::default()
            },
            |ui| {
                let iq = app.wide_view_shown();
                app.wf_row_for_audio(ui, !iq, |_, ui| seen.push(ui.is_enabled()));
            },
        );
        out.textures_delta.clear();
    };
    run(&mut app);
    let iq = d.join("tone.wav");
    write_tone_file(&iq, 96_000, 6, 3_000.0, Some(7_028_000.0));
    open_wide(&mut app, &iq);
    run(&mut app);
    assert_eq!(
        seen,
        vec![true, false],
        "active for audio, inactive (but drawn) for an IQ file"
    );
    std::fs::remove_dir_all(&d).ok();
}

fn mouse(pos: egui::Pos2, pressed: bool) -> Vec<egui::Event> {
    vec![
        egui::Event::PointerMoved(pos),
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        },
    ]
}

#[test]
fn the_cancel_button_of_the_build_takes_the_click_and_esc_stops_the_build() {
    let d = cw_testkit::temp_dir().join(format!("cw-app-widecancel-{}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    std::fs::create_dir_all(&d).unwrap();
    let mut app = app_in("wide-cancel", Settings::default());
    let iq = d.join("tone.wav");
    write_tone_file(&iq, 96_000, 6, 3_000.0, Some(7_028_000.0));
    app.wide_cache = d.join("wfcache");
    app.wav_path = iq.to_str().unwrap().into();
    app.start_file();
    app.wait_for_engine();
    assert!(app.iq_file.is_some(), "{:?}", app.ui_error);
    let path = app.iq_file.as_ref().unwrap().path.clone().unwrap();
    app.wide = Some(crate::wide_wf_ui::WideUi::building_forever(path));
    let ctx = egui::Context::default();
    crate::glyphs::install(&ctx);
    waterfall_frame(&mut app, &ctx, vec![]);
    waterfall_frame(&mut app, &ctx, vec![]);
    let w = app.wide.as_ref().unwrap();
    let button = w
        .cancel_rect
        .expect("the button is drawn while the index is built");
    assert!(
        w.pic_rect.contains(button.center()),
        "it is over the picture"
    );
    let cursor = w.wf.cursor_s;
    assert!(!w.wf.cancel_requested());
    // a click on the button reaches the button, not the picture under it (the cursor stays, the build is asked to stop)
    waterfall_frame(&mut app, &ctx, mouse(button.center(), true));
    waterfall_frame(&mut app, &ctx, mouse(button.center(), false));
    waterfall_frame(&mut app, &ctx, vec![]);
    let w = app.wide.as_ref().unwrap();
    assert!(w.wf.cancel_requested(), "the click stopped the build");
    assert_eq!(w.wf.cursor_s, cursor, "the picture did not take the click");
    // Esc does the same
    app.wide = Some(crate::wide_wf_ui::WideUi::building_forever(
        app.iq_file.as_ref().unwrap().path.clone().unwrap(),
    ));
    assert!(!app.wide.as_ref().unwrap().wf.cancel_requested());
    assert!(app.wide_key(egui::Key::Escape, egui::Modifiers::NONE, 1.0));
    assert!(app.wide.as_ref().unwrap().wf.cancel_requested());
    // with nothing to stop Esc is not the view's
    app.wide = None;
    std::fs::remove_dir_all(&d).ok();
}

/// B2 of the second UX review: the panel of an IQ file keeps its height from frame to frame, and the fields of the stretch stand in it whole. The
/// row of the fields was higher than its place, and the panel grew with every frame until no line of text was left under it.
#[test]
fn the_panel_of_an_iq_file_keeps_its_height_and_its_fields_are_whole() {
    let mut app = app_in("wide-height", Settings::default());
    let iq = crate::iqrun::tests::scene_file("wide-height", 3.0);
    let ctx = open_wide(&mut app, &iq);
    let mut heights = Vec::new();
    for _ in 0..40 {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1366.0, 768.0),
            )),
            ..Default::default()
        };
        let mut fields = Vec::new();
        let mut out = ctx.run_ui(input, |ui| {
            let r = egui::Panel::top("iq")
                .resizable(true)
                .default_size(400.0)
                .size_range(60.0..=614.0)
                .show(ui, |ui| app.waterfall_panel(ui));
            heights.push(r.response.rect.height());
            fields.push(r.response.rect.bottom());
        });
        out.textures_delta.clear();
        let bottom = fields[0];
        let frames = out.shapes.iter().filter_map(|s| match &s.shape {
            // the frames of the fields and buttons of the last row
            egui::Shape::Rect(r) if r.rect.height() < 40.0 && r.rect.bottom() > bottom - 40.0 => {
                Some(r.rect.bottom())
            }
            _ => None,
        });
        let lowest = frames.fold(0.0, f32::max);
        assert!(lowest > 0.0 && lowest < bottom - 1.0, "{lowest} {bottom}");
    }
    let (first, last) = (heights[1], heights[39]);
    assert!((first - last).abs() < 0.5, "{heights:?}");
}

/// T43.4c: "Decode selection" in the row under the bar runs the scan and decoding, the playback gives the text to the window as
/// the many-signals mode shows it, and the cursor of the view follows the playback.
#[test]
fn the_run_row_decodes_a_file_and_plays_it_into_the_window() {
    let mut app = app_in("wide-run", Settings::default());
    let iq = crate::iqrun::tests::scene_file("wide-run", 20.0);
    let ctx = open_wide(&mut app, &iq);
    let model = crate::iqrun::tests::model();
    {
        let w = app.wide.as_mut().unwrap();
        w.bar.from_text = "0".into();
        w.bar
            .start(iq.clone(), model, None, None, 2, &mut app.state)
            .unwrap();
    }
    let t0 = std::time::Instant::now();
    while app.wide.as_ref().unwrap().bar.running() {
        waterfall_frame(&mut app, &ctx, vec![]);
        assert!(t0.elapsed().as_secs() < 300, "the decoding does not end");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    waterfall_frame(&mut app, &ctx, vec![]);
    {
        let w = app.wide.as_mut().unwrap();
        assert_eq!(w.bar.view().unwrap().phase, crate::iqrun::RunPhase::Done);
        w.bar.speed = crate::iqbar::Speed::Whole;
        let start = w.bar.start_s();
        w.bar.play_from(start, &mut app.state);
    }
    waterfall_frame(&mut app, &ctx, vec![]);
    waterfall_frame(&mut app, &ctx, vec![]);
    assert!(
        app.state.channels.iter().any(|c| !c.chars.is_empty()),
        "the playback gave text to the window"
    );
    let w = app.wide.as_ref().unwrap();
    assert!(
        w.tracks.len() >= 2,
        "the decoded tracks are drawn: {}",
        w.tracks.len()
    );
    assert!(
        w.wf.cursor_s > 1.0,
        "the cursor follows the playback: {}",
        w.wf.cursor_s
    );
    std::fs::remove_dir_all(iq.parent().unwrap()).ok();
}

/// T43.4c: a drag with Shift in the picture selects a stretch and a band for the decoding (the picture stays where it is), and a
/// double click clears it.
#[test]
fn a_shift_drag_in_the_picture_selects_the_stretch_and_the_band() {
    let d = cw_testkit::temp_dir().join(format!("cw-app-wideselect-{}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    std::fs::create_dir_all(&d).unwrap();
    let mut app = app_in("wide-select", Settings::default());
    let iq = d.join("tone.wav");
    write_tone_file(&iq, 96_000, 40, 3_000.0, Some(7_028_000.0));
    let ctx = open_wide(&mut app, &iq);
    let view = app.wide.as_ref().unwrap().wf.view;
    let pic = app.wide.as_ref().unwrap().pic_rect;
    let a = pic.lerp_inside(egui::vec2(0.3, 0.3));
    let b = pic.lerp_inside(egui::vec2(0.6, 0.7));
    let shift_frame = |app: &mut CwApp, events: Vec<egui::Event>| {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1000.0, 600.0),
            )),
            events: std::iter::once(egui::Event::ModifiersChanged(egui::Modifiers::SHIFT))
                .chain(events)
                .collect(),
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| app.waterfall_panel(ui));
        out.textures_delta.clear();
    };
    let button = |pos: egui::Pos2, pressed: bool| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::SHIFT,
    };
    shift_frame(&mut app, vec![egui::Event::PointerMoved(a)]);
    shift_frame(&mut app, vec![button(a, true)]);
    shift_frame(
        &mut app,
        vec![egui::Event::PointerMoved(a + egui::vec2(10.0, 10.0))],
    );
    shift_frame(&mut app, vec![egui::Event::PointerMoved(b)]);
    shift_frame(&mut app, vec![button(b, false)]);
    shift_frame(&mut app, vec![]);
    let w = app.wide.as_ref().unwrap();
    assert!(
        !w.bar.from_text.is_empty() && !w.bar.to_text.is_empty(),
        "{:?}",
        w.bar.from_text
    );
    let (lo, hi) = w.bar.band_hz.expect("the band is selected");
    assert!(lo < hi);
    let t0 = crate::iqbar::parse_time(&w.bar.from_text).unwrap().unwrap();
    let t1 = crate::iqbar::parse_time(&w.bar.to_text).unwrap().unwrap();
    assert!(t0 < t1 && t1 <= 40.0, "{t0} {t1}");
    assert_eq!(w.wf.view, view, "the picture did not move");
    // a double click does one thing, the whole file in the view: the selection stays; the cross of the row removes it
    let c = pic.center();
    for _ in 0..2 {
        waterfall_frame(&mut app, &ctx, mouse(c, true));
        waterfall_frame(&mut app, &ctx, mouse(c, false));
    }
    let w = app.wide.as_mut().unwrap();
    assert!(w.bar.band_hz.is_some() && !w.bar.from_text.is_empty());
    w.bar.clear_selection();
    assert!(w.bar.band_hz.is_none() && w.bar.from_text.is_empty());
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn the_map_moves_the_time_only_and_a_double_click_leaves_the_marker() {
    let d = cw_testkit::temp_dir().join(format!("cw-app-widemap-{}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    std::fs::create_dir_all(&d).unwrap();
    let mut app = app_in("wide-map", Settings::default());
    let iq = d.join("tone.wav");
    write_tone_file(&iq, 96_000, 40, 3_000.0, Some(7_028_000.0));
    let ctx = open_wide(&mut app, &iq);
    // the status bar of the program says what the view is: many signals
    app.mode = ModeChoice::Single;
    assert_eq!(app.mode_label(), txt().mode_multi);
    // zoom in time and in the band, then click on the map near its start
    app.wide_act(crate::wide_wf::ViewAct::ZoomTime(0.2), 1.0);
    app.wide_act(crate::wide_wf::ViewAct::ZoomFreq(0.2), 1.0);
    app.wide_act(crate::wide_wf::ViewAct::PanFreq(0.3), 1.0);
    waterfall_frame(&mut app, &ctx, vec![]);
    let before = app.wide.as_ref().unwrap().wf.view;
    let map = app.wide.as_ref().unwrap().map_rect;
    // vertical: the later time is on top; a point at three quarters of the strip from the top is at a quarter of the file
    let at = egui::pos2(map.center().x, map.top() + 0.75 * map.height());
    waterfall_frame(&mut app, &ctx, mouse(at, true));
    waterfall_frame(&mut app, &ctx, mouse(at, false));
    let after = app.wide.as_ref().unwrap().wf.view;
    assert_eq!(
        (after.f0, after.f1),
        (before.f0, before.f1),
        "the band stays"
    );
    assert!((after.span_t() - before.span_t()).abs() < 1e-9);
    let mid = 0.5 * (after.t0 + after.t1);
    assert!(
        (mid - 10.0).abs() < 1.5,
        "the middle of the view is at about 10 s: {mid}"
    );
    // a double click shows the whole file and does not move the marker
    waterfall_frame(&mut app, &ctx, vec![]);
    let pic = app.wide.as_ref().unwrap().pic_rect;
    let cursor = app.wide.as_ref().unwrap().wf.cursor_s;
    let p = egui::pos2(pic.center().x, pic.top() + 0.2 * pic.height());
    for (i, pressed) in [true, false, true, false].into_iter().enumerate() {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1000.0, 600.0),
            )),
            time: Some(100.0 + 0.05 * i as f64),
            events: mouse(p, pressed),
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| app.waterfall_panel(ui));
        out.textures_delta.clear();
    }
    waterfall_frame(&mut app, &ctx, vec![]);
    let w = app.wide.as_ref().unwrap();
    let whole = app.wide_extent(&w.wf.snapshot()).unwrap();
    assert_eq!(w.wf.view, crate::wide_wf::WideView::whole(&whole));
    assert_eq!(
        w.wf.cursor_s, cursor,
        "the first click of the double click did not stay"
    );
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn the_data_of_the_file_start_closed_so_that_they_do_not_cover_the_picture() {
    let d = cw_testkit::temp_dir().join(format!("cw-app-wideinfo-{}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    std::fs::create_dir_all(&d).unwrap();
    let mut app = app_in("wide-info", Settings::default());
    let iq = d.join("tone.wav");
    write_tone_file(&iq, 96_000, 6, 3_000.0, Some(7_028_000.0));
    open_wide(&mut app, &iq);
    assert!(!app.wide.as_ref().unwrap().info_open);
    // a file that does not say its centre frequency opens the data: the field to type it is there
    let mut app2 = app_in("wide-info2", Settings::default());
    let bare = d.join("bare.wav");
    write_tone_file(&bare, 96_000, 6, 3_000.0, None);
    open_wide(&mut app2, &bare);
    assert!(app2.wide.as_ref().unwrap().info_open);
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn a_live_source_started_over_an_open_file_keeps_its_index_and_its_view() {
    let d = cw_testkit::temp_dir().join(format!("cw-app-widelive-{}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    std::fs::create_dir_all(&d).unwrap();
    let mut app = app_in("wide-live", Settings::default());
    let iq = d.join("tone.wav");
    write_tone_file(&iq, 96_000, 40, 3_000.0, Some(7_028_000.0));
    let ctx = open_wide(&mut app, &iq);
    app.wide_act(crate::wide_wf::ViewAct::ZoomTime(0.3), 1.0);
    app.wide_act(crate::wide_wf::ViewAct::ZoomFreq(0.3), 1.0);
    waterfall_frame(&mut app, &ctx, vec![]);
    let view = app.wide.as_ref().unwrap().wf.view;
    // a source starts (the file stays open under it): the audio waterfall is drawn, the index is not dropped
    let mut cfg = app.current_settings().to_engine_config(8000);
    cfg.decoder = DecoderKind::Classic;
    let (worker, events) = cw_engine::Worker::spawn(
        cfg,
        Box::new(cw_engine::FileSource::new(vec![0.0; 8000 * 30], 8000, true)),
    )
    .unwrap();
    app.worker = Some(worker);
    app.events = Some(events);
    assert!(!app.wide_view_shown());
    for _ in 0..3 {
        waterfall_frame(&mut app, &ctx, vec![]);
    }
    assert!(app.wide.is_some(), "the index stays while a source runs");
    // the source stops: the same view, the same index, with no new build
    app.worker = None;
    app.events = None;
    waterfall_frame(&mut app, &ctx, vec![]);
    assert!(app.wide_view_shown());
    let w = app.wide.as_ref().unwrap();
    assert_eq!(w.wf.view, view, "the zoom and the view are kept");
    assert_eq!(w.wf.snapshot().phase, crate::wide_wf::Phase::Done);
    std::fs::remove_dir_all(&d).ok();
}

/// K1 of the review of T43.6: an IQ file is read in the "All" view (the table, the cards), and the view that was chosen before comes back
/// when the file closes; the area (the profile) is not touched.
#[test]
fn an_iq_file_takes_the_all_view_and_the_view_comes_back_when_it_closes() {
    let d = cw_testkit::temp_dir().join(format!("cw-app-iqmode-{}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    std::fs::create_dir_all(&d).unwrap();
    let mut app = app_in("iq-mode", Settings::default());
    app.mode = ModeChoice::Single;
    app.switch_workspace(crate::workspace::Workspace::Contest);
    let profile = app.extra.profile;
    let iq = d.join("tone.wav");
    write_tone_file(&iq, 96_000, 20, 3_000.0, Some(7_028_000.0));
    let ctx = open_wide(&mut app, &iq);
    assert_eq!(
        app.mode,
        ModeChoice::Multi,
        "the file is read in the All view"
    );
    assert!(!app.extra.rtty_enabled);
    assert_eq!(app.extra.profile, profile, "the profile is not changed");
    app.close_iq_file();
    waterfall_frame(&mut app, &ctx, vec![]);
    assert_eq!(app.mode, ModeChoice::Single, "the view of before");
    assert_eq!(app.extra.profile, profile);
    std::fs::remove_dir_all(&d).ok();
}

/// T48.5b: the reason under the greyed-out "Revise as it goes" switch, in the order they are told, and when the session revises.
#[test]
fn the_rolling_switch_says_why_it_is_off_and_the_state_follows_the_session() {
    let mut app = app_in("rolling-reason", Settings::default());
    app.decoder_by_mode = [DecoderChoice::NeuralSmall; 2];
    app.model = Some(PathBuf::from("models/cw-v1-s-v7"));
    app.lm_available = true;
    app.extra.context = true;
    app.extra.context_rolling = true;
    app.extra.profile = ProfileChoice::General;
    assert_eq!(app.rolling_off_reason(), None);
    // the person switched the context off
    app.extra.context = false;
    assert_eq!(
        app.rolling_off_reason(),
        Some(txt().context_rolling_needs_context)
    );
    // the context is on but cannot work: not the neural decoder, or no language model
    app.extra.context = true;
    app.model = None;
    assert_eq!(
        app.rolling_off_reason(),
        Some(txt().context_rolling_inactive)
    );
    app.model = Some(PathBuf::from("models/cw-v1-s-v7"));
    app.lm_available = false;
    assert_eq!(
        app.rolling_off_reason(),
        Some(txt().context_rolling_inactive)
    );
    app.lm_available = true;
    // a contest or DX area
    for p in [ProfileChoice::Contest, ProfileChoice::Dx] {
        app.extra.profile = p;
        assert_eq!(
            app.rolling_off_reason(),
            Some(txt().context_rolling_general_only)
        );
    }
    // RTTY says so before anything else: no other area, no switch and no other decoder would help (T67.19)
    app.extra.rtty_enabled = true;
    for p in [ProfileChoice::General, ProfileChoice::Contest] {
        for context in [true, false] {
            app.extra.profile = p;
            app.extra.context = context;
            assert_eq!(app.rolling_off_reason(), Some(txt().second_opinion_cw));
            assert!(!app.rolling_wanted_now());
        }
    }
    app.extra.rtty_enabled = false;
    app.extra.context = true;
    app.extra.profile = ProfileChoice::General;
    assert_eq!(app.rolling_off_reason(), None);
    // no session: nothing to dim, whatever the switch says
    assert!(!app.rolling_in_force());
    app.sync_rolling_state();
    assert!(!app.state.rolling_active());
}

/// T67.7: the reason under the greyed-out "Second opinion" switch, in the order they are told: it works in every area and for an IQ file too.
#[test]
fn the_second_opinion_switch_says_why_it_is_off_and_works_in_every_area() {
    let mut app = app_in("second-reason", Settings::default());
    app.decoder_by_mode = [DecoderChoice::NeuralSmall; 2];
    app.model = Some(PathBuf::from("models/cw-v1-s-v7"));
    app.lm_available = true;
    app.extra.context = true;
    assert_eq!(app.second_off_reason(), None);
    // every area, with and without "revise as it goes"
    for p in [
        ProfileChoice::Contest,
        ProfileChoice::Dx,
        ProfileChoice::General,
    ] {
        app.extra.profile = p;
        for rolling in [true, false] {
            app.extra.context_rolling = rolling;
            assert_eq!(app.second_off_reason(), None);
        }
    }
    // the person switched the context off, or it has no language model
    app.extra.context = false;
    assert_eq!(
        app.second_off_reason(),
        Some(txt().context_rolling_needs_context)
    );
    app.extra.context = true;
    app.lm_available = false;
    assert_eq!(
        app.second_off_reason(),
        Some(txt().context_rolling_inactive)
    );
    app.lm_available = true;
    // the classic decoder and RTTY: that is told also while the context is off (switching it on would not help)
    for context in [true, false] {
        app.extra.context = context;
        app.model = None;
        assert_eq!(app.second_off_reason(), Some(txt().second_opinion_cw));
        app.model = Some(PathBuf::from("models/cw-v1-s-v7"));
        app.extra.rtty_enabled = true;
        assert_eq!(app.second_off_reason(), Some(txt().second_opinion_cw));
        app.extra.rtty_enabled = false;
    }
    app.extra.context = true;
    assert_eq!(app.second_off_reason(), None);
}

/// T48.5b: an IQ file being decoded greys the switch out with its own reason (as the page does), whatever else holds.
#[test]
fn an_iq_file_greys_the_rolling_switch_out_with_its_own_reason() {
    let d = cw_testkit::temp_dir().join(format!("cw-app-rolling-iq-{}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    std::fs::create_dir_all(&d).unwrap();
    let mut app = app_in("rolling-iq", Settings::default());
    app.decoder_by_mode = [DecoderChoice::NeuralSmall; 2];
    app.model = Some(PathBuf::from("models/cw-v1-s-v7"));
    app.lm_available = true;
    app.extra.context = true;
    app.extra.context_rolling = true;
    assert_eq!(app.rolling_off_reason(), None);
    let iq = d.join("tone.wav");
    write_tone_file(&iq, 96_000, 6, 3_000.0, Some(7_028_000.0));
    app.wav_path = iq.to_str().unwrap().into();
    app.start_file();
    app.wait_for_engine();
    let path = app.iq_file.as_ref().unwrap().path.clone().unwrap();
    app.wide = Some(crate::wide_wf_ui::WideUi::building_forever(path));
    assert!(app.wide_view_shown());
    assert_eq!(app.rolling_off_reason(), Some(txt().context_rolling_iq));
    // the IQ reason comes first, also in a contest area
    app.extra.profile = ProfileChoice::Contest;
    assert_eq!(app.rolling_off_reason(), Some(txt().context_rolling_iq));
    app.wide = None;
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn the_reception_state_follows_what_the_window_has() {
    use crate::rxstate::{rx_state, RxState};
    let mut app = app_in("rx-state", Settings::default());
    assert_eq!(rx_state(&app.rx_inputs()), RxState::Stopped);
    let i = app.rx_inputs();
    assert!(!i.running && !i.file && !i.overload && !i.started);
    // a file plays (an engine without a capture, SDR or band): its overload is not a state
    let wav = cw_testkit::temp_dir().join(format!("cw-app-rx-state-{}.wav", std::process::id()));
    cw_sim::wav::write_wav_i16(&wav, &vec![0.0; 16000], 8000).unwrap();
    app.wav_path = wav.to_string_lossy().into_owned();
    app.start_file();
    app.wait_for_engine();
    assert!(app.worker.is_some(), "{:?}", app.ui_error);
    app.state.stream_time_s = 1.0;
    app.state.overload_until_s = 5.0;
    let i = app.rx_inputs();
    assert!(i.running && i.file && i.overload && i.started);
    assert_eq!(rx_state(&i), RxState::File);
    // the window stops: the state is stopped again, whatever the overload light says
    app.stop();
    assert_eq!(rx_state(&app.rx_inputs()), RxState::Stopped);
}

#[test]
fn an_iq_file_that_plays_in_the_wide_view_is_a_file_for_the_reception_state() {
    use crate::rxstate::{rx_state, RxState};
    let d = cw_testkit::temp_dir().join(format!("cw-app-rx-iq-{}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    std::fs::create_dir_all(&d).unwrap();
    let mut app = app_in("rx-iq", Settings::default());
    let iq = d.join("tone.wav");
    write_tone_file(&iq, 96_000, 4, 3_000.0, Some(7_028_000.0));
    open_wide(&mut app, &iq);
    // open, nothing decoded or played: stopped
    assert_eq!(rx_state(&app.rx_inputs()), RxState::Stopped);
    // the playback runs without an engine worker (as `app.iqRun` of the page): a file
    app.wide.as_mut().unwrap().bar.playing = true;
    assert!(app.worker.is_none());
    assert_eq!(rx_state(&app.rx_inputs()), RxState::File);
    app.wide.as_mut().unwrap().bar.playing = false;
    assert_eq!(rx_state(&app.rx_inputs()), RxState::Stopped);
    std::fs::remove_dir_all(&d).ok();
}

/// The texts drawn by one frame of the main window of `height` points (a window 1200 wide), the Learn area, English.
fn learn_frame_texts(app: &mut CwApp, height: f32) -> String {
    // just under the width of the side column of the new look (M66), so that the panels and their buttons are tested as they were
    learn_frame(app, crate::learn_ui::SIDE_MIN_W - 20.0, height).0
}

/// M66: a wide window that is not low puts the controls of the Learn area in a column of cards on the right, always open: no panel buttons, the hints
/// and the sound shown; a low or narrower window keeps the buttons.
#[test]
fn a_wide_learn_window_has_the_side_column_of_cards() {
    let mut s = Settings::default();
    s.normalize_workspaces();
    let mut app = app_in("learn-side", s);
    app.switch_workspace(crate::workspace::Workspace::Learn);
    let t = crate::strings::s();
    let has = |texts: &str, line: &str| texts.lines().any(|l| l == line);
    let (wide, rows) = learn_frame(&mut app, 1366.0, 900.0);
    assert!(
        has(&wide, t.learn_keybar) && has(&wide, t.learn_farns),
        "the cards are open: {wide}"
    );
    assert!(
        !has(&wide, &format!("\u{25b8} {}", t.learn_aids)),
        "no panel button: {wide}"
    );
    assert!(
        rows.right() <= 1366.0 - crate::learn_ui::SIDE_W,
        "the rows are left of the column: {rows:?}"
    );
    // the browser of a 1366 x 768 laptop: about 650 high, still the column (UX review of M66)
    let (laptop, _) = learn_frame(&mut app, 1366.0, 650.0);
    assert!(
        !has(&laptop, &format!("\u{25b8} {}", t.learn_aids)),
        "a 650 high window has the column: {laptop}"
    );
    let (low, _) = learn_frame(&mut app, 1366.0, 600.0);
    assert!(
        has(&low, &format!("\u{25b8} {}", t.learn_aids)),
        "a low window keeps the buttons: {low}"
    );
}

/// The texts and the rectangle of the field of the rows of one frame of the Learn area in a window `width` by `height` points.
fn learn_frame(app: &mut CwApp, width: f32, height: f32) -> (String, egui::Rect) {
    fn collect(shape: &egui::Shape, out: &mut String) {
        match shape {
            egui::Shape::Text(t) => {
                out.push_str(t.galley.text());
                out.push('\n');
            }
            egui::Shape::Vec(v) => v.iter().for_each(|s| collect(s, out)),
            _ => {}
        }
    }
    let ctx = egui::Context::default();
    crate::glyphs::install(&ctx);
    let kind = app.effective_decoder();
    let mut out = String::new();
    for _ in 0..3 {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(width, height),
            )),
            ..Default::default()
        };
        let mut full = ctx.run_ui(input, |ui| app.main_layout(ui, kind.clone()));
        full.textures_delta.clear();
        out.clear();
        full.shapes.iter().for_each(|c| collect(&c.shape, &mut out));
    }
    let rows = ctx
        .data(|d| d.get_temp::<egui::Rect>(egui::Id::unique("learn-rows")))
        .unwrap_or(egui::Rect::NOTHING);
    (out, rows)
}

/// T59.4: the button "Mark" stands with the actions of the text in the Ragchew area (a click is Ctrl+B, a long press the window of
/// Ctrl+Shift+B), and "Copy all" is there with or without text (it is off without; T59.5).
#[test]
fn the_mark_button_stands_with_the_actions_of_the_text() {
    let mut app = app_in("mark-button", Settings::default());
    let t = crate::strings::s();
    let texts = learn_frame_texts(&mut app, 700.0);
    for label in [t.mark_btn, t.copy_all, t.clear] {
        assert!(
            texts.lines().any(|l| l == label),
            "{label} is in the frame: {texts}"
        );
    }
}

/// T56.7: the panels "Hints" and "Sound" are folded by default in a window of any height, each has its button, the button opens it, the choice is
/// kept in the settings, and the replay row stays whether the panels are open or not.
#[test]
fn the_learn_panels_are_folded_by_default_and_the_choice_is_kept() {
    let mut s = Settings::default();
    s.normalize_workspaces();
    let mut app = app_in("learn-panels-fold", s);
    app.switch_workspace(crate::workspace::Workspace::Learn);
    let t = crate::strings::s();
    // a whole line of text: the checkbox "Listen" is a line of its own, the panel button says "\u{25b8} Sound"
    let has = |texts: &str, line: &str| texts.lines().any(|l| l == line);
    let button = |mark: &str, name: &str| format!("{mark} {name}");
    for h in [600.0, 900.0] {
        let f = learn_frame_texts(&mut app, h);
        assert!(
            has(&f, &button("\u{25b8}", t.learn_aids))
                && has(&f, &button("\u{25b8}", t.learn_panel_sound)),
            "both buttons are there at {h}: {f}"
        );
        assert!(!has(&f, t.learn_keybar), "the aids are folded at {h}");
        assert!(!has(&f, t.learn_farns), "the sound panel is folded at {h}");
        // the switch that makes the replays audible is in the replay row, not in the panel (T56.7 review)
        assert!(
            f.lines().any(|l| l == t.learn_monitor),
            "Listen stays with the replays at {h}: {f}"
        );
        assert!(f.contains(t.learn_unit_words), "the first row stays");
        assert!(f.contains(t.learn_replay_word), "the replay row stays");
    }
    // the learner opened the panels (what the buttons do): shown, the keys of the area do not depend on it, and the settings are written
    let mut c = app.learn_controls();
    assert!(!c.aids_open && !c.sound_open);
    c.aids_open = true;
    c.sound_open = true;
    app.set_learn_controls(c);
    assert!(app.extra.learn_aids_open && app.extra.learn_sound_open);
    let open = learn_frame_texts(&mut app, 900.0);
    assert!(has(&open, t.learn_keybar) && has(&open, t.learn_monitor) && has(&open, t.learn_farns));
    assert_eq!(
        open.lines().filter(|l| *l == t.learn_monitor).count(),
        1,
        "Listen is once, not in the panel as well"
    );
    assert!(
        has(&open, &button("\u{25be}", t.learn_aids))
            && has(&open, &button("\u{25be}", t.learn_panel_sound)),
        "the buttons stay to fold them again: {open}"
    );
    assert!(open.contains(t.learn_replay_word));
}

/// T56.7 review: with both panels open in a low window the field of the rows keeps its least height (120 points, 80 below 640 points: T57.1 D2), and the panels scroll or are cut
/// instead; the panel buttons name what they hold in their tooltips (`aids_content`, `sound_content`), and a click that opens a panel in a low window
/// folds the other one.
#[test]
fn both_panels_open_in_a_low_window_leave_the_rows_their_height() {
    let mut s = Settings::default();
    s.normalize_workspaces();
    s.learn_aids_open = true;
    s.learn_sound_open = true;
    let mut app = app_in("learn-panels-low", s);
    app.switch_workspace(crate::workspace::Workspace::Learn);
    // some text, so that the field of the rows is drawn
    let mut tm = 1.0;
    for c in "CQ CQ DE SP9XYZ SP9XYZ K".chars() {
        let tok = if c == ' ' {
            cw_core::token::SPACE
        } else {
            cw_core::token::encode(&c.to_string()).unwrap()[0]
        };
        app.state
            .learn
            .on_char(1, &cw_core::decoder::DecodedChar::new(tok, tm, 0.9));
        tm += 0.2;
    }
    for (w, h) in [
        (800.0, 540.0),
        (800.0, 560.0),
        (800.0, 580.0),
        (800.0, 600.0),
        (1200.0, 600.0),
        (1200.0, 760.0),
    ] {
        let (_, rows) = learn_frame(&mut app, w, h);
        assert!(
            rows.height() >= crate::learn_ui::min_rows_for(h) - 0.5,
            "rows {rows:?} at {w}x{h}"
        );
        // and the field is inside the window (above the status bar), not pushed out of it by the panels
        assert!(rows.max.y <= h - 10.0, "rows {rows:?} at {w}x{h}");
    }
    // both stored open, a low window: the aids stay, the sound panel is folded and the choice is kept so
    assert!(app.extra.learn_aids_open && !app.extra.learn_sound_open);
    let t = crate::strings::s();
    let all = crate::learn_ui::aids_content().join(", ");
    assert!(all.contains(t.learn_quiz) && all.contains(t.learn_trace));
    assert!(crate::learn_ui::sound_content().contains(&t.learn_farns));
}

/// T61.3: `End` in the Learn area scrolls the field of the rows to the newest row (it scrolled the transcript, which is hidden there), and the
/// field follows the newest row again.
#[test]
fn end_in_the_learn_area_goes_to_the_newest_row() {
    use egui::{Key, Modifiers};
    let mut s = Settings::default();
    s.normalize_workspaces();
    let mut app = app_in("learn-end", s);
    app.switch_workspace(crate::workspace::Workspace::Learn);
    // one long over: the field of the rows has more lines than it shows
    let mut tm = 1.0;
    for _ in 0..500 {
        for c in ['C', 'Q', ' '] {
            let tok = if c == ' ' {
                cw_core::token::SPACE
            } else {
                cw_core::token::encode(&c.to_string()).unwrap()[0]
            };
            app.state
                .learn
                .on_char(1, &cw_core::decoder::DecodedChar::new(tok, tm, 0.9));
            tm += 0.2;
        }
    }
    app.state.learn.show_all();
    let ctx = egui::Context::default();
    crate::glyphs::install(&ctx);
    let kind = app.effective_decoder();
    let size = egui::vec2(1200.0, 600.0);
    let frame = |app: &mut CwApp, events: Vec<egui::Event>| -> f32 {
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                events,
                ..Default::default()
            },
            |ui| {
                app.handle_shortcuts(ui.ctx());
                app.main_layout(ui, kind.clone());
            },
        );
        out.textures_delta.clear();
        ctx.data(|d| d.get_temp::<f32>(egui::Id::unique("learn-rows-from-end")))
            .unwrap_or(f32::NAN)
    };
    for _ in 0..4 {
        frame(&mut app, vec![]);
    }
    let rows = ctx
        .data(|d| d.get_temp::<egui::Rect>(egui::Id::unique("learn-rows")))
        .unwrap();
    // the learner scrolls up with the wheel over the rows
    let over = rows.center();
    let up = vec![
        egui::Event::PointerMoved(over),
        egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, 100.0),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
            modifiers: Modifiers::NONE,
        },
    ];
    frame(&mut app, up);
    // the scrolling of the wheel runs out
    for _ in 0..80 {
        frame(&mut app, vec![]);
    }
    let away = frame(&mut app, vec![]);
    assert!(away > 50.0, "the rows were scrolled up: {away}");
    // End: the field is at its end
    frame(&mut app, vec![key_event(Key::End, Modifiers::NONE)]);
    for _ in 0..3 {
        frame(&mut app, vec![]);
    }
    let end = frame(&mut app, vec![]);
    assert!(end.abs() < 2.0, "End scrolled the rows to the end: {end}");
}

/// M66 (T66.8c): the question of the quiz lies over the lower edge of the field of the rows: the field keeps its rectangle, and the newest
/// row stays above the question (the field is at its end), in a window 900 by 600 as in a large one.
#[test]
fn the_quiz_lies_over_the_rows_and_the_newest_row_stays_in_view() {
    for (w, h) in [(1200.0_f32, 800.0_f32), (900.0, 600.0), (800.0, 600.0)] {
        let mut s = Settings::default();
        s.normalize_workspaces();
        let mut app = app_in("quiz-overlay", s);
        app.switch_workspace(crate::workspace::Workspace::Learn);
        let mut tm = 1.0;
        for _ in 0..1500 {
            for c in ['C', 'Q', ' '] {
                let tok = if c == ' ' {
                    cw_core::token::SPACE
                } else {
                    cw_core::token::encode(&c.to_string()).unwrap()[0]
                };
                app.state
                    .learn
                    .on_char(1, &cw_core::decoder::DecodedChar::new(tok, tm, 0.9));
                tm += 0.2;
            }
        }
        app.state.learn.show_all();
        let ctx = egui::Context::default();
        crate::glyphs::install(&ctx);
        let kind = app.effective_decoder();
        let frame = |app: &mut CwApp| {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(w, h),
                    )),
                    ..Default::default()
                },
                |ui| app.main_layout(ui, kind.clone()),
            );
            out.textures_delta.clear();
        };
        let read = || {
            (
                ctx.data(|d| d.get_temp::<egui::Rect>(egui::Id::unique("learn-rows")))
                    .unwrap_or(egui::Rect::NOTHING),
                ctx.data(|d| d.get_temp::<f32>(egui::Id::unique("learn-rows-from-end")))
                    .unwrap_or(f32::NAN),
            )
        };
        for _ in 0..5 {
            frame(&mut app);
        }
        let (before, fe0) = read();
        assert!(
            fe0.abs() < 2.0,
            "{w}x{h}: the text fills the field and is at its end: {fe0}"
        );
        app.extra.learn_quiz = true;
        app.state.quiz.open_for_test(cw_lang::quiz::Question {
            options: vec!["DL1ABC".into(), "DL1ABD".into(), "DL7ABC".into()],
            correct: 0,
        });
        for _ in 0..30 {
            frame(&mut app);
        }
        let (after, from_end) = read();
        assert!(
            after.height() > 0.0 && (after.height() - before.height()).abs() < 1.0,
            "{w}x{h}: the field of the rows keeps its height: {before:?} -> {after:?}"
        );
        assert!(
            from_end.abs() < 2.0,
            "{w}x{h}: the newest row is in view, {from_end} points from the end"
        );
    }
}

// ---- T61.1, T61.2, T62.1, T59.2: modal windows and the window of Ctrl+Shift+B ----

fn key_event(key: egui::Key, modifiers: egui::Modifiers) -> egui::Event {
    egui::Event::Key {
        key,
        physical_key: Some(key),
        pressed: true,
        repeat: false,
        modifiers,
    }
}

/// One frame with the shortcuts and the three modal windows drawn, a button "behind" them first (as the bar is).
fn modal_frame(
    ctx: &egui::Context,
    app: &mut CwApp,
    events: Vec<egui::Event>,
) -> (Option<egui::Id>, egui::Id) {
    let behind = std::cell::Cell::new(None::<egui::Id>);
    let mut out = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1000.0, 700.0),
            )),
            events,
            ..Default::default()
        },
        |ui| {
            behind.set(Some(ui.button("behind").id));
            app.handle_shortcuts(ui.ctx());
            app.settings_window(ui.ctx());
            app.tutorial_window(ui.ctx());
            app.mark_window_ui(ui.ctx());
        },
    );
    out.textures_delta.clear();
    (ctx.memory(|m| m.focused()), behind.get().expect("behind"))
}

#[test]
fn a_modal_window_blocks_the_shortcuts_of_the_page_behind_it() {
    use egui::{Key, Modifiers};
    let ctrl = Modifiers::COMMAND;
    let ctrl_shift = Modifiers::COMMAND | Modifiers::SHIFT;
    // the groups of shortcuts: tuning, area, mode and RTTY, clear and marks, start and stop, the keys of the areas, the view
    let groups: Vec<(&str, Vec<egui::Event>)> = vec![
        (
            "tuning",
            vec![
                key_event(Key::ArrowRight, Modifiers::NONE),
                key_event(Key::ArrowLeft, Modifiers::NONE),
                key_event(Key::ArrowRight, Modifiers::SHIFT),
                key_event(Key::PageUp, Modifiers::NONE),
            ],
        ),
        (
            "area",
            vec![
                key_event(Key::Num2, Modifiers::ALT),
                key_event(Key::Num3, ctrl),
                key_event(Key::Num4, ctrl),
            ],
        ),
        (
            "mode",
            vec![key_event(Key::M, ctrl), key_event(Key::Y, ctrl)],
        ),
        (
            "clear and marks",
            vec![
                key_event(Key::Backspace, ctrl),
                key_event(Key::B, ctrl),
                key_event(Key::B, ctrl_shift),
                key_event(Key::C, ctrl_shift),
            ],
        ),
        ("start and stop", vec![key_event(Key::Enter, ctrl_shift)]),
        (
            "keys of the areas",
            [Key::N, Key::F, Key::K, Key::H, Key::B, Key::X, Key::Z]
                .into_iter()
                .chain([Key::P, Key::L, Key::W, Key::O, Key::R, Key::S, Key::Num1])
                .map(|k| key_event(k, Modifiers::NONE))
                .collect(),
        ),
        (
            "view",
            vec![
                key_event(Key::End, Modifiers::NONE),
                key_event(Key::Plus, Modifiers::NONE),
                key_event(Key::Minus, Modifiers::NONE),
                key_event(Key::Period, ctrl),
                key_event(Key::OpenBracket, Modifiers::NONE),
            ],
        ),
    ];
    for modal in ["settings", "tutorial", "mark window"] {
        for (name, events) in &groups {
            let ctx = egui::Context::default();
            crate::glyphs::install(&ctx);
            let mut app = app_in(&format!("modal-keys-{modal}-{name}"), Settings::default());
            match modal {
                "settings" => app.settings_open = true,
                "tutorial" => app.start_tutorial(),
                _ => app.open_mark_window(&ctx),
            }
            assert!(app.modal_open(), "{modal}");
            for _ in 0..3 {
                modal_frame(&ctx, &mut app, vec![]);
            }
            let before = (
                app.freq_hz,
                app.mode,
                app.extra.workspace_kind(),
                app.extra.rtty_enabled,
                app.state.marks.len(),
                app.mark_window.is_some(),
                app.settings_open,
                app.tutorial.is_some(),
            );
            // one key per frame, as typed
            for e in events {
                modal_frame(&ctx, &mut app, vec![e.clone()]);
            }
            let after = (
                app.freq_hz,
                app.mode,
                app.extra.workspace_kind(),
                app.extra.rtty_enabled,
                app.state.marks.len(),
                app.mark_window.is_some(),
                app.settings_open,
                app.tutorial.is_some(),
            );
            assert_eq!(before, after, "{modal}: the {name} shortcuts did something");
            assert!(app.worker.is_none(), "{modal}: {name} started the receiver");
            assert!(app.mark_notice.is_none(), "{modal}: {name} marked");
        }
    }
}

#[test]
fn the_settings_keep_their_own_shortcuts_and_the_page_gets_its_keys_back() {
    use egui::{Key, Modifiers};
    let ctx = egui::Context::default();
    crate::glyphs::install(&ctx);
    let mut app = app_in("modal-own-keys", Settings::default());
    app.settings_open = true;
    modal_frame(&ctx, &mut app, vec![]);
    modal_frame(&ctx, &mut app, vec![key_event(Key::F1, Modifiers::COMMAND)]);
    assert!(app.settings_open);
    assert_eq!(
        app.settings_tab,
        SettingsTab::About,
        "Ctrl+F1 goes to About"
    );
    modal_frame(
        &ctx,
        &mut app,
        vec![key_event(Key::Comma, Modifiers::COMMAND)],
    );
    assert!(!app.settings_open, "Ctrl+, closes the Settings");
    // no window: the arrow tunes again
    let f0 = app.freq_hz;
    modal_frame(
        &ctx,
        &mut app,
        vec![key_event(Key::ArrowRight, Modifiers::NONE)],
    );
    assert!(app.freq_hz > f0);
    // the keys of the Settings do not open them under the other windows
    app.start_tutorial();
    modal_frame(&ctx, &mut app, vec![]);
    modal_frame(
        &ctx,
        &mut app,
        vec![key_event(Key::Comma, Modifiers::COMMAND)],
    );
    assert!(!app.settings_open, "Ctrl+, under the tutorial does nothing");
}

#[test]
fn the_mark_window_saves_with_enter_and_with_tab_to_save_at_the_time_it_was_opened() {
    use egui::{Key, Modifiers};
    for via_tab in [false, true] {
        let ctx = egui::Context::default();
        crate::glyphs::install(&ctx);
        let mut app = app_in("mark-enter", Settings::default());
        app.state.stream_time_s = 10.0;
        app.open_mark_window(&ctx);
        modal_frame(&ctx, &mut app, vec![]);
        modal_frame(&ctx, &mut app, vec![]);
        // the text is typed over a long time; the receiver goes on
        app.state.stream_time_s = 40.0;
        app.mark_window.as_mut().expect("open").text = "CQ DE SP9ABC".into();
        for _ in 0..4 {
            modal_frame(&ctx, &mut app, vec![]);
        }
        // the field keeps the focus only the first frame: it is not taken back in every frame
        assert!(app.mark_window.as_ref().is_some_and(|w| !w.fresh));
        if via_tab {
            // Tab leaves the field for the next control of the window (Save), Enter presses it
            let (focus, _) =
                modal_frame(&ctx, &mut app, vec![key_event(Key::Tab, Modifiers::NONE)]);
            assert!(focus.is_some(), "Tab reached a control of the window");
            modal_frame(&ctx, &mut app, vec![]);
            modal_frame(&ctx, &mut app, vec![key_event(Key::Enter, Modifiers::NONE)]);
        } else {
            modal_frame(&ctx, &mut app, vec![key_event(Key::Enter, Modifiers::NONE)]);
        }
        assert!(app.mark_window.is_none(), "saved (via_tab {via_tab})");
        assert_eq!(app.state.marks, vec![10.0], "the time of the opening");
        assert_eq!(app.mark_notice_text(), Some(txt().marked_no_log));
    }
}

#[test]
fn tab_and_the_arrows_in_the_mark_window_never_leave_it_and_esc_gives_the_focus_back() {
    use egui::{Key, Modifiers};
    let ctx = egui::Context::default();
    crate::glyphs::install(&ctx);
    let mut app = app_in("mark-tab", Settings::default());
    let (_, behind) = modal_frame(&ctx, &mut app, vec![]);
    ctx.memory_mut(|m| m.request_focus(behind));
    modal_frame(&ctx, &mut app, vec![]);
    modal_frame(&ctx, &mut app, vec![]);
    app.open_mark_window(&ctx);
    assert_eq!(
        app.mark_window.as_ref().and_then(|w| w.return_focus),
        Some(behind),
        "the opener is remembered"
    );
    let (mode, freq, ws) = (app.mode, app.freq_hz, app.extra.workspace_kind());
    for _ in 0..3 {
        modal_frame(&ctx, &mut app, vec![]);
    }
    let mut stops = std::collections::HashSet::new();
    for i in 0..30 {
        let e = match i % 5 {
            0..=2 => key_event(Key::Tab, Modifiers::NONE),
            3 => key_event(Key::ArrowRight, Modifiers::NONE),
            _ => key_event(Key::Tab, Modifiers::SHIFT),
        };
        let (focus, behind) = modal_frame(&ctx, &mut app, vec![e]);
        assert_ne!(focus, Some(behind), "the focus reached the page behind");
        if let Some(f) = focus {
            stops.insert(f);
        }
        assert!(app.mark_window.is_some(), "the window stays open");
    }
    assert!(
        stops.len() >= 2,
        "Tab goes round the controls of the window"
    );
    assert_eq!(
        (app.mode, app.freq_hz, app.extra.workspace_kind()),
        (mode, freq, ws)
    );
    modal_frame(
        &ctx,
        &mut app,
        vec![key_event(Key::Escape, Modifiers::NONE)],
    );
    assert!(app.mark_window.is_none(), "Esc closes it");
    assert!(app.state.marks.is_empty(), "without a mark");

    let mut focus = None;
    for _ in 0..4 {
        focus = modal_frame(&ctx, &mut app, vec![]).0;
    }
    assert_eq!(focus, Some(behind), "the focus is back on the opener");
}

#[test]
fn a_mark_window_left_open_to_the_end_of_the_run_is_saved_with_its_text() {
    use cw_engine::eventlog::{read_log, LogRecord};
    let d = cw_testkit::temp_dir().join(format!("cw-app-markwin-{}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    let mut app = app_in("mark-end", Settings::default());
    app.session = Some(
        crate::session::SessionLog::open(&d, 1_700_000_000.0, 8000, "single", "classic").unwrap(),
    );
    let path = app.session.as_ref().unwrap().path().to_path_buf();
    let mut w = crate::session_ui::MarkWindow::new(12.5, None);
    w.text = " CQ TEST ".into();
    app.mark_window = Some(w);
    app.state.stream_time_s = 60.0;
    app.stop();
    assert!(app.mark_window.is_none());
    assert_eq!(app.state.marks, vec![12.5]);
    let recs = read_log(std::io::BufReader::new(std::fs::File::open(path).unwrap())).unwrap();
    assert!(recs.iter().any(|r| matches!(
        r,
        LogRecord::Mark { t, kind, text } if (*t - 12.5).abs() < 1e-9 && kind == "bad" && text == "CQ TEST"
    )));
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn the_mark_window_of_the_compact_bar_is_drawn_so_esc_closes_it_and_the_keys_work_again() {
    // T61.1 review: the bar did not draw the window of Ctrl+Shift+B, which then stayed open unseen and blocked every shortcut
    use egui::{Key, Modifiers};
    let ctx = egui::Context::default();
    crate::glyphs::install(&ctx);
    let mut app = app_in("mark-compact", Settings::default());
    receive_silence(&mut app);
    app.window_mode = crate::compact::WindowMode::Compact;
    let frame = |app: &mut CwApp, events: Vec<egui::Event>| {
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1000.0, 110.0),
                )),
                events,
                ..Default::default()
            },
            |ui| {
                app.handle_shortcuts(ui.ctx());
                app.compact_ui(ui);
            },
        );
        out.textures_delta.clear();
    };
    frame(&mut app, vec![]);
    frame(
        &mut app,
        vec![key_event(Key::B, Modifiers::COMMAND | Modifiers::SHIFT)],
    );
    assert!(app.mark_window.is_some(), "Ctrl+Shift+B opens the window");
    frame(&mut app, vec![]);
    frame(&mut app, vec![key_event(Key::Escape, Modifiers::NONE)]);
    assert!(app.mark_window.is_none(), "Esc closes it in the bar too");
    assert!(!app.modal_open());
    frame(&mut app, vec![]);
    frame(&mut app, vec![key_event(Key::B, Modifiers::COMMAND)]);
    assert_eq!(app.state.marks.len(), 1, "Ctrl+B works again");
}

/// Starts an engine thread on 30 s of silence, so that the app is "receiving" (the marks of the operator need a run, T62.3).
fn receive_silence(app: &mut CwApp) {
    let mut cfg = app.current_settings().to_engine_config(8000);
    cfg.decoder = DecoderKind::Classic;
    let (worker, events) = cw_engine::Worker::spawn(
        cfg,
        Box::new(cw_engine::FileSource::new(vec![0.0; 8000 * 30], 8000, true)),
    )
    .unwrap();
    app.worker = Some(worker);
    app.events = Some(events);
}

/// T62.3: `Ctrl+B` and `Ctrl+Shift+B` do nothing while nothing is received (the page does the same: its button is off then), and mark when it is.
#[test]
fn the_marks_need_a_run() {
    use egui::{Key, Modifiers};
    let ctx = egui::Context::default();
    crate::glyphs::install(&ctx);
    let mut app = app_in("mark-needs-run", Settings::default());
    assert!(!app.receiving());
    modal_frame(&ctx, &mut app, vec![]);
    modal_frame(&ctx, &mut app, vec![key_event(Key::B, Modifiers::COMMAND)]);
    modal_frame(
        &ctx,
        &mut app,
        vec![key_event(Key::B, Modifiers::COMMAND | Modifiers::SHIFT)],
    );
    assert!(app.state.marks.is_empty() && app.mark_window.is_none());
    receive_silence(&mut app);
    assert!(app.receiving());
    modal_frame(&ctx, &mut app, vec![key_event(Key::B, Modifiers::COMMAND)]);
    assert_eq!(app.state.marks.len(), 1);
    modal_frame(
        &ctx,
        &mut app,
        vec![key_event(Key::B, Modifiers::COMMAND | Modifiers::SHIFT)],
    );
    assert!(app.mark_window.is_some());
}

/// T62.4: the bar has no Settings, so `Ctrl+,` and `Ctrl+F1` bring the full window back and open them (on About for `Ctrl+F1`).
#[test]
fn the_settings_keys_of_the_compact_bar_switch_to_the_full_window_and_open_the_settings() {
    use egui::{Key, Modifiers};
    for (key, tab) in [(Key::Comma, None), (Key::F1, Some(SettingsTab::About))] {
        let ctx = egui::Context::default();
        crate::glyphs::install(&ctx);
        let mut app = app_in("settings-compact", Settings::default());
        app.window_mode = crate::compact::WindowMode::Compact;
        let frame = |app: &mut CwApp, events: Vec<egui::Event>| {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1000.0, 110.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| {
                    app.handle_shortcuts(ui.ctx());
                    app.compact_ui(ui);
                },
            );
            out.textures_delta.clear();
        };
        frame(&mut app, vec![]);
        frame(&mut app, vec![key_event(key, Modifiers::COMMAND)]);
        assert_eq!(
            app.window_mode,
            crate::compact::WindowMode::Full,
            "{key:?}: the full window comes back"
        );
        assert!(app.settings_open, "{key:?}: the Settings open");
        if let Some(tab) = tab {
            assert_eq!(app.settings_tab, tab);
        }
    }
}

#[test]
fn a_mark_window_saved_at_the_end_of_the_run_gives_the_focus_back_to_its_opener() {
    let mut app = app_in("mark-end-focus", Settings::default());
    let opener = egui::Id::unique("opener");
    app.mark_window = Some(crate::session_ui::MarkWindow::new(3.0, Some(opener)));
    app.stop();
    assert!(app.mark_window.is_none());
    assert_eq!(app.focus_restore, Some((opener, 2)));
}

/// A mono file of silence of `seconds` at 8 kHz, in a folder of the test.
fn silent_file(dir: &str, name: &str, seconds: usize) -> PathBuf {
    let d = cw_testkit::temp_dir().join(format!("cw-app-{}-{dir}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    let wav = d.join(name);
    cw_sim::wav::write_wav_i16(&wav, &vec![0.0; 8000 * seconds], 8000).unwrap();
    wav
}

#[test]
fn a_file_stopped_half_way_goes_on_from_there_at_start() {
    // T62.2: Stop in the middle of a file and Start again: the file goes on, the capture is not opened
    let mut app = app_in("file-resume", Settings::default());
    let wav = silent_file("file-resume-d", "half.wav", 60);
    app.wav_path = wav.to_string_lossy().into_owned();
    app.start_file();
    app.wait_for_engine();
    assert!(
        app.worker.is_some() && app.file_ctl.is_some(),
        "{:?}",
        app.ui_error
    );
    // a jump of ten seconds forward, then stop
    let ctl = app.file_ctl.clone().unwrap();
    ctl.seek_by(10.0);
    let t0 = Instant::now();
    while ctl.position_s() < 10.0 && t0.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(10));
    }
    app.toggle_run();
    app.wait_for_engine();
    assert!(app.worker.is_none() && app.file_ctl.is_none());
    let waiting = app.file_resume.clone().expect("the file waits");
    assert!(
        !waiting.ended() && waiting.frame >= 10 * 8000,
        "{waiting:?}"
    );
    assert!(app.file_bar_shown());
    // Start goes on with the file from its place: no capture, the text and the bar stay
    let at = waiting.frame;
    app.toggle_run();
    app.wait_for_engine();
    assert!(
        app.worker.is_some() && app.capture.is_none(),
        "{:?}",
        app.ui_error
    );
    assert!(app.file_resume.is_none());
    let ctl = app.file_ctl.clone().unwrap();
    assert!(
        ctl.position_frames() >= at,
        "{} < {at}",
        ctl.position_frames()
    );
    // the file that is put away (stopped, then closed) leaves Start for the capture
    app.toggle_run();
    app.wait_for_engine();
    assert!(app.file_resume.is_some());
    app.file_resume = None;
    assert!(!app.file_bar_shown());
    std::fs::remove_file(wav).ok();
}

#[test]
fn a_paused_file_keeps_its_place_and_an_ended_one_leaves_start_to_the_capture() {
    let mut app = app_in("file-pause", Settings::default());
    let wav = silent_file("file-pause-d", "pause.wav", 3);
    app.wav_path = wav.to_string_lossy().into_owned();
    app.start_file();
    app.wait_for_engine();
    let ctl = app.file_ctl.clone().expect("a file plays");
    ctl.pause(true);
    std::thread::sleep(Duration::from_millis(100));
    let held = ctl.position_frames();
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(ctl.position_frames(), held, "a paused file does not move");
    assert!(ctl.is_paused());
    // the bar says the file is paused, as the page's state does
    let file = crate::rxstate::RxState::File;
    assert_eq!(app.rx_word_shown(file), txt().file_pause);
    ctl.pause(false);
    assert_eq!(app.rx_word_shown(file), crate::rxstate::rx_word(file));
    // a jump to the end ends the file: the engine thread ends and the window stops it; the bar stays at the end
    ctl.seek_to(ctl.total_frames());
    let t0 = Instant::now();
    while app.worker.as_ref().is_some_and(|w| !w.is_finished())
        && t0.elapsed() < Duration::from_secs(5)
    {
        std::thread::sleep(Duration::from_millis(10));
    }
    app.stop();
    let ended = app
        .file_resume
        .clone()
        .expect("the bar of an ended file stays");
    assert!(ended.ended(), "{ended:?}");
    // Start would be the capture; a jump back in the file makes it Start's file again
    let r = app.file_resume.as_mut().unwrap();
    r.frame = r.total / 2;
    assert!(!app.file_resume.as_ref().unwrap().ended());
    std::fs::remove_file(wav).ok();
}

#[test]
fn a_24_bit_file_plays_as_audio_and_the_channel_setting_applies_to_a_file() {
    // T55.2: a 24-bit mono file plays (it was refused with a message that said 24-bit is supported)
    let mut app = app_in("wav24", Settings::default());
    let d = cw_testkit::temp_dir().join(format!("cw-app-{}-wav24-d", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    let frames = 8000usize;
    let mut v = b"RIFF".to_vec();
    v.extend(((36 + frames * 3) as u32).to_le_bytes());
    v.extend(b"WAVEfmt ");
    v.extend(16u32.to_le_bytes());
    v.extend(1u16.to_le_bytes());
    v.extend(1u16.to_le_bytes());
    v.extend(8000u32.to_le_bytes());
    v.extend((8000u32 * 3).to_le_bytes());
    v.extend(3u16.to_le_bytes());
    v.extend(24u16.to_le_bytes());
    v.extend(b"data");
    v.extend(((frames * 3) as u32).to_le_bytes());
    v.extend(vec![0u8; frames * 3]);
    let f = d.join("mono24.wav");
    std::fs::write(&f, &v).unwrap();
    app.wav_path = f.to_string_lossy().into_owned();
    app.start_file();
    app.wait_for_engine();
    assert!(
        app.worker.is_some() && app.ui_error.is_none(),
        "{:?}",
        app.ui_error
    );
    app.stop();
    // the setting of the input channel applies to a file: "right" of a mono file is its only channel
    app.extra.input_channel = "right".into();
    app.start_file();
    app.wait_for_engine();
    assert!(app.worker.is_some(), "{:?}", app.ui_error);
    app.stop();
    std::fs::remove_dir_all(d).ok();
}

/// Outside the Contest area nothing of the Radar stays on the waterfall (review 2026-12-21): the stations of the labels of the Contest are dropped
/// when the area changes (the page drops `lastRadar` the same way).
#[test]
fn leaving_the_contest_area_drops_the_stations_of_the_radar_labels() {
    let mut s = Settings::default();
    s.normalize_workspaces();
    let mut app = app_in("radar-leave", s);
    app.switch_workspace(crate::workspace::Workspace::Contest);
    app.wf_stations.push(crate::waterfall_ui::WfStation {
        channel: 1,
        call: Some("DL1ABC".into()),
        left_s: Some(5),
        group: None,
        role: None,
        dx: None,
        worked: false,
    });
    app.drain_events();
    assert_eq!(app.wf_stations.len(), 1, "the Contest keeps them");
    app.switch_workspace(crate::workspace::Workspace::Dx);
    app.drain_events();
    assert!(
        app.wf_stations.is_empty(),
        "the DX area has none of the Radar"
    );
    assert!(app.state.sap.queue().view().slots.is_empty());
}

/// T66.7, lost on 2026-12-21: the mark of the DX station was made with the DX card, after the waterfall was drawn, and dropped at the start of the
/// next frame. A frame is run here in its real order: the events, the waterfall, the side panel.
#[test]
fn the_dx_station_is_marked_on_the_waterfall_in_a_real_frame() {
    let mut s = Settings::default();
    s.normalize_workspaces();
    let mut app = app_in("dx-mark", s);
    app.switch_workspace(crate::workspace::Workspace::Dx);
    app.extra.wf_orient = "vertical".into();
    app.extra.dx_call = " zl7dx".into();
    app.mode = ModeChoice::Multi;
    for (channel, freq_hz, text) in [
        (0, 600.0, "CQ CQ DE ZL7DX ZL7DX K "),
        (1, 900.0, "CQ CQ DE DL1ABC DL1ABC K "),
    ] {
        app.apply_event(EngineEvent::ChannelOpened {
            channel,
            freq_hz,
            time_s: 0.0,
        });
        for (i, tok) in cw_core::token::encode(text)
            .unwrap()
            .into_iter()
            .enumerate()
        {
            let ch = cw_core::decoder::DecodedChar::new(tok, 1.0 + 0.1 * i as f64, 0.9);
            app.apply_event(EngineEvent::Char { channel, ch });
        }
    }
    let ctx = egui::Context::default();
    crate::glyphs::install(&ctx);
    // the labels of the two stations and the heavy lines in the colour of "ok"
    let frame = |app: &mut CwApp, width: f32| -> (Vec<String>, usize) {
        let size = egui::vec2(width, 700.0);
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| {
            app.drain_events();
            app.waterfall_panel(ui);
            app.side_panel(ui);
        });
        out.textures_delta.clear();
        let mut labels = Vec::new();
        let mut heavy = 0;
        for c in &out.shapes {
            match &c.shape {
                egui::Shape::Text(t) if t.galley.text().contains("CQ ") => {
                    labels.push(t.galley.text().to_string());
                }
                egui::Shape::LineSegment { stroke, .. }
                    if stroke.color == app.theme.ok && (stroke.width - 3.0).abs() < 1e-3 =>
                {
                    heavy += 1;
                }
                _ => {}
            }
        }
        labels.sort();
        (labels, heavy)
    };
    let both = |dx: &str| vec!["CQ DL1ABC".to_string(), dx.to_string()];
    // free to call since its CQ, in the first frame and in every next one, also in a window too narrow for the card
    app.state.stream_time_s = 5.0;
    for width in [1200.0, 1200.0, 500.0] {
        assert_eq!(
            frame(&mut app, width),
            (both("DX CQ ZL7DX"), 1),
            "{width} px"
        );
    }
    // a choice made on the Radar of the Contest area does not fill its label
    app.radar_focus = (Some(0), None);
    assert_eq!(app.chosen_fill(0), None);
    // later it is still the DX station, with a line like the others
    app.state.stream_time_s = 60.0;
    assert_eq!(frame(&mut app, 1200.0), (both("DX CQ ZL7DX"), 0));
    // without labels there is no mark, as on the page
    app.state.stream_time_s = 5.0;
    app.extra.wf_label_level = "off".into();
    assert_eq!(frame(&mut app, 1200.0), (vec![], 0));
    app.extra.wf_label_level = "call".into();
    // no DX callsign, another one, another area: no mark
    app.extra.dx_call = String::new();
    assert_eq!(frame(&mut app, 1200.0), (both("CQ ZL7DX"), 0));
    app.extra.dx_call = "ZL7D".into();
    assert_eq!(frame(&mut app, 1200.0), (both("CQ ZL7DX"), 0));
    app.extra.dx_call = "ZL7DX".into();
    app.switch_workspace(crate::workspace::Workspace::Ragchew);
    assert_eq!(frame(&mut app, 1200.0), (both("CQ ZL7DX"), 0));
    // the Contest area keeps the stations of its Radar, which a narrow window does not write again: the mark goes with the area
    app.switch_workspace(crate::workspace::Workspace::Dx);
    assert_eq!(frame(&mut app, 800.0), (both("DX CQ ZL7DX"), 1));
    app.switch_workspace(crate::workspace::Workspace::Contest);
    app.extra.wf_orient = "vertical".into();
    app.mode = ModeChoice::Multi;
    assert_eq!(frame(&mut app, 800.0), (both("CQ ZL7DX"), 0));
}

/// The UX review of T66.7: a DX station that works split names itself after `TU` and before `UP`, seldom with `CQ`. Its tone had no callsign or that of
/// the station it worked, and never the mark.
#[test]
fn the_dx_station_that_works_split_is_marked_without_a_cq() {
    use crate::workspace::Workspace;
    let label = |channel, text: &str| (channel, text.to_string());
    for mode in [ModeChoice::Single, ModeChoice::Multi] {
        let mut s = Settings::default();
        s.normalize_workspaces();
        let mut app = app_in("dx-split", s);
        app.switch_workspace(Workspace::Dx);
        app.extra.dx_call = "zl7dx".into();
        app.mode = mode;
        let marks = |app: &mut CwApp| -> Vec<(u32, String)> {
            app.mark_dx_station();
            let marked = app.wf_stations.iter().filter(|s| s.dx.is_some());
            marked
                .map(|s| (s.channel, s.call.clone().unwrap_or_default()))
                .collect()
        };
        channel_opens(&mut app, 0, 600.0);
        channel_says(&mut app, 0, 1.0, "SP9QSO 5NN ");
        assert_eq!(app.channel_call_labels(), [], "{mode:?}: the one it works");
        channel_says(&mut app, 0, 5.0, "TU ZL7DX UP ");
        channel_says(&mut app, 0, 12.0, "DL5QSL 5NN ");
        app.state.stream_time_s = 14.0;
        assert_eq!(app.channel_call_labels(), [label(0, "ZL7DX")], "{mode:?}");
        assert_eq!(marks(&mut app), [label(0, "ZL7DX")], "{mode:?}");
        // a click on a caller and back, or the station after a pause: its callsign is at the tone at once, and in the mode with one signal it is
        // doubtful after a click until the station names itself again
        if mode == ModeChoice::Single {
            app.state.exch.leave_signal();
        }
        channel_closes(&mut app, 0, 15.0);
        channel_opens(&mut app, 1, 605.0);
        let (back, sure) = match mode {
            ModeChoice::Single => ("ZL7DX?", false),
            _ => ("ZL7DX", true),
        };
        channel_says(&mut app, 1, 16.0, "F6QTH 5NN ");
        app.state.stream_time_s = 18.0;
        assert_eq!(app.channel_call_labels(), [label(1, back)], "{mode:?}");
        assert_eq!(marks(&mut app).len(), usize::from(sure), "{mode:?}");
        channel_says(&mut app, 1, 20.0, "TU ZL7DX UP ");
        app.state.stream_time_s = 23.0;
        assert_eq!(marks(&mut app), [label(1, "ZL7DX")], "{mode:?}");
        // only the DX area knows the DX station; the callsign it signs with (`TU ZL7DX UP`) is at its tone in every area, in doubt until it signs
        // again (after the click it did so once)
        app.switch_workspace(Workspace::Ragchew);
        app.mode = mode;
        let signed = [label(1, back)];
        assert_eq!(app.channel_call_labels(), signed, "{mode:?}, Ragchew");
        assert_eq!(marks(&mut app), [], "{mode:?}, Ragchew");
    }
}

/// D9: the old "labels on" gives the callsign; since T66.12b (the points are not shown) that holds in the Contest area
/// too, where it was "callsign + points"; a stored level stays as it is in every area, and the stored old word `points` is the callsign.
#[test]
fn the_old_labels_setting_gives_the_callsign_in_every_area() {
    use cw_lang::wf_label::LabelLevel;
    let mut s = Settings::default();
    s.normalize_workspaces();
    let mut app = app_in("d9-labels", s);
    app.extra.wf_labels = true;
    app.extra.wf_label_level.clear();
    app.switch_workspace(crate::workspace::Workspace::Contest);
    assert_eq!(app.wf_label_level(), LabelLevel::Call);
    app.switch_workspace(crate::workspace::Workspace::Dx);
    assert_eq!(app.wf_label_level(), LabelLevel::Call);
    app.extra.wf_label_level = "points".into();
    assert_eq!(app.wf_label_level(), LabelLevel::Call);
    app.extra.wf_label_level = "full".into();
    assert_eq!(app.wf_label_level(), LabelLevel::Full);
}

/// The card of the next stations with the buttons of the queue is the first thing of the panel of the Contest area, over the exchange card (
/// decisions 2026-12-22 and 2026-12-23): they stay there when the Radar card is folded and when there is no station, and a click on one reaches the queue.
#[test]
fn the_buttons_of_the_queue_stand_over_the_exchange_card_and_act() {
    fn texts(shape: &egui::Shape, out: &mut Vec<(String, egui::Rect)>) {
        match shape {
            egui::Shape::Text(t) => out.push((t.galley.text().into(), t.visual_bounding_rect())),
            egui::Shape::Vec(v) => v.iter().for_each(|s| texts(s, out)),
            _ => {}
        }
    }
    let mut app = app_in("queue-strip", Settings::default());
    app.extra.side_card = "exchange".into();
    app.state.radar_on = true;
    let ctx = egui::Context::default();
    crate::glyphs::install(&ctx);
    let frame = |app: &mut CwApp, events: Vec<egui::Event>| {
        let size = egui::vec2(1366.0, 900.0);
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            events,
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| app.side_panel(ui));
        out.textures_delta.clear();
        let mut all = Vec::new();
        out.shapes.iter().for_each(|c| texts(&c.shape, &mut all));
        all
    };
    let at = |all: &[(String, egui::Rect)], text: &str| {
        let found = all.iter().find(|t| t.0 == text);
        found.unwrap_or_else(|| panic!("{text} is not drawn")).1
    };
    // before the first station the card is one line, with the exchange card right under it (T67.33a)
    frame(&mut app, vec![]);
    let all = frame(&mut app, vec![]);
    let drawn = |all: &[(String, egui::Rect)], text: &str| all.iter().any(|t| t.0 == text);
    assert!(drawn(&all, txt().next_empty) && !drawn(&all, txt().sap_q_next));
    let title = at(&all, txt().next_title);
    let card = at(&all, txt().card_exchange);
    assert!(card.top() - title.top() < 70.0, "{title:?} {card:?}");
    // a session that hears silence (a list of a stopped receiver proposes nothing) and a station that has called CQ
    let mut cfg = Settings::default().to_engine_config(8000);
    cfg.decoder = DecoderKind::Classic;
    let silence = Box::new(crate::demo::DemoSource::with_rate(
        vec![0.0; 80_000],
        1.0,
        8000,
    ));
    app.worker = Some(Worker::spawn(cfg, silence).unwrap().0);
    app.state.radar.on_opened(3, 640.0, 0.0);
    let mut t = 1.0;
    for c in "CQ TEST DL1ABC TEST ".chars() {
        let token = match c {
            ' ' => cw_core::token::SPACE,
            c => cw_core::token::encode(&c.to_string()).unwrap()[0],
        };
        let ch = crate::state::tests::ch(token, t);
        app.state.radar.on_char(3, &ch);
        t += 0.2;
    }
    app.state.stream_time_s = t;
    frame(&mut app, vec![]);
    let first = at(&frame(&mut app, vec![]), txt().sap_q_next);
    // the stations are gone (a retune): the card stays open and its buttons where they are
    let heard = app.state.radar.clone();
    app.state.radar.reset();
    frame(&mut app, vec![]);
    let all = frame(&mut app, vec![]);
    assert!(drawn(&all, txt().next_none) && !drawn(&all, txt().next_empty));
    let empty = at(&all, txt().sap_q_next);
    assert!((first.top() - empty.top()).abs() < 0.5);
    app.state.radar = heard;
    for collapsed in [false, true] {
        app.extra.radar_collapsed = collapsed;
        frame(&mut app, vec![]);
        let all = frame(&mut app, vec![]);
        let (next, card) = (at(&all, txt().sap_q_next), at(&all, txt().card_exchange));
        let title = at(&all, txt().next_title);
        assert!(title.top() < 40.0, "at the top of the panel: {title:?}");
        assert!(title.bottom() < next.top(), "{title:?} over {next:?}");
        assert!(next.bottom() < card.top(), "{next:?} over {card:?}");
        assert!((next.top() - empty.top()).abs() < 0.5, "{next:?} {empty:?}");
    }
    let slots = app.state.sap.queue().view().slots;
    assert_eq!(slots, vec![3], "the station is proposed");
    let pos = at(&frame(&mut app, vec![]), txt().sap_q_next).center();
    for pressed in [true, false] {
        let press = egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(&mut app, vec![egui::Event::PointerMoved(pos), press]);
    }
    assert_eq!(app.state.sap.queue().view().selected, Some(3), "the click");
    // the card is folded: its line is brought into view when the list is there again
    frame(&mut app, vec![]);
    assert!(app.radar_reveal, "a folded card keeps the request");
    app.extra.radar_collapsed = false;
    frame(&mut app, vec![]);
    assert!(!app.radar_reveal, "the open card has taken it");
    // the session ends without a station: one line again
    app.state.radar.reset();
    app.worker = None;
    frame(&mut app, vec![]);
    let all = frame(&mut app, vec![]);
    assert!(drawn(&all, txt().next_empty) && !drawn(&all, txt().sap_q_next));
}

/// The card of the next stations has one height whatever it says, once it is open: the buttons and the cards under it stay where they are (decision
/// 2026-12-22), with three stations or none, a lost or a pinned one, one left out, and whatever the check of the radio says.
#[test]
fn the_card_of_the_next_stations_keeps_its_height_and_its_buttons() {
    use crate::next_ui::HereLine;
    let ctx = egui::Context::default();
    crate::glyphs::install(&ctx);
    let theme = Theme::dark();
    let mut radar = cw_lang::radar::RadarBoard::new();
    for ch in 1..=3 {
        radar.on_opened(ch, 400.0 + 200.0 * f64::from(ch), 0.0);
        let mut t = 0.0;
        for c in format!("CQ TEST DL{ch}ABC TEST ").chars() {
            let token = match c {
                ' ' => cw_core::token::SPACE,
                c => cw_core::token::encode(&c.to_string()).unwrap()[0],
            };
            t += 0.1;
            radar.on_char(ch, &crate::state::tests::ch(token, t));
        }
    }
    let rows = radar.rows(3.0, true);
    let line = |word: &str| HereLine {
        name: if word.is_empty() { "" } else { "DL9ABC" }.into(),
        khz: "7 030,0".into(),
        word: word.into(),
        tone: crate::rig::NoteTone::Warn,
        sdr_off: false,
        home: None,
    };
    // the card may show another callsign for a station: its line takes the place of the level (T67.20)
    let shown = |r: &cw_lang::radar::RadarRow| {
        let (shown, read) = ("DL1ABC".into(), "DL1ABD".into());
        (r.channel, cw_lang::exch_card::ListedCall { shown, read })
    };
    for window_h in [900.0, 690.0] {
        for radio in [false, true] {
            let mut heights = Vec::new();
            for (k, full) in [(0, false), (0, true), (1, true), (2, true), (3, true)] {
                let mut view =
                    cw_lang::sap::SapBoard::new().update(3.0, 0, if full { &rows } else { &[] });
                assert_eq!(view.queue.slots.len(), if full { 3 } else { 0 });
                match k {
                    1 => view.queue.pinned = view.queue.slots.pop(),
                    2 => view.queue.lost = Some(9),
                    3 => {
                        let channel = view.queue.slots.remove(0);
                        let left_s = Some(74);
                        view.queue.away = vec![cw_lang::sap::AwayView { channel, left_s }];
                    }
                    _ => {}
                }
                let mut here = line(
                    [
                        "",
                        "x",
                        "a long word that does not fit in the line of the card at all, by far",
                    ][k % 3],
                );
                here.home = (k % 2 == 1).then(|| "7 025,0".into());
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1366.0, window_h),
                    )),
                    ..Default::default()
                };
                let listed = rows.iter().take(k).map(shown).collect();
                let mut h = 0.0;
                let mut out = ctx.run_ui(input, |ui| {
                    ui.set_width(300.0);
                    let r = ui.scope(|ui| {
                        crate::cards::show_queue_strip(
                            ui,
                            &rows,
                            &view,
                            radio.then_some(&here),
                            &|r| format!("{:.0}", r.freq_hz),
                            &listed,
                            true,
                            &theme,
                        )
                    });
                    h = r.response.rect.height();
                });
                out.textures_delta.clear();
                heights.push(h);
            }
            assert!(
                heights.iter().all(|h| (h - heights[0]).abs() < 0.5),
                "{window_h} {radio}: {heights:?}"
            );
            // a low window keeps the exchange card on the screen
            let most = if window_h < crate::next_ui::LOW_CARD_H {
                250.0
            } else {
                330.0
            };
            assert!(heights[0] <= most, "{window_h} {radio}: {heights:?}");
        }
    }
}

/// FUNC2.7: `Ctrl+Enter` sets the radio once to the station the queue names, and nothing else does.
#[test]
fn ctrl_enter_tunes_the_radio_once_to_the_next_station_of_the_queue() {
    use std::time::{Duration, Instant};
    let (addr, sets, dial) = crate::rig::tests::radio("0");
    let mut app = app_in("tune-next", Settings::default());
    app.extra.workspace = crate::workspace::Workspace::Contest.as_str().into();
    app.state.radar_on = true;
    app.extra.rig_source = "rigctld".into();
    app.extra.rig_addr = addr;
    let mut cfg = Settings::default().to_engine_config(8000);
    cfg.decoder = DecoderKind::Classic;
    let silence = Box::new(crate::demo::DemoSource::with_rate(
        vec![0.0; 80_000],
        1.0,
        8000,
    ));
    app.worker = Some(Worker::spawn(cfg, silence).unwrap().0);
    app.test_live = true;
    let ctx = egui::Context::default();
    let clicks = std::cell::Cell::new(0);
    let frame = |app: &mut CwApp, events: Vec<egui::Event>| {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1366.0, 900.0),
            )),
            events,
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| {
            app.handle_shortcuts(ui.ctx());
            app.sync_rig(ui.ctx());
            // the strip of the queue is on the screen in the Contest area, and a button has the focus all the time
            app.queue_shown = app.radar_frame().on;
            app.home_shown = app.queue_shown && app.home_khz().is_some();
            let r = ui.button("focused");
            r.request_focus();
            clicks.set(clicks.get() + i32::from(r.clicked()));
        });
        out.textures_delta.clear();
    };
    // the key down and up; `held` is the key that stays down
    let held = vec![key_event(egui::Key::Enter, egui::Modifiers::COMMAND)];
    let press = || {
        let mut up = key_event(egui::Key::Enter, egui::Modifiers::COMMAND);
        if let egui::Event::Key { pressed, .. } = &mut up {
            *pressed = false;
        }
        vec![key_event(egui::Key::Enter, egui::Modifiers::COMMAND), up]
    };
    let count = || sets.lock().unwrap().len();
    let note = |app: &CwApp| app.rig_note.as_ref().map(|n| n.0.clone());
    let end = Instant::now() + Duration::from_secs(4);
    while app.radio_reading().is_none() && Instant::now() < end {
        frame(&mut app, vec![]);
        std::thread::sleep(Duration::from_millis(10));
    }
    // the setting is off, then there is no station
    frame(&mut app, press());
    assert_eq!(note(&app).as_deref(), Some(txt().rig_refuse_off));
    app.extra.rig_tune = true;
    frame(&mut app, press());
    assert_eq!(note(&app).as_deref(), Some(txt().rig_refuse_target));
    // a station calls CQ: it is proposed, and neither that nor the time sets the radio
    app.state.radar.on_opened(3, 640.0, 0.0);
    let mut t = 1.0;
    for c in "CQ TEST DL1ABC TEST ".chars() {
        let token = match c {
            ' ' => cw_core::token::SPACE,
            c => cw_core::token::encode(&c.to_string()).unwrap()[0],
        };
        app.state
            .radar
            .on_char(3, &crate::state::tests::ch(token, t));
        t += 0.2;
    }
    app.state.stream_time_s = t;
    frame(&mut app, vec![]);
    frame(&mut app, press());
    assert_eq!(note(&app).as_deref(), Some(txt().rig_refuse_changed));
    for _ in 0..60 {
        frame(&mut app, vec![]);
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(app.state.sap.queue().view().next_station(), Some(3));
    assert_eq!(count(), 0, "only the key");
    // another area has no queue on the screen
    app.extra.workspace = crate::workspace::Workspace::Dx.as_str().into();
    frame(&mut app, press());
    app.extra.workspace = crate::workspace::Workspace::Contest.as_str().into();
    assert!(app.rig_pending.is_none());
    // the key, held and pressed again at once
    frame(&mut app, press());
    assert!(app.rig_pending.is_some());
    frame(&mut app, press());
    frame(&mut app, held.clone());
    let end = Instant::now() + Duration::from_secs(3);
    while app.rig_pending.is_some() && Instant::now() < end {
        frame(&mut app, held.clone());
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(sets.lock().unwrap().as_slice(), ["F 7030040"]);
    // still down after the radio is there and after a second: nothing more
    let end = Instant::now() + Duration::from_millis(1200);
    while Instant::now() < end {
        frame(&mut app, held.clone());
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(count(), 1, "a held key");
    frame(&mut app, press().split_off(1));
    app.rig_asked = Some(Instant::now());
    frame(&mut app, press());
    assert_eq!(note(&app).as_deref(), Some(txt().rig_refuse_soon));
    // the radio is on it: it is in the queue no more, and the card says where the radio is
    let q = app.state.sap.queue().view();
    assert_eq!((q.here, q.next_station()), (Some(3), None));
    let here = app.here_line().unwrap();
    assert_eq!(
        (here.name.as_str(), here.khz),
        ("DL1ABC", crate::rig::khz_text(7_030_040.0))
    );
    // the next one calls 300 Hz higher
    app.state.radar.on_opened(4, 900.0, t);
    for c in "CQ TEST OK1XYZ TEST ".chars() {
        let token = match c {
            ' ' => cw_core::token::SPACE,
            c => cw_core::token::encode(&c.to_string()).unwrap()[0],
        };
        t += 0.2;
        app.state
            .radar
            .on_char(4, &crate::state::tests::ch(token, t));
    }
    app.state.stream_time_s = t;
    for _ in 0..60 {
        frame(&mut app, vec![]);
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(app.state.sap.queue().view().next_station(), Some(4));
    // a station not read for half a minute is no target
    app.rig_asked = None;
    app.state.stream_time_s = t + 31.0;
    assert!(app.rig_pending.is_none());
    app.rig_tune_next(true);
    assert_eq!(note(&app).as_deref(), Some(txt().rig_refuse_heard));
    // nor is one while the queue is not on the screen, or from a file
    app.state.stream_time_s = t;
    app.rig_tune_next(false);
    assert_eq!(note(&app).as_deref(), Some(txt().rig_refuse_hidden));
    app.test_live = false;
    app.rig_tune_next(true);
    assert_eq!(note(&app).as_deref(), Some(txt().rig_refuse_file));
    app.test_live = true;
    assert_eq!(count(), 1);
    // the operator turns the dial by hand: the station of the row is not on that tone any more
    *dial.lock().unwrap() = 7_035_000;
    let end = Instant::now() + Duration::from_secs(3);
    while app.radio_reading().unwrap().state.freq_hz < 7_034_000.0 && Instant::now() < end {
        frame(&mut app, vec![]);
        std::thread::sleep(Duration::from_millis(10));
    }
    app.rig_tune_next(true);
    assert_eq!(note(&app).as_deref(), Some(txt().rig_refuse_heard));
    assert_eq!(count(), 1);
    assert_eq!(clicks.get(), 0, "the button with the focus is not clicked");
    frame(&mut app, vec![]);
    // the radio has left the first station: it is left out for its time
    let q = app.state.sap.queue().view();
    assert!(app.on_radio.is_none() && q.here.is_none());
    assert_eq!(
        q.away.iter().map(|a| a.channel).collect::<Vec<_>>(),
        vec![3]
    );
    // the button of the card is the key: the same refusal, and one click is one try
    *dial.lock().unwrap() = 7_030_040;
    let end = Instant::now() + Duration::from_secs(3);
    while app.radio_reading().unwrap().state.freq_hz > 7_031_000.0 && Instant::now() < end {
        frame(&mut app, vec![]);
        std::thread::sleep(Duration::from_millis(10));
    }
    app.extra.rig_tune = false;
    let click =
        |app: &mut CwApp| app.tune_clicked = Some((app.state.radar.epoch(), 4, Instant::now()));
    click(&mut app);
    frame(&mut app, vec![]);
    assert_eq!(note(&app).as_deref(), Some(txt().rig_refuse_off));
    app.extra.rig_tune = true;
    // a click for another station than the next one, or an old one, is none
    let old = Instant::now() - Duration::from_secs(1);
    for (channel, at) in [(3, Instant::now()), (4, old)] {
        app.tune_clicked = Some((app.state.radar.epoch(), channel, at));
        frame(&mut app, vec![]);
        assert_eq!(note(&app).as_deref(), Some(txt().rig_refuse_changed));
        assert!(app.rig_pending.is_none() && app.tune_clicked.is_none());
    }
    click(&mut app);
    frame(&mut app, vec![]);
    assert!(app.rig_pending.is_some() && app.tune_clicked.is_none());
    let end = Instant::now() + Duration::from_secs(3);
    while app.rig_pending.is_some() && Instant::now() < end {
        frame(&mut app, vec![]);
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(count(), 2);
    assert_eq!(app.state.sap.queue().view().here, Some(4));
    // FUNC2.13: Ctrl+R takes the radio back to where it stood, once, and nothing else does
    let back = || {
        let mut up = key_event(egui::Key::R, egui::Modifiers::COMMAND);
        if let egui::Event::Key { pressed, .. } = &mut up {
            *pressed = false;
        }
        vec![key_event(egui::Key::R, egui::Modifiers::COMMAND), up]
    };
    let wait = |app: &mut CwApp| {
        let end = Instant::now() + Duration::from_secs(3);
        while app.rig_pending.is_some() && Instant::now() < end {
            frame(app, vec![]);
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    assert!((app.home.unwrap().hz - 7_030_040.0).abs() < 1e-6);
    let home = app.here_line().unwrap().home;
    assert_eq!(home, Some(crate::rig::khz_text(7_030_040.0)));
    app.rig_asked = Some(Instant::now());
    frame(&mut app, back());
    assert_eq!(note(&app).as_deref(), Some(txt().rig_refuse_soon));
    app.rig_asked = None;
    app.home.as_mut().unwrap().since = Instant::now();
    app.rig_tune_back(true, true);
    assert_eq!(note(&app).as_deref(), Some(txt().rig_refuse_changed));
    app.home.as_mut().unwrap().since = old;
    app.rig_tune_back(false, true);
    assert_eq!(note(&app).as_deref(), Some(txt().rig_refuse_home_hidden));
    // a place on another band is not shown and not used
    app.home.as_mut().unwrap().hz = 14_030_000.0;
    assert_eq!(app.home_khz(), None);
    app.rig_tune_back(true, true);
    assert_eq!(note(&app).as_deref(), Some(txt().rig_refuse_home_band));
    app.home.as_mut().unwrap().hz = 7_030_040.0;
    // an old click is none; the setting off
    app.home_clicked = Some((7_030_040.0, old));
    frame(&mut app, vec![]);
    app.extra.rig_tune = false;
    app.rig_tune_back(true, true);
    assert_eq!(note(&app).as_deref(), Some(txt().rig_refuse_off));
    app.extra.rig_tune = true;
    assert_eq!(count(), 2);
    // in the mode "One" the window listens at the pitch again
    let queue_epoch = app.state.radar.epoch();
    app.freq_hz = 900.0;
    app.home_clicked = Some((7_030_040.0, Instant::now()));
    frame(&mut app, vec![]);
    assert!(app.rig_pending.is_some());
    frame(&mut app, back());
    wait(&mut app);
    assert_eq!(sets.lock().unwrap().last().unwrap(), "F 7030040");
    assert_eq!(count(), 3);
    assert!(app.on_radio.is_none() && app.home.is_none());
    let said = app.rig_note_text().unwrap();
    assert!(said.0.starts_with("\u{21a9} ") && said.0.contains(&crate::rig::khz_text(7_030_040.0)));
    let away = app.state.sap.queue().view().away;
    assert!(away.iter().any(|a| a.channel == 4) || app.state.radar.epoch() != queue_epoch);
    if app.mode == crate::settings::ModeChoice::Single {
        assert!((app.freq_hz - app.extra.rig_pitch_hz).abs() < 1e-9);
    }
    // back already: the key says so; where there is no queue it says nothing
    app.rig_asked = None;
    frame(&mut app, back());
    assert_eq!(note(&app).as_deref(), Some(txt().rig_refuse_home));
    // a key that stays down is one press
    frame(&mut app, back().drain(..1).collect());
    app.rig_note = None;
    frame(&mut app, back().drain(..1).collect());
    assert!(app.rig_note.is_none(), "held");
    app.rig_tune_back(false, false);
    assert!(app.rig_note.is_none());
    // back by hand
    app.note_jump(7_020_000.0, 7_030_040.0);
    frame(&mut app, vec![]);
    assert!(app.home.is_some());
    *dial.lock().unwrap() = 7_020_010;
    let end = Instant::now() + Duration::from_secs(3);
    while app.home.is_some() && Instant::now() < end {
        frame(&mut app, vec![]);
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(app.home.is_none());
    // a jump that was not confirmed and did move the radio leaves the way back too
    app.doubt_jump = true;
    app.rig_doubt = Some((7_055_000.0, Instant::now()));
    let end = Instant::now() + Duration::from_secs(3);
    while app.rig_doubt.is_some() && Instant::now() < end {
        frame(&mut app, vec![]);
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!((app.home.unwrap().hz - 7_055_000.0).abs() < 1e-6);
    assert_eq!(count(), 3);
}

/// FUNC2.8: what the check after a tuning does with the window: the note, the queue, the log. The radio is asked nothing.
#[test]
fn the_check_after_a_tuning_says_who_is_there_and_the_queue_goes_on() {
    use crate::rig::NoteTone::{Good, Warn};
    use cw_engine::eventlog::{read_log, LogRecord};
    let mut app = app_in("tune-check", Settings::default());
    let dir = cw_testkit::temp_dir().join(format!("cw-app-tune-check-log-{}", std::process::id()));
    std::fs::remove_dir_all(&dir).ok();
    app.extra.workspace = crate::workspace::Workspace::Contest.as_str().into();
    app.state.radar_on = true;
    let mut cfg = Settings::default().to_engine_config(8000);
    cfg.decoder = DecoderKind::Classic;
    let silence = crate::demo::DemoSource::with_rate(vec![0.0; 80_000], 1.0, 8000);
    app.worker = Some(Worker::spawn(cfg, Box::new(silence)).unwrap().0);
    let say = |app: &mut CwApp, channel: u32, text: &str| {
        for c in text.chars() {
            let token = match c {
                ' ' => cw_core::token::SPACE,
                c => cw_core::token::encode(&c.to_string()).unwrap()[0],
            };
            app.state.stream_time_s += 0.2;
            let ch = crate::state::tests::ch(token, app.state.stream_time_s);
            app.state.apply(EngineEvent::Char { channel, ch });
        }
    };
    let ctx = egui::Context::default();
    let wait = |app: &mut CwApp, s: usize| {
        for _ in 0..2 * s {
            app.state.stream_time_s += 0.5;
            app.radar_frame();
            app.sync_rig(&ctx);
        }
    };
    // the station of channel 3 is the next one, the radio has just been tuned to it
    let tuned = |app: &mut CwApp| {
        app.rig_station = Some(crate::rig::TunedStation {
            key: (app.state.radar.epoch(), 3),
            rf_hz: 7_030_040.0,
            tone_hz: 600.0,
            reason: "window",
            name: "DL1ABC".into(),
            target_hz: 7_030_040.0,
            at: std::time::Instant::now(),
        });
        app.start_check();
    };
    let said = |app: &CwApp| app.check_note.as_ref().map(|n| (n.0.clone(), n.1));
    app.state.apply(EngineEvent::ChannelOpened {
        channel: 3,
        freq_hz: 600.0,
        time_s: 0.0,
    });
    say(&mut app, 3, "CQ TEST DL1ABC TEST ");
    app.radar_frame();
    assert_eq!(app.state.sap.queue().view().slots, vec![3]);
    app.session =
        Some(crate::session::SessionLog::open(&dir, 1.7e9, 8000, "multi", "classic").unwrap());
    // the text of before says nothing: silence after ten seconds, and the queue goes on
    tuned(&mut app);
    wait(&mut app, 9);
    assert_eq!(said(&app), None);
    wait(&mut app, 2);
    assert_eq!(
        said(&app),
        Some((fill(txt().check_silence, &["DL1ABC"]), Warn))
    );
    let queue = |app: &CwApp| app.state.sap.queue().view();
    assert!(
        queue(&app).slots.is_empty() && queue(&app).here == Some(3),
        "the radio is on it"
    );
    // it calls after all: the result is put right
    say(&mut app, 3, "CQ TEST DL1ABC TEST ");
    wait(&mut app, 2);
    assert_eq!(
        said(&app),
        Some((fill(txt().check_target, &["DL1ABC"]), Good))
    );
    assert!(
        queue(&app).slots.is_empty(),
        "the key goes on, not back to it"
    );
    // another station is there
    tuned(&mut app);
    wait(&mut app, 2);
    say(&mut app, 3, "CQ S52X S52X TEST ");
    wait(&mut app, 4);
    let other = fill(txt().check_other, &["S52X", "DL1ABC"]);
    assert_eq!(said(&app), Some((other.clone(), Warn)));
    assert!(
        app.state.sap.queue().view().slots.is_empty(),
        "the CQ that is on does not bring it back"
    );
    // a key that is refused does not end the check
    app.rig_tune_next(true);
    assert!(app.rig_station.is_some() && app.state.tune_check.is_some());
    app.rig_note = None;
    assert_eq!(app.rig_note_text().map(|n| n.0), Some(other));
    // the watch ends by itself, and what it said stays with the radio
    wait(&mut app, 61);
    assert!(app.state.tune_check.is_none());
    assert!(matches!(
        app.on_radio.as_ref().and_then(|o| o.verdict.as_ref()),
        Some(cw_lang::tunecheck::Verdict::Other(o)) if o == "S52X"
    ));
    let path = app.session.as_ref().unwrap().path().to_path_buf();
    drop(app.session.take());
    let results: Vec<(String, Option<String>)> =
        read_log(std::io::BufReader::new(std::fs::File::open(path).unwrap()))
            .unwrap()
            .into_iter()
            .filter_map(|r| match r {
                LogRecord::Tune { result, heard, .. } => Some((result, heard)),
                _ => None,
            })
            .collect();
    let want = [("silence", None), ("target", None), ("other", Some("S52X"))]
        .map(|(a, b): (&str, Option<&str>)| (a.to_string(), b.map(str::to_string)));
    assert_eq!(results, want);
    // a tuning that fails gives the check and the station back
    tuned(&mut app);
    let station = app.rig_station.clone();
    app.tune_before = (app.state.tune_check.take(), app.rig_station.take());
    app.rig_pending = Some(crate::rig::PendingTune {
        id: 99,
        plan: crate::rig::TunePlan {
            target_hz: 7_031_000.0,
            shift_audio_hz: 0.0,
        },
        from_hz: 7_030_000.0,
        kind: crate::rig::TuneKind::Here,
        since: Instant::now() - Duration::from_secs(60),
    });
    app.take_tune_outcome();
    assert!(app.rig_pending.is_none() && app.state.tune_check.is_some());
    assert_eq!(app.rig_station, station);
    assert_eq!(queue(&app).here, Some(3));
    // a stop ends the check
    tuned(&mut app);
    assert!(app.state.tune_check.is_some());
    app.stop();
    assert!(app.state.tune_check.is_none());
    app.sync_rig(&ctx);
    assert!(app.on_radio.is_none() && queue(&app).here.is_none());
    std::fs::remove_dir_all(&dir).ok();
}

/// FUNC2.13: the button of the way back is on the screen, a click on it is one command, its neighbour keeps its place, a failed way back can be tried
/// again, and another radio has no place of the old one.
#[test]
fn the_button_of_the_way_back_is_the_key_and_keeps_its_place() {
    use std::time::{Duration, Instant};
    let (addr, sets, dial) = crate::rig::tests::radio("0");
    let mut settings = Settings::default();
    settings.switch_workspace(crate::workspace::Workspace::Contest);
    let mut app = app_in("radio-back", settings);
    app.state.radar_on = true;
    app.extra.rig_source = "rigctld".into();
    app.extra.rig_addr = addr;
    app.extra.rig_tune = true;
    let mut cfg = Settings::default().to_engine_config(8000);
    cfg.decoder = DecoderKind::Classic;
    let silence = Box::new(crate::demo::DemoSource::with_rate(
        vec![0.0; 80_000],
        1.0,
        8000,
    ));
    app.worker = Some(Worker::spawn(cfg, silence).unwrap().0);
    app.test_live = true;
    let ctx = egui::Context::default();
    crate::glyphs::install(&ctx);
    let frame = |app: &mut CwApp, events: Vec<egui::Event>| {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1366.0, 900.0),
            )),
            events,
            ..Default::default()
        };
        ctx.data_mut(|d| {
            d.remove::<Vec<(&'static str, egui::Rect)>>(crate::topbar::rects_id());
        });
        let mut out = ctx.run_ui(input, |ui| {
            app.handle_shortcuts(ui.ctx());
            app.sync_rig(ui.ctx());
            app.main_layout(ui, app.effective_decoder());
        });
        out.textures_delta.clear();
    };
    let until = |app: &mut CwApp, done: &dyn Fn(&CwApp) -> bool| {
        let end = Instant::now() + Duration::from_secs(4);
        while !done(app) && Instant::now() < end {
            frame(app, vec![]);
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(done(app));
        frame(app, vec![]);
    };
    let place = |name: &str| {
        ctx.data(|d| d.get_temp::<Vec<(&'static str, egui::Rect)>>(crate::topbar::rects_id()))
            .and_then(|v| v.into_iter().find(|(n, _)| *n == name))
            .map(|(_, r)| r)
            .expect("on the screen")
    };
    let click = |app: &mut CwApp, at: egui::Pos2| {
        for pressed in [true, false] {
            let button = egui::PointerButton::Primary;
            let modifiers = egui::Modifiers::NONE;
            let press = egui::Event::PointerButton {
                pos: at,
                button,
                pressed,
                modifiers,
            };
            frame(app, vec![egui::Event::PointerMoved(at), press]);
        }
        frame(app, vec![]);
    };
    until(&mut app, &|a| a.radio_reading().is_some());
    for _ in 0..3 {
        frame(&mut app, vec![]);
    }
    let before = (place("radio-tune"), place("radio-back"));
    assert!(before.0.right() <= before.1.left());
    // nothing to come back to: the button is dead
    click(&mut app, before.1.center());
    assert!(app.rig_pending.is_none() && !app.home_shown);
    app.home = Some(crate::home::Home {
        hz: 7_025_000.0,
        to_hz: 7_030_000.0,
        rx_hz: 7_030_000.0,
        since: Instant::now() - Duration::from_secs(2),
    });
    frame(&mut app, vec![]);
    assert!(app.home_shown);
    assert_eq!(
        (place("radio-tune"), place("radio-back")),
        before,
        "nothing moves under the pointer"
    );
    click(&mut app, before.1.center());
    assert!(
        app.rig_pending
            .is_some_and(|p| p.kind == crate::rig::TuneKind::Back),
        "{:?}",
        app.rig_note
    );
    until(&mut app, &|a| a.rig_pending.is_none());
    assert_eq!(sets.lock().unwrap().as_slice(), ["F 7025000"]);
    assert!(app.home.is_none() && !app.home_shown);
    // the same click once more: the radio stays
    app.rig_asked = None;
    click(&mut app, before.1.center());
    assert!(app.rig_pending.is_none());
    // a way back that fails leaves the place
    *dial.lock().unwrap() = 7_030_000;
    until(&mut app, &|a| {
        a.radio_reading().unwrap().state.freq_hz > 7_029_000.0
    });
    app.note_jump(7_025_000.0, 7_030_000.0);
    app.rig_pending = Some(crate::rig::PendingTune {
        id: 99,
        plan: crate::rig::TunePlan {
            target_hz: 7_025_000.0,
            shift_audio_hz: 0.0,
        },
        since: Instant::now() - Duration::from_secs(60),
        from_hz: 7_030_000.0,
        kind: crate::rig::TuneKind::Back,
    });
    frame(&mut app, vec![]);
    assert!(app.rig_pending.is_none() && app.home.is_some() && !app.doubt_jump);
    // another radio
    app.doubt_jump = true;
    app.rig_doubt = Some((7_055_000.0, Instant::now()));
    app.extra.rig_addr = crate::rig::tests::radio("0").0;
    until(&mut app, &|a| a.radio_reading().is_some());
    assert!(app.home.is_none() && app.rig_doubt.is_none() && !app.doubt_jump);
    assert_eq!(sets.lock().unwrap().len(), 1);
}

/// FUNC2.14: the radio itself says that the operator transmits: at the station of the jump the way back stays, elsewhere it ends.
#[test]
fn the_way_back_ends_when_the_radio_transmits_at_a_new_place() {
    use std::time::{Duration, Instant};
    let mut app = app_in("home-tx", Settings::default());
    app.extra.workspace = crate::workspace::Workspace::Contest.as_str().into();
    app.extra.rig_source = "rigctld".into();
    app.extra.rig_addr = crate::rig::tests::radio("1").0;
    let ctx = egui::Context::default();
    let end = Instant::now() + Duration::from_secs(4);
    while app.radio_reading().is_none() && Instant::now() < end {
        app.sync_rig(&ctx);
        std::thread::sleep(Duration::from_millis(10));
    }
    let r = app.radio_reading().unwrap();
    assert_eq!(
        (r.state.ptt, r.state.freq_hz as u64),
        (Some(true), 7_030_000)
    );
    app.note_jump(7_025_000.0, 7_030_000.0);
    app.sync_rig(&ctx);
    assert!(app.home.is_some(), "the station is called");
    // the radio gives 7030 kHz while it transmits: with the last reception at the station that is split operation
    (
        app.home.as_mut().unwrap().to_hz,
        app.home.as_mut().unwrap().rx_hz,
    ) = (7_058_000.0, 7_058_000.0);
    app.sync_rig(&ctx);
    assert!(app.home.is_some(), "split");
    // it listened elsewhere: not while a tuning waits
    app.home.as_mut().unwrap().rx_hz = 7_030_000.0;
    app.rig_pending = Some(crate::rig::PendingTune {
        id: 99,
        plan: crate::rig::TunePlan {
            target_hz: 7_058_000.0,
            shift_audio_hz: 0.0,
        },
        since: Instant::now(),
        from_hz: 7_030_000.0,
        kind: crate::rig::TuneKind::Here,
    });
    app.sync_rig(&ctx);
    assert!(app.home.is_some(), "a tuning waits");
    app.rig_pending = None;
    app.sync_rig(&ctx);
    assert!(app.home.is_none());
}

#[test]
fn the_callers_are_read_in_the_dx_area_only_and_only_when_switched_on() {
    let mut app = app_in("dx-listen", Settings::default());
    assert!(!app.extra.dx_listen, "off by default");
    for (area, on, want) in [
        ("dx", false, false),
        ("dx", true, true),
        ("contest", true, false),
        ("learn", true, false),
    ] {
        app.extra.workspace = area.into();
        app.extra.dx_listen = on;
        assert_eq!(app.pileup_wanted(), want, "{area:?} {on}");
    }
    app.decoder_by_mode = [DecoderChoice::NeuralSmall; 2];
    app.model = Some(PathBuf::from("models/cw-v1-s-v7"));
    app.mode = crate::settings::ModeChoice::Single;
    assert!(app.pileup_possible());
    app.mode = crate::settings::ModeChoice::Multi;
    assert!(!app.pileup_possible());
}

/// A stretch of 40 m of 60 kHz with signals at some places, listened to for `seconds`.
fn quiet_band(seconds: usize, signals_hz: &[f64]) -> crate::ears::Quiet {
    let (first, col) = (7_000_000.0, 40.0);
    let mut q = cw_lang::cqplace::QuietPlaces::new(first, col, 1500);
    let mut row = vec![0.0f32; 1500];
    for hz in signals_hz {
        row[((hz - first) / col).round() as usize] = 25.0;
    }
    for _ in 0..seconds {
        q.push_row(1.0, &row);
    }
    (std::sync::Arc::new(q), std::time::Instant::now())
}

struct CqBench {
    app: CwApp,
    ctx: egui::Context,
    radio: crate::rig::tests::Radio,
    /// The receiver goes on: its last row is always a new one.
    hears: bool,
}

impl CqBench {
    /// A ragchew operator with a radio that may be tuned and a receiver that has listened to the band.
    fn new(dir: &str, ptt: &'static str) -> CqBench {
        let radio = crate::rig::tests::radio(ptt);
        let mut settings = Settings::default();
        settings.switch_workspace(crate::workspace::Workspace::Ragchew);
        let mut app = app_in(dir, settings);
        app.extra.rig_source = "rigctld".into();
        app.extra.rig_addr = radio.0.clone();
        app.extra.rig_tune = true;
        app.extra.sdr.ears_ppm = Some(0.0);
        let mut cfg = Settings::default().to_engine_config(8000);
        cfg.decoder = DecoderKind::Classic;
        let silence = Box::new(crate::demo::DemoSource::with_rate(
            vec![0.0; 80_000],
            1.0,
            8000,
        ));
        app.worker = Some(Worker::spawn(cfg, silence).unwrap().0);
        app.test_live = true;
        app.ears.view.quiet = Some(quiet_band(300, &[7_003_000.0, 7_030_000.0]));
        let ctx = egui::Context::default();
        crate::glyphs::install(&ctx);
        let mut b = CqBench {
            app,
            ctx,
            radio,
            hears: true,
        };
        b.until(|a| a.radio_reading().is_some());
        b
    }

    fn frame(&mut self, events: Vec<egui::Event>) {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1366.0, 900.0),
            )),
            events,
            ..Default::default()
        };
        let app = &mut self.app;
        if let (true, Some(q)) = (self.hears, &mut app.ears.view.quiet) {
            q.1 = std::time::Instant::now();
        }
        let mut out = self.ctx.run_ui(input, |ui| {
            app.handle_shortcuts(ui.ctx());
            app.sync_rig(ui.ctx());
            app.main_layout(ui, app.effective_decoder());
        });
        out.textures_delta.clear();
    }

    fn key(&mut self, key: egui::Key) {
        self.frame(vec![key_event(key, egui::Modifiers::NONE)]);
        self.release(key);
    }

    /// egui takes a second press without this for a held key.
    fn release(&mut self, key: egui::Key) {
        self.frame(vec![egui::Event::Key {
            key,
            physical_key: None,
            pressed: false,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }]);
    }

    fn until(&mut self, done: impl Fn(&CwApp) -> bool) {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(4);
        while !done(&self.app) && std::time::Instant::now() < end {
            self.frame(vec![]);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(done(&self.app), "{:?}", self.app.rig_note);
        self.frame(vec![]);
    }

    fn sent(&self) -> Vec<String> {
        self.radio.1.lock().unwrap().clone()
    }

    /// Opens the panel and lets the choice get old enough.
    fn open(&mut self) {
        self.key(egui::Key::Q);
        self.frame(vec![]);
        assert!(self.app.cq.open && self.app.cq.drawn);
        std::thread::sleep(std::time::Duration::from_millis(550));
        self.frame(vec![]);
    }
}

/// FUNC8.4: a place that is chosen on the card comes into the zoomed picture of the band, one that is seen moves nothing; in the zoomed picture a click in
/// a place chooses it and listens at the pointer, in the picture of the whole band it only chooses.
#[test]
fn a_quiet_place_is_shown_and_heard_in_the_zoomed_picture() {
    use crate::wf_zoom::Zoomable;
    use cw_engine::zoom::View;
    let mut b = CqBench::new("cq-zoom", "0");
    b.app.worker = None;
    b.app.test_live = false;
    let center = 7_030_000.0;
    b.app.band_ui.stopped = true;
    b.app.band_ui.center_hz = center;
    for _ in 0..3 {
        let row = cw_iq::live::WaterRow {
            t_s: 0.0,
            center_hz: Some(center),
            db: vec![-90.0; 2048],
            bins: None,
        };
        let w = 96_000.0 / 2048.0;
        b.app.band_ui.picture.push(row, (-48_000.0 + 0.5 * w, w));
    }
    b.app.band_ui.keep_view();
    b.open();
    let places: Vec<f64> = b.app.cq_marks().iter().map(|m| m.0 - center).collect();
    assert!(places.len() > 1, "{places:?}");
    b.app.band_ui.show(View {
        lo: places[0] - 500.0,
        hi: places[0] + 500.0,
    });
    let near = b.app.band_ui.seen();
    b.frame(vec![]);
    assert_eq!(b.app.band_ui.seen(), near, "the choice of the program");
    for k in 1..=places.len() {
        b.key(egui::Key::ArrowDown);
        let sel = b.app.cq.sel_hz().unwrap() - center;
        assert!((sel - places[k % places.len()]).abs() < 1.0);
        let v = b.app.band_ui.seen();
        assert!(v.lo <= sel - 399.0 && v.hi >= sel + 399.0, "{v:?} {sel}");
        assert!((v.width() - 1000.0).abs() < 1e-6);
    }
    // the first one again, off the middle: it is seen, so nothing moves
    let off = View {
        lo: places[0] - 300.0,
        hi: places[0] + 700.0,
    };
    b.key(egui::Key::ArrowUp);
    b.app.band_ui.show(off);
    b.key(egui::Key::ArrowDown);
    assert_eq!(b.app.band_ui.seen(), off);

    // the picture alone in a window of 1000 points
    let picture = |b: &mut CqBench, time: f64, events: Vec<egui::Event>| -> Vec<String> {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1000.0, 344.0),
            )),
            time: Some(time),
            events,
            ..Default::default()
        };
        let mut out = b.ctx.run_ui(input, |ui| b.app.band_picture_ui(ui));
        out.textures_delta.clear();
        let text = |s: &egui::epaint::ClippedShape| match &s.shape {
            egui::Shape::Text(t) => Some(t.galley.text().to_string()),
            _ => None,
        };
        out.shapes.iter().filter_map(text).collect()
    };
    let words = b.app.cq_marks()[1].2.clone();
    let mut time = 100.0;
    for zoomed in [true, false] {
        let hz = places[1] + 100.0;
        b.app.cq_select(places[0] + center);
        b.app.band_ui.asked = None;
        match zoomed {
            true => b.app.band_ui.show(View {
                lo: places[1] - 400.0,
                hi: places[1] + 600.0,
            }),
            false => b.app.band_ui.wf.zoom = None,
        }
        let seen = b.app.band_ui.seen();
        let at = egui::pos2(((hz - seen.lo) / seen.width() * 1000.0) as f32, 200.0);
        let mut texts = Vec::new();
        for i in 0..5 {
            time += 0.7;
            let moved = (i == 0).then_some(egui::Event::PointerMoved(at));
            texts = picture(&mut b, time, moved.into_iter().collect());
        }
        let tip = texts
            .iter()
            .find(|t| t.contains(&words))
            .expect("a tooltip");
        assert_eq!(tip.starts_with(&words), !zoomed, "{tip}");
        for pressed in [true, false] {
            time += 0.05;
            let button = egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            picture(&mut b, time, vec![button]);
        }
        assert!((b.app.cq.sel_hz().unwrap() - center - places[1]).abs() < 1.0);
        let asked = b.app.band_ui.asked;
        assert_eq!(asked.is_some_and(|f| (f - hz).abs() < 1.0), zoomed);
        assert_eq!(asked.is_some(), zoomed);
        assert_eq!(b.app.band_ui.seen(), seen);
    }
}

/// FUNC4.3: one press of Enter in the panel is one command, a held key none, and the way back is there also outside the Contest area.
#[test]
fn enter_in_the_panel_of_quiet_places_tunes_the_radio_once() {
    use crate::cqplace_ui::CqView;
    use egui::{Key, Modifiers};
    let ctrl = Modifiers::CTRL | Modifiers::COMMAND;
    let mut b = CqBench::new("cq-enter", "0");
    b.key(Key::Enter);
    assert!(b.app.rig_pending.is_none(), "the panel is closed");
    b.key(Key::Q);
    b.frame(vec![]);
    assert_eq!(b.app.cq_view(), CqView::List);
    // the list is a moment old; the key stays down, which is no second press
    b.frame(vec![key_event(Key::Enter, Modifiers::NONE)]);
    assert!(b.app.rig_pending.is_none());
    assert_eq!(b.app.rig_note.take().unwrap().0, txt().cq_changed);
    std::thread::sleep(std::time::Duration::from_millis(550));
    b.frame(vec![key_event(Key::Enter, Modifiers::NONE)]);
    assert!(b.app.rig_pending.is_none(), "a held key");
    b.release(Key::Enter);
    b.frame(vec![key_event(Key::Enter, ctrl)]);
    assert!(b.app.rig_pending.is_none(), "another key");
    b.release(Key::Enter);
    b.app.rig_note = None;
    let first = b.app.cq.sel_hz().unwrap();
    b.key(Key::ArrowDown);
    let second = b.app.cq.sel_hz().unwrap();
    assert!((first - second).abs() > 500.0);
    // the choice of the operator needs no wait
    b.key(Key::Enter);
    b.key(Key::Enter);
    assert!(b.app.rig_pending.is_some(), "{:?}", b.app.rig_note);
    b.until(|a| a.rig_pending.is_none());
    let sent = b.sent();
    assert_eq!(sent.len(), 1, "{sent:?}");
    let to: f64 = sent[0][2..].parse().unwrap();
    assert!((to - second).abs() <= 50.0, "{to} {second}");
    assert!((to - 7_030_000.0).abs() > 400.0 && to < 7_040_000.0);
    assert!(matches!(b.app.cq_view(), CqView::Tuned(f) if (f - to).abs() < 1.0));
    b.until(|a| {
        a.radio_reading()
            .is_some_and(|r| (r.state.freq_hz - to).abs() < 1.0)
    });
    b.key(Key::Enter);
    assert_eq!(b.sent().len(), 1, "nothing is chosen any more");
    // the way back
    assert!(b.app.cq.back_shown);
    std::thread::sleep(std::time::Duration::from_millis(550));
    b.app.rig_asked = None;
    b.frame(vec![key_event(Key::R, ctrl)]);
    b.release(Key::R);
    b.until(|a| a.rig_pending.is_none());
    assert_eq!(b.sent()[1..], ["F 7030000"], "{:?}", b.app.rig_note);
    assert_eq!(b.app.cq_view(), CqView::List);
    // one Esc does one thing: a banner of an error goes first
    if !b.app.visible_errors().is_empty() {
        b.key(Key::Escape);
        assert!(b.app.cq.open);
    }
    b.key(Key::Escape);
    b.frame(vec![]);
    assert!(!b.app.cq.open && !b.app.cq.drawn);
    // closed, the panel shows no way back and the key does nothing
    b.app.note_jump(7_025_000.0, 7_030_000.0);
    b.app.rig_asked = None;
    b.frame(vec![key_event(Key::R, ctrl)]);
    b.frame(vec![]);
    assert_eq!(b.sent().len(), 2);
}

/// FUNC4.3: what stops `Ctrl+Enter` stops the panel too, and a click on its button is the key.
#[test]
fn the_panel_of_quiet_places_refuses_like_the_next_station() {
    use egui::Key;
    let mut b = CqBench::new("cq-refuse", "1");
    b.open();
    b.key(Key::Enter);
    let note = |b: &mut CqBench| b.app.rig_note.take().map(|n| n.0);
    assert_eq!(note(&mut b).as_deref(), Some(txt().rig_refuse_tx));
    let mut b = CqBench::new("cq-refuse2", "0");
    b.open();
    b.app.extra.rig_tune = false;
    b.key(Key::Enter);
    assert_eq!(note(&mut b).as_deref(), Some(txt().rig_refuse_off));
    b.app.extra.rig_tune = true;
    // the radio went to another band
    *b.radio.2.lock().unwrap() = 14_030_000;
    b.until(|a| a.radio_reading().unwrap().state.freq_hz > 14e6);
    std::thread::sleep(std::time::Duration::from_millis(550));
    b.frame(vec![]);
    b.key(Key::Enter);
    assert_eq!(note(&mut b).as_deref(), Some(txt().cq_refuse_band));
    *b.radio.2.lock().unwrap() = 7_030_000;
    b.until(|a| a.radio_reading().unwrap().state.freq_hz < 14e6);
    // a field that is being typed in keeps its keys: Q opens nothing there (the shortcuts ask `editing`), here a click on another place
    // than the button names nothing
    b.app.cq.clicked = Some((7_001_000.0, std::time::Instant::now()));
    b.frame(vec![]);
    assert!(b.app.rig_pending.is_none());
    let hz = b.app.cq.sel_hz().unwrap();
    std::thread::sleep(std::time::Duration::from_millis(550));
    b.app.cq.clicked = Some((hz, std::time::Instant::now()));
    b.frame(vec![]);
    assert!(b.app.rig_pending.is_some(), "{:?}", b.app.rig_note);
    b.until(|a| a.rig_pending.is_none());
    assert_eq!(b.sent().len(), 1);
}

/// FUNC4.3: the panel says what it knows: too short, no place, no segment, the frequency of the radio, a file.
#[test]
fn the_panel_of_quiet_places_says_what_it_knows() {
    use crate::cqplace_ui::CqView;
    use egui::Key;
    let mut b = CqBench::new("cq-views", "0");
    b.app.ears.view.quiet = Some(quiet_band(45, &[]));
    b.key(Key::Q);
    b.frame(vec![]);
    assert_eq!(b.app.cq_view(), CqView::Early(45.0));
    let crowd: Vec<f64> = (0..75).map(|i| 7_000_200.0 + 800.0 * i as f64).collect();
    b.app.ears.view.quiet = Some(quiet_band(200, &crowd));
    b.frame(vec![]);
    assert!(
        matches!(b.app.cq_view(), CqView::Crowd(..)),
        "{:?}",
        b.app.cq_view()
    );
    let mut ssb = cw_lang::cqplace::QuietPlaces::new(7_100_000.0, 40.0, 1000);
    (0..200).for_each(|_| ssb.push_row(1.0, &[0.0; 1000]));
    b.app.ears.view.quiet = Some((std::sync::Arc::new(ssb), std::time::Instant::now()));
    b.frame(vec![]);
    assert!(matches!(b.app.cq_view(), CqView::NoSegment(..)));
    b.app.ears.view.quiet = None;
    b.frame(vec![]);
    assert!(matches!(b.app.cq_view(), CqView::Here(_)));
    b.app.stop();
    assert_eq!(b.app.cq_view(), CqView::NotLive);
    // not in the Learn area
    b.app.extra.workspace = "learn".into();
    b.frame(vec![]);
    assert!(!b.app.cq.open);
    b.key(Key::Q);
    assert!(!b.app.cq.open);
}

/// FUNC4.3: a receiver that gives no rows any more has no list, however long its last averages stay in the view, and opening the panel anew
/// does not bring them back.
#[test]
fn the_list_of_a_receiver_that_fell_silent_goes_and_stays_away() {
    use crate::cqplace_ui::CqView;
    use egui::Key;
    let mut b = CqBench::new("cq-stale", "0");
    b.open();
    assert_eq!(b.app.cq_view(), CqView::List);
    b.hears = false;
    let old = std::time::Instant::now().checked_sub(std::time::Duration::from_secs(6));
    b.app.ears.view.quiet.as_mut().unwrap().1 = old.unwrap();
    for _ in 0..3 {
        b.frame(vec![]);
        assert_ne!(b.app.cq_view(), CqView::List);
        assert_eq!(b.app.cq.sel_hz(), None);
    }
    b.key(Key::Q);
    b.key(Key::Q);
    b.frame(vec![]);
    assert!(b.app.cq.open);
    assert_ne!(b.app.cq_view(), CqView::List);
}

/// FUNC4.3: the radio went to the place but its answer was lost: the panel still says so and has the way back.
#[test]
fn a_place_whose_tuning_was_not_confirmed_has_the_way_back() {
    use crate::cqplace_ui::CqView;
    let mut b = CqBench::new("cq-doubt", "0");
    b.open();
    let from = b.app.radio_reading().unwrap().state.freq_hz;
    let to = 7_012_000.0;
    b.app.rig_doubt = Some((from, std::time::Instant::now()));
    (b.app.doubt_jump, b.app.doubt_place) = (true, Some(to));
    *b.radio.2.lock().unwrap() = to as _;
    b.until(|a| a.rig_doubt.is_none());
    b.until(|a| a.cq.back_shown);
    assert!(matches!(b.app.cq_view(), CqView::Tuned(f) if (f - to).abs() < 1.0));
    // another radio knows nothing of it
    b.app.extra.rig_source = "none".into();
    b.frame(vec![]);
    assert_eq!(b.app.cq.tuned_hz, None);
}

/// FUNC4.3: Esc closes the panel and does nothing else, and the focus goes back to the button of the bar.
#[test]
fn esc_closes_the_panel_and_gives_the_focus_back() {
    use egui::Key;
    let mut b = CqBench::new("cq-esc", "0");
    b.open();
    b.key(Key::ArrowDown);
    for _ in 0..40 {
        if b.app.cq.focused_in() {
            break;
        }
        b.key(Key::Tab);
    }
    assert!(b.app.cq.focused_in());
    // the first Esc is for the banner that says that there is no model
    b.app.close_error_banner();
    b.key(Key::Escape);
    assert!(!b.app.cq.open);
    assert_eq!(b.ctx.memory(|m| m.focused()), b.app.cq.button);
}

/// FUNC4.3: the panel stands over the card of the next stations: `Ctrl+Enter` sends the radio to no station that is not seen, and `K` puts
/// none away.
#[test]
fn the_keys_of_a_covered_queue_do_nothing() {
    use egui::{Key, Modifiers};
    let mut b = CqBench::new("cq-over-queue", "0");
    b.app.switch_workspace(crate::workspace::Workspace::Contest);
    b.app.state.radar_on = true;
    b.frame(vec![]);
    assert!(b.app.queue_shown, "the card is on the screen");
    let ctrl = Modifiers {
        ctrl: true,
        ..Modifiers::COMMAND
    };
    let press = |b: &mut CqBench| {
        b.app.rig_note = None;
        b.frame(vec![key_event(Key::Enter, ctrl)]);
        b.release(Key::Enter);
        b.app.rig_note.take().map(|n| n.0)
    };
    assert_eq!(press(&mut b).as_deref(), Some(txt().rig_refuse_target));
    b.open();
    assert_eq!(press(&mut b).as_deref(), Some(txt().rig_refuse_hidden));
    assert!(b.app.rig_pending.is_none());
}

/// FUNC4.3: at the place the panel says whether it is still quiet there; the arrow and `Q` give the other places, and the way back stays.
#[test]
fn the_panel_goes_on_listening_at_the_place_and_a_key_shows_the_others() {
    use crate::cqplace_ui::CqView;
    use egui::Key;
    let mut b = CqBench::new("cq-more", "0");
    b.open();
    b.key(Key::Enter);
    b.until(|a| matches!(a.cq_view(), CqView::Tuned(_)));
    b.until(|a| a.cq.back_shown);
    b.key(Key::ArrowDown);
    b.frame(vec![]);
    assert_eq!(b.app.cq_view(), CqView::List);
    assert!(b.app.cq.back_shown, "the way back stays");
    b.key(Key::Q);
    b.key(Key::Q);
    b.frame(vec![]);
    assert_eq!(b.app.cq_view(), CqView::List);
}

/// FUNC7.5: a settings file that can be neither read nor renamed is not written over, neither by a change nor at the exit.
#[test]
fn an_unreadable_settings_file_that_cannot_be_set_aside_stays() {
    let dir = cw_testkit::temp_dir().join(format!("cw-app-held-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("s.json.bak/full")).unwrap(); // the rename to .bak fails
    let path = dir.join("s.json");
    std::fs::write(&path, b"\xff precious").unwrap();
    let mut app = CwApp::open(path.clone());
    let told = |a: &CwApp| {
        a.banner_errors()
            .iter()
            .any(|e| e.text == crate::strings::s().settings_held)
    };
    assert!(told(&app));
    app.toggle_run();
    app.wait_for_engine();
    app.stop();
    app.save_now();
    assert!(told(&app), "said, not kept in silence");
    assert_eq!(std::fs::read(&path).unwrap(), b"\xff precious");
    // once the file can be set aside, the settings are saved again
    std::fs::remove_dir_all(dir.join("s.json.bak")).unwrap();
    app.save_now();
    assert_eq!(
        std::fs::read(dir.join("s.json.bak")).unwrap(),
        b"\xff precious"
    );
    assert!(!told(&app) && app.settings_note.is_some());
    assert!(Settings::load_checked(&path).1.is_none() && path.exists());
    std::fs::remove_dir_all(&dir).ok();
}

/// T67.38a (finding 2): a station at 1100 Hz while the decoder listens at 600 Hz gets one line in the empty text area, after ten seconds, in the
/// one-signal view of CW only, and it goes with the first letter.
#[test]
fn a_clear_signal_at_another_tone_is_named_in_the_empty_text_area_only() {
    let mut app = app_in("elsewhere", Settings::default());
    app.mode = ModeChoice::Single;
    app.extra.rtty_enabled = false;
    let mut cfg = Settings::default().to_engine_config(8000);
    cfg.decoder = DecoderKind::Classic;
    let silence = Box::new(crate::demo::DemoSource::with_rate(
        vec![0.0; 800],
        1.0,
        8000,
    ));
    app.worker = Some(Worker::spawn(cfg, silence).unwrap().0);
    app.test_live = true;
    app.sent_freq_hz = 600.0;
    // the key goes down for 0.16 s and up for 0.13 s
    let keyed = |app: &mut CwApp, from: usize, to: usize| {
        for row in from..to {
            let mut power = vec![1e-6f32; 513];
            if row % 9 < 5 {
                power[180..=182].copy_from_slice(&[1e-3, 1e-2, 1e-3]);
            }
            app.state.apply(EngineEvent::Spectrum {
                time_s: (row as f64 + 0.5) * 0.032,
                power,
                sound: Vec::new(),
            });
        }
        app.state.stream_time_s = to as f64 * 0.032;
    };
    keyed(&mut app, 0, 250);
    assert_eq!(app.elsewhere_line(), None, "eight seconds");
    keyed(&mut app, 250, 420);
    let line = crate::strings::fill(txt().tone_elsewhere, &["1410"]);
    assert_eq!(app.elsewhere_line().as_deref(), Some(line.as_str()));
    let span = app.extra.wf_span.clone();
    app.extra.wf_span = "cw".into(); // 300 to 1200 Hz
    assert_eq!(app.elsewhere_line(), None, "not in the picture");
    app.extra.wf_span = "wide".into(); // to 2000 Hz
    assert_eq!(app.elsewhere_line().as_deref(), Some(line.as_str()));
    app.extra.wf_span = span;
    app.mode = ModeChoice::Multi;
    assert_eq!(app.elsewhere_line(), None, "every signal is decoded there");
    app.mode = ModeChoice::Single;
    app.extra.rtty_enabled = true;
    assert_eq!(app.elsewhere_line(), None, "RTTY");
    app.extra.rtty_enabled = false;
    // T67.46b: also with a file that plays
    app.test_live = false;
    assert_eq!(app.elsewhere_line().as_deref(), Some(line.as_str()));
    app.test_live = true;
    app.sent_freq_hz = 1410.0;
    assert_eq!(app.elsewhere_line(), None, "the operator clicked it");
    app.sent_freq_hz = 600.0;
    assert!(app.elsewhere_line().is_some());
    app.state.apply(EngineEvent::ChannelOpened {
        channel: 0,
        freq_hz: 600.0,
        time_s: 13.0,
    });
    let letter = cw_core::token::encode("E").unwrap()[0];
    app.state.apply(EngineEvent::Char {
        channel: 0,
        ch: cw_core::decoder::DecodedChar::new(letter, 13.4, 1.0),
    });
    assert_eq!(app.elsewhere_line(), None, "a letter came");
    keyed(&mut app, 420, 900);
    assert_eq!(app.elsewhere_line(), None, "the text stands there");
}

/// T67.46b (A6, A10): the empty text field says how to begin before the first start, and with a silent or too quiet input what to check, also in a small
/// window whose status bar hides it; with text there it says nothing.
#[test]
fn t6746b_the_empty_text_field_says_how_to_begin_and_that_no_sound_comes() {
    use crate::statusbar::SILENT_DBFS;
    let mut app = app_in("empty-text", Settings::default());
    assert_eq!(app.empty_text_line().as_deref(), Some(txt().tut_begin_text));
    app.mode = crate::settings::ModeChoice::Multi;
    assert_eq!(
        app.empty_text_line(),
        None,
        "many signals: nothing to click"
    );
    app.mode = crate::settings::ModeChoice::Single;
    let mut cfg = Settings::default().to_engine_config(8000);
    cfg.decoder = DecoderKind::Classic;
    let source = Box::new(crate::demo::DemoSource::with_rate(
        vec![0.0; 800],
        1.0,
        8000,
    ));
    app.worker = Some(Worker::spawn(cfg, source).unwrap().0);
    app.test_live = true;
    app.state.stream_time_s = 5.0;
    let at = |app: &mut CwApp, s: f64, dbfs: f32| {
        app.state.input_peak_dbfs = dbfs;
        app.level_clock.tick(s, true, dbfs);
        app.ui_time_s = s;
    };
    at(&mut app, 1.0, -20.0);
    assert_eq!(app.empty_text_line(), None, "it hears and waits");
    at(&mut app, 2.0, SILENT_DBFS);
    at(&mut app, 20.0, SILENT_DBFS);
    let silent = app.empty_text_line().unwrap_or_default();
    assert_eq!(silent.to_lowercase(), txt().level_silent.to_lowercase());
    assert!(silent.starts_with(char::is_uppercase), "{silent}");
    app.extra.rtty_enabled = true;
    assert_eq!(
        app.empty_text_line(),
        Some(silent),
        "RTTY hears nothing too"
    );
    assert!(app.empty_text_warns());
    app.extra.rtty_enabled = false;
    at(&mut app, 21.0, -20.0);
    assert_eq!(app.empty_text_line(), None, "the sound is back");
    // stopped after a start: how to begin is known
    app.worker = None;
    assert_eq!(app.empty_text_line(), None);
}

/// T67.38a (finding 5): no sound at all for five seconds: the place of the level says so and the speed is "--"; a file may be silent.
#[test]
fn an_input_without_any_sound_is_named_and_shows_no_speed() {
    use crate::statusbar::{level_place_text, LevelWord, SILENT_DBFS};
    let mut app = app_in("no-sound", Settings::default());
    let mut cfg = Settings::default().to_engine_config(8000);
    cfg.decoder = DecoderKind::Classic;
    let silence = Box::new(crate::demo::DemoSource::with_rate(
        vec![0.0; 800],
        1.0,
        8000,
    ));
    app.worker = Some(Worker::spawn(cfg, silence).unwrap().0);
    app.test_live = true;
    app.state.apply(EngineEvent::ChannelOpened {
        channel: 0,
        freq_hz: 600.0,
        time_s: 0.0,
    });
    app.state.channels[0].wpm = Some(24.0);
    app.state.stream_time_s = 20.0;
    app.state.input_peak_dbfs = -20.0;
    app.level_clock.tick(10.0, true, -20.0);
    app.ui_time_s = 10.0;
    assert_eq!(app.current_wpm_text(), "24");
    app.state.input_peak_dbfs = SILENT_DBFS;
    app.level_clock.tick(14.9, true, SILENT_DBFS);
    app.ui_time_s = 14.9;
    assert_eq!(app.level_word_now(), None, "a moment of silence");
    assert_eq!(app.current_wpm_text(), "24");
    app.ui_time_s = 15.0;
    assert_eq!(app.level_word_now(), Some(LevelWord::Silent));
    assert_eq!(level_place_text(LevelWord::Silent), txt().level_silent);
    assert_eq!(app.current_wpm_text(), txt().no_wpm);
    // the sentence is read whole in the lowest window with the longest name of an input: it stands before all that is cut at the right
    app.source_rate = Some(48_000);
    app.input_name =
        "Microphone Array (Intel® Smart Sound Technology for Digital Microphones)".into();
    fn right_of(shape: &egui::Shape, text: &str) -> Option<f32> {
        match shape {
            egui::Shape::Text(t) if t.galley.text() == text => {
                Some(t.visual_bounding_rect().right())
            }
            egui::Shape::Vec(v) => v.iter().find_map(|s| right_of(s, text)),
            _ => None,
        }
    }
    for lang in crate::strings::Lang::ALL {
        crate::strings::with_lang(lang, || {
            let ctx = egui::Context::default();
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(900.0, 40.0),
                )),
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                app.status_bar(ui);
            });
            let seen = out.shapes.iter().find_map(|s| {
                let right = right_of(&s.shape, txt().level_silent)?;
                Some(right <= s.clip_rect.right())
            });
            assert_eq!(seen, Some(true), "{lang:?}");
            out.textures_delta.clear();
        });
    }
    app.test_live = false;
    assert_eq!(app.level_word_now(), None, "a file");
    assert_eq!(app.current_wpm_text(), "24");
}

/// T67.38a (finding 18): the card "Next stations" names an RTTY station by the tone of the Mark field, in both polarities; CW stays as it is.
#[test]
fn an_rtty_station_is_named_by_its_mark_as_in_the_field() {
    let mut app = app_in("rtty-mark-name", Settings::default());
    app.extra.rtty.center_hz = 2210.0;
    app.extra.rtty.shift_hz = 170.0;
    let mut bank = cw_lang::radar::RadarBoard::default();
    bank.on_opened(1, 2210.0, 0.0);
    let mut row = bank.rows(1.0, true).remove(0);
    row.mode = cw_lang::radar::RadarMode::Rtty;
    for (reverse, says) in [(false, "2125 Hz"), (true, "2295 Hz")] {
        app.extra.rtty.reverse = reverse;
        assert_eq!(app.station_place(&row), says);
        assert_eq!(says, format!("{:.0} Hz", app.extra.rtty.mark_hz()));
    }
    row.mode = cw_lang::radar::RadarMode::Cw;
    assert_eq!(app.station_place(&row), "2210 Hz");
}

#[test]
fn the_cards_and_the_alarms_have_the_callsigns_of_ordinary_traffic_where_the_decoder_has_them() {
    let mut app = app_in("active-calls", Settings::default());
    let dir = cw_testkit::temp_dir().join(format!("cw-app-active-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("data")).unwrap();
    std::fs::write(dir.join("data/MASTER.SCP"), "SP9ABC\nW1AW\n").unwrap();
    std::fs::write(dir.join("data/active-calls.txt"), "* 1\nK9XYZ 40\n").unwrap();
    (app.exe_dir, app.cwd) = (None, dir.clone());
    app.refresh_models();
    app.decoder_by_mode = [DecoderChoice::NeuralSmall; 2];
    app.model = Some(PathBuf::from("models/cw-v1-s-v7"));
    app.mode = ModeChoice::Single;
    app.extra.rtty_enabled = false;
    app.extra.context = true;
    let mut knows = |change: &dyn Fn(&mut CwApp)| {
        change(&mut app);
        app.sync_book();
        let book = app.scp_book.as_ref().unwrap();
        assert!(book.contains("SP9ABC"));
        book.contains("K9XYZ")
    };
    assert!(knows(&|a| a.extra.profile = ProfileChoice::General));
    assert!(!knows(&|a| a.extra.profile = ProfileChoice::Contest));
    assert!(!knows(&|a| a.extra.profile = ProfileChoice::Dx));
    assert!(knows(&|a| a.extra.profile = ProfileChoice::General));
    assert!(!knows(&|a| a.extra.rtty_enabled = true), "RTTY");
    assert!(knows(&|a| a.extra.rtty_enabled = false));
    assert!(!knows(&|a| a.model = None), "the classic decoder");
    assert!(knows(&|a| a.model = Some("models/cw-v1-s-v7".into())));
    assert!(!knows(&|a| a.extra.context = false), "no context");
    assert!(knows(&|a| a.extra.context = true));
    let many = cw_engine::ACTIVE_CALLS_FOR_MANY;
    assert_eq!(knows(&|a| a.mode = ModeChoice::Multi), many);
    // a file that is no such list: the book alone
    let list = dir.join("data/active-calls.txt");
    std::fs::write(&list, "* 1\nK9XYZ\n").unwrap();
    assert!(!knows(&|a| {
        a.mode = ModeChoice::Single;
        a.refresh_models();
        a.model = Some("models/cw-v1-s-v7".into());
    }));
    std::fs::remove_dir_all(&dir).ok();
}
