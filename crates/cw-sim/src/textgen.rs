//! Text generators: callsigns and contest/DX messages (T1.7).

use cw_core::morse;
use cw_core::rng::Rng;
use cw_core::token::{encode_lossy, SPACE};
use serde::{Deserialize, Serialize};

const PREFIX_COMMON: &[&str] = &[
    "K", "W", "N", "DL", "F", "G", "I", "EA", "SP", "UA", "JA", "OK", "PA", "ON",
];
const PREFIX_OTHER: &[&str] = &[
    "AA", "AB", "AC", "AD", "AE", "AF", "AG", "AI", "AJ", "AK", "KA", "KB", "KC", "KD", "KE", "KF",
    "KG", "KI", "KJ", "KK", "WA", "WB", "WD", "NA", "NB", "VE", "VA", "DK", "DJ", "DF", "DD", "DB",
    "DM", "IK", "IZ", "IW", "EB", "EC", "CT", "OH", "SM", "SA", "LA", "OZ", "OE", "HB", "HA", "YO",
    "LZ", "YU", "YT", "S5", "9A", "E7", "Z3", "SV", "TA", "UR", "UT", "US", "UX", "RA", "RK", "RU",
    "RZ", "RW", "LY", "YL", "ES", "ER", "EU", "EW", "4X", "4Z", "5B", "JH", "JR", "JE", "JF", "JG",
    "HL", "DS", "BA", "BD", "BG", "BV", "DU", "YB", "YC", "VU", "HS", "9V", "9M", "VK", "ZL", "PY",
    "PP", "PU", "LU", "CE", "CX", "HK", "YV", "XE", "ZS", "5Z", "CN", "EA8", "CT3", "EI", "GM",
    "GW", "GI", "MM", "M2", "SQ", "SN", "SO", "3Z", "OM", "OL",
];
const STATES: &[&str] = &[
    "AL", "AZ", "CA", "CO", "CT", "FL", "GA", "IL", "IN", "MA", "MD", "MI", "MN", "NC", "NJ", "NY",
    "OH", "ON", "OR", "PA", "QC", "TN", "TX", "VA", "WA", "WI", "BC",
];
const NAMES: &[&str] = &[
    "JOHN", "MIKE", "BOB", "TOM", "JIM", "BILL", "DAVE", "PETE", "JAN", "ANDY", "HANS", "OLE",
    "PAUL", "TONY", "JOE", "ED", "AL", "STAN", "MAREK", "PIOTR",
];
const QTHS: &[&str] = &[
    "BERLIN", "PARIS", "LONDON", "WARSAW", "ROME", "MADRID", "TOKYO", "BOSTON", "DENVER", "KRAKOW",
    "OSLO", "PRAGUE",
];
const POWERS: &[&str] = &["KW", "100", "1TT", "5W", "500", "K"];

fn letter(rng: &mut Rng) -> char {
    (b'A' + rng.int_range(0, 26) as u8) as char
}

fn prefix(rng: &mut Rng) -> String {
    if rng.bool(0.85) {
        let mut w = vec![3.0; PREFIX_COMMON.len()];
        w.extend(vec![1.0; PREFIX_OTHER.len()]);
        let i = rng.choose_weighted(&w);
        if i < PREFIX_COMMON.len() {
            PREFIX_COMMON[i].to_string()
        } else {
            PREFIX_OTHER[i - PREFIX_COMMON.len()].to_string()
        }
    } else {
        let n = rng.int_range(1, 3);
        let mut s = String::new();
        for k in 0..n {
            let mut c = letter(rng);
            if k == 0 {
                while c == 'Q' {
                    c = letter(rng);
                }
            }
            s.push(c);
        }
        s
    }
}

fn digit(rng: &mut Rng) -> char {
    (b'0' + rng.int_range(0, 10) as u8) as char
}

/// Generates a random amateur-radio callsign (e.g. `SP9ABC`, `DL/K1ABC`, `W1AW/P`).
pub fn gen_callsign(rng: &mut Rng) -> String {
    let mut call = prefix(rng);
    if !call.ends_with(|c: char| c.is_ascii_digit()) {
        call.push(digit(rng));
    }
    let len = rng.choose_weighted(&[0.1, 0.35, 0.55]) + 1;
    for _ in 0..len {
        call.push(letter(rng));
    }
    match rng.choose_weighted(&[0.90, 0.04, 0.02, 0.01, 0.01, 0.01, 0.01]) {
        1 => call.push_str("/P"),
        2 => call.push_str("/QRP"),
        3 => call.push_str("/M"),
        4 => call.push_str("/MM"),
        5 => {
            call.push('/');
            call.push(digit(rng));
        }
        6 => {
            let p = *rng.pick(PREFIX_COMMON);
            call = format!("{p}/{call}");
        }
        _ => {}
    }
    call
}

/// Kind of generated message.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MessageKind {
    /// CQ calls.
    Cq,
    /// A station answering with its callsign.
    Caller,
    /// Report and exchange.
    Report,
    /// QSO ending.
    Ending,
    /// Filler such as AGN, NR?.
    Fill,
    /// Plain-language QSO text.
    Ragchew,
    /// Groups of random symbols.
    RandomGroups,
    /// A list of callsigns.
    CallsignList,
}

/// A generated message with the callsigns it contains as whole words.
#[derive(Clone, Debug, PartialEq)]
pub struct Message {
    /// Message text.
    pub text: String,
    /// Callsigns present in `text` as whole words.
    pub callsigns: Vec<String>,
}

const CQ: &[(f64, &str)] = &[
    (3.0, "CQ TEST {c} {c1}"),
    (1.0, "CQ {c} TEST"),
    (2.0, "TEST {c}"),
    (1.0, "CQ CQ DE {c} {c1} K"),
    (1.0, "CQ DX DE {c} {c1} K"),
    (1.0, "CQ CQ CQ DE {c} {c1} {c1} <AR> K"),
    (1.0, "QRZ {c}"),
    (1.0, "{c} UP"),
    (1.0, "{c} UP 1"),
    (1.0, "CQ {c} {c1} TEST"),
];
const CALLER: &[(f64, &str)] = &[
    (4.0, "{c}"),
    (2.0, "{c} {c1}"),
    (1.0, "DE {c}"),
    (1.0, "{c} {c1} {c1}"),
];
const REPORT: &[(f64, &str)] = &[
    (3.0, "{c} 5NN {x}"),
    (1.0, "{c} TU 5NN {x}"),
    (2.0, "TU 5NN {x}"),
    (1.0, "R 5NN {x}"),
    (1.0, "5NN {x} {x}"),
    (1.0, "{c} 599 {x}"),
    (1.0, "UR 5NN {x} {x}"),
    (1.0, "{c} ENN {x}"),
    (1.0, "R {x}"),
    (1.0, "5NN TU"),
];
const ENDING: &[(f64, &str)] = &[
    (3.0, "TU {c}"),
    (2.0, "TU"),
    (1.0, "73"),
    (1.0, "TU 73 {c}"),
    (1.0, "EE"),
    (1.0, "GL"),
    (1.0, "R TU {c} TEST"),
    (1.0, "TU {c} UP"),
];
const FILL: &[(f64, &str)] = &[
    (1.0, "AGN"),
    (1.0, "?"),
    (1.0, "NR?"),
    (1.0, "CL?"),
    (2.0, "{p}?"),
    (1.0, "QSO B4"),
    (1.0, "{c} B4"),
    (1.0, "QRL?"),
    (1.0, "NIL"),
    (1.0, "AGN AGN"),
    (1.0, "NR NR"),
    (1.0, "{c}?"),
];
const RAGCHEW: &[(f64, &str)] = &[
    (
        1.0,
        "GM UR RST 599 599 NAME {n} {n} QTH {q} HW? <AR> {c} DE {c} <KN>",
    ),
    (
        1.0,
        "R R TNX FER RPRT UR 579 579 OP {n} <BT> RIG 100W ANT DIPOLE <BT> WX SUNNY TEMP {d}C",
    ),
    (1.0, "TNX FER QSO 73 ES GL <SK> {c} DE {c} E E"),
    (1.0, "FB {n} TNX INFO <BT> QSL VIA BURO OK? {c} DE {c} <KN>"),
];

// Additions of `train-v6` (T21.3, SPEC §15.6). They are *drawn together with* the
// tables above (same message kinds, extra templates), except the ragchew table, which is replaced.
// `{D}` is one digit 1-9, drawn uniformly each time it appears.
const CQ_V6: &[(f64, &str)] = &[
    (4.5, "UP {D} {c}"),
    (3.0, "{c} {D} {c}"),
    (1.0, "CQ-TEST {c} {c1}"),
    (1.0, "CQ {c} <AS>"),
];
const CALLER_V6: &[(f64, &str)] = &[
    (1.0, "R {c}"),
    (1.0, "K {c}"),
    (1.0, "{c} <AS>"),
    (2.0, "{c} {D} {c}"),
];
const REPORT_V6: &[(f64, &str)] = &[(1.0, "{c} 5NN-{x} <KN>"), (1.0, "R {c} {D} {c}")];
const ENDING_V6: &[(f64, &str)] = &[
    (1.0, "73-GL {c} <SK>"),
    (1.0, "TU {c} <SK>"),
    (1.0, "TU {c} <KN>"),
];
const FILL_V6: &[(f64, &str)] = &[(1.0, "<AS>"), (1.0, "{c} <AS>"), (1.0, "QRX-5 <AS>")];
/// Ragchew with `=` between the phrases (replaces `RAGCHEW` in `train-v6`).
pub(crate) const RAGCHEW_V6: &[(f64, &str)] = &[
    (
        1.0,
        "GM = OM = UR RST 599 599 = NAME {n} {n} = QTH {q} = HW? = <AR> {c} DE {c} <KN>",
    ),
    (
        1.0,
        "R R = TNX FER RPRT = UR 579 579 = OP {n} = RIG 100W = ANT DIPOLE = WX SUNNY = TEMP {d}C =",
    ),
    (1.0, "TNX FER QSO = 73 = ES GL = <SK> {c} DE {c} E E"),
    (
        1.0,
        "FB {n} = TNX INFO = QSL VIA BURO = OK? = {c} DE {c} <KN>",
    ),
    (1.0, "HR WX-FB = TEMP {d}C = RIG-ANT OK = <AS>"),
];

/// Conversation templates of `train-v10-draft` (T47.9, M47 section 3b): ordinary-sentence shapes
/// with short words (`A`, `I`, `U`, `AM`, `IT`, `IS`, `TO`, `THE` ...) that the `train-v6` templates
/// do not contain. They are drawn together with [`RAGCHEW_V6`] (see [`gen_message_v10`]). Written for
/// this repository and NOT taken from the evaluation corpus `ragchew_open_sentences.txt` (a test
/// checks that no sentence of it occurs in them). Slots as in [`RAGCHEW_V6`]: `{n}` name, `{q}`
/// town, `{c}` callsign, `{d}` number 0-35.
pub(crate) const RAGCHEW_V10: &[(f64, &str)] = &[
    (
        1.0,
        "I AM {n} = MY QTH IS {q} = THE RIG IS A K3 ES MY ANT IS AN END FED UP 10M =",
    ),
    (1.0, "HW DO U COPY ME?"),
    (1.0, "IT IS A NICE DAY HR = SUN ES NO WIND ="),
    (1.0, "TU {n} ES TNX FER CALL = I AM IN {q} = HW COPY?"),
    (1.0, "WE HAVE RAIN HR ES IT IS COLD = TEMP IS {d}C ="),
    (1.0, "MY NAME IS {n} ES I AM A RETIRED TEACHER ="),
    (1.0, "U ARE 579 IN {q} = PSE QSL VIA BURO ="),
    (1.0, "I AM NOT SURE IF I GOT UR NAME = PSE AGN?"),
    (1.0, "IS IT OK TO CALL U AGN ON SUNDAY?"),
    (1.0, "A GOOD SIGNAL AT MY QTH = U ARE LOUD ES CLEAR ="),
    (1.0, "I HAD A QSO WITH {c} IN THE MORNING ="),
    (1.0, "20M IS OPEN TO EU = I CAN HR U WELL ="),
    (1.0, "WE ARE ON HOLIDAY IN {q} = THE WX IS FB ="),
    (1.0, "I USE A SMALL AMP ES A BEAM UP 15M = HW ABT U?"),
    (1.0, "I AM A HAM FOR 30 YRS = AND U?"),
    (1.0, "IT WAS A LONG DAY AT WORK = NOW I AM AT HOME ="),
    (1.0, "SO I WILL GO NOW = TU FER QSO {n} = 73 ES CUL ="),
    (1.0, "TO BE HONEST I AM NEW ON CW = PSE QRS A BIT ="),
    (1.0, "AS U SAY THE BAND IS NOISY = I GET QRN HR ="),
    (1.0, "IF U WANT I CAN SEND MY QSL = {c} DE {c} K"),
    (1.0, "OK {n} = I AM QRV ON 20M ALL DAY = UP 5 ="),
    (1.0, "{c} = WHO IS THE OP? = I AM {n} IN {q} ="),
    (1.0, "MY WIFE IS OUT ES I AM ALONE AT HOME ="),
    (
        1.0,
        "HE IS MY FRIEND ES HE IS A HAM TOO = HIS CALL IS {c} =",
    ),
    (1.0, "BY THE WAY I GOT A NEW KEY = IT IS A BUG ="),
    (1.0, "NO PROBLEM {n} = I AM HR ALL DAY ="),
    (1.0, "I SEE U ARE IN {q} = IS IT A BIG TOWN?"),
    (1.0, "HW IS WX IN {q}? = HR IT IS {d}C ES SUN ="),
    (1.0, "TNX FER NICE QSO {n} = I AM QRT NOW = GN ES 73 ="),
    (
        1.0,
        "GM {n} = TNX FER CALL = I AM IN {q} = MY RIG IS AN FT991 =",
    ),
    (1.0, "GA OM = U ARE 599 = MY ANT IS A VERT UP 12M = HW?"),
    (1.0, "WE GO TO {q} ON MONDAY = IT IS A TRIP BY CAR ="),
    (1.0, "A COLD DAY HR = I AM IN MY SHACK = IT IS WARM ="),
    (1.0, "I AM OK ES U? = THE FAMILY IS FB TNX ="),
    (1.0, "SO MUCH FOR NOW = TU {n} = I AM GA ES GL = 73 ="),
    (1.0, "AN OLD RIG BUT IT IS GOOD = I AM FB WITH IT ="),
    (1.0, "DO U HAVE A QSL? = I NEED IT FOR MY LOG ="),
    (
        1.0,
        "{c} DE {c} = R R = I AM {n} = QTH {q} = IT IS FB TO MEET U <KN>",
    ),
    (
        1.0,
        "I AM ON THE AIR OF MY OWN = NO ONE IS HR ES IT IS QUIET =",
    ),
    (1.0, "WE CAN TRY AGN AT NIGHT = THE BAND IS BETTER THEN ="),
    (1.0, "I HOPE ALL IS FB WITH THE FAMILY ="),
    (1.0, "I LIKE CW MORE THAN ANY OTHER MODE ="),
    (1.0, "I WILL CALL U AGN TOMORROW AT NOON ="),
    (1.0, "I WORK AS A NURSE IN {q} = NIGHT SHIFT ="),
    (1.0, "I NEED NEW COAX FOR MY BEAM = THIS ONE IS OLD ="),
    (1.0, "I HEAR U FB = NO QSB ES NO QRM HR ="),
    (1.0, "I THINK THE BAND WILL CLOSE SOON = SIGNALS ARE WEAK ="),
    (1.0, "I KNOW U FROM LAST WEEK = U ARE ALWAYS LOUD ="),
    (1.0, "I MUST GO TO BED NOW = WORK AT SIX ="),
    (1.0, "I FEEL FINE TNX = THE DOC SAYS ALL IS OK ="),
    (1.0, "I WENT FISHING LAST WEEK = NO LUCK ="),
    (1.0, "I WISH U A NICE WEEK = 73 {n} ="),
    (1.0, "A NEW ANT IS ON MY LIST = MAYBE A LOOP ="),
    (1.0, "A FEW HAMS ARE ON 40M NOW = IT IS BUSY ="),
    (1.0, "A LOT OF QRN TODAY = A STORM IS NEAR ="),
    (1.0, "A BIT OF RAIN ES WIND HR = I STAY IN THE SHACK ="),
    (1.0, "A NICE KEY U HAVE = IS IT A PADDLE?"),
    (1.0, "U HAVE A STRONG SIGNAL = I GET 599 FROM U ="),
    (1.0, "U CAN CALL ME ANY TIME = I AM ON 80M AT NIGHT ="),
    (1.0, "U SOUND TIRED {n} = GO TO BED ES SLEEP WELL ="),
    (1.0, "U WILL LIKE MY NEW RIG = IT IS SMALL ES LIGHT ="),
];

/// One message of the `train-v10-draft` message set: [`gen_message_v6`] with the ragchew table
/// extended by [`RAGCHEW_V10`] (a ragchew message draws one template of the five of `train-v6` or of
/// [`RAGCHEW_V10`] with equal weights). The other kinds are drawn as in [`gen_message_v6`].
pub fn gen_message_v10(kind: MessageKind, rng: &mut Rng) -> Message {
    if kind != MessageKind::Ragchew {
        return gen_message_v6(kind, rng);
    }
    let template = pick_template_ext(RAGCHEW_V6, RAGCHEW_V10, rng);
    let template = fill_digits(template.to_string(), rng);
    expand(&template, rng)
}

/// Probability that the first message of a clip, when it is a ragchew message, is drawn from the
/// templates whose first word is `I`, `A` or `U` (T47.13); otherwise from the other templates.
pub const V10_P_FIRST_IAU: f64 = 1.0 / 3.0;

/// Whether the first word of a template is `I`, `A` or `U`.
fn starts_with_iau(template: &str) -> bool {
    matches!(template.split(' ').next(), Some("I" | "A" | "U"))
}

/// [`gen_message_v10`] for the FIRST message of a clip: a ragchew message takes a template that
/// starts with `I`, `A` or `U` with probability [`V10_P_FIRST_IAU`] and one of the others with the
/// rest (equal weights within each group as in [`gen_message_v10`]), so that the space after a
/// one-letter first word is seen in training (T47.13). The other kinds are as in [`gen_message_v10`].
pub fn gen_first_message_v10(kind: MessageKind, rng: &mut Rng) -> Message {
    if kind != MessageKind::Ragchew {
        return gen_message_v6(kind, rng);
    }
    let want = rng.bool(V10_P_FIRST_IAU);
    let pool: Vec<&(f64, &str)> = RAGCHEW_V6
        .iter()
        .chain(RAGCHEW_V10)
        .filter(|t| starts_with_iau(t.1) == want)
        .collect();
    let w: Vec<f64> = pool.iter().map(|t| t.0).collect();
    let template = pool.get(rng.choose_weighted(&w)).map_or("", |t| t.1);
    let template = fill_digits(template.to_string(), rng);
    expand(&template, rng)
}

/// [`gen_text_for_duration_v6`] with [`gen_first_message_v10`] for the first message and
/// [`gen_message_v10`] for the following ones (`train-v10-draft`).
pub fn gen_text_for_duration_v10(
    weights: &[f64; 8],
    wpm: f64,
    min_s: f64,
    max_s: f64,
    rng: &mut Rng,
) -> Message {
    let first = std::cell::Cell::new(true);
    gen_text_with(
        &|r| {
            let kind = KINDS[r.choose_weighted(weights)];
            if first.replace(false) {
                gen_first_message_v10(kind, r)
            } else {
                gen_message_v10(kind, r)
            }
        },
        wpm,
        min_s,
        max_s,
        rng,
    )
}

fn pick_template_ext(
    base: &'static [(f64, &'static str)],
    extra: &'static [(f64, &'static str)],
    rng: &mut Rng,
) -> &'static str {
    let w: Vec<f64> = base.iter().chain(extra).map(|t| t.0).collect();
    base.iter()
        .chain(extra)
        .nth(rng.choose_weighted(&w))
        .map_or("", |t| t.1)
}

/// Replaces every `{D}` by its own random digit 1-9.
fn fill_digits(text: String, rng: &mut Rng) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text.as_str();
    while let Some(i) = rest.find("{D}") {
        out.push_str(&rest[..i]);
        out.push((b'1' + rng.int_range(0, 9) as u8) as char);
        rest = &rest[i + 3..];
    }
    out.push_str(rest);
    out
}

/// One message of the `train-v6` message set: the templates of [`gen_message`] plus the digit,
/// hyphen and prosign templates above, and phrased ragchew texts with `=`. Random groups and
/// callsign lists are as in [`gen_message`].
pub fn gen_message_v6(kind: MessageKind, rng: &mut Rng) -> Message {
    let template = match kind {
        MessageKind::Cq => pick_template_ext(CQ, CQ_V6, rng),
        MessageKind::Caller => pick_template_ext(CALLER, CALLER_V6, rng),
        MessageKind::Report => pick_template_ext(REPORT, REPORT_V6, rng),
        MessageKind::Ending => pick_template_ext(ENDING, ENDING_V6, rng),
        MessageKind::Fill => pick_template_ext(FILL, FILL_V6, rng),
        MessageKind::Ragchew => *rng.pick_weighted(RAGCHEW_V6),
        MessageKind::RandomGroups | MessageKind::CallsignList => return gen_message(kind, rng),
    };
    // `{D}` is filled word by word inside `expand`'s order of draws: do it on the expanded text
    // is not possible (it would clash with the callsign draws), so it is drawn first
    let template = fill_digits(template.to_string(), rng);
    expand(&template, rng)
}

fn swap_digits(s: String, pairs: &[(char, char)]) -> String {
    s.chars()
        .map(|c| pairs.iter().find(|p| p.0 == c).map_or(c, |p| p.1))
        .collect()
}

fn gen_exchange(rng: &mut Rng) -> String {
    match rng.choose_weighted(&[0.30, 0.30, 0.15, 0.10, 0.10, 0.05]) {
        0 => {
            let z = format!("{:02}", rng.int_range(1, 41));
            if rng.bool(0.3) {
                swap_digits(z, &[('0', 'T'), ('1', 'A')])
            } else {
                z
            }
        }
        1 => {
            let s = format!("{:03}", rng.int_range(1, 3000));
            if rng.bool(0.3) {
                swap_digits(s, &[('0', 'T'), ('9', 'N')])
            } else {
                s
            }
        }
        2 => rng.pick(STATES).to_string(),
        3 => rng.pick(NAMES).to_string(),
        4 => rng.pick(POWERS).to_string(),
        _ => rng.int_range(1, 3501).to_string(),
    }
}

/// Expand a template. `{c}` draws a new callsign each time, `{c1}` repeats the last
/// one; `{x}`, `{n}`, `{q}` are drawn once per message and reused when repeated.
fn expand(template: &str, rng: &mut Rng) -> Message {
    let mut calls: Vec<String> = Vec::new();
    let (mut last_c, mut x, mut n, mut q) = (String::new(), None, None, None);
    let mut words = Vec::new();
    for word in template.split(' ') {
        let mut w = word.to_string();
        let whole_word_call = word == "{c}" || word == "{c1}";
        if w.contains("{c1}") {
            w = w.replace("{c1}", &last_c);
        }
        if w.contains("{c}") {
            last_c = gen_callsign(rng);
            if whole_word_call {
                calls.push(last_c.clone());
            }
            w = w.replace("{c}", &last_c);
        }
        if w.contains("{p}") {
            let call = gen_callsign(rng);
            let chars: Vec<char> = call.chars().collect();
            let len = (rng.int_range(2, 4) as usize).min(chars.len());
            let start = rng.int_range(0, (chars.len() - len + 1) as i64) as usize;
            let part: String = chars[start..start + len].iter().collect();
            w = w.replace("{p}", &part);
        }
        if w.contains("{x}") {
            let v = x.get_or_insert_with(|| gen_exchange(rng)).clone();
            w = w.replace("{x}", &v);
        }
        if w.contains("{n}") {
            let v = n.get_or_insert_with(|| rng.pick(NAMES).to_string()).clone();
            w = w.replace("{n}", &v);
        }
        if w.contains("{q}") {
            let v = q.get_or_insert_with(|| rng.pick(QTHS).to_string()).clone();
            w = w.replace("{q}", &v);
        }
        if w.contains("{d}") {
            w = w.replace("{d}", &rng.int_range(0, 36).to_string());
        }
        words.push(w);
    }
    let mut unique: Vec<String> = Vec::new();
    for c in calls {
        if !unique.contains(&c) {
            unique.push(c);
        }
    }
    Message {
        text: words.join(" "),
        callsigns: unique,
    }
}

/// Generates one message of the given kind.
pub fn gen_message(kind: MessageKind, rng: &mut Rng) -> Message {
    match kind {
        MessageKind::Cq => expand(rng.pick_weighted(CQ), rng),
        MessageKind::Caller => expand(rng.pick_weighted(CALLER), rng),
        MessageKind::Report => expand(rng.pick_weighted(REPORT), rng),
        MessageKind::Ending => expand(rng.pick_weighted(ENDING), rng),
        MessageKind::Fill => expand(rng.pick_weighted(FILL), rng),
        MessageKind::Ragchew => expand(rng.pick_weighted(RAGCHEW), rng),
        MessageKind::RandomGroups => {
            let groups = rng.int_range(2, 7);
            let text: Vec<String> = (0..groups)
                .map(|_| {
                    (0..5)
                        .map(|_| {
                            let i = rng.int_range(0, 36) as u8;
                            if i < 26 {
                                (b'A' + i) as char
                            } else {
                                (b'0' + i - 26) as char
                            }
                        })
                        .collect()
                })
                .collect();
            Message {
                text: text.join(" "),
                callsigns: vec![],
            }
        }
        MessageKind::CallsignList => {
            let n = rng.int_range(2, 6) as usize;
            let mut calls: Vec<String> = Vec::new();
            while calls.len() < n {
                let c = gen_callsign(rng);
                if !calls.contains(&c) {
                    calls.push(c);
                }
            }
            Message {
                text: calls.join(" "),
                callsigns: calls,
            }
        }
    }
}

const KINDS: [MessageKind; 8] = [
    MessageKind::Cq,
    MessageKind::Caller,
    MessageKind::Report,
    MessageKind::Ending,
    MessageKind::Fill,
    MessageKind::Ragchew,
    MessageKind::RandomGroups,
    MessageKind::CallsignList,
];

/// Picks a kind with the given weights (same order as the enum) and generates it.
pub fn gen_message_weighted(weights: &[f64; 8], rng: &mut Rng) -> Message {
    gen_message(KINDS[rng.choose_weighted(weights)], rng)
}

/// Probability that a word of a plain text is followed by `,` (`train-v6`).
pub const P_COMMA: f64 = 0.04;
/// Probability that a word of a plain text is followed by `.` (`train-v6`).
pub const P_PERIOD: f64 = 0.03;

/// Appends `,` after a word with probability [`P_COMMA`] and `.` with [`P_PERIOD`] (never both).
pub fn punctuate(text: &str, rng: &mut Rng) -> String {
    text.split(' ')
        .map(|w| {
            let r = rng.f64();
            if r < P_COMMA {
                format!("{w},")
            } else if r < P_COMMA + P_PERIOD {
                format!("{w}.")
            } else {
                w.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// A hand-keyed correction (`train-v6`): one word of at least two letters is first sent broken
/// off (a non-empty proper prefix), then `<ERR>` (no gap before it), then the whole word. The
/// label contains everything that was sent. Texts without such a word are returned unchanged.
pub fn add_correction(text: &str, rng: &mut Rng) -> String {
    let words: Vec<&str> = text.split(' ').collect();
    let ok: Vec<usize> = (0..words.len())
        .filter(|&i| {
            words[i].chars().count() >= 2 && words[i].chars().all(|c| c.is_ascii_alphanumeric())
        })
        .collect();
    if ok.is_empty() {
        return text.to_string();
    }
    let i = ok[rng.int_range(0, ok.len() as i64) as usize];
    let w = words[i];
    let cut = rng.int_range(1, w.chars().count() as i64) as usize;
    let prefix: String = w.chars().take(cut).collect();
    let mut out: Vec<String> = words.iter().map(|x| (*x).to_string()).collect();
    out[i] = format!("{prefix}<ERR> {w}");
    out.join(" ")
}

/// Keying duration in seconds of `text` sent at `wpm` with nominal timing.
pub fn nominal_duration_s(text: &str, wpm: f64) -> f64 {
    keyed_duration_s(text, wpm, 3.0, 7.0)
}

/// Keying time in seconds of `text` at `wpm` with the given gaps (in dits) between characters and
/// words, nominal marks (dit 1, dah 3, gap inside a character 1): no random draws.
pub fn keyed_duration_s(text: &str, wpm: f64, char_gap: f64, word_gap: f64) -> f64 {
    let mut dits = 0.0;
    let mut started = false;
    let mut word_break = false;
    for t in encode_lossy(text) {
        if t == SPACE {
            word_break = true;
            continue;
        }
        let Some(p) = morse::pattern(t) else { continue };
        if started {
            dits += if word_break { word_gap } else { char_gap };
        }
        started = true;
        word_break = false;
        let marks: f64 = p.chars().map(|c| if c == '-' { 3.0 } else { 1.0 }).sum();
        dits += marks + (p.len() as f64 - 1.0);
    }
    dits * 1.2 / wpm
}

/// Concatenates messages (single space between) until the estimated keying time
/// at `wpm` reaches `min_s`, never exceeding `max_s` (always at least one message;
/// only that first message may exceed `max_s`). When a drawn message would overflow
/// `max_s`, up to 20 further messages are drawn before giving up.
pub fn gen_text_for_duration(
    weights: &[f64; 8],
    wpm: f64,
    min_s: f64,
    max_s: f64,
    rng: &mut Rng,
) -> Message {
    gen_text_with(
        &|r| gen_message_weighted(weights, r),
        wpm,
        min_s,
        max_s,
        rng,
    )
}

/// [`gen_text_for_duration`] for the message set of `train-v6`: [`gen_message_v6`] instead of
/// [`gen_message`].
pub fn gen_text_for_duration_v6(
    weights: &[f64; 8],
    wpm: f64,
    min_s: f64,
    max_s: f64,
    rng: &mut Rng,
) -> Message {
    gen_text_with(
        &|r| gen_message_v6(KINDS[r.choose_weighted(weights)], r),
        wpm,
        min_s,
        max_s,
        rng,
    )
}

fn gen_text_with(
    next_message: &dyn Fn(&mut Rng) -> Message,
    wpm: f64,
    min_s: f64,
    max_s: f64,
    rng: &mut Rng,
) -> Message {
    let mut msg = next_message(rng);
    while nominal_duration_s(&msg.text, wpm) < min_s {
        let mut extended = false;
        for _ in 0..20 {
            let next = next_message(rng);
            let text = format!("{} {}", msg.text, next.text);
            if nominal_duration_s(&text, wpm) <= max_s {
                msg.text = text;
                for c in next.callsigns {
                    if !msg.callsigns.contains(&c) {
                        msg.callsigns.push(c);
                    }
                }
                extended = true;
                break;
            }
        }
        if !extended {
            break;
        }
    }
    msg
}

#[cfg(test)]
mod tests {
    use super::*;
    use cw_core::token::encode;
    use std::collections::HashSet;

    const ALL: [MessageKind; 8] = KINDS;

    #[test]
    fn callsigns_valid_and_varied() {
        let mut rng = Rng::from_seed(1);
        let mut set = HashSet::new();
        for _ in 0..10_000 {
            let c = gen_callsign(&mut rng);
            assert!(encode(&c).is_ok(), "{c}");
            assert!((3..=14).contains(&c.len()), "{c}");
            assert!(c.chars().any(|x| x.is_ascii_digit()), "{c}");
            assert!(c.chars().any(|x| x.is_ascii_alphabetic()), "{c}");
            set.insert(c);
        }
        assert!(set.len() >= 5000, "{}", set.len());
    }

    #[test]
    fn messages_wellformed() {
        let mut rng = Rng::from_seed(2);
        for kind in ALL {
            for _ in 0..500 {
                let m = gen_message(kind, &mut rng);
                assert!(!m.text.is_empty(), "{kind:?}");
                assert!(encode(&m.text).is_ok(), "{kind:?}: {}", m.text);
                assert!(!m.text.contains('{') && !m.text.contains('}'), "{}", m.text);
                let words: Vec<&str> = m.text.split(' ').collect();
                for c in &m.callsigns {
                    assert!(words.contains(&c.as_str()), "{kind:?}: {c} in {}", m.text);
                }
            }
        }
    }

    #[test]
    fn c1_repeats_c() {
        let mut rng = Rng::from_seed(3);
        let mut seen = 0;
        for _ in 0..500 {
            let m = gen_message(MessageKind::Cq, &mut rng);
            if m.text.starts_with("CQ TEST ") {
                let w: Vec<&str> = m.text.split(' ').collect();
                assert_eq!(w.len(), 4);
                assert_eq!(w[2], w[3]);
                seen += 1;
            }
        }
        assert!(seen > 50);
    }

    #[test]
    fn nominal_duration() {
        assert!((nominal_duration_s("PARIS", 20.0) - 2.58).abs() < 1e-9);
        assert!((nominal_duration_s("PARIS PARIS", 20.0) - 5.58).abs() < 1e-9);
        assert_eq!(nominal_duration_s("", 20.0), 0.0);
    }

    #[test]
    fn text_for_duration() {
        let w = [3.0, 3.0, 3.0, 1.5, 1.0, 0.7, 0.8, 1.0];
        let mut rng = Rng::from_seed(4);
        let mut long_enough = 0;
        for _ in 0..1000 {
            let first = gen_message_weighted(&w, &mut rng.clone());
            let m = gen_text_for_duration(&w, 25.0, 4.0, 10.0, &mut rng);
            let d = nominal_duration_s(&m.text, 25.0);
            // only a single (first) message may exceed the maximum
            if d > 10.0 {
                assert_eq!(m.text, first.text);
            }
            if d >= 4.0 {
                long_enough += 1;
            }
        }
        assert!(long_enough >= 900, "{long_enough}");
    }

    #[test]
    fn determinism() {
        let w = [1.0; 8];
        let a = gen_text_for_duration(&w, 20.0, 5.0, 10.0, &mut Rng::from_seed(5));
        let b = gen_text_for_duration(&w, 20.0, 5.0, 10.0, &mut Rng::from_seed(5));
        assert_eq!(a, b);
        assert_ne!(
            a,
            gen_text_for_duration(&w, 20.0, 5.0, 10.0, &mut Rng::from_seed(6))
        );
    }

    #[test]
    fn v6_messages_are_wellformed_and_keep_their_callsigns() {
        let mut rng = Rng::from_seed(21);
        for kind in ALL {
            for _ in 0..500 {
                let m = gen_message_v6(kind, &mut rng);
                assert!(!m.text.is_empty(), "{kind:?}");
                assert!(encode(&m.text).is_ok(), "{kind:?}: {}", m.text);
                assert!(!m.text.contains('{') && !m.text.contains('}'), "{}", m.text);
                let words: Vec<&str> = m.text.split(' ').collect();
                for c in &m.callsigns {
                    assert!(words.contains(&c.as_str()), "{kind:?}: {c} in {}", m.text);
                }
            }
        }
    }

    #[test]
    fn v6_text_for_duration_reaches_the_minimum_and_is_deterministic() {
        let w = [3.0, 3.0, 3.0, 1.5, 1.0, 0.7, 2.0, 1.0];
        let a = gen_text_for_duration_v6(&w, 25.0, 4.0, 10.0, &mut Rng::from_seed(8));
        let b = gen_text_for_duration_v6(&w, 25.0, 4.0, 10.0, &mut Rng::from_seed(8));
        assert_eq!(a, b);
        assert!(nominal_duration_s(&a.text, 25.0) >= 4.0);
    }

    #[test]
    fn digits_before_a_longer_word_cover_one_to_nine() {
        let mut rng = Rng::from_seed(22);
        let mut seen = [false; 10];
        for _ in 0..2000 {
            let m = gen_message_v6(MessageKind::Cq, &mut rng);
            let w: Vec<&str> = m.text.split(' ').collect();
            for p in w.windows(2) {
                if let (1, Some(d)) = (p[0].len(), p[0].chars().next().and_then(|c| c.to_digit(10)))
                {
                    if p[1].len() > 1 {
                        seen[d as usize] = true;
                    }
                }
            }
        }
        assert!(seen[1..].iter().all(|&s| s), "{seen:?}");
    }

    #[test]
    fn punctuation_follows_words_at_about_the_set_rates() {
        let text = vec!["WORD"; 20_000].join(" ");
        let out = punctuate(&text, &mut Rng::from_seed(9));
        let w: Vec<&str> = out.split(' ').collect();
        assert_eq!(w.len(), 20_000);
        let commas = w.iter().filter(|x| x.ends_with(',')).count() as f64 / 20_000.0;
        let dots = w.iter().filter(|x| x.ends_with('.')).count() as f64 / 20_000.0;
        assert!((commas - P_COMMA).abs() < 0.01 && (dots - P_PERIOD).abs() < 0.01);
        assert!(encode(&out).is_ok());
    }

    #[test]
    fn a_correction_breaks_a_word_off_sends_err_and_repeats_the_word() {
        for seed in 0..200 {
            let out = add_correction("TNX FER RPRT 73", &mut Rng::from_seed(seed));
            let w: Vec<&str> = out.split(' ').collect();
            assert_eq!(w.len(), 5, "{out}");
            let i = w.iter().position(|x| x.ends_with("<ERR>")).unwrap_or(0);
            let prefix = w[i].trim_end_matches("<ERR>");
            assert!(
                !prefix.is_empty() && w[i + 1].starts_with(prefix) && w[i + 1].len() > prefix.len()
            );
            assert!(encode(&out).is_ok());
        }
        // nothing to correct: single characters only
        assert_eq!(add_correction("R K 5", &mut Rng::from_seed(1)), "R K 5");
    }

    #[test]
    fn v10_templates_are_wellformed_and_many() {
        assert!(RAGCHEW_V10.len() >= 30, "{}", RAGCHEW_V10.len());
        let mut seen = HashSet::new();
        for (w, t) in RAGCHEW_V10 {
            assert!(*w > 0.0 && seen.insert(*t), "{t}");
            assert!(!t.contains("{D}") && t.is_ascii(), "{t}");
        }
    }

    #[test]
    fn v10_messages_are_wellformed_and_ragchew_has_short_words() {
        let mut rng = Rng::from_seed(7);
        let mut with_a_short_word = 0;
        for kind in ALL {
            for _ in 0..600 {
                let m = gen_message_v10(kind, &mut rng);
                assert!(!m.text.is_empty(), "{kind:?}");
                assert!(encode(&m.text).is_ok(), "{kind:?}: {}", m.text);
                assert!(!m.text.contains('{') && !m.text.contains('}'), "{}", m.text);
                let words: Vec<&str> = m.text.split(' ').collect();
                for c in &m.callsigns {
                    assert!(words.contains(&c.as_str()), "{kind:?}: {c} in {}", m.text);
                }
                if kind == MessageKind::Ragchew
                    && words
                        .iter()
                        .any(|w| ["A", "I", "U", "AM", "IT", "IS"].contains(w))
                {
                    with_a_short_word += 1;
                }
            }
        }
        // 40 of the 45 templates have one of these words
        assert!(with_a_short_word > 450, "{with_a_short_word}");
    }

    #[test]
    fn v10_has_many_templates_that_start_with_a_one_letter_word() {
        let n = |c: &str| {
            RAGCHEW_V10
                .iter()
                .filter(|t| t.1.split(' ').next() == Some(c))
                .count()
        };
        assert!(
            n("I") >= 15 && n("A") >= 4 && n("U") >= 4,
            "{} {} {}",
            n("I"),
            n("A"),
            n("U")
        );
        let new = RAGCHEW_V10.iter().filter(|t| starts_with_iau(t.1)).count();
        assert!(new >= 20, "{new}");
        assert!(!starts_with_iau("AN OLD RIG") && !starts_with_iau("IT IS"));
        assert!(starts_with_iau("I AM {n}") && starts_with_iau("U ARE 579"));
    }

    #[test]
    fn v10_first_ragchew_message_starts_with_i_a_u_in_a_third_of_the_cases() {
        let (mut n, mut iau) = (0usize, 0usize);
        for seed in 0..3000 {
            let m = gen_first_message_v10(MessageKind::Ragchew, &mut Rng::from_seed(seed));
            assert!(
                encode(&m.text).is_ok() && !m.text.contains('{'),
                "{}",
                m.text
            );
            n += 1;
            iau += usize::from(starts_with_iau(&m.text));
        }
        let share = iau as f64 / n as f64;
        assert!((0.30..=0.37).contains(&share), "{share}");
    }

    #[test]
    fn v10_first_message_of_the_other_kinds_is_as_in_v6() {
        for kind in ALL {
            if kind == MessageKind::Ragchew {
                continue;
            }
            for seed in 0..50 {
                let a = gen_first_message_v10(kind, &mut Rng::from_seed(seed));
                assert_eq!(a, gen_message_v6(kind, &mut Rng::from_seed(seed)));
            }
        }
    }

    #[test]
    fn v10_draws_the_other_kinds_as_v6_does() {
        for kind in ALL {
            if kind == MessageKind::Ragchew {
                continue;
            }
            for seed in 0..50 {
                let a = gen_message_v10(kind, &mut Rng::from_seed(seed));
                let b = gen_message_v6(kind, &mut Rng::from_seed(seed));
                assert_eq!(a, b, "{kind:?} seed {seed}");
            }
        }
    }

    #[test]
    fn v10_text_for_duration_reaches_the_minimum_and_is_deterministic() {
        let w = [3.0, 3.0, 3.0, 1.5, 1.0, 0.7, 2.0, 1.0];
        for seed in 0..40 {
            let a = gen_text_for_duration_v10(&w, 25.0, 6.0, 14.0, &mut Rng::from_seed(seed));
            let b = gen_text_for_duration_v10(&w, 25.0, 6.0, 14.0, &mut Rng::from_seed(seed));
            assert_eq!(a, b);
            assert!(nominal_duration_s(&a.text, 25.0) >= 6.0, "{}", a.text);
            assert!(encode(&a.text).is_ok());
        }
    }
}
