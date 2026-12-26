//! The quiz after an exchange in the Learn area.
//!
//! When an exchange is finished (the QSO model of the card has a report from a sender it knows for sure), the area asks "which
//! callsign did the station send?" with three or four answers, **before** the callsign is shown: while
//! the question is open the callsign stays masked in the rows ([`mask_call`]); the answer shows the chosen and the right callsign and
//! lifts the mask. A question that is not answered goes after [`OPEN_S`] seconds, an answered one after [`VERDICT_S`] (T56.2), and neither
//! comes back. The right one is the callsign
//! of the exchange; the others are look-alikes: callsigns of the same session and of the Super Check Partial book that differ in one
//! character, then made-up ones (one letter or digit changed, dropped or added). Nothing is stored: no score, no history. The
//! program and the page use this one module (the page through `cw-web`); the draws come from [`cw_core::rng::Rng`] seeded by the
//! callsign and the time of the exchange, so the same exchange always gives the same question.

use crate::calls::CallBook;
use crate::exchtracker::ExchangeView;
use crate::over::OVER_GAP_S;
use crate::profile::valid_call;
use crate::reveal::{LearnRow, RevealUnit};
use cw_core::rng::{mix, Rng};

/// The most answers of a question (the right one and three look-alikes).
pub const MAX_OPTIONS: usize = 4;
/// The fewest answers a question has; with fewer look-alikes there is no question.
pub const MIN_OPTIONS: usize = 3;
/// How many callsigns of the book one position of the callsign may give (a draw picks among them).
const BOOK_PER_POSITION: usize = 32;
/// How many finished exchanges the session callsigns are taken from.
pub const SESSION_SCAN: usize = 64;
/// How long a question waits for an answer (stream seconds); then it goes and the callsign is shown (T56.2: no question about a
/// transmission that is long past).
pub const OPEN_S: f64 = 20.0;
/// How long the verdict (the chosen and the right callsign) stays after the answer (stream seconds); then the panel goes for good.
pub const VERDICT_S: f64 = 8.0;

/// Letters and digits the ear takes for each other (one element more or less, or the same shape), used for the made-up look-alikes.
const LOOKALIKES: [(char, &str); 32] = [
    ('S', "H5I"),
    ('H', "S5"),
    ('5', "H4S"),
    ('U', "VS"),
    ('V', "UB"),
    ('B', "6DV"),
    ('6', "B5"),
    ('D', "BN"),
    ('G', "ZQ"),
    ('Z', "G"),
    ('K', "RN"),
    ('R', "KL"),
    ('M', "NO"),
    ('N', "MD"),
    ('W', "JP"),
    ('J', "W1"),
    ('F', "L"),
    ('L', "FR"),
    ('X', "P"),
    ('P', "XW"),
    ('Q', "GY"),
    ('Y', "Q"),
    ('A', "NU"),
    ('O', "0M"),
    ('0', "O9"),
    ('1', "7J"),
    ('7', "1"),
    ('2', "3"),
    ('3', "2"),
    ('4', "5"),
    ('8', "9"),
    ('9', "80"),
];

/// A question: the answers in the order they are shown and which of them is right.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Question {
    /// The callsigns to choose from, [`MIN_OPTIONS`] to [`MAX_OPTIONS`] of them, all different.
    pub options: Vec<String>,
    /// The index in `options` of the callsign the station sent.
    pub correct: usize,
}

impl Question {
    /// The callsign the station sent.
    pub fn correct_call(&self) -> &str {
        self.options.get(self.correct).map_or("", String::as_str)
    }
}

/// FNV-1a of the text, for the seed of the draws (no clock and no process-dependent hasher: the same exchange, the same question).
fn text_hash(s: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in s.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

/// The seed of the draws of a question about `call` heard at stream time `t` (seconds).
pub fn seed_for(call: &str, t: f64) -> u64 {
    mix(text_hash(call)) ^ mix(t.to_bits())
}

/// In-place Fisher-Yates shuffle with `rng`.
fn shuffle<T>(v: &mut [T], rng: &mut Rng) {
    for i in (1..v.len()).rev() {
        let j = usize::try_from(rng.int_range(0, i as i64 + 1)).unwrap_or(0);
        v.swap(i, j);
    }
}

/// Made-up look-alikes of `call`, in a fixed order: one character changed to a letter or digit the ear takes for it, a digit one up or
/// down, one character dropped, one letter or digit added at the end. Only valid callsigns other than `call`, each once.
pub fn made_up(call: &str) -> Vec<String> {
    let chars: Vec<char> = call.chars().collect();
    let mut out: Vec<String> = Vec::new();
    let mut push = |v: Vec<char>| {
        let s: String = v.into_iter().collect();
        if s != call && valid_call(&s) && !out.contains(&s) {
            out.push(s);
        }
    };
    for (i, &c) in chars.iter().enumerate() {
        if let Some((_, to)) = LOOKALIKES.iter().find(|(k, _)| *k == c) {
            for r in to.chars() {
                let mut v = chars.clone();
                v[i] = r;
                push(v);
            }
        }
        if let Some(d) = c.to_digit(10) {
            for n in [(d + 1) % 10, (d + 9) % 10] {
                let mut v = chars.clone();
                v[i] = char::from_digit(n, 10).unwrap_or(c);
                push(v);
            }
        }
    }
    for i in 0..chars.len() {
        if chars[i] != '/' {
            let mut v = chars.clone();
            v.remove(i);
            push(v);
        }
    }
    for add in ['A', 'E', 'T', 'N', '1', 'S'] {
        let mut v = chars.clone();
        v.push(add);
        push(v);
    }
    out
}

/// Real look-alikes of `call`: the other callsigns of the session and the callsigns of the book that differ from it in one character.
fn real_like(call: &str, session: &[String], book: Option<&CallBook>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut add = |c: &str| {
        let c = c.trim().to_ascii_uppercase();
        if c != call && valid_call(&c) && !out.contains(&c) {
            out.push(c);
        }
    };
    for c in session {
        add(c);
    }
    if let Some(book) = book {
        let chars: Vec<char> = call.chars().collect();
        for i in 0..chars.len() {
            if chars[i] == '/' {
                continue;
            }
            let mut pat = chars.clone();
            pat[i] = '?';
            let pat: String = pat.into_iter().collect();
            for c in book.matches(&pat, BOOK_PER_POSITION) {
                add(&c);
            }
        }
    }
    out
}

/// The question about `call`: the right answer among up to [`MAX_OPTIONS`] - 1 look-alikes, shuffled. The look-alikes are real ones
/// first (`session`: the other callsigns of the session, `book`: Super Check Partial when it is loaded), made-up ones when there
/// are too few. `except` are callsigns that never appear as a wrong answer (the other party of the same exchange: whoever heard it
/// right would be told "not quite"). `None` when `call` is not a callsign or there are fewer than [`MIN_OPTIONS`] answers to give.
pub fn build_question(
    call: &str,
    session: &[String],
    except: &[String],
    book: Option<&CallBook>,
    seed: u64,
) -> Option<Question> {
    let call = call.trim().to_ascii_uppercase();
    if !valid_call(&call) {
        return None;
    }
    let mut rng = Rng::from_seed(seed);
    let barred = |c: &String| except.iter().any(|x| x.eq_ignore_ascii_case(c));
    let mut real = real_like(&call, session, book);
    let mut fake = made_up(&call);
    real.retain(|c| !barred(c));
    fake.retain(|c| !barred(c));
    shuffle(&mut real, &mut rng);
    shuffle(&mut fake, &mut rng);
    let mut options = vec![call.clone()];
    for c in real.into_iter().chain(fake) {
        if options.len() >= MAX_OPTIONS {
            break;
        }
        if !options.contains(&c) {
            options.push(c);
        }
    }
    if options.len() < MIN_OPTIONS {
        return None;
    }
    shuffle(&mut options, &mut rng);
    let correct = options.iter().position(|c| *c == call)?;
    Some(Question { options, correct })
}

/// Whether an exchange can be asked about: it has a report and its sender is a callsign the card is sure of (the text names the
/// sender, or it is the station that runs and was named by its `CQ` or `TU`), so that the right answer is not a guess.
fn askable(v: &ExchangeView) -> Option<&str> {
    let call = v.call.as_deref()?;
    (v.report.is_some() && v.call_is_sender && v.evidence.is_strong() && valid_call(call))
        .then_some(call)
}

/// Masks every word of `rows` that is the callsign `call` (the question is open: the learner is to hear it, not read it; T56.3). Only
/// the look of the screen changes. Words are the runs of letters between spaces; a word that is the callsign (also `UA3/DL1ABC`
/// as a whole) has all its letters hidden.
pub fn mask_call(rows: &mut [LearnRow], call: &str) {
    for row in rows {
        let mut start = 0;
        while start < row.raw.len() {
            if row.raw[start].text == " " {
                start += 1;
                continue;
            }
            let end = row.raw[start..]
                .iter()
                .position(|i| i.text == " ")
                .map_or(row.raw.len(), |n| start + n);
            let word: String = row.raw[start..end]
                .iter()
                .map(|i| i.text.as_str())
                .collect();
            if word.eq_ignore_ascii_case(call) {
                for item in &mut row.raw[start..end] {
                    item.revealed = false;
                }
            }
            start = end;
        }
    }
}

/// Whether a question may be shown now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gate {
    /// No quiz: it is off, the area is the blind mode, or the learner is in another area. Nothing is kept.
    Off,
    /// Not now: the sound is a replay, a pause or a loop. A question waits (and is not shown); none is made.
    Hold,
    /// The sound is live: a question may be made and shown (the text of the callsign is masked while it is open, [`mask_call`]).
    Ready,
}

/// The gate for the state of the Learn area: `enabled` is the setting, `unit` the reveal unit, `live` is true while the sound heard is
/// the live sound (no replay, pause or loop). Since T56.2 the state of the mask of the text no longer matters: the question does
/// not come and go with every letter that is revealed.
pub fn gate(enabled: bool, unit: RevealUnit, live: bool) -> Gate {
    if !enabled || unit == RevealUnit::Blind {
        Gate::Off
    } else if !live {
        Gate::Hold
    } else {
        Gate::Ready
    }
}

/// A question that is on the screen and the answer the learner gave (`None` before one).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Quiz {
    /// The question.
    pub question: Question,
    /// The index of the answer chosen.
    pub answer: Option<usize>,
}

impl Quiz {
    /// Whether the answer given is the right one; `None` before an answer.
    pub fn is_correct(&self) -> Option<bool> {
        self.answer.map(|a| a == self.question.correct)
    }
}

/// The quiz of the Learn area: which exchange was asked about last, and the question that is open. Feed it with [`QuizModel::update`]
/// after the frame (the program) or the block of audio (the page).
#[derive(Clone, Debug)]
pub struct QuizModel {
    /// The first update after the quiz was off only notes the newest exchange (the learner does not get a question about the past).
    armed: bool,
    /// The end time of the newest exchange asked about (or noted at arming).
    seen_t: f64,
    /// The callsign and start time of that exchange: the exchange in progress grows (its end time moves), and it is still the same one.
    seen_id: Option<(String, f64)>,
    gate: Gate,
    current: Option<Quiz>,
    /// The stream time of the last update (the clock of the expiry).
    now: f64,
    /// When the question was made and when it was answered (stream seconds).
    opened_t: f64,
    answered_t: f64,
}

impl Default for QuizModel {
    fn default() -> Self {
        Self::new()
    }
}

impl QuizModel {
    /// A model with no question, off.
    pub fn new() -> Self {
        QuizModel {
            armed: false,
            seen_t: f64::NEG_INFINITY,
            seen_id: None,
            gate: Gate::Off,
            current: None,
            now: 0.0,
            opened_t: 0.0,
            answered_t: 0.0,
        }
    }

    /// Forgets everything (a new session: the stream time starts again from 0).
    pub fn clear(&mut self) {
        *self = Self::new();
    }

    /// One step. `exchanges` are the finished exchanges of the card, oldest first, with the one in progress at the end if it has a
    /// report (see [`SESSION_SCAN`]); `book` is Super Check Partial when it is loaded. With [`Gate::Off`] the question is dropped; with
    /// [`Gate::Ready`] a question is made for an exchange newer than the last one asked about. `now_s` is the stream time: an open
    /// question goes after [`OPEN_S`] and an answered one after [`VERDICT_S`] (neither comes back; the exchange is not asked twice).
    ///
    /// The second opinion gives an exchange new times (T67.16): it stays the same one. When it reads another callsign in it, a question that waits for
    /// its answer is made again about that one.
    pub fn update(
        &mut self,
        gate: Gate,
        exchanges: &[ExchangeView],
        book: Option<&CallBook>,
        now_s: f64,
    ) {
        self.gate = gate;
        self.now = now_s;
        if gate == Gate::Off {
            self.armed = false;
            self.current = None;
            return;
        }
        if let Some(q) = &self.current {
            let age = match q.answer {
                Some(_) => now_s - self.answered_t,
                None => now_s - self.opened_t,
            };
            let limit = if q.answer.is_some() {
                VERDICT_S
            } else {
                OPEN_S
            };
            if age > limit {
                self.current = None;
            }
        }
        let latest = exchanges
            .iter()
            .filter(|v| askable(v).is_some())
            .max_by(|a, b| a.t_last.total_cmp(&b.t_last));
        let id = |v: &ExchangeView| (askable(v).unwrap_or_default().to_string(), v.t_start);
        if !self.armed {
            self.armed = true;
            self.seen_t = latest.map_or(f64::NEG_INFINITY, |v| v.t_last);
            self.seen_id = latest.map(id);
            return;
        }
        if gate != Gate::Ready {
            return;
        }
        let Some(v) = latest else {
            return;
        };
        let (call, start) = id(v);
        // two transmissions of one channel start further apart than the pause between them
        let seen = self
            .seen_id
            .as_ref()
            .filter(|(_, s)| (start - s).abs() < OVER_GAP_S);
        let same = seen.is_some_and(|(c, _)| *c == call);
        let read_again = seen.is_some_and(|(_, s)| s.to_bits() != start.to_bits());
        let corrected = read_again && !same && self.hold_call().is_some();
        if v.t_last <= self.seen_t && !corrected {
            return;
        }
        self.seen_t = self.seen_t.max(v.t_last);
        self.seen_id = Some((call.clone(), start));
        if same {
            // the same exchange, grown by a word: no new question (the open one and its answer stay)
            return;
        }
        let mut session: Vec<String> = Vec::new();
        for e in exchanges {
            for c in [e.call.as_deref(), e.lead.as_deref()].into_iter().flatten() {
                let c = c.to_ascii_uppercase();
                if c != call && valid_call(&c) && !session.contains(&c) {
                    session.push(c);
                }
            }
        }
        // the other party of the same exchange: the station it addressed, and the stations that addressed it or were addressed by it
        let mut except: Vec<String> = Vec::new();
        let mut bar = |c: Option<&str>| {
            if let Some(c) = c {
                let c = c.to_ascii_uppercase();
                if c != call && !except.contains(&c) {
                    except.push(c);
                }
            }
        };
        bar(v.lead.as_deref());
        for e in exchanges {
            let (ec, el) = (e.call.as_deref(), e.lead.as_deref());
            if el.is_some_and(|l| l.eq_ignore_ascii_case(&call)) {
                bar(ec);
            }
            if ec.is_some_and(|c| c.eq_ignore_ascii_case(&call)) {
                bar(el);
            }
        }
        self.opened_t = now_s;
        self.current = build_question(&call, &session, &except, book, seed_for(&call, v.t_last))
            .map(|question| Quiz {
                question,
                answer: None,
            });
    }

    /// The callsign to keep masked in the rows: the one of the question that is open and not answered yet (T56.3), else `None`. It
    /// stays masked while a replay, a pause or a loop hides the question: the learner is to hear it again, not read it.
    pub fn hold_call(&self) -> Option<&str> {
        self.current
            .as_ref()
            .filter(|q| q.answer.is_none())
            .map(|q| q.question.correct_call())
    }

    /// Whether [`QuizModel::update`] with `gate` reads the exchanges: only to arm and while the gate is [`Gate::Ready`]; otherwise the
    /// caller may pass an empty list and save the copy of the exchanges of the session.
    pub fn needs_exchanges(&self, gate: Gate) -> bool {
        gate != Gate::Off && (!self.armed || gate == Gate::Ready)
    }

    /// The question to show now: the one that is open while the gate is [`Gate::Ready`], else `None` (a question waits while the
    /// text is hidden again, in a replay or in a loop, and is not drawn).
    pub fn visible(&self) -> Option<&Quiz> {
        self.current.as_ref().filter(|_| self.gate == Gate::Ready)
    }

    /// A model with an open question that is shown now (tests of the places that draw it).
    pub fn open_for_test(&mut self, question: Question) {
        self.gate = Gate::Ready;
        self.current = Some(Quiz {
            question,
            answer: None,
        });
    }

    /// The learner chose answer `i` (the key `1` to `4` or a click): true when a question was open, not answered yet, and `i` is one of
    /// its answers. The first answer counts; a second one changes nothing.
    pub fn answer(&mut self, i: usize) -> bool {
        match self.current.as_mut() {
            Some(q)
                if self.gate == Gate::Ready
                    && q.answer.is_none()
                    && i < q.question.options.len() =>
            {
                q.answer = Some(i);
                self.answered_t = self.now;
                true
            }
            _ => false,
        }
    }

    /// Closes the question (`Esc`, the close button).
    pub fn dismiss(&mut self) {
        self.current = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reveal::LearnItem;
    use crate::roles::Evidence;

    fn ex(call: &str, t: f64) -> ExchangeView {
        ExchangeView {
            call: Some(call.into()),
            report: Some("599".into()),
            call_is_sender: true,
            evidence: Evidence::Named,
            t_last: t,
            t_start: t - 2.0,
            ..ExchangeView::default()
        }
    }

    fn book() -> CallBook {
        CallBook::from_calls(
            ["DL1ABD", "DL1ABE", "DL2ABC", "OL1ABC", "DL1ABC", "SP9XYZ"].map(String::from),
        )
    }

    #[test]
    fn a_question_has_the_right_answer_once_and_three_to_four_different_valid_ones() {
        for (n, call) in ["DL1ABC", "SP9XYZ", "K1A", "W1AW", "UA3/DL1ABC", "5B4ABC"]
            .into_iter()
            .enumerate()
        {
            let q = build_question(call, &[], &[], None, 100 + n as u64).unwrap();
            assert!(
                (MIN_OPTIONS..=MAX_OPTIONS).contains(&q.options.len()),
                "{q:?}"
            );
            assert_eq!(q.correct_call(), call);
            assert_eq!(q.options.iter().filter(|c| *c == call).count(), 1);
            for (i, a) in q.options.iter().enumerate() {
                assert!(valid_call(a), "{a}");
                assert!(q.options[i + 1..].iter().all(|b| a != b), "{q:?}");
            }
        }
    }

    #[test]
    fn the_same_exchange_gives_the_same_question_and_another_one_another() {
        let a =
            build_question("DL1ABC", &[], &[], Some(&book()), seed_for("DL1ABC", 12.5)).unwrap();
        let b =
            build_question("DL1ABC", &[], &[], Some(&book()), seed_for("DL1ABC", 12.5)).unwrap();
        assert_eq!(a, b);
        let positions: std::collections::BTreeSet<usize> = (0..40)
            .filter_map(|k| build_question("DL1ABC", &[], &[], None, seed_for("DL1ABC", k as f64)))
            .map(|q| q.correct)
            .collect();
        assert!(
            positions.len() >= 3,
            "the right answer must not sit in one place: {positions:?}"
        );
    }

    #[test]
    fn real_callsigns_come_first_the_session_and_the_book() {
        let session = vec!["OK1XYZ".to_string(), "DL1ABC".to_string()];
        let q = build_question("DL1ABC", &session, &[], Some(&book()), 7).unwrap();
        let like: Vec<&String> = q.options.iter().filter(|c| *c != "DL1ABC").collect();
        // the three look-alikes are all in the session or one character away in the book
        for c in like {
            assert!(
                c == "OK1XYZ" || book().contains(c),
                "{c} is made up although real ones exist"
            );
        }
        // the answer itself is never repeated as a look-alike
        assert_eq!(q.options.iter().filter(|c| *c == "DL1ABC").count(), 1);
    }

    #[test]
    fn the_other_party_of_the_same_exchange_is_never_a_wrong_answer() {
        let session = vec!["OK1ABC".to_string(), "NL1ABC".to_string()];
        let except = vec!["OK1ABC".to_string()];
        for k in 0..60 {
            let q = build_question("DL1ABC", &session, &except, Some(&book()), k).unwrap();
            assert!(!q.options.iter().any(|c| c == "OK1ABC"), "{q:?}");
        }
        // end to end: the caller addressed by the sender, and the one who addressed it, stay out
        let mut a = ex("DL1ABC", 5.0);
        a.lead = Some("OK1ABC".into());
        let mut b = ex("OK1ABC", 4.0);
        b.lead = Some("DL1ABC".into());
        let mut c = ex("OH2XYZ", 3.0);
        c.lead = Some("DL1ABC".into());
        for t in 0..40 {
            let mut m = QuizModel::new();
            m.update(Gate::Ready, &[], None, 0.0);
            let mut a = a.clone();
            a.t_last = 5.0 + t as f64;
            m.update(Gate::Ready, &[a, b.clone(), c.clone()], None, 10.0);
            let q = &m.visible().unwrap().question;
            assert!(
                !q.options.iter().any(|x| x == "OK1ABC" || x == "OH2XYZ"),
                "{q:?}"
            );
        }
    }

    #[test]
    fn made_up_callsigns_differ_in_one_place_and_are_valid() {
        let m = made_up("DL1ABC");
        assert!(m.len() >= 6);
        for c in &m {
            assert!(valid_call(c) && c != "DL1ABC", "{c}");
            assert!(c.len().abs_diff("DL1ABC".len()) <= 1);
        }
        assert!(m.contains(&"DL1ABD".to_string()) || m.contains(&"DL1AB".to_string()));
    }

    #[test]
    fn what_is_not_a_callsign_gets_no_question() {
        assert!(build_question("HELLO", &[], &[], None, 1).is_none());
        assert!(build_question("", &[], &[], None, 1).is_none());
        assert!(build_question("123", &[], &[], None, 1).is_none());
    }

    #[test]
    fn the_gate_is_off_for_blind_and_for_a_switched_off_quiz_and_holds_for_replays_only() {
        assert_eq!(gate(false, RevealUnit::Words, true), Gate::Off);
        assert_eq!(gate(true, RevealUnit::Blind, true), Gate::Off);
        assert_eq!(gate(true, RevealUnit::Chars, false), Gate::Hold);
        // masked text does not hold the question any more (T56.2): it would come and go with every letter
        assert_eq!(gate(true, RevealUnit::Words, true), Gate::Ready);
    }

    #[test]
    fn the_callsign_is_masked_while_the_question_is_open_and_only_that_word() {
        let item = |t: &str| LearnItem {
            text: t.into(),
            confidence: 1.0,
            alt: None,
            revealed: true,
        };
        let mut rows = vec![LearnRow {
            t_start: 0.0,
            raw: "CQ DL1ABC DL1ABCD K"
                .chars()
                .map(|c| item(&c.to_string()))
                .collect(),
        }];
        mask_call(&mut rows, "DL1ABC");
        let shown: String = rows[0]
            .raw
            .iter()
            .map(|i| if i.revealed { i.text.as_str() } else { "*" })
            .collect();
        assert_eq!(shown, "CQ ****** DL1ABCD K");
    }

    #[test]
    fn an_open_question_goes_after_open_s_an_answered_one_after_verdict_s_and_neither_returns() {
        let mut m = QuizModel::new();
        m.update(Gate::Ready, &[], None, 0.0);
        let ex1 = [ex("DL1ABC", 5.0)];
        m.update(Gate::Ready, &ex1, None, 10.0);
        assert!(m.visible().is_some());
        assert_eq!(m.hold_call(), Some("DL1ABC"));
        // a replay hides the question but the callsign stays masked
        m.update(Gate::Hold, &ex1, None, 11.0);
        assert!(m.visible().is_none());
        assert_eq!(m.hold_call(), Some("DL1ABC"));
        m.update(Gate::Ready, &ex1, None, 12.0);
        m.update(Gate::Ready, &ex1, None, 10.0 + OPEN_S - 1.0);
        assert!(m.visible().is_some());
        m.update(Gate::Ready, &ex1, None, 10.0 + OPEN_S + 1.0);
        assert!(m.visible().is_none());
        assert_eq!(m.hold_call(), None);
        m.update(Gate::Ready, &ex1, None, 100.0);
        assert!(
            m.visible().is_none(),
            "an expired question must not come back"
        );
        // answered: the verdict stays VERDICT_S, the callsign is no longer held, and then it is gone for good
        let ex2 = [ex("DL1ABC", 5.0), ex("OK1XYZ", 120.0)];
        m.update(Gate::Ready, &ex2, None, 121.0);
        assert!(m.answer(0));
        assert_eq!(m.hold_call(), None);
        m.update(Gate::Ready, &ex2, None, 121.0 + VERDICT_S - 1.0);
        assert!(m.visible().is_some());
        m.update(Gate::Ready, &ex2, None, 121.0 + VERDICT_S + 1.0);
        assert!(m.visible().is_none());
        m.update(Gate::Ready, &ex2, None, 300.0);
        assert!(
            m.visible().is_none(),
            "an answered question must not come back"
        );
    }

    #[test]
    fn a_finished_exchange_opens_a_question_once_and_the_past_is_not_asked() {
        let mut m = QuizModel::new();
        let old = vec![ex("DL1ABC", 10.0)];
        // the first update only notes what is there
        m.update(Gate::Ready, &old, None, 0.0);
        assert!(m.visible().is_none());
        m.update(Gate::Ready, &old, None, 0.0);
        assert!(m.visible().is_none());
        // a newer exchange asks
        let two = vec![ex("DL1ABC", 10.0), ex("OK1XYZ", 30.0)];
        m.update(Gate::Ready, &two, Some(&book()), 0.0);
        let q = m.visible().unwrap();
        assert_eq!(q.question.correct_call(), "OK1XYZ");
        assert_eq!(q.is_correct(), None);
        // the same exchange does not ask again after the question was closed
        m.dismiss();
        m.update(Gate::Ready, &two, Some(&book()), 0.0);
        assert!(m.visible().is_none());
    }

    #[test]
    fn the_first_answer_counts_and_a_wrong_index_does_nothing() {
        let mut m = QuizModel::new();
        m.update(Gate::Ready, &[], None, 0.0);
        m.update(Gate::Ready, &[ex("DL1ABC", 5.0)], None, 0.0);
        let right = m.visible().unwrap().question.correct;
        let wrong = (right + 1) % m.visible().unwrap().question.options.len();
        assert!(!m.answer(9));
        assert!(m.answer(wrong));
        assert!(!m.answer(right));
        assert_eq!(m.visible().unwrap().is_correct(), Some(false));
    }

    #[test]
    fn a_question_waits_during_a_replay_and_goes_with_the_blind_mode_or_the_switch() {
        let mut m = QuizModel::new();
        m.update(Gate::Ready, &[], None, 0.0);
        // the exchange ends during a replay: nothing is made yet ...
        m.update(Gate::Hold, &[ex("DL1ABC", 5.0)], None, 1.0);
        assert!(m.visible().is_none());
        // ... and the question comes with the live sound
        m.update(Gate::Ready, &[ex("DL1ABC", 5.0)], None, 2.0);
        assert!(m.visible().is_some());
        // a replay hides it, the live sound brings it back
        m.update(Gate::Hold, &[ex("DL1ABC", 5.0)], None, 3.0);
        assert!(m.visible().is_none());
        m.update(Gate::Ready, &[ex("DL1ABC", 5.0)], None, 4.0);
        assert!(m.visible().is_some());
        // off drops it, and the old exchange is not asked when the quiz is switched on again
        m.update(Gate::Off, &[ex("DL1ABC", 5.0)], None, 5.0);
        assert!(m.visible().is_none());
        m.update(Gate::Ready, &[ex("DL1ABC", 5.0)], None, 6.0);
        assert!(m.visible().is_none());
    }

    #[test]
    fn only_an_exchange_the_card_is_sure_of_is_asked() {
        let mut m = QuizModel::new();
        m.update(Gate::Ready, &[], None, 0.0);
        let mut weak = ex("DL1ABC", 5.0);
        weak.evidence = Evidence::AddresseeOnce;
        let mut no_report = ex("OK1XYZ", 6.0);
        no_report.report = None;
        let mut unsure_sender = ex("SP9XYZ", 7.0);
        unsure_sender.call_is_sender = false;
        m.update(Gate::Ready, &[weak, no_report, unsure_sender], None, 0.0);
        assert!(m.visible().is_none());
    }

    #[test]
    fn an_exchange_that_grows_is_asked_once_and_the_answer_stays() {
        let mut m = QuizModel::new();
        m.update(Gate::Ready, &[ex("SP9XYZ", 5.0)], None, 0.0);
        m.update(
            Gate::Ready,
            &[ex("SP9XYZ", 5.0), ex("DL1ABC", 10.0)],
            None,
            0.0,
        );
        let first = m.visible().cloned().unwrap();
        assert!(m.answer(0));
        // the exchange in progress gets one more word: the same start, a later end
        let mut grown = ex("DL1ABC", 12.0);
        grown.t_start = 8.0;
        m.update(Gate::Ready, &[ex("SP9XYZ", 5.0), grown], None, 0.0);
        let now = m.visible().unwrap();
        assert_eq!(now.question, first.question);
        assert_eq!(now.answer, Some(0));
        // after arming, the exchange in progress that grows is the past too
        let mut m = QuizModel::new();
        m.update(Gate::Ready, &[ex("DL1ABC", 10.0)], None, 0.0);
        let mut grown = ex("DL1ABC", 12.0);
        grown.t_start = 8.0;
        m.update(Gate::Ready, &[grown], None, 0.0);
        assert!(m.visible().is_none());
    }

    #[test]
    fn the_second_opinion_does_not_ask_again_and_corrects_a_question_that_waits() {
        let moved = |call: &str, start: f64, last: f64| ExchangeView {
            t_start: start,
            ..ex(call, last)
        };
        let ask = |m: &mut QuizModel, v: ExchangeView| m.update(Gate::Ready, &[v], None, 0.0);
        let fresh = || {
            let mut m = QuizModel::new();
            m.update(Gate::Ready, &[], None, 0.0);
            ask(&mut m, moved("DL1ABC", 8.0, 10.0));
            m
        };
        // the same exchange with new times, later or earlier than the old ones
        let mut m = fresh();
        let first = m.visible().cloned().unwrap();
        assert!(m.answer(0));
        for (start, last) in [(8.13, 10.2), (7.9, 9.8)] {
            ask(&mut m, moved("DL1ABC", start, last));
            let now = m.visible().unwrap();
            assert_eq!((&now.question, now.answer), (&first.question, Some(0)));
        }
        // the next transmission of the same station asks
        ask(&mut m, moved("DL1ABC", 14.0, 16.0));
        assert_eq!(m.visible().unwrap().answer, None);

        // another callsign: the question that waits is made again, also when the exchange ends earlier now
        let mut m = fresh();
        ask(&mut m, moved("DL1ABD", 8.1, 9.8));
        assert_eq!(m.visible().unwrap().question.correct_call(), "DL1ABD");
        assert_eq!(m.hold_call(), Some("DL1ABD"));
        // the answer that was given stays
        let mut m = fresh();
        assert!(m.answer(0));
        ask(&mut m, moved("DL1ABD", 8.1, 9.8));
        assert_eq!(m.visible().unwrap().question.correct_call(), "DL1ABC");
        // without a second opinion a callsign that changes without a new word asks nothing, as before
        let mut m = fresh();
        ask(&mut m, moved("DL1ABD", 8.0, 10.0));
        assert_eq!(m.visible().unwrap().question.correct_call(), "DL1ABC");
    }

    #[test]
    fn the_exchanges_are_read_only_to_arm_and_when_ready() {
        let mut m = QuizModel::new();
        assert!(!m.needs_exchanges(Gate::Off));
        assert!(m.needs_exchanges(Gate::Hold));
        m.update(Gate::Hold, &[], None, 0.0);
        assert!(!m.needs_exchanges(Gate::Hold));
        assert!(m.needs_exchanges(Gate::Ready));
        m.update(Gate::Off, &[], None, 0.0);
        assert!(m.needs_exchanges(Gate::Hold));
    }

    #[test]
    fn a_new_session_starts_again() {
        let mut m = QuizModel::new();
        m.update(Gate::Ready, &[ex("DL1ABC", 500.0)], None, 0.0);
        m.clear();
        m.update(Gate::Ready, &[], None, 0.0);
        m.update(Gate::Ready, &[ex("DL1ABC", 5.0)], None, 0.0);
        assert!(m.visible().is_some());
    }
}
