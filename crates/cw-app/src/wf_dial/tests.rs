//! The radio of then and of now on a stopped waterfall (FUNC8.5).

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::*;
use crate::rig::{Pace, RigLink};
use crate::settings_ui::Setting;
use crate::strings::s as txt;
use crate::wf_zoom::tests::{play, Bench};
use cw_rig::{DisplayKind, RigClient, RigError, RigMode};
use egui::{pos2, Event, Modifiers, PointerButton, Pos2};

/// A radio whose frequency the test turns and whose commands it keeps.
#[derive(Clone)]
struct Radio(Arc<Mutex<(RigState, Vec<f64>)>>);

impl RigClient for Radio {
    fn poll(&mut self) -> Result<RigState, RigError> {
        Ok(self.0.lock().expect("lock").0)
    }

    fn set_freq(&mut self, hz: f64) -> Result<(), RigError> {
        let mut r = self.0.lock().expect("lock");
        r.1.push(hz);
        r.0.freq_hz = hz;
        Ok(())
    }
}

impl Radio {
    fn turn(&self, b: &mut Bench, hz: f64) {
        self.0.lock().expect("lock").0.freq_hz = hz;
        let start = Instant::now();
        while b.app.rig_reading().map(|r| r.state.freq_hz) != Some(hz) {
            assert!(start.elapsed() < Duration::from_secs(10), "no reading");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn asked(&self) -> Vec<f64> {
        self.0.lock().expect("lock").1.clone()
    }
}

/// A radio on 7030.00 in `mode`, a station at 900 Hz heard for 70 s, then the radio goes to `to` and 10 s more are heard; the picture is stopped
/// and stepped back once, so that it ends before the radio moved.
fn scene(name: &str, mode: RigMode, to: f64) -> (Bench, Radio) {
    let mut b = Bench::new(name);
    let radio = Radio(Arc::new(Mutex::new((
        RigState {
            freq_hz: 7_030_000.0,
            mode,
            ptt: Some(false),
        },
        Vec::new(),
    ))));
    b.app.change(Setting::WfSpeed(8));
    b.app.extra.rig_source = "rigctld".into();
    b.app.extra.rig_tune = true;
    b.app.extra.rig_axis_rf = true;
    b.app.extra.wf_span = "wide".into();
    b.app.rig_for = Some(format!("rigctld {}", b.app.extra.rig_addr));
    b.app.rig = Some(RigLink::with_client(Box::new(radio.clone()), Pace::SERVER));
    radio.turn(&mut b, 7_030_000.0);
    // (a frame soon after the start, as in the program, where the rows come while it runs)
    play(&mut b.app, &[900.0], 1.0);
    b.app.follow_radio();
    play(&mut b.app, &[900.0], 69.0);
    b.app.follow_radio();
    radio.turn(&mut b, to);
    b.app.follow_radio();
    play(&mut b.app, &[900.0 + (7_030_000.0 - to) * sign(mode)], 10.0);
    b.app.freq_hz = 1500.0;
    b.frame(vec![]);
    b.app.back_step(1);
    b.frame(vec![]);
    assert!(b.app.past_end().is_some());
    (b, radio)
}

/// Stops the picture and steps back once, so that it ends before the radio of [`scene`] moved.
fn stop_before_the_turn(b: &mut Bench) {
    b.frame(vec![]);
    b.app.back_live();
    b.app.back_stop();
    b.app.back_step(1);
    b.frame(vec![]);
    assert!(b.app.dial_moved().is_some(), "the radio was elsewhere");
}

/// The lit bands of the tuning among the shapes of the last frame.
fn lit_bands(b: &Bench) -> usize {
    let lit = egui::Color32::from_white_alpha(30);
    b.shapes
        .iter()
        .filter(|s| matches!(&s.shape, egui::Shape::Rect(r) if r.fill == lit))
        .count()
}

/// How the tone moves when the radio's frequency falls.
fn sign(mode: RigMode) -> f64 {
    if mode == RigMode::CwR {
        -1.0
    } else {
        1.0
    }
}

/// The place of the picture where a click on the live picture tunes to about `hz`.
fn place_of(hz: f64) -> Pos2 {
    let mut b = Bench::new("dial-place");
    b.app.extra.wf_span = "wide".into();
    play(&mut b.app, &[700.0], 3.0);
    b.frame(vec![]);
    let mut at = |x: f32| {
        b.click(pos2(x, 150.0));
        b.frame(vec![]);
        b.app.freq_hz
    };
    let (low, high) = (at(150.0), at(450.0));
    pos2(150.0 + 300.0 * ((hz - low) / (high - low)) as f32, 150.0)
}

/// Right click at `at` and then the entry `label` of the menu.
fn menu(b: &mut Bench, at: Pos2, label: &str) {
    for pressed in [true, false] {
        b.frame(vec![
            Event::PointerMoved(at),
            Event::PointerButton {
                pos: at,
                button: PointerButton::Secondary,
                pressed,
                modifiers: Modifiers::NONE,
            },
        ]);
    }
    b.frame(vec![]);
    let found = b.texts(label);
    let item = found.iter().find(|(t, _)| t == label).expect("the entry");
    b.click(item.1.center());
    b.frame(vec![]);
}

#[test]
fn the_axis_and_a_click_use_the_radio_of_that_time() {
    let at = place_of(900.0);
    for (mode, to) in [(RigMode::Cw, 7_030_200.0), (RigMode::CwR, 7_029_800.0)] {
        let (mut b, _radio) = scene("dial-click", mode, to);
        let then = |hz: f64| 7_030_000.0 + sign(mode) * (hz - 600.0);
        for hz in [300.0, 900.0, 2000.0] {
            let rf = b.app.rig_axis_hz(hz).expect("the axis");
            assert!((rf - then(hz)).abs() < 1e-6, "{mode:?} {hz} {rf}");
        }
        let now = b.app.tone_now(900.0).expect("mapped");
        assert!((now - 700.0).abs() < 1e-6, "{mode:?} {now}");
        assert_eq!(b.app.past_target(), None, "no line at the wrong place");
        // nor the lit band of the tuning, nor the two tones of RTTY
        for horizontal in [false, true] {
            b.app.extra.wf_orient = if horizontal { "horizontal" } else { "" }.into();
            b.app.freq_hz = 700.0;
            b.frame(vec![]);
            assert_eq!(lit_bands(&b), 0, "horizontal {horizontal}");
            // (RTTY switched on brings the live picture back: stopped again with it on)
            b.app.extra.rtty_enabled = true;
            stop_before_the_turn(&mut b);
            let marks = b.texts("M ");
            assert!(marks.iter().all(|(t, _)| !t.ends_with(" Hz")), "{marks:?}");
            assert!(b.texts("S").iter().all(|(t, _)| t != "S"));
            b.app.extra.rtty_enabled = false;
            stop_before_the_turn(&mut b);
        }
        b.app.extra.wf_orient = String::new();
        b.app.freq_hz = 1500.0;
        b.frame(vec![]);
        b.click(at);
        b.frame(vec![]);
        assert!(b.app.past_end().is_none(), "back to the live picture");
        assert!(
            (b.app.freq_hz - 700.0).abs() <= 6.0,
            "{mode:?} {}",
            b.app.freq_hz
        );
        // the live axis is that of now
        let rf = b.app.rig_axis_hz(600.0).expect("the axis");
        assert!((rf - to).abs() < 1e-6, "{rf}");
    }
}

#[test]
fn tune_radio_here_goes_to_the_station_that_was_seen() {
    let at = place_of(900.0);
    // near, and so far that the tone of now is outside of the audio
    for to in [7_030_200.0, 7_033_000.0] {
        let (mut b, radio) = scene("dial-tune", RigMode::Cw, to);
        let was = b.app.freq_hz;
        let mark = txt().wf_back_then;
        if to > 7_032_000.0 {
            assert!(b.app.tone_now(900.0).expect("mapped") < 0.0);
            // a click finds no tone for it and says so, the tuning stays
            b.click(at);
            b.frame(vec![]);
            assert!((b.app.freq_hz - was).abs() < 1e-9);
            assert!(b.app.rtty_note_text().is_some(), "{mark}");
            assert!(radio.asked().is_empty());
            b.app.back_step(1);
            b.frame(vec![]);
        }
        menu(&mut b, at, txt().menu_tune_radio);
        let start = Instant::now();
        while radio.asked().is_empty() {
            assert!(start.elapsed() < Duration::from_secs(10), "not asked");
            std::thread::sleep(Duration::from_millis(20));
        }
        let asked = radio.asked()[0];
        assert!((asked - 7_030_300.0).abs() <= 20.0, "{to}: {asked}");
        assert!(b.app.past_end().is_none(), "back to the live picture");
    }
}

#[test]
fn a_refused_tuning_leaves_the_stopped_picture() {
    let at = place_of(900.0);
    let (mut b, radio) = scene("dial-refused", RigMode::Cw, 7_030_200.0);
    let end = b.app.past_end();
    radio.0.lock().expect("lock").0.ptt = Some(true);
    let start = Instant::now();
    while b.app.rig_reading().and_then(|r| r.state.ptt) != Some(true) {
        assert!(start.elapsed() < Duration::from_secs(10), "no reading");
        std::thread::sleep(Duration::from_millis(20));
    }
    menu(&mut b, at, txt().menu_tune_radio);
    assert_eq!(b.app.past_end(), end);
    assert!(radio.asked().is_empty());
}

#[test]
fn the_mark_says_where_the_radio_was_when_it_has_moved() {
    let (mut b, radio) = scene("dial-mark", RigMode::Cw, 7_030_200.0);
    let khz = crate::rig::khz_text(7_030_000.0);
    let then = crate::strings::fill(txt().wf_back_then, &[&khz]);
    assert!(!b.texts(&then).is_empty(), "{then}");
    // the radio is back where it was: nothing to say, and the line of the tuned tone is there
    radio.turn(&mut b, 7_030_000.0);
    b.app.follow_radio();
    b.frame(vec![]);
    assert!(b.texts(&then).is_empty());
    assert_eq!(b.app.tone_now(900.0), Some(900.0));
    assert!(b.app.past_target().is_some());
}

#[test]
fn without_a_radio_nothing_changes() {
    let mut b = Bench::new("dial-none");
    b.app.change(Setting::WfSpeed(8));
    play(&mut b.app, &[900.0], 60.0);
    b.frame(vec![]);
    b.app.back_step(1);
    b.frame(vec![]);
    assert_eq!(b.app.rig_axis_hz(900.0), None);
    for hz in [200.0, 901.25, 3999.0] {
        assert_eq!(b.app.tone_now(hz).map(f64::to_bits), Some(hz.to_bits()));
    }
    assert!(b.app.dial_moved().is_none() && b.app.past_target().is_some());
}

#[test]
fn set_the_sdr_here_goes_to_the_station_that_was_seen() {
    let mut app = crate::sdr_ui::tests::app_in("dial-sdr", crate::sdr_ui::tests::sdr_settings());
    app.start();
    app.wait_for_start();
    assert!(app.sdr.is_some(), "{:?}", app.ui_error);
    play(&mut app, &[900.0], 60.0);
    let dial = app.sdr.as_ref().expect("sdr").handle.dial_hz();
    // the dial was 200 Hz lower when this was heard
    let mut then = app.axis_now().expect("the reading of the dial");
    then.state.freq_hz -= 200.0;
    then.state.ptt = None;
    app.back_stop();
    app.wf_view.dial_log.clear();
    app.wf_view.dial_log.note(1, Some(then));
    let now = app.tone_now(900.0).expect("mapped");
    assert!((now - 700.0).abs() < 1e-6, "{now}");
    assert!(app.sdr_tune_here(now.round()));
    let to = app.extra.sdr.dial_hz;
    // the station: 300 Hz above the listening tone of then
    assert!((to - (dial - 200.0 + 300.0)).abs() < 1.0, "{dial} {to}");
}

#[test]
fn the_log_keeps_what_the_kept_sound_needs_and_at_most_so_much() {
    let conv = cw_rig::Convention {
        display: DisplayKind::Signal,
        pitch_hz: 600.0,
    };
    let reading = |hz: f64| {
        Some(AxisAt {
            state: RigState {
                freq_hz: hz,
                mode: RigMode::Cw,
                ptt: None,
            },
            conv,
        })
    };
    let mut log = DialLog::default();
    assert_eq!(log.at(5), None);
    let mut rng = cw_core::rng::Rng::from_seed(21);
    let mut all: Vec<(u64, f64)> = Vec::new();
    let mut row = 100;
    for i in 0..10_000 {
        row += 1 + rng.int_range(0, 3) as u64;
        let hz = 7_000_000.0 + f64::from(i);
        log.note(row, reading(hz));
        log.note(row + 1, reading(hz)); // (no change: not written)
        all.push((row, hz));
        assert!(log.entries.len() <= ENTRIES_MAX);
    }
    for back in 0..ROWS_KEPT {
        let r = row - back;
        let want = all.iter().rev().find(|e| e.0 <= r).map(|e| e.1);
        // (the oldest entries go when there are more than the most)
        if back < 4000 {
            assert_eq!(log.at(r).map(|a| a.state.freq_hz), want, "{r}");
        }
    }
    // few changes: entries older than the kept sound go, except the newest of them
    let mut log = DialLog::default();
    log.note(1, reading(1e6));
    log.note(2, reading(2e6));
    log.note(3 + ROWS_KEPT, reading(3e6));
    assert_eq!(log.entries.len(), 2);
    assert_eq!(log.at(3).map(|a| a.state.freq_hz), Some(2e6));
    // before the first entry: the first one; a new stream forgets
    assert_eq!(log.at(0).map(|a| a.state.freq_hz), Some(2e6));
    log.note(1, None);
    assert_eq!(log.entries.len(), 1);
    assert_eq!(log.at(1000), None);
}
