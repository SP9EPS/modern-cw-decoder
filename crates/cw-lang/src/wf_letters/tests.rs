use super::*;
use cw_core::rng::Rng;
use cw_core::token::encode;

/// The width of a letter, columns: 7.2 points on a picture 757 points wide.
const W: f64 = 7.2 * 256.0 / 757.0;
/// The lags of the stamps of the neural decoder by the speed, dots: the 5th, 50th and 95th percentile inside a word and at its last
/// letter, on the clips of FUNC6.1 (`docs/results/func6-czas-liter.md`).
const LAGS: [(f64, [f64; 3], [f64; 3]); 5] = [
    (12.0, [2.31, 3.11, 3.19], [1.99, 2.15, 2.79]),
    (20.0, [2.92, 3.18, 3.32], [2.92, 3.32, 6.92]),
    (28.0, [2.91, 3.20, 4.24], [4.40, 6.38, 6.91]),
    (36.0, [2.85, 3.25, 4.77], [5.09, 6.05, 6.69]),
    (45.0, [2.81, 3.21, 5.21], [5.41, 6.01, 6.61]),
];
/// The same of the stamp of the space after a word, from the end of its last letter, at every speed (`docs/results/func6-uklad-liter.md`).
const SPACE_LAGS: [f64; 3] = [7.75, 8.20, 9.18];
/// Overs as on the band.
const OVERS: [&str; 10] = [
    "CQ TEST DL1ABC DL1ABC TEST",
    "SP9EPS 5NN 1481",
    "GM UR RST 599 599 NAME JOHN JOHN QTH PARIS HW? + EA9JSR DE PA2HJF <KN>",
    "TU DL1ABC TEST",
    "CQ OK2QT UP",
    "R R TNX FER RPRT UR 579 579 OP ANDY = RIG 100W ANT DIPOLE = WX SUNNY TEMP 29C",
    "UR 5NN 2817 2817",
    "G3XYZ DE LY5W LY5W K",
    "FB TNX INFO = QSL VIA BURO OK? AC3HKI DE UX2OGD <KN>",
    "QRZ? K1AR",
];

fn view() -> LetterView {
    LetterView {
        letter_cols: W,
        height: 124.0,
        lo_hz: 300.0,
        hi_hz: 1200.0,
        letter_h: 13.2,
        row_h: 10.5,
        uncertain_below: 0.6,
        unreadable_below: Some(0.3),
        revised: true,
        front: Vec::new(),
    }
}

/// A keyed letter: its token, start and end, and the stamp the decoder would give it.
#[derive(Clone, Copy, Debug)]
pub(super) struct Keyed {
    pub(super) token: u8,
    pub(super) start: f64,
    pub(super) end: f64,
    pub(super) stamp: f64,
}

/// The lag of a stamp, dots, for `u` in `0..1`.
fn lag(wpm: f64, last: bool, u: f64) -> f64 {
    let row = LAGS.iter().find(|r| r.0 >= wpm).unwrap_or(&LAGS[4]);
    between(if last { row.2 } else { row.1 }, u)
}

/// The percentile `u` in `0..1` of a spread given by its 5th, 50th and 95th.
fn between(q: [f64; 3], u: f64) -> f64 {
    if u < 0.5 {
        q[0] + (q[1] - q[0]) * u * 2.0
    } else {
        q[1] + (q[2] - q[1]) * (u - 0.5) * 2.0
    }
}

/// `text` keyed from `t` on at `wpm`, spaces included.
pub(super) fn key(text: &str, t: f64, wpm: f64, rng: &mut Rng) -> Vec<Keyed> {
    let dot = 1.2 / wpm;
    let tokens = encode(text).unwrap();
    let mut out = Vec::new();
    let mut t = t;
    for (i, &token) in tokens.iter().enumerate() {
        if token == SPACE {
            let end = t - 3.0 * dot; // of the letter before it
            t += 4.0 * dot; // 3 of the 7 dots came after the letter
            out.push(Keyed {
                token,
                start: t,
                end: t,
                stamp: end + between(SPACE_LAGS, rng.f64()) * dot,
            });
            continue;
        }
        let end = t + length_dots(token) * dot;
        let last = tokens.get(i + 1).is_none_or(|&n| n == SPACE);
        out.push(Keyed {
            token,
            start: t,
            end,
            stamp: end + lag(wpm, last, rng.f64()) * dot,
        });
        t = end + 3.0 * dot;
    }
    // the stamps of a decoder never go back
    for i in 1..out.len() {
        out[i].stamp = out[i].stamp.max(out[i - 1].stamp);
    }
    out
}

/// A log whose `channels` are open, with the stamps of the neural decoder.
pub(super) fn log_of(channels: &[u32]) -> LetterLog {
    let mut log = LetterLog::new();
    for &c in channels {
        log.on_opened(c, Stamp::AfterEnd);
    }
    log
}

pub(super) fn feed(log: &mut LetterLog, channel: u32, hz: f64, keyed: &[Keyed]) {
    for k in keyed {
        let ch = DecodedChar::new(k.token, k.stamp, 0.95);
        log.on_char(channel, &ch, hz);
    }
}

/// The words of the picture as text.
fn texts(words: &[PictureWord]) -> Vec<String> {
    words
        .iter()
        .map(|w| w.letters.iter().map(|l| l.text).collect())
        .collect()
}

/// The places of the shown letters of `log`, columns, by station, with the text of the letter.
fn places(log: &LetterLog, v: &LetterView) -> Vec<(u32, &'static str, f64)> {
    log.layout(v, &[], f64::MIN_POSITIVE)
        .iter()
        .flat_map(|w| {
            let at = log.speed.column(w.at_s);
            w.letters
                .iter()
                .map(move |l| (w.channel, l.text, at + l.ahead))
        })
        .collect()
}

/// `n` overs keyed from `t` on at `wpm`, two seconds apart. The scenes stay shorter than [`KEEP_S`].
fn key_overs(n: usize, t: f64, wpm: f64, rng: &mut Rng) -> Vec<Keyed> {
    let mut out = Vec::new();
    let mut t = t;
    for text in OVERS.iter().cycle().take(n) {
        if !out.is_empty() {
            // the decoder gives the space with the first letter of the next over
            out.push(Keyed {
                token: SPACE,
                start: t,
                end: t,
                stamp: t,
            });
        }
        out.extend(key(text, t, wpm, rng));
        t = out[out.len() - 1].end + 2.0;
    }
    out
}

/// `(shown, over its own signal)` as shares: of the letters keyed and of the letters shown. A letter is over its own signal when it
/// stands on its marks or in the nearer half of the gap at either side.
fn shares(log: &LetterLog, v: &LetterView, keyed: &[Keyed], wpm: f64) -> (f64, f64) {
    let letters: Vec<&Keyed> = keyed.iter().filter(|k| k.token != SPACE).collect();
    let half = 1.5 * 1.2 / wpm;
    let col = |t: f64| log.speed.column(t);
    let shown = places(log, v);
    let own = shown
        .iter()
        .filter(|(_, text, x)| {
            letters.iter().any(|k| {
                token_str(k.token) == Some(text)
                    && *x >= col(k.start - half)
                    && *x <= col(k.end + half)
            })
        })
        .count();
    (
        shown.len() as f64 / letters.len() as f64,
        own as f64 / shown.len().max(1) as f64,
    )
}

#[test]
fn the_middle_of_a_letter_follows_the_kind_of_the_stamp_and_the_speed() {
    let t = |s: &str| encode(s).unwrap()[0];
    assert_eq!(length_dots(t("E")), 1.0);
    assert_eq!(length_dots(t("T")), 3.0);
    assert_eq!(length_dots(t("0")), 19.0);
    assert_eq!(length_dots(t("<SK>")), 15.0);
    assert_eq!(length_dots(SPACE), UNKNOWN_DOTS);
    // K with dots of 50 ms: the letter has 9 of them
    let near = |a: f64, b: f64| assert!((a - b).abs() < 1e-9, "{a} {b}");
    near(
        middle_s(t("K"), 10.0, 0.05, Stamp::AfterEnd),
        10.0 - 7.5 * 0.05,
    );
    near(
        middle_s(t("K"), 10.0, 0.05, Stamp::Start),
        10.0 + 4.5 * 0.05,
    );
}

#[test]
fn the_length_of_a_dot_comes_from_the_letters_of_the_station() {
    let near = |st: &Station, dot_s: f64, by: f64| {
        assert!((st.dot_s() / dot_s - 1.0).abs() < by, "{}", st.dot_s());
    };
    near(&Station::default(), 0.048, 1e-9); // 25 WPM before anything is known
    for (wpm, stamp) in [
        (12.0, Stamp::AfterEnd),
        (30.0, Stamp::AfterEnd),
        (12.0, Stamp::Start),
        (30.0, Stamp::Start),
    ] {
        let mut log = LetterLog::new();
        log.on_opened(0, stamp);
        let keyed = key_overs(3, 1.0, wpm, &mut Rng::from_seed(11));
        let mut spaces = 0;
        for (i, k) in keyed.iter().enumerate() {
            let t = if stamp == Stamp::Start {
                k.start
            } else {
                k.stamp
            };
            log.on_char(0, &DecodedChar::new(k.token, t, 0.9), 600.0);
            spaces += usize::from(k.token == SPACE);
            // known from the second letter of the first word on, and never far off after that
            if i > 0 {
                assert!(!log.stations[&0].dots.is_empty());
                near(&log.stations[&0], 1.2 / wpm, 0.35);
            }
        }
        assert!(spaces > 3);
        near(&log.stations[&0], 1.2 / wpm, 0.25);
        // a letter that was missed, two stamps at the same moment and a stamp that is no time do not matter
        let t = keyed[keyed.len() - 1].stamp + 0.1;
        for (k, dt) in [(0, 0.0), (1, 0.0), (2, 1.6), (3, f64::NAN)] {
            let ch = DecodedChar::new(keyed[k].token, t + dt, 0.9);
            log.on_char(0, &ch, 600.0);
        }
        near(&log.stations[&0], 1.2 / wpm, 0.35);
        // another station on the same channel after the pause: its speed is known within a few letters
        let other = key("CQ DE DL1ABC", t + 5.0, 20.0, &mut Rng::from_seed(12));
        for k in &other {
            let t = if stamp == Stamp::Start {
                k.start
            } else {
                k.stamp
            };
            log.on_char(0, &DecodedChar::new(k.token, t, 0.9), 600.0);
        }
        near(&log.stations[&0], 0.06, 0.25);
        log.on_closed(0);
        near(&log.stations[&0], 0.048, 1e-9);
    }
}

#[test]
fn the_columns_of_a_picture_whose_speed_changed_stand_side_by_side() {
    let mut m = SpeedMap::default();
    assert!(m.set(0.0, 4.0));
    assert!(!m.set(5.0, 4.0), "the same speed is no change");
    assert!(m.set(10.0, 8.0));
    assert!(m.set(20.0, 2.0));
    for (t, c) in [
        (0.0, 0.0),
        (10.0, 40.0),
        (15.0, 80.0),
        (20.0, 120.0),
        (30.0, 140.0),
    ] {
        assert!((m.column(t) - c).abs() < 1e-9, "{t}: {}", m.column(t));
        assert!((m.time(c) - t).abs() < 1e-9, "{c}: {}", m.time(c));
    }
    // a time before the first part counts at its speed
    assert!((m.column(-1.0) + 4.0).abs() < 1e-9);
    // a change of mind at the same moment takes the place of the first choice
    assert!(m.set(20.0, 16.0));
    assert!((m.column(21.0) - 136.0).abs() < 1e-9);
    // nonsense is ignored
    assert!(!m.set(30.0, 0.0));
    assert!(!m.set(f64::NAN, 4.0));
    // the forgotten parts do not move the others
    let before = m.column(25.0);
    m.forget_before(12.0);
    assert_eq!(m.parts.len(), 2);
    assert!((m.column(25.0) - before).abs() < 1e-9);
}

#[test]
fn a_moment_is_found_on_the_columns_of_the_picture() {
    let mut p = ColumnTimes::new(2);
    assert_eq!(p.x_of(1.0, 0.25), None, "nothing on the picture yet");
    assert_eq!(p.first_s(), None);
    p.push(10.0);
    assert_eq!(p.first_s(), Some(10.0));
    assert!((p.x_of(10.0, 0.5).unwrap() - 1.0).abs() < 1e-9);
    for t in [10.25, 10.5, 11.0, 12.0] {
        p.push(t);
    }
    // the picture shows the columns 11.0 and 12.0; 10.25 and 10.5 have left it, 10.0 is forgotten
    assert_eq!(p.first_s(), Some(11.0));
    assert_eq!(p.x_of(10.2, 0.25), None);
    let near = |t: f64, x: f64| {
        let got = p.x_of(t, 0.5).unwrap();
        assert!((got - x).abs() < 1e-9, "{t}: {got}");
    };
    near(10.25, -2.0);
    near(10.375, -1.5);
    near(10.75, -0.5);
    near(11.5, 0.5);
    near(12.25, 1.5); // inside the newest one, whose length is given
    p.forget();
    assert_eq!((p.x_of(11.0, 0.5), p.first_s()), (None, None));
    p.push(20.0);
    assert!(
        (p.x_of(20.0, 0.5).unwrap() - 1.0).abs() < 1e-9,
        "at the right edge"
    );
}

#[test]
fn a_slow_and_a_usual_station_show_every_letter_over_its_signal() {
    for (wpm, overs, least) in [(12.0, 6, 0.97), (25.0, 10, 0.94)] {
        let mut rng = Rng::from_seed(61);
        let mut log = log_of(&[0]);
        let keyed = key_overs(overs, 1.0, wpm, &mut rng);
        feed(&mut log, 0, 600.0, &keyed);
        let (shown, own) = shares(&log, &view(), &keyed, wpm);
        assert_eq!(shown, 1.0, "{wpm} WPM");
        assert!(own >= least, "{wpm} WPM: {own}");
    }
}

#[test]
fn a_fast_station_loses_words_but_not_its_callsigns() {
    let mut rng = Rng::from_seed(62);
    let mut log = log_of(&[0]);
    let keyed = key_overs(20, 1.0, 45.0, &mut rng);
    feed(&mut log, 0, 600.0, &keyed);
    log.on_closed(0);
    let (shown, own) = shares(&log, &view(), &keyed, 45.0);
    assert!((0.80..1.0).contains(&shown), "{shown}");
    assert!(own >= 0.70, "{own}");
    let sent = OVERS
        .iter()
        .flat_map(|o| o.split(' '))
        .filter(|w| classify_masked(w, w) == WordKind::Call)
        .count()
        * 2;
    let words = log.layout(&view(), &[], 0.0);
    let calls = words.iter().filter(|w| w.kind == LetterKind::Call).count();
    assert_eq!(calls, sent, "all callsigns stay");
}

/// Feeds letter by letter and checks what must hold at every step: neighbours a width apart, every letter near its signal, and no
/// jump of a letter that was shown.
#[test]
fn letters_never_overlap_and_a_shown_letter_moves_by_at_most_half_a_width() {
    for (seed, wpm, cols) in [
        (1, 25.0, W),
        (2, 45.0, W),
        (3, 38.0, 2.0 * W),
        (4, 20.0, 3.0 * W),
    ] {
        let mut rng = Rng::from_seed(seed);
        let mut log = log_of(&[0]);
        let keyed = key_overs(10, 1.0, wpm, &mut rng);
        let mut first: BTreeMap<usize, f64> = BTreeMap::new();
        let mut read = 0;
        for k in &keyed {
            feed(&mut log, 0, 600.0, std::slice::from_ref(k));
            read += usize::from(k.token != SPACE);
            // the letters of the log, first to last, with the places of those shown
            let st = &log.stations[&0];
            let words = words_of(
                &st.reading(true),
                log.ends.is_open(0),
                &[],
                &FastTurns::default(),
            );
            let mut line = Line::new(cols);
            let mut all = Vec::new();
            for (i, w) in words.iter().enumerate() {
                let l: Vec<Want> = w
                    .letters
                    .iter()
                    .map(|l| Want {
                        x: log.speed.column(l.at_s),
                        signal: log.speed.column(l.at_s - l.late_s),
                        width: 1.0,
                    })
                    .collect();
                line.add(i, &l, w.kind, w.done);
                all.push(l);
            }
            assert_eq!(all.iter().map(Vec::len).sum::<usize>(), read);
            for p in line.put.windows(2) {
                assert!(
                    p[1].x - p[0].x >= line.step(&p[0], p[1].width, p[1].word) - 1e-9,
                    "two letters overlap"
                );
            }
            let mut before = 0;
            for (i, l) in all.iter().enumerate() {
                let put: Vec<&Put> = line.put.iter().filter(|p| p.word == i).collect();
                assert!(
                    put.is_empty() || put.len() == l.len(),
                    "a word is shown whole or not at all"
                );
                for (k, p) in put.iter().enumerate() {
                    let was = *first.entry(before + k).or_insert(p.x);
                    assert!(
                        (was - p.x).abs() <= MAX_SHIFT * cols + 1e-9,
                        "a letter jumped"
                    );
                    if p.kind == LetterKind::Plain {
                        assert!(p.x - l[k].x <= LIMIT * cols + 1e-9, "too far to the right");
                    }
                }
                // a word that is shown again after it was hidden (a finished callsign) starts anew
                if put.is_empty() {
                    first.retain(|k, _| !(before..before + l.len()).contains(k));
                }
                before += l.len();
            }
        }
    }
}

#[test]
fn after_a_change_of_the_speed_each_part_of_the_picture_is_filled_by_its_own_columns() {
    let mut rng = Rng::from_seed(64);
    let mut log = log_of(&[0]);
    log.set_picture_speed(0.0, 4.0);
    let keyed = key_overs(10, 1.0, 25.0, &mut rng);
    let turn = keyed[keyed.len() / 2].end;
    let (slow, fast): (Vec<Keyed>, Vec<Keyed>) = keyed.iter().partition(|k| k.stamp < turn);
    feed(&mut log, 0, 600.0, &slow);
    let before = places(&log, &view());
    log.set_picture_speed(turn, 8.0);
    feed(&mut log, 0, 600.0, &fast);
    let col = log.speed.column(turn);
    let after = places(&log, &view());
    type Places<'a> = Vec<&'a (u32, &'static str, f64)>;
    let (old, new): (Places, Places) = after.iter().partition(|p| p.2 < col - 3.0 * W);
    // the part that was drawn stays as it was
    for (a, b) in before.iter().zip(old.iter()) {
        assert_eq!(a.1, b.1);
        assert!((a.2 - b.2).abs() <= MAX_SHIFT * W + 1e-9);
    }
    let letters = fast.iter().filter(|k| k.token != SPACE).count();
    assert!(
        new.len() as f64 >= 0.95 * letters as f64,
        "{} of {letters}",
        new.len()
    );
    assert!(
        old.len() < slow.iter().filter(|k| k.token != SPACE).count(),
        "4 columns are too few"
    );
}

#[test]
fn a_revision_takes_the_place_of_what_it_replaces() {
    let mut rng = Rng::from_seed(65);
    let mut log = log_of(&[0]);
    let keyed = key("CQ DL1ABL DL1ABC K", 1.0, 25.0, &mut rng);
    feed(&mut log, 0, 600.0, &keyed);
    let raw = places(&log, &view());
    let version = log.version();
    // the seventh to ninth letters: "ABL" of the first callsign becomes "ABC"
    log.on_revision(
        0,
        keyed[3].stamp,
        keyed[8].stamp,
        &encode("DL1ABC").unwrap(),
        false,
    );
    assert_ne!(log.version(), version);
    let now = places(&log, &view());
    assert_eq!(now.len(), raw.len());
    for (a, b) in raw.iter().zip(&now) {
        assert!((a.2 - b.2).abs() < 1e-9, "every letter keeps its place");
    }
    let text = |p: &[(u32, &str, f64)]| p.iter().map(|x| x.1).collect::<String>();
    assert_eq!(text(&raw), "CQDL1ABLDL1ABCK");
    assert_eq!(text(&now), "CQDL1ABCDL1ABCK");
    // the same choice as in the text: the raw reading
    let v = LetterView {
        revised: false,
        ..view()
    };
    assert_eq!(text(&places(&log, &v)), "CQDL1ABLDL1ABCK");
}

#[test]
fn a_letter_the_context_added_stands_between_its_neighbours_and_a_removed_one_goes() {
    let mut rng = Rng::from_seed(66);
    let mut log = log_of(&[0]);
    // slow enough that no letter pushes another
    let keyed = key("SP9PS TEET", 1.0, 12.0, &mut rng);
    feed(&mut log, 0, 600.0, &keyed);
    let raw = places(&log, &view());
    log.on_revision(0, 0.0, 100.0, &encode("SP9EPS TET").unwrap(), false);
    let now = places(&log, &view());
    let text: String = now.iter().map(|x| x.1).collect();
    assert_eq!(text, "SP9EPSTET");
    let (nine, e, p) = (now[2].2, now[3].2, now[4].2);
    assert!(nine < e && e < p);
    assert!(
        ((e - nine) - (p - e)).abs() < W,
        "in the middle, give or take the room"
    );
    assert!((now[0].2 - raw[0].2).abs() < 1e-9 && (now[5].2 - raw[4].2).abs() < 1e-9);
    let words = log.layout(&view(), &[], 0.0);
    assert_eq!(texts(&words), ["SP9EPS", "TET"], "the space stays");
}

#[test]
fn the_letters_a_revision_left_alone_keep_their_marks_as_in_the_text() {
    let mut log = log_of(&[0]);
    let keyed = key("K RIAAUP", 1.0, 12.0, &mut Rng::from_seed(68));
    let conf = [0.9, 1.0, 0.47, 0.27, 0.26, 0.58, 0.73, 0.9];
    for (k, conf) in keyed.iter().zip(conf) {
        log.on_char(0, &DecodedChar::new(k.token, k.stamp, conf), 600.0);
    }
    // the stretch begins with the space, which has the time of the letter after it here; the revised text does not
    log.on_revision(0, keyed[1].stamp, 100.0, &encode("AA2A UP").unwrap(), false);
    let look: Vec<Vec<(&str, bool)>> = log
        .layout(&view(), &[], 0.0)
        .iter()
        .map(|w| w.letters.iter().map(|l| (l.text, l.uncertain)).collect())
        .collect();
    // the first two are the two read, whichever places they take; the text says the same (`crate::revised`)
    assert_eq!(
        look,
        [
            vec![("K", false)],
            vec![("?", true), ("A", true), ("2", false), ("A", false)],
            vec![("U", false), ("P", false)],
        ]
    );
}

/// T67.7: two decoders agree on every letter of a second opinion, also on one that it left as it was.
#[test]
fn every_letter_of_a_second_opinion_is_certain_the_changed_and_the_unchanged_ones() {
    let look = |second: bool| -> Vec<(&'static str, bool)> {
        let mut log = log_of(&[0]);
        let keyed = key("K RIAAUP", 1.0, 12.0, &mut Rng::from_seed(68));
        let conf = [0.9, 1.0, 0.47, 0.27, 0.26, 0.58, 0.73, 0.9];
        for (k, conf) in keyed.iter().zip(conf) {
            log.on_char(0, &DecodedChar::new(k.token, k.stamp, conf), 600.0);
        }
        log.on_revision(0, keyed[1].stamp, 100.0, &encode("RIAAUP").unwrap(), second);
        log.layout(&view(), &[], 0.0)
            .iter()
            .flat_map(|w| w.letters.iter().map(|l| (l.text, l.uncertain)))
            .collect()
    };
    // the context left the letters alone: they keep their doubts (the letters below 0.6 are marked)
    let plain = look(false);
    assert!(plain.iter().any(|l| l.1), "{plain:?}");
    // the second opinion read the same: the letters the network could not read are read, none of them is in doubt
    let second = look(true);
    assert_eq!(second.iter().map(|l| l.0).collect::<String>(), "KRIAAUP");
    assert!(plain.iter().any(|l| l.0 == "?"), "{plain:?}");
    assert!(second.iter().all(|l| !l.1), "{second:?}");
}

/// T67.7: a second opinion of nothing takes the letters away and leaves no word, no gap that joins or splits the rest.
#[test]
fn an_empty_second_opinion_takes_the_letters_away() {
    let mut log = log_of(&[0]);
    let keyed = key("CQ DL1ABC", 1.0, 25.0, &mut Rng::from_seed(69));
    feed(&mut log, 0, 600.0, &keyed);
    let (from, to) = (keyed[0].stamp, keyed.last().unwrap().stamp);
    assert_eq!(texts(&log.layout(&view(), &[], 0.0)), ["CQ", "DL1ABC"]);
    let version = log.version();
    log.on_revision(0, from, to, &[], true);
    assert_ne!(log.version(), version);
    assert!(log.layout(&view(), &[], 0.0).is_empty());
    // the raw reading is still there for the choice of the raw text
    let raw = LetterView {
        revised: false,
        ..view()
    };
    assert_eq!(texts(&log.layout(&raw, &[], 0.0)), ["CQ", "DL1ABC"]);
}

/// T67.7: the network wrote a noise between two transmissions, without a space: what stands beside it when it is gone are two words, as in the text.
#[test]
fn a_noise_that_is_taken_away_leaves_two_words() {
    let mut log = log_of(&[0]);
    let text = [("DL1ABC", 1.0), ("E", 8.0), ("K", 10.0)];
    for (text, at) in text {
        feed(
            &mut log,
            0,
            600.0,
            &key(text, at, 25.0, &mut Rng::from_seed(70)),
        );
    }
    log.on_revision(0, 7.9, 9.5, &[], true);
    log.on_closed(0);
    let words = log.layout(&view(), &[], 0.0);
    assert_eq!(texts(&words), ["DL1ABC", "K"]);
    assert_eq!(words[0].kind, LetterKind::Call);
}

#[test]
fn a_revision_joins_and_splits_words_and_keeps_the_space_before_it() {
    let mut rng = Rng::from_seed(67);
    let mut log = log_of(&[0]);
    // the decoder may stamp the space with the time of the next transmission: the revision covers it
    let keyed = key("K DL1 ABC5NN", 1.0, 25.0, &mut rng);
    feed(&mut log, 0, 600.0, &keyed);
    log.on_revision(
        0,
        keyed[1].stamp,
        100.0,
        &encode("DL1ABC 5NN").unwrap(),
        false,
    );
    log.on_closed(0);
    let words = log.layout(&view(), &[], 0.0);
    assert_eq!(texts(&words), ["K", "DL1ABC", "5NN"]);
    assert_eq!(words[1].kind, LetterKind::Call);
}

#[test]
fn a_revision_without_a_letter_to_hold_on_to_is_shown_too() {
    let mut log = log_of(&[0]);
    feed(
        &mut log,
        0,
        600.0,
        &key("CQ", 1.0, 25.0, &mut Rng::from_seed(1)),
    );
    log.on_revision(0, 10.0, 11.0, &encode("TU").unwrap(), false);
    let words = log.layout(&view(), &[], 0.0);
    assert_eq!(texts(&words), ["CQTU"].map(str::to_string));
    let at = log.speed.column(words[0].at_s) + words[0].letters[3].ahead;
    assert!(at > log.speed.column(10.0) && at < log.speed.column(11.0));
    // nothing breaks on an empty text, an unknown station or times that are no times
    log.on_revision(0, 20.0, 21.0, &[], false);
    log.on_revision(9, 20.0, 21.0, &encode("TU").unwrap(), false);
    log.on_revision(0, f64::NAN, 21.0, &encode("TU").unwrap(), false);
    assert_eq!(log.layout(&view(), &[], 0.0).len(), 1);
}

#[test]
fn the_first_letters_of_a_station_stand_over_their_signal_too() {
    // the speed of a station is known from its second letter on
    for wpm in [12.0, 20.0, 32.0, 45.0] {
        let mut rng = Rng::from_seed(68);
        let (mut letters, mut over) = (0.0, 0.0);
        for text in OVERS {
            let mut log = log_of(&[0]);
            let keyed = key(text.split(' ').next().unwrap(), 1.0, wpm, &mut rng);
            feed(&mut log, 0, 600.0, &keyed);
            letters += keyed.len() as f64;
            over += keyed.len() as f64 * shares(&log, &view(), &keyed, wpm).1;
        }
        assert!(over / letters >= 0.85, "{wpm} WPM: {over} of {letters}");
    }
}

#[test]
fn a_letter_added_to_a_word_moves_no_other_when_it_has_room() {
    // the columns of the picture are not equally long: three or four rows of the decoder at 8 columns a second
    let mut picture = ColumnTimes::new(256);
    let mut group = u64::MAX;
    for row in 0..900u64 {
        if row * 8 * 256 / 8000 != group {
            group = row * 8 * 256 / 8000;
            picture.push(row as f64 * 0.032);
        }
    }
    let mut log = log_of(&[0]);
    let keyed = key("CQ DE DL1ABC DL1ABC K", 1.0, 12.0, &mut Rng::from_seed(2));
    let mut first: Vec<f64> = Vec::new();
    for k in &keyed {
        feed(&mut log, 0, 600.0, std::slice::from_ref(k));
        let words = log.layout(&view(), &[], 0.0);
        let now: Vec<f64> = words
            .iter()
            .flat_map(|w| {
                let at = picture.x_of(w.at_s, 0.125).unwrap();
                w.letters.iter().map(move |l| at + l.ahead)
            })
            .collect();
        for (a, b) in first.iter().zip(&now) {
            assert!((a - b).abs() < 1e-9, "a letter trembled: {a} {b}");
        }
        first = now;
    }
    assert_eq!(first.len(), 17);
}

#[test]
fn nothing_read_is_nothing_shown() {
    let mut log = log_of(&[0]);
    assert!(log.layout(&view(), &[], 0.0).is_empty());
    for t in 0..20 {
        log.on_status(f64::from(t), [(0, 600.0, None), (1, 700.0, Some(3.0))]);
    }
    assert!(log.layout(&view(), &[], 0.0).is_empty());
    // a space is no letter
    log.on_char(0, &DecodedChar::new(SPACE, 20.0, 1.0), 600.0);
    assert!(log.layout(&view(), &[], 0.0).is_empty());
}

#[test]
fn a_channel_that_was_not_announced_has_no_letters() {
    // the receiver of RTTY opens channels too; the log is not told of them
    let mut log = log_of(&[0]);
    let version = log.version();
    feed(
        &mut log,
        5,
        600.0,
        &key("RYRY", 1.0, 25.0, &mut Rng::from_seed(1)),
    );
    log.on_closed(5);
    log.on_revision(5, 0.0, 9.0, &encode("CQ").unwrap(), false);
    assert_eq!(log.version(), version);
    assert!(log.layout(&view(), &[], 0.0).is_empty());
}

#[test]
fn a_callsign_of_a_fast_turn_of_the_dial_is_a_plain_word() {
    let mut rng = Rng::from_seed(68);
    let mut log = log_of(&[0]);
    let keyed = key("SP9ABC K K K K K K K K LZ3GT", 1.0, 20.0, &mut rng);
    feed(&mut log, 0, 600.0, &keyed);
    log.on_closed(0);
    let kinds = |log: &LetterLog| {
        let words = log.layout(&view(), &[], 0.0);
        [words[0].kind, words[words.len() - 1].kind]
    };
    assert_eq!(kinds(&log), [LetterKind::Call; 2]);
    let last = keyed[keyed.len() - 1].stamp;
    let version = log.version();
    log.note_turn(-9.0, last);
    assert_eq!(log.version(), version, "a slow turn changes nothing");
    log.note_turn(-50.0, last);
    assert_eq!(kinds(&log), [LetterKind::Call, LetterKind::Plain]);
    assert!(log.version() > version);
}

#[test]
fn a_callsign_is_one_when_its_word_is_finished_as_in_the_text() {
    let kinds = |log: &LetterLog| -> Vec<LetterKind> {
        log.layout(&view(), &[], 0.0)
            .iter()
            .map(|w| w.kind)
            .collect()
    };
    let keyed = key("DE DL1ABC", 1.0, 25.0, &mut Rng::from_seed(3));
    let mut log = log_of(&[0]);
    feed(&mut log, 0, 600.0, &keyed);
    assert_eq!(kinds(&log), [LetterKind::Plain; 2], "still being keyed");
    // the pause ends it (the rule of the text), and so does the closing of the channel
    let mut quiet = log.clone();
    let version = quiet.version();
    for k in 0..8 {
        quiet.on_status(keyed[8].stamp + 0.5 * f64::from(k), [(0, 600.0, None)]);
    }
    assert_eq!(kinds(&quiet), [LetterKind::Plain, LetterKind::Call]);
    assert_ne!(quiet.version(), version);
    log.on_closed(0);
    assert_eq!(kinds(&log), [LetterKind::Plain, LetterKind::Call]);
}

#[test]
fn an_uncertain_letter_is_marked_and_an_unreadable_one_is_a_question_mark() {
    let mut log = log_of(&[0]);
    let keyed = key("DL1ABC ", 1.0, 20.0, &mut Rng::from_seed(4));
    for (k, conf) in keyed.iter().zip([0.9, 0.5, 0.1, 0.9, 0.9, 0.9]) {
        log.on_char(0, &DecodedChar::new(k.token, k.stamp, conf), 600.0);
    }
    log.on_closed(0);
    let word = &log.layout(&view(), &[], 0.0)[0];
    let look: Vec<(&str, bool)> = word.letters.iter().map(|l| (l.text, l.uncertain)).collect();
    assert_eq!(
        look,
        [
            ("D", false),
            ("L", true),
            ("?", true),
            ("A", false),
            ("B", false),
            ("C", false)
        ]
    );
    // without its only digit it is no callsign, the rule of the text
    assert_eq!(word.kind, LetterKind::Plain);
    let v = LetterView {
        unreadable_below: None,
        uncertain_below: 0.05,
        ..view()
    };
    assert_eq!(texts(&log.layout(&v, &[], 0.0)), ["DL1ABC"]);
    // a `?` in the place of a letter is uncertain whatever the other limit is; one that was sent is as certain as it was read
    let v = LetterView {
        uncertain_below: 0.05,
        ..view()
    };
    let marked = |log: &LetterLog, v: &LetterView| -> Vec<bool> {
        let words = log.layout(v, &[], 0.0);
        words[0].letters.iter().map(|l| l.uncertain).collect()
    };
    assert_eq!(marked(&log, &v), [false, false, true, false, false, false]);
    let mut log = log_of(&[0]);
    let sent = key("QRZ? ", 1.0, 20.0, &mut Rng::from_seed(4));
    feed(&mut log, 0, 600.0, &sent);
    assert_eq!(texts(&log.layout(&view(), &[], 0.0)), ["QRZ?"]);
    assert_eq!(marked(&log, &view()), [false; 4]);
}

#[test]
fn the_own_callsign_is_what_the_alarm_marked() {
    let mut log = log_of(&[0]);
    let keyed = key("CQ SP9EPS K", 1.0, 25.0, &mut Rng::from_seed(5));
    feed(&mut log, 0, 600.0, &keyed);
    let mark = |channel, kind| Highlight {
        channel,
        t_start: keyed[3].stamp,
        t_end: keyed[8].stamp,
        kind,
    };
    let kinds = |h: &[Highlight]| -> Vec<LetterKind> {
        log.layout(&view(), h, 0.0).iter().map(|w| w.kind).collect()
    };
    use LetterKind::{Call, Own, Plain};
    assert_eq!(kinds(&[mark(0, OwnCallKind::Exact)]), [Plain, Own, Plain]);
    // a likeness is no own callsign, and the mark of another station does not count
    assert_eq!(kinds(&[mark(0, OwnCallKind::Near)]), [Plain, Call, Plain]);
    assert_eq!(kinds(&[mark(1, OwnCallKind::Exact)]), [Plain, Call, Plain]);
}

#[test]
fn a_callsign_that_did_not_fit_takes_the_place_of_the_words_before_it() {
    // letters 1 column apart and 3 columns wide: nothing fits side by side
    let at = |from: f64, n: usize| -> Vec<Want> {
        (0..n)
            .map(|i| Want {
                x: from + i as f64,
                signal: from + i as f64,
                width: 1.0,
            })
            .collect()
    };
    let shown = |l: &Line| -> Vec<usize> {
        let mut w: Vec<usize> = l.put.iter().map(|p| p.word).collect();
        w.dedup();
        w
    };
    let mut line = Line::new(3.0);
    line.add(0, &at(0.0, 2), LetterKind::Plain, true);
    line.add(1, &at(4.0, 5), LetterKind::Plain, false);
    assert_eq!(shown(&line), [0], "a word still being keyed waits");
    let mut line = Line::new(3.0);
    line.add(0, &at(0.0, 2), LetterKind::Plain, true);
    line.add(1, &at(4.0, 5), LetterKind::Call, true);
    assert_eq!(shown(&line), [1]);
    // around its signal, whose middle is column 6
    assert!((line.put[2].x - 6.0).abs() < 1e-9);
    // the next callsign has room beside it only when that is not too far
    let mut near = Line {
        put: line.put.clone(),
        w: 3.0,
    };
    near.add(2, &at(19.0, 5), LetterKind::Call, true);
    assert_eq!(shown(&near), [1, 2]);
    assert!(near.put[5].x - near.put[4].x >= 1.6 * 3.0 - 1e-9);
    let mut far = Line {
        put: line.put.clone(),
        w: 3.0,
    };
    far.add(2, &at(9.0, 5), LetterKind::Call, true);
    assert_eq!(shown(&far), [1], "never on top of another callsign");
    // the own callsign goes before every other
    far.add(3, &at(9.0, 5), LetterKind::Own, true);
    assert_eq!(shown(&far), [3]);
}

#[test]
fn letters_spread_evenly_when_they_are_too_close() {
    let x = spread(&[(10.0, 1.0), (10.0, 1.0), (10.0, 1.0)], 2.0);
    assert_eq!(x.len(), 3);
    for (a, b) in x.iter().zip([8.0, 10.0, 12.0]) {
        assert!((a - b).abs() < 1e-9, "{x:?}");
    }
    // letters with room stay where they are; a wide one needs more
    let x = spread(&[(0.0, 1.0), (10.0, 1.0), (11.0, 4.0)], 2.0);
    assert!(
        (x[0]).abs() < 1e-9 && (x[2] - x[1] - 5.0).abs() < 1e-9,
        "{x:?}"
    );
    assert!((x[1] + x[2] - 21.0).abs() < 1e-9, "{x:?}");
    assert!(spread(&[], 2.0).is_empty());
}

/// Two stations `dhz` apart keying at the same time; the texts of the words shown, by station.
fn two(dhz: f64, front: &[u32], a: &str, b: &str) -> Vec<(u32, String)> {
    let mut rng = Rng::from_seed(6);
    let mut log = log_of(&[4, 7]);
    for (ch, text, t, hz) in [(4, a, 1.0, 800.0), (7, b, 1.1, 800.0 + dhz)] {
        let keyed = key(text, t, 25.0, &mut rng);
        feed(&mut log, ch, hz, &keyed);
        log.on_closed(ch);
    }
    let v = LetterView {
        front: front.to_vec(),
        ..view()
    };
    log.layout(&v, &[], 0.0)
        .iter()
        .map(|w| (w.channel, w.letters.iter().map(|l| l.text).collect()))
        .collect()
}

#[test]
fn of_two_close_stations_the_more_important_word_stays() {
    let count = |w: &[(u32, String)], ch: u32| w.iter().filter(|x| x.0 == ch).count();
    // both have room when their traces are 10.5 points apart: 76 Hz
    for hz in [200.0, 77.0] {
        let far = two(hz, &[], "UR RST 5NN", "GM OM TU");
        assert_eq!((count(&far, 4), count(&far, 7)), (3, 3), "{hz} Hz");
    }
    // closer than that the station that came first keeps its line, whole
    for hz in [75.0, 40.0] {
        let near = two(hz, &[], "UR RST 5NN", "GM OM TU");
        assert_eq!((count(&near, 4), count(&near, 7)), (3, 0), "{hz} Hz");
    }
    // the chosen station goes first
    let chosen = two(40.0, &[7], "UR RST 5NN", "GM OM TU");
    assert_eq!((count(&chosen, 4), count(&chosen, 7)), (0, 3));
    // and a callsign before a plain word
    let call = two(40.0, &[], "UR RST 5NN", "TU DL1ABC");
    assert!(call.contains(&(7, "DL1ABC".to_string())), "{call:?}");
    assert!(!call.contains(&(4, "RST".to_string())), "{call:?}");
}

#[test]
fn letters_lie_on_the_trace_of_their_station() {
    let v = view();
    // 750 Hz is the middle of the picture, 62 points from the top
    assert!((v.height_of(750.0).unwrap() - 62.0).abs() < 1e-9);
    assert!((v.height_of(1000.0).unwrap() - 96.444).abs() < 1e-2);
    // whole at the edges
    assert!((v.height_of(300.0).unwrap() - 6.6).abs() < 1e-9);
    assert!((v.height_of(1200.0).unwrap() - (124.0 - 6.6)).abs() < 1e-9);
    assert_eq!(v.height_of(299.0), None);
    assert_eq!(v.height_of(1201.0), None);
    // a picture with no span has no places, and one lower than a letter breaks nothing
    let v = LetterView {
        hi_hz: 300.0,
        ..view()
    };
    assert_eq!(v.height_of(300.0), None);
    let v = LetterView {
        height: 5.0,
        ..view()
    };
    assert!(v.height_of(750.0).is_some());

    // five stations as on the band: no word lies closer to the trace of another station than to its own, and it knows its tone
    let tones = [460.0, 640.0, 820.0, 1000.0, 1130.0];
    let mut log = log_of(&[0, 1, 2, 3, 4]);
    for (ch, hz) in tones.into_iter().enumerate() {
        let keyed = key("CQ DL1ABC", 1.0, 25.0, &mut Rng::from_seed(ch as u64));
        feed(&mut log, ch as u32, hz, &keyed);
    }
    for (lo_hz, hi_hz, height) in [(300.0, 1200.0, 111.0), (200.0, 2000.0, 151.0)] {
        let v = LetterView {
            lo_hz,
            hi_hz,
            height,
            ..view()
        };
        let trace = |hz: f64| (hz - lo_hz) / (hi_hz - lo_hz) * height;
        let words = log.layout(&v, &[], 0.0);
        assert!(words.len() >= 6, "{:?}", texts(&words));
        for w in &words {
            let near = tones
                .into_iter()
                .min_by(|a, b| (trace(*a) - w.y).abs().total_cmp(&(trace(*b) - w.y).abs()))
                .unwrap();
            assert_eq!(near, tones[w.channel as usize]);
            assert_eq!(w.hz, near);
        }
    }
}

#[test]
fn the_last_letter_of_a_word_goes_to_its_signal_when_the_space_comes() {
    // the shares of the last letters over their own signal, before the space after them came and once it is there
    for wpm in [20.0, 25.0, 32.0] {
        let mut rng = Rng::from_seed(71);
        let mut log = log_of(&[0]);
        let keyed = key_overs(10, 1.0, wpm, &mut rng);
        let half = 1.5 * 1.2 / wpm;
        let (mut before, mut after, mut n) = (0, 0, 0);
        for w in keyed.windows(2) {
            feed(&mut log, 0, 600.0, &w[..1]);
            let ([k, space], true) = (w, w[1].token == SPACE && w[1].stamp < w[0].end + 1.0) else {
                continue;
            };
            let over = |log: &LetterLog| {
                let x = places(log, &view()).last().unwrap().2;
                let own = log.speed.column(k.start - half)..=log.speed.column(k.end + half);
                usize::from(own.contains(&x))
            };
            n += 1;
            before += over(&log);
            let mut log = log.clone();
            feed(&mut log, 0, 600.0, std::slice::from_ref(space));
            after += over(&log);
        }
        assert!(n > 25, "{n}");
        assert!(after as f64 >= 0.95 * n as f64, "{wpm} WPM: {after} of {n}");
        assert!(after > before, "{wpm} WPM: {before}, {after} of {n}");
    }

    // K stamped 6 dots after its end instead of 3, at 25 WPM: it moves by 3 dots, or by as much as it may
    let dot = 0.048;
    let k = encode("K").unwrap()[0];
    let shift = |space_after: f64, stamp: Stamp, letter_cols: f64| {
        let mut log = LetterLog::new();
        log.on_opened(0, stamp);
        log.on_char(0, &DecodedChar::new(k, 1.0, 0.9), 600.0);
        let v = LetterView {
            letter_cols,
            ..view()
        };
        let first = places(&log, &v)[0].2;
        let space = DecodedChar::new(SPACE, 1.0 + space_after * dot, 0.9);
        log.on_char(0, &space, 600.0);
        first - places(&log, &v)[0].2
    };
    let near = |a: f64, b: f64| assert!((a - b).abs() < 1e-9, "{a} {b}");
    let columns = 8.0 * dot; // of a dot
    near(shift(2.0, Stamp::AfterEnd, 9.0), 3.0 * columns);
    near(shift(5.0, Stamp::AfterEnd, 9.0), 0.0);
    near(shift(0.0, Stamp::AfterEnd, 9.0), 4.0 * columns);
    // a space that has the time of the next transmission says nothing, and the classic decoder is not late
    near(shift(60.0, Stamp::AfterEnd, 9.0), 0.0);
    near(shift(2.0, Stamp::Start, 9.0), 0.0);
    // never by more than any other letter that is shown
    near(shift(2.0, Stamp::AfterEnd, 1.0), MAX_SHIFT);
}

#[test]
fn the_picture_gets_only_the_words_that_are_on_it() {
    let mut rng = Rng::from_seed(7);
    let mut log = log_of(&[0]);
    let keyed = key_overs(10, 0.0, 25.0, &mut rng);
    feed(&mut log, 0, 600.0, &keyed);
    let now = keyed[keyed.len() - 1].stamp;
    let from = log.left_edge_s(now, 256);
    assert!(
        (now - from - 32.0).abs() < 1e-9,
        "256 columns at 8 a second"
    );
    let words = log.layout(&view(), &[], from);
    let all = log.layout(&view(), &[], 0.0);
    assert!(words.len() < all.len());
    assert_eq!(words[..], all[all.len() - words.len()..], "the same places");
    let left = log.speed.column(from);
    assert!(words.iter().all(|w| {
        let last = w.letters.last().unwrap().ahead;
        log.speed.column(w.at_s) + last + W / 2.0 >= left
    }));
    // a picture without a width has no letters
    let v = LetterView {
        letter_cols: 0.0,
        ..view()
    };
    assert!(log.layout(&v, &[], from).is_empty());
}

#[test]
fn letters_are_kept_for_five_minutes_and_a_new_session_forgets_them() {
    let mut log = log_of(&[0]);
    log.set_picture_speed(0.0, 2.0);
    for i in 0..400 {
        let ch = DecodedChar::new(encode("E").unwrap()[0], f64::from(i), 0.9);
        log.on_char(0, &ch, 600.0);
    }
    let first = log.stations[&0].items.front().unwrap().time_s();
    assert!((399.0 - first - KEEP_S).abs() <= 1.0, "{first}");
    let version = log.version();
    log.clear();
    assert!(log.version() > version);
    assert!(log.layout(&view(), &[], 0.0).is_empty());
    assert!(
        (log.left_edge_s(200.0, 256) - 72.0).abs() < 1e-9,
        "the speed stays"
    );
    // a station with nothing left is forgotten when it closes
    log.on_opened(3, Stamp::Start);
    log.on_status(1.0, [(3, 600.0, None)]);
    assert_eq!(log.stations.len(), 1);
    log.on_closed(3);
    log.on_status(2.0, []);
    assert!(log.stations.is_empty());
}

#[test]
fn a_long_pause_and_a_new_channel_with_an_old_number_begin_a_word() {
    let mut log = log_of(&[0]);
    let mut rng = Rng::from_seed(8);
    feed(&mut log, 0, 600.0, &key("TU", 1.0, 25.0, &mut rng));
    feed(&mut log, 0, 600.0, &key("73", 6.0, 25.0, &mut rng));
    log.on_closed(0);
    log.on_opened(0, Stamp::AfterEnd);
    feed(&mut log, 0, 700.0, &key("GM", 7.5, 25.0, &mut rng));
    let words = log.layout(&view(), &[], 0.0);
    assert_eq!(texts(&words), ["TU", "73", "GM"]);
    assert!(words[2].y > words[1].y, "at its own tone");
}

#[test]
fn the_classic_decoder_stamps_the_start_of_a_letter() {
    let mut log = LetterLog::new();
    log.on_opened(0, Stamp::Start);
    let keyed = key("DL1ABC K", 1.0, 25.0, &mut Rng::from_seed(9));
    for k in &keyed {
        let ch = DecodedChar::new(k.token, k.start, 0.9);
        log.on_char(0, &ch, 600.0);
    }
    let (shown, own) = shares(&log, &view(), &keyed, 25.0);
    assert_eq!((shown, own), (1.0, 1.0));
}

#[test]
fn a_prosign_is_one_wide_letter() {
    let mut log = log_of(&[0]);
    feed(
        &mut log,
        0,
        600.0,
        &key("TU <SK>", 1.0, 25.0, &mut Rng::from_seed(10)),
    );
    let words = log.layout(&view(), &[], 0.0);
    assert_eq!(texts(&words), ["TU", "<SK>"]);
    assert_eq!(words[1].letters.len(), 1);
    let x = |w: &PictureWord, i: usize| log.speed.column(w.at_s) + w.letters[i].ahead;
    let gap = x(&words[1], 0) - x(&words[0], 1);
    assert!(gap >= (2.5 + WORD_GAP) * W - 1e-9, "{gap}");
}

/// T67.69: a first word without its beginning is no callsign, also after a revision that gives it other letters; the next word is one. Nothing else of
/// the picture is different.
#[test]
fn a_first_word_without_its_beginning_is_no_callsign() {
    let read = |cut: bool, revised: bool| {
        let mut log = LetterLog::new();
        log.on_opened(3, Stamp::AfterEnd);
        for (i, token) in encode("1ABC DL1XYZ K").unwrap().into_iter().enumerate() {
            let t = 1.0 + 0.4 * i as f64;
            log.on_char(3, &DecodedChar::new(token, t, 0.9), 600.0);
            if cut && i < 4 {
                let before = log.version();
                log.word_cut(3, t, true);
                assert!(log.version() > before);
            }
        }
        if revised {
            log.on_revision(3, 1.0, 2.6, &encode("K1ABC ").unwrap(), true);
        }
        let view = LetterView {
            letter_cols: 0.2,
            ..view()
        };
        log.layout(&view, &[], 0.0)
    };
    for revised in [false, true] {
        let (mut whole, cut) = (read(false, revised), read(true, revised));
        let looks = |w: &[PictureWord]| w.iter().map(|w| w.kind).collect::<Vec<_>>();
        use LetterKind::{Call, Plain};
        assert_eq!(looks(&whole), [Call, Call, Plain]);
        assert_eq!(looks(&cut), [Plain, Call, Plain]);
        whole[0].kind = Plain;
        assert_eq!(whole, cut);
    }
    // a channel that is not on the picture
    let mut log = LetterLog::new();
    log.word_cut(0, 1.0, true);
    assert_eq!(log.version(), 0);
}

/// The kinds of the words of channel 3 in the horizontal picture and in the vertical one.
fn kinds_in_both(log: &mut LetterLog) -> [Vec<LetterKind>; 2] {
    let lines = LineView {
        letter_w: 7.2,
        row_h: 1.0,
        width: 900.0,
        lo_hz: 300.0,
        hi_hz: 1200.0,
        uncertain_below: 0.6,
        unreadable_below: None,
        revised: true,
        front: Vec::new(),
    };
    let across = LetterView {
        letter_cols: 0.2,
        ..view()
    };
    let across = log.layout(&across, &[], 0.0);
    let mut lines = log.lines(&lines, &[], 0.0);
    lines.sort_by(|a, b| a.at_s.total_cmp(&b.at_s));
    [
        across.iter().map(|w| w.kind).collect(),
        lines
            .iter()
            .flat_map(|l| l.words.iter().map(|w| w.kind))
            .collect(),
    ]
}

/// Reads `text` on channel 3, a letter every 0.4 s from `t0`.
fn read_on_3(log: &mut LetterLog, t0: f64, text: &str) {
    for (i, c) in text.chars().enumerate() {
        let token = match c {
            ' ' => SPACE,
            c => encode(&c.to_string()).unwrap()[0],
        };
        log.on_char(3, &DecodedChar::new(token, t0 + 0.4 * i as f64, 0.9), 600.0);
    }
}

/// T44.43: the first word after a hole in the sound has no beginning; the callsigns that the station sent before it stay.
#[test]
fn a_word_without_its_beginning_after_a_hole_leaves_the_earlier_callsigns() {
    use LetterKind::{Call, Plain};
    let mut log = LetterLog::new();
    log.on_opened(3, Stamp::AfterEnd);
    read_on_3(&mut log, 1.0, "K1ABC DL1XYZ K ");
    // as the engine tells it: before the first letter of the word and after each
    log.word_cut(3, 7.0, true);
    for (i, c) in "1ABC".chars().enumerate() {
        read_on_3(&mut log, 7.0 + 0.4 * i as f64, &c.to_string());
        log.word_cut(3, 7.0 + 0.4 * i as f64, true);
    }
    read_on_3(&mut log, 8.6, " ");
    for kinds in kinds_in_both(&mut log) {
        assert_eq!(kinds, [Call, Call, Plain, Plain]);
    }
}

/// T44.43: a word that lost its end is no callsign, also when the event comes with a later time than the stamp of its last letter (the classic decoder
/// stamps a letter with its beginning).
#[test]
fn a_word_without_its_end_is_no_callsign() {
    use LetterKind::{Call, Plain};
    for (stamp, later_s) in [(Stamp::AfterEnd, 0.0), (Stamp::Start, 0.3)] {
        let mut log = LetterLog::new();
        log.on_opened(3, stamp);
        read_on_3(&mut log, 1.0, "K1ABC DL1A");
        let before = (log.version(), log.line_version());
        log.word_cut(3, 1.0 + 0.4 * 9.0 + later_s, false);
        assert!(log.version() > before.0 && log.line_version() > before.1);
        read_on_3(&mut log, 1.0 + 0.4 * 10.0, " ");
        for kinds in kinds_in_both(&mut log) {
            assert_eq!(kinds, [Call, Plain], "{stamp:?}");
        }
    }
    // nothing was read: nothing is cut
    let mut log = LetterLog::new();
    log.on_opened(3, Stamp::AfterEnd);
    let before = log.version();
    log.word_cut(3, 1.0, false);
    assert_eq!(log.version(), before);
}

/// T44.43: a whole callsign that the decoder glued to the cut word and a revision parts from it has its look.
#[test]
fn a_callsign_that_a_revision_parts_from_a_cut_word_has_its_look() {
    use LetterKind::{Call, Plain};
    let mut log = LetterLog::new();
    log.on_opened(3, Stamp::AfterEnd);
    read_on_3(&mut log, 0.0, "SP9XYZ ");
    for (i, c) in "9ABCDL1XYZ".chars().enumerate() {
        read_on_3(&mut log, 3.0 + 0.4 * i as f64, &c.to_string());
        if i < 4 {
            log.word_cut(3, 3.0 + 0.4 * i as f64, true);
        }
    }
    read_on_3(&mut log, 7.0, " ");
    log.on_revision(3, 3.0, 6.6, &encode("K1ABC DL1XYZ").unwrap(), true);
    // (the vertical picture: the word was not on it before the revision)
    for kinds in kinds_in_both(&mut log) {
        assert_eq!(kinds, [Call, Plain, Call]);
    }
}

#[test]
fn a_stopped_picture_has_no_word_that_begins_after_it() {
    let mut rng = Rng::from_seed(85);
    let mut log = log_of(&[1]);
    log.set_picture_speed(0.0, 8.0);
    let first = key("CQ TEST DL1ABC", 1.0, 25.0, &mut rng);
    let later = key("5NN 14", 12.0, 25.0, &mut rng);
    feed(&mut log, 1, 700.0, &first);
    feed(&mut log, 1, 700.0, &key(" ", 9.0, 25.0, &mut rng));
    feed(&mut log, 1, 700.0, &later);
    let all = texts(&log.layout(&view(), &[], 0.0));
    let past = texts(&log.layout_until(&view(), &[], 0.0, 10.0));
    assert!(all.iter().any(|w| w == "5NN"), "{all:?}");
    assert!(!past.iter().any(|w| w == "5NN" || w == "14"), "{past:?}");
    assert!(past.iter().any(|w| w == "DL1ABC"), "{past:?}");

    let lines = LineView {
        letter_w: 7.2,
        row_h: 10.5,
        width: 900.0,
        lo_hz: 300.0,
        hi_hz: 1200.0,
        uncertain_below: 0.6,
        unreadable_below: None,
        revised: true,
        front: Vec::new(),
    };
    let words = |l: Vec<PictureLine>| -> Vec<String> {
        l.iter()
            .flat_map(|l| &l.words)
            .map(|w| w.letters.iter().map(|l| l.text).collect())
            .collect()
    };
    let live = words(log.lines(&lines, &[], 0.0));
    let past = words(log.lines_past(&lines, &[], (0.0, 10.0)));
    assert!(past.iter().any(|w| w == "DL1ABC"), "{past:?}");
    assert!(!past.iter().any(|w| w == "5NN" || w == "14"), "{past:?}");
    // the live places are as they were
    assert_eq!(words(log.lines(&lines, &[], 0.0)), live);
    assert!(live.iter().any(|w| w == "5NN"), "{live:?}");
}

/// The words of a held stretch outlive [`KEEP_S`]; without the hold they are forgotten as ever.
#[test]
fn a_held_stretch_is_not_forgotten() {
    let count = |log: &LetterLog| log.stations.values().map(|s| s.items.len()).sum::<usize>();
    for held in [None, Some((0.0, 10.0))] {
        let mut log = LetterLog::default();
        log.on_opened(1, Stamp::Start);
        let ch = DecodedChar::new(cw_core::token::encode("E").unwrap()[0], 5.0, 0.9);
        log.on_char(1, &ch, 700.0);
        log.hold(held);
        log.forget_old(10.0 + 2.0 * KEEP_S);
        assert_eq!(count(&log) > 0, held.is_some());
    }
}
