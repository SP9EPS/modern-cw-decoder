//! The notes of a ragchew QSO (T15.19): the other station's callsign, name, QTH, report and the
//! rest of the usual exchange, picked out of the words by English CW conventions. A view: it
//! changes neither the text nor the log. The values are guesses; the operator can correct each
//! one, and a correction is never overwritten.

use crate::exchtracker::expand_cut_numbers;
use crate::over::OverTracker;
use crate::wordfeed::{ChannelWords, Word};
use crate::words::{classify, WordKind, PROC_WORDS};
use cw_core::decoder::DecodedChar;
use std::collections::BTreeMap;

/// How many finished notes the history keeps.
pub const HISTORY_KEPT: usize = 10;

/// The fields of the notes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum NoteField {
    /// The other station's callsign.
    TheirCall,
    /// Their name.
    Name,
    /// Their QTH.
    Qth,
    /// The report they gave me.
    RstForMe,
    /// Their rig.
    Rig,
    /// Their power.
    Pwr,
    /// Their antenna.
    Ant,
    /// Their weather.
    Wx,
    /// Their age.
    Age,
}

impl NoteField {
    /// All fields in the order of the card.
    pub const ALL: [NoteField; 9] = [
        NoteField::TheirCall,
        NoteField::Name,
        NoteField::Qth,
        NoteField::RstForMe,
        NoteField::Rig,
        NoteField::Pwr,
        NoteField::Ant,
        NoteField::Wx,
        NoteField::Age,
    ];
}

/// A value of the notes.
#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    /// The value as received (or as the operator typed it).
    pub value: String,
    /// How many times it was heard (an edited value counts as 2).
    pub seen: u32,
    /// Stream time of the last time it was heard.
    pub t: f64,
    /// The operator typed it.
    pub edited: bool,
}

/// The notes as they stand.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct NotesView {
    /// The fields in the order of [`NoteField::ALL`]; `None` when not heard.
    pub fields: BTreeMap<NoteField, Field>,
    /// Stream time of the first word of this conversation.
    pub t_start: f64,
}

impl NotesView {
    /// One field.
    pub fn get(&self, f: NoteField) -> Option<&Field> {
        self.fields.get(&f)
    }

    /// The value of a field, empty when none.
    pub fn text(&self, f: NoteField) -> &str {
        self.fields.get(&f).map_or("", |x| x.value.as_str())
    }

    /// Nothing noted.
    pub fn is_empty(&self) -> bool {
        self.fields.is_empty()
    }

    /// The report with its digit form in brackets (`5NN (599)`) when it differs.
    pub fn rst_display(&self) -> String {
        let r = self.text(NoteField::RstForMe);
        match expand_cut_numbers(r) {
            Some(d) => format!("{r} ({d})"),
            None => r.to_string(),
        }
    }

    /// One line: `UTC callsign name QTH RST`.
    pub fn line(&self, utc: &str) -> String {
        let mut parts = vec![utc.to_string()];
        for f in [
            NoteField::TheirCall,
            NoteField::Name,
            NoteField::Qth,
            NoteField::RstForMe,
        ] {
            let t = self.text(f);
            if !t.is_empty() {
                parts.push(t.to_string());
            }
        }
        parts.join(" ")
    }
}

#[derive(Clone, Debug)]
struct Collect {
    field: NoteField,
    max: usize,
    words: Vec<String>,
    t: f64,
}

/// The paragraph has two senders: `DE` stands before two different callsigns (the turnover of two
/// stations in one paragraph).
pub fn has_two_senders(words: &[&str]) -> bool {
    let mut after_de: Vec<&str> = Vec::new();
    for i in 0..words.len().saturating_sub(1) {
        if words[i] == "DE"
            && classify(words[i + 1]) == WordKind::Call
            && !after_de.contains(&words[i + 1])
        {
            after_de.push(words[i + 1]);
        }
    }
    after_de.len() > 1
}

/// The sender of one paragraph from its words: the callsign after `DE`, else the callsign before
/// the closing `K` / `KN`. `None` when neither is there (nothing is guessed), and when the paragraph
/// has more than one sender (`DE` with two different callsigns: the turnover of two stations, which
/// one label would put on both). A station that says `DE` with its own callsign twice keeps its label.
pub fn paragraph_sender(words: &[&str]) -> Option<String> {
    let call = |w: &str| classify(w) == WordKind::Call;
    if has_two_senders(words) {
        return None;
    }
    for i in (0..words.len().saturating_sub(1)).rev() {
        if words[i] == "DE" && call(words[i + 1]) {
            return Some(words[i + 1].to_string());
        }
    }
    let n = words.len();
    if n >= 2 && matches!(words[n - 1], "K" | "KN") && call(words[n - 2]) {
        return Some(words[n - 2].to_string());
    }
    None
}

/// Collects the notes of the QSO.
#[derive(Clone, Debug, Default)]
pub struct QsoNotes {
    my_call: Option<String>,
    words: ChannelWords,
    fields: BTreeMap<NoteField, Field>,
    challengers: BTreeMap<NoteField, (String, u32)>,
    edits: BTreeMap<NoteField, String>,
    collect: Option<Collect>,
    de_next: bool,
    /// The operator's own over is being heard (`DE <mycall>` came last): nothing of it is noted (decision 2026-11-30,
    /// review loop 8), so his name, power and report do not replace the partner's.
    mine: bool,
    /// The pause (or RTTY line break) that ends an over (`crate::over`).
    over: OverTracker,
    echo: Option<(NoteField, Vec<String>, usize)>,
    /// The field finished last and when: an error prosign right after it takes its value again.
    last_field: Option<(NoteField, f64)>,
    t_start: Option<f64>,
    history: Vec<NotesView>,
}

/// A signal report as spoken to a ragchew partner: three characters of digits and the cut
/// numbers `N` and `T` (`599`, `5NN`, `57N`), the first a digit 1-5.
fn is_rst(w: &str) -> bool {
    let b = w.as_bytes();
    b.len() == 3
        && (b'1'..=b'5').contains(&b[0])
        && b[1..]
            .iter()
            .all(|c| c.is_ascii_digit() || matches!(c, b'N' | b'T'))
}

/// Words that close a value: the thanks at the end of an over (`WX RAIN TNX QSO`).
const CLOSING_WORDS: [&str; 4] = ["TNX", "TKS", "QSO", "FER"];

const SKIP: [&str; 9] = ["IS", "HR", "NR", "HERE", "MY", "OLD", "NEW", "ABT", "ABOUT"];

/// How many words the value of a field may have.
fn max_words(f: NoteField) -> usize {
    match f {
        NoteField::Qth | NoteField::Rig | NoteField::Ant => 3,
        NoteField::Wx => 4,
        _ => 1,
    }
}

fn is_keyword(w: &str) -> bool {
    matches!(
        w,
        "NAME" | "OP" | "QTH" | "NEAR" | "RST" | "UR" | "RIG" | "PWR" | "ANT" | "WX" | "AGE" | "DE"
    )
}

impl QsoNotes {
    /// Notes for the operator `my_call` (its own callsign is never "their call").
    pub fn new(my_call: Option<String>) -> Self {
        QsoNotes {
            my_call: my_call
                .map(|c| c.trim().to_uppercase())
                .filter(|c| !c.is_empty()),
            ..QsoNotes::default()
        }
    }

    /// Another own callsign.
    pub fn set_my_call(&mut self, my_call: Option<String>) {
        self.my_call = my_call
            .map(|c| c.trim().to_uppercase())
            .filter(|c| !c.is_empty());
    }

    /// One decoded character.
    pub fn push(&mut self, channel: u32, ch: &DecodedChar) {
        for w in self.words.push(channel, ch) {
            self.word(&w);
        }
        // an RTTY line break ends the over like a pause does (the same rule as the text, the alarms and the card)
        if ch.line_break {
            self.over.line_break(ch.time_s);
        }
    }

    /// The final text of `channel` since the last time, as the second opinion judged it (T67.16). The notes wait for it: they are not given the first reading
    /// of such a channel. The first call is empty and says that there will be one; only the spaces end the words of the channel from then on.
    pub fn final_text(&mut self, channel: u32, chars: &[DecodedChar]) {
        self.words.end_with_spaces(channel);
        for ch in chars {
            self.push(channel, ch);
        }
    }

    /// The key silence of `channel` for its word feed (T38.6, [`ChannelWords::set_key_silence`]).
    pub fn set_key_silence(&mut self, channel: u32, silence_s: Option<f64>) {
        self.words.set_key_silence(channel, silence_s);
    }

    /// Stream time advanced.
    pub fn tick(&mut self, now_s: f64) {
        for (_, w) in self.words.tick(now_s) {
            self.word(&w);
        }
    }

    /// A channel closed.
    pub fn end_channel(&mut self, channel: u32) {
        if let Some(w) = self.words.end_channel(channel) {
            self.word(&w);
        }
    }

    /// The operator corrected a field; an empty text removes the correction. A correction is
    /// never overwritten by what is decoded.
    pub fn edit(&mut self, f: NoteField, text: &str) {
        // not trimmed: the operator types the spaces of a two-word QTH one by one
        let t = text.to_uppercase();
        if t.trim().is_empty() {
            self.edits.remove(&f);
        } else {
            self.edits.insert(f, t);
        }
    }

    /// The notes now (corrections included).
    pub fn view(&self) -> NotesView {
        let mut fields = self.fields.clone();
        for (f, v) in &self.edits {
            let t = fields.get(f).map_or(0.0, |x| x.t);
            fields.insert(
                *f,
                Field {
                    value: v.clone(),
                    seen: 2,
                    t,
                    edited: true,
                },
            );
        }
        NotesView {
            fields,
            t_start: self.t_start.unwrap_or(0.0),
        }
    }

    /// The finished notes, oldest first (at most [`HISTORY_KEPT`]).
    pub fn history(&self) -> &[NotesView] {
        &self.history
    }

    /// Starts a new conversation: the notes go to the history, every field is cleared.
    pub fn new_qso(&mut self) {
        let v = self.view();
        if !v.is_empty() {
            self.history.push(v);
            let n = self.history.len();
            if n > HISTORY_KEPT {
                self.history.drain(..n - HISTORY_KEPT);
            }
        }
        self.fields.clear();
        self.challengers.clear();
        self.edits.clear();
        self.collect = None;
        self.echo = None;
        self.last_field = None;
        self.t_start = None;
    }

    fn set(&mut self, f: NoteField, value: String, t: f64) {
        if self.t_start.is_none() {
            self.t_start = Some(t);
        }
        match self.fields.get_mut(&f) {
            None => {
                self.fields.insert(
                    f,
                    Field {
                        value,
                        seen: 1,
                        t,
                        edited: false,
                    },
                );
            }
            Some(cur) if cur.value == value => {
                cur.seen += 1;
                cur.t = t;
            }
            Some(cur) if cur.seen == 1 => {
                cur.value = value;
                cur.t = t;
                self.challengers.remove(&f);
            }
            Some(_) => {
                let n = match self.challengers.get_mut(&f) {
                    Some((v, n)) if *v == value => {
                        *n += 1;
                        *n
                    }
                    _ => {
                        self.challengers.insert(f, (value.clone(), 1));
                        1
                    }
                };
                if n >= 2 {
                    self.challengers.remove(&f);
                    if f == NoteField::TheirCall {
                        // another station confirmed twice: a new conversation
                        self.new_qso();
                        self.set(f, value.clone(), t);
                        self.set(f, value, t);
                    } else if let Some(cur) = self.fields.get_mut(&f) {
                        *cur = Field {
                            value,
                            seen: 2,
                            t,
                            edited: false,
                        };
                    }
                }
            }
        }
    }

    fn finish(&mut self) {
        let Some(c) = self.collect.take() else { return };
        let mut words = c.words;
        if words.is_empty() {
            return;
        }
        let mut extra = 0;
        let n = words.len();
        if n >= 2 && n % 2 == 0 && words[..n / 2] == words[n / 2..] {
            words.truncate(n / 2);
            extra = 1;
        }
        self.last_field = Some((c.field, c.t));
        self.set(c.field, words.join(" "), c.t);
        if extra == 1 {
            self.set(c.field, words.join(" "), c.t);
        } else {
            self.echo = Some((c.field, words, 0));
        }
    }

    fn start(&mut self, field: NoteField, max: usize, t: f64) {
        self.finish();
        self.collect = Some(Collect {
            field,
            max,
            words: Vec::new(),
            t,
        });
    }

    fn word(&mut self, w: &Word) {
        let text = w.text.as_str();
        // a pause longer than a paragraph gap, or a line break, is the end of an over
        let b = self.over.advance(w.t_start, w.t_end);
        if b.new_paragraph {
            self.mine = false;
        }
        // the operator's own over: only `DE` (the next sender) and the word after it are read
        if self.mine && text != "DE" && !self.de_next {
            return;
        }
        // a word that repeats the value just noted
        if let Some((f, ws, i)) = self.echo.take() {
            if ws[i] == text {
                if i + 1 == ws.len() {
                    let value = ws.join(" ");
                    self.set(f, value, w.t_end);
                } else {
                    self.echo = Some((f, ws, i + 1));
                }
                return;
            }
        }
        // the error prosign after a value that is finished already: the value is taken again from the words after it
        if w.prosign && text == "<ERR>" && self.collect.is_none() {
            if let Some((field, t0)) = self
                .last_field
                .take()
                .filter(|(_, t0)| w.t_start - t0 <= 10.0)
            {
                let _ = t0;
                self.collect = Some(Collect {
                    field,
                    max: max_words(field),
                    words: Vec::new(),
                    t: w.t_end,
                });
            }
            return;
        }
        if self.de_next {
            self.de_next = false;
            if classify(text) == WordKind::Call {
                let mine = self.my_call.as_deref() == Some(text);
                if mine != self.mine {
                    self.finish();
                }
                self.mine = mine;
            }
            if classify(text) == WordKind::Call && self.my_call.as_deref() != Some(text) {
                self.set(NoteField::TheirCall, text.to_string(), w.t_end);
                return;
            }
        }
        if let Some(c) = &mut self.collect {
            // the error prosign takes back the word before it and the value goes on (`BERT <ERR> BERTIE`, R5 PR-3)
            if w.prosign && text == "<ERR>" {
                c.words.pop();
                return;
            }
            // a question (`HW?`) or a callsign after the first word of the value ends it
            let power_after_other = c.field != NoteField::Pwr && crate::words::is_power_word(text);
            let ends = w.prosign
                || power_after_other
                || PROC_WORDS.contains(&text)
                || CLOSING_WORDS.contains(&text)
                || is_keyword(text)
                || text.ends_with('?')
                || (!c.words.is_empty()
                    && text.len() >= 4
                    && text.starts_with(|ch: char| ch.is_ascii_alphabetic())
                    && classify(text) == WordKind::Call);
            if !ends {
                let skip = c.words.is_empty() && SKIP.contains(&text);
                if !skip {
                    let field = c.field;
                    let ok = match field {
                        NoteField::Name => {
                            (2..=12).contains(&text.chars().count())
                                && text.chars().all(|ch| ch.is_ascii_alphabetic())
                        }
                        NoteField::RstForMe => is_rst(text),
                        NoteField::Pwr => text.chars().any(|ch| ch.is_ascii_digit()),
                        NoteField::Age => {
                            text.len() == 2 && text.chars().all(|ch| ch.is_ascii_digit())
                        }
                        _ => true,
                    };
                    if ok {
                        c.words.push(text.to_string());
                        c.t = w.t_end;
                    } else if matches!(
                        field,
                        NoteField::Name | NoteField::RstForMe | NoteField::Pwr | NoteField::Age
                    ) && c.words.is_empty()
                    {
                        // the one word after the keyword is not a value: give up
                        self.collect = None;
                        return;
                    }
                    let single = matches!(
                        field,
                        NoteField::Name | NoteField::RstForMe | NoteField::Pwr | NoteField::Age
                    );
                    if let Some(c) = &self.collect {
                        if (single && !c.words.is_empty()) || c.words.len() >= c.max {
                            self.finish();
                        }
                    }
                }
                return;
            }
            self.finish();
            // a power figure inside another value (`RIG K3 100W`) is the power, not part of that value
            if crate::words::is_power_word(text) && !self.fields.contains_key(&NoteField::Pwr) {
                self.set(NoteField::Pwr, text.to_string(), w.t_end);
                return;
            }
        }
        let t = w.t_end;
        match text {
            "DE" => self.de_next = true,
            "NAME" | "OP" => self.start(NoteField::Name, 1, t),
            "QTH" | "NEAR" => self.start(NoteField::Qth, 3, t),
            "RST" | "UR" => self.start(NoteField::RstForMe, 1, t),
            "RIG" => self.start(NoteField::Rig, 3, t),
            "PWR" => self.start(NoteField::Pwr, 1, t),
            "ANT" => self.start(NoteField::Ant, 3, t),
            "WX" => self.start(NoteField::Wx, 4, t),
            "AGE" => self.start(NoteField::Age, 1, t),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wordfeed::tests::feed_chars;

    fn run(notes: &mut QsoNotes, t0: f64, text: &str) {
        let mut feed = ChannelWords::new();
        for w in feed_chars(&mut feed, 0, t0, text) {
            notes.word(&w);
        }
        if let Some(w) = feed.end_channel(0) {
            notes.word(&w);
        }
    }

    fn notes(texts: &[&str]) -> NotesView {
        let mut n = QsoNotes::new(Some("SP9XYZ".into()));
        for (i, t) in texts.iter().enumerate() {
            run(&mut n, 10.0 + 100.0 * i as f64, t);
        }
        n.view()
    }

    #[test]
    fn the_final_text_comes_late_and_in_parts_and_no_silence_cuts_its_words() {
        let mut n = QsoNotes::new(Some("SP9XYZ".into()));
        n.final_text(0, &[]);
        let mut t = 10.0;
        // a cut inside of a long transmission falls into a word
        for (part, end) in [("SP9XYZ DE DL1ABC NAME HA", ""), ("NS QTH BERLIN K", " ")] {
            let tokens = cw_core::token::encode(part).unwrap();
            let space = end.chars().map(|_| cw_core::token::SPACE);
            let mut chars = Vec::new();
            for token in tokens.into_iter().chain(space) {
                t += 0.1;
                chars.push(DecodedChar::new(token, t, 1.0));
            }
            n.final_text(0, &chars);
            for later in [4.0, 8.0] {
                n.set_key_silence(0, Some(later));
                n.tick(t + later);
            }
        }
        n.end_channel(0);
        let v = n.view();
        assert_eq!(v.text(NoteField::TheirCall), "DL1ABC");
        assert_eq!(v.text(NoteField::Name), "HANS");
        assert_eq!(v.text(NoteField::Qth), "BERLIN");
    }

    #[test]
    fn a_typical_first_over_gives_every_field() {
        let v = notes(&[
            "SP9XYZ DE DL1ABC GM OM TNX FER CALL UR RST 579 579 NAME HANS HANS QTH NR BERLIN BERLIN \
             RIG IC7300 PWR 100W ANT DIPOLE WX SUNNY 12C HW? SP9XYZ DE DL1ABC K",
        ]);
        assert_eq!(v.text(NoteField::TheirCall), "DL1ABC");
        assert_eq!(v.get(NoteField::TheirCall).unwrap().seen, 2);
        assert_eq!(v.text(NoteField::RstForMe), "579");
        assert_eq!(v.get(NoteField::RstForMe).unwrap().seen, 2);
        assert_eq!(v.text(NoteField::Name), "HANS");
        assert_eq!(v.get(NoteField::Name).unwrap().seen, 2);
        assert_eq!(v.text(NoteField::Qth), "BERLIN");
        assert_eq!(v.get(NoteField::Qth).unwrap().seen, 2);
        assert_eq!(v.text(NoteField::Rig), "IC7300");
        assert_eq!(v.text(NoteField::Pwr), "100W");
        assert_eq!(v.text(NoteField::Ant), "DIPOLE");
        assert_eq!(v.text(NoteField::Wx), "SUNNY 12C");
    }

    /// Feeds `text` keyed at `wpm` (a character is stamped at its end, three dots follow, a space is four more) from `t0`.
    fn run_at_wpm(notes: &mut QsoNotes, t0: f64, text: &str, wpm: f64) {
        let dit = cw_core::morse::dit_seconds(wpm);
        let mut feed = ChannelWords::new();
        let mut c = t0;
        let mut tick = 0.0;
        for ch in text.chars() {
            let tok = if ch == ' ' {
                c += 4.0 * dit;
                cw_core::token::SPACE
            } else {
                let tok = cw_core::token::encode(&ch.to_string()).unwrap()[0];
                let p = cw_core::morse::pattern(tok).unwrap_or("");
                let units: usize = p
                    .chars()
                    .map(|e| if e == '-' { 3 } else { 1 })
                    .sum::<usize>()
                    + p.len().saturating_sub(1);
                c += units as f64 * dit;
                tok
            };
            // the status ticks of the engine, every half second of stream time
            while tick + 0.5 <= c {
                tick += 0.5;
                for (_, w) in feed.tick(tick) {
                    notes.word(&w);
                }
            }
            for w in feed.push(0, &DecodedChar::new(tok, c, 0.9)) {
                notes.word(&w);
            }
            if tok != cw_core::token::SPACE {
                c += 3.0 * dit;
            }
        }
        if let Some(w) = feed.end_channel(0) {
            notes.word(&w);
        }
    }

    #[test]
    fn slow_keying_does_not_cut_the_values_of_the_notes() {
        // PL-1: at 8 and 12 WPM a `0` or `1` is stamped 2-3 s after the character before; fixed pauses cut `IC7300` into `IC`
        // and `100W` into `1`
        for wpm in [8.0, 12.0, 25.0] {
            let mut n = QsoNotes::new(Some("SP9XYZ".into()));
            run_at_wpm(
                &mut n,
                10.0,
                "SP9XYZ DE G3XYZ UR RST 579 579 NAME TOM TOM QTH LONDON RIG IC7300 PWR 100W ANT DIPOLE = WX CLOUDY = 73 K",
                wpm,
            );
            let v = n.view();
            assert_eq!(v.text(NoteField::Rig), "IC7300", "{wpm} WPM");
            assert_eq!(v.text(NoteField::Pwr), "100W", "{wpm} WPM");
            assert_eq!(v.text(NoteField::Name), "TOM", "{wpm} WPM");
            assert_eq!(v.text(NoteField::RstForMe), "579", "{wpm} WPM");
        }
    }

    #[test]
    fn the_wording_of_a_ragchew_over_gives_the_fields() {
        // PR-3, PR-5, PR-9, PL-5: `NAME HERE IS`, a correction after `<ERR>`, the report said once, power apart from the rig
        let v = notes(&[
            "SP9XYZ DE OK1ABC UR RST 569 = NAME HERE IS BERT <ERR> BERTIE BERTIE = QTH PRAHA PRAHA = RIG IS OLD TS830S PWR ABT 80W ANT DIPOLE K ",
        ]);
        assert_eq!(v.text(NoteField::TheirCall), "OK1ABC");
        assert_eq!(v.text(NoteField::RstForMe), "569");
        assert_eq!(v.text(NoteField::Name), "BERTIE");
        assert_eq!(v.text(NoteField::Qth), "PRAHA");
        assert_eq!(v.text(NoteField::Rig), "TS830S");
        assert_eq!(v.text(NoteField::Pwr), "80W");
        let v = notes(&["SP9XYZ DE G4XYZ UR RST 569 5N69 = RIG HOMEBREW 5W QRP = PWR 5W K "]);
        assert_eq!(v.text(NoteField::RstForMe), "569");
        assert_eq!(v.text(NoteField::Pwr), "5W");
        assert!(
            !v.text(NoteField::Rig).contains("5W"),
            "{}",
            v.text(NoteField::Rig)
        );
        let v = notes(&["SP9XYZ DE G4XYZ UR RST 559 QSB = RIG HR K3 100W = K "]);
        assert_eq!(v.text(NoteField::RstForMe), "559");
        assert_eq!(v.text(NoteField::Rig), "K3");
        assert_eq!(v.text(NoteField::Pwr), "100W");
    }

    #[test]
    fn the_operators_own_over_is_not_noted() {
        // decision 2026-11-30: his name, power and report do not replace the partner's; the weather ends at the thanks
        let mut n = QsoNotes::new(Some("SP9XYZ".into()));
        run(&mut n, 10.0, "SP9XYZ DE G3XYZ UR RST 579 579 NAME TOM TOM QTH LONDON LONDON PWR 50W WX SUNNY TNX QSO K ");
        run(
            &mut n,
            40.0,
            "G3XYZ DE SP9XYZ UR RST 599 599 NAME JAN JAN QTH KRAKOW PWR 100W WX RAIN TNX QSO K ",
        );
        run(&mut n, 70.0, "SP9XYZ DE G3XYZ R R TNX FER QSO K ");
        let v = n.view();
        assert_eq!(v.text(NoteField::TheirCall), "G3XYZ");
        assert_eq!(v.text(NoteField::Name), "TOM");
        assert_eq!(v.text(NoteField::RstForMe), "579");
        assert_eq!(v.text(NoteField::Qth), "LONDON");
        assert_eq!(v.text(NoteField::Pwr), "50W");
        assert_eq!(v.text(NoteField::Wx), "SUNNY");
    }

    #[test]
    fn an_rtty_line_break_ends_the_operators_own_over_like_a_pause() {
        // the same over without a pause of 3 s: only the line break tells that the partner is on again
        let feed = |text: &str, t0: f64, n: &mut QsoNotes, brk: Option<f64>| {
            for (i, t) in cw_core::token::encode(text)
                .unwrap()
                .into_iter()
                .enumerate()
            {
                n.push(0, &DecodedChar::new(t, t0 + 0.1 * i as f64, 0.9));
            }
            if let Some(tb) = brk {
                n.push(0, &DecodedChar::line_break(tb, 0.9));
            }
        };
        let run_over = |line_break: bool| {
            let mut n = QsoNotes::new(Some("SP9XYZ".into()));
            feed(
                "G3XYZ DE SP9XYZ NAME JAN K ",
                10.0,
                &mut n,
                line_break.then_some(13.2),
            );
            feed("NAME TOM ", 13.4, &mut n, None);
            n.end_channel(0);
            n.view().text(NoteField::Name).to_string()
        };
        assert_eq!(
            run_over(false),
            "",
            "without the break it is still his over"
        );
        assert_eq!(run_over(true), "TOM");
    }

    #[test]
    fn my_own_call_is_never_their_call() {
        let v = notes(&["DL1ABC DE SP9XYZ K"]);
        assert!(v.get(NoteField::TheirCall).is_none());
        let mut n = QsoNotes::new(None);
        run(&mut n, 1.0, "DL1ABC DE SP9XYZ K");
        assert_eq!(n.view().text(NoteField::TheirCall), "SP9XYZ");
    }

    #[test]
    fn keywords_with_is_and_hr_and_the_cut_report() {
        let v = notes(&["MY NAME IS HANS QTH IS BERLIN ES RST IS 5NN PWR 5W ANT HR YAGI AGE 25"]);
        assert_eq!(v.text(NoteField::Name), "HANS");
        // ES is a procedural word: the QTH ends before it
        assert_eq!(v.text(NoteField::Qth), "BERLIN");
        assert_eq!(v.text(NoteField::RstForMe), "5NN");
        assert_eq!(v.rst_display(), "5NN (599)");
        assert_eq!(v.text(NoteField::Pwr), "5W");
        assert_eq!(v.text(NoteField::Ant), "YAGI");
        assert_eq!(v.text(NoteField::Age), "25");
        assert_eq!(notes(&["UR 57N"]).rst_display(), "57N (579)");
    }

    #[test]
    fn a_word_that_is_not_a_name_gives_nothing() {
        let v = notes(&["NAME 73 QTH"]);
        assert!(v.get(NoteField::Name).is_none());
    }

    #[test]
    fn a_different_value_replaces_a_single_reading_but_not_a_confirmed_one() {
        // heard once, then another: the first was probably wrong
        let v = notes(&["NAME HANX", "NAME HANS"]);
        assert_eq!(v.text(NoteField::Name), "HANS");
        // heard twice: one different reading does not replace it, two do
        let v = notes(&["NAME HANS HANS", "NAME HAND"]);
        assert_eq!(v.text(NoteField::Name), "HANS");
        let v = notes(&["NAME HANS HANS", "NAME HAND", "NAME HAND"]);
        assert_eq!(v.text(NoteField::Name), "HAND");
        assert_eq!(v.get(NoteField::Name).unwrap().seen, 2);
        // a value heard again counts
        let v = notes(&["NAME HANS", "NAME HANS"]);
        assert_eq!(v.get(NoteField::Name).unwrap().seen, 2);
    }

    #[test]
    fn another_station_confirmed_twice_starts_a_new_conversation() {
        let mut n = QsoNotes::new(Some("SP9XYZ".into()));
        run(&mut n, 10.0, "SP9XYZ DE DL1ABC NAME HANS HANS K");
        run(&mut n, 110.0, "SP9XYZ DE DL1ABC K");
        assert_eq!(n.view().get(NoteField::TheirCall).unwrap().seen, 2);
        run(&mut n, 210.0, "SP9XYZ DE G3XYZ K");
        // one reading of another call changes nothing yet
        assert_eq!(n.view().text(NoteField::TheirCall), "DL1ABC");
        assert!(n.history().is_empty());
        run(&mut n, 310.0, "SP9XYZ DE G3XYZ NAME TOM TOM K");
        let v = n.view();
        assert_eq!(v.text(NoteField::TheirCall), "G3XYZ");
        assert_eq!(v.text(NoteField::Name), "TOM");
        assert_eq!(n.history().len(), 1);
        assert_eq!(n.history()[0].text(NoteField::Name), "HANS");
    }

    #[test]
    fn the_operator_edit_has_priority_and_can_be_removed() {
        let mut n = QsoNotes::new(None);
        run(&mut n, 10.0, "NAME HANX");
        n.edit(NoteField::Name, "hans");
        run(&mut n, 110.0, "NAME HANZ HANZ");
        let v = n.view();
        assert_eq!(v.text(NoteField::Name), "HANS");
        assert!(v.get(NoteField::Name).unwrap().edited);
        n.edit(NoteField::Name, "");
        assert_eq!(n.view().text(NoteField::Name), "HANZ");
    }

    #[test]
    fn new_qso_keeps_ten_in_the_history_and_clears_the_fields() {
        let mut n = QsoNotes::new(None);
        for i in 0..12 {
            run(
                &mut n,
                10.0 * i as f64,
                &format!("NAME AB{}", "C".repeat(i % 5 + 1)),
            );
            n.new_qso();
        }
        assert_eq!(n.history().len(), HISTORY_KEPT);
        assert!(n.view().is_empty());
        // an empty conversation is not kept
        n.new_qso();
        assert_eq!(n.history().len(), HISTORY_KEPT);
    }

    #[test]
    fn the_line_of_the_note() {
        let v = notes(&["SP9XYZ DE DL1ABC UR RST 599 NAME HANS QTH BERLIN K"]);
        assert_eq!(v.line("12:34"), "12:34 DL1ABC HANS BERLIN 599");
    }

    #[test]
    fn the_sender_of_a_paragraph() {
        assert_eq!(
            paragraph_sender(&["SP9XYZ", "DE", "DL1ABC", "GM", "K"]),
            Some("DL1ABC".into())
        );
        assert_eq!(
            paragraph_sender(&["CQ", "CQ", "DE", "G3XYZ"]),
            Some("G3XYZ".into())
        );
        assert_eq!(
            paragraph_sender(&["TNX", "FER", "QSO", "DL1ABC", "K"]),
            Some("DL1ABC".into())
        );
        // two stations in one paragraph (the turnover): no label; one station saying DE twice keeps it
        assert_eq!(
            paragraph_sender(&[
                "SP9ABC", "DE", "DL1XYZ", "599", "K", "DL1XYZ", "DE", "SP9ABC", "599"
            ]),
            None
        );
        assert_eq!(
            paragraph_sender(&[
                "SP9XYZ", "DE", "DL1ABC", "GM", "73", "SP9XYZ", "DE", "DL1ABC", "K"
            ])
            .as_deref(),
            Some("DL1ABC")
        );
        assert_eq!(paragraph_sender(&["FB", "OM", "KN"]), None);
        assert_eq!(paragraph_sender(&["NAME", "HANS"]), None);
        assert_eq!(paragraph_sender(&[]), None);
    }

    #[test]
    fn push_and_tick_work_like_the_words() {
        let mut n = QsoNotes::new(None);
        for (i, tok) in cw_core::token::encode("NAME HANS")
            .unwrap()
            .into_iter()
            .enumerate()
        {
            n.push(0, &DecodedChar::new(tok, 1.0 + 0.1 * i as f64, 0.9));
        }
        n.tick(2.5);
        n.tick(4.0);
        n.end_channel(0);
        assert_eq!(n.view().text(NoteField::Name), "HANS");
    }
}
