use super::*;
use crate::settings_ui::SettingsTab;
use cw_sdr::wait_for_ended_helpers;

/// A click waits for nothing: far below what the stand-in is held for (it is let go only later), far above a slow frame of a loaded computer.
const AT_ONCE: Duration = Duration::from_secs(20);

const CONNECTING: LinkState = LinkState::Connecting;

/// The window without the settings, on the stand-in, with a text of an earlier session.
fn window(name: &str, helper: &StandIn, band: bool) -> Window {
    // (a start asks for the list too)
    helper.let_answer();
    let mut w = Window::new(name, helper);
    w.app.settings_open = false;
    w.app.extra.sdr.use_sdr = true;
    if band {
        w.app.extra.sdr.mode = sdr::MODE_BAND.into();
        w.app.model = Some(
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../..")
                .join(cw_iq::trackdec::DEFAULT_MODEL_DIR),
        );
    }
    let (channel, freq_hz, time_s) = (7, 700.0, 0.0);
    w.app.apply_event(EngineEvent::ChannelOpened {
        channel,
        freq_hz,
        time_s,
    });
    for (i, token) in (cw_core::token::encode("CQ OLDTEXT").unwrap().into_iter()).enumerate() {
        let ch = cw_core::decoder::DecodedChar::new(token, 0.1 * i as f64, 0.9);
        w.app.apply_event(EngineEvent::Char { channel, ch });
    }
    w.frames(3);
    assert!(old_text(&w.app));
    w
}

fn old_text(app: &CwApp) -> bool {
    app.state
        .channels
        .iter()
        .any(|c| cw_core::decoder::chars_to_string(&c.chars).contains("OLDTEXT"))
}

fn runs(app: &CwApp) -> bool {
    app.sdr.is_some() || app.band.is_some()
}

/// Nothing of a start is in the window: no run, no words, the text as it was.
fn no_trace(w: &mut Window) {
    w.frames(3);
    let app = &w.app;
    assert!(app.opening.is_none() && !app.receiving() && !app.connecting());
    assert!(app.ui_error.is_none(), "{:?}", app.ui_error);
    assert!(app.sdr_ui.note.is_none() && old_text(app));
    assert!(w.at(link_text(CONNECTING)).is_none(), "{:?}", w.texts);
    assert!(w.at(txt().start).is_some() && w.at(txt().stop).is_none());
}

#[test]
fn a_click_on_start_does_not_wait_and_the_window_says_what_happens() {
    for band in [false, true] {
        let helper = StandIn::new(&format!("open-{band}"), two_devices());
        helper.hold("hello");
        let mut w = window(&format!("open-{band}"), &helper, band);
        let start = w.at(txt().start).unwrap();
        let t0 = Instant::now();
        w.click(txt().start);
        // the helper greets only after `let_go`: a click that waited would come back with a receiver or a failure
        assert!(w.app.opening.is_some() && !runs(&w.app));
        assert!(t0.elapsed() < AT_ONCE);
        w.frames(2);
        // Stop stands where Start was, the bar says that the receiver is being opened, the old text is there
        let stop = w.at(txt().stop).unwrap();
        assert!((stop.left() - start.left()).abs() < 1.0 && (stop.top() - start.top()).abs() < 1.0);
        assert!(w.at(link_text(CONNECTING)).is_some(), "{:?}", w.texts);
        assert!(w.at(txt().start).is_none() && old_text(&w.app));
        assert!(w.app.ui_error.is_none());
        wait_for("the helper did not start", || helper.count("started") == 1);
        w.frames(5);
        assert!(w.app.opening.is_some() && old_text(&w.app));
        helper.let_go("hello");
        w.until("the receiver did not open", |a| a.opening.is_none());
        assert!(runs(&w.app), "{:?}", w.app.ui_error);
        assert_eq!((w.app.band.is_some(), w.app.sdr.is_some()), (band, !band));
        assert!(w.at(txt().stop).is_some());
        if !band {
            assert!(!old_text(&w.app), "the text of the session before");
        }
        w.app.stop();
        wait_for("the helper did not end", || helper.gone());
    }
}

/// What a reception locks is locked from the click on, the rest of the settings is not.
#[test]
fn the_source_is_locked_from_the_click_on_and_nothing_else() {
    let helper = StandIn::new("lock", two_devices());
    helper.hold("hello");
    let mut w = window("lock", &helper, false);
    w.app.start();
    w.app.settings_open = true;
    w.app.settings_tab = SettingsTab::Sdr;
    w.frames(3);
    let before = w.app.extra.sdr.clone();
    for text in ["192", txt().refresh, txt().sdr_mode_band] {
        w.click(text);
        assert_eq!(w.app.extra.sdr, before, "{text}");
        assert!(w.app.sdr_ui.search.is_none() && w.app.opening.is_some());
    }
    // a change of the gain and of the dial in the meantime reaches the receiver
    w.app.extra.sdr.gain_db = Some(33.0);
    w.app.extra.sdr.dial_hz = 7_020_000.0;
    // the answer is taken with the settings closed too
    w.app.settings_open = false;
    w.frames(2);
    helper.let_go("hello");
    w.until("the receiver did not open", |a| a.opening.is_none());
    let run = w.app.sdr.as_ref().expect("a receiver");
    assert_eq!(run.handle.dial_hz(), 7_020_000.0);
    w.app.stop();
}

/// Stop, its key and a change of the source each give the start up, whether the helper has greeted or not.
#[test]
fn a_start_that_was_given_up_leaves_no_trace() {
    type End<'a> = &'a dyn Fn(&mut Window);
    let ends: [(&str, End); 4] = [
        ("stop", &|w| w.click(txt().stop)),
        ("key", &|w| w.app.toggle_run()),
        ("source", &|w| w.app.extra.sdr.use_sdr = false),
        ("rate", &|w| w.app.extra.sdr.rate = 192_000),
    ];
    for hold in ["hello", "open"] {
        for band in [false, true] {
            for (name, end) in &ends {
                let name = format!("given-{hold}-{band}-{name}");
                let helper = StandIn::new(&name, two_devices());
                helper.hold(hold);
                let mut w = window(&name, &helper, band);
                w.click(txt().start);
                w.frames(1);
                assert!(w.app.opening.is_some(), "{name}");
                wait_for("the helper did not start", || helper.count("started") == 1);
                let t0 = Instant::now();
                end(&mut w);
                w.frames(1);
                assert!(t0.elapsed() < AT_ONCE);
                no_trace(&mut w);
                helper.let_go(hold);
                wait_for("the helper did not end", || helper.gone());
                w.frames(5);
                no_trace(&mut w);
            }
        }
    }
}

#[test]
fn a_file_opened_during_the_start_ends_the_start() {
    let helper = StandIn::new("file", two_devices());
    helper.hold("hello");
    let mut w = window("file", &helper, false);
    w.app.start();
    wait_for("the helper did not start", || helper.count("started") == 1);
    // a file that does not open leaves the start alone, as it does a receiver that runs
    w.app.wav_path = "/nonexistent/sound.wav".into();
    w.app.start_file();
    w.app.wait_for_engine();
    assert!(w.app.opening.is_some() && w.app.ui_error.take().is_some());
    let wav = helper.0.join("silence.wav");
    cw_sim::wav::write_wav_i16(&wav, &vec![0.0; 160_000], 8000).unwrap();
    w.app.wav_path = wav.to_str().unwrap().into();
    w.app.start_file();
    w.app.wait_for_engine();
    assert!(w.app.opening.is_none() && w.app.worker.is_some());
    helper.let_go("hello");
    wait_for("the helper did not end", || helper.gone());
    w.frames(5);
    assert!(!runs(&w.app) && w.app.opening.is_none());
    assert!(
        w.app.worker.is_some() && !w.app.live_source(),
        "the file plays"
    );
    w.app.stop();
}

/// The end of the program does not wait for the helper either, and the helper does not outlive it for long.
#[test]
fn the_end_of_the_program_does_not_wait_for_the_start() {
    let helper = StandIn::new("exit", two_devices());
    helper.hold("hello");
    let mut w = window("exit", &helper, false);
    w.app.start();
    wait_for("the helper did not start", || helper.count("started") == 1);
    let t0 = Instant::now();
    eframe::App::on_exit(&mut w.app);
    drop(w);
    assert!(t0.elapsed() < AT_ONCE);
    helper.let_go("hello");
    wait_for("the helper did not end", || helper.gone());
}

/// Start, Stop, Start: the second start waits for the helper of the first, the window for neither.
#[test]
fn a_second_start_waits_for_the_first_helper_to_be_gone() {
    let helper = StandIn::new("twice", two_devices());
    helper.hold("hello");
    let mut w = window("twice", &helper, false);
    let click = |w: &mut Window, text| {
        w.click(text);
        // the bar is drawn before the click counts
        w.frames(1);
    };
    click(&mut w, txt().start);
    wait_for("the helper did not start", || helper.count("started") == 1);
    click(&mut w, txt().stop);
    assert!(w.app.opening.is_none());
    click(&mut w, txt().start);
    w.frames(5);
    assert!(w.app.opening.is_some() && old_text(&w.app));
    assert_eq!(helper.count("started"), 1, "two helpers at a time");
    helper.let_go("hello");
    w.until("the receiver did not open", |a| a.opening.is_none());
    assert!(w.app.sdr.is_some(), "{:?}", w.app.ui_error);
    assert_eq!((helper.count("started"), helper.count("overlap")), (2, 0));
    // and again after a receiver that ran
    click(&mut w, txt().stop);
    click(&mut w, txt().start);
    w.until("the receiver did not open", |a| a.opening.is_none());
    assert!(w.app.sdr.is_some(), "{:?}", w.app.ui_error);
    assert_eq!((helper.count("started"), helper.count("overlap")), (3, 0));
    w.app.stop();
}

#[test]
fn a_start_that_fails_is_said_in_the_banner() {
    for band in [false, true] {
        let name = format!("fails-{band}");
        let helper = StandIn::new(&name, two_devices());
        helper.hold("hello");
        helper.fault("list", "the driver is broken");
        let mut w = window(&name, &helper, band);
        w.click(txt().start);
        assert!(w.app.opening.is_some() && w.app.ui_error.is_none());
        helper.let_go("hello");
        w.until("no answer", |a| a.opening.is_none());
        let said = w.app.ui_error.clone().unwrap();
        assert!(said.contains("the driver is broken"), "{said}");
        assert!(!w.app.receiving() && old_text(&w.app));
        assert!(w.at(txt().start).is_some() && w.at(link_text(CONNECTING)).is_none());
        wait_for("the helper did not end", || helper.gone());
        // the next start works
        std::fs::copy(helper.0.join("good.bin"), helper.0.join("list.bin")).unwrap();
        w.click(txt().start);
        w.until("no answer", |a| a.opening.is_none());
        assert!(runs(&w.app) && w.app.ui_error.is_none());
        w.app.stop();
    }
}

/// The text of a banner over the window.
fn says(w: &Window, what: &str) -> bool {
    w.texts.iter().any(|(t, _)| t.contains(what))
}

/// A receiver that refuses its first opening (another program has it): no session begins, the banner names it with the words of its driver and
/// leads to its settings. It is not tried again, and the next Start works.
#[test]
fn a_receiver_that_refuses_its_first_opening_begins_no_session() {
    for band in [false, true] {
        let name = format!("refuses-{band}");
        let helper = StandIn::new(&name, two_devices());
        helper.fault("opened", "the receiver is in use");
        let mut w = window(&name, &helper, band);
        w.app.extra.sdr.label = "stand:B".into();
        w.click(txt().start);
        w.until("no answer", |a| a.opening.is_none());
        assert!(!w.app.receiving() && old_text(&w.app));
        assert!(w.at(txt().start).is_some() && w.at(txt().stop).is_none());
        let said = w.app.ui_error.clone().unwrap();
        assert!(said.contains("Stand-in B"), "{said}");
        assert!(said.contains("the receiver is in use"), "{said}");
        assert!(says(&w, &said) && !says(&w, txt().interface_error));
        wait_for("the helper did not end", || helper.gone());
        // longer than a lost receiver waits before it is opened again
        let t0 = Instant::now();
        while t0.elapsed() < Duration::from_millis(2500) {
            w.frame(Vec::new());
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(helper.count("started"), 1, "tried again");
        w.click(txt().sdr_settings_btn);
        assert!(w.app.settings_open && w.app.settings_tab == SettingsTab::Sdr);
        w.app.settings_open = false;
        w.frames(2);
        std::fs::copy(helper.0.join("good.bin"), helper.0.join("opened.bin")).unwrap();
        w.click(txt().start);
        w.until("no answer", |a| a.opening.is_none());
        assert!(runs(&w.app) && w.app.ui_error.is_none());
        w.app.stop();
    }
}

/// A receiver that ran and was lost is opened again and again, and the bars say so in place of the reception and its level. Stop, another source and
/// the end of the program do not wait for the helper that opens it, and the next start does: never two at a time.
#[test]
fn a_lost_receiver_is_said_and_what_ends_it_does_not_wait() {
    // (the helper is let go only after the end: one that waited would wait the ten seconds of a greeting)
    let soon = Duration::from_secs(6);
    for (what, band) in [
        ("stop", false),
        ("stop", true),
        ("file", false),
        ("file", true),
        ("exit", false),
        ("exit", true),
    ] {
        let name = format!("lost-{what}-{band}");
        let helper = StandIn::new(&name, two_devices());
        helper.gives_samples();
        let mut w = window(&name, &helper, band);
        w.click(txt().start);
        w.until("the receiver does not run", |a| {
            let link = |l| l == LinkState::Running || l == LinkState::NotResponding;
            a.sdr.as_ref().is_some_and(|r| link(r.status.link)) || a.band_ui.link.is_some_and(link)
        });
        assert!(runs(&w.app), "{:?}", w.app.ui_error);
        helper.hold("hello");
        helper.unplug();
        wait_for("not opened again", || helper.count("started") == 2);
        w.until("not said", |a| {
            matches!(
                a.link_lost(),
                Some(LinkState::Reconnecting | LinkState::Connecting)
            )
        });
        let link = link_text(w.app.link_lost().unwrap());
        assert!(w.at(link).is_some(), "{:?}", w.texts);
        let rx = crate::rxstate::rx_state(&w.app.rx_inputs());
        assert_eq!(rx, crate::rxstate::RxState::Waiting);
        assert_eq!(w.app.level_word_now(), None);
        assert_eq!(w.app.bar_running_text().unwrap().0, link);
        let t0 = Instant::now();
        match what {
            "stop" => w.click(txt().stop),
            "file" => {
                let wav = helper.0.join("silence.wav");
                cw_sim::wav::write_wav_i16(&wav, &vec![0.0; 16_000], 8000).unwrap();
                w.app.wav_path = wav.to_str().unwrap().into();
                w.app.start_file();
                w.app.wait_for_engine();
            }
            _ => eframe::App::on_exit(&mut w.app),
        }
        assert!(t0.elapsed() < soon, "{name}: {:?}", t0.elapsed());
        assert!(!runs(&w.app), "{name}");
        w.app.stop();
        if what == "stop" {
            w.frames(3);
            w.click(txt().start);
            w.frames(5);
            std::thread::sleep(Duration::from_millis(300));
            assert_eq!(helper.count("started"), 2, "two helpers at a time");
            helper.let_go("hello");
            w.until("the receiver did not open", |a| a.opening.is_none());
            assert!(runs(&w.app), "{:?}", w.app.ui_error);
            assert_eq!((helper.count("started"), helper.count("overlap")), (3, 0));
            w.app.stop();
        } else {
            helper.let_go("hello");
        }
        wait_for("the helper did not end", || helper.gone());
    }
}

/// A chosen receiver that the helper does not see is named, in the banner and on the line of the search; without a choice the old words stay.
#[test]
fn a_chosen_receiver_that_is_not_seen_is_named() {
    let nothing = Reply::List {
        devices: Vec::new(),
    };
    for (n, list) in [two_devices(), nothing].into_iter().enumerate() {
        let helper = StandIn::new(&format!("unseen-{n}"), list);
        let mut w = window(&format!("unseen-{n}"), &helper, false);
        w.app.extra.sdr.label = "stand:Z".into();
        // (settings of an older version have no name)
        for name in ["Radio Z", ""] {
            w.app.extra.sdr.name = name.into();
            w.click(txt().start);
            w.until("no answer", |a| a.opening.is_none());
            let shown = if name.is_empty() { "stand:Z" } else { name };
            let said = fill(txt().sdr_not_seen, &[shown]);
            assert_eq!(w.app.ui_error.as_deref(), Some(said.as_str()));
            assert!(says(&w, &said) && !says(&w, txt().interface_error));
            assert!(w.at(txt().sdr_settings_btn).is_some());
            assert!(w.at(txt().pick_input_btn).is_none());
        }
        if n == 0 {
            continue;
        }
        let search = |w: &mut Window| {
            w.app.settings_open = true;
            w.app.settings_tab = SettingsTab::Sdr;
            w.frames(3);
            w.click(txt().refresh);
            w.until_answered();
            w.app.sdr_ui.note.clone().unwrap()
        };
        assert_eq!(search(&mut w), fill(txt().sdr_not_seen, &["stand:Z"]));
        w.app.extra.sdr.label = String::new();
        assert_eq!(search(&mut w), txt().sdr_no_device);
        w.app.settings_open = false;
        w.frames(2);
        w.click(txt().start);
        w.until("no answer", |a| a.opening.is_none());
        assert_eq!(w.app.ui_error.as_deref(), Some(txt().sdr_no_device));
    }
}

/// While a receiver opens nothing in the window asks to press Start: not the empty text, the card of the radar, the spots, the first steps or the
/// strip of the last band table.
#[test]
fn nothing_asks_for_a_start_while_a_receiver_opens() {
    for band in [false, true] {
        with_lang(Lang::En, || {
            let name = format!("asks-{band}");
            let helper = StandIn::new(&name, two_devices());
            helper.hold("hello");
            let mut w = window(&name, &helper, band);
            w.app.state = w.app.fresh_state();
            w.app.extra.side_card = "exchange".into();
            w.app.extra.show_qso_notes = true;
            w.app.state.radar_on = true;
            w.app.extra.spots_enabled = true;
            w.app.extra.my_call = "N0CALL".into();
            w.size = egui::vec2(1366.0, 900.0);
            w.frames(5);
            assert!(w.at(txt().start).is_some() && says(&w, txt().radar_idle));
            w.click(txt().start);
            w.frames(3);
            assert!(w.app.connecting());
            let asks: Vec<_> = w
                .texts
                .iter()
                .filter(|(t, _)| t.contains("Start"))
                .collect();
            assert!(asks.is_empty(), "{asks:?}");
            assert!(says(&w, txt().sdr_opening), "{:?}", w.texts);
            let spots = w.app.spots_status_text().unwrap_or_default();
            assert!(!spots.contains("Start"), "{spots}");
            // the table of an earlier reception of the band
            w.app.band_ui.stopped = true;
            w.app.band_ui.stopped_at = Some(1_798_492_470.0);
            w.frames(3);
            let strip = fill(txt().band_stopped_opening, &["21:14 UTC"]);
            assert!(says(&w, &strip), "{:?}", w.texts);
            w.app.stop();
            w.frames(2);
            assert!(says(&w, &fill(txt().band_stopped, &["21:14 UTC"])));
            helper.let_go("hello");
        });
    }
}

/// A helper that starts and never greets: the start ends by itself, the helper with it, and the banner says what helps.
#[test]
fn a_helper_that_never_greets_is_ended_and_said() {
    for lang in [Lang::Pl, Lang::En, Lang::De] {
        with_lang(lang, || {
            let helper = StandIn::new("mute", two_devices());
            helper.hold("hello");
            let mut w = window("mute", &helper, false);
            w.app.sdr_ui.hello_wait = Some(Duration::from_millis(300));
            w.click(txt().start);
            w.until("the start did not end", |a| a.opening.is_none());
            let said = w.app.ui_error.clone().unwrap();
            let (before, _) = txt().sdr_helper_failed.split_once("{}").unwrap();
            assert!(said.starts_with(before), "{said}");
            assert!(said.contains("no greeting in 0.3 s"), "{said}");
            assert!(!runs(&w.app) && old_text(&w.app));
            wait_for("the helper lives", || helper.gone());
            // the search says the same on its line
            w.app.settings_open = true;
            w.app.settings_tab = SettingsTab::Sdr;
            w.frames(3);
            w.click(txt().refresh);
            w.until_answered();
            assert_eq!(w.app.sdr_ui.note.as_deref(), Some(said.as_str()));
        });
    }
}

/// The Demo needs no helper: the word for a receiver that is being opened does not flash up.
#[test]
fn the_demo_starts_without_the_word_connecting() {
    for band in [false, true] {
        let helper = StandIn::new(&format!("demo-{band}"), two_devices());
        let mut w = window(&format!("demo-{band}"), &helper, band);
        w.app.extra.sdr.device = sdr::DEMO.into();
        w.click(txt().start);
        let t0 = Instant::now();
        loop {
            w.frame(Vec::new());
            assert!(w.at(txt().stop).is_some(), "{:?}", w.texts);
            if w.app.opening.is_none() {
                break;
            }
            // (the word stands in the strip of a band that runs, before its first samples)
            assert!(w.at(link_text(CONNECTING)).is_none(), "{:?}", w.texts);
            assert!(t0.elapsed() < LONG);
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(runs(&w.app), "{:?}", w.app.ui_error);
        assert_eq!(helper.count("started"), 0);
        w.app.stop();
    }
}

/// What the search found stands on its line until a receiver is chosen or the tab is closed; the choice is the operator's.
#[test]
fn the_tab_says_what_the_search_found() {
    let helper = StandIn::new("found", two_devices());
    helper.let_answer();
    let mut w = Window::new("found", &helper);
    w.app.extra.sdr.use_sdr = false;
    w.app.extra.sdr.device = sdr::DEMO.into();
    w.frames(2);
    let found = |w: &Window| {
        let begin = fill(txt().sdr_found, &[""]);
        let line = w.texts.iter().find(|(t, _)| t.starts_with(&begin));
        line.map(|(t, _)| t.clone())
    };
    let chosen = w.app.extra.sdr.clone();
    let dial = w.at(txt().sdr_dial).unwrap();
    w.click(txt().refresh);
    w.until_answered();
    let said = found(&w).expect("the line");
    assert!(said.contains("Stand-in A, Stand-in B"), "{said}");
    assert!(said.contains(txt().sdr_found_pick) && said.contains(txt().sdr_src_sdr));
    assert_eq!(w.app.extra.sdr, chosen, "the search changed the choice");
    let moved = (w.at(txt().sdr_dial).unwrap().min - dial.min).length();
    assert!(moved < 0.5, "the line moves the tab by {moved}");
    w.frames(20);
    assert!(found(&w).is_some());
    // the tab is closed and opened again
    w.app.settings_tab = SettingsTab::Audio;
    w.frames(3);
    w.app.settings_tab = SettingsTab::Sdr;
    w.frames(3);
    assert!(found(&w).is_none());
    // the SDR is the source and its receiver is among those found: nothing to do
    w.app.extra.sdr.use_sdr = true;
    w.app.extra.sdr.device = sdr::HELPER.into();
    w.frames(3);
    w.click(txt().refresh);
    w.until_answered();
    let said = found(&w).expect("the line");
    assert!(!said.contains(txt().sdr_found_pick) && !said.contains(txt().sdr_src_sdr));
    // a choice takes away only the words for what is done: the source has to be set still
    w.app.extra.sdr.use_sdr = false;
    w.app.extra.sdr.device = sdr::DEMO.into();
    w.frames(2);
    assert!(found(&w).unwrap().contains(txt().sdr_found_pick));
    w.click(txt().sdr_demo);
    w.frames(2);
    w.click("Stand-in B");
    w.frames(2);
    assert_eq!(w.app.extra.sdr.label, "stand:B");
    let said = found(&w).expect("the line");
    assert!(!said.contains(txt().sdr_found_pick) && said.contains(txt().sdr_src_sdr));
    w.click(txt().sdr_src_sdr);
    w.frames(2);
    assert!(w.app.extra.sdr.use_sdr && found(&w).is_none());
}

/// The line is whole and in its place in every language, also with one receiver of a long name and where a scaled screen leaves few points.
#[test]
fn the_line_of_what_was_found_moves_nothing_in_any_language() {
    let helper = StandIn::new("found-still", two_devices());
    let line = |name: &str| DeviceLine {
        label: name.into(),
        name: name.into(),
    };
    let one = vec![line("SDRplay Dev0 RSP1A 2105012345 (USB 3.0)")];
    let many: Vec<DeviceLine> = (0..5)
        .map(|i| line(&format!("RTL-SDR Blog V4 0000000{i}")))
        .collect();
    for lang in Lang::ALL {
        with_lang(lang, || {
            let mut w = Window::new("found-still", &helper);
            w.app.extra.sdr.use_sdr = false;
            w.app.extra.sdr.device = sdr::DEMO.into();
            for size in [egui::vec2(1366.0, 768.0), egui::vec2(780.0, 439.0)] {
                w.size = size;
                w.app.sdr_ui.found = Found::No;
                w.frames(4);
                let place = |w: &Window| [w.at(txt().refresh), w.at(txt().sdr_dial)];
                let before = place(&w);
                for devices in [&one, &many] {
                    w.app.sdr_ui.devices = devices.clone();
                    w.app.sdr_ui.found = Found::New;
                    w.frames(4);
                    let begin = fill(txt().sdr_found, &[""]);
                    let said = w.texts.iter().find(|(t, _)| t.starts_with(&begin));
                    let said = &said.expect("the line").0;
                    assert!(!said.ends_with("(cut)"), "{lang:?} {size:?}: {said}");
                    // (a name that has no room keeps its start: the maker and the model)
                    let whole = said.contains("5012345 (USB 3.0)") || !said.contains('\u{2026}');
                    assert!(
                        whole || said.contains("SDRplay "),
                        "{lang:?} {size:?}: {said}"
                    );
                    assert!(said.contains(txt().sdr_src_sdr), "{lang:?}: {said}");
                    for (now, old) in place(&w).into_iter().zip(before) {
                        let (now, old) = (now.unwrap(), old.unwrap());
                        let moved = (now.min - old.min).length() + (now.max - old.max).length();
                        assert!(moved < 0.5, "{lang:?} {size:?}: {old:?} to {now:?}");
                    }
                }
            }
        });
    }
}

/// The helper of a start that nobody waits for is gone before the next one (T44.37's lock covers the whole life of a start).
#[test]
fn a_dropped_opening_ends_its_helper() {
    let helper = StandIn::new("dropped", two_devices());
    helper.let_answer();
    let mut settings = sdr_settings().sdr;
    settings.device = sdr::HELPER.into();
    settings.helper_path = helper.helper();
    let ask = || Ask {
        settings: settings.clone(),
        exe_dir: None,
        realtime: true,
        what: What::Receiver(Box::new(
            sdr_settings().to_engine_config(cw_sdr::rx::AUDIO_RATE),
        )),
        before: None,
        hello_wait: cw_sdr::REPLY_WAIT,
    };
    let o = Opening::start(ask());
    assert!(o.fits(&settings) && !o.band);
    let mut other = settings.clone();
    other.gain_db = Some(1.0);
    assert!(o.fits(&other), "the gain may change");
    other.device = sdr::DEMO.into();
    assert!(!o.fits(&other));
    // the receiver is open and nobody has taken it
    wait_for("the helper did not start", || helper.count("started") == 1);
    drop(o);
    assert!(matches!(
        Opening::start(ask()).wait(),
        Ok(Opened::Receiver(..))
    ));
    assert_eq!(helper.count("overlap"), 0);
    assert!(wait_for_ended_helpers(LONG));
    assert!(helper.gone());
}
