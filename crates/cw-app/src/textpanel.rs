//! Decoded text: grouping by confidence, rows for the multi-signal table, drawing.

use crate::revision::{display_chars_from, end_from, AppliedRevision, DChar, SecondMark};
use crate::state::ChannelView;
use crate::strings::{fill, s as txt};
use crate::theme::Theme;
use crate::transcript::CutWords;
use cw_engine::waterfall::TUNE_BAND_HZ;
use cw_lang::owncall::OwnCallKind;
use cw_lang::words::{classify_masked, mask_low_confidence, WordKind, CALL_MIN_CONF};

/// Characters below this confidence are drawn grey: the default of the setting `uncertain_below`
/// (the window, the bar and the copy of the text all read the setting through [`Policy`]; only
/// the tests and the default use this constant). The callsign rule of the words
/// (`CALL_MIN_CONF`, 0.6) is a different thing: it decides what counts as a callsign, not how
/// the text looks, and is the same in the chips and on the page.
pub const LOW_CONFIDENCE: f32 = 0.6;
/// Characters shown per channel in the multi-signal table.
pub const TABLE_CHARS: usize = 400;
/// The letters that a row of the table is made of beyond those that fit: the word at the cut is known whole.
const ROW_SPARE: usize = 24;
/// Closed channels disappear from the table after this many seconds of stream time.
pub const TABLE_KEEP_S: f64 = 30.0;

/// A run of characters of one confidence class.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Span {
    /// The text (prosigns appear as `<SK>` etc.).
    pub text: String,
    /// True when the characters are below the threshold.
    pub low_confidence: bool,
    /// True when the context changed these characters (drawn underlined).
    pub changed: bool,
    /// Tooltip with the raw text and the alternatives, for characters of a revised transmission.
    pub hover: Option<String>,
    /// A zone warning marker (T10.4), drawn in the colour of the zone warning; its message is in `hover`.
    pub warning: bool,
    /// What the word this span belongs to is (only finished words are classified).
    pub kind: WordKind,
    /// The callsign this span belongs to, for the tooltip and the click that copies it.
    pub call: Option<String>,
    /// The "my callsign" alarm this span lies in (T15.9).
    pub alarm: Option<OwnCallKind>,
    /// The characters are later than the "settled up to" time of their channel (T48.5): drawn dimmed, without italics.
    pub unsettled: bool,
    /// The span is one character that has a runner-up reading (T15.15).
    pub alt_mark: Option<AltMark>,
    /// The span is the small raised runner-up after such a character; it is not part of the
    /// text (copying leaves it out).
    pub sup: bool,
    /// The span is the sign of a text that a second opinion took away (T67.7), with the text in `hover`; it is not part of the text either.
    pub gone: bool,
}

/// The span of the sign of a text that a second opinion took away, or of several in a row (`raw`: the texts, a line each); `alone` when nothing else is
/// left of the paragraph ([`SecondMark::sign`]).
pub fn gone_span(raw: &str, alone: bool) -> Span {
    let mark = SecondMark::Gone(raw.to_string());
    Span {
        text: mark.sign(alone),
        low_confidence: false,
        changed: false,
        hover: Some(mark.hover()),
        warning: false,
        kind: WordKind::Plain,
        call: None,
        alarm: None,
        unsettled: false,
        alt_mark: None,
        sup: false,
        gone: true,
    }
}

/// What the runner-up reading of a character looks like (T15.15).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AltMode {
    /// Not shown.
    Off,
    /// An underline and a tooltip ("B 58% · 6 37%").
    Hover,
    /// Also a small raised character after it (`SP9AB⁶C`), for callsigns, numbers and reports.
    Inline,
}

impl AltMode {
    /// Parses the settings value; unknown text gives the default.
    pub fn parse(s: &str) -> AltMode {
        match s {
            "off" => AltMode::Off,
            "inline" => AltMode::Inline,
            _ => AltMode::Hover,
        }
    }

    /// The value stored in the settings file.
    pub fn as_str(self) -> &'static str {
        match self {
            AltMode::Off => "off",
            AltMode::Hover => "hover",
            AltMode::Inline => "inline",
        }
    }
}

/// When and how runner-up readings are shown.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AltPolicy {
    /// How.
    pub mode: AltMode,
    /// The runner-up must have at least this probability.
    pub min_prob: f32,
    /// ... and the character a confidence below this.
    pub max_conf: f32,
}

impl Default for AltPolicy {
    fn default() -> Self {
        AltPolicy {
            mode: AltMode::Off,
            min_prob: 0.25,
            max_conf: 0.9,
        }
    }
}

/// A character that has a runner-up reading to show, with the numbers of its tooltip.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AltMark {
    /// The runner-up as text.
    pub text: String,
    /// Confidence of the decoded character, percent.
    pub winner_pct: u8,
    /// Probability of the runner-up, percent.
    pub alt_pct: u8,
}

impl AltMark {
    /// The text of the runner-up.
    pub fn alt_text(&self) -> &str {
        &self.text
    }
}

/// The runner-up mark of a drawn character, if the policy shows one: not for a character the
/// context changed, nor for a marker; its probability and the character's confidence decide.
pub fn alt_mark_for(c: &DChar, p: &AltPolicy) -> Option<AltMark> {
    if p.mode == AltMode::Off || c.changed || c.mark.is_some() || c.rev.is_some() {
        return None;
    }
    let (text, prob) = c.alt.as_ref()?;
    (*prob >= p.min_prob && c.confidence < p.max_conf).then(|| AltMark {
        text: text.clone(),
        winner_pct: (c.confidence * 100.0).round() as u8,
        alt_pct: (prob * 100.0).round() as u8,
    })
}

/// How uncertain characters are shown.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Policy {
    /// Characters below this confidence are drawn grey.
    pub uncertain_below: f32,
    /// Characters below this confidence are shown as `?` instead (`None` = never).
    pub unreadable_below: Option<f32>,
    /// Runner-up readings.
    pub alt: AltPolicy,
}

impl Default for Policy {
    fn default() -> Self {
        Policy {
            uncertain_below: LOW_CONFIDENCE,
            unreadable_below: Some(0.3),
            alt: AltPolicy::default(),
        }
    }
}

/// Spans of the characters as drawn (some of them revised by the context): a character below
/// `unreadable_below` is replaced by `?` (and counts as low confidence), the others are grouped
/// by `uncertain_below`;
/// consecutive characters with the same look, revision and change flag form one span. The tooltip of a revision of the context is on
/// all of its characters, that of a second opinion on the underlined ones.
pub fn display_spans(chars: &[DChar], revs: &[AppliedRevision], policy: &Policy) -> Vec<Span> {
    let mut out: Vec<Span> = Vec::new();
    let mut keys: Vec<(Option<usize>, Option<&SecondMark>)> = Vec::new();
    for c in chars {
        if let Some(raw) = c.gone() {
            out.push(gone_span(raw, false));
            keys.push((None, None));
            continue;
        }
        let unreadable = policy.unreadable_below.is_some_and(|t| c.confidence < t);
        let low = unreadable || c.confidence < policy.uncertain_below;
        let text = if unreadable { "?" } else { c.text.as_str() };
        if let Some(m) = &c.mark {
            // a warning marker is its own span (the colour of the zone warning, with the message on hover)
            out.push(Span {
                text: c.text.clone(),
                low_confidence: false,
                changed: false,
                hover: Some(m.clone()),
                warning: true,
                kind: WordKind::Plain,
                call: None,
                alarm: None,
                alt_mark: None,
                sup: false,
                gone: false,
                unsettled: false,
            });
            keys.push((None, None));
            continue;
        }
        if let Some(mark) = alt_mark_for(c, &policy.alt) {
            // a character with a runner-up is a span of its own (underlined, tooltip)
            out.push(Span {
                text: text.to_string(),
                low_confidence: low,
                changed: false,
                hover: Some(format!(
                    "{} {}% · {} {}%",
                    c.text,
                    mark.winner_pct,
                    mark.alt_text(),
                    mark.alt_pct
                )),
                warning: false,
                kind: WordKind::Plain,
                call: None,
                alarm: c.alarm,
                alt_mark: Some(mark),
                sup: false,
                gone: false,
                unsettled: c.unsettled,
            });
            keys.push((None, None));
            continue;
        }
        match (out.last_mut(), keys.last()) {
            (Some(last), Some(&(rev, second)))
                if !last.warning
                    && !last.gone
                    && last.alt_mark.is_none()
                    && last.low_confidence == low
                    && last.changed == c.changed
                    && last.unsettled == c.unsettled
                    && last.alarm == c.alarm
                    && rev == c.rev
                    && second == c.second.as_ref() =>
            {
                last.text.push_str(text)
            }
            _ => {
                out.push(Span {
                    text: text.to_string(),
                    low_confidence: low,
                    changed: c.changed,
                    hover: match &c.second {
                        Some(mark) => Some(mark.hover()),
                        None => c
                            .rev
                            .and_then(|i| revs.get(i))
                            .filter(|r| !r.second)
                            .map(AppliedRevision::hover),
                    },
                    warning: false,
                    kind: WordKind::Plain,
                    call: None,
                    alarm: c.alarm,
                    alt_mark: None,
                    sup: false,
                    gone: false,
                    unsettled: c.unsettled,
                });
                keys.push((c.rev, c.second.as_ref()));
            }
        }
    }
    out
}

/// One row of the multi-signal table.
#[derive(Clone, Debug, PartialEq)]
pub struct TableRow {
    /// Channel id.
    pub id: u32,
    /// Frequency in Hz.
    pub freq_hz: f64,
    /// Speed estimate.
    pub wpm: Option<f32>,
    /// The last characters, as many as [`table_rows`] was asked for.
    pub spans: Vec<Span>,
}

/// A frequency from the radio (an IQ recording gives `center + offset`), not an audio tone: from 100 kHz up (T43.4c).
pub(crate) fn is_radio_freq(hz: f64) -> bool {
    hz >= 100_000.0
}

/// The frequency of a row: Hz as a whole number for an audio tone, kHz with three decimals (the hertz) for a radio frequency, as the
/// rest of the IQ view and the page.
pub(crate) fn freq_cell(hz: f64) -> String {
    if is_radio_freq(hz) {
        crate::iq_file::local(&format!("{:.3}", hz / 1000.0))
    } else {
        format!("{hz:.0}")
    }
}

/// What the table of the signals needs to know when the signals are the tracks of an IQ file.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct IqTable {
    /// The radio frequency of the track that is listened to, Hz.
    pub listened_rf_hz: Option<f64>,
}

/// Stands in a row of the table where the receiver was away.
const GAP_SIGN: &str = "…";

/// The characters that the last `letters` of a row are made of, with at least one before them when the text is longer. A row is made for every
/// picture, and a channel may have thousands of characters: where the end of the text can be drawn alone ([`end_from`]), only the end is, a longer
/// one when the revisions took too much of it away; else, and with `whole`, the whole text. The letters are the same.
fn row_chars(c: &ChannelView, revised: bool, letters: usize, whole: bool) -> Vec<DChar> {
    let draw = |from: usize, from_t: f64| -> Vec<DChar> {
        let (revs, marks) = (&c.revisions, &c.zone_marks);
        let mut out: Vec<DChar> = Vec::new();
        let mut before = f64::INFINITY;
        let mut cut = CutWords::of(c);
        for (t, mut d) in
            display_chars_from(&c.chars[from..], revs, revised, marks, c.settled_t, from_t)
        {
            cut.look(t, &mut d);
            // (a cell has one tooltip for all of its text: a sign could not say what is gone there, it would only be a riddle)
            if d.gone().is_some() {
                continue;
            }
            // what was sent while the receiver was away is missing: the text of before does not go on after it (T44.41)
            if d.text != " " {
                if c.gaps.iter().any(|g| before < *g && *g <= t) {
                    let space = (out.last()).is_some_and(|l| l.text != " ").then_some(" ");
                    let sign = space.into_iter().chain([GAP_SIGN, " "]);
                    out.extend(sign.map(|s| DChar::plain(s.into(), 1.0)));
                }
                before = t;
            }
            out.push(d);
        }
        out
    };
    for more in [1, 2, 4].into_iter().filter(|_| !whole) {
        let raw = more * (letters + ROW_SPARE);
        let Some((from, from_t)) = end_from(&c.chars, &c.revisions, revised, raw) else {
            break;
        };
        let shown = draw(from, from_t);
        // (whether a space is missing before the first character of the end is not known there: that one must not be in sight)
        let first = shown.iter().position(|d| d.mark.is_none());
        if first.is_some_and(|first| first + letters < shown.len()) {
            return shown;
        }
    }
    draw(0, f64::NEG_INFINITY)
}

/// Rows sorted by frequency; channels closed more than [`TABLE_KEEP_S`] ago, or at a tone that the radio was tuned away from, are left out, unless `keep_closed` (over an IQ file the
/// table stays what the playback made: a station is picked from it also after the whole file was played).
/// A row has its last `letters` characters, at most [`TABLE_CHARS`]. `age` tells how old a moment of the stream is.
pub fn table_rows(
    channels: &[ChannelView],
    age: &dyn Fn(f64) -> f64,
    policy: &Policy,
    revised: bool,
    keep_closed: bool,
    own: &str,
    letters: usize,
) -> Vec<TableRow> {
    let mut rows: Vec<TableRow> = channels
        .iter()
        .filter(|c| {
            // the radio was tuned away from it: it is not heard, and the cards leave it out as well
            let out = c.tuned_out
                || c.moved_hz != 0.0 && !TUNE_BAND_HZ.contains(&(c.freq_hz + c.moved_hz));
            let recent = c.closed_at_s.is_none_or(|t| age(t) <= TABLE_KEEP_S);
            keep_closed || !c.closed || recent && !out
        })
        .map(|c| {
            let letters = letters.min(TABLE_CHARS);
            let shown = row_chars(c, revised, letters, false);
            let from = shown.len().saturating_sub(letters);
            TableRow {
                id: c.id,
                freq_hz: c.freq_hz + c.moved_hz,
                wpm: c.wpm,
                spans: table_spans(
                    &shown[from..],
                    &c.revisions,
                    policy,
                    own,
                    from > 0 && shown[from - 1].text != " ",
                    c.unfinished(),
                ),
            }
        })
        .collect();
    rows.sort_by(|a, b| a.freq_hz.total_cmp(&b.freq_hz));
    rows
}

/// Size of the runner-up character relative to the text.
pub const SUP_SCALE: f32 = 0.55;

/// The colour of a span: a warning has the one colour of the zone warning, as on the card and on the page (L8-b18); **confidence comes first** (a doubtful character is
/// dim whatever the word is, so colour never pretends to certainty); then callsigns and
/// procedural words get their own colours.
pub fn span_color(s: &Span, theme: &Theme) -> egui::Color32 {
    if s.warning {
        theme.zone_warn
    } else if s.gone {
        theme.text_faint
    } else if s.alarm == Some(OwnCallKind::Exact) {
        // the alarm shows even on doubtful characters: it is the point of the alarm
        theme.mycall_fg
    } else if s.unsettled && s.kind != WordKind::Call {
        // not settled yet (T48.5): dimmed; the same colour as a dimmed transmission, and as there a callsign keeps its colour
        theme.text_dimmed
    } else if s.low_confidence {
        theme.text_dim
    } else {
        match s.kind {
            WordKind::Call => theme.call,
            WordKind::Proc => theme.proc_word,
            _ => theme.text,
        }
    }
}

/// How far the ground of a callsign reaches beyond the box of its letters, points: it ends inside it. The line under a letter lies on the border of two
/// lines of text or a pixel below it (the base line is rounded to whole pixels), and the ground of a callsign on the lower one is painted after it: a
/// ground that reached the line would hide it. One point is not enough at some sizes, 20 pt among them.
const GROUND_REACH: f32 = -1.5;

/// The format of one span (T23.2, the page's marks in `web/style.css`): a doubtful character is italic (the second carrier
/// beside its colour); a finished callsign stands on the callsign ground, also under its doubtful characters; the own
/// callsign in full has its own ground and colour; a partial or near one is underlined in its colour, 2.5 px; a changed
/// character is underlined in the warning colour, 1.5 px; a runner-up in the alternative colour, 1 px. A span of spaces
/// alone never carries a mark.
pub fn span_format(s: &Span, size: f32, theme: &Theme) -> egui::TextFormat {
    let blank = s.text.chars().all(char::is_whitespace);
    let exact = s.alarm == Some(OwnCallKind::Exact);
    let background = if blank {
        egui::Color32::TRANSPARENT
    } else if exact {
        theme.mycall_bg
    } else if s.kind == WordKind::Call && !s.warning {
        theme.call_bg
    } else {
        egui::Color32::TRANSPARENT
    };
    let underline = if blank {
        egui::Stroke::NONE
    } else if exact {
        egui::Stroke::new(1.5, theme.mycall_fg)
    } else if s.alarm.is_some() {
        egui::Stroke::new(2.5, theme.mycall_fg)
    } else if s.changed {
        egui::Stroke::new(1.5, theme.warn)
    } else if s.alt_mark.is_some() {
        egui::Stroke::new(1.0, theme.alt)
    } else {
        egui::Stroke::NONE
    };
    egui::TextFormat {
        font_id: egui::FontId::monospace(size),
        color: span_color(s, theme),
        background,
        expand_bg: if background == egui::Color32::TRANSPARENT {
            0.0
        } else {
            GROUND_REACH
        },
        italics: s.low_confidence && !blank,
        underline,
        ..Default::default()
    }
}

/// The lines of the tooltips of `spans`, each once: every piece of a corrected callsign carries the tooltip of the whole correction, and that of a
/// second opinion begins with what it is.
pub fn hover_lines(spans: &[Span]) -> Vec<&str> {
    let mut out: Vec<&str> = Vec::new();
    for line in spans
        .iter()
        .filter_map(|s| s.hover.as_deref())
        .flat_map(str::lines)
    {
        if !out.contains(&line) {
            out.push(line);
        }
    }
    out
}

/// Builds a selectable, colour-coded text job from spans.
pub fn layout_job(spans: &[Span], size: f32, theme: &Theme) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    for s in spans {
        if s.sup {
            // the runner-up: a small raised character in the alternative colour
            job.append(
                &s.text,
                0.0,
                egui::TextFormat {
                    font_id: egui::FontId::monospace(size * SUP_SCALE),
                    color: theme.alt,
                    valign: egui::Align::TOP,
                    ..Default::default()
                },
            );
            continue;
        }
        job.append(&s.text, 0.0, span_format(s, size, theme));
    }
    job
}

/// Like [`display_spans`], with every finished word classified. A word is finished when a
/// space follows it, or at the end when `last_complete` is true; an unfinished word keeps the
/// plain look, so colours do not jump while a word is still being sent. Spans never join
/// across words.
pub fn classified_spans(
    chars: &[DChar],
    revs: &[AppliedRevision],
    policy: &Policy,
    last_complete: bool,
) -> Vec<Span> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let separator = |c: &DChar| c.text == " " || c.mark.is_some() || c.gone().is_some();
        if separator(&chars[i]) {
            out.extend(display_spans(&chars[i..=i], revs, policy));
            i += 1;
            continue;
        }
        let mut j = i;
        while j < chars.len() && !separator(&chars[j]) {
            j += 1;
        }
        let word: String = chars[i..j].iter().map(|c| c.text.as_str()).collect();
        let complete = j < chars.len() || last_complete;
        // a callsign only if a known digit and a known letter remain once the doubtful
        // characters are masked: the same rule as the chips and the web page
        let kind = if complete {
            let masked = mask_low_confidence(
                chars[i..j].iter().map(|c| (c.text.as_str(), c.confidence)),
                CALL_MIN_CONF,
            );
            match classify_masked(&word, &masked) {
                // read while the band went by: it names nobody
                WordKind::Call if chars[i..j].iter().any(|c| c.turned) => WordKind::Plain,
                kind => kind,
            }
        } else {
            WordKind::Plain
        };
        // the small raised runner-up only in callsigns, numbers, reports and words still being
        // sent: in plain text the sentence is context enough and dense indices hurt reading
        let inline = policy.alt.mode == AltMode::Inline
            && (!complete || matches!(kind, WordKind::Call | WordKind::Number | WordKind::Report));
        for mut sp in display_spans(&chars[i..j], revs, policy) {
            sp.kind = kind;
            if kind == WordKind::Call {
                sp.call = Some(word.clone());
            }
            let sup = (inline && sp.alt_mark.is_some()).then(|| Span {
                text: sp
                    .alt_mark
                    .as_ref()
                    .map(|m| m.text.clone())
                    .unwrap_or_default(),
                low_confidence: false,
                changed: false,
                hover: None,
                warning: false,
                kind: sp.kind,
                call: sp.call.clone(),
                alarm: None,
                alt_mark: None,
                sup: true,
                gone: false,
                unsettled: false,
            });
            out.push(sp);
            out.extend(sup);
        }
        i = j;
    }
    out
}

/// The end of a text for a row of a table of signals ("Many" and "Band"): the callsigns stand out by the rule of the transcript
/// ([`classified_spans`]), the operator's own (`own`) in its own look, and no other word has a colour. A word that is still being sent (`open`) is
/// plain, and so is the first one when the text begins inside it or may do so (`cut`): it can be the rest of a word.
pub fn table_spans(
    chars: &[DChar],
    revs: &[AppliedRevision],
    policy: &Policy,
    own: &str,
    cut: bool,
    open: bool,
) -> Vec<Span> {
    let own = own.trim();
    let first = if cut {
        chars
            .iter()
            .position(|c| c.text == " ")
            .unwrap_or(chars.len())
    } else {
        0
    };
    let mut out = display_spans(&chars[..first], revs, policy);
    for mut s in classified_spans(&chars[first..], revs, policy, !open) {
        // (a row has no small raised characters)
        if s.sup {
            continue;
        }
        if s.kind != WordKind::Call {
            s.kind = WordKind::Plain;
        } else if s
            .call
            .as_deref()
            .is_some_and(|c| c.eq_ignore_ascii_case(own))
        {
            s.alarm = Some(OwnCallKind::Exact);
        }
        out.push(s);
    }
    out
}

/// A piece of a paragraph as drawn: runs without anything to point at share one text job;
/// a callsign and a revised or marked span each get a label of their own.
#[derive(Clone, Debug, PartialEq)]
pub enum Segment {
    /// Spans drawn as one text job.
    Job(Vec<Span>),
    /// One span with a tooltip (a revised fragment or a zone marker).
    Hovered(Span),
    /// The spans of one callsign (clickable).
    Call(String, Vec<Span>),
}

impl Segment {
    /// Whether its text begins (`start`) or ends with a space.
    pub fn has_space(&self, start: bool) -> bool {
        let spans = match self {
            Segment::Job(v) | Segment::Call(_, v) => v.as_slice(),
            Segment::Hovered(s) => std::slice::from_ref(s),
        };
        let mut texts = spans
            .iter()
            .map(|s| s.text.as_str())
            .filter(|t| !t.is_empty());
        if start {
            texts.next().is_some_and(|t| t.starts_with(' '))
        } else {
            texts.next_back().is_some_and(|t| t.ends_with(' '))
        }
    }
}

/// Groups spans into segments.
#[cfg(test)]
pub fn segments(spans: &[Span]) -> Vec<Segment> {
    segments_marked(spans, false)
}

/// Like [`segments`]; with `mark_boundary` the first word of the first dimmed (unsettled) text of the paragraph is a segment of
/// its own, so that the thin line before it (T48.5) is drawn at the left edge of a label that holds that word only. The text is
/// the same.
pub fn segments_marked(spans: &[Span], mark_boundary: bool) -> Vec<Segment> {
    let mut out: Vec<Segment> = Vec::new();
    let mut found = !mark_boundary;
    // the next plain span starts a segment of its own (the word of the boundary stays alone in its label)
    let mut seal = false;
    for s in spans {
        if !found && s.unsettled && !s.sup && !s.text.trim().is_empty() {
            found = true;
            if s.call.is_none() && s.hover.is_none() {
                // "WORD REST": the word alone first, the rest as the next span
                let lead = s.text.len() - s.text.trim_start().len();
                let word_end = s.text[lead..]
                    .find(char::is_whitespace)
                    .map_or(s.text.len(), |i| lead + i);
                let (head, tail) = s.text.split_at(word_end);
                let mut first = s.clone();
                first.text = head.to_string();
                out.push(Segment::Job(vec![first]));
                if tail.is_empty() {
                    seal = true;
                } else {
                    let mut rest = s.clone();
                    rest.text = tail.to_string();
                    out.push(Segment::Job(vec![rest]));
                }
                continue;
            }
        }
        if let Some(call) = &s.call {
            match out.last_mut() {
                Some(Segment::Call(c, v)) if c == call => v.push(s.clone()),
                _ => out.push(Segment::Call(call.clone(), vec![s.clone()])),
            }
        } else if s.hover.is_some() {
            out.push(Segment::Hovered(s.clone()));
        } else {
            match out.last_mut() {
                Some(Segment::Job(v)) if !seal => v.push(s.clone()),
                _ => out.push(Segment::Job(vec![s.clone()])),
            }
            seal = false;
        }
    }
    out
}

/// The index of the segment that begins with the first dimmed (unsettled) text, as [`segments_marked`] makes it: the place of the
/// thin line that marks where the settled text ends (T48.5). `None` when no segment starts with such text.
pub fn boundary_segment(segs: &[Segment]) -> Option<usize> {
    segs.iter().position(|seg| {
        let first = match seg {
            Segment::Job(v) | Segment::Call(_, v) => v.iter().find(|s| !s.text.is_empty()),
            Segment::Hovered(s) => Some(s).filter(|s| !s.text.is_empty()),
        };
        first.is_some_and(|s| s.unsettled && !s.sup && !s.text.trim().is_empty())
    })
}

/// True when `seg` is only spaces (the gap [`without_row_start_spaces`] splits off) and the row being filled has no
/// room left for it: a space at the end of a full row is not seen, but drawn it would wrap to the next row and start
/// that one with a blank. The caller then does not draw it.
pub fn gap_has_no_room(ui: &egui::Ui, seg: &Segment, size: f32, theme: &Theme) -> bool {
    let Segment::Job(v) = seg else { return false };
    if v.is_empty()
        || !v
            .iter()
            .all(|s| !s.text.is_empty() && s.text.chars().all(|c| c == ' '))
    {
        return false;
    }
    let w = ui.fonts_mut(|f| f.layout_job(layout_job(v, size, theme)).size().x);
    ui.available_size_before_wrap().x + 0.5 < w
}

/// True when the first word of `seg` has no room in the row that is being filled and goes to the next one: the label begins in the full row all the same.
pub fn goes_below(ui: &egui::Ui, seg: &Segment, size: f32, theme: &Theme) -> bool {
    let spans = match seg {
        Segment::Job(v) | Segment::Call(_, v) => v.as_slice(),
        Segment::Hovered(s) => std::slice::from_ref(s),
    };
    let mut job = layout_job(spans, size, theme);
    let width = ui.available_width();
    let room = ui.available_size_before_wrap().x;
    // as the label lays it out (`egui::Label::layout_in_ui`)
    job.wrap.max_width = width;
    if let Some(first) = job.sections.first_mut() {
        first.leading_space = width - room;
    }
    let galley = ui.fonts_mut(|f| f.layout_job(job));
    galley.rows.len() > 1 && galley.rows[0].glyphs.is_empty()
}

/// The segments for drawing: a space that starts a segment (after a callsign, a marked word) is put into a segment
/// of its own before it, so that a line that wraps there does not begin with it. The text is the same.
pub fn without_row_start_spaces(segs: Vec<Segment>) -> Vec<Segment> {
    fn first_span(seg: &mut Segment) -> Option<&mut Span> {
        match seg {
            Segment::Job(v) => v.first_mut(),
            Segment::Hovered(s) => Some(s),
            Segment::Call(..) => None,
        }
    }
    let mut out: Vec<Segment> = Vec::with_capacity(segs.len());
    for (i, mut seg) in segs.into_iter().enumerate() {
        let lead = if i == 0 {
            None
        } else {
            first_span(&mut seg).and_then(|s| {
                let n = s.text.len() - s.text.trim_start_matches(' ').len();
                (n > 0).then(|| {
                    let mut gap = s.clone();
                    gap.text = s.text[..n].to_string();
                    gap.hover = None;
                    gap.call = None;
                    s.text = s.text[n..].to_string();
                    gap
                })
            })
        };
        if let Some(gap) = lead {
            out.push(Segment::Job(vec![gap]));
        }
        // a segment that was only spaces is now empty: it is not drawn
        let empty = match &seg {
            Segment::Job(v) => v.iter().all(|s| s.text.is_empty()),
            Segment::Hovered(s) => s.text.is_empty(),
            Segment::Call(..) => false,
        };
        if !empty {
            out.push(seg);
        }
    }
    out
}

/// "Germany · CQ zone 14" for a callsign, from the country file.
pub fn call_place(table: &cw_lang::cty::CtyTable, call: &str) -> Option<String> {
    let m = table.lookup(call)?;
    let zones: Vec<String> = m.entity.zones.iter().map(u8::to_string).collect();
    Some(fill(txt().call_place, &[&m.entity.name, &zones.join(", ")]))
}

/// Text size of the multi-signal table for a given decoded-text size: 70%, not below 12 pt.
pub fn table_text_size(size: f32) -> f32 {
    (size * 0.7).max(12.0)
}

/// Draws the content of the last cell of a striped table in a cell stretched to the right edge `right` of the panel, so that the stripes
/// of the rows run to the edge and do not end where the text does (U21). The grid takes the widths of its columns from what the
/// widgets of their cells allocate, so the cell is a scope whose own width is the whole: a cell already wider stays as it is.
pub fn fill_cell<R>(ui: &mut egui::Ui, right: f32, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let width = fill_width(ui.cursor().left(), right);
    ui.scope(|ui| {
        ui.set_min_width(width);
        add(ui)
    })
    .inner
}

/// The least width of a cell that starts at `left` so that it reaches `right` (never negative).
pub fn fill_width(left: f32, right: f32) -> f32 {
    (right - left).max(0.0)
}

/// The least height at which the multi-signal table starts above the text of the picked signal, points.
const TABLE_MIN_H: f32 = 180.0;

/// The place of the multi-signal table: all that is left of the panel when it is `alone`, otherwise a panel above the text of the picked signal, at first
/// half of the place, that the operator drags to another height.
pub fn table_place<R>(ui: &mut egui::Ui, alone: bool, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    if alone {
        return add(ui);
    }
    egui::Panel::top("table")
        .resizable(true)
        .default_size((ui.available_height() * 0.5).max(TABLE_MIN_H))
        .show(ui, add)
        .inner
}

/// The palette of the row `i` (from 0, under the row of the names) of a striped table: every other row has the darker or lighter ground of a stripe.
pub(crate) fn stripe_theme<'a>(i: usize, plain: &'a Theme, on_stripe: &'a Theme) -> &'a Theme {
    if i.is_multiple_of(2) {
        on_stripe
    } else {
        plain
    }
}

/// The text of a signal in a row of a table ("Many" and "Band"): its end, whose newest letters are always whole on the screen, in the place that is left
/// up to `right`; what does not fit is left out at its beginning, at a border between two words. The second value is the text that is shown, the third tells whether something is left out.
pub(crate) fn tail_cell(
    ui: &mut egui::Ui,
    right: f32,
    spans: &[Span],
    size: f32,
    theme: &Theme,
) -> (egui::Response, Vec<Span>, bool) {
    let font = egui::FontId::monospace(size);
    let width = fill_width(ui.cursor().left(), right);
    let measure = |spans: &[Span]| {
        let chars = spans.iter().flat_map(|s| s.text.chars());
        ui.fonts_mut(|f| chars.map(|c| f.glyph_width(&font, c)).sum())
    };
    let mut shown = crate::compact::fit_tail(spans, width, size, measure);
    let count = |spans: &[Span]| -> usize { spans.iter().map(|s| s.text.chars().count()).sum() };
    // ("…" stands for the letters of one word that is wider than the row)
    let dots = |spans: &[Span]| spans.first().is_some_and(|s| s.text.starts_with('…'));
    let cut = count(&shown) < count(spans) || dots(&shown) && !dots(spans);
    // the rows start under one another: no space in front of the first word that is left
    while let Some(first) = shown.first_mut() {
        first.text = first.text.trim_start().to_string();
        if !first.text.is_empty() {
            break;
        }
        shown.remove(0);
    }
    let job = layout_job(&shown, size, theme);
    let label = egui::Label::new(job)
        .selectable(true)
        .wrap_mode(egui::TextWrapMode::Extend);
    (ui.add(label), shown, cut)
}

#[allow(clippy::too_many_arguments)]
/// Draws the multi-signal table: frequency, speed, last characters.
pub fn show_table(
    ui: &mut egui::Ui,
    channels: &[ChannelView],
    age: &dyn Fn(f64) -> f64,
    policy: &Policy,
    revised: bool,
    theme: &Theme,
    size: f32,
    selected: Option<u32>,
    iq: Option<IqTable>,
    own: &str,
) -> Option<u32> {
    let size = table_text_size(size);
    let mut clicked = None;
    // the stripes run to the right edge of the panel (U21)
    let right = ui.max_rect().right() - ui.spacing().scroll.allocated_width();
    // only the letters that can be in sight, and a word more: they are made and coloured for every row of every picture
    let letters = crate::compact::chars_that_fit(right - ui.max_rect().left(), size) + ROW_SPARE;
    let rows = table_rows(channels, age, policy, revised, iq.is_some(), own, letters);
    egui::ScrollArea::both()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            egui::Grid::new("signals").striped(true).show(ui, |ui| {
                // a recording of IQ has radio frequencies: kHz with three decimals (T43.4c), the audio frequencies stay in Hz
                let rf = rows.iter().any(|r| is_radio_freq(r.freq_hz));
                ui.strong(if rf { "kHz" } else { txt().col_hz });
                ui.strong(txt().col_wpm);
                fill_cell(ui, right, |ui| ui.strong(txt().col_text));
                ui.end_row();
                let on_stripe = theme.on_stripe();
                for (i, r) in rows.iter().enumerate() {
                    // only the text column is meant to be copied
                    // the row of the track that is listened to has the colour of its trace and a marker
                    let heard = iq
                        .and_then(|t| t.listened_rf_hz)
                        .is_some_and(|rf| (rf - r.freq_hz).abs() < 0.5);
                    let mut hz = egui::RichText::new(format!(
                        "{}{}",
                        if heard { "\u{25b6} " } else { "" },
                        freq_cell(r.freq_hz)
                    ))
                    .monospace();
                    if heard {
                        hz = hz.color(crate::wide_wf_ui::LISTEN_COLOUR).strong();
                    } else if selected == Some(r.id) {
                        hz = hz.color(theme.call).strong();
                    }
                    let cell = ui
                        .add(
                            egui::Label::new(hz)
                                .selectable(false)
                                // focusable: Tab and the arrows reach the cell and Enter picks the signal
                                .sense(egui::Sense::click()),
                        )
                        .on_hover_text(if iq.is_some() {
                            txt().row_tip_iq
                        } else {
                            txt().row_tip
                        })
                        .on_hover_cursor(egui::CursorIcon::PointingHand);
                    if cell.clicked() {
                        clicked = Some(r.id);
                    }
                    let wpm = r.wpm.map_or("--".to_string(), |w| format!("{w:.0}"));
                    ui.add(
                        egui::Label::new(egui::RichText::new(wpm).monospace()).selectable(false),
                    );
                    let theme = stripe_theme(i, theme, &on_stripe);
                    let (cell, shown, cut) =
                        fill_cell(ui, right, |ui| tail_cell(ui, right, &r.spans, size, theme));
                    // the whole text of a row that does not fit, as in the table of the band mode
                    let cell = if cut {
                        cell.on_hover_ui(|ui| {
                            let of = channels.iter().find(|c| c.id == r.id);
                            let of = of.map_or(&[][..], std::slice::from_ref);
                            let keep = iq.is_some();
                            let all = table_rows(of, age, policy, revised, keep, own, TABLE_CHARS);
                            let spans = all.iter().flat_map(|r| &r.spans);
                            ui.label(spans.map(|s| s.text.as_str()).collect::<String>());
                        })
                    } else {
                        cell
                    };
                    // (only of the letters that are there: a long weak text would give a tooltip as high as the window)
                    let tips = hover_lines(&shown);
                    if !tips.is_empty() {
                        cell.on_hover_text(format!(
                            "{}\n{}",
                            txt().revised_fragment,
                            tips.join("\n")
                        ));
                    }
                    ui.end_row();
                }
            });
        });
    clicked
}

#[cfg(test)]
mod tests {
    use crate::revision::display_chars_marked;
    #[test]
    fn a_radio_frequency_is_shown_in_khz_with_a_tenth_and_an_audio_tone_in_hz() {
        assert_eq!(freq_cell(7_028_312.0), crate::iq_file::local("7028.312"));
        assert_eq!(freq_cell(14_050_000.0), crate::iq_file::local("14050.000"));
        assert_eq!(freq_cell(623.4), "623");
        assert!(is_radio_freq(100_000.0) && !is_radio_freq(3_500.0));
    }

    use super::*;

    /// T44.41: in a row the text of after an outage of the receiver does not go on after the text of before; without an outage nothing changes.
    #[test]
    fn a_row_has_a_sign_where_the_receiver_was_away() {
        for (text, before) in [
            ("CQ DE SP9DX ", 8),
            ("CQ DE SP9DX ", 5),
            ("CQ DE", 5),
            ("CQ DE", 0),
        ] {
            let mut c = view(1, 700.0, &[]);
            let token = |ch: char| match ch {
                ' ' => cw_core::token::SPACE,
                ch => cw_core::token::encode(&ch.to_string()).unwrap()[0],
            };
            for (i, ch) in text.chars().enumerate() {
                let t = i as f64 + if i < before { 0.0 } else { 100.0 };
                c.chars.push(crate::state::tests::ch(token(ch), t));
            }
            let row = |c: &ChannelView| -> String {
                row_chars(c, true, 40, true)
                    .iter()
                    .map(|d| d.text.as_str())
                    .collect()
            };
            assert_eq!(row(&c), text);
            c.gaps = vec![50.0, 60.0];
            let want = match (text.len(), before) {
                (12, 8) => "CQ DE SP … 9DX ",
                (12, 5) => "CQ DE … SP9DX ",
                _ => text, // nothing before it, or nothing yet after it
            };
            // (a space that was sent after the return stands before the sign)
            assert_eq!(row(&c), want);
        }
    }

    #[test]
    fn the_table_shows_every_signal_while_none_is_picked() {
        // the table had 180 points whatever was below it: the fifth signal was out of sight in an empty window
        let height = |alone: bool| {
            let ctx = egui::Context::default();
            let mut h = 0.0;
            for _ in 0..2 {
                let mut out = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(700.0, 500.0),
                        )),
                        ..Default::default()
                    },
                    |ui| {
                        h = table_place(ui, alone, |ui| {
                            let h = ui.available_height();
                            ui.allocate_space(ui.available_size());
                            h
                        });
                    },
                );
                out.textures_delta.clear();
            }
            h
        };
        assert!(height(true) > 480.0, "{}", height(true));
        let above = height(false);
        assert!((230.0..=260.0).contains(&above), "{above}");
    }

    /// T67.50c, c1: the newest letters are whole on the screen at every width, the text takes the width that is there, and what does not fit is left out at
    /// its beginning, at a border between two words.
    #[test]
    fn the_end_of_a_row_is_on_the_screen_at_every_width() {
        let words = ["CQ", "TEST", "DL1ABC", "5NN", "TU", "OK1ABC/P", "K"];
        let text: Vec<&str> = words.iter().copied().cycle().take(70).collect();
        let text = text.join(" ");
        for iq in [false, true] {
            let mut c = view(1, 600.0, &cw_core::token::encode(&text).unwrap());
            if iq {
                c.freq_hz = 7_010_000.0;
            }
            let short = view(2, 900.0, &cw_core::token::encode("CQ DE S52AB").unwrap());
            let channels = [c, short];
            for width in [600.0f32, 800.0, 1024.0, 1366.0, 1920.0] {
                for size in [13.0, 18.0, 24.0] {
                    let ctx = egui::Context::default();
                    crate::glyphs::install(&ctx);
                    let mut got = Vec::new();
                    for _ in 0..3 {
                        let input = egui::RawInput {
                            screen_rect: Some(egui::Rect::from_min_size(
                                egui::Pos2::ZERO,
                                egui::vec2(width, 300.0),
                            )),
                            ..Default::default()
                        };
                        let table = iq.then_some(IqTable {
                            listened_rf_hz: None,
                        });
                        let mut out = ctx.run_ui(input, |ui| {
                            show_table(
                                ui,
                                &channels,
                                &|t| 1.0 - t,
                                &Policy::default(),
                                false,
                                &Theme::dark(),
                                size,
                                None,
                                table,
                                "",
                            );
                        });
                        out.textures_delta.clear();
                        got = out
                            .shapes
                            .iter()
                            .filter_map(|s| match &s.shape {
                                egui::Shape::Text(t) => Some((
                                    t.galley.text().to_string(),
                                    t.pos.x + t.galley.rect.left(),
                                    t.pos.x + t.galley.rect.right(),
                                )),
                                _ => None,
                            })
                            .collect();
                    }
                    let what = format!("{width} {size} {iq}: {got:?}");
                    let (shown, left, right) = got
                        .iter()
                        .find(|t| t.0.ends_with(&text[text.len() - 12..]))
                        .unwrap_or_else(|| panic!("{what}"));
                    assert!(*right <= width, "{what}");
                    let first = shown.split(' ').next().unwrap();
                    assert!(words.contains(&first), "{what}");
                    // no more is left empty than the longest word and its space
                    let letter = (right - left) / shown.chars().count() as f32;
                    let empty = width - right;
                    let whole = shown.len() == text.len();
                    assert!(whole || empty < 9.0 * letter + 24.0, "{empty} {what}");
                    assert!(got.iter().any(|t| t.0 == "CQ DE S52AB"), "{what}");
                }
            }
        }
    }

    /// A row made of the end of a text is letter for letter that of the whole text: random texts with letters of one time, revisions that add, remove and
    /// replace letters, lie over one another, take whole texts away and come out of order, ends of words, zone marks and a dimmed end.
    #[test]
    fn a_row_made_of_the_end_of_the_text_is_that_of_the_whole_text() {
        use cw_core::token::SPACE;
        let (mut cut, mut rows) = (0, 0);
        for seed in 0..400u64 {
            let mut rng = cw_core::rng::Rng::from_seed(seed);
            let mut token = {
                let mut rng = rng.fork(1);
                move || match rng.bool(0.2) {
                    true => SPACE,
                    false => rng.int_range(2, 37) as u8,
                }
            };
            let n = rng.int_range(20, 700) as usize;
            let tokens: Vec<u8> = (0..n).map(|_| token()).collect();
            let mut c = view(1, 600.0, &tokens);
            let mut t = 0.0;
            for ch in &mut c.chars {
                ch.time_s = t;
                ch.confidence = rng.range(0.2, 1.0) as f32;
                // (the space of a pause may have the time of the letter after it)
                t += if rng.bool(0.1) {
                    0.0
                } else {
                    rng.range(0.01, 0.4)
                };
            }
            let longest = [3, 12, 90][seed as usize % 3];
            for _ in 0..rng.int_range(0, n as i64 / 6) {
                let from = rng.int_range(0, n as i64 - 1) as usize;
                let to = (from + rng.int_range(0, longest) as usize).min(n - 1);
                if rng.bool(0.15) {
                    let end = AppliedRevision::word_end(c.chars[to].time_s);
                    c.revisions.push(end);
                    continue;
                }
                let raw_tokens: Vec<u8> = tokens[from..=to].to_vec();
                let mut ctx_tokens = Vec::new();
                if !rng.bool(0.25) {
                    for &k in &raw_tokens {
                        match rng.int_range(0, 9) {
                            0 => {}
                            1 => ctx_tokens.push(token()),
                            2 => ctx_tokens.extend([token(), k]),
                            3 => ctx_tokens.extend([k, SPACE]),
                            _ => ctx_tokens.push(k),
                        }
                    }
                }
                let mut r = AppliedRevision {
                    t_start: c.chars[from].time_s,
                    t_end: c.chars[to].time_s,
                    raw: cw_core::token::decode(&raw_tokens),
                    raw_tokens,
                    ctx_tokens,
                    second: rng.bool(0.5),
                    ..Default::default()
                };
                if r.place(&c.chars) {
                    c.revisions.push(r);
                }
            }
            for _ in 0..rng.int_range(0, 3) {
                c.zone_marks.push((rng.range(0.0, t), "x".into()));
            }
            c.gaps = (0..rng.int_range(0, 2))
                .map(|_| rng.range(0.0, t))
                .collect();
            c.settled_t = rng.bool(0.5).then(|| rng.range(0.8 * t, t));
            c.word_open = rng.bool(0.5);
            for revised in [true, false] {
                for letters in [1, 7, 30, 90, 200] {
                    let policy = Policy::default();
                    let got = row_chars(&c, revised, letters, false);
                    let all = row_chars(&c, revised, letters, true);
                    rows += 1;
                    cut += usize::from(got.len() < all.len());
                    let end = |v: &[DChar]| v[v.len().saturating_sub(letters + 1)..].to_vec();
                    // (of the character before the row only its text counts)
                    let (a, b) = (end(&got), end(&all));
                    assert_eq!(a.len(), b.len(), "{seed} {revised} {letters}");
                    let of = std::slice::from_ref(&c);
                    let row = table_rows(of, &|t| 1.0 - t, &policy, revised, false, "", letters);
                    let from = all.len().saturating_sub(letters);
                    let inside = from > 0 && all[from - 1].text != " ";
                    let revs = &c.revisions;
                    let spans = table_spans(&all[from..], revs, &policy, "", inside, c.word_open);
                    assert_eq!(row[0].spans, spans, "{seed} {revised} {letters}");
                    assert_eq!(a[1..], b[1..], "{seed} {revised} {letters}");
                }
            }
        }
        assert!(cut * 3 > rows, "the end alone was drawn: {cut} of {rows}");
        println!("the end alone was drawn {cut} times of {rows}");
    }

    /// How long one picture of the table takes: 16 channels of 2000 letters at 1366x768, without revisions and with 100 of the second opinion in
    /// each channel (`docs/results/t6746c-pasmo.md`, T67.50c). Run with
    /// `cargo test --release -p cw-app time_of_the_table -- --ignored --nocapture`.
    #[test]
    #[ignore = "a measurement, not a check"]
    fn time_of_the_table() {
        let text = "CQ TEST DL1ABC DL1ABC TEST OK1ABC 5NN 14 R 5NN 15 TU ".repeat(40);
        let tokens = cw_core::token::encode(&text[..2000]).unwrap();
        for (revisions, size) in [(0, 18.0), (0, 24.0), (100, 18.0), (100, 24.0)] {
            let channel = |i: u32| {
                let mut c = view(i, 400.0 + 100.0 * f64::from(i), &tokens);
                for (k, ch) in c.chars.iter_mut().enumerate() {
                    ch.time_s = k as f64 * 0.2;
                }
                for k in 0..revisions {
                    // eight letters and spaces of every twenty, one of them changed
                    let raw = &c.chars[k * 20..k * 20 + 8];
                    let raw_tokens: Vec<u8> = raw.iter().map(|c| c.token).collect();
                    let mut ctx_tokens = raw_tokens.clone();
                    ctx_tokens[3] = 9;
                    let mut r = AppliedRevision {
                        t_start: raw[0].time_s,
                        t_end: raw[7].time_s,
                        raw: cw_core::token::decode(&raw_tokens),
                        raw_tokens,
                        ctx_tokens,
                        second: true,
                        ..Default::default()
                    };
                    assert!(r.place(&c.chars));
                    c.revisions.push(r);
                }
                c
            };
            let channels: Vec<ChannelView> = (0..16).map(channel).collect();
            let ctx = egui::Context::default();
            crate::glyphs::install(&ctx);
            let mut times = Vec::new();
            for _ in 0..400 {
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1366.0, 768.0),
                    )),
                    ..Default::default()
                };
                let mut out = ctx.run_ui(input, |ui| {
                    let t = std::time::Instant::now();
                    let (policy, theme) = (Policy::default(), Theme::dark());
                    show_table(
                        ui,
                        &channels,
                        &|t| 1.0 - t,
                        &policy,
                        true,
                        &theme,
                        size,
                        None,
                        None,
                        "",
                    );
                    times.push(t.elapsed().as_secs_f64() * 1000.0);
                });
                out.textures_delta.clear();
            }
            times.sort_by(f64::total_cmp);
            let (median, high) = (times[200], times[380]);
            println!(
                "{revisions} revisions, text {size}: median {median:.3} ms, 95 % {high:.3} ms"
            );
        }
    }

    #[test]
    fn a_striped_table_runs_to_the_right_edge_with_its_last_cell_filled() {
        // U21: the stripes end where the grid ends, so the last cell is stretched to the edge of the panel
        assert!((fill_width(120.0, 400.0) - 280.0).abs() < 1e-6);
        assert!(fill_width(500.0, 400.0).abs() < 1e-6, "never negative");
        // the right edge of the stripes: the widest filled rectangle of the grid (the stripes are drawn from the widths of the columns)
        let stripes_right = |fill: bool| {
            let ctx = egui::Context::default();
            let mut right = 0.0f32;
            for _ in 0..3 {
                let mut out = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(400.0, 200.0),
                        )),
                        ..Default::default()
                    },
                    |ui| {
                        let edge = ui.max_rect().right();
                        egui::Grid::new("t").striped(true).show(ui, |ui| {
                            for row in 0..3 {
                                ui.label("7028.312");
                                if fill {
                                    fill_cell(ui, edge, |ui| ui.label(format!("CQ TEST {row}")));
                                } else {
                                    ui.label(format!("CQ TEST {row}"));
                                }
                                ui.end_row();
                            }
                        });
                    },
                );
                out.textures_delta.clear();
                right = out
                    .shapes
                    .iter()
                    .filter_map(|s| match &s.shape {
                        egui::Shape::Rect(r) if r.fill != egui::Color32::TRANSPARENT => {
                            Some(r.rect.right())
                        }
                        _ => None,
                    })
                    .fold(0.0, f32::max);
            }
            right
        };
        assert!(stripes_right(false) < 200.0, "{}", stripes_right(false));
        assert!(
            (stripes_right(true) - 400.0).abs() < 10.0,
            "{}",
            stripes_right(true)
        );
    }

    use cw_core::decoder::DecodedChar;
    use cw_core::token::token_str;

    /// Raw characters through the window's path (no revisions, no zone marks).
    fn plain(chars: &[DecodedChar], policy: &Policy) -> Vec<Span> {
        display_spans(&display_chars_marked(chars, &[], false, &[]), &[], policy)
    }

    /// Grey below `threshold`, no `?` replacement.
    fn by_threshold(threshold: f32) -> Policy {
        Policy {
            uncertain_below: threshold,
            unreadable_below: None,
            ..Policy::default()
        }
    }

    #[test]
    fn the_setting_and_the_constant_agree_and_a_changed_setting_changes_the_view() {
        // the default of the setting is the constant: nothing stays on 0.6 by accident
        let s = crate::settings::Settings::default();
        assert!((s.uncertain_below - LOW_CONFIDENCE).abs() < 1e-9);
        assert!((Policy::default().uncertain_below - s.uncertain_below).abs() < 1e-9);
        // the policy of the window is built from the setting: a character of 0.5 is grey at 0.6
        // and plain at 0.45 (the "gentle" preset)
        let mut gentle = s.clone();
        gentle.set_marking(crate::settings::MarkingChoice::Soft);
        let policy = |s: &crate::settings::Settings| Policy {
            uncertain_below: s.uncertain_below,
            unreadable_below: s.show_unreadable.then_some(s.unreadable_below),
            alt: s.alt_policy(),
        };
        let a = cw_core::token::encode("A").unwrap()[0];
        let chars = [DecodedChar::new(a, 0.0, 0.5)];
        assert!(plain(&chars, &policy(&s))[0].low_confidence);
        assert!(!plain(&chars, &policy(&gentle))[0].low_confidence);
    }

    /// One channel through the window's path (as in [`table_rows`], without the length limit).
    fn channel(c: &ChannelView, policy: &Policy, revised: bool) -> Vec<Span> {
        let shown = display_chars_marked(&c.chars, &c.revisions, revised, &c.zone_marks);
        display_spans(&shown, &c.revisions, policy)
    }

    /// T67.50a, a2: the table of "Many" marks the callsigns by the rule of the table of "Band": the operator's own in its own look, nothing that
    /// is still being sent and not the rest of a word that the row cuts.
    #[test]
    fn a_row_of_the_table_marks_whole_callsigns_and_the_own_one() {
        let chars = |t: &str| -> Vec<DChar> {
            t.chars()
                .map(|c| DChar::plain(c.to_string(), 0.95))
                .collect()
        };
        let marks = |t: &str, cut: bool, open: bool| -> Vec<(String, bool)> {
            let spans = table_spans(&chars(t), &[], &Policy::default(), " sp9xyz", cut, open);
            let all: String = spans.iter().map(|s| s.text.as_str()).collect();
            assert_eq!(all, t, "the text is the same");
            spans
                .into_iter()
                .filter(|s| s.kind != WordKind::Plain)
                .map(|s| (s.text, s.alarm.is_some()))
                .collect()
        };
        let call = |t: &str| (t.to_string(), false);
        let own = ("SP9XYZ".to_string(), true);
        assert_eq!(
            marks("SP9XYZ DE G4ABC K DL1ABC", false, true),
            [own.clone(), call("G4ABC")]
        );
        assert_eq!(
            marks("K1ABC SP9XYZ DE DL1ABC", true, false),
            [own, call("DL1ABC")]
        );
        assert!(marks("K1ABC", true, false).is_empty());
        // a doubtful callsign is none, as in the transcript
        let mut doubtful = chars("G4ABC K");
        doubtful[1].confidence = 0.4;
        let spans = table_spans(&doubtful, &[], &Policy::default(), "", false, false);
        assert!(spans.iter().all(|s| s.kind == WordKind::Plain));
        // the rows are made by it: one that starts inside a callsign, and one whose last word is still being sent
        let row = |text: &str, open: bool| {
            let mut c = view(1, 600.0, &cw_core::token::encode(text).unwrap());
            c.word_open = open;
            c
        };
        let calls = |c: ChannelView| -> Vec<String> {
            table_rows(
                &[c],
                &|t| 1.0 - t,
                &Policy::default(),
                false,
                false,
                "SP9XYZ",
                TABLE_CHARS,
            )
            .remove(0)
            .spans
            .into_iter()
            .filter(|s| s.kind == WordKind::Call)
            .map(|s| s.text)
            .collect()
        };
        let long = format!("SP9ABC {}DL1ABC", "K ".repeat((TABLE_CHARS - 12) / 2));
        assert_eq!(long.chars().count(), TABLE_CHARS + 1);
        assert_eq!(calls(row(&long, false)), ["DL1ABC"]);
        assert!(calls(row(&long, true)).is_empty());
    }

    fn alt_char(text: &str, conf: f32, alt: &str, alt_prob: f32) -> DChar {
        DChar {
            text: text.into(),
            confidence: conf,
            rev: None,
            changed: false,
            mark: None,
            alarm: None,
            unsettled: false,
            turned: false,
            begins: false,
            alt: Some((alt.into(), alt_prob)),
            second: None,
        }
    }

    fn policy(mode: AltMode) -> Policy {
        Policy {
            alt: AltPolicy {
                mode,
                min_prob: 0.25,
                max_conf: 0.9,
            },
            ..Policy::default()
        }
    }

    #[test]
    fn a_runner_up_is_marked_by_its_probability_the_confidence_and_the_mode() {
        let c = alt_char("B", 0.58, "6", 0.37);
        let on = AltPolicy {
            mode: AltMode::Hover,
            min_prob: 0.25,
            max_conf: 0.9,
        };
        let m = alt_mark_for(&c, &on).unwrap();
        assert_eq!((m.text.as_str(), m.winner_pct, m.alt_pct), ("6", 58, 37));
        assert!(alt_mark_for(
            &c,
            &AltPolicy {
                mode: AltMode::Off,
                ..on
            }
        )
        .is_none());
        assert!(alt_mark_for(
            &c,
            &AltPolicy {
                min_prob: 0.4,
                ..on
            }
        )
        .is_none());
        assert!(
            alt_mark_for(&alt_char("B", 0.95, "6", 0.37), &on).is_none(),
            "too sure"
        );
        // a character the context changed or revised has no runner-up shown (rule 5)
        let mut changed = alt_char("B", 0.58, "6", 0.37);
        changed.changed = true;
        assert!(alt_mark_for(&changed, &on).is_none());
        let mut revised = alt_char("B", 0.58, "6", 0.37);
        revised.rev = Some(0);
        assert!(alt_mark_for(&revised, &on).is_none());
        let mut none = alt_char("B", 0.58, "6", 0.37);
        none.alt = None;
        assert!(alt_mark_for(&none, &on).is_none());
    }

    fn word(text: &str, with_alt_at: usize, alt: &str) -> Vec<DChar> {
        text.chars()
            .enumerate()
            .map(|(i, c)| {
                if i == with_alt_at {
                    alt_char(&c.to_string(), 0.58, alt, 0.37)
                } else {
                    let mut d = alt_char(&c.to_string(), 0.99, "", 0.0);
                    d.alt = None;
                    d
                }
            })
            .collect()
    }

    #[test]
    fn the_hover_mode_gives_an_underlined_span_with_a_tooltip() {
        let spans = classified_spans(&word("SP9ABC ", 4, "6"), &[], &policy(AltMode::Hover), true);
        let s = spans.iter().find(|s| s.alt_mark.is_some()).unwrap();
        assert_eq!(s.text, "B");
        assert_eq!(s.hover.as_deref(), Some("B 58% · 6 37%"));
        assert!(
            spans.iter().all(|s| !s.sup),
            "no raised character in the hover mode"
        );
    }

    #[test]
    fn the_inline_mode_adds_a_raised_character_for_callsigns_numbers_and_reports() {
        let theme = Theme::dark();
        let spans = classified_spans(
            &word("SP9ABC ", 4, "6"),
            &[],
            &policy(AltMode::Inline),
            true,
        );
        let texts: Vec<&str> = spans.iter().map(|s| s.text.as_str()).collect();
        let at = texts.iter().position(|t| *t == "B").unwrap();
        assert_eq!(texts[at + 1], "6");
        assert!(spans[at + 1].sup && spans[at + 1].alt_mark.is_none());
        assert_eq!(
            spans[at + 1].call.as_deref(),
            Some("SP9ABC"),
            "stays inside the callsign"
        );
        // two sections of the job: the character and the small raised one
        let job = layout_job(&spans[at..=at + 1], 20.0, &theme);
        assert_eq!(job.sections.len(), 2);
        let (main, sup) = (&job.sections[0].format, &job.sections[1].format);
        assert!((main.font_id.size - 20.0).abs() < 1e-6);
        assert!((sup.font_id.size - 20.0 * SUP_SCALE).abs() < 1e-6);
        assert_eq!(sup.color, theme.alt);
        assert_eq!(sup.valign, egui::Align::TOP);
        // numbers and reports too
        for w in ["15 ", "5NN "] {
            let sp = classified_spans(&word(w, 0, "T"), &[], &policy(AltMode::Inline), true);
            assert!(sp.iter().any(|s| s.sup), "{w}");
        }
    }

    #[test]
    fn plain_and_procedural_words_get_the_hover_only_and_unfinished_words_the_inline() {
        for w in ["HANS ", "CQ ", "TU "] {
            let sp = classified_spans(&word(w, 1, "X"), &[], &policy(AltMode::Inline), true);
            assert!(sp.iter().all(|s| !s.sup), "{w}: {sp:?}");
            assert!(
                sp.iter().any(|s| s.alt_mark.is_some()),
                "{w}: still marked for the tooltip"
            );
        }
        // a word still being sent: no kind yet, the raised character is shown
        let sp = classified_spans(&word("SP9AB", 4, "6"), &[], &policy(AltMode::Inline), false);
        assert!(sp.iter().any(|s| s.sup));
    }

    #[test]
    fn the_off_mode_changes_nothing() {
        let plain = classified_spans(&word("SP9ABC ", 4, "6"), &[], &policy(AltMode::Off), true);
        assert!(plain
            .iter()
            .all(|s| s.alt_mark.is_none() && !s.sup && s.hover.is_none()));
        assert_eq!(
            plain.iter().map(|s| s.text.as_str()).collect::<String>(),
            "SP9ABC "
        );
    }

    fn dchars(text: &str, conf: f32) -> Vec<DChar> {
        text.chars()
            .map(|c| DChar {
                text: c.to_string(),
                confidence: conf,
                rev: None,
                changed: false,
                mark: None,
                alarm: None,
                unsettled: false,
                turned: false,
                begins: false,
                alt: None,
                second: None,
            })
            .collect()
    }

    fn kinds(text: &str, complete: bool) -> Vec<(String, WordKind)> {
        classified_spans(&dchars(text, 1.0), &[], &Policy::default(), complete)
            .into_iter()
            .map(|s| (s.text, s.kind))
            .collect()
    }

    #[test]
    fn finished_words_get_their_kind_and_spaces_stay_plain() {
        let k = kinds("CQ DE SP9XYZ 5NN 1TT E ", true);
        let by = |w: &str| k.iter().find(|(t, _)| t == w).map(|(_, k)| *k);
        assert_eq!(by("CQ"), Some(WordKind::Proc));
        assert_eq!(by("DE"), Some(WordKind::Proc));
        assert_eq!(by("SP9XYZ"), Some(WordKind::Call));
        assert_eq!(by("5NN"), Some(WordKind::Report));
        assert_eq!(by("1TT"), Some(WordKind::Number));
        assert_eq!(by("E"), Some(WordKind::Plain));
        assert!(k
            .iter()
            .filter(|(t, _)| t == " ")
            .all(|(_, k)| *k == WordKind::Plain));
    }

    #[test]
    fn an_unfinished_word_has_no_colour_yet() {
        let k = kinds("CQ SP9XYZ", false);
        assert_eq!(k.last().unwrap(), &("SP9XYZ".to_string(), WordKind::Plain));
        // the first word is finished (a space follows it)
        assert_eq!(k[0], ("CQ".to_string(), WordKind::Proc));
        // the same word, finished, is a callsign
        assert_eq!(kinds("CQ SP9XYZ", true).last().unwrap().1, WordKind::Call);
    }

    #[test]
    fn confidence_wins_over_the_kind_of_the_word() {
        let theme = Theme::dark();
        let sure = classified_spans(&dchars("SP9XYZ ", 1.0), &[], &Policy::default(), true);
        assert_eq!(span_color(&sure[0], &theme), theme.call);
        // a doubtful character inside a callsign: still a callsign, drawn dim
        let mut mixed = dchars("SP9XYZ ", 1.0);
        mixed[5].confidence = 0.4;
        let doubtful = classified_spans(&mixed, &[], &Policy::default(), true);
        let z = doubtful
            .iter()
            .find(|s| s.text.contains('Z'))
            .expect("span of Z");
        assert_eq!(z.kind, WordKind::Call);
        assert_eq!(span_color(z, &theme), theme.text_dim);
        // no known digit or letter left after masking: not a callsign (variant A of R-J.2)
        let guess = classified_spans(&dchars("SP9XYZ ", 0.4), &[], &Policy::default(), true);
        assert!(guess.iter().all(|s| s.kind == WordKind::Plain));
        let mut tu5 = dchars("TU5 ", 1.0);
        tu5[2].confidence = 0.4;
        let tu5 = classified_spans(&tu5, &[], &Policy::default(), true);
        assert!(tu5.iter().all(|s| s.kind != WordKind::Call));
        let proc = classified_spans(&dchars("CQ ", 1.0), &[], &Policy::default(), true);
        assert_eq!(span_color(&proc[0], &theme), theme.proc_word);
        let plain = classified_spans(&dchars("HANS ", 1.0), &[], &Policy::default(), true);
        assert_eq!(span_color(&plain[0], &theme), theme.text);
    }

    #[test]
    fn only_callsigns_and_hovered_spans_get_labels_of_their_own() {
        let spans = classified_spans(
            &dchars("CQ DE SP9XYZ SP9XYZ K", 1.0),
            &[],
            &Policy::default(),
            true,
        );
        let segs = segments(&spans);
        let calls = segs
            .iter()
            .filter(|s| matches!(s, Segment::Call(..)))
            .count();
        assert_eq!(calls, 2, "{segs:?}");
        assert!(matches!(segs[0], Segment::Job(_)));
        assert!(matches!(segs.last().unwrap(), Segment::Job(_)));
        // no callsign, no hover: one job
        let plain = classified_spans(&dchars("CQ DE K", 1.0), &[], &Policy::default(), true);
        assert_eq!(segments(&plain).len(), 1);
    }

    #[test]
    fn a_space_after_a_callsign_never_starts_a_label() {
        let spans = classified_spans(
            &dchars("DE DL1XYZ 599 14 14 K DL1XYZ DE W1AW 599 K", 1.0),
            &[],
            &Policy::default(),
            true,
        );
        let before = segments(&spans);
        let after = without_row_start_spaces(before.clone());
        let text = |segs: &[Segment]| -> String {
            segs.iter()
                .map(|s| match s {
                    Segment::Job(v) | Segment::Call(_, v) => {
                        v.iter().map(|x| x.text.clone()).collect::<String>()
                    }
                    Segment::Hovered(x) => x.text.clone(),
                })
                .collect()
        };
        assert_eq!(text(&before), text(&after), "the text is the same");
        // after a call the space is a label of its own, and the label of the words does not start with it
        let mut found = false;
        for (i, seg) in after.iter().enumerate().skip(1) {
            let first = match seg {
                Segment::Job(v) => v.first().map(|x| x.text.as_str()),
                Segment::Hovered(x) => Some(x.text.as_str()),
                Segment::Call(..) => None,
            };
            if let Some(f) = first {
                let only_spaces = f.chars().all(|c| c == ' ');
                assert!(only_spaces || !f.starts_with(' '), "{i}: {f:?}");
                found |= only_spaces && matches!(after[i - 1], Segment::Call(..));
            }
        }
        assert!(found, "{after:?}");
    }

    #[test]
    fn a_segment_knows_the_spaces_at_its_ends() {
        let of = |texts: &[&str]| -> Vec<Span> {
            let span = |t: &&str| Span {
                text: t.to_string(),
                ..gone_span("E", false)
            };
            texts.iter().map(span).collect()
        };
        let ends = |s: Segment| (s.has_space(true), s.has_space(false));
        // (a span without a text says nothing)
        assert_eq!(ends(Segment::Job(of(&["", " ", "DE", ""]))), (true, false));
        assert_eq!(ends(Segment::Job(of(&["DE", "K "]))), (false, true));
        assert_eq!(ends(Segment::Hovered(of(&[" "]).remove(0))), (true, true));
        assert_eq!(
            ends(Segment::Call("DL1".into(), of(&["DL1"]))),
            (false, false)
        );
        assert_eq!(ends(Segment::Job(Vec::new())), (false, false));
    }

    #[test]
    fn a_callsign_with_mixed_confidence_is_one_clickable_segment() {
        let mut chars = dchars("SP9XYZ ", 1.0);
        chars[3].confidence = 0.2;
        let spans = classified_spans(&chars, &[], &Policy::default(), true);
        let segs = segments(&spans);
        match &segs[0] {
            Segment::Call(c, v) => {
                assert_eq!(c, "SP9XYZ");
                assert!(v.len() >= 2, "split by confidence, joined by the call");
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn country_and_zone_of_a_callsign_come_from_the_table() {
        let table = cw_lang::cty::CtyTable::parse(
            "Poland:                   15:  28:  EU:   52.00:   -20.00:    -1.0:  SP:\n    SP,HF,SO,SQ,3Z;\n",
        )
        .unwrap();
        let tip = call_place(&table, "SP9XYZ").unwrap();
        assert!(tip.contains("Poland") && tip.contains("15"), "{tip}");
        assert_eq!(call_place(&table, "ZZ9ZZZ"), None);
    }

    #[test]
    fn table_text_is_smaller_but_never_below_twelve() {
        assert!((table_text_size(20.0) - 14.0).abs() < 1e-6);
        assert!((table_text_size(12.0) - 12.0).abs() < 1e-6);
        assert!((table_text_size(48.0) - 33.6).abs() < 1e-4);
    }

    fn ch(token: u8, confidence: f32) -> DecodedChar {
        DecodedChar::new(token, 0.0, confidence)
    }

    fn view(id: u32, freq: f64, tokens: &[u8]) -> ChannelView {
        ChannelView {
            zone_marks: Vec::new(),
            gaps: Vec::new(),
            id,
            freq_hz: freq,
            wpm: Some(20.0),
            measured: true,
            stamp: None,
            chars: tokens.iter().map(|&t| ch(t, 0.9)).collect(),
            revisions: Vec::new(),
            settled_t: None,
            closed: false,
            closed_at_s: None,
            moved_hz: 0.0,
            tuned_out: false,
            word_open: false,
            cut: false,
            cut_start_s: None,
            cuts: Vec::new(),
        }
    }

    #[test]
    fn a_zone_warning_is_a_red_marker_after_its_transmission() {
        let t = |s: &str| cw_core::token::encode(s).unwrap();
        let mut v = view(0, 600.0, &[]);
        // "5NN 14" at 1.0..1.5 s, then "TU" at 5 s; the warning belongs to the first transmission
        for (k, tok) in t("5NN 14").into_iter().enumerate() {
            v.chars
                .push(DecodedChar::new(tok, 1.0 + 0.1 * k as f64, 0.9));
        }
        let tu: Vec<u8> = std::iter::once(cw_core::token::SPACE)
            .chain(t("TU"))
            .collect();
        for (k, tok) in tu.into_iter().enumerate() {
            v.chars
                .push(DecodedChar::new(tok, 5.0 + 0.1 * k as f64, 0.9));
        }
        v.zone_marks
            .push((1.6, "strefa 14 nie pasuje do SP9ABC".into()));
        for revised in [false, true] {
            let s = channel(&v, &Policy::default(), revised);
            let text: String = s.iter().map(|x| x.text.as_str()).collect();
            assert_eq!(text, format!("5NN 14{} TU", crate::revision::ZONE_MARK));
            let w: Vec<&Span> = s.iter().filter(|x| x.warning).collect();
            assert_eq!(w.len(), 1);
            assert!(w[0].hover.as_deref().is_some_and(|h| h.contains("SP9ABC")));
        }
    }

    #[test]
    fn unsettled_characters_are_dimmed_without_italics_and_settled_ones_are_as_before() {
        let mk = |unsettled: bool| DChar {
            text: "E".into(),
            confidence: 1.0,
            rev: None,
            changed: false,
            mark: None,
            alarm: None,
            unsettled,
            turned: false,
            begins: false,
            alt: None,
            second: None,
        };
        let policy = Policy::default();
        let spans = display_spans(&[mk(false), mk(false), mk(true), mk(true)], &[], &policy);
        assert_eq!(spans.len(), 2, "split where the settled text ends");
        assert!(!spans[0].unsettled && spans[1].unsettled);
        for theme in [
            Theme::dark(),
            Theme::light(),
            Theme::contrast(),
            Theme::night(),
        ] {
            let settled = span_color(&spans[0], &theme);
            let dimmed = span_color(&spans[1], &theme);
            assert_eq!(settled, theme.text);
            assert_eq!(dimmed, theme.text_dimmed);
            assert_ne!(settled, dimmed);
            assert!(!span_format(&spans[1], 14.0, &theme).italics, "no italics");
        }
        // a finished callsign keeps its colour, as in a dimmed transmission
        let mut call = spans[1].clone();
        call.kind = WordKind::Call;
        assert_eq!(span_color(&call, &Theme::dark()), Theme::dark().call);
        // with the option off the characters are never flagged: one span, as today
        let plain = display_spans(&[mk(false), mk(false)], &[], &policy);
        assert_eq!(plain.len(), 1);
    }

    /// T48.5b: the thin line before the first dimmed word needs a label that holds that word only; the text is the same.
    #[test]
    fn the_first_dimmed_word_is_a_segment_of_its_own_for_the_boundary_line() {
        let sp = |text: &str, unsettled: bool| Span {
            text: text.into(),
            unsettled,
            ..bare_span(text)
        };
        let text_of = |segs: &[Segment]| -> String {
            segs.iter()
                .flat_map(|s| match s {
                    Segment::Job(v) | Segment::Call(_, v) => v.clone(),
                    Segment::Hovered(x) => vec![x.clone()],
                })
                .map(|s| s.text)
                .collect()
        };
        let spans = vec![sp("CQ DE ", false), sp("SP9ABC K", true)];
        // not the boundary paragraph: as before, one job
        let plain = segments_marked(&spans, false);
        assert_eq!(plain.len(), 1);
        assert_eq!(boundary_segment(&plain), None);
        // the boundary paragraph: the settled text, the first dimmed word alone, the rest
        let marked = segments_marked(&spans, true);
        assert_eq!(marked.len(), 3);
        assert_eq!(text_of(&marked), "CQ DE SP9ABC K");
        assert_eq!(boundary_segment(&marked), Some(1));
        match &marked[1] {
            Segment::Job(v) => assert_eq!(v[0].text, "SP9ABC"),
            s => panic!("{s:?}"),
        }
        // a dimmed word alone (nothing after it) and a paragraph dimmed from its first character
        let one = segments_marked(&[sp("SP9ABC", true), sp(" K", true)], true);
        assert_eq!(text_of(&one), "SP9ABC K");
        assert_eq!(boundary_segment(&one), Some(0));
        // dimmed spaces in front of the word are not the boundary; with the line of the leading gap taken out the word is
        let gap = without_row_start_spaces(segments_marked(
            &[sp("CQ", false), sp(" SP9ABC", true)],
            true,
        ));
        let at = boundary_segment(&gap).unwrap();
        match &gap[at] {
            Segment::Job(v) => assert_eq!(v[0].text, "SP9ABC"),
            s => panic!("{s:?}"),
        }
        // nothing dimmed: no boundary
        let none = segments_marked(&[sp("CQ DE", false)], true);
        assert_eq!(boundary_segment(&none), None);
    }

    #[test]
    fn groups_by_confidence_class() {
        let chars: Vec<DecodedChar> = [0.9, 0.9, 0.3, 0.3, 0.9]
            .iter()
            .enumerate()
            .map(|(i, &c)| ch(2 + i as u8, c))
            .collect();
        let s = plain(&chars, &by_threshold(LOW_CONFIDENCE));
        assert_eq!(s.len(), 3);
        assert!(!s[0].low_confidence && s[1].low_confidence && !s[2].low_confidence);
        assert_eq!(s[0].text.chars().count(), 2);
        assert_eq!(s[1].text.chars().count(), 2);
        assert_eq!(s[2].text.chars().count(), 1);
        let all: String = s.iter().map(|x| x.text.as_str()).collect();
        let want: String = chars.iter().map(|c| token_str(c.token).unwrap()).collect();
        assert_eq!(all, want);
    }

    #[test]
    fn unreadable_characters_are_shown_as_question_marks() {
        let policy = Policy::default(); // grey below 0.6, "?" below 0.3
        let chars = [ch(2, 0.95), ch(3, 0.5), ch(4, 0.1), ch(5, 0.2), ch(6, 0.9)];
        let s = plain(&chars, &policy);
        let text: Vec<(&str, bool)> = s
            .iter()
            .map(|x| (x.text.as_str(), x.low_confidence))
            .collect();
        let (c2, c3, c6) = (
            token_str(2).unwrap(),
            token_str(3).unwrap(),
            token_str(6).unwrap(),
        );
        // the grey span holds the uncertain letter and the two "?" (both are low confidence)
        let grey = format!("{c3}??");
        assert_eq!(text, vec![(c2, false), (grey.as_str(), true), (c6, false)]);
        // disabled: the same characters stay letters, grey below 0.6
        let off = Policy {
            unreadable_below: None,
            ..policy
        };
        let s = plain(&chars, &off);
        assert!(s.iter().all(|x| !x.text.contains('?')));
        // the thresholds are strict: exactly at the limit is readable
        assert_eq!(plain(&[ch(2, 0.3)], &policy)[0].text, token_str(2).unwrap());
        assert!(plain(&[ch(2, 0.3)], &policy)[0].low_confidence);
        assert!(!plain(&[ch(2, 0.6)], &policy)[0].low_confidence);
        assert!(plain(&[], &policy).is_empty());
    }

    #[test]
    fn the_marks_of_uncertain_readings_are_the_ones_of_the_page() {
        // T39.10: the page (web/style.css) draws the same marks. Grey and "?" are both `text_dim` (the page's
        // `.u` and `.q`); a changed character has a solid orange underline of 1.5 px, a runner-up a solid purple one of 1 px.
        let policy = Policy::default();
        for theme in [
            Theme::dark(),
            Theme::light(),
            Theme::contrast(),
            Theme::night(),
        ] {
            let grey = plain(&[ch(2, 0.5)], &policy);
            assert_ne!(grey[0].text, "?", "a grey character is shown as it is");
            assert_eq!(span_color(&grey[0], &theme), theme.text_dim);
            let unreadable = plain(&[ch(2, 0.2)], &policy);
            assert_eq!(unreadable[0].text, "?");
            assert_eq!(span_color(&unreadable[0], &theme), theme.text_dim);
            let mut changed = grey[0].clone();
            changed.low_confidence = false;
            changed.changed = true;
            let job = layout_job(&[changed], 16.0, &theme);
            assert_eq!(
                job.sections[0].format.underline,
                egui::Stroke::new(1.5, theme.warn)
            );
        }
    }

    fn bare_span(text: &str) -> Span {
        Span {
            text: text.to_string(),
            low_confidence: false,
            changed: false,
            hover: None,
            warning: false,
            kind: WordKind::Plain,
            call: None,
            alarm: None,
            alt_mark: None,
            sup: false,
            gone: false,
            unsettled: false,
        }
    }

    #[test]
    fn span_format_italic_only_for_doubtful_characters() {
        // T23.2: the italic is the second carrier of a doubtful character, beside its colour
        let theme = Theme::dark();
        let mut s = bare_span("K");
        assert!(!span_format(&s, 16.0, &theme).italics);
        s.low_confidence = true;
        assert!(span_format(&s, 16.0, &theme).italics);
        let mut space = bare_span(" ");
        space.low_confidence = true;
        assert!(
            !span_format(&space, 16.0, &theme).italics,
            "a blank is not slanted"
        );
    }

    #[test]
    fn a_doubtful_character_inside_a_procedure_word_is_italic_and_not_the_procedure_colour_in_every_palette(
    ) {
        // U10 (2026-12-12): in the light and night palettes the procedure words and the dimmed text are close in colour (1.05 : 1 and
        // 1.27 : 1), so the doubtful character is told apart by its second carrier, the italic, and by `text_dim`, never by the
        // procedure colour
        for theme in [
            Theme::dark(),
            Theme::light(),
            Theme::contrast(),
            Theme::night(),
        ] {
            let mut s = bare_span("TU");
            s.kind = WordKind::Proc;
            assert_eq!(span_color(&s, &theme), theme.proc_word);
            assert!(!span_format(&s, 16.0, &theme).italics);
            s.low_confidence = true;
            assert_eq!(span_color(&s, &theme), theme.text_dim);
            assert!(span_format(&s, 16.0, &theme).italics);
        }
    }

    #[test]
    fn span_format_gives_a_finished_callsign_its_ground_also_when_doubtful() {
        let theme = Theme::dark();
        let mut call = bare_span("SP9");
        call.kind = WordKind::Call;
        let sure = span_format(&call, 16.0, &theme);
        assert_eq!(sure.background, theme.call_bg);
        assert!(
            sure.expand_bg < 0.0,
            "the ground ends inside the line of its letters"
        );
        assert_eq!(sure.color, theme.call);
        call.low_confidence = true;
        assert_eq!(span_format(&call, 16.0, &theme).background, theme.call_bg);
        // a procedural word has no ground
        let mut proc = bare_span("CQ");
        proc.kind = WordKind::Proc;
        assert_eq!(
            span_format(&proc, 16.0, &theme).background,
            egui::Color32::TRANSPARENT
        );
    }

    #[test]
    fn span_format_blank_spans_carry_no_mark() {
        let theme = Theme::dark();
        let mut blank = bare_span(" ");
        blank.kind = WordKind::Call;
        blank.changed = true;
        blank.alt_mark = Some(AltMark {
            text: "B".to_string(),
            winner_pct: 50,
            alt_pct: 40,
        });
        let f = span_format(&blank, 16.0, &theme);
        assert_eq!(f.underline, egui::Stroke::NONE);
        assert_eq!(f.background, egui::Color32::TRANSPARENT);
    }

    #[test]
    fn span_format_own_callsign_and_stroke_widths() {
        let theme = Theme::dark();
        let mut own = bare_span("SP9ABC");
        own.kind = WordKind::Call;
        own.alarm = Some(OwnCallKind::Exact);
        let f = span_format(&own, 16.0, &theme);
        assert_eq!(f.background, theme.mycall_bg, "the own callsign in full");
        assert_eq!(f.color, theme.mycall_fg);
        assert_eq!(f.underline, egui::Stroke::new(1.5, theme.mycall_fg));
        own.alarm = Some(OwnCallKind::Near);
        assert_eq!(
            span_format(&own, 16.0, &theme).underline,
            egui::Stroke::new(2.5, theme.mycall_fg)
        );
        let mut changed = bare_span("K");
        changed.changed = true;
        assert_eq!(
            span_format(&changed, 16.0, &theme).underline,
            egui::Stroke::new(1.5, theme.warn)
        );
        let mut alt = bare_span("K");
        alt.alt_mark = Some(AltMark {
            text: "B".to_string(),
            winner_pct: 50,
            alt_pct: 40,
        });
        assert_eq!(
            span_format(&alt, 16.0, &theme).underline,
            egui::Stroke::new(1.0, theme.alt)
        );
    }

    #[test]
    fn revised_text_is_underlined_where_changed_and_carries_the_raw_version_in_its_tooltip() {
        let mut c = view(0, 600.0, &[2, 3, 4]);
        for (i, x) in c.chars.iter_mut().enumerate() {
            x.time_s = 5.0 + 0.1 * i as f64;
        }
        let mut r = AppliedRevision {
            t_start: 5.0,
            t_end: 5.2,
            raw: "RAW".into(),
            alternatives: vec!["ALT".into()],
            raw_tokens: vec![2, 3, 4],
            ctx_tokens: vec![2, 9, 4],
            ..Default::default()
        };
        assert!(r.place(&c.chars));
        c.revisions.push(r);
        let policy = Policy::default();
        let revised = channel(&c, &policy, true);
        // unchanged, changed, unchanged: three spans, the middle one underlined
        assert_eq!(revised.len(), 3, "{revised:?}");
        assert_eq!(
            revised.iter().map(|s| s.changed).collect::<Vec<_>>(),
            vec![false, true, false]
        );
        assert!(revised.iter().all(|s| s
            .hover
            .as_deref()
            .is_some_and(|h| h.contains("RAW") && h.contains("ALT"))));
        assert_eq!(revised[1].text, token_str(9).unwrap());
        // switched off: the raw text, no marks, no tooltips
        let raw = channel(&c, &policy, false);
        assert_eq!(raw.len(), 1);
        assert!(!raw[0].changed && raw[0].hover.is_none());
        let both: String = raw.iter().map(|s| s.text.as_str()).collect();
        assert_eq!(
            both,
            format!(
                "{}{}{}",
                token_str(2).unwrap(),
                token_str(3).unwrap(),
                token_str(4).unwrap()
            )
        );
        // the table shows the revised text as well
        let rows = table_rows(&[c], &|t| 10.0 - t, &policy, true, false, "", TABLE_CHARS);
        assert!(rows[0].spans.iter().any(|s| s.changed));
    }

    /// T67.7: the tooltip of a second opinion is on the characters it underlines only (the rest of its text was confirmed, there is nothing to tell), the
    /// sign of a gone text stands apart from the words, and the table, whose cells have one tooltip for all of their text, has no sign.
    #[test]
    fn a_second_opinion_has_its_tooltip_where_it_changed_the_text_and_the_table_has_no_sign() {
        let mut c = view(0, 600.0, &[2, 3, 4, 5]);
        for (i, x) in c.chars.iter_mut().enumerate() {
            x.time_s = 5.0 + 0.1 * i as f64;
        }
        let mut second = |(from, to): (f64, f64), raw: &[u8], ctx: &[u8]| {
            let mut r = AppliedRevision {
                t_start: from,
                t_end: to,
                raw_tokens: raw.to_vec(),
                ctx_tokens: ctx.to_vec(),
                second: true,
                ..Default::default()
            };
            assert!(r.place(&c.chars));
            c.revisions.push(r);
        };
        second((5.0, 5.2), &[2, 3, 4], &[2, 9, 4]);
        second((5.3, 5.3), &[5], &[]);
        let word: String = [2, 3, 4].iter().filter_map(|&t| token_str(t)).collect();
        let spans = channel(&c, &Policy::default(), true);
        let shown: Vec<_> = spans
            .iter()
            .map(|s| (s.changed, s.gone, s.hover.clone()))
            .collect();
        let tip = SecondMark::Word(word).hover();
        let gone = gone_span(token_str(5).unwrap(), false);
        let sign = (false, true, gone.hover.clone());
        assert_eq!(
            shown,
            [
                (false, false, None),
                (true, false, Some(tip)),
                (false, false, None),
                sign
            ]
        );
        assert_eq!(spans[3], gone);
        let theme = Theme::dark();
        assert_eq!(span_color(&gone, &theme), theme.text_faint);
        let rows = table_rows(
            &[c],
            &|t| 10.0 - t,
            &Policy::default(),
            true,
            false,
            "",
            TABLE_CHARS,
        );
        assert_eq!(rows[0].spans.len(), 3);
        assert!(rows[0].spans.iter().all(|s| !s.gone));
    }

    #[test]
    fn empty_input_gives_empty_output() {
        assert!(plain(&[], &by_threshold(LOW_CONFIDENCE)).is_empty());
        assert!(channel(&view(0, 600.0, &[]), &Policy::default(), false).is_empty());
    }

    #[test]
    fn prosign_is_written_in_angle_brackets() {
        let prosign = (0u8..=255)
            .find(|&t| token_str(t).is_some_and(|s| s == "<SK>"))
            .expect("<SK> token exists");
        let s = plain(&[ch(prosign, 0.9)], &by_threshold(LOW_CONFIDENCE));
        assert_eq!(s[0].text, "<SK>");
    }

    #[test]
    fn threshold_boundary_is_not_low() {
        let s = plain(&[ch(2, 0.6)], &by_threshold(0.6));
        assert!(!s[0].low_confidence);
    }

    #[test]
    fn table_is_sorted_limited_and_drops_old_closed() {
        let mut long = view(0, 900.0, &[2u8; TABLE_CHARS + 40]);
        long.wpm = None;
        let mut old = view(1, 500.0, &[2]);
        old.closed = true;
        old.closed_at_s = Some(10.0);
        let mut recent = view(2, 700.0, &[2]);
        recent.closed = true;
        recent.closed_at_s = Some(95.0);
        let rows = table_rows(
            &[long, old, recent],
            &|t| 100.0 - t,
            &Policy::default(),
            false,
            false,
            "",
            TABLE_CHARS,
        );
        let ids: Vec<u32> = rows.iter().map(|r| r.id).collect();
        assert_eq!(ids, vec![2, 0]); // sorted by frequency, old closed row dropped
        let n: usize = rows[1].spans.iter().map(|s| s.text.chars().count()).sum();
        assert_eq!(n, TABLE_CHARS);
        // the radio was tuned: the row goes with its station, and at once when that is outside the sound
        for (moved_hz, shown) in [(-490.0, Some(210.0)), (-560.0, None)] {
            let mut gone = view(3, 700.0, &[2]);
            (gone.closed, gone.closed_at_s, gone.moved_hz) = (true, Some(99.0), moved_hz);
            let rows = table_rows(
                &[gone.clone()],
                &|t| 100.0 - t,
                &Policy::default(),
                false,
                false,
                "",
                TABLE_CHARS,
            );
            assert_eq!(rows.first().map(|r| r.freq_hz), shown);
            let kept = table_rows(
                &[gone],
                &|t| 100.0 - t,
                &Policy::default(),
                false,
                true,
                "",
                TABLE_CHARS,
            );
            assert_eq!(kept.len(), 1);
        }
        // over an IQ file the closed channels stay: a station is picked from the table after the whole file was played
        let mut old = view(1, 500.0, &[2]);
        old.closed = true;
        old.closed_at_s = Some(10.0);
        let kept = table_rows(
            &[old],
            &|t| 1000.0 - t,
            &Policy::default(),
            false,
            true,
            "",
            TABLE_CHARS,
        );
        assert_eq!(kept.len(), 1);
    }

    #[test]
    fn a_gap_that_has_no_room_at_the_end_of_a_full_row_is_not_drawn() {
        let ctx = egui::Context::default();
        crate::glyphs::install(&ctx);
        let theme = Theme::dark();
        let sp = |t: &str| Span {
            text: t.into(),
            low_confidence: false,
            changed: false,
            hover: None,
            warning: false,
            kind: cw_lang::words::WordKind::Plain,
            call: None,
            alarm: None,
            alt_mark: None,
            sup: false,
            gone: false,
            unsettled: false,
        };
        let gap = Segment::Job(vec![sp(" ")]);
        let word = Segment::Job(vec![sp("CQ")]);
        let one_char = {
            let mut w = 0.0;
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                w = ui.fonts_mut(|f| f.layout_job(layout_job(&[sp("X")], 14.0, &theme)).size().x);
            });
            out.textures_delta.clear();
            w
        };
        for (chars_free, expect) in [(0.0_f32, true), (0.4, true), (1.2, false), (5.0, false)] {
            let mut got = None;
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(400.0, 100.0),
                    )),
                    ..Default::default()
                },
                |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        // fill the row until `chars_free` characters are left
                        let room = ui.available_width() - chars_free * one_char;
                        ui.allocate_exact_size(egui::vec2(room, 10.0), egui::Sense::hover());
                        got = Some(gap_has_no_room(ui, &gap, 14.0, &theme));
                        assert!(!gap_has_no_room(ui, &word, 14.0, &theme), "a word is drawn");
                    });
                },
            );
            out.textures_delta.clear();
            assert_eq!(got, Some(expect), "{chars_free} characters free");
        }
    }

    /// T67.69: the table of the channels gives a first word without its beginning no look of a callsign; the next word has it.
    #[test]
    fn a_row_of_the_table_leaves_the_cut_first_word_plain() {
        for (upto, want) in [(None, &["L1ABC", "DL1XYZ"][..]), (Some(4), &["DL1XYZ"])] {
            let mut v = view(
                0,
                600.0,
                &cw_core::token::encode("L1ABC DL1XYZ 5NN").unwrap(),
            );
            v.cut_start_s = upto.map(|i: usize| v.chars[i].time_s);
            let policy = Policy::default();
            let row = table_rows(&[v], &|t| 5.0 - t, &policy, true, false, "", 60).remove(0);
            let calls: Vec<&str> = (row.spans.iter())
                .filter(|s| s.kind == WordKind::Call)
                .map(|s| s.text.as_str())
                .collect();
            assert_eq!(calls, want);
        }
    }
}
