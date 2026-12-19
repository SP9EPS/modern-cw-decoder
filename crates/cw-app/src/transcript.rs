//! The transcript (T15.5): decoded text split into transmissions (paragraphs) with a time stamp,
//! drawn with scrolling that does not jump while the operator reads older text.
//!
//! The paragraphs are computed from the channels' characters every frame (a few thousand
//! characters at most), so trimming old text can never leave stale ranges behind.

use crate::alert::{highlight_for, Highlight};
use crate::revision::{display_chars_settled, DChar};
use crate::state::ChannelView;
use crate::strings::{fill, s as txt};
use crate::textpanel::{
    boundary_segment, call_place, classified_spans, display_spans, layout_job, segments_marked,
    Policy, Segment, Span,
};
use crate::theme::Theme;
use cw_core::token::SPACE;
use cw_lang::cty::CtyTable;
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

/// Splits the channels' characters into paragraphs, ordered by start time. `anchor_unix_s` is
/// the system UTC at stream time 0 (`None` for a file source).
pub fn paragraphs(channels: &[ChannelView], anchor_unix_s: Option<f64>) -> Vec<Paragraph> {
    let mut out = Vec::new();
    for (view, c) in channels.iter().enumerate() {
        // spaces are inserted by the decoder inside a long quiet break (each less than the gap
        // from its neighbour), so the pause is measured between letters; spaces at a split stay
        // with the earlier paragraph
        let mut start = 0;
        let mut last: Option<usize> = None;
        // pauses and RTTY carriage returns or line feeds after a letter (SPEC §17.4): `cw_lang::over`
        let mut over = cw_lang::over::OverTracker::new();
        let flush = |start: usize, end: usize, out: &mut Vec<Paragraph>| {
            let first = (start..end).find(|&i| c.chars[i].token != SPACE);
            if let Some(f) = first {
                let t0 = c.chars[f].time_s;
                out.push(Paragraph {
                    channel: c.id,
                    view,
                    t_start_s: t0,
                    t_end_s: c.chars[end - 1].time_s,
                    utc_unix_s: anchor_unix_s.map(|a| a + t0),
                    range: f..end,
                });
            }
        };
        for (i, ch) in c.chars.iter().enumerate() {
            if ch.token == SPACE {
                if ch.line_break {
                    over.line_break(ch.time_s);
                }
                continue;
            }
            let t = ch.time_s;
            if over.advance(t, t).new_paragraph && last.is_some() {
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
/// character, so a revision that spans a pause is never split or lost; zone markers go by time.
pub fn paragraph_chars(
    ch: &ChannelView,
    paras: &[&Paragraph],
    revised: bool,
    highlights: &[Highlight],
) -> Vec<Vec<DChar>> {
    let mut out: Vec<Vec<DChar>> = vec![Vec::new(); paras.len()];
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
            let first = ch.chars.iter().position(|c| {
                c.token != SPACE && c.time_s >= r.t_start - EPS && c.time_s <= r.t_end + EPS
            });
            match first {
                Some(i) => paras.iter().position(|p| p.range.contains(&i)).unwrap_or(0),
                None => {
                    // no raw character left: by the revision's start time
                    let k = paras.partition_point(|p| p.t_start_s <= r.t_start);
                    k.saturating_sub(1)
                }
            }
        })
        .collect();
    for (t, mut c) in display_chars_settled(
        &ch.chars,
        &ch.revisions,
        revised,
        &ch.zone_marks,
        ch.settled_t,
    ) {
        // the alarm highlight stays when the context changed the characters
        let span = c
            .rev
            .and_then(|r| ch.revisions.get(r))
            .map(|r| (r.t_start, r.t_end));
        c.alarm = highlight_for(highlights, ch.id, t, span);
        let k = match c.rev {
            Some(r) => rev_para.get(r).copied().unwrap_or(0),
            None => paras
                .partition_point(|p| p.t_start_s <= t + EPS)
                .saturating_sub(1),
        };
        out[k].push(c);
    }
    // a space belongs between words: none at the start of a paragraph
    for p in &mut out {
        let lead = p
            .iter()
            .take_while(|c| c.text == " " && c.mark.is_none())
            .count();
        p.drain(..lead);
    }
    out
}

/// All text for the clipboard: one paragraph per line, with its time stamp.
pub fn copy_text(
    channels: &[ChannelView],
    anchor_unix_s: Option<f64>,
    policy: &Policy,
    revised: bool,
    marks: &[f64],
) -> String {
    let paras = paragraphs(channels, anchor_unix_s);
    let mut texts: Vec<Vec<Vec<DChar>>> = Vec::new();
    for (view, ch) in channels.iter().enumerate() {
        let mine: Vec<&Paragraph> = paras.iter().filter(|p| p.view == view).collect();
        texts.push(paragraph_chars(ch, &mine, revised, &[]));
    }
    let mut next = vec![0usize; channels.len()];
    let mut out = String::new();
    let lines = mark_lines(marks, anchor_unix_s);
    let mut mark = 0;
    for p in &paras {
        let k = next[p.view];
        next[p.view] += 1;
        let chars = &texts[p.view][k];
        let spans = display_spans(chars, &channels[p.view].revisions, policy);
        // the runner-up readings are not part of the text
        let text: String = spans
            .iter()
            .filter(|s| !s.sup)
            .map(|s| s.text.as_str())
            .collect();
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
pub fn mark_lines(marks: &[f64], anchor_unix_s: Option<f64>) -> Vec<(f64, String)> {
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
            let clock = match anchor_unix_s {
                Some(a) => utc_hms(a + t),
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
/// frame) and the spacing between them; an empty `heights` is "unknown": draw everything.
pub fn visible_range(heights: &[f32], spacing: f32, top: f32, bottom: f32) -> Range<usize> {
    let mut y = 0.0;
    let (mut first, mut last) = (heights.len(), 0);
    for (i, h) in heights.iter().enumerate() {
        let end = y + h;
        if end >= top && y <= bottom {
            first = first.min(i);
            last = i + 1;
        }
        y = end + spacing;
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
    /// Heights of the paragraphs as drawn last frame.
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
    /// Whether the text has a sender label to show, with the key it was computed for (paragraphs, characters): the
    /// label column is kept only then (an RTTY text has no `DE <call>`, and an empty column would indent every line).
    pub labels: Option<((usize, usize), bool)>,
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
    pub anchor_unix_s: Option<f64>,
    /// Stream time now.
    pub now_s: f64,
    /// Country file for the callsign tooltip.
    pub cty: Option<&'a CtyTable>,
    /// The "my callsign" highlights.
    pub highlights: &'a [Highlight],
    /// Work-area switch lines.
    pub dividers: &'a [crate::state::Divider],
    /// Show the time of each transmission.
    pub show_time: bool,
    /// Label each transmission with its sender when the text says who it is (T15.19).
    pub sender_labels: bool,
    /// The operator's own callsign (its transmissions are labelled "JA").
    pub my_call: &'a str,
    /// When the operator transmitted by the PTT of the radio (T40.9): a paragraph that touches such a stretch is labelled "JA" as well.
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
/// `cw_engine::paragraph::is_dimmed`, the one the page's JS repeats on `testdata/ui/dim-vectors.json`.
pub fn dim_mean(
    ch: &ChannelView,
    p: &Paragraph,
    has_successor: bool,
    drawn: &[DChar],
    now_s: f64,
) -> Option<f32> {
    let letters: Vec<&cw_core::decoder::DecodedChar> = ch.chars[p.range.clone()]
        .iter()
        .filter(|c| c.token != SPACE)
        .collect();
    let t_last = letters.last()?.time_s;
    let confs: Vec<f32> = letters.iter().map(|c| c.confidence).collect();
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
/// two characters of low confidence (RTTY noise that decoded to a `U` or a `V`, RU5-17).
pub fn is_noise(chars: &[DChar]) -> bool {
    let signs: Vec<&DChar> = chars.iter().filter(|c| c.text != " ").collect();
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

/// Space above a 12 point caption (time, sender) so that its baseline meets the baseline of a line of `size` points (U4).
pub fn caption_drop(size: f32) -> f32 {
    ((size - 12.0) * BASELINE_RATIO).max(0.0)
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

/// The sender of a transmission from its text (`None` when the text does not say).
pub fn sender_of(spans: &[Span]) -> Option<String> {
    let text: String = spans.iter().map(|s| s.text.as_str()).collect();
    let words: Vec<&str> = text.split_whitespace().collect();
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

/// A word at the end of the newest paragraph counts as finished after this many seconds of
/// silence (or when its channel is closed).
pub const WORD_DONE_AFTER_S: f64 = 1.5;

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
    let paras = paragraphs(&shown, cx.anchor_unix_s);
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
        texts.push(paragraph_chars(ch, &mine, revised, cx.highlights));
    }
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
    // the sender label column exists only when some paragraph has a label (L6-B3)
    let label_column = cx.sender_labels && {
        let key = (
            paras.len(),
            texts.iter().flatten().map(Vec::len).sum::<usize>(),
        );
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
            || (!cx.tx.is_empty() && paras.iter().any(|p| cx.tx.overlaps(p.t_start_s, p.t_end_s)))
    };
    let width = ui.available_width();
    if (width - view.width).abs() > 0.5
        || view.heights.len() != paras.len()
        || view.dim_slot != cx.dim_low_confidence
    {
        view.heights.clear();
        view.width = width;
        view.dim_slot = cx.dim_low_confidence;
    }
    let spacing = ui.spacing().item_spacing.y;
    let mut heights = vec![0.0f32; paras.len()];
    let jump = std::mem::take(&mut view.jump);
    let goto = view
        .goto
        .take()
        .and_then(|(c, t)| goto_paragraph(&paras, c, t));
    let known = view.heights.len() == paras.len();
    let old_heights = view.heights.clone();
    let mut clicked = None;
    let out = egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .stick_to_bottom(true)
        .show_viewport(ui, |ui, viewport| {
            let visible = if known {
                visible_range(
                    &old_heights,
                    spacing,
                    viewport.min.y - 40.0,
                    viewport.max.y + 40.0,
                )
            } else {
                0..paras.len()
            };
            let mut next = vec![0usize; shown.len()];
            let mut div = 0;
            for (i, p) in paras.iter().enumerate() {
                let k = next[p.view];
                next[p.view] += 1;
                if known && !visible.contains(&i) && goto != Some(i) {
                    ui.add_space(old_heights[i] + spacing);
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
                let last_complete = newest[p.view] != Some(i)
                    || ch.closed
                    || cx.now_s - p.t_end_s >= WORD_DONE_AFTER_S;
                let spans =
                    classified_spans(&texts[p.view][k], &ch.revisions, policy, last_complete);
                if spans.is_empty() || (cx.hide_noise && is_noise(&texts[p.view][k])) {
                    heights[i] = (ui.cursor().top() - y0 - spacing).max(0.0);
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
                    )
                } else {
                    None
                };
                let at_boundary = boundary[p.view] == Some(k);
                let (r, c) = draw_paragraph(ui, p, &spans, cx, label_column, dim, at_boundary);
                if c.is_some() {
                    clicked = c;
                }
                heights[i] = (ui.cursor().top() - y0 - spacing).max(0.0);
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
/// line stands just before its first character, one row high, in the dimmed-caption colour of the theme, and never blinks.
pub fn paint_boundary(ui: &egui::Ui, rect: egui::Rect, size: f32, theme: &Theme) {
    let row = ui.fonts_mut(|f| f.row_height(&egui::FontId::monospace(size)));
    let x = rect.left() - 1.0;
    ui.painter().line_segment(
        [egui::pos2(x, rect.top()), egui::pos2(x, rect.top() + row)],
        egui::Stroke::new(1.0, theme.text_dim),
    );
}

/// A thin line of text between paragraphs ("— Contest · CQ WW CW —").
fn draw_divider(ui: &mut egui::Ui, text: &str, theme: &Theme) {
    ui.vertical_centered(|ui| {
        ui.label(egui::RichText::new(text).size(12.0).color(theme.warn));
    });
}

/// Draws one paragraph; returns its response and the callsign clicked in it.
fn draw_paragraph(
    ui: &mut egui::Ui,
    p: &Paragraph,
    spans: &[Span],
    cx: &TranscriptCtx,
    label_column: bool,
    dim: Option<f32>,
    at_boundary: bool,
) -> (egui::Response, Option<String>) {
    let (theme, size) = (cx.theme, cx.size);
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
                                    .size(12.0)
                                    .monospace()
                                    .color(theme.text_faint),
                            );
                            if cx
                                .marks
                                .iter()
                                .any(|m| crate::session::mark_covers(*m, p.t_start_s, p.t_end_s))
                            {
                                ui.label(egui::RichText::new("✎").size(12.0).color(theme.warn))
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
                        if let Some(sender) = sender_of(spans).or(own_tx.then(String::new)) {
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
                                        .size(12.0)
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
                let segs =
                    crate::textpanel::without_row_start_spaces(segments_marked(spans, at_boundary));
                // the thin line before the first dimmed word, drawn at the left edge of the label that holds that word and nothing else
                let mark = if at_boundary {
                    boundary_segment(&segs)
                } else {
                    None
                };
                if let [Segment::Job(only)] = segs.as_slice() {
                    let job = layout_job(only, size, text_theme);
                    let r = ui.add(egui::Label::new(job).wrap().selectable(true));
                    if mark.is_some() {
                        paint_boundary(ui, r.rect, size, text_theme);
                    }
                    return;
                }
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    for (si, seg) in segs.iter().enumerate() {
                        if crate::textpanel::gap_has_no_room(ui, seg, size, text_theme) {
                            continue;
                        }
                        match seg {
                            Segment::Job(v) => {
                                let r = ui.add(
                                    egui::Label::new(layout_job(v, size, text_theme))
                                        .selectable(true),
                                );
                                if mark == Some(si) {
                                    paint_boundary(ui, r.rect, size, text_theme);
                                }
                            }
                            Segment::Hovered(s) => {
                                let r = ui.add(
                                    egui::Label::new(layout_job(
                                        std::slice::from_ref(s),
                                        size,
                                        text_theme,
                                    ))
                                    .selectable(true),
                                );
                                if mark == Some(si) {
                                    paint_boundary(ui, r.rect, size, text_theme);
                                }
                                if let Some(h) = &s.hover {
                                    r.on_hover_text(h);
                                }
                            }
                            Segment::Call(call, v) => {
                                let alts: Vec<&str> =
                                    v.iter().filter_map(|s| s.hover.as_deref()).collect();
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
                                    paint_boundary(ui, r.rect, size, text_theme);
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

    fn view(id: u32, times: &[f64]) -> ChannelView {
        ChannelView {
            id,
            freq_hz: 600.0,
            wpm: None,
            chars: times
                .iter()
                .map(|&t| DecodedChar::new(encode("E").unwrap()[0], t, 1.0))
                .collect(),
            revisions: Vec::new(),
            zone_marks: Vec::new(),
            settled_t: None,
            closed: false,
            closed_at_s: None,
        }
    }

    fn tok(s: &str) -> Vec<u8> {
        encode(s).unwrap()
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
            alt: None,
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
        let p = paragraphs(&[view(0, &[3725.0])], Some(1_700_000_000.0));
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
        v.revisions.push(AppliedRevision {
            t_start: 0.9,
            t_end: 10.6,
            raw: "EEEE".into(),
            alternatives: vec![],
            raw_tokens: tok("EEEE"),
            ctx_tokens: tok("TTTT"),
        });
        let paras = paragraphs(std::slice::from_ref(&v), None);
        assert_eq!(paras.len(), 2);
        let refs: Vec<&Paragraph> = paras.iter().collect();
        let texts = paragraph_chars(&v, &refs, true, &[]);
        let joined: Vec<String> = texts
            .iter()
            .map(|t| t.iter().map(|c| c.text.as_str()).collect::<String>())
            .collect();
        assert_eq!(joined, vec!["TTTT".to_string(), String::new()]);
        // without the context the raw text is split as the pause says
        let raw = paragraph_chars(&v, &refs, false, &[]);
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
            alt: None,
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
    }

    #[test]
    fn a_revision_of_a_new_transmission_is_not_pulled_into_the_paragraph_before_by_a_space() {
        // PR-1: the partner ends with <KN>, 14 s later the next transmission begins; the decoder stamped the space of the quiet break
        // with the time of the first letter of the new transmission, and the revision of that transmission starts there
        let mut v = view(0, &[1.0, 1.5, 15.5, 15.5, 16.0, 16.5]);
        v.chars[2].token = SPACE;
        v.revisions.push(AppliedRevision {
            t_start: 15.5,
            t_end: 16.6,
            raw: "EEE".into(),
            alternatives: vec![],
            raw_tokens: tok("EEE"),
            ctx_tokens: tok("TTT"),
        });
        let paras = paragraphs(std::slice::from_ref(&v), None);
        assert_eq!(paras.len(), 2, "the pause is a paragraph boundary");
        let refs: Vec<&Paragraph> = paras.iter().collect();
        let t = paragraph_chars(&v, &refs, true, &[]);
        let text = |k: usize| t[k].iter().map(|c| c.text.as_str()).collect::<String>();
        assert_eq!(text(0), "EE", "the earlier transmission is whole and alone");
        assert_eq!(text(1), "TTT", "the revised one starts its own paragraph");
    }

    #[test]
    fn a_revision_that_starts_before_its_first_character_stays_with_it() {
        // the revision starts 0.2 s before the second paragraph's first character
        let mut v = view(0, &[1.0, 1.5, 10.0, 10.5]);
        v.revisions.push(AppliedRevision {
            t_start: 9.8,
            t_end: 10.6,
            raw: "EE".into(),
            alternatives: vec![],
            raw_tokens: tok("EE"),
            ctx_tokens: tok("TT"),
        });
        let paras = paragraphs(std::slice::from_ref(&v), None);
        let refs: Vec<&Paragraph> = paras.iter().collect();
        let t = paragraph_chars(&v, &refs, true, &[]);
        assert_eq!(
            t[0].iter().map(|c| c.text.as_str()).collect::<String>(),
            "EE"
        );
        assert_eq!(
            t[1].iter().map(|c| c.text.as_str()).collect::<String>(),
            "TT"
        );
    }

    #[test]
    fn no_paragraph_starts_with_a_space() {
        let mut v = view(0, &[1.0, 10.0, 10.0, 10.5]);
        v.chars[1].token = SPACE; // a space stamped with the time of the next character
        let paras = paragraphs(std::slice::from_ref(&v), None);
        let refs: Vec<&Paragraph> = paras.iter().collect();
        let t = paragraph_chars(&v, &refs, false, &[]);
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
        let chars = paragraph_chars(&v, &refs, false, &[]);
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
            let text = copy_text(&[v], Some(3600.0), &Policy::default(), false, &[2.0]);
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
        let t = paragraph_chars(&v, &refs, false, &h);
        let marks: Vec<bool> = t[0].iter().map(|c| c.alarm.is_some()).collect();
        assert_eq!(marks, vec![false, true, true]);
        // a revision over the whole text: its characters keep the highlight
        v.revisions.push(AppliedRevision {
            t_start: 0.9,
            t_end: 2.1,
            raw: "EEE".into(),
            alternatives: vec![],
            raw_tokens: tok("EEE"),
            ctx_tokens: tok("TTT"),
        });
        let t = paragraph_chars(&v, &refs, true, &h);
        assert!(t[0].iter().all(|c| c.alarm == Some(OwnCallKind::Exact)));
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
            unsettled: false,
        };
        assert_eq!(
            sender_of(&[sp("SP9XYZ DE DL1ABC "), sp("GM K")]).as_deref(),
            Some("DL1ABC")
        );
        assert_eq!(sender_of(&[sp("NAME HANS")]), None);
        // the turnover of two stations in one paragraph (RTTY) has no single sender
        assert_eq!(
            sender_of(&[sp("SP9ABC DE DL1XYZ 599 14 K DL1XYZ DE SP9ABC 599 15 K")]),
            None
        );
    }

    #[test]
    fn only_paragraphs_in_the_viewport_are_chosen() {
        let heights = vec![20.0; 10]; // spacing 5: item i spans 25*i .. 25*i+20
        assert_eq!(visible_range(&heights, 5.0, 0.0, 30.0), 0..2);
        assert_eq!(visible_range(&heights, 5.0, 100.0, 130.0), 4..6);
        assert_eq!(visible_range(&heights, 5.0, 1000.0, 1100.0), 0..0);
        assert_eq!(visible_range(&[], 5.0, 0.0, 10.0), 0..0);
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
                    alt: None,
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
        let drawn = paragraph_chars(v, &refs, false, &[]);
        dim_mean(v, &paras[0], has_successor, &drawn[0], now_s)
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
        let mut drawn = paragraph_chars(&v, &refs, false, &[]).remove(0);
        for c in &mut drawn {
            c.confidence = 1.0;
        }
        assert!(dim_mean(&v, &paras[0], true, &drawn, 9.0).is_some());
        drawn[1].alarm = Some(cw_lang::owncall::OwnCallKind::Exact);
        assert!(dim_mean(&v, &paras[0], true, &drawn, 9.0).is_none());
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
        let drawn = paragraph_chars(&v, &refs, false, &[]);
        let spans = classified_spans(&drawn[0], &[], &Policy::default(), true);
        let theme = Theme::dark();
        let scope = DimScope::default();
        let cx = TranscriptCtx {
            policy: &Policy::default(),
            revised: false,
            theme: &theme,
            size: 24.0,
            anchor_unix_s: utc.then_some(1.7e9),
            now_s: 100.0,
            cty: None,
            highlights: &[],
            dividers: &[],
            show_time: true,
            sender_labels: false,
            my_call: "",
            tx: &cw_lang::txgate::TxGate::new(),
            marks: if marked { &[5.0] } else { &[] },
            hide_noise: false,
            dim_low_confidence: with_slot,
            dim_scope: &scope,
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
                        rect = draw_paragraph(ui, &paras[0], &spans, &cx, false, dim, false)
                            .0
                            .rect;
                    });
            });
            out.textures_delta.clear();
        }
        rect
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
