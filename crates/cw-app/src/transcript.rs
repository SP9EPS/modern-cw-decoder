//! The transcript (T15.5): decoded text split into transmissions (paragraphs) with a time stamp,
//! drawn with scrolling that does not jump while the operator reads older text.
//!
//! The paragraphs are computed from the channels' characters every frame (a few thousand
//! characters at most), so trimming old text can never leave stale ranges behind.

use crate::alert::{highlight_for, Highlight};
use crate::revision::{display_chars_settled, DChar, SecondMark};
use crate::state::ChannelView;
use crate::strings::{fill, s as txt};
use crate::textpanel::{
    boundary_segment, call_place, classified_spans, display_spans, gone_span, hover_lines,
    layout_job, segments_marked, Policy, Segment, Span,
};
use crate::theme::Theme;
use cw_core::decoder::DecodedChar;
use cw_core::token::SPACE;
use cw_engine::utc::StreamClock;
use cw_lang::cty::CtyTable;
use cw_lang::lines::TurnTracker;
use cw_lang::revised::stretch;
use cw_lang::turns::FastTurns;
use cw_lang::wf_letters::Stamp;
use std::ops::Range;

pub use cw_engine::paragraph::utc_hms;

/// Width of the time stamp column, points.
pub const TIME_COLUMN_W: f32 = 66.0;

/// One transmission: a run of one channel's characters without a long pause.
#[derive(Clone, Debug, PartialEq)]
pub struct Paragraph {
    /// Channel id.
    pub channel: u32,
    /// Index of the channel in the slice the paragraphs were made from.
    pub view: usize,
    /// Stream time of the first character.
    pub t_start_s: f64,
    /// Stream time of the last character.
    pub t_end_s: f64,
    /// UTC of the first character (Unix seconds) when the clock anchor is known.
    pub utc_unix_s: Option<f64>,
    /// The raw characters of the channel that belong to the paragraph.
    pub range: Range<usize>,
}

/// Splits the channels' characters into paragraphs, ordered by start time. `clock` is
/// the clock of the stream (`None` for a file source).
pub fn paragraphs(channels: &[ChannelView], clock: Option<&StreamClock>) -> Vec<Paragraph> {
    let mut out = Vec::new();
    for (view, c) in channels.iter().enumerate() {
        // spaces are inserted by the decoder inside a long quiet break (each less than the gap
        // from its neighbour), so the pause is measured between letters; spaces at a split stay
        // with the earlier paragraph
        let mut start = 0;
        let mut last: Option<usize> = None;
        // pauses and RTTY carriage returns or line feeds after a letter (SPEC §17.4): `cw_lang::over`
        let mut rows = cw_lang::over::RowTracker::new(c.stamp);
        let flush = |start: usize, end: usize, out: &mut Vec<Paragraph>| {
            let first = (start..end).find(|&i| c.chars[i].token != SPACE);
            if let Some(f) = first {
                let t0 = c.chars[f].time_s;
                out.push(Paragraph {
                    channel: c.id,
                    view,
                    t_start_s: t0,
                    t_end_s: c.chars[end - 1].time_s,
                    utc_unix_s: clock.map(|c| c.at(t0)),
                    range: f..end,
                });
            }
        };
        for (i, ch) in c.chars.iter().enumerate() {
            let begins = rows.on_char(ch);
            if ch.token == SPACE {
                continue;
            }
            // (the text of before an outage of the receiver does not go on after it, T44.41)
            let broke =
                last.is_some_and(|l| clock.is_some_and(|k| k.breaks(c.chars[l].time_s, ch.time_s)));
            if (begins || broke) && last.is_some() {
                flush(start, i, &mut out);
                start = i;
            }
            last = Some(i);
        }
        flush(start, c.chars.len(), &mut out);
    }
    out.sort_by(|a, b| a.t_start_s.total_cmp(&b.t_start_s));
    out
}

/// The time stamp of a paragraph: UTC when known, else `mm:ss` of the stream time.
pub fn clock_text(p: &Paragraph) -> String {
    match p.utc_unix_s {
        Some(u) => utc_hms(u),
        None => crate::recording::mmss(p.t_start_s),
    }
}

/// The characters to draw for each paragraph of one channel (`paras` are that channel's
/// paragraphs in order). A revised transmission goes whole into the paragraph of its first raw
/// character, so a revision that spans a pause is never split or lost; zone markers go by time. The signs of texts that a second opinion
/// took away, one after another with no text between them, are one sign (T67.7), and no word of the alarm.
pub fn paragraph_chars(
    ch: &ChannelView,
    paras: &[&Paragraph],
    revised: bool,
    highlights: &[Highlight],
    turns: &FastTurns,
) -> Vec<Vec<DChar>> {
    lined_chars(ch, paras, revised, highlights, turns, None)
}

/// Takes the look of a callsign from the characters of the words that are cut, given one after the other with their times: the first word without its beginning
/// (T67.69) and the words at a hole in the sound (T44.43).
pub(crate) struct CutWords<'a> {
    /// The time up to which the letters of the first word are known; `None` when it is over or whole.
    first_upto_s: Option<f64>,
    cuts: &'a [f64],
    /// A letter of a cut word has come: the letters up to the next space are of it.
    begun: bool,
}

impl<'a> CutWords<'a> {
    /// The cut words of `ch`; its first character comes next.
    pub(crate) fn of(ch: &'a ChannelView) -> Self {
        CutWords {
            first_upto_s: ch.cut_start_s,
            cuts: &ch.cuts,
            begun: false,
        }
    }

    /// The next character `c` with the time `t`.
    pub(crate) fn look(&mut self, t: f64, c: &mut DChar) {
        const EPS: f64 = 1e-9;
        if c.text != " " && c.mark.is_none() && c.gone().is_none() {
            let first = self.first_upto_s.is_some_and(|upto_s| t <= upto_s + EPS);
            let near = |cut: &f64| (cut - t).abs() <= EPS;
            self.begun |= first || self.cuts.iter().any(near);
            c.turned |= self.begun;
            if !self.begun {
                self.first_upto_s = None;
            }
        } else if self.begun {
            (self.begun, self.first_upto_s) = (false, None);
        }
    }
}

/// [`paragraph_chars`] for the screen: with `lines` (how the decoder stamps its letters) the characters at which the picture of a contest text begins a new
/// line say so ([`DChar::begins`], `cw_lang::lines`, T67.45). The text is the same with it and without.
pub fn lined_chars(
    ch: &ChannelView,
    paras: &[&Paragraph],
    revised: bool,
    highlights: &[Highlight],
    turns: &FastTurns,
    lines: Option<Stamp>,
) -> Vec<Vec<DChar>> {
    let mut out: Vec<Vec<DChar>> = vec![Vec::new(); paras.len()];
    let mut times: Vec<Vec<f64>> = vec![Vec::new(); paras.len()];
    if paras.is_empty() {
        return out;
    }
    const EPS: f64 = 1e-9;
    let rev_para: Vec<usize> = ch
        .revisions
        .iter()
        .map(|r| {
            // the first LETTER of the revision: a space the decoder stamped with the time of the next transmission's first
            // character belongs to the earlier paragraph, and a revision found there put a whole transmission after the
            // previous one (PR-1)
            let first =
                stretch(&ch.chars, r.t_start, r.t_end).find(|&i| ch.chars[i].token != SPACE);
            let k = match first {
                Some(i) => paras.partition_point(|p| p.range.start <= i),
                // no raw character left: by the revision's start time
                None => paras.partition_point(|p| p.t_start_s <= r.t_start),
            };
            k.saturating_sub(1)
        })
        .collect();
    let mut cut = CutWords::of(ch);
    for (t, mut c) in display_chars_settled(
        &ch.chars,
        &ch.revisions,
        revised,
        &ch.zone_marks,
        ch.settled_t,
    ) {
        // both by the time the character was heard at, also one of a revision: the highlight stays when the context changed the characters
        c.alarm = highlight_for(highlights, ch.id, t).filter(|_| c.gone().is_none());
        c.turned = turns.hides(t, t);
        cut.look(t, &mut c);
        let k = match c.rev {
            Some(r) => rev_para.get(r).copied().unwrap_or(0),
            None => paras
                .partition_point(|p| p.t_start_s <= t + EPS)
                .saturating_sub(1),
        };
        out[k].push(c);
        times[k].push(t);
    }
    if let Some(stamp) = lines {
        let mut tracker = TurnTracker::new(stamp);
        let stations: Vec<f64> = (ch.chars.iter())
            .filter_map(|c| tracker.on_char(c))
            .collect();
        for (k, (p, times)) in out.iter_mut().zip(&times).enumerate() {
            let open = k + 1 == paras.len() && ch.unfinished();
            let text = |c: &DChar| c.mark.is_none() && c.gone().is_none();
            let shown: Vec<(f64, &str)> = (times.iter().zip(p.iter()))
                .map(|(t, c)| (*t, if text(c) { c.text.as_str() } else { "" }))
                .collect();
            for i in cw_lang::lines::line_starts(&shown, &stations, open) {
                p[i].begins = true;
            }
        }
    }
    // a space belongs between words: none at the start of a paragraph, also not after the sign that it starts with
    for p in &mut out {
        let blank = |c: &DChar| c.text == " " && c.mark.is_none();
        let first = p.iter().position(|c| !blank(c) && c.gone().is_none());
        let mut lead = p.drain(..first.unwrap_or(p.len())).collect::<Vec<_>>();
        lead.retain(|c| !blank(c));
        p.splice(..0, lead);
        join_signs(p);
    }
    out
}

/// Makes one sign of the signs of gone texts ([`SecondMark::Gone`]) that have no character of the text but spaces between them.
fn join_signs(chars: &mut Vec<DChar>) {
    if !chars.iter().any(|c| c.gone().is_some()) {
        return;
    }
    let mut out: Vec<DChar> = Vec::with_capacity(chars.len());
    let mut sign: Option<usize> = None;
    for c in chars.drain(..) {
        if let (Some(raw), Some(at)) = (c.gone(), sign) {
            if let Some(SecondMark::Gone(all)) = &mut out[at].second {
                all.push('\n');
                all.push_str(raw);
                continue;
            }
        }
        if c.gone().is_some() {
            sign = Some(out.len());
        } else if c.text != " " && c.mark.is_none() {
            sign = None;
        }
        out.push(c);
    }
    *chars = out;
}

/// For the screen: at most one space on each side of the sign of a gone text. Each of the texts that it stands for left its own.
fn one_space_beside_signs(chars: &mut Vec<DChar>) {
    if !chars.iter().any(|c| c.gone().is_some()) {
        return;
    }
    for _ in 0..2 {
        let mut after_sign = None; // whether a space was there, `None` after a letter
        chars.retain(|c| {
            let blank = c.text == " " && c.mark.is_none();
            let keep = !blank || after_sign != Some(true);
            after_sign = match after_sign {
                _ if c.gone().is_some() => Some(false),
                Some(_) if blank => Some(true),
                _ => None,
            };
            keep
        });
        // the other side in the second turn, which also puts them in order again
        chars.reverse();
    }
}

/// For the copy of a transmission that a revision touched: one space between two words. A text that a revision took away left the space before it and
/// the one after it (B19 of the second UX review: "QHX  SA6"). A text as it was sent keeps its spaces (RTTY).
fn single_spaces(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if c != ' ' || !out.ends_with(' ') {
            out.push(c);
        }
    }
    out
}

/// Whether there is anything to read among the characters to draw: a letter or the mark of a zone (a space and the sign of a gone text are nothing).
fn has_text(chars: &[DChar]) -> bool {
    let read = |c: &DChar| c.gone().is_none() && (c.text != " " || c.mark.is_some());
    chars.iter().any(read)
}

/// How a paragraph is drawn when a second opinion may have taken its whole text away (T67.7).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Row {
    /// As a row with its text.
    Text,
    /// Only a sign is left: a row with the sign of what stood in it, `raw`, a line for each text, also those of the paragraphs after it that this
    /// row stands for, up to the one of the number `last`.
    Sign {
        /// The raw texts, a line for each.
        raw: String,
        /// The number of the last paragraph that the row stands for (its own when it stands for no other).
        last: usize,
    },
    /// Not at all: the row of the paragraph of this number stands for it.
    Told(usize),
}

/// How each paragraph is drawn: those of which a second opinion left only the sign, several of a channel one after another, are one row (T67.7).
/// `texts` are the characters to draw for each paragraph of each channel.
pub fn paragraph_rows(paras: &[Paragraph], texts: &[Vec<Vec<DChar>>]) -> Vec<Row> {
    let mut next = vec![0usize; texts.len()];
    let mut out: Vec<Row> = Vec::with_capacity(paras.len());
    let mut row: Option<usize> = None;
    for (i, p) in paras.iter().enumerate() {
        let k = next[p.view];
        next[p.view] += 1;
        let chars = &texts[p.view][k];
        let sign = chars.iter().find_map(DChar::gone);
        let Some(more) = sign.filter(|_| !has_text(chars)) else {
            row = None;
            out.push(Row::Text);
            continue;
        };
        match row.filter(|&r| paras[r].view == p.view) {
            Some(r) => {
                if let Row::Sign { raw, last } = &mut out[r] {
                    raw.push('\n');
                    raw.push_str(more);
                    *last = i;
                }
                out.push(Row::Told(r));
            }
            None => {
                row = Some(i);
                out.push(Row::Sign {
                    raw: more.to_string(),
                    last: i,
                });
            }
        }
    }
    out
}

/// The newest paragraph with a text: the index of its channel, whether its last word is complete, and its characters to draw. One whose text a
/// revision took away is passed over (T67.7: the bar has no room to tell of it, its line would be empty); when there is no
/// other, it is the newest one. `None` before the first character.
pub fn newest_text(
    channels: &[ChannelView],
    clock: Option<&StreamClock>,
    revised: bool,
    highlights: &[Highlight],
    turns: &FastTurns,
) -> Option<(usize, bool, Vec<DChar>)> {
    let paras = paragraphs(channels, clock);
    let mut left: Vec<Option<Vec<Vec<DChar>>>> = vec![None; channels.len()];
    let mut newest = None;
    for p in paras.iter().rev() {
        let ch = &channels[p.view];
        // only the last paragraph of a channel can have a word that is still being sent
        let complete = left[p.view].is_some() || !ch.unfinished();
        let chars = left[p.view]
            .get_or_insert_with(|| {
                let mine: Vec<&Paragraph> = paras.iter().filter(|q| q.view == p.view).collect();
                paragraph_chars(ch, &mine, revised, highlights, turns)
            })
            .pop()
            .unwrap_or_default();
        let text = has_text(&chars);
        let found = (p.view, complete, chars);
        if text {
            return Some(found);
        }
        newest.get_or_insert(found);
    }
    newest
}

/// All text for the clipboard: one paragraph per line, with its time stamp.
pub fn copy_text(
    channels: &[ChannelView],
    clock: Option<&StreamClock>,
    policy: &Policy,
    revised: bool,
    marks: &[f64],
) -> String {
    let paras = paragraphs(channels, clock);
    let mut texts: Vec<Vec<Vec<DChar>>> = Vec::new();
    for (view, ch) in channels.iter().enumerate() {
        let mine: Vec<&Paragraph> = paras.iter().filter(|p| p.view == view).collect();
        texts.push(paragraph_chars(
            ch,
            &mine,
            revised,
            &[],
            &FastTurns::default(),
        ));
    }
    let mut next = vec![0usize; channels.len()];
    let mut out = String::new();
    let lines = mark_lines(marks, clock);
    let mut mark = 0;
    for p in &paras {
        let k = next[p.view];
        next[p.view] += 1;
        let chars = &texts[p.view][k];
        let spans = display_spans(chars, &channels[p.view].revisions, policy);
        // the runner-up readings and the signs of gone texts are not part of the text
        let mut text: String = spans
            .iter()
            .filter(|s| !s.sup && !s.gone)
            .map(|s| s.text.as_str())
            .collect();
        let touches =
            |r: &crate::revision::AppliedRevision| r.t_start <= p.t_end_s && r.t_end >= p.t_start_s;
        if revised && channels[p.view].revisions.iter().any(touches) {
            text = single_spaces(&text);
        }
        if text.trim().is_empty() {
            continue;
        }
        // a mark stands after the last paragraph that started before it (the page's copy does the same)
        while mark < lines.len() && lines[mark].0 < p.t_start_s {
            out.push_str(&lines[mark].1);
            out.push('\n');
            mark += 1;
        }
        out.push_str(&clock_text(p));
        out.push_str("  ");
        out.push_str(text.trim());
        out.push('\n');
    }
    for (_, line) in &lines[mark..] {
        out.push_str(line);
        out.push('\n');
    }
    out
}

/// Marks closer than this (stream seconds) to the one that began a line are one line with a count (as the page's `MARK_MERGE_S`).
const MARK_MERGE_S: f64 = 2.0;

/// The lines of the marks of the operator for the copy: `(stream time, "⚑ decoded wrongly 12:34:56")`, repeated marks within
/// [`MARK_MERGE_S`] of the first one as `... ×3`, in time order (T62.3: the copy of the page has them, the copy of the program lacked them).
pub fn mark_lines(marks: &[f64], clock: Option<&StreamClock>) -> Vec<(f64, String)> {
    let mut sorted: Vec<f64> = marks.iter().copied().filter(|t| t.is_finite()).collect();
    sorted.sort_by(f64::total_cmp);
    let mut groups: Vec<(f64, usize)> = Vec::new();
    for t in sorted {
        match groups.last_mut() {
            Some((first, n)) if (t - *first).abs() <= MARK_MERGE_S => *n += 1,
            _ => groups.push((t, 1)),
        }
    }
    groups
        .into_iter()
        .map(|(t, n)| {
            let clock = match clock {
                Some(c) => utc_hms(c.at(t)),
                None => crate::recording::mmss(t),
            };
            let line = crate::strings::fill(txt().mark_line, &[&clock]);
            (
                t,
                if n > 1 {
                    format!("{line} \u{d7}{n}")
                } else {
                    line
                },
            )
        })
        .collect()
}

/// The "new paragraphs" counter: it grows only while the view is not at the bottom, and is
/// cleared at the bottom.
pub fn follow_state(count: usize, at_bottom: bool, added: usize) -> usize {
    if at_bottom {
        0
    } else {
        count + added
    }
}

/// Which paragraphs intersect the viewport, given the heights of all of them (as drawn last
/// frame, each with the spacing after it; 0 for one that nothing was drawn for); an empty `heights` is "unknown": draw everything.
pub fn visible_range(heights: &[f32], top: f32, bottom: f32) -> Range<usize> {
    let mut y = 0.0;
    let (mut first, mut last) = (heights.len(), 0);
    for (i, h) in heights.iter().enumerate() {
        let end = y + h;
        if end >= top && y <= bottom {
            first = first.min(i);
            last = i + 1;
        }
        y = end;
    }
    if first >= last {
        0..0
    } else {
        first..last
    }
}

/// Scroll and draw state of one transcript view.
#[derive(Clone, Debug, Default)]
pub struct TranscriptView {
    /// Paragraphs added since the view left the bottom.
    pub new_count: usize,
    /// Number of paragraphs last frame.
    pub last_len: usize,
    /// Heights of the paragraphs as drawn last frame, each with the spacing after it; 0 for one that nothing was drawn for.
    pub heights: Vec<f32>,
    /// Width the heights were measured at.
    pub width: f32,
    /// Whether the view was at the bottom after the last frame.
    pub at_bottom: bool,
    /// Scroll to the bottom in this frame.
    pub jump: bool,
    /// Scroll to the paragraph holding this stream time of this channel (a click in the alarm
    /// history), once.
    pub goto: Option<(u32, f64)>,
    /// Whether the text has a sender label to show, with the key it was computed for (paragraphs, characters, revisions): the
    /// label column is kept only then (an RTTY text has no `DE <call>`, and an empty column would indent every line).
    pub labels: Option<([usize; 3], bool)>,
    /// Whether the rows had the slot of the dimming sign when the heights were measured (it narrows the text).
    pub dim_slot: bool,
}

/// The paragraph that holds stream time `t` of `channel` (a second of slack on both sides: the
/// alarm's time is that of its last character).
pub fn goto_paragraph(paras: &[Paragraph], channel: u32, t: f64) -> Option<usize> {
    paras
        .iter()
        .position(|p| p.channel == channel && p.t_start_s - 1.0 <= t && t <= p.t_end_s + 1.0)
}

/// What the drawing of a transcript needs besides the channels.
pub struct TranscriptCtx<'a> {
    /// How uncertain characters look.
    pub policy: &'a Policy,
    /// Apply the context's corrections.
    pub revised: bool,
    /// Colours.
    pub theme: &'a Theme,
    /// Text size, points.
    pub size: f32,
    /// System UTC at stream time 0, if known.
    pub clock: Option<&'a StreamClock>,
    /// Stream time now.
    pub now_s: f64,
    /// Country file for the callsign tooltip.
    pub cty: Option<&'a CtyTable>,
    /// The "my callsign" highlights.
    pub highlights: &'a [Highlight],
    /// When the dial of the radio was turned fast ([`DChar::turned`]).
    pub turns: &'a FastTurns,
    /// Work-area switch lines.
    pub dividers: &'a [crate::state::Divider],
    /// Show the time of each transmission.
    pub show_time: bool,
    /// Label each transmission with its sender when the text says who it is (T15.19).
    pub sender_labels: bool,
    /// The operator's own callsign (its transmissions are labelled with the word of `sender_me`).
    pub my_call: &'a str,
    /// When the operator transmitted by the PTT of the radio (T40.9): a paragraph that touches such a stretch is labelled so as well.
    pub tx: &'a cw_lang::txgate::TxGate,
    /// Stream times of the operator's "decoded wrongly" marks.
    pub marks: &'a [f64],
    /// RTTY: a paragraph of nothing but `?` (the receiver's noise between two overs) is not drawn; the file, the journal and the
    /// copy keep it (PC-4).
    pub hide_noise: bool,
    /// Draw a closed transmission of a low mean confidence dimmed (B2): the setting is on. Nothing but the drawing changes: the
    /// copy, the file, the journal, the TNC output and the alarms read the full text.
    pub dim_low_confidence: bool,
    /// Where the receiver was the neural CW decoder in the single-signal mode, by stream time: only text that came from it is dimmed
    /// (a paragraph of the classic decoder or of RTTY stays plain after a switch of the receiver, and the other way round).
    pub dim_scope: &'a DimScope,
    /// A CQ, a TU and another station begin a new line of the picture (T67.45, the Contest area in CW).
    pub lines: bool,
}

/// The stretches of stream time in which dimming could apply (B2): the receiver was the neural CW decoder, and not the Multi mode
/// (whose view is a list of channels, not of transmissions). A paragraph is dimmed by what its receiver was when it began, not by
/// what the receiver is now, so a text read by the classic decoder or by RTTY is not judged by a scale of confidence that is not
/// its own after the switch back to the neural decoder.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DimScope {
    /// (stream time from which it holds, whether dimming applies from then on), in time order.
    changes: Vec<(f64, bool)>,
}

impl DimScope {
    /// Notes whether dimming applies at stream time `now_s` (called every frame): only a change is stored.
    pub fn note(&mut self, now_s: f64, applicable: bool) {
        match self.changes.last() {
            None => self.changes.push((f64::NEG_INFINITY, applicable)),
            Some(&(from, was)) if was != applicable => {
                self.changes.push((now_s.max(from), applicable));
            }
            Some(_) => {}
        }
    }

    /// Whether dimming applied at stream time `t_s` (false before anything was noted).
    pub fn at(&self, t_s: f64) -> bool {
        self.changes
            .iter()
            .rev()
            .find(|(from, _)| *from <= t_s)
            .is_some_and(|(_, on)| *on)
    }
}

/// The mean RAW confidence of paragraph `p` of `ch` when it is to be drawn dimmed (B2), else `None`. `has_successor` is whether
/// another paragraph of the channel follows; `drawn` are the characters drawn for it (an alarm on any of them keeps it plain).
/// The mean is of the decoder's characters, not of the context's revision (which sets a confidence of 1.0), and the rule is
/// `cw_engine::paragraph::is_dimmed`, the one the page's JS repeats on `testdata/ui/dim-vectors.json`. Characters that a second opinion took
/// the place of count 1.0 while its text is shown (`revised`): two decoders read them, and the text in their place is certain (T67.7). A paragraph
/// of which nothing to read is left is never dimmed: nobody was sending, so there is no transmission to doubt.
pub fn dim_mean(
    ch: &ChannelView,
    p: &Paragraph,
    has_successor: bool,
    drawn: &[DChar],
    now_s: f64,
    revised: bool,
) -> Option<f32> {
    if !drawn.is_empty() && !has_text(drawn) {
        return None;
    }
    let mut sure = vec![false; p.range.len()];
    for r in ch.revisions.iter().filter(|r| revised && r.second) {
        let of_rev = stretch(&ch.chars, r.t_start, r.t_end);
        let (from, to) = (of_rev.start.max(p.range.start), of_rev.end.min(p.range.end));
        if from < to {
            sure[from - p.range.start..to - p.range.start].fill(true);
        }
    }
    let letters = ch.chars[p.range.clone()].iter().zip(&sure);
    let letters: Vec<_> = letters.filter(|(c, _)| c.token != SPACE).collect();
    let t_last = letters.last()?.0.time_s;
    let conf = |(c, sure): &(&DecodedChar, &bool)| if **sure { 1.0 } else { c.confidence };
    let confs: Vec<f32> = letters.iter().map(conf).collect();
    let closed = cw_engine::paragraph::is_closed(has_successor, ch.closed, t_last, now_s);
    let alarm = drawn.iter().any(|c| c.alarm.is_some());
    cw_engine::paragraph::is_dimmed(&confs, closed, alarm)
        .then(|| cw_engine::paragraph::mean_confidence(&confs))
        .flatten()
}

/// The theme a dimmed paragraph is drawn with: the text, the doubtful-character grey and the procedure words have the colour of the
/// dimmed text (`text_dimmed`: `text_faint`, and a colour of its own in the contrast and night palettes, where `text_faint` is
/// too close to `text` to be seen). The callsign colour and its ground stay (decision 2026-12-06: the dimming is no reason to
/// lose the station the operator looks for), and so do the italics of a doubtful character and the colour of the zone warning.
pub fn dimmed_theme(theme: &Theme) -> Theme {
    Theme {
        text: theme.text_dimmed,
        text_dim: theme.text_dimmed,
        proc_word: theme.text_dimmed,
        ..*theme
    }
}

/// A paragraph of this many characters or fewer whose MEAN confidence is below [`NOISE_CONF`] is noise too (RU5-17; the mean, not
/// every character: `UV` with one sure and one doubtful character is the receiver's noise as well, RU6-11).
pub const NOISE_MAX_CHARS: usize = 2;
/// The mean confidence below which one or two characters between two overs are the receiver's noise.
pub const NOISE_CONF: f32 = 0.7;

/// Whether a paragraph is nothing but the receiver's noise: it has characters and every one is `?` (or a space), or it is one or
/// two characters of low confidence (RTTY noise that decoded to a `U` or a `V`, RU5-17). The sign of a gone text is no character.
pub fn is_noise(chars: &[DChar]) -> bool {
    let read = |c: &&DChar| c.text != " " && c.gone().is_none();
    let signs: Vec<&DChar> = chars.iter().filter(read).collect();
    !signs.is_empty()
        && (signs.iter().all(|c| c.text == "?")
            || (signs.len() <= NOISE_MAX_CHARS
                && signs.iter().map(|c| c.confidence).sum::<f32>() / (signs.len() as f32)
                    < NOISE_CONF))
}

/// Whether closed low-confidence transmissions are drawn dimmed now: the setting is on, and the receiver is the neural CW decoder
/// in the single-signal mode (the confidence of the classic decoder and of RTTY has another scale, not measured; the Multi mode shows
/// channels, not transmissions).
pub fn dim_active(setting: bool, applicable: bool) -> bool {
    setting && applicable
}

/// The width of the slot for the sign of a dimmed transmission at the left of the row, points. It is there in every row while dimming
/// is active, so the text starts at the same place in a dimmed and a plain row (nothing jumps when a transmission closes).
pub const DIM_SLOT_W: f32 = 14.0;

/// Paints the sign of a dimmed transmission: a circle with its left half filled (a drawing, not a character: it needs no glyph, is
/// not selected with the text and cannot be mistaken for the `√ ≈` marks of the callsign list). `centre` is its centre.
fn paint_dim_mark(painter: &egui::Painter, centre: egui::Pos2, radius: f32, color: egui::Color32) {
    painter.circle_stroke(centre, radius, egui::Stroke::new(1.3, color));
    let half: Vec<egui::Pos2> = (0..=12)
        .map(|i| {
            let a = std::f32::consts::FRAC_PI_2 + std::f32::consts::PI * i as f32 / 12.0;
            centre + egui::vec2(a.cos(), a.sin()) * radius
        })
        .collect();
    painter.add(egui::Shape::convex_polygon(half, color, egui::Stroke::NONE));
}

/// The mean confidence for the tooltip of the sign: rounded to two decimals (halves up, in `f64` from the exact `f32`, as the page
/// does), and never `0.70`: a dimmed transmission has a mean below 0.7, so a mean that rounds up to it shows `0.69`. The decimal
/// mark is that of the language (`0,69`, `0.69`).
pub fn dim_mean_text(mean: f32) -> String {
    let mut hundredths = (f64::from(mean) * 100.0 + 0.5).floor();
    if mean < cw_engine::paragraph::DIM_BELOW {
        hundredths = hundredths.min(69.0);
    }
    let text = format!("{:.2}", hundredths / 100.0);
    if crate::strings::lang().decimal_comma() {
        text.replace('.', ",")
    } else {
        text
    }
}

/// The longest line of the text in characters (T23.14: a long reading in one column is read as a text, not scanned across the window).
pub const READ_COLUMN_CHARS: f32 = 60.0;

/// Width of the sender label column in the ragchew transcript: 10 characters of the small
/// monospace font (12 points, advance about 0.6 of the size) and a little room.
pub const SENDER_COLUMN_W: f32 = SENDER_CHARS as f32 * 7.4;

/// Distance of the baseline from the top of a line of the monospace font, as a fraction of its size (egui 0.37 Hack: about 0.95 at 12 to 48 points,
/// measured, not the 0.8 of the font's metrics; checked against the real galley in the tests). The exchange card uses the same value to put its smaller values on the baseline of the zone.
pub const BASELINE_RATIO: f32 = 0.95;

/// The size of the captions of a row (time, sender), points; the word that stands for a gone text (T67.7) has it too.
pub const CAPTION_PT: f32 = 12.0;

/// Space above a caption (time, sender) so that its baseline meets the baseline of a line of `size` points (U4).
pub fn caption_drop(size: f32) -> f32 {
    ((size - CAPTION_PT) * BASELINE_RATIO).max(0.0)
}

/// How many characters of a sender label fit its column.
pub const SENDER_CHARS: usize = 10;

/// `label` cut to `max` characters, ending in `…` when something was dropped.
pub fn truncate_label(label: &str, max: usize) -> String {
    if label.chars().count() <= max {
        return label.to_string();
    }
    let mut s: String = label.chars().take(max.saturating_sub(1)).collect();
    s.push('…');
    s
}

/// The sender of a transmission from its text (`None` when the text does not say). A word that is still being sent (`word_open`) is not read: half
/// a callsign is another callsign (as on the page).
pub fn sender_of(spans: &[Span], word_open: bool) -> Option<String> {
    let text = spans.iter().filter(|s| !s.gone && !s.sup);
    let text: String = text.map(|s| s.text.as_str()).collect();
    let mut words: Vec<&str> = text.split_whitespace().collect();
    if word_open && !text.ends_with(char::is_whitespace) {
        words.pop();
    }
    cw_lang::qsonotes::paragraph_sender(&words)
}

/// Whether any paragraph of `texts` (the characters to draw for each paragraph of each channel) says who sends it: only
/// then the transcript keeps the column of the sender labels.
pub fn any_sender_label(texts: &[Vec<Vec<DChar>>]) -> bool {
    texts.iter().flatten().any(|chars| {
        let line: String = chars.iter().map(|c| c.text.as_str()).collect();
        let words: Vec<&str> = line.split_whitespace().collect();
        cw_lang::qsonotes::paragraph_sender(&words).is_some()
    })
}

/// True when the End key takes the transcript to the newest text: it was pressed and no text field is being edited (a focused
/// button does not keep the key, a text field does; L8-e1).
pub fn end_key_jumps(end_pressed: bool, text_edit_focused: bool) -> bool {
    end_pressed && !text_edit_focused
}

/// Draws the transcript of `channels` (all of them, or only `only`), newest at the bottom.
/// Returns the callsign the operator clicked, if any.
pub fn show_transcript(
    ui: &mut egui::Ui,
    view: &mut TranscriptView,
    channels: &[ChannelView],
    only: Option<u32>,
    cx: &TranscriptCtx,
) -> Option<String> {
    let (policy, revised, theme, size) = (cx.policy, cx.revised, cx.theme, cx.size);
    let shown: Vec<ChannelView> = channels
        .iter()
        .filter(|c| only.is_none_or(|id| c.id == id))
        .cloned()
        .collect();
    let paras = paragraphs(&shown, cx.clock);
    // the newest paragraph of each channel: its last word may still be on the air
    let mut newest: Vec<Option<usize>> = vec![None; shown.len()];
    for (i, p) in paras.iter().enumerate() {
        newest[p.view] = Some(i);
    }
    if paras.len() < view.last_len {
        view.new_count = 0;
    }
    let added = paras.len().saturating_sub(view.last_len);
    view.last_len = paras.len();
    view.new_count = follow_state(view.new_count, view.at_bottom, added);
    let mut texts: Vec<Vec<Vec<DChar>>> = Vec::new();
    for (i, ch) in shown.iter().enumerate() {
        let mine: Vec<&Paragraph> = paras.iter().filter(|p| p.view == i).collect();
        let mut chars = lined_chars(
            ch,
            &mine,
            revised,
            cx.highlights,
            cx.turns,
            ch.stamp.filter(|_| cx.lines),
        );
        chars.iter_mut().for_each(one_space_beside_signs);
        texts.push(chars);
    }
    let rows = paragraph_rows(&paras, &texts);
    // where the settled text of each channel ends (T48.5): the paragraph that holds its first dimmed character gets a thin line before it
    let boundary: Vec<Option<usize>> = texts
        .iter()
        .map(|paras| boundary_paragraph(paras))
        .collect();
    if end_key_jumps(
        ui.input(|i| i.key_pressed(egui::Key::End)),
        ui.ctx().text_edit_focused(),
    ) {
        view.jump = true;
    }
    // the column of the senders is there from the start, as on the page: opened by the first callsign it would move the text that is being read (T67.30).
    // In RTTY, whose texts have two senders in a paragraph, it exists only when some paragraph has a label (L6-B3)
    let label_column = cx.sender_labels
        && (!cx.hide_noise || {
            let key = [
                paras.len(),
                texts.iter().flatten().map(Vec::len).sum::<usize>(),
                // (a revision may put a callsign in the place of as many other letters)
                shown
                    .iter()
                    .filter(|_| revised)
                    .map(|c| c.revisions.len())
                    .sum::<usize>(),
            ];
            let by_text = match view.labels {
                Some((k, any)) if k == key => any,
                _ => {
                    let any = any_sender_label(&texts);
                    view.labels = Some((key, any));
                    any
                }
            };
            // a paragraph sent while the radio's PTT was on is the operator's own whatever it says (T40.9)
            by_text
                || (!cx.tx.is_empty()
                    && paras.iter().any(|p| cx.tx.overlaps(p.t_start_s, p.t_end_s)))
        });
    let width = ui.available_width();
    if (width - view.width).abs() > 0.5
        || view.heights.len() != paras.len()
        || view.dim_slot != cx.dim_low_confidence
    {
        view.heights.clear();
        view.width = width;
        view.dim_slot = cx.dim_low_confidence;
    }
    let mut heights = vec![0.0f32; paras.len()];
    let jump = std::mem::take(&mut view.jump);
    let goto = view
        .goto
        .take()
        .and_then(|(c, t)| goto_paragraph(&paras, c, t))
        // a paragraph without a row of its own (the alarm was for what nobody sent): the row that stands for it
        .map(|i| match rows[i] {
            Row::Told(row) => row,
            _ => i,
        });
    let known = view.heights.len() == paras.len();
    let old_heights = view.heights.clone();
    let mut clicked = None;
    let out = egui::ScrollArea::vertical()
        // a place of its own: without it the text of one signal took over the place of the table of "Many", which is at its top
        .id_salt(("transcript", only))
        .auto_shrink([false, false])
        .stick_to_bottom(true)
        // the jump to the newest row is made at once: while an animated one lasts, the view does not stay at the end, and the rows that come then leave it behind
        .animated(!jump)
        .show_viewport(ui, |ui, viewport| {
            let visible = if known {
                visible_range(&old_heights, viewport.min.y - 40.0, viewport.max.y + 40.0)
            } else {
                0..paras.len()
            };
            let mut next = vec![0usize; shown.len()];
            let mut div = 0;
            for (i, p) in paras.iter().enumerate() {
                let k = next[p.view];
                next[p.view] += 1;
                if known && !visible.contains(&i) && goto != Some(i) {
                    ui.add_space(old_heights[i]);
                    heights[i] = old_heights[i];
                    // the divider lines before this paragraph are part of its measured height
                    while div < cx.dividers.len() && cx.dividers[div].t_s <= p.t_start_s {
                        div += 1;
                    }
                    continue;
                }
                let y0 = ui.cursor().top();
                while div < cx.dividers.len() && cx.dividers[div].t_s <= p.t_start_s {
                    draw_divider(ui, &cx.dividers[div].text, theme);
                    div += 1;
                }
                let ch = &shown[p.view];
                // the last word of the channel is finished by its pause (T34.31, `ChannelView::word_open`)
                let last_complete = newest[p.view] != Some(i) || !ch.unfinished();
                let lines = match &rows[i] {
                    Row::Told(_) => Vec::new(),
                    Row::Sign { raw, .. } => vec![vec![gone_span(raw, true)]],
                    Row::Text => {
                        let pieces = line_pieces(&texts[p.view][k]);
                        let last = pieces.len().saturating_sub(1);
                        (pieces.into_iter().enumerate())
                            .map(|(j, piece)| {
                                let complete = j < last || last_complete;
                                classified_spans(piece, &ch.revisions, policy, complete)
                            })
                            .filter(|spans| !spans.is_empty())
                            .collect()
                    }
                };
                if lines.is_empty() || (cx.hide_noise && is_noise(&texts[p.view][k])) {
                    heights[i] = ui.cursor().top() - y0;
                    continue;
                }
                // the receiver of the paragraph when it began decides, not the receiver of now
                let dim = if cx.dim_low_confidence && cx.dim_scope.at(p.t_start_s) {
                    dim_mean(
                        ch,
                        p,
                        newest[p.view] != Some(i),
                        &texts[p.view][k],
                        cx.now_s,
                        revised,
                    )
                } else {
                    None
                };
                let marked = |p: &Paragraph| {
                    let covers = |m: &f64| crate::session::mark_covers(*m, p.t_start_s, p.t_end_s);
                    cx.marks.iter().any(covers)
                };
                let told = |j: usize| rows[j] == Row::Told(i) && marked(&paras[j]);
                let last_told = match &rows[i] {
                    Row::Sign { last, .. } => Some(*last),
                    _ => None,
                };
                let look = RowLook {
                    label_column,
                    quiet: last_told.is_some(),
                    dim,
                    at_boundary: boundary[p.view] == Some(k),
                    marked: marked(p) || (i + 1..=last_told.unwrap_or(i)).any(told),
                    word_open: !last_complete,
                };
                let (r, c) = draw_paragraph(ui, p, &lines, cx, look);
                if c.is_some() {
                    clicked = c;
                }
                heights[i] = ui.cursor().top() - y0;
                if goto == Some(i) {
                    r.scroll_to_me(Some(egui::Align::Center));
                }
            }
            while div < cx.dividers.len() {
                draw_divider(ui, &cx.dividers[div].text, theme);
                div += 1;
            }
            if jump {
                ui.scroll_to_cursor(Some(egui::Align::BOTTOM));
            }
        });
    view.heights = heights;
    let bottom = out.state.clamped_offset().y + out.inner_rect.height();
    view.at_bottom = bottom >= out.content_size.y - 2.0;
    if view.at_bottom {
        view.new_count = 0;
    }
    if view.new_count > 0 {
        let pos = out.inner_rect.right_bottom() - egui::vec2(12.0, 12.0);
        egui::Area::new(egui::Id::unique(("new-text", only)))
            .order(egui::Order::Foreground)
            .pivot(egui::Align2::RIGHT_BOTTOM)
            .fixed_pos(pos)
            .show(ui.ctx(), |ui| {
                let label = fill(txt().new_paragraphs, &[&view.new_count.to_string()]);
                if ui
                    .add(egui::Button::new(label).fill(theme.bg_widget))
                    .on_hover_text(txt().new_paragraphs_tip)
                    .clicked()
                {
                    view.jump = true;
                }
            });
    }
    let _ = size;
    clicked
}

/// The lines of a paragraph as they are drawn ([`DChar::begins`]), without the space at the end of a line that another one follows.
fn line_pieces(chars: &[DChar]) -> Vec<&[DChar]> {
    let mut starts: Vec<usize> = (0..chars.len())
        .filter(|&i| i > 0 && chars[i].begins)
        .collect();
    starts.push(chars.len());
    let mut from = 0;
    let mut out = Vec::with_capacity(starts.len());
    for to in starts {
        let mut end = to;
        while to < chars.len() && end > from && chars[end - 1].text == " " {
            end -= 1;
        }
        out.push(&chars[from..end]);
        from = to;
    }
    out
}

/// The index of the paragraph of a channel (among the channel's paragraphs, `texts` being their characters) that holds the first
/// dimmed character, i.e. where the settled text ends (T48.5); `None` when the channel has no dimmed text.
pub fn boundary_paragraph(texts: &[Vec<DChar>]) -> Option<usize> {
    texts.iter().position(|chars| {
        chars
            .iter()
            .any(|c| c.unsettled && c.mark.is_none() && !c.text.trim().is_empty())
    })
}

/// The thin vertical line before the first dimmed word (T48.5): a second sign beside the colour, which in some themes is close to the
/// colour of the procedure words. Drawn, not a character: it is in no copy, file, TNC or spot text. `rect` is the label of the word; the
/// line stands just before its first character, one row high, in the dimmed-caption colour of the theme, and never blinks. `below`: the word had no
/// room in the row that was being filled ([`crate::textpanel::goes_below`]); its label begins in that row all the same, and the word in the next one.
pub fn paint_boundary(ui: &egui::Ui, rect: egui::Rect, below: bool, size: f32, theme: &Theme) {
    let row = ui.fonts_mut(|f| f.row_height(&egui::FontId::monospace(size)));
    let x = rect.left() - 1.0;
    let top = if below {
        rect.bottom() - row
    } else {
        rect.top()
    };
    ui.painter().line_segment(
        [egui::pos2(x, top), egui::pos2(x, top + row)],
        egui::Stroke::new(1.0, theme.text_dim),
    );
}

/// A thin line of text between paragraphs ("— Contest · CQ WW CW —").
fn draw_divider(ui: &mut egui::Ui, text: &str, theme: &Theme) {
    ui.vertical_centered(|ui| {
        ui.label(egui::RichText::new(text).size(12.0).color(theme.warn));
    });
}

/// What the row of a paragraph has besides its text.
#[derive(Clone, Copy, Debug, Default)]
struct RowLook {
    /// The column of the sender labels is there.
    label_column: bool,
    /// Only the word of a gone text is left in it (T67.7): it is as small as the time, so that the row takes little room.
    quiet: bool,
    /// The mean confidence of a dimmed transmission.
    dim: Option<f32>,
    /// The settled text ends in it (T48.5).
    at_boundary: bool,
    /// The operator marked it, or one that the row stands for, as decoded wrongly.
    marked: bool,
    /// Its last word is still being sent.
    word_open: bool,
}

/// Draws one line of a paragraph, which wraps where it has no room; returns the callsign clicked in it. `at_boundary`: the settled text ends in this line or in one
/// after it; false when this line had the mark.
fn draw_line(
    ui: &mut egui::Ui,
    spans: &[Span],
    cx: &TranscriptCtx,
    size: f32,
    text_theme: &Theme,
    at_boundary: &mut bool,
) -> Option<String> {
    let mut clicked = None;
    let segs = crate::textpanel::without_row_start_spaces(segments_marked(spans, *at_boundary));
    // the thin line before the first dimmed word, drawn at the left edge of the label that holds that word and nothing else
    let mark = if *at_boundary {
        boundary_segment(&segs)
    } else {
        None
    };
    *at_boundary &= mark.is_none();
    if let [Segment::Job(only)] = segs.as_slice() {
        let job = layout_job(only, size, text_theme);
        let r = ui.add(egui::Label::new(job).wrap().selectable(true));
        if mark.is_some() {
            paint_boundary(ui, r.rect, false, size, text_theme);
        }
        return None;
    }
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        let mono = egui::FontId::monospace(size);
        let space = ui.fonts_mut(|f| f.glyph_width(&mono, ' '));
        for (si, seg) in segs.iter().enumerate() {
            if crate::textpanel::gap_has_no_room(ui, seg, size, text_theme) {
                continue;
            }
            let below = mark == Some(si) && crate::textpanel::goes_below(ui, seg, size, text_theme);
            match seg {
                Segment::Job(v) => {
                    let r =
                        ui.add(egui::Label::new(layout_job(v, size, text_theme)).selectable(true));
                    if mark == Some(si) {
                        paint_boundary(ui, r.rect, below, size, text_theme);
                    }
                }
                Segment::Hovered(s) => {
                    // the sign of a gone text has the room of one space on each side, that of the text or its own, and is not selected
                    let beside =
                        |i: usize, start: bool| segs.get(i).is_some_and(|x| !x.has_space(start));
                    let room = |none: bool| if s.gone && none { space } else { 0.0 };
                    ui.add_space(room(si > 0 && beside(si - 1, false)));
                    let r = ui.add(
                        egui::Label::new(layout_job(std::slice::from_ref(s), size, text_theme))
                            .selectable(!s.gone),
                    );
                    ui.add_space(room(beside(si + 1, true)));
                    if mark == Some(si) {
                        paint_boundary(ui, r.rect, below, size, text_theme);
                    }
                    if let Some(h) = &s.hover {
                        r.on_hover_text(h);
                    }
                }
                Segment::Call(call, v) => {
                    let alts = hover_lines(v);
                    let r = ui
                        .add(
                            egui::Label::new(layout_job(v, size, text_theme))
                                .sense(egui::Sense::CLICK),
                        )
                        .on_hover_cursor(egui::CursorIcon::PointingHand);
                    let mut tip = txt().call_click_tip.to_string();
                    if let Some(place) = cx.cty.and_then(|t| call_place(t, call)) {
                        tip = format!("{place}\n{tip}");
                    }
                    if mark == Some(si) {
                        paint_boundary(ui, r.rect, below, size, text_theme);
                    }
                    if !alts.is_empty() {
                        tip = format!("{}\n{tip}", alts.join("\n"));
                    }
                    if r.on_hover_text(tip).clicked() {
                        clicked = Some(call.clone());
                    }
                }
            }
        }
    });
    clicked
}

/// Draws one paragraph, its `lines` one under another; returns its response and the callsign clicked in it.
fn draw_paragraph(
    ui: &mut egui::Ui,
    p: &Paragraph,
    lines: &[Vec<Span>],
    cx: &TranscriptCtx,
    look: RowLook,
) -> (egui::Response, Option<String>) {
    let RowLook {
        label_column,
        quiet,
        dim,
        at_boundary,
        marked,
        word_open,
    } = look;
    let theme = cx.theme;
    let size = if quiet { CAPTION_PT } else { cx.size };
    // the text of a dimmed paragraph has the faint colours; the time column and the label keep the theme's
    let dimmed = dim.map(|_| dimmed_theme(theme));
    let text_theme = dimmed.as_ref().unwrap_or(theme);
    let avail = ui.available_width();
    let mut clicked = None;
    let r = ui
        .horizontal_top(|ui| {
            // the sign of a dimmed transmission: a slot of its own, in every row while dimming is active (also without the time column)
            let slot_w = if cx.dim_low_confidence {
                DIM_SLOT_W
            } else {
                0.0
            };
            if cx.dim_low_confidence {
                let (slot, _) =
                    ui.allocate_exact_size(egui::vec2(DIM_SLOT_W, 0.0), egui::Sense::hover());
                if let Some(mean) = dim {
                    let line = size * 1.25;
                    let rect = egui::Rect::from_min_size(slot.min, egui::vec2(DIM_SLOT_W, line));
                    let radius = (size * 0.2).clamp(3.5, 6.0);
                    let centre =
                        egui::pos2(rect.left() + DIM_SLOT_W / 2.0, rect.top() + line * 0.55);
                    paint_dim_mark(ui.painter(), centre, radius, theme.dim_mark());
                    let tip = fill(txt().dim_row_tip, &[&dim_mean_text(mean)]);
                    let id = egui::Id::unique(("dim-mark", p.channel, p.t_start_s.to_bits()));
                    ui.interact(rect, id, egui::Sense::hover())
                        .on_hover_text(tip);
                }
            }
            let time_w = if cx.show_time { TIME_COLUMN_W } else { 0.0 };
            if cx.show_time {
                ui.allocate_ui(egui::vec2(TIME_COLUMN_W, 0.0), |ui| {
                    ui.set_width(TIME_COLUMN_W);
                    // the small caption stands on the baseline of the line text, not at the top of the row (as the page's baseline alignment)
                    ui.vertical(|ui| {
                        ui.add_space(caption_drop(size));
                        ui.horizontal_top(|ui| {
                            ui.label(
                                egui::RichText::new(clock_text(p))
                                    .size(CAPTION_PT)
                                    .monospace()
                                    .color(theme.text_faint),
                            );
                            if marked {
                                ui.label(
                                    egui::RichText::new("✎").size(CAPTION_PT).color(theme.warn),
                                )
                                .on_hover_text(txt().mark_margin_tip);
                            }
                        });
                    });
                });
            }
            // the sender label has a column of its own, so that the text starts at the same
            // place in every paragraph; without labels (contest, DX) there is no column
            let label_w = if label_column { SENDER_COLUMN_W } else { 0.0 };
            if label_column {
                ui.allocate_ui(egui::vec2(SENDER_COLUMN_W, 0.0), |ui| {
                    ui.set_width(SENDER_COLUMN_W);
                    ui.vertical(|ui| {
                        ui.add_space(caption_drop(size));
                        let own_tx = cx.tx.overlaps(p.t_start_s, p.t_end_s);
                        if let Some(sender) =
                            sender_of(&lines.concat(), word_open).or(own_tx.then(String::new))
                        {
                            let mine = own_tx
                                || (!cx.my_call.trim().is_empty()
                                    && sender.eq_ignore_ascii_case(cx.my_call.trim()));
                            let (label, color) = if mine {
                                (txt().sender_me.to_string(), theme.mycall_fg)
                            } else {
                                // the other senders are a caption (T23.14): dim, so that the words of the text stand out
                                (sender, theme.text_dim)
                            };
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(truncate_label(&label, SENDER_CHARS))
                                        .size(CAPTION_PT)
                                        .monospace()
                                        .color(color),
                                )
                                .wrap_mode(egui::TextWrapMode::Truncate),
                            );
                        }
                    });
                });
            }
            let columns = usize::from(cx.show_time)
                + usize::from(label_column)
                + usize::from(cx.dim_low_confidence);
            // the text column is at most 60 characters wide, as a long reading is read as a text (T23.14: 0.6 em a character)
            let text_max = READ_COLUMN_CHARS * 0.6 * size;
            let w =
                (avail - slot_w - time_w - label_w - ui.spacing().item_spacing.x * columns as f32)
                    .min(text_max)
                    .max(60.0);
            ui.allocate_ui(egui::vec2(w, 0.0), |ui| {
                ui.set_width(w);
                // a line of pieces is at least as high as a button and its letters stand at the bottom: they would be below the time
                ui.spacing_mut().interact_size.y = 0.0;
                // the settled text ends in one of them
                let mut at_boundary = at_boundary;
                let mut line = |ui: &mut egui::Ui, spans: &[Span]| {
                    let call = draw_line(ui, spans, cx, size, text_theme, &mut at_boundary);
                    if call.is_some() {
                        clicked = call;
                    }
                };
                match lines {
                    [only] => line(ui, only),
                    _ => {
                        ui.vertical(|ui| lines.iter().for_each(|spans| line(ui, spans)));
                    }
                }
            });
        })
        .response;
    (r, clicked)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::revision::AppliedRevision;

    /// Baseline of a one-line monospace galley of `size` points, from the top of the line.
    fn real_baseline(ctx: &egui::Context, size: f32) -> f32 {
        let mut y = f32::NAN;
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            let g = ui.painter().layout_no_wrap(
                "A".to_string(),
                egui::FontId::monospace(size),
                egui::Color32::WHITE,
            );
            y = g.rows[0].pos.y + g.rows[0].glyphs[0].pos.y;
        });
        out.textures_delta.clear();
        y
    }

    #[test]
    fn caption_drop_matches_the_real_baselines_of_the_font() {
        let ctx = egui::Context::default();
        let small = real_baseline(&ctx, 12.0);
        for size in [16.0_f32, 24.0, 36.0, 48.0] {
            let real = real_baseline(&ctx, size) - small;
            assert!(
                (caption_drop(size) - real).abs() <= 1.0,
                "size {size}: drop {} against the real {real}",
                caption_drop(size)
            );
        }
        assert!(caption_drop(10.0).abs() < 1e-6);
        assert!(caption_drop(12.0).abs() < 1e-6);
    }
    use cw_core::decoder::DecodedChar;
    use cw_core::token::encode;

    /// Adds the revision of the characters `raw` between the two times to the channel.
    fn revise(v: &mut ChannelView, (from, to): (f64, f64), raw: &str, ctx: &str, second: bool) {
        // (with the spaces at the ends, as the engine writes them; `encode` drops them)
        let tokens = |s: &str| -> Vec<u8> {
            let of = |c: char| tok(&c.to_string()).first().copied().unwrap_or(SPACE);
            s.chars().map(of).collect()
        };
        let mut r = AppliedRevision {
            t_start: from,
            t_end: to,
            raw: raw.into(),
            raw_tokens: tokens(raw),
            ctx_tokens: tokens(ctx),
            second,
            ..Default::default()
        };
        assert!(r.place(&v.chars), "the raw text is there");
        v.revisions.push(r);
    }

    fn view(id: u32, times: &[f64]) -> ChannelView {
        ChannelView {
            id,
            freq_hz: 600.0,
            wpm: None,
            measured: false,
            stamp: None,
            chars: times
                .iter()
                .map(|&t| DecodedChar::new(encode("E").unwrap()[0], t, 1.0))
                .collect(),
            revisions: Vec::new(),
            zone_marks: Vec::new(),
            gaps: Vec::new(),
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

    fn tok(s: &str) -> Vec<u8> {
        encode(s).unwrap()
    }

    /// T67.69: the letters of a first word without its beginning have no callsign colour, before a revision and after it; the next word may have it.
    #[test]
    fn the_first_word_without_its_beginning_has_not_the_look_of_a_callsign() {
        let plain = |v: &ChannelView| {
            let paras = paragraphs(std::slice::from_ref(v), None);
            let refs: Vec<&Paragraph> = paras.iter().collect();
            let texts = paragraph_chars(v, &refs, true, &[], &FastTurns::default());
            let of = |c: &DChar| if c.turned { "-" } else { "+" };
            texts.iter().flatten().map(of).collect::<String>()
        };
        let mut v = view_of("L1ABC DL1XYZ");
        assert_eq!(plain(&v), "++++++++++++");
        v.cut_start_s = Some(v.chars[4].time_s);
        assert_eq!(plain(&v), "-----+++++++");
        // (the mark after the first letters only: the word goes on)
        v.cut_start_s = Some(v.chars[1].time_s);
        assert_eq!(plain(&v), "-----+++++++");
        // T44.43: a word in the middle that a hole in the sound cut
        let mut v = view_of("L1ABC DL1XYZ K");
        for (i, c) in v.chars.iter_mut().enumerate() {
            c.time_s = 1.0 + 0.1 * i as f64;
        }
        v.cuts = vec![v.chars[6].time_s];
        assert_eq!(plain(&v), "++++++------++");
    }

    /// T48.5b: the line that marks where the settled text ends is in the first paragraph of the channel that has dimmed text.
    #[test]
    fn the_boundary_is_in_the_first_paragraph_with_dimmed_text() {
        let d = |text: &str, unsettled: bool| DChar {
            text: text.into(),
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
        let settled = vec![d("C", false), d("Q", false)];
        let tail = vec![d("C", false), d(" ", true), d("K", true)];
        let all = vec![d("A", true)];
        assert_eq!(boundary_paragraph(&[]), None);
        assert_eq!(boundary_paragraph(std::slice::from_ref(&settled)), None);
        assert_eq!(
            boundary_paragraph(&[settled.clone(), tail.clone()]),
            Some(1)
        );
        assert_eq!(boundary_paragraph(&[all.clone(), tail]), Some(0));
        // dimmed spaces alone are not a place to draw at
        assert_eq!(
            boundary_paragraph(&[vec![d("A", false), d(" ", true)]]),
            None
        );
    }

    #[test]
    fn end_jumps_unless_a_text_field_is_edited() {
        assert!(end_key_jumps(true, false));
        assert!(!end_key_jumps(true, true));
        assert!(!end_key_jumps(false, false));
    }

    #[test]
    fn a_pause_of_2_9_seconds_does_not_split_but_3_1_does() {
        let p = paragraphs(&[view(0, &[1.0, 3.9])], None);
        assert_eq!(p.len(), 1);
        let p = paragraphs(&[view(0, &[1.0, 4.1])], None);
        assert_eq!(p.len(), 2);
        assert_eq!(p[0].range, 0..1);
        assert_eq!(p[1].range, 1..2);
    }

    #[test]
    fn spaces_inserted_in_a_quiet_break_do_not_hide_it() {
        let mut v = view(0, &[1.0, 3.4, 5.0]);
        v.chars[1].token = SPACE;
        let p = paragraphs(std::slice::from_ref(&v), None);
        assert_eq!(p.len(), 2, "{p:?}");
        assert_eq!(
            p[0].range,
            0..2,
            "the space stays with the earlier paragraph"
        );
        assert_eq!(p[1].range, 2..3);
        // a paragraph made of spaces only is not a paragraph
        let mut w = view(0, &[1.0, 2.0]);
        w.chars[0].token = SPACE;
        w.chars[1].token = SPACE;
        assert!(paragraphs(&[w], None).is_empty());
    }

    #[test]
    fn the_copy_has_no_spaces_at_the_end_of_a_line() {
        // the CR and LF of RTTY are spaces at the end of a line; the copy leaves them out
        // K CR LF T U CR LF (times of the characters, a break is a space with `line_break`)
        let mut v = view(0, &[1.0, 1.1, 1.2, 2.0, 2.1, 2.2, 2.3]);
        for i in [1, 2, 5, 6] {
            v.chars[i].token = SPACE;
            v.chars[i].line_break = true;
        }
        v.chars[0].token = encode("K").unwrap()[0];
        v.chars[3].token = encode("T").unwrap()[0];
        v.chars[4].token = encode("U").unwrap()[0];
        let text = copy_text(&[v], None, &Policy::default(), false, &[]);
        assert!(!text.is_empty());
        for line in text.lines() {
            assert_eq!(line, line.trim_end(), "{line:?}");
        }
    }

    #[test]
    fn an_rtty_line_break_starts_a_new_paragraph_at_the_next_letter() {
        // A B CR LF C : the break spaces stay with the earlier paragraph; two breaks are one
        let mut v = view(0, &[1.0, 1.2, 1.4, 1.6, 1.8]);
        for i in [2, 3] {
            v.chars[i].token = SPACE;
            v.chars[i].line_break = true;
        }
        let p = paragraphs(std::slice::from_ref(&v), None);
        assert_eq!(p.len(), 2, "{p:?}");
        assert_eq!(p[0].range, 0..4);
        assert_eq!(p[1].range, 4..5);
        // a break before any letter, or one that is not a break, divides nothing
        let mut w = view(0, &[1.0, 1.2, 1.4]);
        w.chars[0].token = SPACE;
        w.chars[0].line_break = true;
        w.chars[1].token = SPACE;
        assert_eq!(paragraphs(std::slice::from_ref(&w), None).len(), 1);
    }

    #[test]
    fn channels_never_share_a_paragraph() {
        let p = paragraphs(&[view(0, &[1.0, 1.5]), view(1, &[1.2, 1.7])], None);
        assert_eq!(p.len(), 2);
        assert_eq!((p[0].channel, p[1].channel), (0, 1));
        assert!(paragraphs(&[], None).is_empty());
        assert!(paragraphs(&[view(0, &[])], None).is_empty());
    }

    #[test]
    fn utc_and_stream_clocks() {
        let p = paragraphs(&[view(0, &[3725.0])], Some(&1_700_000_000.0.into()));
        assert_eq!(clock_text(&p[0]), utc_hms(1_700_003_725.0));
        let q = paragraphs(&[view(0, &[65.0])], None);
        assert_eq!(clock_text(&q[0]), "01:05");
    }

    #[test]
    fn trimming_old_characters_keeps_ranges_valid() {
        let mut v = view(0, &[1.0, 1.5, 10.0, 10.5, 20.0]);
        let before = paragraphs(std::slice::from_ref(&v), None);
        assert_eq!(before.len(), 3);
        v.chars.drain(..3); // the prune of the window drops the oldest characters
        let after = paragraphs(std::slice::from_ref(&v), None);
        assert_eq!(after.len(), 2);
        assert_eq!(after[0].range, 0..1);
        assert_eq!(after[1].range, 1..2);
        assert!(after.iter().all(|p| p.range.end <= v.chars.len()));
    }

    #[test]
    fn a_revision_across_a_paragraph_boundary_is_kept_whole() {
        let mut v = view(0, &[1.0, 1.5, 10.0, 10.5]);
        revise(&mut v, (0.9, 10.6), "EEEE", "TTTT", false);
        let paras = paragraphs(std::slice::from_ref(&v), None);
        assert_eq!(paras.len(), 2);
        let refs: Vec<&Paragraph> = paras.iter().collect();
        let texts = paragraph_chars(&v, &refs, true, &[], &FastTurns::default());
        let joined: Vec<String> = texts
            .iter()
            .map(|t| t.iter().map(|c| c.text.as_str()).collect::<String>())
            .collect();
        assert_eq!(joined, vec!["TTTT".to_string(), String::new()]);
        // without the context the raw text is split as the pause says
        let raw = paragraph_chars(&v, &refs, false, &[], &FastTurns::default());
        assert_eq!(raw[0].len() + raw[1].len(), 4);
        assert_eq!(raw[0].len(), 2);
    }

    #[test]
    fn a_paragraph_of_question_marks_is_noise_and_one_with_a_letter_is_not() {
        let d = |t: &str| DChar {
            text: t.to_string(),
            confidence: 0.1,
            rev: None,
            changed: false,
            mark: None,
            alarm: None,
            unsettled: false,
            turned: false,
            begins: false,
            alt: None,
            second: None,
        };
        assert!(is_noise(&[d("?"), d("?"), d(" "), d("?")]));
        assert!(!is_noise(&[d("G"), d("?"), d("?")]), "a letter is a signal");
        assert!(!is_noise(&[]), "nothing is not noise, it is nothing");
        // RU5-17: one or two characters of low confidence are noise, a confident one is not
        assert!(is_noise(&[d("U")]) && is_noise(&[d("V"), d(" "), d("F")]));
        let mut sure = d("U");
        sure.confidence = 0.9;
        assert!(!is_noise(&[sure.clone()]));
        // RU6-11: one sure and one doubtful character (`UV`) are noise by their mean; two sure ones are a word
        let mut doubtful = d("V");
        doubtful.confidence = 0.3;
        assert!(is_noise(&[sure.clone(), doubtful]));
        let mut also = d("K");
        also.confidence = 0.95;
        assert!(!is_noise(&[sure.clone(), also]));
        assert!(
            !is_noise(&[sure.clone(), d(" "), sure.clone(), sure]),
            "three characters are never noise by this rule"
        );
        assert!(!is_noise(&[d(" ")]));
        // the sign of a gone text is no character that would make the one beside it sure (T67.7)
        let mut sign = d("");
        sign.confidence = 1.0;
        sign.second = Some(SecondMark::Gone("T".into()));
        assert!(!is_noise(std::slice::from_ref(&sign)));
        assert!(is_noise(&[d("E"), sign]));
    }

    #[test]
    fn a_revision_of_a_new_transmission_is_not_pulled_into_the_paragraph_before_by_a_space() {
        // PR-1: the partner ends with <KN>, 14 s later the next transmission begins; the decoder stamped the space of the quiet break
        // with the time of the first letter of the new transmission, and the revision of that transmission starts there
        let mut v = view(0, &[1.0, 1.5, 15.5, 15.5, 16.0, 16.5]);
        v.chars[2].token = SPACE;
        revise(&mut v, (15.5, 16.6), "EEE", "TTT", false);
        let paras = paragraphs(std::slice::from_ref(&v), None);
        assert_eq!(paras.len(), 2, "the pause is a paragraph boundary");
        let refs: Vec<&Paragraph> = paras.iter().collect();
        let t = paragraph_chars(&v, &refs, true, &[], &FastTurns::default());
        let text = |k: usize| t[k].iter().map(|c| c.text.as_str()).collect::<String>();
        assert_eq!(text(0), "EE", "the earlier transmission is whole and alone");
        assert_eq!(text(1), "TTT", "the revised one starts its own paragraph");
    }

    /// T67.7: a second opinion of nothing leaves its paragraph with one sign, the only thing drawn in it; the copied text has no line for it.
    /// The paragraphs before and after keep their text.
    #[test]
    fn a_paragraph_that_an_empty_second_opinion_took_the_text_of_shows_a_sign_and_is_not_copied() {
        let mut v = view(0, &[1.0, 1.5, 10.0, 10.5, 20.0, 20.5]);
        revise(&mut v, (10.0, 10.5), "EE", "", true);
        let paras = paragraphs(std::slice::from_ref(&v), None);
        assert_eq!(paras.len(), 3, "the raw characters make three paragraphs");
        let refs: Vec<&Paragraph> = paras.iter().collect();
        let t = paragraph_chars(&v, &refs, true, &[], &FastTurns::default());
        let lens: Vec<usize> = t.iter().map(Vec::len).collect();
        assert_eq!(lens, [2, 1, 2]);
        assert_eq!(t[1][0].gone(), Some("EE"));
        let texts = vec![t];
        let sign = Row::Sign {
            raw: "EE".into(),
            last: 1,
        };
        assert_eq!(paragraph_rows(&paras, &texts), [Row::Text, sign, Row::Text]);
        let drawn = classified_spans(&texts[0][1], &v.revisions, &Policy::default(), true);
        assert_eq!(
            drawn,
            [gone_span("EE", false)],
            "the sign is all there is to draw"
        );
        assert_eq!(sender_of(&drawn, false), None);
        let text = copy_text(&[v.clone()], None, &Policy::default(), true, &[]);
        assert_eq!(text, "00:01  EE\n00:20  EE\n");
        // the raw text is still the text of the transmission when the revised one is not shown
        let raw = copy_text(&[v], None, &Policy::default(), false, &[]);
        assert_eq!(raw.lines().count(), 3, "{raw:?}");
    }

    /// T67.7: inside a paragraph the sign stands where the text was, several with nothing between them are one, and the copied text has none.
    #[test]
    fn the_signs_of_gone_texts_in_a_paragraph_stand_where_the_texts_were() {
        let mut v = view(0, &[1.0, 1.5, 2.0, 2.5, 3.0, 3.5, 4.0]);
        revise(&mut v, (1.5, 1.5), "E", "", true);
        revise(&mut v, (2.0, 2.5), "EE", "", true);
        revise(&mut v, (3.5, 3.5), "E", "", true);
        let paras = paragraphs(std::slice::from_ref(&v), None);
        let refs: Vec<&Paragraph> = paras.iter().collect();
        let t = paragraph_chars(&v, &refs, true, &[], &FastTurns::default());
        assert_eq!(t.len(), 1);
        let shown: Vec<_> = t[0].iter().map(|c| (c.text.as_str(), c.gone())).collect();
        let sign = |raw: &'static str| ("", Some(raw));
        let (e, space) = (("E", None), (" ", None));
        assert_eq!(
            shown,
            [e, sign("E\nEE"), space, e, sign("E"), space, e],
            "and a word ends there"
        );
        assert_eq!(paragraph_rows(&paras, &[t]), [Row::Text]);
        let text = copy_text(&[v.clone()], None, &Policy::default(), true, &[]);
        assert_eq!(text, "00:01  E E E\n");
        // B19: a word that a revision took away, by the second opinion or by the context, leaves one space in the copy
        for second in [true, false] {
            let mut v = view_of("QHX E SA6");
            for (i, c) in v.chars.iter_mut().enumerate() {
                c.time_s = 1.0 + 0.1 * i as f64;
            }
            revise(&mut v, (1.4, 1.4), "E", "", second);
            let text = copy_text(&[v.clone()], None, &Policy::default(), true, &[]);
            assert_eq!(text, "00:01  QHX SA6\n");
            let raw = copy_text(&[v], None, &Policy::default(), false, &[]);
            assert_eq!(raw, "00:01  QHX E SA6\n");
        }
        // the mark of a zone between two signs is no text between them, and no space comes before the first letter of a paragraph
        revise(&mut v, (1.0, 1.0), "E", "", true);
        v.zone_marks.push((1.6, "zone".into()));
        let t = paragraph_chars(&v, &refs, true, &[], &FastTurns::default());
        let shown: Vec<_> = t[0].iter().map(|c| (c.text.as_str(), c.gone())).collect();
        let mark = (crate::revision::ZONE_MARK, None);
        assert_eq!(shown, [sign("E\nE\nEE"), mark, e, sign("E"), space, e]);
    }

    /// T67.7: emptied paragraphs of a channel one after another are one row; a text between them, or another channel, starts a new one.
    #[test]
    fn emptied_paragraphs_in_a_row_are_one_row() {
        let mut v = view(0, &[1.0, 10.0, 20.0, 30.0, 40.0]);
        for t in [1.0, 10.0, 30.0, 40.0] {
            revise(&mut v, (t, t), "E", "", true);
        }
        let rows = |views: &[ChannelView]| {
            let paras = paragraphs(views, None);
            let texts: Vec<_> = views
                .iter()
                .enumerate()
                .map(|(i, v)| {
                    let mine: Vec<&Paragraph> = paras.iter().filter(|p| p.view == i).collect();
                    paragraph_chars(v, &mine, true, &[], &FastTurns::default())
                })
                .collect();
            paragraph_rows(&paras, &texts)
        };
        let sign = |raw: &str, last: usize| Row::Sign {
            raw: raw.into(),
            last,
        };
        let (text, told) = (Row::Text, Row::Told);
        let alone = rows(std::slice::from_ref(&v));
        assert_eq!(
            alone,
            [
                sign("E\nE", 1),
                told(0),
                text.clone(),
                sign("E\nE", 4),
                told(3)
            ]
        );
        // a paragraph of another channel at 35 s stands between the last two
        let two = rows(&[v, view(1, &[35.0])]);
        assert_eq!(
            two,
            [
                sign("E\nE", 1),
                told(0),
                text.clone(),
                sign("E", 3),
                text,
                sign("E", 5)
            ]
        );
    }

    /// T67.7: the bar shows the newest paragraph that has a text, of whichever channel; an emptied one only when there is no other.
    #[test]
    fn the_newest_text_passes_over_the_paragraphs_a_second_opinion_emptied() {
        let newest = |views: &[ChannelView], revised: bool| {
            newest_text(views, None, revised, &[], &FastTurns::default()).map(
                |(view, complete, t)| {
                    let text: String = t.iter().map(|c| c.text.as_str()).collect();
                    (view, complete, text)
                },
            )
        };
        let some = |view: usize, complete: bool, text: &str| Some((view, complete, text.into()));
        assert_eq!(newest(&[], true), None, "no channel");
        assert_eq!(newest(&[view(0, &[])], true), None, "no character");
        let mut a = view(0, &[1.0, 1.5, 20.0, 30.0]);
        a.word_open = true;
        let mut b = view(1, &[10.0, 10.5, 10.8]);
        assert_eq!(newest(&[a.clone(), b.clone()], true), some(0, false, "E"));
        // the last transmission of the first channel was nothing: the one before it is whole
        revise(&mut a, (30.0, 30.0), "E", "", true);
        assert_eq!(newest(&[a.clone(), b.clone()], true), some(0, true, "E"));
        // so was the one before it: the text of the other channel is the newest one
        revise(&mut a, (20.0, 20.0), "E", "", true);
        assert_eq!(newest(&[a.clone(), b.clone()], true), some(1, true, "EEE"));
        revise(&mut b, (10.0, 10.8), "EEE", "", true);
        assert_eq!(newest(&[a.clone(), b.clone()], true), some(0, true, "EE"));
        assert_eq!(newest(&[a.clone(), b.clone()], false), some(0, false, "E"));
        // nothing has a text: the newest paragraph with its sign alone
        revise(&mut a, (1.0, 1.5), "EE", "", true);
        assert_eq!(newest(&[a, b], true), some(0, false, ""));
        // the context may empty a paragraph as well, without a sign
        let mut v = view(0, &[1.0, 10.0]);
        revise(&mut v, (10.0, 10.0), "E", "", false);
        assert_eq!(newest(&[v], true), some(0, true, "E"));
    }

    #[test]
    fn a_revision_that_starts_before_its_first_character_stays_with_it() {
        // the revision starts 0.2 s before the second paragraph's first character
        let mut v = view(0, &[1.0, 1.5, 10.0, 10.5]);
        revise(&mut v, (9.8, 10.6), "EE", "TT", false);
        let paras = paragraphs(std::slice::from_ref(&v), None);
        let refs: Vec<&Paragraph> = paras.iter().collect();
        let t = paragraph_chars(&v, &refs, true, &[], &FastTurns::default());
        assert_eq!(
            t[0].iter().map(|c| c.text.as_str()).collect::<String>(),
            "EE"
        );
        assert_eq!(
            t[1].iter().map(|c| c.text.as_str()).collect::<String>(),
            "TT"
        );
    }

    /// T67.79: a word that waits for the next stretch: the revision of the first one ends before it, the second one begins with it.
    #[test]
    fn two_revisions_that_meet_before_a_word_that_has_waited_are_both_shown() {
        let mut v = view(0, &[1.0, 1.5, 2.0, 2.5, 3.0]);
        revise(&mut v, (1.0, 1.984), "EE", "TT ", true);
        revise(&mut v, (2.0, 3.0), "EEE", "ABC", true);
        let paras = paragraphs(std::slice::from_ref(&v), None);
        let refs: Vec<&Paragraph> = paras.iter().collect();
        let t = paragraph_chars(&v, &refs, true, &[], &FastTurns::default());
        let shown: String = t.iter().flatten().map(|c| c.text.as_str()).collect();
        assert_eq!(shown, "TT ABC");
    }

    #[test]
    fn no_paragraph_starts_with_a_space() {
        let mut v = view(0, &[1.0, 10.0, 10.0, 10.5]);
        v.chars[1].token = SPACE; // a space stamped with the time of the next character
        let paras = paragraphs(std::slice::from_ref(&v), None);
        let refs: Vec<&Paragraph> = paras.iter().collect();
        let t = paragraph_chars(&v, &refs, false, &[], &FastTurns::default());
        assert!(
            t.iter().all(|p| p.first().is_none_or(|c| c.text != " ")),
            "{t:?}"
        );
    }

    #[test]
    fn the_copied_text_has_no_runner_up_readings() {
        use crate::textpanel::{AltMode, AltPolicy};
        let mut v = view(0, &[1.0, 1.5, 2.0]);
        // the middle character carries a runner-up
        v.chars[1].alt_token = encode("T").unwrap()[0];
        v.chars[1].alt_prob = 0.4;
        v.chars[1].confidence = 0.5;
        let policy = Policy {
            alt: AltPolicy {
                mode: AltMode::Inline,
                min_prob: 0.25,
                max_conf: 0.9,
            },
            ..Policy::default()
        };
        // the paragraph as drawn has the raised character...
        let paras = paragraphs(std::slice::from_ref(&v), None);
        let refs: Vec<&Paragraph> = paras.iter().collect();
        let chars = paragraph_chars(&v, &refs, false, &[], &FastTurns::default());
        let drawn = classified_spans(&chars[0], &[], &policy, false);
        assert!(drawn.iter().any(|s| s.sup));
        // ... and the text for the clipboard does not
        assert_eq!(copy_text(&[v], None, &policy, false, &[]), "00:01  EEE\n");
    }

    #[test]
    fn copy_all_gives_one_line_per_paragraph() {
        let v = view(0, &[1.0, 1.5, 10.0, 20.0, 20.5, 21.0]);
        let text = copy_text(&[v], None, &Policy::default(), false, &[]);
        assert_eq!(text, "00:01  EE\n00:10  E\n00:20  EEE\n");
    }

    /// T62.3: the copy has the marks of the operator as lines, after the paragraph that began before them, repeated ones within 2 s as one
    /// line with a count; the page's copy has the same lines.
    #[test]
    fn copy_all_has_the_marks_as_lines_between_the_paragraphs() {
        crate::strings::with_lang(crate::strings::Lang::En, || {
            let v = view(0, &[1.0, 1.5, 10.0, 20.0, 20.5, 21.0]);
            let text = copy_text(
                &[v],
                None,
                &Policy::default(),
                false,
                &[12.0, 13.0, 15.0, 30.0],
            );
            assert_eq!(
                text,
                "00:01  EE\n00:10  E\n\u{2691} decoded wrongly 00:12 \u{d7}2\n\u{2691} decoded wrongly 00:15\n00:20  EEE\n\u{2691} decoded wrongly 00:30\n"
            );
            // a mark before the first paragraph stands first, and with a clock anchor it is a UTC time
            let v = view(0, &[10.0, 10.5]);
            let text = copy_text(
                &[v],
                Some(&3600.0.into()),
                &Policy::default(),
                false,
                &[2.0],
            );
            assert_eq!(text, "\u{2691} decoded wrongly 01:00:02\n01:00:10  EE\n");
        });
    }

    #[test]
    fn goto_finds_the_paragraph_of_a_channel_and_time() {
        let paras = paragraphs(&[view(0, &[1.0, 1.5, 10.0, 10.5]), view(1, &[10.2])], None);
        assert_eq!(
            goto_paragraph(&paras, 0, 10.4).map(|i| paras[i].channel),
            Some(0)
        );
        let i = goto_paragraph(&paras, 0, 1.2).unwrap();
        assert_eq!(paras[i].range, 0..2);
        assert_eq!(
            goto_paragraph(&paras, 1, 10.0).map(|i| paras[i].channel),
            Some(1)
        );
        assert_eq!(goto_paragraph(&paras, 0, 50.0), None);
        assert_eq!(goto_paragraph(&paras, 7, 1.2), None);
    }

    #[test]
    fn the_alarm_highlight_reaches_the_characters_and_survives_a_revision() {
        use crate::alert::Highlight;
        use cw_lang::owncall::OwnCallKind;
        let mut v = view(0, &[1.0, 1.5, 2.0]);
        let h = [Highlight {
            channel: 0,
            t_start: 1.5,
            t_end: 2.0,
            kind: OwnCallKind::Exact,
        }];
        let paras = paragraphs(std::slice::from_ref(&v), None);
        let refs: Vec<&Paragraph> = paras.iter().collect();
        let t = paragraph_chars(&v, &refs, false, &h, &FastTurns::default());
        let marks: Vec<bool> = t[0].iter().map(|c| c.alarm.is_some()).collect();
        assert_eq!(marks, vec![false, true, true]);
        // a revision over the whole text: the highlight stays on the characters it was on, not on the whole transmission
        revise(&mut v, (0.9, 2.1), "EEE", "TTT", false);
        let t = paragraph_chars(&v, &refs, true, &h, &FastTurns::default());
        let marks: Vec<bool> = t[0].iter().map(|c| c.alarm.is_some()).collect();
        assert_eq!(marks, vec![false, true, true]);
        // T67.7: the network read the callsign out of a noise: the sign that is left of it is no word of the alarm
        let mut v = view(0, &[1.0, 1.5, 2.0]);
        revise(&mut v, (1.0, 2.0), "EEE", "", true);
        let t = paragraph_chars(&v, &refs, true, &h, &FastTurns::default());
        assert!(t[0].len() == 1 && t[0][0].alarm.is_none(), "{t:?}");
    }

    #[test]
    fn the_new_counter_grows_only_away_from_the_bottom() {
        assert_eq!(follow_state(0, true, 3), 0);
        assert_eq!(follow_state(2, true, 1), 0);
        assert_eq!(follow_state(0, false, 1), 1);
        assert_eq!(follow_state(2, false, 3), 5);
        assert_eq!(follow_state(2, false, 0), 2);
    }

    #[test]
    fn long_sender_labels_are_cut_with_an_ellipsis() {
        assert_eq!(truncate_label("DL1ABC", 10), "DL1ABC");
        assert_eq!(truncate_label("DL1ABC/QRP", 10), "DL1ABC/QRP");
        assert_eq!(truncate_label("DL1ABC/QRPP", 10), "DL1ABC/QR…");
        assert_eq!(truncate_label("żółćżółćżółć", 5), "żółć…");
        assert_eq!(truncate_label("", 3), "");
        // the column holds the ten characters at about 7.2 points each
        assert!((SENDER_COLUMN_W - SENDER_CHARS as f32 * 7.2).abs() < SENDER_CHARS as f32);
    }

    #[test]
    fn a_corrected_word_says_its_tooltip_once() {
        let span = |text: &str, hover: Option<&str>| Span {
            text: text.to_string(),
            low_confidence: false,
            changed: false,
            hover: hover.map(str::to_string),
            warning: false,
            kind: cw_lang::words::WordKind::Plain,
            call: None,
            alarm: None,
            alt_mark: None,
            sup: false,
            gone: false,
            unsettled: false,
        };
        let word = [
            span("SP", Some("raw")),
            span("3", Some("raw")),
            span("KE", None),
            span("Y", Some("8 37%")),
            span("P", Some("raw")),
        ];
        assert_eq!(hover_lines(&word), ["raw", "8 37%"]);
        assert!(hover_lines(&[]).is_empty());
        // two words of a second opinion: what they are is told once (T67.7)
        let word = [
            span("SP3K", Some("second opinion\nraw: SP3")),
            span("EY", Some("second opinion\nraw: EY E")),
        ];
        assert_eq!(
            hover_lines(&word),
            ["second opinion", "raw: SP3", "raw: EY E"]
        );
    }

    #[test]
    fn the_sender_comes_from_the_text_only() {
        let sp = |t: &str| crate::textpanel::Span {
            text: t.to_string(),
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
        assert_eq!(
            sender_of(&[sp("SP9XYZ DE DL1ABC "), sp("GM K")], false).as_deref(),
            Some("DL1ABC")
        );
        assert_eq!(sender_of(&[sp("NAME HANS")], false), None);
        // the turnover of two stations in one paragraph (RTTY) has no single sender
        assert_eq!(
            sender_of(
                &[sp("SP9ABC DE DL1XYZ 599 14 K DL1XYZ DE SP9ABC 599 15 K")],
                false
            ),
            None
        );
        // B7 of the second UX review: the callsign comes when its word is over, not letter by letter
        for part in ["CQ DE SP9", "CQ DE SP9A", "CQ DE SP9ABC"] {
            assert_eq!(sender_of(&[sp(part)], true), None, "{part}");
        }
        let whole = |t: &str, open: bool| sender_of(&[sp(t)], open);
        assert_eq!(whole("CQ DE SP9ABC ", true).as_deref(), Some("SP9ABC"));
        assert_eq!(whole("CQ DE SP9ABC", false).as_deref(), Some("SP9ABC"));
        assert_eq!(whole("CQ DE SP9ABC SP9", true).as_deref(), Some("SP9ABC"));
    }

    #[test]
    fn only_paragraphs_in_the_viewport_are_chosen() {
        let heights = vec![25.0; 10]; // 20 of the text and a spacing of 5
        assert_eq!(visible_range(&heights, 0.0, 30.0), 0..2);
        assert_eq!(visible_range(&heights, 101.0, 130.0), 4..6);
        assert_eq!(visible_range(&heights, 1000.0, 1100.0), 0..0);
        assert_eq!(visible_range(&[], 0.0, 10.0), 0..0);
    }

    #[test]
    fn the_label_column_is_kept_only_when_a_paragraph_has_a_label() {
        let chars = |t: &str| -> Vec<DChar> {
            t.chars()
                .map(|c| DChar {
                    text: c.to_string(),
                    confidence: 1.0,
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
        };
        // an RTTY text has two senders in one paragraph and no label: no column (L6-B3)
        let none = vec![vec![chars(
            "CQ TEST DE SP9ABC SP9ABC K SP9ABC DE DL1XYZ 599 14",
        )]];
        assert!(!any_sender_label(&none));
        assert!(!any_sender_label(&[]));
        let some = vec![vec![chars("CQ TEST"), chars("CQ DE SP9ABC SP9ABC K")]];
        assert!(any_sender_label(&some));
    }

    /// A channel of `confs` (one character each, 0.5 s apart from 1.0 s on).
    fn view_conf(confs: &[f32]) -> ChannelView {
        let mut v = view(0, &[]);
        for (i, c) in confs.iter().enumerate() {
            v.chars.push(DecodedChar::new(
                encode("E").unwrap()[0],
                1.0 + 0.5 * i as f64,
                *c,
            ));
        }
        v
    }

    fn dim_of(v: &ChannelView, has_successor: bool, now_s: f64) -> Option<f32> {
        let paras = paragraphs(std::slice::from_ref(v), None);
        let refs: Vec<&Paragraph> = paras.iter().collect();
        let drawn = paragraph_chars(v, &refs, false, &[], &FastTurns::default());
        dim_mean(v, &paras[0], has_successor, &drawn[0], now_s, true)
    }

    #[test]
    fn a_callsign_of_a_fast_turn_of_the_dial_has_the_look_of_any_word() {
        let tokens = |s: &str| encode(s).unwrap();
        let text = tokens("SP9ABC LZ3GT DL5QSL");
        let mut v = view_conf(&vec![0.9; text.len()]);
        for (c, t) in v.chars.iter_mut().zip(&text) {
            c.token = *t;
        }
        let calls = |v: &ChannelView, turns: &FastTurns| -> Vec<String> {
            let paras = paragraphs(std::slice::from_ref(v), None);
            let refs: Vec<&Paragraph> = paras.iter().collect();
            let drawn = paragraph_chars(v, &refs, true, &[], turns);
            let look = |p: &Vec<DChar>| classified_spans(p, &v.revisions, &Policy::default(), true);
            let mut calls: Vec<String> =
                drawn.iter().flat_map(look).filter_map(|s| s.call).collect();
            calls.dedup();
            calls
        };
        let mut turns = cw_lang::turns::TextTurns::default();
        assert_eq!(calls(&v, &turns), ["SP9ABC", "LZ3GT", "DL5QSL"]);
        // the second word was heard from 4.5 to 6.5 s
        turns.note(-50.0, 5.0);
        assert_eq!(calls(&v, &turns), ["SP9ABC", "DL5QSL"]);
        // the same in the context's reading of the whole transmission
        revise(
            &mut v,
            (1.0, 20.0),
            "SP9ABC LZ3GT DL5QSL",
            "SP9ABC LZ3GR DL5QSL",
            false,
        );
        assert_eq!(calls(&v, &turns), ["SP9ABC", "DL5QSL"]);
        assert_eq!(calls(&v, &FastTurns::default())[1], "LZ3GR");
    }

    #[test]
    fn a_closed_paragraph_of_a_mean_below_0_7_is_dimmed_and_0_7_is_not() {
        let low = view_conf(&[0.69, 0.69, 0.69]);
        let m = dim_of(&low, true, 2.0).expect("0.69 is dimmed");
        assert!((m - 0.69).abs() < 1e-6);
        assert!(dim_of(&view_conf(&[0.75, 0.75, 0.75]), true, 2.0).is_none());
        assert!(
            dim_of(&view_conf(&[0.7, 0.7]), true, 2.0).is_none(),
            "exactly the threshold is plain"
        );
        // one and two characters follow the same rule
        assert!(dim_of(&view_conf(&[0.3]), true, 2.0).is_some());
        assert!(dim_of(&view_conf(&[0.5, 0.8]), true, 2.0).is_some());
    }

    /// T67.7: the characters a second opinion took the place of count 1.0 while its text is shown, so a badly heard transmission that two
    /// decoders read is not drawn dimmed. The context alone leaves the dimming as it is.
    #[test]
    fn a_second_opinion_takes_the_dimming_away_and_the_context_does_not() {
        let low = |confs: &[f32], second: Option<bool>, revised: bool| {
            let mut v = view_conf(confs);
            if let Some(second) = second {
                revise(&mut v, (1.0, 1.5), "EE", "TT", second);
            }
            let paras = paragraphs(std::slice::from_ref(&v), None);
            dim_mean(&v, &paras[0], true, &[], 9.0, revised)
        };
        let two = [0.5, 0.5];
        assert!(low(&two, None, true).is_some());
        assert!(low(&two, Some(false), true).is_some(), "the context");
        assert!(low(&two, Some(true), true).is_none());
        assert!(
            low(&two, Some(true), false).is_some(),
            "the raw text is shown"
        );
        // a paragraph in parts: only the part that was read again counts as sure, (1 + 1 + 0.3 + 0.3) / 4 = 0.65
        let mean = low(&[0.3; 4], Some(true), true).expect("still low");
        assert!((mean - 0.65).abs() < 1e-6);
        assert!(low(&[0.3, 0.3, 0.6, 0.6], Some(true), true).is_none());
    }

    /// T67.7: the context had taken one doubtful letter away and the second opinion the other: nothing is left to read, and the row has no sign of a
    /// doubtful transmission (nobody was sending). With a letter left it is a transmission as any other.
    #[test]
    fn a_paragraph_that_nobody_sent_is_not_dimmed() {
        let mut v = view_conf(&[0.1, 0.4]);
        revise(&mut v, (1.0, 1.0), "E", "", false);
        let dim = |v: &ChannelView| {
            let paras = paragraphs(std::slice::from_ref(v), None);
            let refs: Vec<&Paragraph> = paras.iter().collect();
            let drawn = paragraph_chars(v, &refs, true, &[], &FastTurns::default());
            dim_mean(v, &paras[0], true, &drawn[0], 9.0, true)
        };
        assert!(dim(&v).is_some());
        revise(&mut v, (1.5, 1.5), "E", "", true);
        assert!(dim(&v).is_none());
    }

    #[test]
    fn a_growing_paragraph_is_plain_and_the_pause_closes_it() {
        let v = view_conf(&[0.3, 0.3, 0.3]); // last letter at 2.0 s
        assert!(
            dim_of(&v, false, 3.0).is_none(),
            "the newest of an open channel is growing"
        );
        assert!(
            dim_of(&v, false, 5.0).is_none(),
            "exactly 3.0 s still belong to it"
        );
        assert!(dim_of(&v, false, 5.1).is_some(), "more than 3.0 s close it");
        let mut closed = v.clone();
        closed.closed = true;
        assert!(
            dim_of(&closed, false, 2.0).is_some(),
            "a closed channel closes it"
        );
    }

    #[test]
    fn the_mean_is_of_the_raw_characters_and_an_alarm_keeps_the_paragraph_plain() {
        let v = view_conf(&[0.4, 0.4, 0.4]);
        let paras = paragraphs(std::slice::from_ref(&v), None);
        let refs: Vec<&Paragraph> = paras.iter().collect();
        // the characters as drawn after a revision all have 1.0 and no alarm: the raw ones decide
        let mut drawn = paragraph_chars(&v, &refs, false, &[], &FastTurns::default()).remove(0);
        for c in &mut drawn {
            c.confidence = 1.0;
        }
        assert!(dim_mean(&v, &paras[0], true, &drawn, 9.0, true).is_some());
        drawn[1].alarm = Some(cw_lang::owncall::OwnCallKind::Exact);
        assert!(dim_mean(&v, &paras[0], true, &drawn, 9.0, true).is_none());
        // spaces (and their confidence) are not characters of the mean
        let mut w = view_conf(&[0.4, 1.0, 0.4]);
        w.chars[1].token = SPACE;
        assert!(dim_of(&w, true, 9.0).is_some());
    }

    #[test]
    fn dimming_changes_the_drawing_only() {
        // the clipboard gives the whole text of a dimmed paragraph: `copy_text` has no dimming input at all
        let v = view_conf(&[0.3, 0.3, 0.3]);
        assert!(dim_of(&v, true, 9.0).is_some());
        assert_eq!(
            copy_text(&[v], None, &Policy::default(), false, &[]),
            "00:01  EEE\n"
        );
        assert!(dim_active(true, true));
        assert!(!dim_active(false, true), "the switch is off");
        assert!(
            !dim_active(true, false),
            "the classic decoder, RTTY and the Multi mode are not dimmed"
        );
    }

    #[test]
    fn the_mean_of_the_tooltip_has_two_decimals_halves_up_and_never_shows_the_threshold() {
        let dot = |s: &str| {
            if crate::strings::lang().decimal_comma() {
                s.replace('.', ",")
            } else {
                s.to_string()
            }
        };
        let v: serde_json::Value =
            serde_json::from_str(include_str!("../../../testdata/ui/dim-vectors.json")).unwrap();
        let cases = v["mean_text"].as_array().unwrap();
        assert!(cases.len() >= 5);
        for c in cases {
            let mean = c["mean"].as_f64().unwrap() as f32;
            assert_eq!(
                dim_mean_text(mean),
                dot(c["text"].as_str().unwrap()),
                "{mean}"
            );
        }
        // the largest mean that is dimmed shows 0.69, not 0.70
        let below = f32::from_bits(cw_engine::paragraph::DIM_BELOW.to_bits() - 1);
        assert_eq!(dim_mean_text(below), dot("0.69"));
    }

    #[test]
    fn dimming_applies_by_the_receiver_the_text_came_from_not_the_receiver_of_now() {
        let mut s = DimScope::default();
        assert!(!s.at(5.0), "nothing noted yet");
        s.note(0.0, true);
        s.note(10.0, true); // no change, nothing stored
        assert!(s.at(0.0) && s.at(9.9) && s.at(1e9));
        s.note(20.0, false); // the classic decoder from 20 s on
        s.note(30.0, true); // and the neural one again from 30 s on
        assert!(s.at(19.9), "text of the neural decoder stays judged");
        assert!(
            !s.at(20.0) && !s.at(25.0),
            "text of the classic decoder is never dimmed"
        );
        assert!(s.at(30.0) && s.at(100.0));
        // a first note starts the scope for all earlier times (a text that was there before the first frame)
        let mut late = DimScope::default();
        late.note(50.0, false);
        assert!(!late.at(0.0) && !late.at(60.0));
    }

    #[test]
    fn a_dimmed_paragraph_keeps_its_callsign_and_its_zone_warning_and_has_a_visible_colour_in_every_palette(
    ) {
        use crate::theme::contrast_ratio;
        for t in [
            Theme::dark(),
            Theme::light(),
            Theme::contrast(),
            Theme::night(),
        ] {
            let d = dimmed_theme(&t);
            for c in [d.text, d.text_dim, d.proc_word] {
                assert_eq!(c, t.text_dimmed);
            }
            // the station the operator looks for keeps its colour and ground; the zone warning and the alarms are the theme's
            assert_eq!((d.call, d.call_bg), (t.call, t.call_bg));
            assert_eq!(d.zone_warn, t.zone_warn);
            assert_eq!((d.bg_panel, d.bg_window), (t.bg_panel, t.bg_window));
            // readable on the ground the text is drawn on (the panel; the page's transcript is on `bg_window`, which its test checks)
            // and different from the plain text by a ratio that is seen
            let on_panel = contrast_ratio(t.text_dimmed, t.bg_panel);
            let from_text = contrast_ratio(t.text, t.text_dimmed);
            let own_colour = t.text_dimmed != t.text_faint;
            assert!(on_panel >= 3.0, "readable, dark={} {on_panel}", t.dark);
            if own_colour {
                // the contrast and night palettes: seen against the plain text at 1.6 : 1 and more (T51.4: it was 1.8; the night colour
                // was brightened from 3.9 : 1 to 4.5 : 1 on the panel for WCAG 2.2 AA, which leaves 1.63 : 1 to the plain text; the
                // sign of a dimmed row (the dot and the italics) is the second carrier)
                assert!(from_text >= 1.6, "seen, dark={} {from_text}", t.dark);
                assert!(
                    contrast_ratio(t.text_dimmed, t.bg_window) >= 3.0,
                    "also on the window ground"
                );
            } else {
                assert!(on_panel >= 4.5, "the faint colour, dark={}", t.dark);
            }
            // the sign is a graphic of its own: readable on the panel
            assert!(contrast_ratio(t.dim_mark(), t.bg_panel) >= 4.5);
        }
        // the contrast palette is also readable at 4.5 : 1, the night one cannot be both 4.5 : 1 and 1.8 : 1 away from its text
        let c = Theme::contrast();
        assert!(contrast_ratio(c.text_dimmed, c.bg_panel) >= 4.5);
        let n = Theme::night();
        assert!(contrast_ratio(n.text_dimmed, n.bg_panel) >= 3.5);
    }

    /// What a transcript is drawn with: the revised text of a file at 24 points, with the times and nothing else.
    struct Plain {
        policy: Policy,
        theme: Theme,
        turns: FastTurns,
        scope: DimScope,
        tx: cw_lang::txgate::TxGate,
    }

    impl Default for Plain {
        fn default() -> Self {
            Plain {
                policy: Policy::default(),
                theme: Theme::dark(),
                turns: FastTurns::default(),
                scope: DimScope::default(),
                tx: cw_lang::txgate::TxGate::new(),
            }
        }
    }

    impl Plain {
        fn cx(&self) -> TranscriptCtx<'_> {
            TranscriptCtx {
                policy: &self.policy,
                revised: true,
                theme: &self.theme,
                size: 24.0,
                clock: None,
                now_s: 1000.0,
                cty: None,
                highlights: &[],
                turns: &self.turns,
                dividers: &[],
                show_time: true,
                sender_labels: false,
                my_call: "",
                tx: &self.tx,
                marks: &[],
                hide_noise: false,
                dim_low_confidence: false,
                dim_scope: &self.scope,
                lines: false,
            }
        }
    }

    /// Draws a frame of the transcript of `v` at the time `at_s` in a window of 700 by 300 points, headless; returns the texts that are seen, each
    /// with the height of the line that its letters stand on.
    fn frame(
        ctx: &egui::Context,
        view: &mut TranscriptView,
        v: &ChannelView,
        cx: &TranscriptCtx,
        at_s: f64,
    ) -> Vec<(String, f32)> {
        let of = |s: &egui::epaint::ClippedShape| match &s.shape {
            egui::Shape::Text(t) => {
                // the line the letters stand on: a line of a galley may be higher than its letters
                let row = t.galley.rows.first()?;
                let line = row.pos.y + row.glyphs.first()?.pos.y;
                Some((t.galley.text().to_string(), t.pos.y + line))
            }
            _ => None,
        };
        let seen = |x: &(String, f32)| (0.0..300.0).contains(&x.1);
        let shapes = shapes(ctx, view, v, cx, at_s);
        shapes.iter().filter_map(of).filter(seen).collect()
    }

    /// The text of one signal took over the place of the table of "Many" (and the other way round), which began at its top: with more stations than fit, a
    /// click on one of them showed the oldest rows of the text and "new: 13", for as long as nobody pressed End.
    #[test]
    fn the_text_of_one_signal_is_at_its_newest_row_after_the_table_of_many() {
        let plain = Plain::default();
        let (cx, theme) = (plain.cx(), Theme::light());
        let ctx = egui::Context::default();
        let times: Vec<f64> = (0..60).map(|i| 1.0 + 10.0 * f64::from(i)).collect();
        let (one, other) = (view(0, &times), view(1, &times));
        let stations: Vec<ChannelView> = (0..30).map(|i| view(i, &[600.0])).collect();
        let (mut text, mut picked) = (TranscriptView::default(), TranscriptView::default());
        let mut now = 0.0;
        // half a second of pictures of a window: the texts that are on the screen in the last one
        let mut window = |high: f32, what: &mut dyn FnMut(&mut egui::Ui)| {
            let mut seen = Vec::new();
            for _ in 0..10 {
                now += 0.05;
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(700.0, high),
                    )),
                    time: Some(now),
                    ..Default::default()
                };
                let mut out = ctx.run_ui(input, |ui| {
                    egui::CentralPanel::default().show(ui, |ui| what(ui));
                });
                out.textures_delta.clear();
                seen = (out.shapes.iter())
                    .filter_map(|s| match &s.shape {
                        egui::Shape::Text(t) if (0.0..high).contains(&t.pos.y) => {
                            Some(t.galley.text().to_string())
                        }
                        _ => None,
                    })
                    .collect();
            }
            seen
        };
        let table = |ui: &mut egui::Ui, alone: bool| {
            crate::textpanel::table_place(ui, alone, |ui| {
                let policy = Policy::default();
                crate::textpanel::show_table(
                    ui,
                    &stations,
                    &|t| 600.0 - t,
                    &policy,
                    false,
                    &theme,
                    20.0,
                    None,
                    None,
                    "",
                )
            });
        };
        let newest = |seen: &[String], what: &str| {
            let (first, last) = ("00:01".to_string(), "09:51".to_string());
            assert!(seen.contains(&last), "{what}: {seen:?}");
            assert!(!seen.contains(&first), "{what}: {seen:?}");
        };
        window(300.0, &mut |ui| table(ui, true));
        let seen = window(300.0, &mut |ui| {
            show_transcript(ui, &mut text, std::slice::from_ref(&one), None, &cx);
        });
        newest(&seen, "one after many");
        assert_eq!(text.new_count, 0);
        // back to many, with a signal picked: its text is under the table
        for high in [600.0, 420.0, 700.0] {
            let seen = window(high, &mut |ui| {
                table(ui, false);
                show_transcript(ui, &mut picked, std::slice::from_ref(&other), Some(1), &cx);
            });
            newest(&seen, "under the table");
            let seen = window(high, &mut |ui| {
                show_transcript(ui, &mut text, std::slice::from_ref(&one), None, &cx);
            });
            newest(&seen, "one again");
        }
        // and the table is not at its end because the text was
        let seen = window(300.0, &mut |ui| table(ui, true));
        assert!(seen.iter().any(|t| t == "Hz"), "{seen:?}");
    }

    /// The text of the first station picked comes a moment after the jump to its end, a paragraph at a time; so does the text after the key End. The jump
    /// was animated, and while it lasted the view did not stay at the end: it stood on the oldest rows with "new: 13" (the first pick after the start).
    #[test]
    fn a_jump_to_the_newest_row_holds_while_the_text_grows() {
        let plain = Plain::default();
        let cx = plain.cx();
        let times: Vec<f64> = (0..60).map(|i| 1.0 + 10.0 * f64::from(i)).collect();
        // the paragraphs in the frame of the jump, those that came in one go after it, and whether the view was scrolled up before
        for (first, step, scrolled) in [
            (0, 13, false),
            (2, 13, false),
            (0, 1, false),
            (13, 3, false),
            (30, 1, true),
            (30, 5, true),
        ] {
            let what = format!("{first} paragraphs, then {step} at a time, scrolled {scrolled}");
            let ctx = egui::Context::default();
            let mut text = TranscriptView::default();
            let mut now = 0.0;
            let mut draw = |text: &mut TranscriptView, n: usize, wheel: f32| {
                now += 0.05;
                let turned = (wheel != 0.0).then_some(());
                let events = turned
                    .into_iter()
                    .flat_map(|()| {
                        [
                            egui::Event::PointerMoved(egui::pos2(300.0, 150.0)),
                            egui::Event::MouseWheel {
                                unit: egui::MouseWheelUnit::Point,
                                delta: egui::vec2(0.0, wheel),
                                phase: egui::TouchPhase::Move,
                                modifiers: egui::Modifiers::NONE,
                                source: egui::MouseWheelSource::Wheel,
                            },
                        ]
                    })
                    .collect();
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(700.0, 300.0),
                    )),
                    time: Some(now),
                    events,
                    ..Default::default()
                };
                let v = view(0, &times[..n]);
                let mut out = ctx.run_ui(input, |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        show_transcript(ui, text, std::slice::from_ref(&v), None, &cx);
                    });
                });
                out.textures_delta.clear();
                let on = |s: &egui::epaint::ClippedShape| match &s.shape {
                    egui::Shape::Text(t) if (0.0..300.0).contains(&t.pos.y) => {
                        Some(t.galley.text().to_string())
                    }
                    _ => None,
                };
                out.shapes.iter().filter_map(on).collect::<Vec<_>>()
            };
            if scrolled {
                for _ in 0..5 {
                    draw(&mut text, first - 5, 0.0);
                }
                for _ in 0..5 {
                    draw(&mut text, first - 5, 200.0);
                }
                // (the wheel runs out before the jump)
                for _ in 0..20 {
                    draw(&mut text, first, 0.0);
                }
                assert!(text.new_count > 0, "{what}: the view is scrolled up");
            }
            text.jump = true;
            let mut n = first;
            draw(&mut text, n, 0.0);
            let mut seen = Vec::new();
            for i in 0..16 {
                // rows for half a second, then a rest
                if i < 10 && n < first + 13 {
                    n = (n + step).min(times.len());
                }
                seen = draw(&mut text, n, 0.0);
            }
            assert_eq!(text.new_count, 0, "{what}: {seen:?}");
            let last = (times[n - 1] as u64 / 60, times[n - 1] as u64 % 60);
            let last = format!("{:02}:{:02}", last.0, last.1);
            assert!(seen.contains(&last), "{what}: no {last} in {seen:?}");
        }
    }

    /// One channel with the characters of `text`.
    fn view_of(text: &str) -> ChannelView {
        let mut v = view(0, &vec![1.0; text.len()]);
        for (c, token) in v.chars.iter_mut().zip(tok(text)) {
            c.token = token;
        }
        v
    }

    /// What such a frame draws.
    fn shapes(
        ctx: &egui::Context,
        view: &mut TranscriptView,
        v: &ChannelView,
        cx: &TranscriptCtx,
        at_s: f64,
    ) -> Vec<egui::epaint::ClippedShape> {
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(700.0, 300.0));
        let input = egui::RawInput {
            screen_rect: Some(screen),
            time: Some(at_s),
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                show_transcript(ui, view, std::slice::from_ref(v), None, cx);
            });
        });
        out.textures_delta.clear();
        out.shapes
    }

    /// T67.45: in a contest a CQ, a TU and another station begin a new line of the picture. The line is of the picture alone: the text of the paragraphs, the
    /// copy and the number of the paragraphs are the same; without it (another area, RTTY) one line is drawn as before.
    #[test]
    fn t6745_a_contest_text_begins_a_line_at_a_cq_a_tu_and_another_station() {
        let mut v = view_of("5NN 14 TU CQ DL1ABC SP8ABC K");
        // a letter every 0.3 s, and the caller 1.4 s after the CQ
        for (i, c) in v.chars.iter_mut().enumerate() {
            c.time_s = 1.0 + 0.3 * i as f64 + if i > 19 { 1.4 } else { 0.0 };
        }
        v.stamp = Some(Stamp::Start);
        let plain = Plain::default();
        let ctx = egui::Context::default();
        crate::glyphs::install(&ctx);
        let draw = |lines: bool| {
            let cx = TranscriptCtx {
                lines,
                show_time: false,
                ..plain.cx()
            };
            let mut rows: Vec<(f32, String)> = Vec::new();
            for shape in shapes(&ctx, &mut TranscriptView::default(), &v, &cx, 0.0) {
                let egui::Shape::Text(t) = &shape.shape else {
                    continue;
                };
                match rows.last_mut() {
                    Some((y, row)) if (*y - t.pos.y).abs() < 3.0 => row.push_str(t.galley.text()),
                    _ => rows.push((t.pos.y, t.galley.text().to_string())),
                }
            }
            rows.into_iter()
                .map(|r| r.1.trim().to_string())
                .collect::<Vec<_>>()
        };
        let lined = draw(true);
        assert_eq!(lined, ["5NN 14", "TU", "CQ DL1ABC", "SP8ABC K"]);
        assert_eq!(draw(false), ["5NN 14 TU CQ DL1ABC SP8ABC K"]);
        let paras = paragraphs(std::slice::from_ref(&v), None);
        let refs: Vec<&Paragraph> = paras.iter().collect();
        assert_eq!(refs.len(), 1);
        let turns = FastTurns::default();
        let text = |lines| {
            let chars = lined_chars(&v, &refs, true, &[], &turns, lines);
            chars
                .into_iter()
                .flatten()
                .map(|c| c.text)
                .collect::<String>()
        };
        assert_eq!(text(Some(Stamp::Start)), text(None));
    }

    /// The rectangle of one drawn row (a paragraph of 40 letters), headless, `avail` points wide.
    fn drawn_row(
        dim: Option<f32>,
        with_slot: bool,
        utc: bool,
        avail: f32,
        marked: bool,
    ) -> egui::Rect {
        let v = view_conf(&[0.9; 40]);
        let paras = paragraphs(std::slice::from_ref(&v), None);
        let refs: Vec<&Paragraph> = paras.iter().collect();
        let drawn = paragraph_chars(&v, &refs, false, &[], &FastTurns::default());
        let spans = classified_spans(&drawn[0], &[], &Policy::default(), true);
        let plain = Plain::default();
        let clock = StreamClock::from(1.7e9);
        let cx = TranscriptCtx {
            revised: false,
            clock: utc.then_some(&clock),
            dim_low_confidence: with_slot,
            ..plain.cx()
        };
        let look = RowLook {
            dim,
            marked,
            ..RowLook::default()
        };
        let ctx = egui::Context::default();
        let mut rect = egui::Rect::NOTHING;
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(avail, 600.0),
            )),
            ..Default::default()
        };
        for _ in 0..2 {
            let mut out = ctx.run_ui(input.clone(), |ui| {
                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE)
                    .show(ui, |ui| {
                        let lines = std::slice::from_ref(&spans);
                        rect = draw_paragraph(ui, &paras[0], lines, &cx, look).0.rect;
                    });
            });
            out.textures_delta.clear();
        }
        rect
    }

    /// T67.7: of the emptied paragraphs in a row the first one is a row with the sign and the others take no room, whether they are on the screen or
    /// not (each took the 8 points of a spacing off the screen, so the text jumped when it was scrolled).
    #[test]
    fn the_emptied_paragraphs_told_by_another_row_take_no_room_off_the_screen_either() {
        // sixty transmissions, the last two of every three of nobody
        let times: Vec<f64> = (0..60).map(|i| 1.0 + 10.0 * f64::from(i)).collect();
        let mut v = view(0, &times);
        for (_, t) in times.iter().enumerate().filter(|(i, _)| i % 3 > 0) {
            revise(&mut v, (*t, *t), "E", "", true);
        }
        let plain = Plain::default();
        let (cx, ctx) = (plain.cx(), egui::Context::default());
        let mut view = TranscriptView::default();
        // the times that are seen, with their heights
        let frame = |view: &mut TranscriptView, at_s: f64| {
            let mut seen = frame(&ctx, view, &v, &cx, at_s);
            seen.retain(|x| x.0.contains(':'));
            seen
        };
        // to a transmission in the middle, with emptied ones above it and below
        frame(&mut view, 0.0);
        view.goto = Some((0, 301.0));
        for i in 1..200 {
            frame(&mut view, f64::from(i) * 0.05);
        }
        let settled = frame(&mut view, 11.0);
        assert!(settled.iter().any(|x| x.0 == "05:01"), "{settled:?}");
        let heights = |from: usize| view.heights.iter().skip(from).step_by(3);
        assert!(
            heights(1).all(|h| *h > 10.0 && *h < 30.0),
            "the rows with the word, as small as the time: {:?}",
            view.heights
        );
        assert!(heights(0).all(|h| *h > 30.0), "the ones with a text");
        assert!(heights(2).all(|h| h.abs() < 1e-3), "the ones they tell");
        // once with all of them drawn, once with what is off the screen skipped: the same place
        view.heights.clear();
        let all = frame(&mut view, 11.05);
        let skipped = frame(&mut view, 11.1);
        assert_eq!(all, settled);
        assert_eq!(skipped, settled);
        // an alarm of the one at 51 s, which has no row (nobody sent what raised it): the click goes to the row of 41 s that tells of it
        view.goto = Some((0, 51.0));
        for i in 0..200 {
            frame(&mut view, 12.0 + f64::from(i) * 0.05);
        }
        let seen = frame(&mut view, 23.0);
        assert!(seen.iter().any(|x| x.0 == "00:41"), "{seen:?}");
    }

    /// T67.7: the operator marked a transmission as decoded wrongly, and a second opinion took its text away: the row that tells of it has the mark.
    #[test]
    fn the_row_that_stands_for_a_marked_paragraph_has_its_mark() {
        let mut v = view(0, &[1.0, 40.0, 80.0]);
        revise(&mut v, (1.0, 1.0), "E", "", true);
        revise(&mut v, (40.0, 40.0), "E", "", true);
        let (plain, ctx) = (Plain::default(), egui::Context::default());
        let drawn = |marks: &[f64]| {
            let cx = TranscriptCtx {
                marks,
                ..plain.cx()
            };
            let seen = frame(&ctx, &mut TranscriptView::default(), &v, &cx, 0.0);
            let marks = seen.iter().filter(|x| x.0 == "✎").count();
            (seen.iter().filter(|x| x.0.contains(':')).count(), marks)
        };
        assert_eq!(drawn(&[]), (2, 0), "a row with the sign and one with text");
        assert_eq!(drawn(&[42.0]), (2, 1), "the second, told by the first");
        assert_eq!(drawn(&[60.0]), (2, 0), "none in the 15 s before it");
    }

    /// T67.7: a row has its time and its text on one line, whatever the size of the text: the word that stands for a gone text, a text with a tip, a plain one.
    #[test]
    fn the_time_of_a_row_is_on_the_line_of_its_text() {
        let mut v = view(0, &[1.0, 40.0, 80.0]);
        revise(&mut v, (1.0, 1.0), "E", "", true);
        revise(&mut v, (40.0, 40.0), "E", "T", true);
        let (plain, ctx) = (Plain::default(), egui::Context::default());
        Theme::apply(&ctx, crate::theme::ThemeChoice::Dark);
        let word = gone_span("E", true).text;
        for size in [16.0, 20.0, 24.0, 32.0] {
            let cx = TranscriptCtx { size, ..plain.cx() };
            let seen = frame(&ctx, &mut TranscriptView::default(), &v, &cx, 0.0);
            let y = |text: &str| seen.iter().find(|x| x.0 == text).map(|x| x.1);
            for (time, text) in [("00:01", word.as_str()), ("00:40", "T"), ("01:20", "E")] {
                let apart = y(time).zip(y(text)).map(|(time, text)| text - time);
                assert!(
                    apart.is_some_and(|d| d.abs() < 1.5),
                    "{size} {text}: {seen:?}"
                );
            }
        }
    }

    /// T67.7: the sign inside a line has the room of one space on each side, whether the text that is gone had a space of its own or not (right after
    /// a word it would read as a part of it: a callsign whose end is missing); at the start of a row there is none before it.
    #[test]
    fn the_sign_of_a_gone_text_has_a_space_on_each_side() {
        let plain = Plain::default();
        let ctx = egui::Context::default();
        let cx = plain.cx();
        let drawn = |text: &str, gone: &[(usize, usize)], stays: &str| -> (Option<f32>, f32) {
            let mut v = view(0, &[]);
            let at = |i: usize| 1.0 + 0.2 * i as f64;
            let of = |(i, &k): (usize, &u8)| DecodedChar::new(k, at(i), 0.9);
            v.chars = tok(text).iter().enumerate().map(of).collect();
            for &(a, b) in gone {
                revise(&mut v, (at(a), at(b)), &text[a..=b], stays, true);
            }
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(700.0, 300.0));
            let input = egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    let mut view = TranscriptView::default();
                    show_transcript(ui, &mut view, std::slice::from_ref(&v), None, &cx);
                });
            });
            out.textures_delta.clear();
            // the letters of the row (as large as its text) with the left and the right edge of each
            let mut all: Vec<(char, f32, f32)> = Vec::new();
            for s in &out.shapes {
                let egui::Shape::Text(t) = &s.shape else {
                    continue;
                };
                let large =
                    |s: &egui::text::LayoutSection| (s.format.font_id.size - cx.size).abs() < 0.1;
                if !t.galley.job.sections.iter().all(large) {
                    continue;
                }
                for row in &t.galley.rows {
                    let left = t.pos.x + row.pos.x;
                    let edges =
                        |g: &egui::epaint::text::Glyph| (g.chr, left + g.pos.x, left + g.max_x());
                    all.extend(row.glyphs.iter().map(edges).filter(|g| g.0 != ' '));
                }
            }
            all.sort_by(|a, b| a.1.total_cmp(&b.1));
            let signs = all.iter().filter(|g| g.0 == '…').count();
            assert_eq!(signs, 1, "{text}: {all:?}");
            let i = all.iter().position(|g| g.0 == '…').expect("the sign");
            let width = all[i].2 - all[i].1;
            let before = (i > 0).then(|| (all[i].1 - all[i - 1].2) / width);
            (before, (all[i + 1].1 - all[i].2) / width)
        };
        let one = |x: f32| (x - 1.0).abs() < 0.1;
        let two = [(2, 3), (4, 5)];
        for (text, gone, stays) in [
            ("K8 5 DL1", &[(2, 3)][..], " "),
            ("K85 DL1", &[(2, 2)], ""),
            ("K85DL1", &[(2, 2)], ""),
            // each of several texts has a space of its own
            ("K8 5 E DL1", &two, " "),
            ("K8 5  DL1", &[(2, 3)], " "),
        ] {
            let (before, after) = drawn(text, gone, stays);
            assert!(
                before.is_some_and(one) && one(after),
                "{text}: {before:?} {after}"
            );
        }
        let (before, after) = drawn("5 DL1", &[(0, 0)], "");
        assert!(before.is_none() && one(after), "{before:?} {after}");
    }

    /// T67.7: the line under a corrected letter is seen also when a callsign stands right under it, on the next line of the paragraph: the ground of
    /// that callsign, painted later, does not cover it.
    #[test]
    fn the_ground_of_a_callsign_does_not_cover_the_line_under_a_letter_above_it() {
        let text = "SP9ABD ".repeat(24);
        let at = |i: usize| 1.0 + 0.1 * i as f64;
        let mut v = view(0, &[]);
        let of = |(i, &k): (usize, &u8)| DecodedChar::new(k, at(i), 0.9);
        v.chars = tok(text.trim_end()).iter().enumerate().map(of).collect();
        revise(&mut v, (at(0), at(5)), "SP9ABD", "SP9ABC", true);
        let (plain, ctx) = (Plain::default(), egui::Context::default());
        Theme::apply(&ctx, crate::theme::ThemeChoice::Light);
        // every size that can be set: the base line is rounded to whole pixels, so each size has its own place of the line
        for size in (12..=48).map(|s| s as f32) {
            let cx = TranscriptCtx { size, ..plain.cx() };
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(700.0, 900.0));
            let input = egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    let mut view = TranscriptView::default();
                    show_transcript(ui, &mut view, std::slice::from_ref(&v), None, &cx);
                });
            });
            out.textures_delta.clear();
            // the lines and the grounds in the order in which they are painted: the vertices after and before those of the letters
            let mut lines: Vec<(usize, egui::Rect)> = Vec::new();
            let mut grounds: Vec<(usize, egui::Rect)> = Vec::new();
            let mut nth = 0;
            for s in &out.shapes {
                let egui::Shape::Text(t) = &s.shape else {
                    continue;
                };
                for row in &t.galley.rows {
                    nth += 1;
                    let seen = |v: &egui::epaint::Vertex| v.color.a() > 0;
                    let place =
                        |v: &egui::epaint::Vertex| t.pos + row.pos.to_vec2() + v.pos.to_vec2();
                    let (all, letters) =
                        (&row.visuals.mesh.vertices, &row.visuals.glyph_vertex_range);
                    let (before, after) = (&all[..letters.start], &all[letters.end..]);
                    let rect = |of: &[egui::epaint::Vertex]| {
                        let points: Vec<egui::Pos2> =
                            of.iter().filter(|v| seen(v)).map(place).collect();
                        egui::Rect::from_points(&points)
                    };
                    grounds.extend(before.chunks(4).map(|c| (nth, rect(c))));
                    if !after.is_empty() {
                        lines.push((nth, rect(after)));
                    }
                }
            }
            let [(row, line)] = lines[..] else {
                panic!("{size}: one corrected letter has one line, not {lines:?}");
            };
            let under: Vec<egui::Rect> = grounds
                .iter()
                .filter(|(n, g)| *n > row && g.center().y > line.center().y)
                .map(|(_, g)| *g)
                .filter(|g| g.x_range().contains(line.center().x) && g.top() < line.bottom() + size)
                .collect();
            assert_eq!(under.len(), 1, "{size}: a callsign under it: {grounds:?}");
            assert!(
                under[0].top() >= line.bottom(),
                "{size}: the ground {:?} covers the line {line:?}",
                under[0]
            );
        }
    }

    /// T67.7: the first callsign of a sender that a revision puts in the place of as many other letters opens the column of the labels at once.
    #[test]
    fn a_callsign_that_a_revision_put_in_opens_the_column_of_the_labels() {
        let text = "CQ DE 5P9ABC 5P9ABC K";
        let mut v = view(0, &vec![1.0; text.len()]);
        for (c, token) in v.chars.iter_mut().zip(tok(text)) {
            c.token = token;
        }
        let (plain, ctx) = (Plain::default(), egui::Context::default());
        let cx = TranscriptCtx {
            sender_labels: true,
            hide_noise: true, // RTTY: the column opens with the first label
            ..plain.cx()
        };
        let mut view = TranscriptView::default();
        let label = |view: &mut TranscriptView, v: &ChannelView| {
            let seen = frame(&ctx, view, v, &cx, 0.0);
            seen.iter().any(|x| x.0 == "SP9ABC")
        };
        assert!(!label(&mut view, &v));
        revise(&mut v, (1.0, 1.0), text, "CQ DE SP9ABC SP9ABC K", true);
        assert!(label(&mut view, &v));
    }

    /// T67.30: the room of the sender is there before the callsign is known, and the text stays where it is when it comes.
    #[test]
    fn the_text_does_not_move_when_the_sender_becomes_known() {
        let (plain, ctx) = (Plain::default(), egui::Context::default());
        let cx = TranscriptCtx {
            sender_labels: true,
            ..plain.cx()
        };
        let mut view = TranscriptView::default();
        let mut x = |text: &str| {
            let mut v = view_of(text);
            v.chars.iter_mut().for_each(|c| c.confidence = 1.0);
            let shapes = shapes(&ctx, &mut view, &v, &cx, 0.0);
            let texts = shapes.iter().filter_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text().starts_with("CQ") => Some(t.pos.x),
                _ => None,
            });
            let sender = |s: &egui::epaint::ClippedShape| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == "SP9ABC");
            (
                texts.fold(f32::INFINITY, f32::min),
                shapes.iter().any(sender),
            )
        };
        let (before, named) = x("CQ CQ DE");
        assert!(before.is_finite() && !named);
        let (after, named) = x("CQ CQ DE SP9ABC SP9ABC K");
        assert!(named, "the sender is known");
        assert!((before - after).abs() < 0.1, "{before} then {after}");
    }

    /// T67.30: the line before the first unsettled word stands in the row of that word, also when the word had no room in the row above.
    #[test]
    fn the_line_of_the_boundary_stands_in_the_row_of_its_word() {
        let (plain, ctx) = (Plain::default(), egui::Context::default());
        let mut below = 0;
        for lead in 20..60 {
            let text = format!("{} HOWCOPY TU", "E".repeat(lead));
            let mut v = view_of(&text);
            for (i, c) in v.chars.iter_mut().enumerate() {
                c.time_s = 1.0 + 0.01 * i as f64;
            }
            v.settled_t = Some(v.chars[lead].time_s);
            let shapes = shapes(&ctx, &mut TranscriptView::default(), &v, &plain.cx(), 0.0);
            let word = shapes.iter().find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text().trim() == "HOWCOPY" => {
                    let row = t.galley.rows.iter().find(|r| !r.glyphs.is_empty())?;
                    below += usize::from(t.galley.rows.len() > 1);
                    Some(t.pos + row.pos.to_vec2() + row.glyphs[0].pos.to_vec2())
                }
                _ => None,
            });
            let line = shapes.iter().find_map(|s| match &s.shape {
                egui::Shape::LineSegment { points, .. } if points[0].x == points[1].x => {
                    Some(*points)
                }
                _ => None,
            });
            let (word, line) = (word.expect("the word"), line.expect("the line"));
            let place = format!("{lead}: the word at {word:?}, the line {line:?}");
            assert!((line[0].x - word.x).abs() < 2.0, "{place}");
            assert!(line[0].y < word.y && word.y < line[1].y + 1.0, "{place}");
        }
        assert!(below > 0, "a word went to the next row");
    }

    #[test]
    fn a_dimmed_row_is_as_wide_and_as_high_as_a_plain_one_also_with_the_utc_clock() {
        // B2.7 (I-1): the sign has a slot of its own, so the text does not move when a transmission closes, and the row, with the
        // clock of UTC (HH:MM:SS), is not wider than the room it has (it was 426.6 points in 420 before)
        for utc in [false, true] {
            for avail in [420.0, 700.0, 1100.0] {
                let plain = drawn_row(None, true, utc, avail, false);
                let dimmed = drawn_row(Some(0.5), true, utc, avail, false);
                assert_eq!(plain.size(), dimmed.size(), "utc={utc} avail={avail}");
                assert!(
                    dimmed.width() <= avail + 0.5,
                    "utc={utc} avail={avail}: {} wide",
                    dimmed.width()
                );
                assert_eq!(plain.min, dimmed.min);
            }
        }
        // the pencil of the operator's "decoded wrongly" mark stands next to the UTC clock: that row fits too
        let marked = drawn_row(Some(0.5), true, true, 420.0, true);
        assert!(
            marked.width() <= 420.5,
            "marked row {} wide",
            marked.width()
        );
        // without dimming the row has no slot: it is the row of before B2 (the text is wider by the slot and one gap)
        let none = drawn_row(None, false, false, 700.0, false);
        let slot = drawn_row(None, true, false, 700.0, false);
        assert!((none.height() - slot.height()).abs() < 0.5);
    }
}
