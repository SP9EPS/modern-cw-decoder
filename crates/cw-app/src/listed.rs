//! A callsign of the list on the exchange card (T67.20): what is said of it, the dots under it, and the lines of text that name it (the one-line forms of
//! the card and the list of the channels). The page has the same in `listedSpans` and `listedInstead` of `web/exchcard.js`.

use crate::strings::{fill, s as txt};
use crate::theme::Theme;
use cw_lang::exch_card::ListedCall;
use eframe::egui;
use std::ops::Range;
use std::sync::Arc;

/// The callsigns of the list that a card shows: of the run area and of the caller area.
pub type Listed = [Option<ListedCall>; 2];

/// What the tooltip says of a callsign of the list, of which the card has read `read`.
pub fn tip(read: &str) -> String {
    fill(txt().card_from_list, &[read])
}

/// The radius of the dots, points.
pub const DOT_R: f32 = 0.9;

/// Dots under what was drawn at `at`, `up` points over its lower edge. A line would say that the second opinion read it.
pub fn dots(ui: &egui::Ui, at: egui::Rect, up: f32, theme: &Theme) {
    let y = at.bottom() - up;
    let line = [egui::pos2(at.left(), y), egui::pos2(at.right(), y)];
    ui.painter().extend(egui::Shape::dotted_line(
        &line,
        theme.dim_mark(),
        4.0,
        DOT_R,
    ));
}

/// Where the callsigns of the list stand in a line of both areas (`DL1ABC: 5NN 14 | SP8ABC`), counted in characters: that of the run area in front of the
/// separator, that of the caller behind it. An area that the line leaves out has none.
pub fn spans(line: &str, listed: &Listed) -> Vec<Range<usize>> {
    found(line, listed).into_iter().map(|(s, _)| s).collect()
}

/// [`spans`] with the callsign that each is of.
fn found<'a>(line: &str, listed: &'a Listed) -> Vec<(Range<usize>, &'a ListedCall)> {
    let sep = line.find(crate::cards::LINE_SEP).unwrap_or(line.len());
    let part = |(i, l): (usize, &'a Option<ListedCall>)| {
        let from = if i == 0 { 0 } else { sep };
        let to = if i == 0 { sep } else { line.len() };
        let l = l.as_ref()?;
        let shown = &l.shown;
        let at = from + line.get(from..to)?.find(shown.as_str())?;
        let start = line.get(..at)?.chars().count();
        Some((start..start + shown.chars().count(), l))
    };
    listed.iter().enumerate().filter_map(part).collect()
}

/// The tooltip of a line with callsigns of the list: `other` first, then what is said of each, with its name. `None` when there is nothing to say.
pub fn line_tip(other: Option<&str>, listed: &Listed) -> Option<String> {
    let of = |l: &ListedCall| format!("{}: {}", l.shown, tip(&l.read));
    let mut lines: Vec<String> = other.map(str::to_string).into_iter().collect();
    lines.extend(listed.iter().flatten().map(of));
    (!lines.is_empty()).then(|| lines.join("\n"))
}

/// The dots under the callsigns of the list in a line that was drawn at `at`.
pub fn dots_in_line(
    ui: &egui::Ui,
    at: egui::Pos2,
    galley: &Arc<egui::Galley>,
    listed: &Listed,
    theme: &Theme,
) {
    use egui::text::CCursor;
    for s in spans(galley.text(), listed) {
        let mut from = CCursor::new(s.start);
        // a callsign that begins a wrapped row begins there, not at the end of the row before
        from.prefer_next_row = true;
        let from = galley.pos_from_cursor(from);
        let to = galley.pos_from_cursor(CCursor::new(s.end));
        let call = egui::Rect::from_min_max(from.min, to.max);
        dots(ui, call.translate(at.to_vec2()), 0.0, theme);
    }
}

/// The line with what the card has read in small print after each callsign of the list (T67.46d): one line has no room under it.
fn with_read(job: egui::text::LayoutJob, listed: &Listed, theme: &Theme) -> egui::text::LayoutJob {
    let byte = |chars: usize| {
        job.text
            .char_indices()
            .nth(chars)
            .map_or(job.text.len(), |(i, _)| i)
    };
    let cuts: Vec<(usize, &str)> = (found(&job.text, listed).into_iter())
        .map(|(s, l)| (byte(s.end), l.read.as_str()))
        .collect();
    let mut out = egui::text::LayoutJob {
        text: String::new(),
        sections: Vec::new(),
        ..job.clone()
    };
    for s in &job.sections {
        let end = s.byte_range.end.0;
        let start = s.byte_range.start.0;
        let mut from = start;
        for (at, read) in cuts.iter().filter(|(at, _)| *at > start && *at <= end) {
            out.append(job.text.get(from..*at).unwrap_or(""), 0.0, s.format.clone());
            let mut small = s.format.clone();
            small.font_id.size *= 0.7;
            small.color = theme.text_dim;
            out.append(&format!(" {read}"), 0.0, small);
            from = *at;
        }
        out.append(job.text.get(from..end).unwrap_or(""), 0.0, s.format.clone());
    }
    out
}

/// A one-line form of the card as a label, with the dots and the tooltip of its callsigns of the list; `warning` is what the zone mark of the line says.
pub fn line_label(
    ui: &mut egui::Ui,
    job: egui::text::LayoutJob,
    listed: &Listed,
    warning: Option<&str>,
    theme: &Theme,
) -> egui::Response {
    let mut job = with_read(job, listed, theme);
    job.wrap.max_width = ui.available_width();
    let galley = ui.painter().layout_job(job);
    let r = ui.label(Arc::clone(&galley));
    dots_in_line(ui, r.rect.min, &galley, listed, theme);
    match line_tip(warning, listed) {
        Some(tip) => r.on_hover_text(tip),
        None => r,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(shown: &str, read: &str) -> Option<ListedCall> {
        Some(ListedCall {
            shown: shown.into(),
            read: read.into(),
        })
    }

    #[test]
    fn a_callsign_of_the_list_is_found_in_its_own_part_of_the_line() {
        let both = [call("DL1ABC", "DL1ABD"), call("SP8ABC", "SP8ABD")];
        let line = "⇄ 1100: DL1ABC: 5NN 14 | SP8ABC";
        assert_eq!(spans(line, &both), [8..14, 25..31]);
        // the callsign stands in the other area only: not that one
        assert_eq!(spans("– | DL1ABC: 5NN", &[both[0].clone(), None]), []);
        let second = spans("DL1ABC | DL1ABC", &[None, both[0].clone()]);
        assert_eq!(second.first(), Some(&(9..15)));
        assert_eq!(spans(line, &[None, None]), []);
        // a line without a separator is of the run area
        assert_eq!(spans("DL1ABC", &both).first(), Some(&(0..6)));
    }

    #[test]
    fn the_tooltip_of_a_line_names_the_callsign_it_is_of() {
        let one = [None, call("SP8ABC", "SP8ABD")];
        let said = "SP8ABC: słyszany tu wcześniej; tym razem karta odczytała SP8ABD";
        assert_eq!(line_tip(None, &one).as_deref(), Some(said));
        assert_eq!(line_tip(Some("15"), &one), Some(format!("15\n{said}")));
        assert_eq!(line_tip(Some("15"), &[None, None]).as_deref(), Some("15"));
        assert_eq!(line_tip(None, &[None, None]), None);
    }

    #[test]
    fn a_line_has_what_the_card_has_read_in_small_print_after_the_callsign_of_the_list() {
        let theme = Theme::dark();
        let font = egui::FontId::monospace(14.0);
        let line = |text: &str, listed: &Listed| {
            let job = crate::cards::line_job(text, font.clone(), theme.text, theme.warn);
            with_read(job, listed, &theme)
        };
        let both = [call("DL1ABC", "DL1ABD"), call("SP8ABC", "SP8ABD")];
        let job = line("DL1ABC: 5NN 14 \u{26A0} | SP8ABC", &both);
        assert_eq!(job.text, "DL1ABC DL1ABD: 5NN 14 \u{26A0} | SP8ABC SP8ABD");
        let small = |s: &&egui::text::LayoutSection| s.format.font_id.size < 10.0;
        let small: Vec<&str> = (job.sections.iter().filter(small))
            .map(|s| &job.text[s.byte_range.start.0..s.byte_range.end.0])
            .collect();
        assert_eq!(small, [" DL1ABD", " SP8ABD"]);
        assert_eq!(
            line("DL1ABC: 5NN 14 | SP8ABC", &[None, None]).text,
            "DL1ABC: 5NN 14 | SP8ABC"
        );
    }

    #[test]
    fn the_dots_of_a_line_stand_under_its_callsign_also_in_a_wrapped_row() {
        let ctx = egui::Context::default();
        let theme = Theme::dark();
        let one = [None, call("SP8ABC", "SP8ABD")];
        for (width, wrapped) in [(400.0, false), (120.0, true)] {
            let mut rect = egui::Rect::NOTHING;
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                ui.set_max_width(width);
                let font = egui::FontId::monospace(13.0);
                let job =
                    crate::cards::line_job("DL1ABC: 5NN 14 | SP8ABC", font, theme.text, theme.warn);
                rect = line_label(ui, job, &one, None, &theme).rect;
            });
            out.textures_delta.clear();
            let found = out.shapes.iter().filter_map(|c| match &c.shape {
                egui::Shape::Circle(c) => Some(c.center),
                _ => None,
            });
            let found: Vec<egui::Pos2> = found.collect();
            assert!(found.len() > 5, "{width}: {found:?}");
            let below = |p: &egui::Pos2| (p.y - rect.bottom()).abs() < 0.5;
            assert!(found.iter().all(below), "{width}: {found:?} {rect:?}");
            let left = found.iter().map(|p| p.x).fold(f32::MAX, f32::min);
            assert_eq!(left < rect.left() + 60.0, wrapped, "{width}: {left}");
        }
    }
}
