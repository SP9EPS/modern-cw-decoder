//! The notes of a ragchew QSO (T15.19): the other station's callsign, name, QTH, report and the
//! rest of the usual exchange, picked out of the words by English CW conventions. A view: it
//! changes neither the text nor the log. The values are guesses; the operator can correct each
//! one, and a correction is never overwritten.

use crate::exchtracker::expand_cut_numbers;
use crate::over::{OverTracker, OVER_GAP_S, PARAGRAPH_GAP_S};
use crate::sender::near_station;
use crate::wordfeed::{ChannelWords, Word};
use crate::words::{classify, is_power_word, WordKind, PROC_WORDS};
use cw_core::decoder::DecodedChar;
use cw_core::morse::pattern;
use cw_core::token::encode_lossy;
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
    link: Link,
}

/// How sure it is that a name after a keyword is one: a foreign keyword stands in other sentences too (`PSE NOMBRE OTRA VEZ`, `LE NOM DU VILLAGE`).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Link {
    /// Nothing more is needed: an English keyword, `MI NOMBRE`, or the verb came (`IMIE TO JANEK`).
    Sure,
    /// The verb may still come; without it the name counts when it is sent twice.
    Open,
    /// The same after `NOME`, which is also a town in Alaska: its verb is `E` only.
    OpenNome,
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

/// Words that end an over: `K` after a signature or before a pause, the others wherever they stand.
const OVER_WORDS: [&str; 8] = ["K", "KN", "BK", "SK", "<KN>", "<BK>", "<SK>", "<AR>"];

/// An over that begins this long (stream seconds) after the last one ended is no quick answer to it: a station that is not heard here was on in between.
const ANSWER_S: f64 = 10.0;

/// No other station answers as soon as this (stream seconds) after the last letter; a gap between two words is no pause either.
const JOINED_S: f64 = 0.3;

/// How many overs the notes remember.
const OVERS_KEPT: usize = 400;

/// A value that was read.
#[derive(Clone, Debug)]
struct Said {
    field: NoteField,
    value: String,
    t: f64,
    /// Counts only while the station has nothing in this field.
    weak: bool,
}

/// What stands between two ends of an over, or between two signatures: the text of one station.
#[derive(Clone, Debug, Default)]
struct Over {
    channel: u32,
    /// The station that signed it, and the one it calls.
    signer: Option<usize>,
    to: Option<usize>,
    /// The first and the last letter.
    t: (f64, f64),
    /// Words that are no part of a signature and no end of an over.
    content: usize,
    /// It ended with `K`, `BK` and the like.
    closed: bool,
    /// `DE <call>` after values that nobody signed: the signature of this over when the over ends now, that of the next one when it goes on.
    pending: Option<(usize, Option<usize>)>,
    /// It has not gone on since.
    quiet: bool,
    said: Vec<Said>,
}

/// A station that signed or was called.
#[derive(Clone, Debug, Default)]
struct Party {
    /// Its callsign as it was read, each reading with how many times and when last.
    calls: Vec<(String, u32, f64)>,
    /// How many times it signed.
    signed: u32,
    /// When it signed first.
    t: f64,
    /// What the operator typed into its card.
    edits: BTreeMap<NoteField, String>,
}

impl Party {
    /// The callsign read most often, of equals the last one.
    fn call(&self) -> Option<&(String, u32, f64)> {
        let mut best = self.calls.first()?;
        for c in &self.calls {
            if (c.1, c.2) >= (best.1, best.2) {
                best = c;
            }
        }
        Some(best)
    }

    /// The callsign was read, `times` of them after `DE`.
    fn read(&mut self, call: &str, times: u32, t: f64) {
        match self.calls.iter_mut().find(|c| c.0 == call) {
            Some(c) => (c.1, c.2) = (c.1 + times, t),
            None => self.calls.push((call.to_string(), times, t)),
        }
    }

    fn typed_call(&self) -> Option<&str> {
        self.edits.get(&NoteField::TheirCall).map(|c| c.trim())
    }

    fn is_exactly(&self, call: &str) -> bool {
        self.typed_call() == Some(call) || self.calls.iter().any(|c| c.0 == call)
    }

    /// The least number of letters between `call` and a reading of this callsign.
    fn off(&self, call: &str) -> usize {
        let calls = self.calls.iter().map(|c| c.0.as_str());
        let off = calls.chain(self.typed_call()).map(|c| letters_off(c, call));
        off.min().unwrap_or(usize::MAX)
    }
}

/// How many letters must be replaced, added or left out to get `b` from `a`.
fn letters_off(a: &str, b: &str) -> usize {
    cw_core::score::edit_distance(a.as_bytes(), b.as_bytes())
}

/// Collects the notes of the QSO.
///
/// Every value belongs to an over, every over to a station: the one that signs it at its beginning or its end. An over without a signature belongs to the station
/// that the over before or after it leaves as the only one ([`QsoNotes::owners`]), or to nobody, and then its values are not shown. The card shows one station.
#[derive(Clone, Debug, Default)]
pub struct QsoNotes {
    my_call: Option<String>,
    words: ChannelWords,
    readers: BTreeMap<u32, Reader>,
    /// The over that is being sent on a channel.
    open: BTreeMap<u32, usize>,
    overs: Vec<Over>,
    parties: Vec<Party>,
    /// The station of the card, and those whose cards stood there before it.
    card: Option<usize>,
    before: Vec<usize>,
    /// The station that signed last.
    last_signer: Option<usize>,
    /// What the operator typed while no station had signed.
    loose_edits: BTreeMap<NoteField, String>,
    /// The finished notes of the conversations before this one.
    archive: Vec<NotesView>,
    shown: NotesView,
    history: Vec<NotesView>,
}

/// What a word says of the over it stands in.
#[derive(Clone, Debug)]
enum Read {
    /// The over ended before this word: `closed` by `K` and the like, or by a pause alone.
    End {
        closed: bool,
    },
    /// A word, whether it is one that ends an over or repeats the signature.
    Word {
        t: (f64, f64),
        ends: bool,
        sign: bool,
    },
    /// `to DE call`; `joined`: no pause stands before it.
    Sign {
        joined: bool,
        call: String,
        to: Option<String>,
        t: f64,
    },
    /// The callsign once more after the signature.
    Again(String, f64),
    Said(Said),
}

/// Reads the words of one channel: the values and the marks of the overs.
#[derive(Clone, Debug, Default)]
struct Reader {
    collect: Option<Collect>,
    de_next: bool,
    /// The word before.
    last_word: String,
    /// The callsign before `DE`.
    to: Option<String>,
    /// The callsign that signed, until another word than it comes.
    signed: Option<String>,
    /// A foreign keyword stood in this over ([`FILLERS_AFTER_FOREIGN`]).
    foreign: bool,
    /// The words of this over since the last prosign, the last few.
    recent: Vec<String>,
    /// The name in `echo` was not noted yet: it has to come once more ([`Link`]).
    unsaid: bool,
    /// How many words were read since the over began.
    began: usize,
    /// Whether the last three words followed the one before without a pause.
    joined: [bool; 3],
    /// The length of a dot in the latest words, seconds.
    dots: Vec<f64>,
    /// The pause (or RTTY line break) that ends an over (`crate::over`).
    over: OverTracker,
    echo: Option<(NoteField, Vec<String>, usize)>,
    /// The field finished last and when: an error prosign right after it takes its value again.
    last_field: Option<(NoteField, f64)>,
    /// What the last words said.
    out: Vec<Read>,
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
const CLOSING_WORDS: [&str; 5] = ["TNX", "TKS", "QSO", "FER", "BTU"];

const SKIP: [&str; 9] = ["IS", "HR", "NR", "HERE", "MY", "OLD", "NEW", "ABT", "ABOUT"];

/// Words of a sentence that no radio, antenna or town goes on with: the value ends before them (`DIPOLE UP 10 M`), and right after the keyword they say that there is none
/// (`ANT NEEDS WORK`, `WHAT RIG DO U USE`, `RIG IS ON THE DESK`, `NAME OF THE TOWN`).
const SENTENCE_WORDS: [&str; 40] = [
    "UP", "ON", "IN", "AT", "OF", "TO", "FROM", "BY", "FOR", "WITH", "WID", "INTO", "OUT", "OVER",
    "AND", "OR", "BUT", "SO", "IF", "THAT", "THIS", "WHICH", "DO", "DID", "DOES", "HAS", "HAVE",
    "WAS", "WILL", "CAN", "NEEDS", "WORK", "WORKS", "FELL", "BROKE", "I", "U", "WE", "NOT", "JUST",
];

/// Words that go on in the name of a town (`ISLE OF MAN`, `NEWCASTLE ON TYNE`); with nothing of a name after it, it is no part of the value.
const TOWN_JOINS: [&str; 3] = ["OF", "ON", "DO"];

/// Words before the name of a radio or an antenna that are no part of it (`A SMALL LOOP`).
const ARTICLES: [&str; 8] = ["A", "AN", "THE", "SMALL", "BIG", "LARGE", "SIMPLE", "HOME"];

/// The word for the name in Polish, Czech, Finnish, Spanish, Italian, French and German (there `NAME` as well).
const FOREIGN_NAME: [&str; 9] = [
    "IMIE", "JMENO", "NIMI", "NIMENI", "NOMBRE", "NOME", "NOM", "PRENOM", "VORNAME",
];

/// The word for the report where it is not `RST`: Polish, Finnish, Italian, Spanish.
const FOREIGN_REPORT: [&str; 4] = ["RAPORT", "RAPORTTI", "RAPPORTO", "REPORTE"];

/// After one of these the word for the name or the report is not what the sender says of itself (`TWOJE IMIE`), or gives to the other station
/// (`DZIEKUJE ZA RAPORT`), and `NOME` is the town in Alaska (`FROM NOME`).
const NOT_ITS_OWN: [&str; 27] = [
    "TWOJE", "TVOJE", "DEIN", "IHR", "SINUN", "TU", "SU", "TUO", "SUO", "TON", "VOTRE", "ZA",
    "PER", "POR", "DEL", "MOJ", "MUJ", "MIO", "MI", "MINUN", "FROM", "IN", "AT", "TO", "OF", "NR",
    "NEAR",
];

/// Before the English keywords of the name and the town they say that it is the other station's (`DEIN NAME IST KARL`, `TWOJ QTH JEST LODZ`). `TU` is not
/// here: it is "thank you" in CW.
const YOURS: [&str; 13] = [
    "DEIN", "DEINE", "IHR", "IHRE", "TWOJ", "TWOJE", "TVUJ", "TVOJE", "SINUN", "TUO", "SUO", "TON",
    "VOTRE",
];

/// The report after these is one that the sender has got (`GRACIAS POR SU REPORTE`), also with a word of [`BETWEEN`] after them.
const THANKS: [&str; 14] = [
    "DANKE",
    "DANK",
    "ZA",
    "POR",
    "PER",
    "DEL",
    "DZIEKI",
    "DZIEKUJE",
    "GRACIAS",
    "GRAZIE",
    "KIITOS",
    "OTRZYMALEM",
    "RECIBIDO",
    "RICEVUTO",
];

/// What stands between the thanks and the report.
const BETWEEN: [&str; 18] = [
    "FUER", "FUR", "DEN", "DEINEN", "EL", "IL", "LA", "LO", "TU", "SU", "TUO", "SUO", "TWOJ",
    "DOBRY", "BUEN", "BUON", "BEL", "TAK",
];

/// The verbs (and the like) after a foreign keyword of the name.
const NAME_LINKS: [&str; 10] = [
    "IST", "JEST", "MAM", "JE", "ON", "E", "ES", "EST", "TO", "HIER",
];

/// Small words of these languages between the keyword and the value (`NAME IST KARL`, `QTH BEI KASSEL`, `NA IMIE MAM`), none of them a word of English or
/// an abbreviation of CW. The name of a town ends before them.
const FOREIGN_FILLERS: [&str; 7] = ["IST", "BEI", "HIER", "JEST", "MAM", "JE", "NAHE"];

/// The same, but also words of English or abbreviations of CW (`ES`, `ON`, `E`): only after a foreign keyword in the same over.
const FILLERS_AFTER_FOREIGN: [&str; 14] = [
    "ON", "E", "ES", "EST", "TO", "SE", "U", "W", "V", "EN", "A", "IN", "MOJE", "PRES",
];

/// Those of them that may be a name (`NAME BEI BEI`): with the English keyword of the name they are one.
const FILLER_OR_NAME: [&str; 4] = ["BEI", "MAM", "JE", "NAHE"];

/// Small words of these languages that are no name and no town, and no word of English: a value ends before them.
const FOREIGN_SMALL: [&str; 27] = [
    "DER", "DEM", "EIN", "EINE", "EINEN", "UND", "ICH", "AUF", "NICHT", "AUCH", "ABER", "MEIN",
    "MEINE", "NIE", "CZY", "ORAZ", "NENI", "MUY", "PERO", "DELLA", "SONO", "AVEC", "SUIS", "BITTE",
    "PROSZE", "PROSIM", "POR",
];

/// The same, but also a name in India and a town in Belgium: only after a foreign keyword in the same over.
const SMALL_AFTER_FOREIGN: [&str; 2] = ["DAS", "OLEN"];

/// The words that tell an antenna.
const ANTENNA_WORDS: [&str; 37] = [
    "DIPOLE", "DIPOL", "DP", "YAGI", "BEAM", "LOOP", "VERTICAL", "VERT", "GP", "WIRE", "LONGWIRE",
    "LW", "EFHW", "ENDFED", "INV", "INVERTED", "INVV", "WINDOM", "ZEPP", "DOUBLET", "DELTA",
    "QUAD", "HEXBEAM", "HEX", "MOXON", "WHIP", "SLOPER", "BEVERAGE", "RANDOM", "MAGLOOP", "OCF",
    "LEVY", "EL", "ELE", "FED", "PLANE", "WAVE",
];

/// The words that tell a radio without its number: makers and kinds.
const RIG_WORDS: [&str; 39] = [
    "HOMEBREW",
    "HOMEMADE",
    "HB",
    "KENWOOD",
    "YAESU",
    "ICOM",
    "ELECRAFT",
    "TENTEC",
    "TEN-TEC",
    "FLEX",
    "FLEXRADIO",
    "DRAKE",
    "COLLINS",
    "HEATHKIT",
    "HALLICRAFTERS",
    "XIEGU",
    "ANAN",
    "SUNSDR",
    "ALINCO",
    "SWAN",
    "ATLAS",
    "TRANSCEIVER",
    "TRANSMITTER",
    "TRX",
    "TCVR",
    "XCVR",
    "TX",
    "SDR",
    "KIT",
    "QRP",
    "QCX",
    "VALVE",
    "TUBE",
    "ROCKMITE",
    "QMX",
    "TEC",
    "OMNI",
    "ARGONAUT",
    "USDX",
];

/// Whether the words of a value name what the field asks for: an antenna or a radio has a word of the lists (of five letters and more also one letter off, as it may be
/// received) or a type with a number (`G5RV`, `3EL`, `FT817`, `ICOM 7300`). The other fields have checks of their own.
fn looks_like(field: NoteField, words: &[String]) -> bool {
    let known = |list: &[&str]| {
        words.iter().any(|w| {
            list.iter()
                .any(|k| w == k || k.len() > 4 && near_station(w, k))
        })
    };
    let digits = |w: &str| w.bytes().filter(u8::is_ascii_digit).count();
    // `40M` is a band or a height
    let is_type = |w: &String| {
        let is_length = w.strip_suffix('M').is_some_and(|d| digits(d) == d.len());
        digits(w) > 0 && digits(w) < w.len() && !is_length
    };
    match field {
        NoteField::Ant => known(&ANTENNA_WORDS) || words.iter().any(is_type),
        NoteField::Rig => {
            known(&RIG_WORDS)
                || words
                    .iter()
                    .any(|w| is_type(w) || digits(w) == w.len() && w.len() > 2)
        }
        _ => true,
    }
}

/// Whether `text` is the rest of a number that the last word of a value begins: a power (`1`, `00W`) or the type of a radio (`TS59`, `0`).
fn goes_on(field: NoteField, last: &str, text: &str) -> bool {
    let is_number = |w: &str| !w.is_empty() && w.bytes().all(|b| b.is_ascii_digit());
    let digits = |makers: &[&str]| {
        makers
            .iter()
            .find_map(|m| last.strip_prefix(m).map(str::len))
    };
    match field {
        NoteField::Pwr => is_number(last) && text.starts_with('0') && is_power_word(text),
        NoteField::Rig => {
            let begun = digits(&["IC", "FT", "TS"]);
            let is_type = is_number(last.get(2..).unwrap_or(""));
            begun.is_some_and(|n| n < 3) && is_type && is_number(text)
        }
        _ => false,
    }
}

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

/// The field that a foreign keyword opens after the words `before` it.
fn foreign_field(w: &str, before: &[String]) -> Option<(NoteField, Link)> {
    let last = before.last().map_or("", String::as_str);
    if FOREIGN_NAME.contains(&w) {
        // `MI NOMBRE`, `MOJ RAPORT`: what is mine is my name, but the report I got
        let mine = ["MI", "MIO", "MINUN"].contains(&last);
        let link = match w {
            _ if mine => Link::Sure,
            "NOME" => Link::OpenNome,
            _ => Link::Open,
        };
        (mine || !NOT_ITS_OWN.contains(&last)).then_some((NoteField::Name, link))
    } else if FOREIGN_REPORT.contains(&w) {
        let given = ["TU", "SU", "TUO", "SUO"].contains(&last);
        let mut thanks = before.iter().rev().map(String::as_str);
        let thanks = thanks.find(|w| !BETWEEN.contains(w));
        let got = thanks.is_some_and(|w| THANKS.contains(&w));
        let its_own = given || !NOT_ITS_OWN.contains(&last);
        (its_own && !got).then_some((NoteField::RstForMe, Link::Sure))
    } else {
        None
    }
}

impl Reader {
    fn finish(&mut self) {
        let Some(c) = self.collect.take() else { return };
        let mut words = c.words;
        // `LONDON ON` of `LONDON ON THE THAMES`
        words.pop_if(|w| c.field == NoteField::Qth && TOWN_JOINS.contains(&w.as_str()));
        if words.is_empty() || !looks_like(c.field, &words) {
            return;
        }
        let mut extra = 0;
        let n = words.len();
        if n >= 2 && n % 2 == 0 && words[..n / 2] == words[n / 2..] {
            words.truncate(n / 2);
            extra = 1;
        }
        // `3EL YAGI 3EL YAGI` is longer than a value may be
        if n == 3 && words[0] == words[2] {
            words.pop();
        }
        self.last_field = Some((c.field, c.t));
        if c.link != Link::Sure {
            // the name after a foreign keyword without its verb: only when it is sent once more
            self.unsaid = true;
            self.echo = Some((c.field, words, 0));
            return;
        }
        self.unsaid = false;
        self.say(c.field, words.join(" "), c.t);
        if extra == 1 {
            self.say(c.field, words.join(" "), c.t);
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
            link: Link::Sure,
        });
    }

    fn word(&mut self, w: &Word) {
        let text = w.text.as_str();
        let before = std::mem::replace(&mut self.last_word, text.to_string());
        let after_ur = before == "UR";
        // (a letter is stamped at its end: at slow keying the first one takes seconds)
        let t_start = w.t_start - self.first_letter_s(w);
        let end = self.over.last_end().unwrap_or(0.0);
        let dot = self.dots.last().copied().unwrap_or(0.0);
        self.joined = [
            self.joined[1],
            self.joined[2],
            t_start - end < JOINED_S.max(9.0 * dot),
        ];
        let b = self.over.advance(t_start, w.t_end);
        let closed = self.began > 1 && OVER_WORDS.contains(&before.as_str());
        // a pause longer than a paragraph gap ends an over, a shorter one or a line break when a word said so (an RTTY over has many lines)
        if self.began > 0 && (b.by_pause || b.new_over && closed) {
            self.end_over(closed);
        }
        // the word after `DE <call>`: `DE G3XYZ G3XYZ PSE K`, the second one perhaps read otherwise
        let is_call = classify(text) == WordKind::Call;
        let again = |c: &str| c == text || text == "PSE" || is_call && letters_off(c, text) <= 2;
        let sign = self.signed.as_deref().is_some_and(again);
        let signed = self.signed.take_if(|_| !sign).is_some() || sign;
        if sign && is_call {
            self.out.push(Read::Again(text.to_string(), w.t_end));
        }
        let ends = match text {
            "K" | "<AR>" => signed,
            _ => OVER_WORDS.contains(&text),
        };
        self.out.push(Read::Word {
            t: (t_start, w.t_end),
            ends: ends || text == "K",
            sign,
        });
        self.began += 1;
        self.value(w, before, after_ur);
        if w.prosign || text == "=" {
            self.recent.clear();
        } else {
            self.recent.push(text.to_string());
            let n = self.recent.len();
            self.recent.drain(..n.saturating_sub(5));
        }
        // (`BK` that begins an over ends none)
        if ends && self.began > 1 {
            self.end_over(true);
        }
    }

    /// How long the first letter of a word took, by the speed of the latest words; 0 while that is not known.
    fn first_letter_s(&mut self, w: &Word) -> f64 {
        let tokens = if w.prosign {
            Vec::new()
        } else {
            encode_lossy(&w.text)
        };
        let dots = tokens.iter().map(|t| {
            let marks = pattern(*t).unwrap_or("").chars();
            marks.map(|m| if m == '-' { 4.0 } else { 2.0 }).sum::<f64>() - 1.0
        });
        let dots: Vec<f64> = dots.collect();
        let Some((first, rest)) = dots.split_first() else {
            return 0.0;
        };
        if !rest.is_empty() {
            let all: f64 = rest.iter().map(|d| d + 3.0).sum();
            self.dots.push((w.t_end - w.t_start) / all);
            let n = self.dots.len();
            self.dots.drain(..n.saturating_sub(9));
        }
        let mut sorted = self.dots.clone();
        sorted.sort_by(f64::total_cmp);
        sorted.get(sorted.len() / 2).map_or(0.0, |d| d * first)
    }

    fn end_over(&mut self, closed: bool) {
        self.finish();
        (self.echo, self.last_field, self.signed) = (None, None, None);
        (self.de_next, self.foreign, self.began) = (false, false, 0);
        self.unsaid = false;
        self.recent.clear();
        self.out.push(Read::End { closed });
    }

    fn say(&mut self, field: NoteField, value: String, t: f64) {
        let weak = false;
        self.out.push(Read::Said(Said {
            field,
            value,
            t,
            weak,
        }));
    }

    /// The word as a part of a value or of a signature.
    fn value(&mut self, w: &Word, before: String, after_ur: bool) {
        let text = w.text.as_str();
        // a word that repeats the value just noted
        if let Some((f, ws, i)) = self.echo.take() {
            if ws[i] == text {
                if i + 1 == ws.len() {
                    let value = ws.join(" ");
                    if std::mem::take(&mut self.unsaid) {
                        self.foreign = true;
                        self.say(f, value.clone(), w.t_end);
                    }
                    self.say(f, value, w.t_end);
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
                    link: if self.unsaid { Link::Open } else { Link::Sure },
                });
            }
            return;
        }
        if self.de_next {
            self.de_next = false;
            if classify(text) == WordKind::Call {
                self.finish();
                self.signed = Some(text.to_string());
                self.out.push(Read::Sign {
                    joined: self.joined[if self.to.is_some() { 0 } else { 1 }],
                    call: text.to_string(),
                    to: self.to.take(),
                    t: w.t_end,
                });
                return;
            }
        }
        if let Some(c) = &mut self.collect {
            // `100W` that came in two parts, `1` and `00W`, or `TS590` as `TS59` and `0`
            let part = c.words.last_mut().filter(|w| goes_on(c.field, w, text));
            let joined = part.map(|w| w.push_str(text)).is_some();
            let power = c.field == NoteField::Pwr && !c.words.is_empty();
            if power {
                self.finish();
            }
            if joined {
                return;
            }
        }
        // a foreign keyword, but not the town in Alaska (`QTH IS NOME`)
        let is_town = (self.collect.as_ref())
            .is_some_and(|c| c.field == NoteField::Qth && c.words.is_empty());
        // (nor the weather there: `WX NOME IS COLD`)
        let is_weather = (self.collect.as_ref()).is_some_and(|c| c.field == NoteField::Wx);
        let foreign = foreign_field(text, &self.recent).filter(|_| !after_ur && !is_town);
        if let Some((field, link)) =
            foreign.filter(|(_, link)| *link != Link::OpenNome || !is_weather)
        {
            self.start(field, 1, w.t_end);
            if let Some(c) = &mut self.collect {
                c.link = link;
            }
            self.foreign |= link != Link::OpenNome;
            return;
        }
        if let Some(c) = &mut self.collect {
            let linked = match c.link {
                Link::Sure => false,
                Link::Open => NAME_LINKS.contains(&text),
                Link::OpenNome => text == "E",
            };
            if linked && c.words.is_empty() {
                c.link = Link::Sure;
                self.foreign = true;
                return;
            }
            let or_name = c.field == NoteField::Name && FILLER_OR_NAME.contains(&text);
            let is_small = FOREIGN_FILLERS.contains(&text) && (self.foreign || !or_name)
                || self.foreign && FILLERS_AFTER_FOREIGN.contains(&text);
            if is_small && c.words.is_empty() {
                return;
            }
            let of_words = matches!(c.field, NoteField::Name | NoteField::Qth);
            let ends = FOREIGN_SMALL.contains(&text)
                || self.foreign && SMALL_AFTER_FOREIGN.contains(&text);
            if of_words && (is_small || ends) {
                self.finish();
                return;
            }
            // the error prosign takes back the word before it and the value goes on (`BERT <ERR> BERTIE`, R5 PR-3)
            if w.prosign && text == "<ERR>" {
                c.words.pop();
                return;
            }
            // a question (`HW?`) or a callsign after the first word of the value ends it
            let power_after_other = c.field != NoteField::Pwr && is_power_word(text);
            let ends = w.prosign
                || power_after_other
                || PROC_WORDS.contains(&text)
                || CLOSING_WORDS.contains(&text)
                || is_keyword(text)
                || text.ends_with('?')
                || (!c.words.is_empty()
                    && text.len() >= 4
                    && text.starts_with(|ch: char| ch.is_ascii_alphabetic())
                    && crate::words::rig_before_es(text).is_none()
                    && classify(text) == WordKind::Call);
            if !ends {
                let is_first = c.words.is_empty();
                let is_thing = matches!(c.field, NoteField::Rig | NoteField::Ant);
                let several = is_thing || c.field == NoteField::Qth;
                // `NEAR MY HOUSE`, `NEAR THE RIVER` is no town
                let no_town = c.field == NoteField::Qth
                    && is_first
                    && matches!(text, "A" | "AN" | "THE" | "MY" | "OUR");
                // `NAME WILL`, `ISLE OF MAN`
                let of_name = match c.field {
                    NoteField::Name => text == "WILL",
                    NoteField::Qth => !is_first && TOWN_JOINS.contains(&text),
                    _ => false,
                };
                let after_join = c
                    .words
                    .last()
                    .is_some_and(|w| TOWN_JOINS.contains(&w.as_str()))
                    && ARTICLES.contains(&text);
                let of_sentence = !of_name && SENTENCE_WORDS.contains(&text)
                    || !is_first && SKIP.contains(&text)
                    || c.field == NoteField::Qth && after_join;
                if no_town || (several || c.field == NoteField::Name) && of_sentence {
                    self.finish();
                    return;
                }
                // `K3 ES` without its gap
                let rig = crate::words::rig_before_es(text).filter(|_| c.field == NoteField::Rig);
                if let Some(rig) = rig {
                    c.words.push(rig.to_string());
                    c.t = w.t_end;
                    self.finish();
                    return;
                }
                // `NEW YORK`
                let of_town = c.field == NoteField::Qth && text == "NEW";
                let skip = is_first
                    && !of_town
                    && (SKIP.contains(&text) || is_thing && ARTICLES.contains(&text));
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
                        // (the rest of a number without `W` may follow)
                        let whole = field != NoteField::Pwr || text.ends_with('W');
                        if single && whole && !c.words.is_empty()
                            || !single && c.words.len() >= c.max
                        {
                            self.finish();
                        }
                    }
                }
                return;
            }
            self.finish();
            // a power figure inside another value (`RIG K3 100W`) is the power, not part of that value
            if is_power_word(text) {
                self.out.push(Read::Said(Said {
                    field: NoteField::Pwr,
                    value: text.to_string(),
                    t: w.t_end,
                    weak: true,
                }));
                return;
            }
        }
        let t = w.t_end;
        match text {
            // `UR NAME IS`, `UR QTH`: what the sender knows of the station it works
            _ if after_ur && !matches!(text, "DE" | "RST" | "UR") => {}
            "NAME" | "OP" | "QTH" | "NEAR" if YOURS.contains(&before.as_str()) => {}
            "DE" => {
                self.de_next = true;
                self.to = Some(before).filter(|w| classify(w) == WordKind::Call);
            }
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

impl QsoNotes {
    /// Notes for the operator `my_call` (its own callsign is never "their call").
    pub fn new(my_call: Option<String>) -> Self {
        let mut n = QsoNotes::default();
        n.set_my_call(my_call);
        n
    }

    /// Another own callsign.
    pub fn set_my_call(&mut self, my_call: Option<String>) {
        let my_call = my_call
            .map(|c| c.trim().to_uppercase())
            .filter(|c| !c.is_empty());
        if my_call != self.my_call {
            self.my_call = my_call;
            self.refresh();
        }
    }

    /// One decoded character.
    pub fn push(&mut self, channel: u32, ch: &DecodedChar) {
        for w in self.words.push(channel, ch) {
            self.word(channel, &w);
        }
        // an RTTY line break ends the over like a pause does (the same rule as the text, the alarms and the card)
        if ch.line_break {
            let reader = self.readers.entry(channel).or_default();
            reader.over.line_break(ch.time_s);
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
        for (channel, w) in self.words.tick(now_s) {
            self.word(channel, &w);
        }
        let mut quiet = false;
        for at in self.open.values() {
            let o = &mut self.overs[*at];
            if o.pending.is_some() && !o.quiet && now_s - o.t.1 > PARAGRAPH_GAP_S {
                (o.quiet, quiet) = (true, true);
            }
        }
        if quiet {
            self.refresh();
        }
    }

    /// A channel closed.
    pub fn end_channel(&mut self, channel: u32) {
        if let Some(w) = self.words.end_channel(channel) {
            self.word(channel, &w);
        }
        // a value that the text ends with
        if let Some(mut reader) = self.readers.remove(&channel) {
            reader.finish();
            let closed = OVER_WORDS.contains(&reader.last_word.as_str());
            reader.out.push(Read::End { closed });
            self.take(channel, reader.out);
        }
    }

    /// The operator corrected a field; an empty text removes the correction. A correction is
    /// never overwritten by what is decoded.
    pub fn edit(&mut self, f: NoteField, text: &str) {
        // not trimmed: the operator types the spaces of a two-word QTH one by one
        let t = text.to_uppercase();
        // the callsign of another station that is known here: the card is that one's
        if let Some(i) = (f == NoteField::TheirCall)
            .then(|| self.known(t.trim()))
            .flatten()
            .filter(|i| self.card.is_some_and(|c| c != *i) && !self.is_mine(*i))
        {
            if let Some(c) = self.card {
                self.parties[c].edits.remove(&f);
            }
            self.show(i);
        }
        let edits = match self.card {
            Some(c) => &mut self.parties[c].edits,
            None => &mut self.loose_edits,
        };
        if t.trim().is_empty() {
            edits.remove(&f);
        } else {
            edits.insert(f, t);
        }
        self.refresh();
    }

    /// The notes now (corrections included).
    pub fn view(&self) -> NotesView {
        self.shown.clone()
    }

    /// The finished notes, oldest first (at most [`HISTORY_KEPT`]).
    pub fn history(&self) -> &[NotesView] {
        &self.history
    }

    /// Starts a new conversation: the notes go to the history, every field is cleared.
    pub fn new_qso(&mut self) {
        self.archive = std::mem::take(&mut self.history);
        if !self.shown.is_empty() {
            self.archive.push(std::mem::take(&mut self.shown));
        }
        // an over that is being sent stays that of its sender
        let sent = |at: &usize| Some(self.parties[self.overs[*at].signer?].call()?.0.clone());
        let sent: Vec<(u32, Option<String>)> =
            self.open.iter().map(|(c, at)| (*c, sent(at))).collect();
        self.overs.clear();
        self.open.clear();
        self.parties.clear();
        self.before.clear();
        self.loose_edits.clear();
        (self.card, self.last_signer) = (None, None);
        for r in self.readers.values_mut() {
            (r.collect, r.echo, r.last_field) = (None, None, None);
        }
        for (channel, call) in sent {
            let who = call.map(|c| self.party(&c, None));
            self.current(channel).signer = who;
            self.last_signer = who.or(self.last_signer);
        }
        self.refresh();
    }

    /// The station with this callsign, read or typed.
    fn known(&self, call: &str) -> Option<usize> {
        self.parties.iter().position(|p| p.is_exactly(call))
    }

    /// The station with this callsign, or with one that is a letter off, two when it calls the station `to` that it has worked; a new one when there is none.
    fn party(&mut self, call: &str, to: Option<usize>) -> usize {
        let near = |i: &usize| {
            let pair = [Some(*i), to];
            let works = |o: &Over| to.is_some() && pair.contains(&o.signer) && pair.contains(&o.to);
            let off = self.parties[*i].off(call);
            call.len() > 3 && (off < 2 || off == 2 && self.overs.iter().any(works))
        };
        let near = || (0..self.parties.len()).rev().find(near);
        if let Some(i) = self.known(call).or_else(near).filter(|i| Some(*i) != to) {
            return i;
        }
        // the own callsign read wrongly, unless it is the one that is called
        let own = self.my_call.clone().filter(|m| m != call);
        if let Some(own) = own.filter(|m| letters_off(m, call) < 2) {
            if !to.is_some_and(|to| self.is_mine(to)) {
                return self.party(&own, to);
            }
        }
        self.parties.push(Party {
            calls: vec![(call.to_string(), 0, 0.0)],
            ..Party::default()
        });
        self.parties.len() - 1
    }

    fn is_mine(&self, party: usize) -> bool {
        (self.my_call.as_deref()).is_some_and(|m| self.parties[party].is_exactly(m))
    }

    fn word(&mut self, channel: u32, w: &Word) {
        let reader = self.readers.entry(channel).or_default();
        reader.word(w);
        let out = std::mem::take(&mut reader.out);
        self.take(channel, out);
    }

    /// The over that is being sent on `channel`; a new one when the last has ended.
    fn current(&mut self, channel: u32) -> &mut Over {
        let next = self.overs.len();
        let at = *self.open.entry(channel).or_insert(next);
        if at == next {
            self.overs.push(Over {
                channel,
                ..Over::default()
            });
        }
        &mut self.overs[at]
    }

    /// The over on `channel` ends; the next word begins another one.
    fn close(&mut self, channel: u32, closed: bool) {
        let Some(at) = self.open.remove(&channel) else {
            return;
        };
        let o = &mut self.overs[at];
        if o.content == 0 && o.signer.is_none() && o.pending.is_none() && o.said.is_empty() {
            // nothing but a `BK` or a click
            return self.forget(at);
        }
        o.closed = closed;
        if let Some((signer, to)) = o.pending.take() {
            (o.signer, o.to) = (Some(signer), to);
        }
        if self.overs.len() > OVERS_KEPT {
            self.forget(0);
        }
    }

    fn forget(&mut self, at: usize) {
        self.overs.remove(at);
        self.open.retain(|_, open| *open != at);
        for open in self.open.values_mut().filter(|o| **o > at) {
            *open -= 1;
        }
    }

    /// What the last words of `channel` say.
    fn take(&mut self, channel: u32, out: Vec<Read>) {
        let mut changed = false;
        for r in out {
            changed |= !matches!(r, Read::Word { .. });
            match r {
                Read::Word { t, ends, sign } => {
                    let o = self.current(channel);
                    let pending = o.pending.take_if(|_| !ends && !sign);
                    if let Some((signer, to)) = pending {
                        // the over goes on after the signature: it began there
                        self.close(channel, false);
                        let o = self.current(channel);
                        (o.signer, o.to, o.t) = (Some(signer), to, t);
                        changed = true;
                    }
                    let o = self.current(channel);
                    if o.t.1 == 0.0 {
                        o.t.0 = t.0;
                    }
                    o.t.1 = t.1;
                    o.content += usize::from(!ends && !sign);
                }
                Read::Sign {
                    call,
                    to,
                    t,
                    joined,
                } => self.signs(channel, &call, to, t, joined),
                Read::Again(call, t) => {
                    let o = self.current(channel);
                    if let Some(who) = o.pending.map(|p| p.0).or(o.signer) {
                        self.parties[who].read(&call, 0, t);
                    }
                }
                Read::Said(x) => self.current(channel).said.push(x),
                Read::End { closed } => self.close(channel, closed),
            }
        }
        if changed {
            self.refresh();
        }
    }

    /// `to DE call` was read.
    fn signs(&mut self, channel: u32, call: &str, to: Option<String>, t: f64, joined: bool) {
        let to = to.map(|c| self.party(&c, None));
        let who = self.party(call, to);
        let p = &mut self.parties[who];
        if p.signed == 0 {
            p.t = t;
        }
        p.signed += 1;
        p.read(call, 1, t);
        let o = self.current(channel);
        // its words are no content
        o.content = o.content.saturating_sub(2 + usize::from(to.is_some()));
        match o.signer {
            None if !o.said.is_empty() && !joined => {
                (o.pending, o.quiet) = (Some((who, to)), false)
            }
            Some(x) if x != who => {
                self.close(channel, false);
                let o = self.current(channel);
                (o.signer, o.to, o.t) = (Some(who), to, (t, t));
            }
            _ => (o.signer, o.to) = (Some(who), to.or(o.to)),
        }
        if !self.is_mine(who) {
            self.last_signer = Some(who);
        } else if self.last_signer.is_none() {
            self.last_signer = to;
        }
    }

    /// The station of every over: the one that signed it; without a signature the one that the overs before and after it leave, when they do not contradict each
    /// other. Two stations take turns: the over after `K` or `BK` is of the station that the one before works, and the one before `G3XYZ DE SP9XYZ` is of G3XYZ.
    fn owners(&self) -> Vec<Option<usize>> {
        let quiet = |o: &Over| o.pending.filter(|_| o.quiet).map(|p| p.0);
        let mut owners: Vec<Option<usize>> =
            (self.overs.iter()).map(|o| o.signer.or(quiet(o))).collect();
        // which two stations work each other, and since which over
        let mut pairs: Vec<(usize, usize, usize)> = Vec::new();
        let mut last: BTreeMap<u32, usize> = BTreeMap::new();
        for (i, o) in self.overs.iter().enumerate() {
            let Some(who) = owners[i] else { continue };
            let before = last.insert(o.channel, who);
            let to = o.to.or(before).filter(|x| *x != who);
            pairs.extend(to.map(|to| (i, who, to)));
        }
        let partner = |who: usize, at: usize| {
            let of = |p: &&(usize, usize, usize)| p.1 == who || p.2 == who;
            let (old, new) = pairs.split_at(pairs.partition_point(|p| p.0 <= at));
            let pair = old.iter().rfind(of).or(new.iter().find(of))?;
            Some(if pair.1 == who { pair.2 } else { pair.1 })
        };
        let (n, signed) = (self.overs.len(), owners.clone());
        let next_to = |i: usize, back: bool| {
            let same = |k: &usize| self.overs[*k].channel == self.overs[i].channel;
            if back {
                (0..i).rev().find(same)
            } else {
                (i + 1..n).find(same)
            }
        };
        let mut from_before: Vec<Option<usize>> = signed.clone();
        for i in 0..n {
            let Some(k) = next_to(i, true).filter(|_| signed[i].is_none()) else {
                continue;
            };
            let (prev, o) = (&self.overs[k], &self.overs[i]);
            let long = o.t.0 - prev.t.1 > ANSWER_S;
            from_before[i] = from_before[k].and_then(|who| match partner(who, i) {
                Some(other) if !long => prev.closed.then_some(other),
                _ => Some(who),
            });
        }
        let mut from_after: Vec<Option<usize>> = signed.clone();
        for i in (0..n).rev() {
            let Some(k) = next_to(i, false).filter(|_| signed[i].is_none()) else {
                continue;
            };
            let (o, next) = (&self.overs[i], &self.overs[k]);
            let long = next.t.0 - o.t.1 > ANSWER_S;
            from_after[i] = from_after[k].and_then(|who| {
                // a signature alone (or with a letter that was read wrongly) signs what was sent before a pause
                let alone = next.content < 1 + usize::from(next.to.is_some());
                if long || signed[k].is_some() && alone && !o.closed {
                    Some(who)
                } else if o.closed || next.to.is_some() {
                    next.to.or(partner(who, i))
                } else {
                    None
                }
            });
        }
        for i in 0..n {
            owners[i] = match (from_before[i], from_after[i]) {
                (Some(a), Some(b)) if a != b => None,
                (a, b) => a.or(b),
            };
        }
        owners
    }

    /// The card is that of `party` now.
    fn show(&mut self, party: usize) {
        self.before.retain(|p| *p != party);
        if let Some(c) = self.card.replace(party).filter(|c| *c != party) {
            self.before.push(c);
            let n = self.before.len();
            self.before.drain(..n.saturating_sub(2 * HISTORY_KEPT));
        }
    }

    /// Whether the card goes over to the station that signed last. It has signed twice, or the station of the card has not and there is more to show of the new one. A
    /// station whose callsign the operator typed stays while it is worked.
    fn choose(&mut self, owners: &[Option<usize>]) {
        // (the operator may have typed the own callsign just now)
        let mine: Vec<usize> = (0..self.parties.len())
            .filter(|p| self.is_mine(*p))
            .collect();
        self.before.retain(|p| !mine.contains(p));
        if self.card.is_some_and(|c| mine.contains(&c)) {
            self.card = self.before.pop();
        }
        let new = self.last_signer.filter(|p| !mine.contains(p));
        let Some(new) = new else { return };
        let Some(card) = self.card else {
            let typed = self.loose_edits.get(&NoteField::TheirCall);
            let typed = typed.map(|c| c.trim().to_string());
            let edits = std::mem::take(&mut self.loose_edits);
            let who = match typed {
                Some(c) if !c.is_empty() => {
                    let who = self.party(&c, None);
                    // what was in the card under this callsign
                    for (o, whose) in self.overs.iter_mut().zip(owners) {
                        o.signer = o.signer.or(whose.is_none().then_some(who));
                    }
                    who
                }
                _ => new,
            };
            self.parties[who].edits = edits;
            return self.show(who);
        };
        let says = |who: usize| {
            let mut of = self.overs.iter().zip(owners);
            of.any(|(o, w)| *w == Some(who) && !o.said.is_empty())
        };
        let (c, n) = (&self.parties[card], &self.parties[new]);
        let goes = if c.typed_call().is_some() {
            let pair = [Some(card), Some(new)];
            let works =
                |o: &Over| o.signer != o.to && pair.contains(&o.signer) && pair.contains(&o.to);
            n.signed > 1 && !self.overs.iter().any(works)
        } else {
            n.signed > 1 || c.signed < 2 && (says(new) || !says(card))
        };
        if goes && new != card {
            self.show(new);
        }
    }

    /// The card and the finished notes from the overs.
    fn refresh(&mut self) {
        let owners = self.owners();
        self.choose(&owners);
        // (a typed callsign may have signed some)
        let owners = self.owners();
        self.shown = match self.card {
            Some(c) => self.notes_of(c, &owners),
            None => self.unsigned_notes(&owners),
        };
        self.history = self.archive.clone();
        for p in &self.before {
            let v = self.notes_of(*p, &owners);
            let says = v.fields.keys().any(|f| *f != NoteField::TheirCall);
            if says || self.parties[*p].signed > 1 {
                self.history.push(v);
            }
        }
        let n = self.history.len();
        self.history.drain(..n.saturating_sub(HISTORY_KEPT));
    }

    fn notes_of(&self, party: usize, owners: &[Option<usize>]) -> NotesView {
        let overs = self.overs.iter().zip(owners);
        let own = overs.filter(|(_, w)| **w == Some(party)).map(|(o, _)| o);
        let mut v = noted(own);
        let p = &self.parties[party];
        if let Some((call, seen, t)) = p.call().filter(|c| c.1 > 0) {
            let call = Field {
                value: call.clone(),
                seen: *seen,
                t: *t,
                edited: false,
            };
            v.fields.insert(NoteField::TheirCall, call);
            if v.t_start == 0.0 || p.t < v.t_start {
                v.t_start = p.t;
            }
        }
        correct(&mut v, &p.edits);
        v
    }

    /// The notes while no station has signed: of the station that sends now, as far as it can be told.
    fn unsigned_notes(&self, owners: &[Option<usize>]) -> NotesView {
        let channel = self.overs.last().map(|o| o.channel);
        let mut own: Vec<&Over> = Vec::new();
        for (o, w) in self.overs.iter().zip(owners) {
            if Some(o.channel) != channel || w.is_some() {
                continue;
            }
            let answers =
                |p: &&Over| p.closed && (OVER_GAP_S..=ANSWER_S).contains(&(o.t.0 - p.t.1));
            if own.last().is_some_and(answers) {
                own.clear();
            }
            own.push(o);
        }
        let mut v = noted(own.into_iter());
        correct(&mut v, &self.loose_edits);
        v
    }
}

/// The values of the overs of one station. A value read once gives way to the next one, one that was read twice only to another that is read twice.
fn noted<'a>(overs: impl Iterator<Item = &'a Over>) -> NotesView {
    let mut v = NotesView::default();
    let mut challengers: BTreeMap<NoteField, (&str, u32)> = BTreeMap::new();
    for x in overs.flat_map(|o| &o.said) {
        let field = |seen: u32| Field {
            value: x.value.clone(),
            seen,
            t: x.t,
            edited: false,
        };
        if v.fields.is_empty() {
            v.t_start = x.t;
        }
        match v.fields.get_mut(&x.field) {
            None => {
                v.fields.insert(x.field, field(1));
            }
            Some(_) if x.weak => {}
            Some(cur) if cur.value == x.value => (cur.seen, cur.t) = (cur.seen + 1, x.t),
            Some(cur) if cur.seen == 1 => *cur = field(1),
            Some(cur) => {
                let c = challengers.entry(x.field).or_default();
                if c.0 == x.value {
                    c.1 += 1;
                } else {
                    *c = (&x.value, 1);
                }
                if c.1 > 1 {
                    *cur = field(2);
                    challengers.remove(&x.field);
                }
            }
        }
    }
    v
}

/// What the operator typed stands over what was read.
fn correct(v: &mut NotesView, edits: &BTreeMap<NoteField, String>) {
    for (f, value) in edits {
        let field = Field {
            value: value.clone(),
            seen: 2,
            t: v.fields.get(f).map_or(0.0, |x| x.t),
            edited: true,
        };
        v.fields.insert(*f, field);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wordfeed::tests::feed_chars;

    fn run(notes: &mut QsoNotes, t0: f64, text: &str) {
        let mut feed = ChannelWords::new();
        for w in feed_chars(&mut feed, 0, t0, text) {
            notes.word(0, &w);
        }
        if let Some(w) = feed.end_channel(0) {
            notes.word(0, &w);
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
                    notes.word(0, &w);
                }
            }
            for w in feed.push(0, &DecodedChar::new(tok, c, 0.9)) {
                notes.word(0, &w);
            }
            if tok != cw_core::token::SPACE {
                c += 3.0 * dit;
            }
        }
        if let Some(w) = feed.end_channel(0) {
            notes.word(0, &w);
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

    /// A value ends with its own channel, not with another one that closes in the middle of it.
    #[test]
    fn a_value_ends_with_its_own_channel_only() {
        let mut n = QsoNotes::new(None);
        let say = |n: &mut QsoNotes, t0: f64, text: &str| {
            for (i, c) in text.chars().enumerate() {
                let token = if c == ' ' {
                    cw_core::token::SPACE
                } else {
                    cw_core::token::encode(&c.to_string()).unwrap()[0]
                };
                n.push(0, &DecodedChar::new(token, t0 + 0.1 * i as f64, 0.9));
            }
        };
        say(&mut n, 0.0, "DE G3XYZ QTH NEW ");
        n.end_channel(7);
        assert_eq!(n.view().text(NoteField::Qth), "");
        say(&mut n, 1.8, "YORK ");
        n.end_channel(0);
        assert_eq!(n.view().text(NoteField::Qth), "NEW YORK");
    }

    /// T67.38c: `UR NAME IS JAN` is no name of the sender.
    #[test]
    fn what_the_sender_says_of_the_other_station_is_not_its_own() {
        let v = notes(&[
            "SP9XYZ DE G3XYZ SO UR NAME IS JAN ES UR QTH IS KRAKOW = NAME TOM UR RST IS 579 K ",
        ]);
        assert_eq!(v.line("12:34"), "12:34 G3XYZ TOM 579");
    }

    /// T67.38c: a radio and an antenna look like one, whatever sentence the word stands in.
    #[test]
    fn a_radio_and_an_antenna_look_like_one() {
        for (text, ant) in [
            ("ANT NEEDS WORK THE WIND TOOK IT ", ""),
            ("ANT IS UP 10M ", ""),
            ("WHAT ANT DO U USE ", ""),
            ("ANT REPAIRED LAST WEEK ", ""),
            ("ANT IS A HALF WAVE DIPOLE FER 40M ", "HALF WAVE DIPOLE"),
            ("ANT HR IS A SMALL LOOP = ", "LOOP"),
            ("ANT 3EL YAGI AT 15M ", "3EL YAGI"),
            ("ANT G5RV UP 10M ", "G5RV"),
            ("ANT DIPOLA K ", "DIPOLA"),
            ("ANT INVERTED V ", "INVERTED V"),
        ] {
            let v = notes(&[&format!("{text}K ")]);
            assert_eq!(v.text(NoteField::Ant), ant, "{text}");
        }
        for (text, rig) in [
            ("RIG IS ON THE DESK ", ""),
            ("WHAT RIG DO U USE ", ""),
            ("RIG WORKS FB ", ""),
            ("RIG HR IS A SMALL QRP TRANSCEIVER ", "QRP TRANSCEIVER"),
            ("RIG IS ICOM 7300 ", "ICOM 7300"),
            ("RIG K3 AND PWR 5W ", "K3"),
            ("RIG K3ES 100 W ", "K3"),
            ("RIG IS ELECRAFT K3ES ANT GP ", "ELECRAFT K3"),
            ("RIG HOMEBREW ", "HOMEBREW"),
        ] {
            let v = notes(&[&format!("{text}K ")]);
            assert_eq!(v.text(NoteField::Rig), rig, "{text}");
        }
        for (text, qth) in [
            ("NEAR MY HOUSE IS A RIVER ", ""),
            ("QTH NEAR LONDON IN A VALLEY ", "LONDON"),
            ("QTH NEW YORK ", "NEW YORK"),
        ] {
            let v = notes(&[&format!("{text}K ")]);
            assert_eq!(v.text(NoteField::Qth), qth, "{text}");
        }
        assert_eq!(notes(&["THE NAME OF THE TOWN "]).text(NoteField::Name), "");
        // the channel closes right after the value
        let mut n = QsoNotes::new(None);
        for (i, t) in cw_core::token::encode("QTH NEW YORK")
            .unwrap()
            .into_iter()
            .enumerate()
        {
            n.push(0, &DecodedChar::new(t, 1.0 + 0.1 * i as f64, 0.9));
        }
        n.end_channel(0);
        assert_eq!(n.view().text(NoteField::Qth), "NEW YORK");
    }

    #[test]
    fn names_towns_and_things_of_two_words() {
        for (text, field, want) in [
            ("NAME WILL WILL QTH YORK", NoteField::Name, "WILL"),
            ("QTH ISLE OF MAN = RIG K3", NoteField::Qth, "ISLE OF MAN"),
            ("QTH NEWCASTLE ON TYNE", NoteField::Qth, "NEWCASTLE ON TYNE"),
            ("QTH LONDON ON THE THAMES", NoteField::Qth, "LONDON"),
            ("QTH LONDON BTU", NoteField::Qth, "LONDON"),
            ("RIG QMX PWR 5W", NoteField::Rig, "QMX"),
            ("RIG TEN TEC OMNI", NoteField::Rig, "TEN TEC OMNI"),
            ("ANT END FED UP 10M", NoteField::Ant, "END FED"),
            ("ANT GROUND PLANE", NoteField::Ant, "GROUND PLANE"),
        ] {
            let v = notes(&[&format!("SP9XYZ DE G3XYZ {text} = ")]);
            assert_eq!(v.text(field), want, "{text}");
        }
    }

    /// A word that begins at `t`, 0.3 s a letter.
    fn word_at(t: f64, text: &str) -> Word {
        Word {
            text: text.into(),
            prosign: false,
            t_start: t,
            t_end: t + 0.3 * text.len() as f64,
            ..feed_chars(&mut ChannelWords::new(), 0, t, "E ")[0].clone()
        }
    }

    /// The parts of one break-in contact, each `(pause before it, text)`, keyed at 25 WPM.
    fn turns(my_call: Option<&str>, parts: &[(f64, &str)]) -> QsoNotes {
        let mut n = QsoNotes::new(my_call.map(String::from));
        let mut t = 10.0;
        for (pause, text) in parts {
            t += pause;
            for word in text.split_whitespace() {
                n.word(0, &word_at(t, word));
                t += 0.3 * word.len() as f64 + 0.3;
            }
        }
        n
    }

    /// `BK` that begins an over is not the end of one, and only one station has signed.
    #[test]
    fn an_over_that_begins_with_bk_is_noted_after_a_call() {
        let n = turns(
            None,
            &[
                (0.0, "CQ DE G3XYZ K"),
                (8.0, "BK UR RST 579 NAME TOM QTH LONDON BK"),
            ],
        );
        assert_eq!(n.view().line("12:34"), "12:34 G3XYZ TOM LONDON 579");
    }

    /// the `K` after the signature faded, and the partner signs next.
    #[test]
    fn an_over_signed_at_its_end_stays_when_its_k_faded() {
        let n = turns(
            None,
            &[
                (0.0, "UR RST 579 NAME TOM QTH LONDON SP9XYZ DE G3XYZ"),
                (5.0, "G3XYZ DE SP9XYZ K"),
            ],
        );
        assert_eq!(n.view().line("12:34"), "12:34 G3XYZ TOM LONDON 579");
    }

    /// an over that the partner signs at its end does not go to the history as one of the station that called CQ.
    #[test]
    fn an_over_the_partner_signs_at_its_end_is_not_of_the_station_before() {
        let n = turns(
            None,
            &[
                (0.0, "CQ DE G3XYZ K"),
                (8.0, "NAME JAN QTH KRAKOW"),
                (4.0, "DE SP9XYZ K"),
            ],
        );
        for v in n.history() {
            assert_eq!(v.text(NoteField::Name), "", "{v:?}");
            assert_eq!(v.text(NoteField::Qth), "", "{v:?}");
        }
    }

    /// the partner was read first, and the operator types the callsign of the station he hears in its place.
    #[test]
    fn a_callsign_typed_over_the_one_of_the_partner_is_another_station() {
        let mut n = turns(None, &[(0.0, "SP9XYZ DE G3XYZ NAME JAN")]);
        n.edit(NoteField::TheirCall, "SP9XYZ");
        run(&mut n, 40.0, "SP9XYZ DE G3XYZ UR RST 579 QTH LONDON K ");
        assert_eq!(n.view().text(NoteField::Qth), "");
        assert_eq!(n.view().text(NoteField::RstForMe), "");
    }

    /// Third review, one signal: another signal picked in the middle of a signed over is not that station.
    #[test]
    fn another_signal_in_the_middle_of_an_over_is_another_station() {
        let mut n = QsoNotes::new(None);
        let say = |n: &mut QsoNotes, channel: u32, t0: f64, text: &str| {
            for (i, c) in text.chars().enumerate() {
                let token = if c == ' ' {
                    cw_core::token::SPACE
                } else {
                    cw_core::token::encode(&c.to_string()).unwrap()[0]
                };
                n.push(channel, &DecodedChar::new(token, t0 + 0.1 * i as f64, 0.9));
            }
        };
        say(&mut n, 0, 0.0, "SP9XYZ DE G3XYZ NAME TOM ");
        n.end_channel(0);
        say(&mut n, 1, 4.0, "QTH KRAKOW RIG K3 K ");
        n.end_channel(1);
        assert_eq!(n.view().line("12:34"), "12:34 G3XYZ TOM");
        assert_eq!(n.view().text(NoteField::Rig), "");
    }

    /// Two stations that sign the first over and go on with `BK`: every over is of the one whose turn it is.
    #[test]
    fn overs_without_callsigns_go_by_turns() {
        let parts = [
            (0.0, "CQ DE G3XYZ K"),
            (2.0, "G3XYZ DE SP9XYZ K"),
            (2.0, "BK UR RST 579 NAME TOM QTH LONDON BK"),
            (1.0, "BK UR RST 599 NAME JAN QTH KRAKOW BK"),
            (4.0, "BK RIG K3 BK"),
            (4.0, "BK RIG FT817 BK"),
            (2.0, "SP9XYZ DE G3XYZ 73 SP9XYZ DE G3XYZ K"),
        ];
        let n = turns(None, &parts);
        assert_eq!(n.view().line("12:34"), "12:34 G3XYZ TOM LONDON 579");
        assert_eq!(n.view().text(NoteField::Rig), "K3");
        // the other station has a card of its own
        let jan = &n.history()[0];
        assert_eq!(jan.line("12:34"), "12:34 SP9XYZ JAN KRAKOW 599");
        assert_eq!(jan.text(NoteField::Rig), "FT817");
        // the operator is SP9XYZ: nothing of him is noted
        let n = turns(Some("SP9XYZ"), &parts);
        assert_eq!(n.view().line("12:34"), "12:34 G3XYZ TOM LONDON 579");
        assert_eq!(n.view().text(NoteField::Rig), "K3");
        assert!(n.history().is_empty());
    }

    /// After a pause in which nobody ended an over both stations may be on: the value is of nobody. When the other one is not heard, it is of the one that is.
    #[test]
    fn an_over_that_nobody_signed_is_shown_only_when_one_station_is_left() {
        let two = [
            (0.0, "CQ DE G3XYZ K"),
            (2.0, "G3XYZ DE SP9XYZ K"),
            (2.0, "SP9XYZ DE G3XYZ UR RST 579 NAME TOM"),
            (5.0, "QTH KRAKOW"),
        ];
        let n = turns(None, &two);
        assert_eq!(n.view().line("12:34"), "12:34 G3XYZ TOM 579");
        let one = [two[0], (20.0, two[2].1), (20.0, "BK QTH LONDON BK")];
        let n = turns(None, &one);
        assert_eq!(n.view().line("12:34"), "12:34 G3XYZ TOM LONDON 579");
    }

    /// The card of a station comes back with all that was noted.
    #[test]
    fn a_station_that_signs_again_has_its_notes_and_its_corrections() {
        let mut n = turns(None, &[(0.0, "SP9XYZ DE G3XYZ NAME TOM SP9XYZ DE G3XYZ K")]);
        n.edit(NoteField::Qth, "LEEDS");
        let say = "G3XYZ DE SP9XYZ NAME JAN G3XYZ DE SP9XYZ K ";
        run(&mut n, 60.0, say);
        assert_eq!(n.view().line("12:34"), "12:34 SP9XYZ JAN");
        assert_eq!(n.history()[0].line("12:34"), "12:34 G3XYZ TOM LEEDS");
        run(&mut n, 90.0, "SP9XYZ DE G3XYZ RIG K3 K ");
        assert_eq!(n.view().line("12:34"), "12:34 G3XYZ TOM LEEDS");
        assert_eq!(n.view().text(NoteField::Rig), "K3");
        assert_eq!(n.history().len(), 1);
    }

    /// A callsign typed over a wrong reading keeps what is in the card; typed before anybody signed too.
    #[test]
    fn a_corrected_callsign_keeps_the_notes() {
        let mut n = turns(None, &[(0.0, "CQ DE G9XAA NAME TOM K")]);
        for typed in ["G", "G3X", "G3XYZ"] {
            n.edit(NoteField::TheirCall, typed);
        }
        run(&mut n, 60.0, "SP9XYZ DE G3XYZ QTH LONDON K ");
        assert_eq!(n.view().line("12:34"), "12:34 G3XYZ TOM LONDON");
        assert!(n.history().is_empty());
        let mut n = turns(None, &[(0.0, "NAME TOM")]);
        n.edit(NoteField::TheirCall, "G3XYZ");
        run(&mut n, 60.0, "SP9XYZ DE G3XYZ QTH LONDON K ");
        assert_eq!(n.view().line("12:34"), "12:34 G3XYZ TOM LONDON");
    }

    /// The own callsign typed after the own over was noted takes the card away.
    #[test]
    fn the_own_callsign_typed_later_takes_the_own_notes_away() {
        let mut n = turns(None, &[(0.0, "G3XYZ DE SP9XYZ NAME JAN K")]);
        assert_eq!(n.view().text(NoteField::Name), "JAN");
        n.set_my_call(Some("sp9xyz".into()));
        assert!(n.view().is_empty() && n.history().is_empty());
    }

    /// A new conversation in the middle of an over of the operator: the rest of it is his too.
    #[test]
    fn a_new_conversation_in_the_middle_of_the_own_over_notes_nothing_of_it() {
        let mut n = turns(Some("SP9XYZ"), &[(0.0, "G3XYZ DE SP9XYZ GM")]);
        n.new_qso();
        n.word(0, &word_at(16.0, "NAME"));
        n.word(0, &word_at(17.0, "JAN"));
        assert!(n.view().is_empty(), "{:?}", n.view());
    }

    #[test]
    fn a_number_cut_in_two_is_one_value() {
        let v = notes(&["PWR 1 00W RIG TS59 0 ANT 3EL YAGI 3EL YAGI K"]);
        assert_eq!(v.text(NoteField::Pwr), "100W");
        assert_eq!(v.text(NoteField::Rig), "TS590");
        assert_eq!(v.text(NoteField::Ant), "3EL YAGI");
        assert_eq!(notes(&["PWR 5 5W K"]).text(NoteField::Pwr), "5");
        assert_eq!(notes(&["RIG K3 50 W K"]).text(NoteField::Rig), "K3 50 W");
    }

    /// The oldest overs are forgotten, with an open one of a silent channel among them.
    #[test]
    fn a_long_evening_keeps_the_latest_overs() {
        let mut n = QsoNotes::new(None);
        n.word(7, &word_at(1.0, "HELLO"));
        for i in 0..OVERS_KEPT + 20 {
            let t = 10.0 + 10.0 * i as f64;
            n.word(0, &word_at(t, if i % 2 == 0 { "RIG" } else { "NAME" }));
            n.word(0, &word_at(t + 1.0, if i % 2 == 0 { "K3" } else { "TOM" }));
        }
        assert!(n.overs.len() <= OVERS_KEPT + 1);
        n.word(7, &word_at(9000.0, "HELLO"));
        assert_eq!(n.overs.last().map(|o| o.channel), Some(7));
    }

    /// An RTTY over of several lines, signed in the first or in the last one, and the answer of the other station.
    #[test]
    fn the_lines_of_an_rtty_over_are_of_one_station() {
        let mut n = QsoNotes::new(None);
        let mut t = 10.0;
        let mut line = |n: &mut QsoNotes, text: &str| {
            for token in cw_core::token::encode(text).unwrap() {
                t += 0.16;
                n.push(0, &DecodedChar::new(token, t, 0.9));
            }
            n.push(0, &DecodedChar::line_break(t, 0.9));
        };
        for text in [
            "CQ CQ DE G3XYZ G3XYZ K",
            "G3XYZ DE SP9XYZ SP9XYZ K",
            "SP9XYZ DE G3XYZ UR RST 599",
            "NAME TOM QTH LONDON",
            "RIG K3 ANT DIPOLE BTU SP9XYZ DE G3XYZ K",
            "NAME JAN QTH KRAKOW",
            "RIG FT817 ANT GP BTU G3XYZ DE SP9XYZ K",
        ] {
            line(&mut n, text);
        }
        n.end_channel(0);
        assert_eq!(n.view().line("12:34"), "12:34 SP9XYZ JAN KRAKOW");
        assert_eq!(n.view().text(NoteField::Rig), "FT817");
        let tom = &n.history()[0];
        assert_eq!(tom.line("12:34"), "12:34 G3XYZ TOM LONDON 599");
        assert_eq!(tom.text(NoteField::Rig), "K3");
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

    /// Nr 4 of the last look at v0.0.6: the languages that the second reading knows, each with its usual phrases.
    #[test]
    fn the_name_the_town_and_the_report_in_the_other_languages() {
        let of = |over: &str| {
            let text = format!("DL1ABC DE OE3XYZ = {over} = DL1ABC DE OE3XYZ KN");
            let n = notes(&[&text]);
            [NoteField::Name, NoteField::Qth, NoteField::RstForMe].map(|f| n.text(f).to_string())
        };
        for (over, want) in [
            // German
            (
                "DEIN RST IST 579 579 = NAME IST KARL KARL = QTH BEI KASSEL KASSEL",
                ["KARL", "KASSEL", "579"],
            ),
            (
                "RST HIER 599 = MEIN NAME IST FRANZ FRANZ = QTH IST LINZ LINZ",
                ["FRANZ", "LINZ", "599"],
            ),
            (
                "RST 599 = VORNAME IST OTTO = QTH IST NAHE ULM UND WETTER IST GUT",
                ["OTTO", "ULM", "599"],
            ),
            // Polish
            (
                "TWOJ RAPORT 579 579 = IMIE JANEK JANEK = QTH POZNAN POZNAN",
                ["JANEK", "POZNAN", "579"],
            ),
            (
                "RAPORT JEST 599 = NA IMIE MAM STASZEK STASZEK = QTH TO LODZ LODZ",
                ["STASZEK", "LODZ", "599"],
            ),
            (
                "TWOJ RST JEST 589 = MOJE IMIE TO ADAM = QTH JEST GDYNIA",
                ["ADAM", "GDYNIA", "589"],
            ),
            // Czech
            (
                "RST JE 599 599 = JMENO JE PAVEL PAVEL = QTH JE BRNO BRNO",
                ["PAVEL", "BRNO", "599"],
            ),
            (
                "TVUJ RST 579 = MOJE JMENO JE JIRI = QTH U PLZNE",
                ["JIRI", "PLZNE", "579"],
            ),
            // Finnish
            (
                "RAPORTTI ON 599 599 = NIMI ON MATTI MATTI = QTH ON TURKU TURKU",
                ["MATTI", "TURKU", "599"],
            ),
            (
                "RST 579 = MINUN NIMENI ON KARI = QTH OULU",
                ["KARI", "OULU", "579"],
            ),
            // Spanish
            (
                "RST 599 599 = MI NOMBRE ES JUAN JUAN = QTH ES MADRID MADRID",
                ["JUAN", "MADRID", "599"],
            ),
            (
                "SU REPORTE ES 579 = NOMBRE LUIS LUIS = QTH EN SEVILLA",
                ["LUIS", "SEVILLA", "579"],
            ),
            // Italian
            (
                "RST 599 599 = IL MIO NOME E MARIO MARIO = QTH E ROMA ROMA",
                ["MARIO", "ROMA", "599"],
            ),
            (
                "TUO RAPPORTO E 579 = NOME GINO GINO = QTH TORINO",
                ["GINO", "TORINO", "579"],
            ),
            // French
            // (`EST` is a word of English: before the first foreign keyword it is not skipped, and the report stays empty)
            (
                "RST EST 599 = MON NOM EST JEAN JEAN = QTH EST LYON LYON",
                ["JEAN", "LYON", ""],
            ),
            (
                "RST 579 = PRENOM PIERRE PIERRE = QTH NANTES NANTES",
                ["PIERRE", "NANTES", "579"],
            ),
        ] {
            assert_eq!(of(over), want, "{over}");
        }
        // a small word is no value, and the name and the report of the other station are not the sender's
        for over in [
            "NAME DER STADT IST GRAZ",
            "WIE IST DEIN NAME",
            "TWOJE IMIE STASZEK",
            "DZIEKUJE ZA RAPORT 599",
            "TU NOMBRE ES PEDRO",
            // thanks for a report, and requests to repeat (review)
            "GRACIAS POR EL REPORTE 599",
            "GRACIAS POR SU REPORTE 599",
            "DZIEKI ZA TWOJ RAPORT 599",
            "GRAZIE PER IL TUO RAPPORTO 579",
            "OTRZYMALEM RAPORT 579",
            "DANKE FUER DEN RAPORT 569",
            "VIELEN DANK FUER DEINEN RAPORT 579",
            "DANKE FUER RAPORT 599",
            "NO COPIE NOMBRE POR FAVOR",
            "PSE NOMBRE OTRA VEZ",
            "NON HO COPIATO IL NOME PUOI RIPETERE",
            "PSE IMIE JESZCZE RAZ",
            "NIE ODEBRALEM IMIE PROSZE POWTORZ",
            "JAK MASZ NA IMIE KOLEGO",
            "PSE NOM ET QTH",
            "LE NOM DU VILLAGE",
            "VORNAME BITTE NOCHMAL",
            "JMENO PROSIM",
            "NIMI JA QTH",
            "NIMI VIELA KERRAN",
            "MOJA ZONA MA NA IMIE EWA",
            "DEIN NAME IST KARL",
            "IHR NAME IST KARL",
            "TWOJ QTH JEST LODZ",
            "QTH POR FAVOR",
            // the town in Alaska in an English over
            "FER QSO ES NOME AK HR",
            "WRKD NOME LAST NITE",
            "WX NOME IS COLD",
            "WRKD NOME ES JUNEAU",
            "NOME TO SEATTLE",
            // one name without its verb is not enough
            "NOMBRE LUIS",
        ] {
            assert_eq!(of(over), ["", "", ""], "{over}");
        }
        assert_eq!(
            of("VORNAME OTTO OTTO = QTH DAS SCHOENE LAND"),
            ["OTTO", "", ""]
        );
        assert_eq!(
            of("GRACIAS POR LLAMADA = SU REPORTE ES 599"),
            ["", "", "599"]
        );
        // words that are a name or a town with the English keywords
        assert_eq!(of("NAME DAS DAS = QTH OLEN OLEN"), ["DAS", "OLEN", ""]);
        assert_eq!(of("NAME BEI BEI = QTH TAIPEI"), ["BEI", "TAIPEI", ""]);
        // English and CW keep their words: the town in Alaska, `ES` = and, `ON`, `E`
        assert_eq!(of("NAME ES QTH ES RIG"), ["", "", ""]);
        assert_eq!(
            of("RST ES NAME JOHN = QTH NOME ALASKA"),
            ["JOHN", "NOME ALASKA", ""]
        );
        assert_eq!(of("OP HR IS BOB = I AM FROM NOME ALASKA"), ["BOB", "", ""]);
        // the foreign keyword holds for its over only
        let n = notes(&[
            "DL1ABC DE I2XYZ = NOME E MARIO = DL1ABC DE I2XYZ KN",
            "DL1ABC DE I2XYZ = QTH ES RIG LATER = DL1ABC DE I2XYZ KN",
        ]);
        assert_eq!(
            (n.text(NoteField::Name), n.text(NoteField::Qth)),
            ("MARIO", "")
        );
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
