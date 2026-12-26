use super::super::tests::{feed, key, log_of, Keyed};
use super::super::ColumnTimes;
use super::*;
use cw_core::rng::Rng;
use cw_core::token::{encode, SPACE};

/// The vertical picture of the page in a window 1280 points wide, the contest view: 256 rows on 106 points, 16 rows a second.
const ROWS_S: f64 = 16.0;

fn view() -> LineView {
    LineView {
        letter_w: 7.2,
        width: 1280.0,
        lo_hz: 300.0,
        hi_hz: 1200.0,
        row_h: 106.0 / 256.0,
        uncertain_below: 0.6,
        unreadable_below: Some(0.3),
        revised: true,
        front: Vec::new(),
    }
}

/// The distance on that picture that a second takes, points.
const PER_S: f64 = ROWS_S * 106.0 / 256.0;

/// A log for these stations on a picture with 16 rows a second.
fn log(channels: &[u32]) -> LetterLog {
    let mut log = log_of(channels);
    log.set_picture_speed(0.0, ROWS_S);
    log
}

/// `text` keyed from `t` on at `wpm`, with the space after its last word.
fn over(text: &str, t: f64, wpm: f64, rng: &mut Rng) -> Vec<Keyed> {
    let mut keyed = key(text, t, wpm, rng);
    let last = keyed[keyed.len() - 1];
    let end = last.end + 7.0 * 1.2 / wpm;
    keyed.push(Keyed {
        token: SPACE,
        start: end,
        end,
        stamp: last.stamp.max(last.end + 8.2 * 1.2 / wpm),
    });
    keyed
}

/// Reads `keyed` as the program does: every letter `late` seconds after its stamp, on a picture where `heard` is heard.
fn read(log: &mut LetterLog, channel: u32, hz: f64, keyed: &[Keyed], heard: &[f64]) {
    for k in keyed {
        log.on_heard(k.stamp + LATE_S, heard);
        feed(log, channel, hz, std::slice::from_ref(k));
    }
}

/// From the stamp of a letter to the moment when the program has it.
const LATE_S: f64 = 0.2;

fn texts(lines: &[PictureLine]) -> Vec<String> {
    lines.iter().map(text).collect()
}

fn text(line: &PictureLine) -> String {
    let word = |w: &LineWord| w.letters.iter().map(|l| l.text).collect::<String>();
    line.words.iter().map(word).collect::<Vec<_>>().join(" ")
}

/// The lines of one station at 600 Hz that keyed `text` at `wpm`, by time.
fn lines_of(text: &str, wpm: f64) -> Vec<PictureLine> {
    let mut log = log(&[0]);
    let keyed = over(text, 1.0, wpm, &mut Rng::from_seed(21));
    read(&mut log, 0, 600.0, &keyed, &[]);
    by_time(log.lines(&view(), &[], 0.0))
}

fn by_time(mut lines: Vec<PictureLine>) -> Vec<PictureLine> {
    lines.sort_by(|a, b| {
        (a.channel, a.at_s)
            .partial_cmp(&(b.channel, b.at_s))
            .unwrap()
    });
    lines
}

/// How far the line stands above the moment 0, points.
fn height(l: &PictureLine) -> f64 {
    (l.at_s * ROWS_S + l.ahead) * view().row_h
}

#[test]
fn a_word_stands_beside_the_trace_at_the_middle_of_its_signal_once_it_has_ended() {
    let mut log = log(&[0]);
    let keyed = over("SP5QTH", 1.0, 20.0, &mut Rng::from_seed(22));
    let version = log.line_version();
    read(&mut log, 0, 600.0, &keyed[..6], &[]);
    assert_eq!(log.line_version(), version, "letters alone change no line");
    assert!(log.lines(&view(), &[], 0.0).is_empty(), "still being keyed");
    read(&mut log, 0, 600.0, &keyed[6..], &[]);
    assert_ne!(log.line_version(), version);
    let lines = log.lines(&view(), &[], 0.0);
    assert_eq!(texts(&lines), ["SP5QTH"]);
    let l = &lines[0];
    assert_eq!((l.channel, l.words[0].kind), (0, LetterKind::Call));
    assert!((l.words[0].hz - 600.0).abs() < 1e-9);
    // 300 Hz of 900 on 1280 points, and beside it by half of a trace of 34 Hz
    assert!((l.x - (300.0 + 17.0) / 900.0 * 1280.0).abs() < 1e-9);
    // half of the first letter and half of the last one shift the middle by a fraction of a dot
    let middle = (keyed[0].start + keyed[5].end) / 2.0;
    assert!((l.at_s - middle).abs() < 0.12, "{} {middle}", l.at_s);
    assert_eq!(l.ahead, 0.0);
}

#[test]
fn the_pause_ends_a_word_that_no_space_follows() {
    let mut log = log(&[0]);
    let keyed = key("TU", 1.0, 25.0, &mut Rng::from_seed(23));
    read(&mut log, 0, 600.0, &keyed, &[]);
    let end = keyed[1].stamp;
    log.on_status(end + 0.5, [(0, 600.0, Some(0.6))]);
    assert!(log.lines(&view(), &[], 0.0).is_empty());
    log.on_status(end + 1.0, [(0, 600.0, Some(1.1))]);
    assert_eq!(texts(&log.lines(&view(), &[], 0.0)), ["TU"]);
    // and so does the end of the channel
    let mut log = self::log(&[0]);
    read(&mut log, 0, 600.0, &keyed, &[]);
    log.on_closed(0);
    assert_eq!(texts(&log.lines(&view(), &[], 0.0)), ["TU"]);
}

#[test]
fn a_word_without_a_height_of_its_own_follows_on_the_last_line() {
    // 14 points are 2.1 s; the middles of these words are nearer than that
    let lines = lines_of("GM UR RST", 28.0);
    assert_eq!(texts(&lines), ["GM UR RST"]);
    assert_eq!(lines[0].letters(), 9);
    // and of these farther
    let lines = lines_of("SP5QTH SP5QTH SP5QTH", 18.0);
    assert_eq!(texts(&lines), ["SP5QTH"; 3]);
    for l in lines.windows(2) {
        assert!(height(&l[1]) - height(&l[0]) >= LINE_H);
    }
    assert!(lines.iter().all(|l| l.ahead == 0.0));
}

#[test]
fn a_shown_word_does_not_move() {
    let mut rng = Rng::from_seed(24);
    let mut log = log(&[0]);
    let text =
        "CQ TEST SP5QTH SP5QTH TEST DL5QSL 5NN 14 TU SP5QTH TEST GM ADAM TNX FER CALL UR RST 579 ";
    let mut shown: Vec<(String, f64, f64)> = Vec::new();
    for k in over(text.trim_end(), 1.0, 26.0, &mut rng) {
        read(&mut log, 0, 700.0, std::slice::from_ref(&k), &[1000.0]);
        let now: Vec<_> = by_time(log.lines(&view(), &[], 0.0))
            .iter()
            .map(|l| (self::text(l), l.x, height(l)))
            .collect();
        for (i, old) in shown.iter().enumerate() {
            let same = now.iter().find(|n| (n.2 - old.2).abs() < 1e-9);
            // the last lines may have gone for a callsign; the others stay, and only the last one grows
            let Some(n) = same else {
                assert!(
                    i + 2 >= shown.len(),
                    "{old:?} of {shown:?} is gone: {now:?}"
                );
                continue;
            };
            assert!((n.1 - old.1).abs() < 1e-9 && n.0.starts_with(&old.0));
        }
        shown = now;
    }
    assert!(shown.len() >= 6, "{shown:?}");
    for l in shown.windows(2) {
        assert!(l[1].2 - l[0].2 >= LINE_H - 1e-9, "{l:?}");
    }
}

/// A log in which the station 0 at `hz` read `text`, with room for a little less than `letters` letters before the next signal.
fn tight(text: &str, wpm: f64, letters: f64, front: bool) -> Vec<PictureLine> {
    let mut log = log(&[0]);
    let keyed = over(text, 1.0, wpm, &mut Rng::from_seed(25));
    let next = 600.0 + 2.0 * 17.0 + (letters * 7.2 - 0.5) * 900.0 / 1280.0;
    read(&mut log, 0, 600.0, &keyed, &[600.0, next]);
    let v = LineView {
        front: if front { vec![0] } else { Vec::new() },
        ..view()
    };
    by_time(log.lines(&v, &[], 0.0))
}

#[test]
fn a_line_ends_before_the_next_signal_also_one_that_nobody_reads() {
    assert_eq!(texts(&tight("UR RST", 28.0, 7.0, false)), ["UR RST"]);
    // one letter less: the second word has neither a height of its own nor room on the line
    assert_eq!(texts(&tight("UR RST", 28.0, 6.5, false)), ["UR RST"]);
    assert_eq!(texts(&tight("TNX RST", 28.0, 7.0, false)), ["TNX"]);
    // a word that is too long for the room is left out, and with room for fewer than 6 letters there are none
    assert_eq!(texts(&tight("DL5QSL/P TU", 20.0, 7.0, false)), ["TU"]);
    assert!(tight("TU", 20.0, 6.0, false).is_empty());
}

#[test]
fn a_callsign_takes_the_place_of_less_important_words() {
    // room for 6 letters and no height for a second line
    assert_eq!(texts(&tight("UR DL1EE", 34.0, 7.5, false)), ["DL1EE"]);
    // the first of two callsigns stays, and the second one waits for a line above it
    let lines = tight("DL1EE EA1EE", 34.0, 7.5, false);
    assert_eq!(texts(&lines), ["DL1EE", "EA1EE"]);
    let (a, b) = (&lines[0], &lines[1]);
    assert!((height(b) - height(a) - LINE_H).abs() < 1e-9);
    assert!(b.ahead > 0.0 && b.ahead * view().row_h <= AHEAD_LIMIT);
    // it does not wait without end: a line farther than two lines above its signal is of no use
    let lines = tight("EE1E EE1E EE1E EE1E EE1E EE1E EE1E EE1E", 45.0, 7.5, false);
    assert!(lines.len() > 2 && lines.len() < 8, "{:?}", texts(&lines));
    for l in &lines {
        assert!(l.ahead * view().row_h <= AHEAD_LIMIT + 1e-9);
    }
    // all words of the chosen station are important: none is left out for a callsign
    assert_eq!(texts(&tight("UR DL1EE", 34.0, 7.5, true)), ["UR", "DL1EE"]);
}

#[test]
fn the_own_callsign_goes_before_all() {
    let mut log = log(&[0]);
    let keyed = over("DL1EE EA1EE", 1.0, 34.0, &mut Rng::from_seed(26));
    let next = 600.0 + 34.0 + 7.5 * 7.2 * 900.0 / 1280.0;
    read(&mut log, 0, 600.0, &keyed, &[next]);
    let mark = Highlight {
        channel: 0,
        t_start: keyed[6].stamp,
        t_end: keyed[10].stamp,
        kind: crate::owncall::OwnCallKind::Exact,
    };
    let lines = log.lines(&view(), &[mark], 0.0);
    assert_eq!(texts(&lines), ["EA1EE"]);
    assert_eq!(lines[0].words[0].kind, LetterKind::Own);
}

#[test]
fn at_the_right_edge_the_words_stand_on_the_other_side_of_the_trace() {
    // 1130 Hz is 99.6 points from the edge: room for 10 letters; 1165 Hz only for 3
    let mut log = log(&[0, 1]);
    let mut rng = Rng::from_seed(27);
    read(
        &mut log,
        0,
        1130.0,
        &over("CQ TEST", 1.0, 28.0, &mut rng),
        &[],
    );
    log.on_closed(0);
    read(
        &mut log,
        1,
        1165.0,
        &over("CQ TEST", 9.0, 28.0, &mut rng),
        &[],
    );
    let v = view();
    let lines = by_time(log.lines(&v, &[], 0.0));
    assert_eq!(texts(&lines), ["CQ TEST"; 2]);
    assert!((lines[0].x - v.x_of(1147.0)).abs() < 1e-9);
    let right = lines[1].x + lines[1].letters() as f64 * v.letter_w;
    assert!((right - v.x_of(1148.0)).abs() < 1e-9);
}

#[test]
fn two_stations_share_the_gap_when_both_write_into_it() {
    let v = view();
    let room = |hz: f64, heard: &[f64]| v.room(hz, heard).map(|r| (r.from, r.to, r.left));
    let (a, b) = (1000.0, 1165.0);
    let near = |got: Option<(f64, f64, bool)>, want: (f64, f64, bool)| {
        let (f, t, left) = got.unwrap();
        assert!((f - want.0).abs() < 1e-9 && (t - want.1).abs() < 1e-9 && left == want.2);
    };
    let gap = (v.x_of(a + 17.0), v.x_of(b - 17.0));
    let half = (gap.1 - gap.0 - v.letter_w) / 2.0;
    near(room(a, &[a, b]), (gap.0, gap.0 + half, false));
    near(room(b, &[a, b]), (gap.1 - half, gap.1, true));
    // too little for both: all of it is the left one's
    let a = 1070.0;
    near(room(a, &[a, b]), (v.x_of(a + 17.0), gap.1, false));
    assert_eq!(room(b, &[a, b]), None);
    // one with a neighbour on its right does not turn
    near(
        room(1000.0, &[1165.0, 1190.0]),
        (v.x_of(1017.0), v.x_of(1148.0), false),
    );
    assert_eq!(room(1165.0, &[1000.0, 1190.0]), None);
    // the station itself is no neighbour, nor is a signal beside the picture
    near(room(600.0, &[590.0, 615.0]), (v.x_of(617.0), 1278.0, false));
    near(
        room(600.0, &[100.0, 1500.0]),
        (v.x_of(617.0), 1278.0, false),
    );
    assert_eq!(room(250.0, &[]), None);
    // on a wide span a trace is at least 7 points from the words
    let wide = LineView {
        lo_hz: 199.0,
        hi_hz: 3996.0,
        ..view()
    };
    let r = wide.room(1000.0, &[]).unwrap();
    assert!((r.from - wide.x_of(1000.0) - TRACE_W).abs() < 1e-9);
}

#[test]
fn a_signal_that_comes_later_takes_no_word_that_is_shown() {
    let mut log = log(&[0]);
    let mut rng = Rng::from_seed(28);
    read(
        &mut log,
        0,
        600.0,
        &over("DL5QSL", 1.0, 28.0, &mut rng),
        &[],
    );
    let lines = log.lines(&view(), &[], 0.0);
    assert_eq!(texts(&lines), ["DL5QSL"]);
    let from = 6.0;
    read(
        &mut log,
        0,
        600.0,
        &over("DL5QSL", from, 28.0, &mut rng),
        &[640.0],
    );
    assert_eq!(
        log.lines(&view(), &[], 0.0),
        lines,
        "the second one has no room"
    );
}

#[test]
fn a_word_that_goes_on_after_a_pause_grows_in_its_place() {
    let mut log = log(&[0]);
    let keyed = over("SP5QTH", 1.0, 25.0, &mut Rng::from_seed(29));
    // the last three letters come 1.3 s later than they should
    read(&mut log, 0, 600.0, &keyed[..3], &[]);
    for quiet in [0.6, 1.1] {
        log.on_status(keyed[2].stamp + quiet, [(0, 600.0, Some(quiet))]);
    }
    let first = log.lines(&view(), &[], 0.0);
    assert_eq!(texts(&first), ["SP5"]);
    let late: Vec<Keyed> = keyed[3..]
        .iter()
        .map(|k| Keyed {
            stamp: k.stamp + 1.3,
            ..*k
        })
        .collect();
    read(&mut log, 0, 600.0, &late[..3], &[]);
    assert_eq!(log.lines(&view(), &[], 0.0), first, "whole words only");
    read(&mut log, 0, 600.0, &late[3..], &[]);
    let now = log.lines(&view(), &[], 0.0);
    assert_eq!(texts(&now), ["SP5QTH"]);
    assert_eq!((now[0].at_s, now[0].x), (first[0].at_s, first[0].x));
}

#[test]
fn a_correction_takes_the_place_of_the_words_it_replaces() {
    let mut log = log(&[0]);
    let keyed = over("CQ DL1ABL DL1 ABC K", 1.0, 20.0, &mut Rng::from_seed(30));
    read(&mut log, 0, 600.0, &keyed, &[]);
    let raw = by_time(log.lines(&view(), &[], 0.0));
    let version = log.line_version();
    let stamps = (keyed[0].stamp, keyed[keyed.len() - 1].stamp);
    log.on_revision(
        0,
        stamps.0,
        stamps.1,
        &encode("CQ DL1ABC DL1ABC K").unwrap(),
        false,
    );
    assert_ne!(log.line_version(), version);
    let now = by_time(log.lines(&view(), &[], 0.0));
    let words = |l: &[PictureLine]| texts(l).join(" ");
    assert_eq!(words(&raw), "CQ DL1ABL DL1 ABC K");
    assert_eq!(words(&now), "CQ DL1ABC DL1ABC K");
    assert_eq!((now[0].at_s, now[0].x), (raw[0].at_s, raw[0].x));
    let v = LineView {
        revised: false,
        ..view()
    };
    assert_eq!(
        by_time(log.lines(&v, &[], 0.0)),
        raw,
        "as the text shows it"
    );
    // a letter added at the end is shown too
    let mut log = self::log(&[0]);
    read(&mut log, 0, 600.0, &keyed[..2], &[]);
    log.on_closed(0);
    log.on_revision(0, 0.0, 100.0, &encode("CQX").unwrap(), false);
    assert_eq!(texts(&log.lines(&view(), &[], 0.0)), ["CQX"]);
}

#[test]
fn the_words_of_a_station_that_was_moved_stay_at_their_old_tone() {
    // the dial of the radio was turned: the picture keeps the old trace where it was
    let mut log = log(&[0]);
    let mut rng = Rng::from_seed(31);
    read(&mut log, 0, 600.0, &over("GM UR", 1.0, 28.0, &mut rng), &[]);
    let t = 1.0 + 25.0 * 1.2 / 28.0;
    read(&mut log, 0, 900.0, &over("DL5QSL", t, 28.0, &mut rng), &[]);
    let lines = by_time(log.lines(&view(), &[], 0.0));
    let x: Vec<f64> = lines.iter().map(|l| l.x).collect();
    let v = view();
    let last = lines.last().unwrap();
    assert_eq!(text(last), "DL5QSL");
    assert!((x[x.len() - 1] - v.x_of(917.0)).abs() < 1e-9);
    assert!(x[..x.len() - 1]
        .iter()
        .all(|x| (x - v.x_of(617.0)).abs() < 1e-9));
}

#[test]
fn the_lines_come_in_the_order_in_which_they_were_begun_and_the_old_ones_go() {
    let mut log = log(&[2, 5]);
    let mut rng = Rng::from_seed(32);
    let (a, b) = (
        over("GM UR", 1.0, 28.0, &mut rng),
        over("GM DL1ABC", 1.0, 28.0, &mut rng),
    );
    let mut both: Vec<(u32, f64, Keyed)> = a.iter().map(|k| (2, 500.0, *k)).collect();
    both.extend(b.iter().map(|k| (5, 900.0, *k)));
    both.sort_by(|a, b| a.2.stamp.total_cmp(&b.2.stamp));
    for (channel, hz, k) in both {
        read(&mut log, channel, hz, &[k], &[500.0, 900.0]);
    }
    let lines = log.lines(&view(), &[], 0.0);
    assert_eq!(lines.len(), 3, "{:?}", texts(&lines));
    let known = |l: &PictureLine| l.at_s + l.words[0].letters() as f64;
    assert!(lines.windows(2).all(|l| known(&l[0]) <= known(&l[1]) + 1.0));
    // a line leaves the list when it has left the picture, half of its height included
    let at_s = lines.iter().map(|l| l.at_s).fold(0.0, f64::max);
    let mut gone = |from_s: f64| log.lines(&view(), &[], from_s).is_empty();
    assert!(!gone(at_s + 0.9 * LINE_TOP / PER_S));
    assert!(gone(at_s + 1.1 * LINE_TOP / PER_S));
}

#[test]
fn the_choice_of_another_station_moves_no_word() {
    // room for 6 letters: which words stand there depends on whether the station is the chosen one
    let keyed = over(
        "UR DL1EE GM EA1EE TU SP5EE",
        1.0,
        30.0,
        &mut Rng::from_seed(34),
    );
    let next = 600.0 + 34.0 + 7.5 * 7.2 * 900.0 / 1280.0;
    let chosen = LineView {
        front: vec![0],
        ..view()
    };
    let run = |switch: Option<usize>| {
        let mut log = log(&[0]);
        let mut shown = Vec::new();
        for (i, k) in keyed.iter().enumerate() {
            read(&mut log, 0, 600.0, std::slice::from_ref(k), &[next]);
            let v = if switch.is_some_and(|n| i >= n) {
                view()
            } else {
                chosen.clone()
            };
            shown.push(by_time(log.lines(&v, &[], 0.0)));
        }
        shown
    };
    let end = |v: Vec<Vec<PictureLine>>| texts(v.last().unwrap());
    assert_ne!(end(run(None)), end(run(Some(0))), "the choice matters");
    // the choice goes to another station in the middle: what stands stays, and the words that come are those of any station
    let at = keyed.iter().position(|k| k.start > 5.5).unwrap();
    let shown = run(Some(at));
    assert!(shown[at - 1].len() >= 3);
    assert_eq!(shown[at], shown[at - 1]);
    let last = shown.last().unwrap();
    assert_eq!(
        last[..shown[at].len() - 1],
        shown[at][..shown[at].len() - 1]
    );
}

#[test]
fn what_another_station_wrote_stays() {
    // the second station begins right of the first one while its words stand there: the callsign goes above them, a plain word is left out
    let mut log = log(&[0, 1]);
    let mut rng = Rng::from_seed(35);
    let first = over("GM UR RST", 1.0, 30.0, &mut rng);
    read(&mut log, 0, 600.0, &first, &[]);
    let lines = log.lines(&view(), &[], 0.0);
    assert_eq!(texts(&lines), ["GM UR RST"]);
    let t = lines[0].at_s;
    for (text, want) in [("DL1EE", 2), ("TU", 1)] {
        let mut log = log.clone();
        let wpm = 40.0;
        let half = key(text, 0.0, wpm, &mut rng).last().unwrap().end / 2.0;
        let keyed = over(text, t - half, wpm, &mut rng);
        read(&mut log, 1, 640.0, &keyed, &[600.0]);
        let now = log.lines(&view(), &[], 0.0);
        assert_eq!(now[0], lines[0]);
        assert_eq!(now.len(), want, "{:?}", texts(&now));
        if let Some(l) = now.get(1) {
            let above = height(l) - height(&now[0]);
            assert!((above - LINE_H).abs() < 1e-9, "{above}");
        }
    }
}

#[test]
fn a_correction_of_a_word_moves_no_other() {
    let keyed = over("KTEST SP5QTH DL1ABC", 1.0, 38.0, &mut Rng::from_seed(36));
    let chosen = LineView {
        front: vec![0],
        ..view()
    };
    // what stands with room for so many letters, before and after the correction
    let corrected = |letters: f64, text: &str| {
        let mut log = log(&[0]);
        let next = 600.0 + 34.0 + (letters + 0.5) * 7.2 * 900.0 / 1280.0;
        read(&mut log, 0, 600.0, &keyed, &[next]);
        let raw = by_time(log.lines(&chosen, &[], 0.0));
        let stamps = (keyed[0].stamp, keyed[keyed.len() - 1].stamp);
        log.on_revision(0, stamps.0, stamps.1, &encode(text).unwrap(), false);
        let now = by_time(log.lines(&chosen, &[], 0.0));
        let places =
            |l: &[PictureLine]| -> Vec<(f64, f64)> { l.iter().map(|l| (l.x, height(l))).collect() };
        assert_eq!(places(&now), places(&raw));
        (texts(&raw), texts(&now))
    };
    // one letter less: the callsign would have room beside the word now, but it stands above it
    let (raw, now) = corrected(11.0, "TEST SP5QTH DL1ABC");
    assert_eq!(raw, ["KTEST", "SP5QTH", "DL1ABC"]);
    assert_eq!(now, ["TEST", "SP5QTH", "DL1ABC"]);
    // the line has no room for a longer word: a plain one goes, of two the later one
    let (raw, now) = corrected(12.0, "K TEST SP5QTH DL1ABC");
    assert_eq!(raw, ["KTEST SP5QTH", "DL1ABC"]);
    assert_eq!(now, ["K SP5QTH", "DL1ABC"]);
}

#[test]
fn a_correction_shows_a_word_that_had_no_place() {
    // read without its spaces the word is longer than the room
    let mut log = log(&[0]);
    let keyed = over("CQDL1ABCTEST", 1.0, 18.0, &mut Rng::from_seed(37));
    let next = 600.0 + 34.0 + 7.5 * 7.2 * 900.0 / 1280.0;
    read(&mut log, 0, 600.0, &keyed, &[next]);
    assert!(log.lines(&view(), &[], 0.0).is_empty());
    let stamps = (keyed[0].stamp, keyed[keyed.len() - 1].stamp);
    log.on_revision(
        0,
        stamps.0,
        stamps.1,
        &encode("CQ DL1ABC TEST").unwrap(),
        false,
    );
    let now = by_time(log.lines(&view(), &[], 0.0));
    assert_eq!(texts(&now), ["CQ", "DL1ABC", "TEST"]);
}

#[test]
fn a_letter_that_a_correction_added_stays_while_the_next_word_is_keyed() {
    let mut log = log(&[0]);
    let keyed = over("DL1AB TEST", 1.0, 24.0, &mut Rng::from_seed(38));
    read(&mut log, 0, 600.0, &keyed[..6], &[]);
    assert_eq!(texts(&log.lines(&view(), &[], 0.0)), ["DL1AB"]);
    log.on_revision(
        0,
        keyed[0].stamp,
        keyed[5].stamp,
        &encode("DL1ABC ").unwrap(),
        false,
    );
    for k in &keyed[6..10] {
        assert_eq!(texts(&log.lines(&view(), &[], 0.0)), ["DL1ABC"]);
        read(&mut log, 0, 600.0, std::slice::from_ref(k), &[]);
    }
    assert_eq!(texts(&log.lines(&view(), &[], 0.0)), ["DL1ABC"]);
    read(&mut log, 0, 600.0, &keyed[10..], &[]);
    assert_eq!(texts(&log.lines(&view(), &[], 0.0)), ["DL1ABC", "TEST"]);
}

/// What the log of [`a_word_stays_where_it_is_as_long_as_it_is_on_the_picture`] is told.
enum Say {
    Key(f64, Keyed),
    /// Between these stamps the text is this one.
    Correct(f64, f64, &'static str),
}

/// Overs, and how the context corrects some of them.
const TEXTS: [(&str, Option<&str>); 9] = [
    ("CQ TEST DL1ABC DL1ABC TEST", None),
    ("SP9EPS 5NN 1481", Some("SP9EPS 5NN 148")),
    ("KTEST SP5QTH", Some("TEST SP5QTH")),
    ("GM UR RST 599 599 NAME JOHN JOHN QTH PARIS HW?", None),
    ("CQTESTOK2QT", Some("CQ TEST OK2QT")),
    ("TU DL1 ABC TEST", Some("TU DL1ABC TEST")),
    (
        "R R TNX FER RPRT UR 579 579 OP ANDY",
        Some("R R TNX FER RPRT UR 579 57 OP ANDY"),
    ),
    ("G3XYZ DE LY5W LY5W K", None),
    ("E E QRZ? K1AR", Some("QRZ? K1AR")),
];

/// The band for seven minutes at 8 rows a second on the low picture of the ragchew view, and at 16 on that of the contest: five stations, one of them
/// from the second minute on, and signals that nobody reads. The operator chooses another station every seven seconds, the context corrects words,
/// the log forgets what is older than five minutes. A line that stands is drawn where it was until it leaves the picture; only a more important word
/// of its own station takes its place, or the correction of it.
#[test]
fn a_word_stays_where_it_is_as_long_as_it_is_on_the_picture() {
    const ROW_S: f64 = 0.032;
    const STATIONS: [(f64, f64); 5] = [
        (380.0, 0.0),
        (520.0, 0.0),
        (610.0, 100.0),
        (820.0, 0.0),
        (1150.0, 0.0),
    ];
    for (rows_s, high, seed) in [(8.0, 66.0, 41), (16.0, 106.0, 42)] {
        let mut rng = Rng::from_seed(seed);
        let end_s = 420.0;
        let mut says: Vec<(f64, u32, Say)> = Vec::new();
        for (c, (hz, from)) in (0u32..).zip(STATIONS) {
            let mut t = from + 1.0 + 5.0 * rng.f64();
            while t < end_s {
                let (text, corrected) = TEXTS[rng.int_range(0, TEXTS.len() as i64) as usize];
                let keyed = over(text, t, 18.0 + 18.0 * rng.f64(), &mut rng);
                let last = keyed[keyed.len() - 1];
                if let Some(to) = corrected {
                    let (a, b) = (keyed[0].stamp, last.stamp);
                    says.push((b + 0.5 + 3.0 * rng.f64(), c, Say::Correct(a, b, to)));
                }
                says.extend(
                    keyed
                        .iter()
                        .map(|k| (k.stamp + LATE_S, c, Say::Key(hz, *k))),
                );
                t = last.end + 0.3 + 6.0 * rng.f64() * rng.f64();
            }
        }
        says.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut says = says.into_iter().peekable();
        let ids: Vec<u32> = (0..5).collect();
        let mut log = log_of(&ids);
        log.set_picture_speed(0.0, rows_s);
        let mut picture = ColumnTimes::new(256);
        let (mut group, mut start_s) = (0, 0.0);
        let row_h = high / 256.0;
        let (mut stood, mut drawn): (Vec<PictureLine>, Vec<(u32, f64)>) = (Vec::new(), Vec::new());
        let (mut begun, mut taken) = (0, 0);
        for n in 0..(end_s / ROW_S) as usize {
            let now = n as f64 * ROW_S;
            if (n as f64 * rows_s * ROW_S) as usize != group {
                picture.push(start_s);
                (group, start_s) = ((n as f64 * rows_s * ROW_S) as usize, now);
            }
            // two signals that nobody reads: one is there from the third minute on, between two stations
            let mut heard = vec![700.0];
            heard.extend((now > 180.0).then_some(900.0));
            heard.extend(STATIONS.iter().filter(|s| now > s.1).map(|s| s.0));
            log.on_heard(now, &heard);
            let mut corrected = Vec::new();
            while let Some((_, c, say)) = says.next_if(|s| s.0 <= now) {
                match say {
                    Say::Key(hz, k) => feed(&mut log, c, hz, &[k]),
                    Say::Correct(a, b, text) => {
                        log.on_revision(c, a, b, &encode(text).unwrap(), false);
                        corrected.push(c);
                    }
                }
            }
            if n % 3 > 0 && corrected.is_empty() {
                continue;
            }
            let v = LineView {
                row_h,
                front: vec![(now / 7.0) as u32 % 5],
                ..view()
            };
            let Some(from_s) = picture.first_s() else {
                continue;
            };
            let lines = log.lines(&v, &[], from_s);
            let down = |l: &PictureLine| {
                let x = picture.x_of(l.at_s, 1.0 / rows_s)?;
                Some((256.0 - x - l.ahead) * row_h)
            };
            // the last row aside: the list and the picture round differently there
            let on = |l: &PictureLine| down(l).is_some_and(|y| y - LINE_H / 2.0 < high - row_h);
            let is = |a: &PictureLine, b: &PictureLine| a.channel == b.channel && a.at_s == b.at_s;
            for old in stood
                .iter()
                .filter(|l| on(l) && !corrected.contains(&l.channel))
            {
                let Some(l) = lines.iter().find(|l| is(l, old)) else {
                    // a more important word came: into a line of its own near this one, or to the end of the line before it
                    let chosen = v.front.contains(&old.channel);
                    let rank_of = |w: &LineWord| rank(w.kind, chosen);
                    let more = lines.iter().filter(|l| l.channel == old.channel).any(|l| {
                        let words = stood.iter().find(|o| is(o, l)).map_or(0, |o| o.words.len());
                        l.words[words..].iter().any(|w| rank_of(w) > 0)
                    });
                    assert!(more, "{now}: {} is gone", text(old));
                    taken += 1;
                    continue;
                };
                assert_eq!(l.ahead, old.ahead, "{now}: {} moved", text(old));
                assert!(
                    text(l).starts_with(&text(old)),
                    "{now}: {} is {}",
                    text(old),
                    text(l)
                );
                let left = l.x == old.x || (l.x < old.x && l.words.len() > old.words.len());
                assert!(left, "{now}: {} moved", text(old));
            }
            let size = (v.letter_w, row_h, high);
            let depth = |t: f64| Some((256.0 - picture.x_of(t, 1.0 / rows_s)?) * row_h);
            let places = line_places(&lines, size, &[], depth);
            for (i, l) in lines.iter().enumerate().filter(|(_, l)| on(l)) {
                let shown = places.iter().any(|p| p.0 == i);
                let before = drawn.contains(&(l.channel, l.at_s));
                assert!(shown || !before, "{now}: {} went out", text(l));
                assert!(
                    shown || down(l).unwrap() < LINE_TOP,
                    "{now}: {} is not drawn",
                    text(l)
                );
                if shown && !before {
                    drawn.push((l.channel, l.at_s));
                    begun += 1;
                }
            }
            stood = lines;
        }
        // a picture without words would prove nothing, nor would one where nothing gives way
        println!("{rows_s} rows a second: {begun} lines, {taken} gave way");
        assert!(begun > 200 && taken > 0 && taken * 10 < begun);
    }
}

#[test]
fn a_picture_that_is_none_has_no_lines() {
    let mut log = log(&[0]);
    read(
        &mut log,
        0,
        600.0,
        &over("DL1ABC", 1.0, 25.0, &mut Rng::from_seed(33)),
        &[],
    );
    for v in [
        LineView {
            width: 0.0,
            ..view()
        },
        LineView {
            letter_w: 0.0,
            ..view()
        },
        LineView {
            hi_hz: 300.0,
            ..view()
        },
        LineView {
            row_h: f64::NAN,
            ..view()
        },
    ] {
        assert!(log.lines(&v, &[], 0.0).is_empty());
    }
    assert_eq!(log.lines(&view(), &[], 0.0).len(), 1);
    log.clear();
    assert!(log.lines(&view(), &[], 0.0).is_empty());
}

/// A line of one word of `n` letters.
fn line(x: f64, at_s: f64, ahead: f64, n: usize) -> PictureLine {
    let letter = LineLetter {
        text: "E",
        uncertain: false,
    };
    PictureLine {
        channel: 0,
        x,
        at_s,
        ahead,
        words: vec![LineWord {
            kind: LetterKind::Plain,
            hz: 600.0,
            letters: vec![letter; n],
        }],
    }
}

#[test]
fn a_line_that_touches_something_is_not_drawn() {
    let size = (7.0, 0.5, 100.0);
    // the time 0 is at the top edge, a second is 10 points
    let at = |lines: &[PictureLine], taken: &[[f64; 4]]| {
        line_places(lines, size, taken, |t| Some(t * 10.0))
    };
    let lines = [
        line(10.0, 5.0, 0.0, 6),
        line(10.0, 5.0, 28.0, 6), // 28 rows are 14 points: right above the first
        line(45.0, 5.5, 0.0, 2),  // over the end of the first
        line(60.0, 5.0, 0.0, 2),
    ];
    assert_eq!(at(&lines, &[]), [(0, 50.0), (1, 36.0), (3, 50.0)]);
    // a label at the scale from 86 points on
    let label = [[0.0, 86.0, 30.0, 100.0]];
    assert_eq!(at(&[line(10.0, 7.9, 0.0, 6)], &label), [(0, 79.0)]);
    assert!(at(&[line(10.0, 7.95, 0.0, 6)], &label).is_empty());
    assert_eq!(at(&[line(31.0, 9.0, 0.0, 6)], &label).len(), 1);
    // at the top edge a line stays whole, or it waits until the one before it has gone on: 21 points, to the nearest row
    let two = |t: f64| [line(10.0, t + 1.8, 0.0, 6), line(10.0, t, 0.0, 6)];
    assert_eq!(at(&two(0.2), &[]), [(0, 20.0)]);
    assert_eq!(at(&two(0.25), &[]), [(0, 20.5), (1, 7.0)]);
    assert_eq!(at(&two(0.9), &[]), [(0, 27.0), (1, 9.0)]);
    // two lines a step apart are so on a picture of whole rows only to the nearest row
    let near = |gap: f64| {
        at(
            &[line(10.0, 5.0, 0.0, 6), line(10.0, 5.0 - gap, 0.0, 6)],
            &[],
        )
        .len()
    };
    assert_eq!((near(1.36), near(1.34)), (2, 1));
    // below the picture, and at a time whose row is not known
    assert_eq!(at(&[line(10.0, 10.6, 0.0, 6)], &[]).len(), 1);
    assert!(at(&[line(10.0, 10.8, 0.0, 6)], &[]).is_empty());
    assert!(line_places(&lines, size, &[], |_| None).is_empty());
    assert!(line_places(&lines, size, &[], |_| Some(f64::NAN)).is_empty());
}
