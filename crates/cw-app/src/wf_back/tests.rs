//! The stopped waterfall, driven by events (FUNC8.5).

use super::*;
use crate::settings_ui::Setting;
use crate::waterfall::WfHistory;
use crate::waterfall::{Style, COLS, ROWS};
use crate::wf_zoom::tests::{events_of, play, rows_of, Bench};
use cw_engine::zoom::View;
use egui::{pos2, Key, Modifiers, PointerButton};

const NONE: Modifiers = Modifiers::NONE;

/// A bench with `seconds` of a keyed tone at 700 Hz heard.
fn bench(name: &str, seconds: f64) -> Bench {
    let mut b = Bench::new(name);
    b.app.change(Setting::WfSpeed(8));
    play(&mut b.app, &[700.0], seconds);
    b.frame(vec![]);
    b
}

fn end(b: &Bench) -> Option<u64> {
    b.app.past_end()
}

fn newest(b: &Bench) -> u64 {
    b.app.state.waterfall.version()
}

/// A key of the window and the frame that shows what it did.
fn key(b: &mut Bench, k: Key) {
    b.press(k, NONE);
    b.frame(vec![]);
}

/// The mark and the button "Live" are on the screen together, or neither is.
fn marked(b: &Bench) -> bool {
    let plate = txt().wf_back_mark.split("{}").next().unwrap_or("");
    let mark = !b.texts(plate).is_empty();
    let live = b
        .texts(txt().wf_back_live)
        .iter()
        .any(|(t, _)| t == txt().wf_back_live);
    assert_eq!(mark, live, "the mark and the button go together");
    mark
}

fn press_live(b: &mut Bench) {
    let found = b.texts(txt().wf_back_live);
    let at = found
        .iter()
        .find(|(t, _)| t == txt().wf_back_live)
        .map(|(_, r)| r.center());
    b.click(at.expect("the button Live"));
    b.frame(vec![]);
}

/// The colours of the two pictures: the part of the channels that differ by more than one step, and the largest difference.
fn apart(a: &WfHistory, b: &WfHistory) -> (f64, u8) {
    let style = Style::of("aurora", 0);
    let (x, y) = (a.rgba(40.0, true, &style).2, b.rgba(40.0, true, &style).2);
    assert_eq!(x.len(), y.len());
    let diffs = x.iter().zip(&y).map(|(x, y)| x.abs_diff(*y));
    let over = diffs.clone().filter(|&d| d > 1).count();
    (over as f64 / x.len() as f64, diffs.max().unwrap_or(0))
}

#[test]
fn t_stops_the_picture_the_decoder_goes_on_and_t_returns() {
    let mut b = bench("back-t", 40.0);
    assert!(end(&b).is_none() && !marked(&b));
    key(&mut b, Key::T);
    let at = end(&b).expect("stopped");
    assert_eq!(at, newest(&b));
    assert!(marked(&b));
    assert_eq!(
        apart(&b.app.state.waterfall, b.app.seen_history()),
        (0.0, 0)
    );
    let standing = b.app.seen_history().clone();
    play(&mut b.app, &[900.0], 5.0);
    b.frame(vec![]);
    assert_eq!(end(&b), Some(at), "it stands");
    assert_eq!(apart(&standing, b.app.seen_history()), (0.0, 0));
    assert!(newest(&b) > at, "the live one goes on");
    let age = b.app.past_age_s().expect("an age");
    assert!((age - 5.0).abs() < 1.0, "{age}");
    key(&mut b, Key::T);
    assert!(end(&b).is_none() && !marked(&b));
    // and the key does nothing where there is nothing to stop
    let mut empty = Bench::new("back-empty");
    key(&mut empty, Key::T);
    assert!(end(&empty).is_none());
}

#[test]
fn a_drag_along_time_moves_the_picture_in_both_directions_and_tunes_nothing() {
    for horizontal in [false, true] {
        let mut b = bench("back-drag", 100.0);
        if horizontal {
            b.app.change(Setting::WfOrient("horizontal".into()));
        }
        b.app.wf_view.zoom = Some(View::new(600.0, 800.0));
        b.frame(vec![]);
        // towards the past: the vertical picture up, the horizontal one to the right
        let (from, towards_past, towards_now) = if horizontal {
            (pos2(400.0, 150.0), pos2(600.0, 160.0), pos2(200.0, 140.0))
        } else {
            (pos2(400.0, 160.0), pos2(410.0, 80.0), pos2(390.0, 240.0))
        };
        // towards the future in the live picture: nothing happens
        b.drag(from, towards_now);
        assert!(end(&b).is_none(), "{horizontal}");
        assert_eq!(b.app.shown_view(), View::new(600.0, 800.0));
        b.drag(from, towards_past);
        let first = end(&b).unwrap_or_else(|| panic!("{horizontal}: not moved"));
        assert!(
            first + 20 < newest(&b),
            "{horizontal}: {first} {}",
            newest(&b)
        );
        assert_eq!(
            b.app.shown_view(),
            View::new(600.0, 800.0),
            "the frequency stays"
        );
        assert!((b.app.freq_hz - 700.0).abs() < 1e-9, "tunes nothing");
        b.drag(from, towards_past);
        let second = end(&b).expect("still stopped");
        assert!(second < first);
        // back past the newest column: live
        for _ in 0..4 {
            b.drag(from, towards_now);
        }
        assert!(end(&b).is_none() && !marked(&b), "{horizontal}");
    }
}

#[test]
fn a_click_in_a_stopped_picture_tunes_and_returns_and_live_returns() {
    let mut b = bench("back-click", 60.0);
    b.app.back_step(1);
    b.frame(vec![]);
    assert!(end(&b).is_some());
    b.click(pos2(300.0, 150.0));
    b.frame(vec![]);
    assert!(end(&b).is_none(), "a click returns");
    assert!((b.app.freq_hz - 700.0).abs() > 1.0, "and tunes");
    b.app.back_step(1);
    b.frame(vec![]);
    press_live(&mut b);
    assert!(end(&b).is_none() && !marked(&b));
    // half of the shown columns a press, and "Later" at the newest is live
    b.app.back_step(1);
    let one = end(&b).expect("stopped");
    assert_eq!(newest(&b) - one, ROWS as u64 / 2);
    b.app.back_step(-1);
    assert!(end(&b).is_none());
}

#[test]
fn the_oldest_column_keeps_the_picture_full_and_a_short_past_does_not_move() {
    let mut b = bench("back-short", 10.0);
    b.app.back_step(1);
    assert!(
        end(&b).is_none(),
        "less than a picture heard: nothing to move to"
    );
    key(&mut b, Key::T);
    let at = end(&b).expect("T still stops it");
    b.app.back_step(1);
    assert_eq!(end(&b), Some(at));
    let mut long = bench("back-long", 80.0);
    for _ in 0..40 {
        long.app.back_step(1);
        long.frame(vec![]);
    }
    let h = long.app.seen_history();
    assert_eq!(h.columns(), ROWS, "full to the oldest");
    assert!(h.version() < newest(&long));
}

#[test]
fn esc_returns_only_when_nothing_else_takes_it() {
    let mut b = bench("back-esc", 40.0);
    key(&mut b, Key::T);
    b.app.magnify_toggle();
    b.app.close_error_banner();
    key(&mut b, Key::Escape);
    assert!(end(&b).is_some(), "the selection took it");
    assert!(!b.app.magnify.open);
    b.app.settings_open = true;
    key(&mut b, Key::Escape);
    assert!(end(&b).is_some(), "the settings took it");
    assert!(!b.app.settings_open);
    b.app.wf_panel_focus_in = true;
    key(&mut b, Key::Escape);
    assert!(end(&b).is_some(), "the panel of the picture took it");
    b.app.wf_panel_focus_in = false;
    key(&mut b, Key::Escape);
    assert!(end(&b).is_none(), "nothing else: live");
}

#[test]
fn it_returns_by_itself_where_the_stopped_picture_has_no_place() {
    type Do = fn(&mut Bench);
    let returns: [(&str, Do); 4] = [
        ("RTTY", |b| {
            b.app.extra.rtty_enabled = true;
            b.frame(vec![]);
        }),
        ("the small bar", |b| {
            let ctx = b.ctx.clone();
            b.app
                .set_window_mode(&ctx, crate::compact::WindowMode::Compact);
            // the next frame of the window: its keys come first
            b.press(Key::F2, NONE);
        }),
        ("the band mode", |b| {
            b.app.switch_workspace(crate::workspace::Workspace::Contest);
            b.app.band_ui.stopped = true;
            assert!(b.app.band_shown());
            key(b, Key::T);
        }),
        ("another picture from the source", |b| {
            b.app.state = b.app.fresh_state();
            b.frame(vec![]);
        }),
    ];
    for (what, f) in returns {
        let mut b = bench("back-auto", 40.0);
        key(&mut b, Key::T);
        assert!(end(&b).is_some(), "{what}");
        f(&mut b);
        assert!(end(&b).is_none(), "{what}");
    }
    // these keep it: speed, direction, zoom, look
    let mut b = bench("back-keep", 40.0);
    key(&mut b, Key::T);
    let at = end(&b);
    b.app.change(Setting::WfSpeed(16));
    b.app.change(Setting::WfOrient("horizontal".into()));
    b.app.zoom_step(1);
    b.app.change(Setting::WfAuto(false));
    b.frame(vec![]);
    assert_eq!(end(&b), at);
    assert!(marked(&b));
}

#[test]
fn the_band_picture_has_no_past() {
    use crate::wf_zoom::Zoomable;
    let b = Bench::new("back-band");
    assert!(b.app.has_past());
    assert!(!b.app.band_ui.has_past());
}

#[test]
fn what_belongs_to_now_is_not_on_a_stopped_picture() {
    let mut b = bench("back-hidden", 40.0);
    b.station(1, 700.0);
    b.station(2, 850.0);
    b.frame(vec![]);
    assert!(!b.texts("850 Hz").is_empty(), "the label of a station");
    assert!(!b.app.wf_reader_labels.is_empty());
    key(&mut b, Key::T);
    assert!(b.texts("850 Hz").is_empty(), "not on the stopped picture");
    assert!(b.app.wf_reader_labels.is_empty());
    assert!(b.app.wf_label_hits.is_empty());
    assert_eq!(
        b.app.past_target(),
        Some(700.0),
        "the line of the tuned tone stays"
    );
    key(&mut b, Key::T);
    assert!(!b.texts("850 Hz").is_empty());
}

/// C1: the columns made anew from the kept sound have the colours they had when they were live, with a change of the speed inside.
#[test]
fn past_columns_look_as_they_did_when_they_were_live() {
    let events = rows_of(&[700.0], 100.0);
    let mut b = Bench::new("back-c1");
    b.app.change(Setting::WfSpeed(8));
    let (first, rest) = events.split_at(events.len() / 2);
    let (early, late) = first.split_at(first.len() / 2);
    for ev in early {
        b.app.state.apply(ev.clone());
    }
    b.app.change(Setting::WfSpeed(12));
    for ev in late {
        b.app.state.apply(ev.clone());
    }
    let then = b.app.state.waterfall.clone();
    for ev in rest {
        b.app.state.apply(ev.clone());
    }
    b.frame(vec![]);
    b.app
        .back_from(newest(&b), (newest(&b) - then.version()) as i64);
    assert_eq!(end(&b), Some(then.version()));
    for _ in 0..500 {
        b.frame(vec![]);
    }
    let (over, most) = apart(&then, b.app.seen_history());
    assert!(over <= 0.001 && most <= 3, "{over} {most}");
}

/// C5: a tone switched on at a known time stands in the past at most one column off, and the mark's age matches the picture to a second.
#[test]
fn a_known_moment_stands_where_the_mark_says() {
    let cfg = cw_engine::EngineConfig {
        rtty: None,
        sample_rate: 8000,
        mode: cw_engine::Mode::Fixed { freq_hz: 600.0 },
        decoder: cw_engine::DecoderKind::Classic,
        afc: true,
        emit_spectrum: true,
        capture_features: false,
        context: None,
    };
    let mut engine = cw_engine::Engine::new(cfg).unwrap();
    let mut noise = cw_core::rng::Rng::from_seed(9);
    let at_s = 20.0;
    let sound: Vec<f32> = (0..(90 * 8000))
        .map(|i| {
            let t = f64::from(i) / 8000.0;
            let tone = if t >= at_s {
                0.2 * (std::f64::consts::TAU * 700.0 * t).sin()
            } else {
                0.0
            };
            (tone + 1e-4 * noise.normal()) as f32
        })
        .collect();
    let mut events = Vec::new();
    engine.push_audio(&sound, &mut events);
    let mut b = Bench::new("back-c5");
    b.app.change(Setting::WfSpeed(8));
    for ev in events {
        if matches!(ev, cw_engine::EngineEvent::Spectrum { .. }) {
            b.app.state.apply(ev);
        }
    }
    b.frame(vec![]);
    // 40 s back from the end of 90 s: the picture of 32 s holds the start
    for _ in 0..40 {
        if b.app.past_age_s().is_some_and(|a| a >= 55.0) {
            break;
        }
        b.app.back_from(end(&b).unwrap_or(newest(&b)), 16);
        b.frame(vec![]);
    }
    for _ in 0..200 {
        b.frame(vec![]);
    }
    let history = b.app.seen_history();
    let at = (cw_engine::waterfall::hz_to_frac(700.0) * COLS as f32) as usize;
    let level = |h: &WfHistory, age: usize| {
        let db = h.column(age).expect("a column").db;
        db[at - 2..=at + 2].iter().copied().fold(f32::MIN, f32::max)
    };
    let tone = level(&b.app.state.waterfall, 0);
    let loud: Vec<bool> = (0..history.columns())
        .map(|age| level(history, age) > tone - 6.0)
        .collect();
    let oldest_loud = loud.iter().rposition(|&l| l).expect("the tone is there");
    let seq = history.version() - oldest_loud as u64;
    let ends = b.app.state.waterfall.ends_s(seq).expect("its time");
    let column_s = history.column_s();
    assert!((ends - at_s).abs() <= 2.0 * column_s, "{ends} {column_s}");
    let age = b.app.past_age_s().expect("an age");
    let head = b
        .app
        .state
        .waterfall
        .ends_s(newest(&b) - 1)
        .expect("the newest");
    let edge = b
        .app
        .state
        .waterfall
        .ends_s(history.version())
        .expect("the edge");
    assert!((age - (head - edge)).abs() <= 1.0, "{age} {}", head - edge);
}

/// C6: after the return the picture is to the bit as in a program that never stopped.
#[test]
fn after_the_return_nothing_is_left_of_it() {
    let events = rows_of(&[700.0], 60.0);
    let mut both = [Bench::new("back-c6a"), Bench::new("back-c6b")];
    let (first, rest) = events.split_at(events.len() / 2);
    for b in &mut both {
        b.app.change(Setting::WfSpeed(8));
        b.app.wf_view.zoom = Some(View::new(600.0, 800.0));
        for ev in first {
            b.app.state.apply(ev.clone());
        }
        for _ in 0..100 {
            b.frame(vec![]);
        }
    }
    let [a, never] = &mut both;
    a.app.back_step(1);
    for _ in 0..50 {
        a.frame(vec![]);
    }
    for b in [&mut *a, &mut *never] {
        for ev in rest {
            b.app.state.apply(ev.clone());
        }
    }
    a.app.back_live();
    for _ in 0..200 {
        a.frame(vec![]);
        never.frame(vec![]);
    }
    let style = Style::of("aurora", 0);
    let picture = |b: &Bench| {
        let fine = b
            .app
            .state
            .zoomed
            .rgba(&b.app.state.waterfall, (40.0, true), &style, false);
        (b.app.state.waterfall.rgba(40.0, true, &style).2, fine.2)
    };
    assert!(picture(a) == picture(never));
}

/// C7: whatever is done, the newest column is on the edge exactly when there is neither a mark nor a button "Live".
#[test]
fn a_thousand_actions_never_leave_a_stopped_picture_unmarked() {
    let events = rows_of(&[700.0], 200.0);
    let mut b = Bench::new("back-c7");
    b.app.change(Setting::WfSpeed(16));
    let (mut fed, rest) = events.split_at(events.len() / 3);
    for ev in fed {
        b.app.state.apply(ev.clone());
    }
    fed = rest;
    let mut rng = cw_core::rng::Rng::from_seed(85);
    let mut stopped = 0;
    for step in 0..1000 {
        match rng.int_range(0, 16) {
            0 => b.press(Key::T, NONE),
            1 => b.press(Key::Escape, NONE),
            2 => b.app.back_step(1),
            3 => b.app.back_step(-1),
            4 => b.drag(pos2(300.0, 200.0), pos2(300.0, 80.0)),
            5 => b.drag(pos2(300.0, 80.0), pos2(300.0, 220.0)),
            6 => b.drag(pos2(200.0, 150.0), pos2(400.0, 160.0)),
            7 => b.click(pos2(100.0 + 7.0 * rng.int_range(0, 100) as f32, 120.0)),
            8 => {
                let to = if b.app.wf_horizontal() {
                    "vertical"
                } else {
                    "horizontal"
                };
                b.app.change(Setting::WfOrient(to.into()));
            }
            9 => b.app.zoom_step(if rng.f64() < 0.5 { 1 } else { -1 }),
            10 => b.app.extra.rtty_enabled = !b.app.extra.rtty_enabled,
            11 => {
                b.app.mode = if rng.f64() < 0.5 {
                    ModeChoice::Single
                } else {
                    ModeChoice::Multi
                }
            }
            12 => b.app.magnify.open = !b.app.magnify.open,
            13 => b
                .app
                .change(Setting::WfSpeed(1 + rng.int_range(0, 30) as u32)),
            14 => b.press(Key::ArrowUp, Modifiers::COMMAND),
            _ => {
                if rng.f64() < 0.05 {
                    b.app.state = b.app.fresh_state();
                } else {
                    b.button(pos2(10.0, 10.0), PointerButton::Secondary, false);
                }
            }
        }
        // rows go on coming
        let n = fed.len().min(5);
        let (now, later) = fed.split_at(n);
        for ev in now {
            b.app.state.apply(ev.clone());
        }
        fed = later;
        b.frame(vec![]);
        let behind = b.app.seen_history().version() != newest(&b);
        let shown = marked(&b);
        assert!(!behind || shown, "step {step}: behind without a mark");
        assert_eq!(shown, end(&b).is_some(), "step {step}");
        stopped += u32::from(shown);
    }
    assert!(
        stopped > 100,
        "the sequences must stop the picture: {stopped}"
    );
}

/// Far back, every column of the picture is made at last.
#[test]
fn a_stopped_picture_far_back_is_made_in_slices() {
    let mut b = bench("back-slices", 250.0);
    for _ in 0..30 {
        b.app.back_step(1);
    }
    for _ in 0..1000 {
        b.frame(vec![]);
    }
    let h = b.app.seen_history();
    assert_eq!(h.columns(), ROWS);
    assert!((0..ROWS).all(|age| h.column(age).is_some_and(|c| c.made)));
}

/// The age in the mark, the same texts as the page's (`tools/web/test-wf-back.mjs`).
#[test]
fn the_age_in_the_mark_reads_minutes_and_seconds() {
    for (age_s, text) in [
        (0.0, "0:00"),
        (84.2, "1:24"),
        (84.9, "1:25"),
        (600.0, "10:00"),
        (-1.0, "0:00"),
    ] {
        assert_eq!(crate::wf_back::clock(age_s), text, "{age_s}");
    }
}

/// "CQ TEST" and a pause, over and over, at 20 WPM.
fn morse(t: f64) -> bool {
    const UNITS: &str = "===.=.===.=...===.===.=.===.......===...=...=.=.=...===.......";
    UNITS.as_bytes()[(t / 0.06) as usize % UNITS.len()] == b'='
}

/// C2: the text read is the same whether the picture was stopped and moved on the way or not.
#[test]
fn stopping_and_moving_changes_no_text() {
    let events = events_of(&[700.0], 60.0, morse);
    let text = |moving: bool| {
        let mut b = Bench::new("back-c2");
        b.app.change(Setting::WfSpeed(31));
        for (i, ev) in events.iter().enumerate() {
            b.app.state.apply(ev.clone());
            if moving && i % 40 == 0 {
                match (i / 40) % 6 {
                    0 => b.app.back_stop(),
                    1 | 2 => b.app.back_step(1),
                    3 => b.app.back_step(-1),
                    4 => b.app.back_drag(true, 0.4),
                    _ => b.app.back_live(),
                }
                b.frame(vec![]);
            }
        }
        crate::transcript::paragraphs(&b.app.state.channels, None)
            .iter()
            .map(|p| format!("{p:?}"))
            .collect::<Vec<_>>()
    };
    let plain = text(false);
    assert!(!plain.is_empty(), "something was read");
    assert_eq!(plain, text(true));
}

/// C8: the letters of a stopped picture stand where the signal is: as on the live one, one column further for one column back, and none
/// past the newest edge.
#[test]
fn letters_stand_at_their_signal_on_a_stopped_picture() {
    let mut b = Bench::new("back-c8");
    b.app.extra.wf_orient = "horizontal".into();
    b.app.change(Setting::WfSpeed(8));
    b.app.state.letter_stamp = Some(cw_lang::wf_letters::Stamp::Start);
    for ev in events_of(&[700.0], 60.0, morse) {
        b.app.state.apply(ev);
    }
    b.frame(vec![]);
    // the letters are clipped to the picture, so their clip is its rect
    let letters = |b: &Bench| {
        let mut pic = egui::Rect::NOTHING;
        let mut at = Vec::new();
        for c in &b.shapes {
            if let egui::Shape::Text(t) = &c.shape {
                let text = t.galley.job.text.as_str();
                if !text.is_empty() && text.chars().all(|c| c.is_ascii_uppercase()) {
                    let middle = t.pos.x + t.galley.size().x / 2.0;
                    if c.clip_rect.contains(pos2(middle, c.clip_rect.center().y)) {
                        pic = c.clip_rect;
                        at.push((middle, t.pos.y));
                    }
                }
            }
        }
        at.sort_by(|a, b| a.0.total_cmp(&b.0));
        (at, pic)
    };
    let (live, pic) = letters(&b);
    assert!(live.len() > 3, "{}", live.len());
    let column = pic.width() / b.app.columns_across() as f32;
    b.app.back_stop();
    b.frame(vec![]);
    b.frame(vec![]);
    let (now, pic_now) = letters(&b);
    assert_eq!(pic_now, pic);
    for l in &now {
        assert!(
            live.iter().any(|k| (k.0 - l.0).abs() <= column),
            "{l:?} {live:?}"
        );
    }
    assert!(now.len() + 1 >= live.len(), "{} {}", now.len(), live.len());
    b.app.back_from(newest(&b), 32);
    for _ in 0..50 {
        b.frame(vec![]);
    }
    let (past, pic_past) = letters(&b);
    assert_eq!(pic_past, pic);
    assert!(past.len() > 3, "{}", past.len());
    for l in &past {
        assert!(l.0 <= pic.right() + column, "past the newest edge: {l:?}");
        let was = l.0 - 32.0 * column;
        assert!(
            was < pic.left() + 2.0 * column || live.iter().any(|k| (k.0 - was).abs() <= column),
            "{l:?} {column} {live:?}"
        );
    }
}

/// C1, the finer picture: its columns on a stopped picture are those of the live one to the bit.
#[test]
fn finer_columns_of_the_past_are_the_same_to_the_bit() {
    let events = events_of(&[700.0], 70.0, morse);
    let mut b = Bench::new("back-c1-zoom");
    b.app.change(Setting::WfSpeed(8));
    b.app.wf_view.zoom = Some(View::new(600.0, 800.0));
    let (first, rest) = events.split_at(events.len() * 5 / 7);
    for ev in first {
        b.app.state.apply(ev.clone());
    }
    for _ in 0..200 {
        b.frame(vec![]);
    }
    let then = newest(&b);
    let columns: Vec<(u64, Vec<f32>)> = (then - 200..=then)
        .filter_map(|seq| Some((seq, b.app.state.zoomed.made_column(seq)?.to_vec())))
        .collect();
    assert!(columns.len() > 150, "{}", columns.len());
    for ev in rest {
        b.app.state.apply(ev.clone());
    }
    b.frame(vec![]);
    b.app.back_from(newest(&b), (newest(&b) - then) as i64);
    for _ in 0..500 {
        b.frame(vec![]);
    }
    assert_eq!(end(&b), Some(then));
    for (seq, column) in &columns {
        assert_eq!(
            b.app.state.zoomed.made_column(*seq),
            Some(&column[..]),
            "column {seq}"
        );
    }
}

/// The numbers of `docs/results/func85-cofanie.md`:
/// `cargo test --release -p cw-app -- --ignored --nocapture what_going_back_costs`
#[test]
#[ignore = "a measurement: prints C1, C3, C4, C6 and the frame time"]
fn what_going_back_costs() {
    // four and a half minutes of a station with noise, silent from 100 to 130 s
    let key = |t: f64| !(100.0..130.0).contains(&t) && morse(t);
    let events = events_of(&[700.0, 850.0], 275.0, key);
    let per_s = events.len() as f64 / 275.0;

    // C1: pictures taken on the way (the speed changes at 120 s), made anew at the end
    // ("steps": the 256 entries of a colour scale themselves, a grey scale that shows the index)
    for theme in ["classic", "aurora", "steps"] {
        let mut b = Bench::new("measure-c1");
        b.app.change(Setting::WfSpeed(8));
        let mut taken = Vec::new();
        for (i, ev) in events.iter().enumerate() {
            let t = i as f64 / per_s;
            b.app.state.apply(ev.clone());
            if i == (120.0 * per_s) as usize {
                b.app.change(Setting::WfSpeed(12));
            }
            if t > 40.0 && i % (20.0 * per_s) as usize == 0 {
                taken.push(b.app.state.waterfall.clone());
            }
        }
        b.frame(vec![]);
        let (mut over, mut most, mut pictures, mut oldest) = (0.0, 0, 0, 0.0f64);
        for then in &taken {
            b.app
                .back_from(newest(&b), (newest(&b) - then.version()) as i64);
            for _ in 0..500 {
                b.frame(vec![]);
            }
            if end(&b) != Some(then.version()) {
                continue;
            }
            let mut style = Style::of(if theme == "steps" { "classic" } else { theme }, 0);
            if theme == "steps" {
                style.lut = crate::waterfall_look::lut_of(&[[0, 0, 0], [255, 255, 255]]);
            }
            let x = then.rgba(40.0, true, &style).2;
            let y = b.app.seen_history().rgba(40.0, true, &style).2;
            let diffs = x.iter().zip(&y).map(|(x, y)| x.abs_diff(*y));
            over += diffs.clone().filter(|&d| d > 1).count() as f64 / x.len() as f64;
            most = most.max(diffs.max().unwrap_or(0));
            pictures += 1;
            oldest = oldest.max(b.app.past_age_s().unwrap_or(0.0));
        }
        println!(
            "C1 {theme}: {pictures} pictures, the oldest ended {oldest:.0} s ago; points over 1 step: {:.4} %, largest {most}",
            100.0 * over / f64::from(pictures.max(1))
        );
    }

    // C4: how far the left edge reaches, and how long the whole picture takes there
    for speed in 1..=31u32 {
        let mut b = Bench::new("measure-c4");
        b.app.change(Setting::WfSpeed(speed));
        for ev in &events {
            b.app.state.apply(ev.clone());
        }
        b.frame(vec![]);
        let across = b.app.columns_across() as f64;
        b.app.back_from(newest(&b), i64::MAX / 2);
        let start = std::time::Instant::now();
        let (mut frames, mut longest) = (0, 0.0f64);
        let age = b.app.past_age_s().unwrap_or(0.0);
        while frames == 0 || b.app.follow_back(std::time::Instant::now()) {
            let t = std::time::Instant::now();
            b.frame(vec![]);
            longest = longest.max(t.elapsed().as_secs_f64() * 1e3);
            frames += 1;
        }
        let reach = age + across / f64::from(speed);
        println!(
            "C4 {speed} col/s: {across} across, left edge {reach:.0} s back; full in {frames} frames = {:.0} ms of frames, {:.1} ms of work, longest frame {longest:.1} ms",
            f64::from(frames) * 1000.0 / 60.0,
            start.elapsed().as_secs_f64() * 1e3
        );
    }

    // the frames of a drag against those of the live picture, both with rows coming
    for orient in ["vertical", "horizontal"] {
        for zoom in [false, true] {
            let mut b = Bench::new("measure-frame");
            b.app.change(Setting::WfSpeed(16));
            b.app.change(Setting::WfOrient(orient.into()));
            if zoom {
                b.app.wf_view.zoom = Some(View::new(600.0, 800.0));
            }
            let (first, rest) = events.split_at((200.0 * per_s) as usize);
            for ev in first {
                b.app.state.apply(ev.clone());
            }
            for _ in 0..200 {
                b.frame(vec![]);
            }
            let run = |b: &mut Bench, from: usize, drag: bool| {
                let mut ms = Vec::new();
                for k in 0..900usize {
                    if k % 2 == 0 {
                        b.app.state.apply(rest[from + k / 2].clone());
                    }
                    let t = std::time::Instant::now();
                    if drag {
                        // to the past and back again, three pictures far
                        let phase = (k % 300) as f64 / 150.0;
                        b.app
                            .back_drag(k == 0, 3.0 * (1.0 - (phase - 1.0).abs()) + 0.05);
                    }
                    b.frame(vec![]);
                    ms.push(t.elapsed().as_secs_f64() * 1e3);
                }
                ms.sort_by(f64::total_cmp);
                (ms[ms.len() / 2], ms[ms.len() * 99 / 100])
            };
            let live = run(&mut b, 0, false);
            let dragged = run(&mut b, 450, true);
            println!(
                "frame {orient} {}: live median {:.3} ms, p99 {:.3}; dragging median {:.3}, p99 {:.3}",
                if zoom { "zoomed" } else { "whole" },
                live.0,
                live.1,
                dragged.0,
                dragged.1
            );
            // C6: after the return, the frames until the finer columns are all there
            if zoom {
                b.app.back_from(newest(&b), 400);
                for _ in 0..100 {
                    b.frame(vec![]);
                }
                b.app.back_live();
                let mut frames = 0;
                loop {
                    b.frame(vec![]);
                    frames += 1;
                    let v = newest(&b);
                    if (v - 200..=v).all(|s| b.app.state.zoomed.made_column(s).is_some()) {
                        break;
                    }
                    if frames > 600 {
                        break;
                    }
                }
                println!("C6 {orient}: the finer columns are there after {frames} frames");
            }
        }
    }

    // C3: the bytes of what FUNC8.5 added
    let mut b = Bench::new("measure-c3");
    for ev in &events {
        b.app.state.apply(ev.clone());
    }
    let (live, stopped) = {
        let live = b.app.state.waterfall.added_bytes();
        b.app.back_stop();
        (live, b.app.seen_history().bytes())
    };
    println!("C3: live {live} bytes more; a stopped picture {stopped} bytes");
}

/// A drag towards the future moves nothing on the live picture, also while rows come; one that has come back to the live picture may turn.
#[test]
fn a_drag_towards_the_future_never_stops_the_picture() {
    let mut b = bench("back-drag-future", 60.0);
    b.app.back_drag(true, 0.0);
    play(&mut b.app, &[700.0], 2.0);
    b.app.back_drag(false, -0.2);
    play(&mut b.app, &[700.0], 2.0);
    b.app.back_drag(false, -0.0001);
    assert_eq!(end(&b), None);
    b.app.back_drag(false, 0.5);
    assert!(end(&b).is_some());
    b.app.back_drag(false, -1.0);
    assert_eq!(end(&b), None);
    b.app.back_drag(false, 0.5);
    assert!(end(&b).is_some(), "the drag goes on");
}

/// "Later" after a stand so long that the sound of the shown picture is gone goes to what can still be made, not to empty columns.
#[test]
fn later_after_a_long_stand_shows_what_can_be_made() {
    let events = rows_of(&[700.0], 100.0);
    let mut b = Bench::new("back-long-stand");
    b.app.change(Setting::WfSpeed(8));
    for ev in &events {
        b.app.state.apply(ev.clone());
    }
    b.app.back_from(newest(&b), 64);
    let stood = end(&b).expect("stopped");
    for _ in 0..4 {
        for ev in &events {
            b.app.state.apply(ev.clone());
        }
    }
    b.app.back_step(-1);
    let now = end(&b).expect("still a stopped picture");
    assert!(now > stood + 1000, "{stood} {now}");
    for _ in 0..500 {
        b.frame(vec![]);
    }
    // (a ground that no level has, so that only an empty column shows it)
    let mut style = Style::of("classic", 0);
    style.bg = [255, 0, 0];
    let pixels = b.app.seen_history().rgba(40.0, true, &style).2;
    let ground = pixels.chunks(4).filter(|p| p[..3] == style.bg).count();
    assert!(ground * 10 < pixels.len() / 4, "{ground}");
}

/// A stopped picture's time scale counts from now, as its mark does.
#[test]
fn the_time_scale_of_a_stopped_picture_counts_from_now() {
    let mut b = bench("back-scale", 120.0);
    b.app.change(Setting::WfOrient("horizontal".into()));
    b.frame(vec![]);
    let seconds = |b: &Bench| -> Vec<u32> {
        let of = |t: &str| t.strip_prefix('-')?.strip_suffix(" s")?.parse().ok();
        b.texts(" s").iter().filter_map(|(t, _)| of(t)).collect()
    };
    let live = seconds(&b);
    b.app.back_from(newest(&b), 320);
    b.frame(vec![]);
    let age = b.app.past_age_s().expect("stopped").round() as u32;
    let past = seconds(&b);
    assert!(age > 30 && !live.is_empty(), "{age} {live:?}");
    assert!(
        !past.is_empty() && past.iter().all(|&s| s > age),
        "{age} {past:?}"
    );
}

/// The age that a stopped picture tells, in its mark and on its time scale, counts the time that the receiver was away, also while the outage goes
/// on; its place in the sound does not.
#[test]
fn the_told_age_of_a_stopped_picture_counts_the_time_without_a_receiver() {
    let mut b = bench("back-away", 120.0);
    b.app.change(Setting::WfOrient("horizontal".into()));
    b.app.state.stream_time_s = 120.0;
    b.app.back_from(newest(&b), 160);
    b.frame(vec![]);
    let age = b.app.past_age_s().expect("stopped");
    assert!(age > 10.0, "{age}");
    let head = b.app.seen_head_s(120.0);
    let check = |b: &Bench, away: f64| {
        let told = b.app.past_told_s().expect("stopped");
        assert!((told - age - away).abs() < 1e-6, "{told} {age} {away}");
        let mark = fill(txt().wf_back_mark, &[&clock(age + away)]);
        assert!(!b.texts(&mark).is_empty(), "{mark}");
        let of = |t: &str| t.strip_prefix('-')?.strip_suffix(" s")?.parse::<f64>().ok();
        let scale: Vec<f64> = b.texts(" s").iter().filter_map(|(t, _)| of(t)).collect();
        assert!(!scale.is_empty(), "{away}");
        assert!(
            scale.iter().all(|&s| s > (age + away).round()),
            "{away}: {scale:?}"
        );
        assert_eq!(b.app.past_age_s(), Some(age));
        assert!((b.app.seen_head_s(120.0) - head).abs() < 1e-9);
    };
    check(&b, 0.0);
    // the receiver is away, and longer: the sound stands, the age goes on
    for away in [40.0, 45.0] {
        b.app.away_s = away;
        b.frame(vec![]);
        check(&b, away);
    }
    // it is back: the clock of the stream knows the outage now
    b.app.away_s = 0.0;
    let mut hours = cw_engine::utc::StreamClock::new(1000.0);
    hours.set(119.5, 1000.0 + 119.5 + 40.0);
    b.app.utc_anchor = Some(hours);
    b.frame(vec![]);
    check(&b, 40.0);
}

/// A drag that began on the live picture, with rows arriving at 31 columns a second.
#[test]
fn a_drag_from_the_live_picture_is_counted_from_the_live_picture() {
    let events = rows_of(&[700.0], 40.0);
    let mut b = Bench::new("back-drag-rows");
    b.app.change(Setting::WfSpeed(31));
    let mut rows = events.into_iter();
    let mut run = |app: &mut CwApp, seconds: f64| {
        for ev in rows.by_ref().take((seconds / 0.032) as usize) {
            app.state.apply(ev);
        }
    };
    run(&mut b.app, 20.0);
    b.frame(vec![]);
    let column = 1.0 / b.app.columns_across() as f64;
    // (a) two columns towards the future, then small movements for 3 s
    b.app.back_drag(true, 0.0);
    b.app.back_drag(false, -2.0 * column);
    for k in 0..30 {
        run(&mut b.app, 0.1);
        b.app.back_drag(false, -f64::from(k % 3) * column);
        assert_eq!(end(&b), None, "(a) {k}");
    }
    // (b) a drag that rounds to no column
    b.app.back_drag(true, 0.0);
    for _ in 0..10 {
        run(&mut b.app, 0.1);
        b.app.back_drag(false, 0.3 * column);
        assert_eq!(end(&b), None, "(b)");
    }
    // (c) held still on the live picture, then ten columns into the past, and held
    b.app.back_drag(true, 0.0);
    run(&mut b.app, 2.0);
    let now = newest(&b);
    b.app.back_drag(false, 10.0 * column);
    assert_eq!(end(&b), Some(now - 10), "(c)");
    for _ in 0..30 {
        run(&mut b.app, 0.1);
        b.app.back_drag(false, 10.0 * column);
        assert_eq!(end(&b), Some(now - 10), "(c) held");
    }
    // (d) back past the start of the drag
    b.app.back_drag(false, -column);
    assert_eq!(end(&b), None, "(d)");
}

/// The step is half of the shown columns, and the buttons say its time: at three speeds and in the look with ridges.
#[test]
fn a_press_moves_by_half_of_what_is_shown_and_the_buttons_say_how_long() {
    for (speed, look, columns, label) in [
        (4, "classic", 128, "32 s"),
        (8, "classic", 128, "16 s"),
        (31, "classic", 128, "4 s"),
        (8, "ridges", 21, "3 s"),
    ] {
        let mut b = bench("back-half", 100.0);
        b.app.change(Setting::WfSpeed(speed));
        b.app.extra.wf_look = look.into();
        play(&mut b.app, &[700.0], 100.0);
        b.app.back_stop();
        b.frame(vec![]);
        let from = end(&b).expect("stopped");
        assert_eq!(
            b.texts(&format!("\u{2212}{label}")).len(),
            1,
            "{speed} {look}"
        );
        assert_eq!(b.texts(&format!("+{label}")).len(), 1, "{speed} {look}");
        b.app.back_step(1);
        assert_eq!(from - end(&b).expect("moved"), columns, "{speed} {look}");
    }
}

/// Where the button with the text `label` stands.
fn button_at(b: &Bench, label: &str) -> egui::Pos2 {
    let found = b.texts(label);
    found.first().expect("the button").1.center()
}

fn pointer(at: egui::Pos2, pressed: bool) -> Vec<egui::Event> {
    vec![
        egui::Event::PointerMoved(at),
        egui::Event::PointerButton {
            pos: at,
            button: PointerButton::Primary,
            pressed,
            modifiers: NONE,
        },
    ]
}

/// The steps made during `seconds` of frames: how many times the end of the picture changed.
fn steps(b: &mut Bench, seconds: f64) -> usize {
    let mut n = 0;
    let mut last = end(b);
    for _ in 0..(seconds / 0.016).round() as usize {
        b.frame(vec![]);
        n += usize::from(end(b) != last);
        last = end(b);
    }
    n
}

/// A held button repeats after 400 ms and then every 150 ms, until it is released, the pointer leaves it, or an end is reached.
#[test]
fn a_held_button_repeats_and_stops_at_both_ends() {
    let mut b = bench("back-hold", 10.0);
    b.app.change(Setting::WfSpeed(31));
    // (the look with ridges: a step is 21 columns, made within a frame)
    b.app.extra.wf_look = "ridges".into();
    play(&mut b.app, &[700.0], 100.0);
    b.app.back_stop();
    b.frame(vec![]);
    let first = end(&b).expect("stopped");
    let older = button_at(&b, "\u{2212}1 s");
    let newer = button_at(&b, "+1 s");
    b.frame(pointer(older, true));
    b.frame(vec![]);
    assert_eq!(first - end(&b).expect("moved"), 21, "a step on the press");
    assert_eq!(steps(&mut b, 0.35), 0, "not before 400 ms");
    // at about 0.42, 0.58, 0.74, 0.90 s
    assert_eq!(steps(&mut b, 0.6), 4);
    // the pointer leaves the button: no more, also when it comes back
    b.frame(vec![egui::Event::PointerMoved(pos2(300.0, 150.0))]);
    assert_eq!(steps(&mut b, 0.6), 0);
    b.frame(vec![egui::Event::PointerMoved(older)]);
    assert_eq!(steps(&mut b, 0.6), 0);
    b.frame(pointer(older, false));
    assert_eq!(steps(&mut b, 0.6), 0, "nothing on the release");
    // to the oldest, and it stays there
    b.frame(pointer(older, true));
    steps(&mut b, 30.0);
    let oldest = end(&b).expect("still stopped");
    assert_eq!(steps(&mut b, 1.0), 0);
    assert!(oldest < first - 1000, "{first} {oldest}");
    b.frame(pointer(older, false));
    // forward to the present, where it ends: the picture is live and stays so while the button is still down
    b.frame(pointer(newer, true));
    steps(&mut b, 30.0);
    assert!(end(&b).is_none() && !marked(&b));
    assert_eq!(steps(&mut b, 1.0), 0);
    b.frame(pointer(newer, false));
    assert!(end(&b).is_none());
}

/// Space or Enter held on the focused button repeat the same way, whatever the keyboard repeats by itself.
#[test]
fn a_held_key_on_a_button_repeats() {
    for held in [Key::Enter, Key::Space] {
        let mut b = bench("back-hold-key", 10.0);
        b.app.change(Setting::WfSpeed(31));
        b.app.extra.wf_look = "ridges".into();
        play(&mut b.app, &[700.0], 100.0);
        b.app.back_stop();
        b.frame(vec![]);
        let first = end(&b).expect("stopped");
        let key_event = |pressed, repeat| egui::Event::Key {
            key: held,
            physical_key: None,
            pressed,
            repeat,
            modifiers: NONE,
        };
        let id = b.app.wf_view.back_button.expect("the button Earlier");
        b.ctx.memory_mut(|m| m.request_focus(id));
        b.frame(vec![]);
        let tapped = first;
        b.frame(vec![key_event(true, false)]);
        b.frame(vec![key_event(true, true)]);
        assert_eq!(tapped - end(&b).expect("moved"), 21, "{held:?}: one step");
        assert_eq!(steps(&mut b, 0.95), 4, "{held:?}");
        b.frame(vec![key_event(false, false)]);
        assert_eq!(steps(&mut b, 0.6), 0, "{held:?}");
    }
}

/// On a picture narrower than 420 points the mark is the pause sign and the age; the sentence is its tooltip.
#[test]
fn the_mark_of_a_narrow_picture_is_short() {
    let mut b = bench("back-narrow", 40.0);
    b.app.back_stop();
    for (width, short) in [(419.0, true), (421.0, false)] {
        let ctx = egui::Context::default();
        crate::glyphs::install(&ctx);
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 150.0));
        let mut texts = Vec::new();
        for _ in 0..2 {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                let painter = ui.painter().clone();
                b.app.paint_past_mark(ui, &painter, rect);
            });
            out.textures_delta.clear();
            texts = out
                .shapes
                .iter()
                .filter_map(|c| match &c.shape {
                    egui::Shape::Text(t) => Some(t.galley.text().to_string()),
                    _ => None,
                })
                .collect();
        }
        let age = crate::wf_back::clock(b.app.past_age_s().unwrap_or(0.0));
        let sentence = crate::strings::fill(txt().wf_back_mark, &[&age]);
        assert_eq!(texts, [if short { age } else { sentence }], "{width}");
    }
}

/// Whether the key `key` goes down (`pressed`) or up.
fn key_event(key: Key, pressed: bool) -> egui::Event {
    egui::Event::Key {
        key,
        physical_key: Some(key),
        pressed,
        repeat: false,
        modifiers: NONE,
    }
}

/// One press is one change: a key held on the pause button or on "Live", or a held T, does nothing more with the repeats of the keyboard.
#[test]
fn a_held_key_does_not_flicker() {
    for held in [Key::Enter, Key::Space] {
        let mut b = bench("back-flicker", 40.0);
        let id = b.app.wf_view.back_button.expect("the pause button");
        b.ctx.memory_mut(|m| m.request_focus(id));
        b.frame(vec![]);
        b.frame(vec![key_event(held, true)]);
        assert!(end(&b).is_some(), "{held:?}: stopped");
        // (egui marks a key that is still down as a repeat) the focus is on "Live" now
        for _ in 0..10 {
            b.frame(vec![key_event(held, true)]);
            assert!(end(&b).is_some(), "{held:?}: still stopped");
        }
        b.frame(vec![key_event(held, false)]);
        b.frame(vec![key_event(held, true)]);
        assert!(end(&b).is_none(), "{held:?}: a new press on \"Live\"");
        for _ in 0..10 {
            b.frame(vec![key_event(held, true)]);
            assert!(end(&b).is_none(), "{held:?}: still live");
        }
    }
    let mut b = bench("back-flicker-t", 40.0);
    let down = |b: &mut Bench| {
        let input = egui::RawInput {
            events: vec![key_event(Key::T, true)],
            ..Default::default()
        };
        let app = &mut b.app;
        let mut out = b.ctx.run_ui(input, |ui| app.handle_shortcuts(ui.ctx()));
        out.textures_delta.clear();
    };
    down(&mut b);
    assert!(end(&b).is_some());
    for _ in 0..10 {
        down(&mut b);
        assert!(end(&b).is_some(), "held T: still stopped");
    }
}

/// "Later" held until the live picture ends with the live picture, the focus on the pause button, and what is still held does nothing there.
#[test]
fn later_held_to_the_present_stays_live_and_gives_the_focus_to_the_pause_button() {
    for held in [Key::Enter, Key::Space] {
        let mut b = bench("back-later-live", 10.0);
        b.app.change(Setting::WfSpeed(31));
        b.app.extra.wf_look = "ridges".into();
        play(&mut b.app, &[700.0], 100.0);
        b.app.back_stop();
        for _ in 0..3 {
            b.app.back_step(1);
        }
        b.frame(vec![]);
        // the focus on "+1 s": the button after "-1 s"
        let older = b.app.wf_view.back_button.expect("the button");
        b.ctx.memory_mut(|m| m.request_focus(older));
        b.frame(vec![]);
        b.press(Key::Tab, NONE);
        b.frame(vec![]);
        b.frame(vec![key_event(held, true)]);
        for _ in 0..200 {
            b.frame(vec![]);
        }
        assert!(end(&b).is_none(), "{held:?}: live");
        for _ in 0..10 {
            b.frame(vec![key_event(held, true)]);
            assert!(end(&b).is_none(), "{held:?}: stays live");
        }
        let pause = b.app.wf_view.back_button.expect("the pause button");
        assert_eq!(b.ctx.memory(|m| m.focused()), Some(pause), "{held:?}");
    }
}

/// The order of the buttons: "Live" stands where the pause button was, so that a double click there leaves the live picture as it was.
#[test]
fn live_stands_where_the_pause_button_was() {
    let mut b = bench("back-order", 100.0);
    let pause = b.app.wf_view.back_button.expect("the pause button");
    let at = b.ctx.read_response(pause).expect("drawn").rect;
    let point = pos2(at.center().x, at.center().y);
    b.click(point);
    b.frame(vec![]);
    assert!(end(&b).is_some(), "stopped");
    let live = b
        .texts(txt().wf_back_live)
        .into_iter()
        .find(|(t, _)| t == txt().wf_back_live)
        .expect("Live");
    let older = button_at(&b, "\u{2212}16 s");
    let newer = button_at(&b, "+16 s");
    assert!(live.1.center().x < older.x && older.x < newer.x);
    assert!(live.1.left() < at.right() && live.1.right() > at.left());
    b.click(point);
    b.frame(vec![]);
    assert!(end(&b).is_none(), "the second click: live again");
}

/// Once the run is over nothing ages: the mark says only that the picture stands, on a narrow picture with the pause sign alone.
#[test]
fn without_a_running_decoder_the_mark_has_no_age() {
    let mut b = bench("back-still", 40.0);
    b.app.stop();
    b.app.back_stop();
    b.frame(vec![]);
    let marks = b.texts(txt().wf_back_still);
    assert!(
        marks.iter().any(|(t, _)| t == txt().wf_back_still),
        "{marks:?}"
    );
    assert!(b.texts("0:0").is_empty(), "no age");
}

/// The mark begins under the banner of an alarm while enough of the picture is left there.
#[test]
fn the_mark_stands_under_the_banner() {
    for orient in ["", "horizontal"] {
        let mut b = bench("back-banner", 40.0);
        b.app.extra.wf_orient = orient.into();
        b.app.back_stop();
        b.frame(vec![]);
        let plate = txt().wf_back_mark.split("{}").next().unwrap_or("");
        let at = |b: &Bench| b.texts(plate).first().expect("the mark").1.top();
        let top = at(&b);
        // (the banner is set anew by each frame of the program; the bench draws the panel alone)
        b.app.banner_bottom = Some(top + 30.0);
        b.frame(vec![]);
        assert!(at(&b) >= top + 30.0, "{orient}: {} {top}", at(&b));
        b.app.banner_bottom = Some(5000.0);
        b.frame(vec![]);
        // (the vertical picture is moved under the banner as a whole, so it has no such case)
        assert!(
            orient.is_empty() || (at(&b) - top).abs() < 1.0,
            "{orient}: no room under it"
        );
    }
}

/// A drag along time begins 12 points from the press: a shorter one is a click where it was pressed, which tunes and does not stop.
#[test]
fn a_short_drag_along_time_is_a_click() {
    for horizontal in [false, true] {
        for (far, stops) in [(5.0, false), (8.0, false), (11.0, false), (14.0, true)] {
            for sign in [1.0f32, -1.0] {
                let mut b = bench("back-tap", 100.0);
                if horizontal {
                    b.app.extra.wf_orient = "horizontal".into();
                }
                b.app.freq_hz = 1500.0;
                b.frame(vec![]);
                let from = pos2(300.0, 150.0);
                b.click(from);
                b.frame(vec![]);
                let clicked = b.app.freq_hz;
                b.app.freq_hz = 1500.0;
                b.frame(vec![]);
                // towards the past: up in the vertical picture, to the right in the horizontal one
                let step = if horizontal {
                    egui::vec2(sign, 0.0)
                } else {
                    egui::vec2(0.0, -sign)
                };
                b.frame(pointer(from, true));
                for part in [0.6, 1.0] {
                    b.frame(vec![egui::Event::PointerMoved(from + step * far * part)]);
                }
                b.frame(pointer(from + step * far, false));
                b.frame(vec![]);
                let what = format!("horizontal {horizontal} {far} {sign}");
                if stops {
                    assert!((b.app.freq_hz - 1500.0).abs() < 1e-9, "{what}: not tuned");
                    assert_eq!(end(&b).is_some(), sign > 0.0, "{what}");
                } else {
                    assert!(end(&b).is_none(), "{what}: not stopped");
                    assert!((b.app.freq_hz - clicked).abs() < 1e-9, "{what}: tuned");
                }
            }
        }
    }
}

/// `Shift` with `Up` stops the picture and goes a step back, with `Down` a step forward; a held key repeats as the held button does, and another
/// widget that has the keyboard keeps the keys.
#[test]
fn shift_with_an_arrow_steps_the_picture() {
    let shift = Modifiers {
        shift: true,
        ..NONE
    };
    let mut b = bench("back-keys", 250.0);
    b.press(Key::ArrowDown, shift);
    assert!(end(&b).is_none(), "later: nothing on the live picture");
    b.press(Key::ArrowUp, shift);
    let one = newest(&b) - end(&b).expect("stopped");
    assert!(one > 0);
    b.press(Key::ArrowUp, shift);
    assert_eq!(newest(&b) - end(&b).expect("stopped"), 2 * one);
    b.press(Key::ArrowDown, shift);
    assert_eq!(newest(&b) - end(&b).expect("stopped"), one);
    // held: the repeats of the keyboard move it first after 400 ms, then every 150 ms
    let held = |b: &mut Bench, for_s: f64| {
        let start = newest(b) - end(b).expect("stopped");
        let mut t = 0.0;
        while t < for_s {
            b.time += 0.033;
            t += 0.033;
            let input = egui::RawInput {
                time: Some(b.time),
                events: vec![egui::Event::Key {
                    key: Key::ArrowUp,
                    physical_key: Some(Key::ArrowUp),
                    pressed: true,
                    repeat: false,
                    modifiers: shift,
                }],
                ..Default::default()
            };
            let app = &mut b.app;
            let mut out = b.ctx.run_ui(input, |ui| {
                app.handle_shortcuts(ui.ctx());
                app.waterfall_panel(ui);
            });
            out.textures_delta.clear();
        }
        (newest(b) - end(b).expect("stopped") - start) / one
    };
    b.press(Key::ArrowDown, shift);
    b.press(Key::ArrowUp, shift);
    let early = held(&mut b, 0.3);
    assert_eq!(early, 1, "the press alone");
    let later = held(&mut b, 0.7);
    assert!((3..=6).contains(&later), "{later}");
    // a slider or a field with the keyboard keeps them
    let at = end(&b);
    b.ctx
        .memory_mut(|m| m.request_focus(egui::Id::unique("another")));
    b.press(Key::ArrowUp, shift);
    assert_eq!(end(&b), at);
}
