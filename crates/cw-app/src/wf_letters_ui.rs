//! The decoded letters on the waterfall: on the traces of the horizontal view (FUNC6.3), and as whole words beside the traces of the vertical one
//! (FUNC6.4). What the program asks for, and how it draws the answer. Which letters stand there, and where, is decided in `cw_lang::wf_letters`
//! (SPEC §29). The page draws them the same way (`web/wf-letters.js`): `testdata/ui/wf-letter-looks.json` and `testdata/ui/wf-vertical.json` hold the
//! numbers, the colours and the places of both.

use crate::app::CwApp;
use crate::theme::ThemeChoice;
use crate::waterfall::{Style, ROWS};
use crate::waterfall_look::Kind;
use crate::workspace::Workspace;
use cw_engine::zoom::View;
use cw_lang::alert::Highlight;
use cw_lang::wf_letters::{
    line_places, LetterKind, LetterView, LineView, PictureLine, PictureWord, LINE_H,
};
use egui::Color32;

/// The size of the letters, points.
const LETTER_PT: f32 = 12.0;
/// The height of a letter with the free line around it, points.
const LETTER_H: f64 = 13.2;
/// The height of the letters alone, points: a pointer this near a word is on it. The trace of another station right beside a word stays free.
const LETTER_HIT: f64 = 9.0;
/// Two stations whose traces are closer than this do not both show their letters, points: a letter (8.75) and the outline around it (1.75).
/// Nearer, the outline of one would cut into the other.
const LETTER_ROW: f64 = 10.5;
/// The width of the outline of a letter, points: half of it is outside the letter. No ground under it, so that a trace is seen between
/// the letters.
const LETTER_EDGE: f32 = 3.5;
/// Words whose tone is this near that of a station are its words, Hz: half of the reach of a click.
const SAME_TONE_HZ: f64 = 15.0;
/// A picture smaller than this shows no letters, points.
const LETTER_MIN_W: f64 = 80.0;
const LETTER_MIN_H: f64 = 40.0;

/// The colours of the letters: those of the text, for the ground of a picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Inks {
    plain: Color32,
    call: Color32,
    /// The own callsign: it stands on `own_back`, in a frame of its own colour.
    own: Color32,
    own_back: Color32,
    /// A letter the decoder is not sure of.
    dim: Color32,
    /// The outline.
    edge: Color32,
}

const fn hex(rgb: u32) -> Color32 {
    Color32::from_rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
}

/// The dark pictures; those of the light theme too.
const DARK: Inks = Inks {
    plain: hex(0xffffff),
    call: hex(0x60caff),
    own: hex(0xffd479),
    own_back: hex(0x4a3305),
    dim: hex(0x9cacc0),
    edge: hex(0x020610),
};
const CONTRAST: Inks = Inks {
    plain: hex(0xffffff),
    call: hex(0x5ce1ff),
    own: hex(0xffff4d),
    own_back: hex(0x3d3300),
    dim: hex(0xf2f2f2),
    edge: hex(0x000000),
};
/// At night the letters are brighter than in the text: there the plain ones have the amber of the traces, and the callsigns are too close to them.
const NIGHT: Inks = Inks {
    plain: hex(0xecc8a4),
    call: hex(0xf0c060),
    own: hex(0xf0c060),
    own_back: hex(0x3a2806),
    dim: hex(0xaa7d4e),
    edge: hex(0x0a0602),
};
/// The look with dark signals on a light ground.
const PAPER: Inks = Inks {
    plain: hex(0x12234a),
    call: hex(0x005a95),
    own: hex(0x794600),
    own_back: hex(0xffe7a8),
    dim: hex(0x526579),
    edge: hex(0xf5f2ea),
};
/// The same look in the amber of the night.
const PAPER_NIGHT: Inks = Inks {
    plain: hex(0x1c1006),
    call: hex(0x5a1f00),
    own: hex(0xf0c060),
    own_back: hex(0x3a2806),
    dim: hex(0x523a22),
    edge: hex(0xd08c50),
};

/// The colours of the letters in a palette; `light_look`: the look of the picture is dark on light.
fn letter_inks(theme: ThemeChoice, light_look: bool) -> Inks {
    match (theme, light_look) {
        (ThemeChoice::Night, true) => PAPER_NIGHT,
        (_, true) => PAPER,
        (ThemeChoice::Night, false) => NIGHT,
        (ThemeChoice::Contrast, false) => CONTRAST,
        (ThemeChoice::Dark | ThemeChoice::Light | ThemeChoice::System, false) => DARK,
    }
}

/// The settings of the text that the letters follow, and the stations whose words go first.
#[derive(Clone, Debug, PartialEq)]
struct Choices {
    uncertain_below: f32,
    unreadable_below: Option<f32>,
    revised: bool,
    front: Vec<u32>,
}

/// The letters to ask for: a picture of `w` by `h` points that shows `across` columns and the tones `tones` (top, bottom), with letters
/// `char_w` wide. `None` when it shows none.
fn letter_view(
    w: f64,
    h: f64,
    tones: (f64, f64),
    across: usize,
    char_w: f64,
    choices: Option<Choices>,
) -> Option<LetterView> {
    let c = choices?;
    let room = w >= LETTER_MIN_W && h >= LETTER_MIN_H && char_w > 0.0 && tones.1 > tones.0;
    room.then_some(LetterView {
        letter_cols: char_w * across as f64 / w,
        height: h,
        lo_hz: tones.0,
        hi_hz: tones.1,
        letter_h: LETTER_H,
        row_h: LETTER_ROW,
        uncertain_below: c.uncertain_below,
        unreadable_below: c.unreadable_below,
        revised: c.revised,
        front: c.front,
    })
}

/// The words of the vertical picture to ask for: `w` by `h` points that show the tones `tones` (left, right), with letters `char_w` wide.
/// `None` when it shows none.
fn line_view(
    w: f64,
    h: f64,
    tones: (f64, f64),
    char_w: f64,
    choices: Option<Choices>,
) -> Option<LineView> {
    let c = choices?;
    let room = w >= LETTER_MIN_W && h >= LETTER_MIN_H && char_w > 0.0 && tones.1 > tones.0;
    room.then_some(LineView {
        letter_w: char_w,
        width: w,
        lo_hz: tones.0,
        hi_hz: tones.1,
        row_h: h / ROWS as f64,
        uncertain_below: c.uncertain_below,
        unreadable_below: c.unreadable_below,
        revised: c.revised,
        front: c.front,
    })
}

/// What stands on a picture `V`, as it was last worked out: words `T`.
#[derive(Debug)]
pub(crate) struct Worked<V, T> {
    /// What it was worked out from: the version of the letters, the stretch of time of a stopped picture ([`STRETCH_LIVE`] for the live
    /// one), the picture, the marks of the alarms.
    made_of: Option<(u64, [u64; 2], V, Vec<Highlight>)>,
    out: Vec<T>,
}

impl<V, T> Default for Worked<V, T> {
    fn default() -> Self {
        Worked {
            made_of: None,
            out: Vec::new(),
        }
    }
}

impl<V: PartialEq, T> Worked<V, T> {
    /// What `work` gives for the picture `view`: asked again only when a letter (`version`), a mark or the picture is another one than the last
    /// time, not on every frame.
    fn of(
        &mut self,
        version: u64,
        stretch: [u64; 2],
        view: V,
        marks: &[Highlight],
        work: impl FnOnce(&V) -> Vec<T>,
    ) -> &[T] {
        let same = self.made_of.as_ref().is_some_and(|(v, s, of, m)| {
            *v == version && *s == stretch && *of == view && m == marks
        });
        if !same {
            self.out = work(&view);
            self.made_of = Some((version, stretch, view, marks.to_vec()));
        }
        &self.out
    }
}

/// The stretch of a live picture: its left edge moves with every column and is no reason to work the words out again.
const STRETCH_LIVE: [u64; 2] = [0, 0];

/// The words of the horizontal picture.
pub(crate) type LetterWords = Worked<LetterView, PictureWord>;
/// The lines of words of the vertical picture.
pub(crate) type LetterLines = Worked<LineView, PictureLine>;

/// The picture in pixels of the screen.
#[derive(Clone, Copy, Debug)]
struct PixelBox {
    x: f64,
    y: f64,
    w: f64,
    /// How many columns stand across it.
    across: usize,
    /// Pixels a point.
    scale: f64,
}

/// A word in its place, in whole pixels of the screen, so that no letter trembles beside its neighbour while the picture moves.
#[derive(Clone, Debug, PartialEq)]
struct Spot {
    kind: LetterKind,
    /// The tone of its station.
    hz: f64,
    /// The left edge of its first letter.
    x: f64,
    /// The middle of its height.
    y: f64,
    /// Its width up to the right edge of its last letter.
    w: f64,
    /// The width from `x` and the height around `y` of the box in which the pointer is on the word.
    hit: (f64, f64),
    letters: Vec<SpotLetter>,
}

/// A letter of a [`Spot`].
#[derive(Clone, Debug, PartialEq)]
struct SpotLetter {
    /// Its left edge from that of the word.
    dx: f64,
    text: &'static str,
    /// Drawn in the colour of the letters the decoder is not sure of.
    dim: bool,
    slanted: bool,
}

/// The nearest whole number, a half up (as `Math.round` of the page).
fn whole(v: f64) -> f64 {
    (v + 0.5).floor()
}

/// Where the words stand. `place` gives the column of a stream time (`None`: it is not known); a letter is `char_w` pixels wide. A word that
/// is not on the picture is left out.
fn letter_spots(
    words: &[PictureWord],
    pic: PixelBox,
    char_w: f64,
    place: impl Fn(f64) -> Option<f64>,
) -> Vec<Spot> {
    let step = pic.w / pic.across as f64;
    words
        .iter()
        .filter_map(|word| {
            let column = place(word.at_s)?;
            let width = |text: &str| char_w * text.chars().count() as f64;
            let lefts: Vec<f64> = word
                .letters
                .iter()
                .map(|l| whole(l.ahead * step - width(l.text) / 2.0))
                .collect();
            let first = *lefts.first()?;
            let w = lefts.last()? - first + width(word.letters.last()?.text);
            let x = whole(pic.x + column * step) + first;
            // the box of the own callsign hides what is under it, so all of it is the word
            let high = if word.kind == LetterKind::Own {
                LETTER_H
            } else {
                LETTER_HIT
            };
            (x + w >= pic.x && x <= pic.x + pic.w).then(|| Spot {
                kind: word.kind,
                hz: word.hz,
                x,
                y: whole(pic.y + word.y * pic.scale),
                w,
                hit: (w, high * pic.scale),
                letters: word
                    .letters
                    .iter()
                    .zip(&lefts)
                    .map(|(l, left)| SpotLetter {
                        dx: left - first,
                        text: l.text,
                        dim: l.uncertain,
                        slanted: l.uncertain && l.text != "?",
                    })
                    .collect(),
            })
        })
        .collect()
}

/// Where the words of `lines` stand. `places` are those of [`line_places`] (points from the top edge); the picture begins at `x`, `y` (pixels) and a
/// letter is `letter_w` points wide, `scale` pixels a point. The space before the next word is a part of the word for the pointer, and the lines of a
/// station touch: a click in its text always means it.
fn line_spots(
    lines: &[PictureLine],
    places: &[(usize, f64)],
    (x, y): (f64, f64),
    letter_w: f64,
    scale: f64,
) -> Vec<Spot> {
    let mut out = Vec::new();
    for (line, at) in places
        .iter()
        .filter_map(|&(i, at)| Some((lines.get(i)?, at)))
    {
        let place = |letters: usize| whole(x + (line.x + letters as f64 * letter_w) * scale);
        let mut before = 0; // letters of the line, with the spaces
        for (k, word) in line.words.iter().enumerate() {
            let left = place(before);
            let mut letters = Vec::with_capacity(word.letters.len());
            let mut n = 0;
            for l in &word.letters {
                letters.push(SpotLetter {
                    dx: whole(n as f64 * letter_w * scale),
                    text: l.text,
                    dim: l.uncertain,
                    slanted: l.uncertain && l.text != "?",
                });
                n += l.text.chars().count();
            }
            before += n + 1;
            let w = n as f64 * letter_w * scale;
            let last = k + 1 == line.words.len();
            out.push(Spot {
                kind: word.kind,
                hz: word.hz,
                x: left,
                y: whole(y + at * scale),
                w,
                hit: (if last { w } else { place(before) - left }, LINE_H * scale),
                letters,
            });
        }
    }
    out
}

/// A word on the picture: its place for the pointer, points, and the tone of its station.
pub(crate) type WordPlace = (egui::Rect, f64);

/// The words of `spots` for the pointer; a screen with `scale` pixels a point.
fn word_places(spots: &[Spot], scale: f64) -> Vec<WordPlace> {
    let point = |x: f64, y: f64| egui::pos2((x / scale) as f32, (y / scale) as f32);
    spots
        .iter()
        .map(|s| {
            let half = s.hit.1 / 2.0;
            let box_of =
                egui::Rect::from_min_max(point(s.x, s.y - half), point(s.x + s.hit.0, s.y + half));
            (box_of, s.hz)
        })
        .collect()
}

/// The tone of the station whose word stands under `pos` in the picture `pic`; where the rows of two stations meet, that of the nearer one. On a word
/// the pointer means the trace of its station; the part of a word that the edge of the picture cuts off is not there.
pub(crate) fn word_at(words: &[WordPlace], pic: egui::Rect, pos: egui::Pos2) -> Option<f64> {
    words
        .iter()
        .filter(|(r, _)| pic.intersect(*r).contains(pos))
        .min_by(|(a, _), (b, _)| {
            let far = |r: &egui::Rect| (r.center().y - pos.y).abs();
            far(a).total_cmp(&far(b))
        })
        .map(|w| w.1)
}

/// Whether the words of the station of the tone `hz`, whose trace stands at `x`, are on the left of it: the last one before the right edge writes there.
pub(crate) fn left_of_trace(words: &[WordPlace], hz: f64, x: f32) -> bool {
    words
        .iter()
        .any(|(r, tone)| (tone - hz).abs() < SAME_TONE_HZ && r.right() <= x)
}

/// Draws a word: its outline is the word in the colour of the edge, eight times around its place (`egui` has no outlined text).
fn paint_spot(painter: &egui::Painter, s: &Spot, char_w: f64, ink: &Inks) {
    let scale = f64::from(painter.pixels_per_point());
    let own = s.kind == LetterKind::Own;
    let colour = match s.kind {
        LetterKind::Plain => ink.plain,
        LetterKind::Call => ink.call,
        LetterKind::Own => ink.own,
    };
    let mut job = egui::text::LayoutJob::default();
    job.wrap.max_width = f32::INFINITY;
    let mut end = 0.0; // of the letter before, pixels from the left edge of the word
    for l in &s.letters {
        let format = egui::TextFormat {
            font_id: egui::FontId::monospace(LETTER_PT),
            color: if l.dim && !own { ink.dim } else { colour },
            italics: l.slanted,
            ..Default::default()
        };
        job.append(l.text, ((l.dx - end) / scale) as f32, format);
        end = l.dx + char_w * l.text.chars().count() as f64;
    }
    let galley = painter.layout_job(job);
    // whole pixels again: the letters are as sharp as those of the labels
    let point = |x: f64, y: f64| egui::pos2((x / scale) as f32, (y / scale) as f32);
    let top = whole(s.y - f64::from(galley.size().y) * scale / 2.0);
    if own {
        // the own callsign is one box, however far its letters are from each other
        let half = whole(LETTER_H / 2.0 * scale);
        let rect = egui::Rect::from_min_max(
            point(s.x - 2.0 * scale, s.y - half),
            point(s.x + s.w + 2.0 * scale, s.y + half),
        );
        let frame = egui::Stroke::new(1.0, ink.own);
        painter.rect(rect, 0.0, ink.own_back, frame, egui::StrokeKind::Inside);
    } else {
        let far = whole(f64::from(LETTER_EDGE) / 2.0 * scale);
        let near = whole(f64::from(LETTER_EDGE) / 2.0 * scale * std::f64::consts::FRAC_1_SQRT_2);
        for (dx, dy) in [
            (-far, 0.0),
            (far, 0.0),
            (0.0, -far),
            (0.0, far),
            (-near, -near),
            (near, -near),
            (-near, near),
            (near, near),
        ] {
            let at = point(s.x + dx, top + dy);
            painter.galley_with_override_text_color(at, galley.clone(), ink.edge);
        }
    }
    painter.galley(point(s.x, top), galley, colour);
}

impl CwApp {
    /// Whether the vertical picture in the look `style` has words: not the ridge look, whose lines cover the picture.
    pub(crate) fn has_words(&self, style: &Style) -> bool {
        style.kind != Kind::Ridge && self.letter_choices().is_some()
    }

    /// The settings of the text that the letters on the waterfall follow, or `None` for no letters: in the Learn area they would give the
    /// answer away, and RTTY has none. The chosen station and the DX station keep their words first where two stations are too close for both.
    fn letter_choices(&self) -> Option<Choices> {
        let area = self.extra.workspace_kind();
        if !self.extra.wf_letters || area == Workspace::Learn || self.extra.rtty_enabled {
            return None;
        }
        let dx = match area {
            Workspace::Dx => self.extra.dx_call.trim().to_uppercase(),
            _ => String::new(),
        };
        let labels = if dx.is_empty() {
            Vec::new()
        } else {
            self.channel_call_labels()
        };
        let is_dx = |channel: u32| {
            labels
                .iter()
                .any(|(ch, label)| *ch == channel && crate::cards::is_dx_label(label, &dx))
        };
        Some(Choices {
            uncertain_below: self.extra.uncertain_below,
            unreadable_below: self
                .extra
                .show_unreadable
                .then_some(self.extra.unreadable_below),
            revised: self.revised_shown(),
            front: self
                .state
                .channels
                .iter()
                .filter(|c| !c.closed && (self.chosen_fill(c.id).is_some() || is_dx(c.id)))
                .map(|c| c.id)
                .collect(),
        })
    }

    /// The letters on the traces of the horizontal picture `pic`, which shows the tones of `span` and has slid by `frac` of a column. Gives back
    /// where the words stand, for the pointer.
    pub(crate) fn paint_letters(
        &mut self,
        painter: &egui::Painter,
        pic: egui::Rect,
        seen: View,
        frac: f32,
        style: &Style,
    ) -> Vec<WordPlace> {
        let across = self.columns_across();
        let scale = f64::from(painter.pixels_per_point());
        let font = egui::FontId::monospace(LETTER_PT);
        let char_w = f64::from(painter.fonts_mut(|f| f.glyph_width(&font, '0')));
        let view = letter_view(
            f64::from(pic.width()),
            f64::from(pic.height()),
            (seen.hz_at(0.0), seen.hz_at(1.0)),
            across,
            char_w,
            self.letter_choices(),
        );
        let (Some(view), Some(from_s)) = (view, self.state.seen_history().begins_s()) else {
            self.letter_words = LetterWords::default();
            return Vec::new();
        };
        let marks = self.state.alert.highlights();
        let log = &self.state.letters;
        let to_s = self.state.past_ends_s();
        let stretch = to_s.map_or(STRETCH_LIVE, |to| [from_s.to_bits(), to.to_bits()]);
        let words = self
            .letter_words
            .of(log.version(), stretch, view, marks, |v| match to_s {
                Some(to) => log.layout_until(v, marks, from_s, to),
                None => log.layout(v, marks, from_s),
            });
        // the first column that the picture shows; a profile line of the ridge look stands where its column ends, a column of the others
        // around its middle
        let ridge = if style.kind == Kind::Ridge { 0.5 } else { 0.0 };
        let first = (ROWS - across) as f64 - ridge + f64::from(frac);
        let at = PixelBox {
            x: f64::from(pic.left()) * scale,
            y: f64::from(pic.top()) * scale,
            w: f64::from(pic.width()) * scale,
            across,
            scale,
        };
        let spots = letter_spots(words, at, char_w * scale, |t_s| {
            Some(self.state.seen_history().place_of(t_s)? - first)
        });
        let ink = letter_inks(self.extra.theme_choice(), style.light);
        let clipped = painter.with_clip_rect(painter.clip_rect().intersect(pic));
        for s in &spots {
            paint_spot(&clipped, s, char_w * scale, &ink);
        }
        word_places(&spots, scale)
    }

    /// The whole words beside the traces of the vertical picture `pic` (FUNC6.4), which shows the tones of `span` and has slid by `frac` of a row. Only
    /// `shown` of it is seen: the rest is under the scale while a banner lies over the top (`pic` begins under it). A line that would touch one of the
    /// boxes `taken` (the labels, the marks at the scale) is not drawn. Gives back where the words stand, for the pointer. The ridge look has none: its
    /// lines cover the picture.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn paint_lines(
        &mut self,
        painter: &egui::Painter,
        pic: egui::Rect,
        shown: egui::Rect,
        seen: View,
        frac: f32,
        style: &Style,
        taken: &[egui::Rect],
    ) -> Vec<WordPlace> {
        let scale = f64::from(painter.pixels_per_point());
        let font = egui::FontId::monospace(LETTER_PT);
        let char_w = f64::from(painter.fonts_mut(|f| f.glyph_width(&font, '0')));
        let view = line_view(
            f64::from(pic.width()),
            f64::from(pic.height()),
            (seen.hz_at(0.0), seen.hz_at(1.0)),
            char_w,
            self.letter_choices().filter(|_| style.kind != Kind::Ridge),
        );
        let (Some(view), Some(from_s)) = (view, self.state.seen_history().begins_s()) else {
            self.letter_lines = LetterLines::default();
            return Vec::new();
        };
        let row_h = view.row_h;
        let marks = self.state.alert.highlights();
        let to_s = self.state.past_ends_s();
        let stretch = to_s.map_or(STRETCH_LIVE, |to| [from_s.to_bits(), to.to_bits()]);
        let log = &mut self.state.letters;
        let version = log.line_version();
        let lines = self
            .letter_lines
            .of(version, stretch, view, marks, |v| match to_s {
                Some(to) => log.lines_past(v, marks, (from_s, to)),
                None => log.lines(v, marks, from_s),
            });
        let (x, y) = (f64::from(pic.left()), f64::from(pic.top()));
        let taken: Vec<[f64; 4]> = taken
            .iter()
            .map(|r| {
                [
                    f64::from(r.left()) - x,
                    f64::from(r.top()) - y,
                    f64::from(r.right()) - x,
                    f64::from(r.bottom()) - y,
                ]
            })
            .collect();
        let size = (char_w, row_h, f64::from(shown.bottom()) - y);
        let places = line_places(lines, size, &taken, |t_s| {
            let column = self.state.seen_history().place_of(t_s)?;
            Some((ROWS as f64 - column + f64::from(frac)) * row_h)
        });
        let spots = line_spots(lines, &places, (x * scale, y * scale), char_w, scale);
        let ink = letter_inks(self.extra.theme_choice(), style.light);
        let clipped = painter.with_clip_rect(painter.clip_rect().intersect(shown));
        for s in &spots {
            paint_spot(&clipped, s, char_w * scale, &ink);
        }
        word_places(&spots, scale)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{ModeChoice, Settings};
    use crate::waterfall_ui as wf;
    use cw_engine::EngineEvent;
    use cw_lang::wf_label::{place_floors, Placed, Span, MAX_FLOORS};
    use cw_lang::wf_letters::{LineLetter, LineWord, PictureLetter, Stamp, LINE_TOP};
    use serde_json::Value;

    fn num(v: &Value) -> f64 {
        v.as_f64().unwrap_or_else(|| panic!("no number: {v}"))
    }

    fn list(v: &Value) -> &Vec<Value> {
        v.as_array().unwrap_or_else(|| panic!("no list: {v}"))
    }

    fn kind(v: &Value) -> LetterKind {
        match v.as_str() {
            Some("plain") => LetterKind::Plain,
            Some("call") => LetterKind::Call,
            Some("own") => LetterKind::Own,
            _ => panic!("no kind: {v}"),
        }
    }

    /// FUNC6.3: the letters have the same sizes, colours and places as on the page: both read `testdata/ui/wf-letter-looks.json`
    /// (described in `tools/web/test-wf-letters.mjs`).
    #[test]
    fn the_letters_look_as_on_the_page() {
        let v: Value =
            serde_json::from_str(include_str!("../../../testdata/ui/wf-letter-looks.json"))
                .unwrap();
        let close = |a: f64, b: f64| (a - b).abs() < 1e-5;
        for (name, have) in [
            ("size", f64::from(LETTER_PT)),
            ("height", LETTER_H),
            ("hit", LETTER_HIT),
            ("row", LETTER_ROW),
            ("edge", f64::from(LETTER_EDGE)),
            ("min_w", LETTER_MIN_W),
            ("min_h", LETTER_MIN_H),
        ] {
            assert!(close(num(&v["numbers"][name]), have), "{name}: {have}");
        }

        assert_eq!(list(&v["inks"]).len(), 10, "five palettes, two grounds");
        for row in list(&v["inks"]) {
            let ink = letter_inks(
                ThemeChoice::parse(row["theme"].as_str().unwrap()),
                row["light_look"].as_bool().unwrap(),
            );
            for (name, have) in [
                ("plain", ink.plain),
                ("call", ink.call),
                ("own", ink.own),
                ("own_back", ink.own_back),
                ("dim", ink.dim),
                ("edge", ink.edge),
            ] {
                let have = format!("#{:02x}{:02x}{:02x}", have.r(), have.g(), have.b());
                assert_eq!(row[name].as_str(), Some(have.as_str()), "{name}: {row}");
            }
        }

        for row in list(&v["asks"]) {
            let choices = choices_of(&row["choices"]);
            let tones = (num(&row["tones"][0]), num(&row["tones"][1]));
            let (w, h) = (num(&row["w"]), num(&row["h"]));
            let across = num(&row["across"]) as usize;
            let view = letter_view(w, h, tones, across, num(&row["char_w"]), choices.clone());
            assert_eq!(view.is_some(), row["letter_cols"].is_number(), "{row}");
            let (Some(view), Some(c)) = (view, choices) else {
                continue;
            };
            assert!(close(view.letter_cols, num(&row["letter_cols"])), "{row}");
            assert_eq!(view.height, h);
            assert_eq!((view.lo_hz, view.hi_hz), tones);
            assert_eq!((view.letter_h, view.row_h), (LETTER_H, LETTER_ROW));
            assert_eq!(
                (view.uncertain_below, view.unreadable_below, view.revised),
                (c.uncertain_below, c.unreadable_below, c.revised)
            );
            assert_eq!(view.front, c.front);
        }

        for scene in list(&v["spots"]) {
            let words: Vec<PictureWord> = list(&scene["words"])
                .iter()
                .map(|w| PictureWord {
                    channel: 0,
                    kind: kind(&w["kind"]),
                    hz: num(&w["hz"]),
                    y: num(&w["y"]),
                    at_s: num(&w["at_s"]),
                    letters: list(&w["letters"])
                        .iter()
                        .map(|l| PictureLetter {
                            ahead: num(&l["ahead"]),
                            text: Box::leak(l["text"].as_str().unwrap().into()),
                            uncertain: l["uncertain"].as_bool().unwrap(),
                        })
                        .collect(),
                })
                .collect();
            let pic = PixelBox {
                x: num(&scene["x"]),
                y: num(&scene["y"]),
                w: num(&scene["w"]),
                across: num(&scene["across"]) as usize,
                scale: num(&scene["scale"]),
            };
            let (known, left, per_s) = (
                num(&scene["known_from_s"]),
                num(&scene["left_s"]),
                num(&scene["columns_per_s"]),
            );
            let got = letter_spots(&words, pic, num(&scene["char_w"]), |t_s| {
                (t_s >= known).then_some((t_s - left) * per_s)
            });
            let want = list(&scene["want"]);
            assert_eq!(got.len(), want.len(), "{}", scene["name"]);
            for (g, w) in got.iter().zip(want) {
                let at = close(g.x, num(&w["x"])) && close(g.y, num(&w["y"]));
                assert!(at && close(g.w, num(&w["w"])), "{}: {g:?}", scene["name"]);
                assert_eq!(g.kind, kind(&w["kind"]));
                assert!(close(g.hz, num(&w["hz"])), "{}: {g:?}", scene["name"]);
                assert_eq!(g.letters.len(), list(&w["letters"]).len());
                for (l, w) in g.letters.iter().zip(list(&w["letters"])) {
                    assert!(close(l.dx, num(&w["dx"])), "{}: {g:?}", scene["name"]);
                    assert_eq!(Some(l.text), w["text"].as_str());
                    assert_eq!(Some(l.dim), w["dim"].as_bool());
                    assert_eq!(Some(l.slanted), w["slanted"].as_bool());
                }
            }
        }
    }

    fn choices_of(c: &Value) -> Option<Choices> {
        c.is_object().then(|| Choices {
            uncertain_below: num(&c["uncertain_below"]) as f32,
            unreadable_below: c["unreadable_below"].as_f64().map(|p| p as f32),
            revised: c["revised"].as_bool().unwrap(),
            front: list(&c["front"]).iter().map(|f| num(f) as u32).collect(),
        })
    }

    /// FUNC6.4: the words and the labels of the vertical picture stand at the same places as on the page: both read `testdata/ui/wf-vertical.json`
    /// (described in `tools/web/test-wf-lines.mjs`).
    #[test]
    fn the_words_of_the_vertical_picture_stand_as_on_the_page() {
        let v: Value =
            serde_json::from_str(include_str!("../../../testdata/ui/wf-vertical.json")).unwrap();
        let close = |a: f64, b: f64| (a - b).abs() < 1e-5;
        for (name, have) in [
            ("line", LINE_H),
            ("line_top", LINE_TOP),
            ("floor", f64::from(wf::LABEL_FLOOR_H)),
            ("floors", MAX_FLOORS as f64),
            ("cursor", f64::from(wf::CURSOR_TEXT_H)),
            ("cursor_below", f64::from(wf::CURSOR_TEXT_BELOW)),
            ("flash_top", f64::from(wf::FLASH_V_TOP)),
        ] {
            assert!(close(num(&v["numbers"][name]), have), "{name}: {have}");
        }

        for row in list(&v["asks"]) {
            let choices = choices_of(&row["choices"]);
            let tones = (num(&row["tones"][0]), num(&row["tones"][1]));
            let (w, h, char_w) = (num(&row["w"]), num(&row["h"]), num(&row["char_w"]));
            assert_eq!(num(&row["rows"]) as usize, ROWS);
            let view = line_view(w, h, tones, char_w, choices.clone());
            assert_eq!(view.is_some(), row["row_h"].is_number(), "{row}");
            let (Some(view), Some(c)) = (view, choices) else {
                continue;
            };
            assert!(close(view.row_h, num(&row["row_h"])), "{row}");
            assert_eq!((view.letter_w, view.width), (char_w, w));
            assert_eq!((view.lo_hz, view.hi_hz), tones);
            assert_eq!(
                (view.uncertain_below, view.unreadable_below, view.revised),
                (c.uncertain_below, c.unreadable_below, c.revised)
            );
            assert_eq!(view.front, c.front);
        }

        for row in list(&v["floors"]) {
            let span = |s: &Value| -> Option<Span> {
                s.is_array().then(|| (num(&s[0]) as f32, num(&s[1]) as f32))
            };
            let items: Vec<(Span, Option<Span>)> = list(&row["items"])
                .iter()
                .map(|i| (span(&i[0]).unwrap(), span(&i[1])))
                .collect();
            let taken: Vec<Span> = list(&row["taken"]).iter().filter_map(span).collect();
            let floors = num(&row["floors"]) as usize;
            let got = place_floors(&items, &taken, num(&row["gap"]) as f32, floors);
            let want: Vec<Option<Placed>> = list(&row["want"])
                .iter()
                .map(|w| {
                    w.is_object().then(|| Placed {
                        short: w["short"].as_bool().unwrap(),
                        floor: num(&w["floor"]) as usize,
                    })
                })
                .collect();
            assert_eq!(got, want, "{}", row["name"]);
        }

        for row in list(&v["notes"]) {
            let of = |key: &str| num(&row[key]) as f32;
            let edges = (num(&row["edges"][0]) as f32, num(&row["edges"][1]) as f32);
            let left = row["left"].as_bool().unwrap();
            let got = wf::note_from(of("at"), of("trace"), left, of("w"), edges);
            assert!((got - of("want")).abs() < 1e-3, "{}: {got}", row["name"]);
        }

        for scene in list(&v["scenes"]) {
            let name = &scene["name"];
            let lines: Vec<PictureLine> = list(&scene["lines"])
                .iter()
                .map(|l| PictureLine {
                    channel: num(&l["channel"]) as u32,
                    x: num(&l["x"]),
                    at_s: num(&l["at_s"]),
                    ahead: num(&l["ahead"]),
                    words: list(&l["words"])
                        .iter()
                        .map(|w| LineWord {
                            kind: kind(&w["kind"]),
                            hz: num(&w["hz"]),
                            letters: list(&w["letters"])
                                .iter()
                                .map(|l| LineLetter {
                                    text: Box::leak(l["text"].as_str().unwrap().into()),
                                    uncertain: l["uncertain"].as_bool().unwrap(),
                                })
                                .collect(),
                        })
                        .collect(),
                })
                .collect();
            let taken: Vec<[f64; 4]> = list(&scene["taken"])
                .iter()
                .map(|b| [num(&b[0]), num(&b[1]), num(&b[2]), num(&b[3])])
                .collect();
            let of = |key: &str| num(&scene[key]);
            let size = (of("letter_w"), of("row_h"), of("height"));
            let places = line_places(&lines, size, &taken, |t_s| {
                let rows = (of("now_s") - t_s) * of("rows_per_s") + of("slid");
                (t_s >= of("known_from_s")).then_some(rows * of("row_h"))
            });
            let want = list(&scene["want"]["places"]);
            assert_eq!(places.len(), want.len(), "{name}: {places:?}");
            for ((i, y), w) in places.iter().zip(want) {
                let same = *i == num(&w[0]) as usize && close(*y, num(&w[1]));
                assert!(same, "{name}: {i} at {y}, want {w}");
            }
            let at = (of("x"), of("y"));
            let got = line_spots(&lines, &places, at, of("letter_w"), of("scale"));
            let want = list(&scene["want"]["spots"]);
            assert_eq!(got.len(), want.len(), "{name}");
            for (g, w) in got.iter().zip(want) {
                let at = close(g.x, num(&w["x"])) && close(g.y, num(&w["y"]));
                let hit = close(g.hit.0, num(&w["hit"][0])) && close(g.hit.1, num(&w["hit"][1]));
                assert!(at && hit && close(g.w, num(&w["w"])), "{name}: {g:?}");
                assert_eq!(g.kind, kind(&w["kind"]));
                assert!(close(g.hz, num(&w["hz"])), "{name}: {g:?}");
                assert_eq!(g.letters.len(), list(&w["letters"]).len());
                for (l, w) in g.letters.iter().zip(list(&w["letters"])) {
                    assert!(close(l.dx, num(&w["dx"])), "{name}: {g:?}");
                    assert_eq!(Some(l.text), w["text"].as_str());
                    assert_eq!(Some(l.dim), w["dim"].as_bool());
                    assert_eq!(Some(l.slanted), w["slanted"].as_bool());
                }
            }
        }
    }

    /// The text `text` of the station `channel`, a letter every 0.4 s from `t0`.
    fn say(app: &mut CwApp, channel: u32, text: &str, t0: f64) {
        send(app, channel, text, t0, 0.4);
    }

    fn send(app: &mut CwApp, channel: u32, text: &str, t0: f64, step_s: f64) {
        for (k, token) in cw_core::token::encode(text)
            .unwrap()
            .into_iter()
            .enumerate()
        {
            let ch = cw_core::decoder::DecodedChar::new(token, t0 + step_s * k as f64, 0.9);
            app.state.apply(EngineEvent::Char { channel, ch });
        }
        // the statuses of the engine after it: the last word has ended
        for time_s in [app.state.stream_time_s, app.state.stream_time_s + 4.0] {
            let channels = app.state.channels.iter().filter(|c| !c.closed);
            let channels = channels
                .map(|c| cw_engine::ChannelInfo {
                    channel: c.id,
                    freq_hz: c.freq_hz,
                    wpm: None,
                    key_silence_s: None,
                    snr_db: None,
                })
                .collect();
            app.state.apply(EngineEvent::Status {
                stream_time_s: time_s,
                channels,
                recording_s: None,
                input_peak_dbfs: -20.0,
            });
        }
        for p in app.state.alert.take_pending() {
            app.state.alert.register(p, None, 1.0);
        }
    }

    fn open(app: &mut CwApp, channel: u32, freq_hz: f64) {
        app.state.apply(EngineEvent::ChannelOpened {
            channel,
            freq_hz,
            time_s: 0.0,
        });
    }

    /// A program with the horizontal view whose picture shows `seconds` of the band (nothing but noise).
    fn app_with(name: &str, seconds: f64) -> CwApp {
        app_on(name, seconds, None)
    }

    /// The same with a signal on the tone of a column (7.8125 Hz each): the program knows of a station there.
    fn app_on(name: &str, seconds: f64, column: Option<usize>) -> CwApp {
        let dir =
            cw_testkit::temp_dir().join(format!("cw-app-letters-{name}-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        let mut app = CwApp::with_settings(Settings::default(), dir.join("settings.json"));
        app.extra.wf_orient = "horizontal".into();
        let speed = app.extra.wf_speed_now();
        app.state.waterfall.set_rows_per_s(speed);
        app.mode = ModeChoice::Multi;
        app.state.letter_stamp = Some(Stamp::Start);
        let mut power = vec![1e-6; 513];
        if let Some(c) = column {
            power[c] = 1e-3;
        }
        for k in 0..(seconds / 0.032) as u32 {
            app.state.apply(EngineEvent::Spectrum {
                time_s: (f64::from(k) + 0.5) * 0.032,
                power: power.clone(),
                sound: Vec::new(),
            });
        }
        app
    }

    /// One frame of the waterfall, 900 by 300 points.
    fn frame(ctx: &egui::Context, app: &mut CwApp) -> Vec<egui::epaint::ClippedShape> {
        frame_with(ctx, app, Vec::new())
    }

    fn frame_with(
        ctx: &egui::Context,
        app: &mut CwApp,
        events: Vec<egui::Event>,
    ) -> Vec<egui::epaint::ClippedShape> {
        let size = egui::vec2(900.0, 300.0);
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            events,
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| app.waterfall_panel(ui));
        out.textures_delta.clear();
        out.shapes
    }

    /// The left button at `pos`.
    fn button(pos: egui::Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        }
    }

    /// A click at `at`: the pointer comes, the button goes down and up.
    fn click(ctx: &egui::Context, app: &mut CwApp, at: egui::Pos2, button: egui::PointerButton) {
        frame_with(ctx, app, vec![egui::Event::PointerMoved(at)]);
        for pressed in [true, false] {
            let event = egui::Event::PointerButton {
                pos: at,
                button,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            frame_with(ctx, app, vec![event]);
        }
    }

    fn context() -> egui::Context {
        let ctx = egui::Context::default();
        crate::glyphs::install(&ctx);
        ctx
    }

    /// The words with an outline of a frame and their places: the text pieces in the colour of the edge, eight for each word.
    fn outlined(shapes: &[egui::epaint::ClippedShape], ink: &Inks) -> Vec<(String, egui::Rect)> {
        let edges: Vec<(String, egui::Rect)> = shapes
            .iter()
            .filter_map(|c| match &c.shape {
                egui::Shape::Text(t) if t.override_text_color == Some(ink.edge) => {
                    let rect = egui::Rect::from_min_size(t.pos, t.galley.size());
                    Some((t.galley.text().to_string(), rect))
                }
                _ => None,
            })
            .collect();
        assert_eq!(edges.len() % 8, 0, "eight for each word");
        // they stand around the word: it is in the middle of them
        let place = |c: &[(String, egui::Rect)]| {
            let around = c.iter().fold(egui::Rect::NOTHING, |all, w| all | w.1);
            egui::Rect::from_center_size(around.center(), c[0].1.size())
        };
        edges
            .chunks(8)
            .map(|c| (c[0].0.clone(), place(c)))
            .collect()
    }

    fn texts(shapes: &[egui::epaint::ClippedShape], ink: &Inks) -> String {
        let words: Vec<String> = outlined(shapes, ink).into_iter().map(|w| w.0).collect();
        words.join(" ")
    }

    /// The areas with letters: Ragchew, Contest and DX, on the traces of the horizontal view and in whole words beside those of the vertical one; not
    /// the Learn area, whose exercise they would give away, not RTTY, and not with the setting off.
    #[test]
    fn the_letters_stand_in_both_views_of_the_areas_that_read() {
        let ctx = context();
        for orient in ["horizontal", "vertical"] {
            let want = "CQ DE SP9ABC";
            let mut app = app_with(&format!("areas-{orient}"), 12.0);
            app.extra.wf_orient = orient.into();
            open(&mut app, 0, 800.0);
            say(&mut app, 0, "CQ DE SP9ABC", 1.0);
            for area in ["ragchew", "contest", "dx"] {
                app.extra.workspace = area.into();
                let got = texts(&frame(&ctx, &mut app), &DARK);
                assert_eq!(got, want, "{orient}, {area}");
            }
            app.extra.workspace = "learn".into();
            assert_eq!(texts(&frame(&ctx, &mut app), &DARK), "", "the Learn area");
            app.extra.workspace = "ragchew".into();
            app.extra.rtty_enabled = true;
            assert_eq!(texts(&frame(&ctx, &mut app), &DARK), "", "RTTY");
            app.extra.rtty_enabled = false;
            app.extra.wf_letters = false;
            assert_eq!(texts(&frame(&ctx, &mut app), &DARK), "", "the setting");
            app.extra.wf_letters = true;
            assert_eq!(texts(&frame(&ctx, &mut app), &DARK), want);
            // the colours follow the palette and the look of the picture
            app.extra.theme = "night".into();
            assert_eq!(texts(&frame(&ctx, &mut app), &NIGHT), want);
            app.extra.wf_look = "paper".into();
            assert_eq!(texts(&frame(&ctx, &mut app), &PAPER_NIGHT), want);
            // the lines of the ridge look go over the whole vertical picture: words beside a trace would hide them
            say(&mut app, 0, "TU", 10.0);
            app.extra.wf_look = "ridges".into();
            let ridges = texts(&frame(&ctx, &mut app), &NIGHT);
            let want = if orient == "horizontal" { "TU" } else { "" };
            assert_eq!(ridges, want, "{orient}: the ridge look");
            app.extra.wf_look = "classic".into();
            assert!(texts(&frame(&ctx, &mut app), &NIGHT).contains("TU"));
        }
    }

    /// The words lie on the trace of their station, each at the time it was sent.
    #[test]
    fn a_word_lies_on_its_trace_at_its_time() {
        let ctx = context();
        let mut app = app_with("place", 12.0);
        open(&mut app, 0, 800.0);
        say(&mut app, 0, "CQ DE", 1.0);
        let shapes = frame(&ctx, &mut app);
        // the tone of the station: its marks at both edges of the picture (T39.12)
        let marks: Vec<[egui::Pos2; 2]> = shapes
            .iter()
            .filter_map(|c| match &c.shape {
                egui::Shape::LineSegment { points, stroke }
                    if (stroke.width - 2.0).abs() < 1e-6 && points[0].y == points[1].y =>
                {
                    Some(*points)
                }
                _ => None,
            })
            .collect();
        let left = marks.iter().map(|p| p[0].x).fold(f32::MAX, f32::min);
        let right = marks.iter().map(|p| p[1].x).fold(0.0, f32::max);
        let column = (right - left) / ROWS as f32;
        assert!(column > 2.0, "the marks at both edges: {marks:?}");
        let font = egui::FontId::monospace(LETTER_PT);
        let char_w = ctx.fonts_mut(|f| f.glyph_width(&font, '0'));
        let words = outlined(&shapes, &DARK);
        // the C and the D begin at 1.0 and 2.2 s and last 11 and 7 dots of 48 ms (nobody has measured the speed: 25 WPM); the picture
        // ends at 12.0 s
        assert_eq!(words.len(), 2);
        for ((word, rect), middle_s) in words.iter().zip([1.264, 2.368]) {
            let off = marks[0][0].y - rect.center().y;
            assert!(off.abs() <= 1.5, "{word}: {off} off its trace");
            let speed = crate::settings::WF_SPEED_DEFAULT as f32;
            let want = right - (12.0 - middle_s) * speed * column;
            let middle = rect.left() + char_w / 2.0;
            assert!(
                (middle - want).abs() <= column,
                "{word}: at {middle}, want {want}"
            );
        }
    }

    /// The trace of the vertical view, from the top of the picture to the axis: the line of the station at `x_hz` (T39.12).
    fn trace(shapes: &[egui::epaint::ClippedShape]) -> [egui::Pos2; 2] {
        let mut lines = shapes.iter().filter_map(|c| match &c.shape {
            egui::Shape::LineSegment { points, stroke }
                if (stroke.width - 1.5).abs() < 1e-6 && points[0].x == points[1].x =>
            {
                Some(*points)
            }
            _ => None,
        });
        lines.next().expect("the line of the station")
    }

    /// A program with the vertical view, one station at 800 Hz and `seconds` of picture.
    fn vertical(name: &str, seconds: f64) -> CwApp {
        let mut app = app_with(name, seconds);
        app.extra.wf_orient = "vertical".into();
        open(&mut app, 0, 800.0);
        app
    }

    /// The words of the vertical view stand right of the trace of their station, 7 points from its middle, each line at the height of the middle of the
    /// signal of its first word; the picture moves down and the words with it.
    #[test]
    fn a_line_of_words_stands_beside_its_trace_at_the_height_of_its_signal() {
        let ctx = context();
        let mut app = vertical("line", 12.0);
        say(&mut app, 0, "CQ DE SP9ABC", 1.0);
        let check = |app: &mut CwApp, now_s: f64| {
            let shapes = frame(&ctx, app);
            let [top, bottom] = trace(&shapes);
            let row = (bottom.y - top.y) / ROWS as f32;
            let speed = crate::settings::WF_SPEED_DEFAULT as f32;
            let words = outlined(&shapes, &DARK);
            let texts: Vec<&str> = words.iter().map(|w| w.0.as_str()).collect();
            assert_eq!(texts, ["CQ", "DE", "SP9ABC"]);
            // C and Q begin at 1.0 and 1.4 s and are 11 and 13 dots of 48 ms long, S and C at 3.4 and 5.4 s, 5 and 11 dots
            let middle = |from: f64, first: f64, to: f64, last: f64| {
                (from + to + 0.048 * (first + last) / 2.0) / 2.0
            };
            let cq = middle(1.0, 11.0, 1.4, 13.0);
            let call = middle(3.4, 5.0, 5.4, 11.0);
            for ((word, rect), at_s) in words.iter().zip([cq, cq, call]) {
                let want = top.y + (now_s - at_s) as f32 * speed * row;
                let off = rect.center().y - want;
                assert!(
                    off.abs() <= 1.5,
                    "{word}: {off} off the middle of its signal"
                );
            }
            for i in [0, 2] {
                let off = words[i].1.left() - (top.x + 7.0);
                assert!(off.abs() <= 1.0, "{}: {off} off its place", words[i].0);
            }
            let space = words[1].1.left() - words[0].1.right();
            assert!(
                (4.0..=10.0).contains(&space),
                "a letter between the words: {space}"
            );
        };
        check(&mut app, 12.0);
        for k in 375..438 {
            app.state.apply(EngineEvent::Spectrum {
                time_s: (f64::from(k) + 0.5) * 0.032,
                power: vec![1e-6; 513],
                sound: Vec::new(),
            });
        }
        check(&mut app, 14.0);
    }

    /// In the vertical view too a word means its station: the cursor stands on its trace and names its tone, and a click anywhere in the text tunes to
    /// it, also far from the trace and between two words. Under the line it is the tone of the column.
    #[test]
    fn a_click_in_a_line_of_words_tunes_to_its_station() {
        let ctx = context();
        let mut app = vertical("line-click", 12.0);
        say(&mut app, 0, "CQ DE", 1.0);
        let shapes = frame(&ctx, &mut app);
        let line = trace(&shapes);
        let words = outlined(&shapes, &DARK);
        let (cq, de) = (words[0].1, words[1].1);
        let between = egui::pos2((cq.right() + de.left()) / 2.0, cq.center().y);
        let hz_of = |x: f32| 800.0 + f64::from(x - line[0].x) * 4000.0 / 900.0;
        for (at, tuned, off) in [
            (cq.center(), 800.0, 1e-3),
            (between, 800.0, 1e-3),
            (de.right_center() - egui::vec2(1.0, 5.0), 800.0, 1e-3),
            (
                de.center() + egui::vec2(0.0, 10.0),
                hz_of(de.center().x),
                12.0,
            ),
        ] {
            app.mode = ModeChoice::Multi;
            frame_with(&ctx, &mut app, vec![egui::Event::PointerMoved(at)]);
            let shapes = frame(&ctx, &mut app);
            let named = shapes.iter().any(|c| match &c.shape {
                egui::Shape::Text(t) => {
                    let hz = t.galley.text().strip_suffix(" Hz");
                    let hz = hz.and_then(|x| x.parse::<f64>().ok());
                    // the text at the cursor, not the label of the station, which stands at the axis
                    t.pos.y < line[1].y - 20.0
                        && hz.is_some_and(|hz| (hz - tuned).abs() <= off + 0.5)
                }
                _ => false,
            });
            assert!(named, "{at:?}: the cursor names {tuned}");
            click(&ctx, &mut app, at, egui::PointerButton::Primary);
            let got = app.freq_hz;
            assert!((got - tuned).abs() <= off, "{at:?}: {got}, want {tuned}");
        }
    }

    /// The text at the cursor stands on the side of the trace without the words of the station it is on: on the left, and for the last station before the
    /// right edge, which writes to the left, at that edge.
    #[test]
    fn the_text_at_the_cursor_covers_no_word_of_its_station() {
        let ctx = context();
        // a hertz a point: the picture of 900 points shows the tones from 300 to 1200 Hz
        for (column, turned) in [(102, false), (147, true)] {
            let hz = 7.8125 * column as f64;
            let mut app = app_on(&format!("note-{column}"), 12.0, Some(column));
            app.extra.wf_orient = "vertical".into();
            app.extra.wf_span = "cw".into();
            open(&mut app, 0, hz);
            say(&mut app, 0, "TU SP9ABC", 7.0);
            let shapes = frame(&ctx, &mut app);
            let x = trace(&shapes)[0].x;
            let words = outlined(&shapes, &DARK);
            assert_eq!(words.len(), 2, "{words:?}");
            assert!(words.iter().all(|w| (w.1.right() < x) == turned));
            // on a word, and beside the trace on both sides of it, where a click goes to the station too and the longer text says so: for that one
            // there is no room at the right edge
            let mut at = vec![words[1].1.center()];
            if !turned {
                at.extend([egui::pos2(x - 5.0, 120.0), egui::pos2(x + 5.0, 120.0)]);
            }
            for at in at {
                frame_with(&ctx, &mut app, vec![egui::Event::PointerMoved(at)]);
                let shapes = frame(&ctx, &mut app);
                let axis = trace(&shapes)[1].y;
                let note: Vec<egui::Rect> = shapes
                    .iter()
                    .filter_map(|c| match &c.shape {
                        egui::Shape::Text(t) if t.galley.text().contains(" Hz") => {
                            Some(egui::Rect::from_min_size(t.pos, t.galley.size()))
                        }
                        _ => None,
                    })
                    .filter(|r| r.bottom() < axis - wf::LABEL_FLOOR_H)
                    .collect();
                assert_eq!(note.len(), 1, "{hz} {at:?}: {note:?}");
                let hit = outlined(&shapes, &DARK)
                    .into_iter()
                    .any(|w| w.1.x_range().intersects(note[0].x_range()));
                assert!(!hit, "{hz} {at:?}: {note:?}");
            }
        }
    }

    /// A line of words goes out where it would touch the label of a station at the axis; without the labels it goes on to the axis.
    #[test]
    fn a_line_goes_out_at_the_labels() {
        let ctx = context();
        let mut app = vertical("line-label", 12.0);
        say(&mut app, 0, "CQ", 1.0);
        let mut last = [0.0, 0.0]; // how far above the axis the line was seen last, with the labels and without them
        for k in 375..1100 {
            app.state.apply(EngineEvent::Spectrum {
                time_s: (f64::from(k) + 0.5) * 0.032,
                power: vec![1e-6; 513],
                sound: Vec::new(),
            });
            for (i, level) in ["call", "off"].into_iter().enumerate() {
                app.extra.wf_label_level = level.into();
                let shapes = frame(&ctx, &mut app);
                if let Some(word) = outlined(&shapes, &DARK).first() {
                    last[i] = trace(&shapes)[1].y - word.1.center().y;
                }
            }
        }
        let (label, line) = (wf::LABEL_FLOOR_H, LINE_H as f32 / 2.0);
        assert!((last[0] - (label + line)).abs() <= 2.0, "{last:?}");
        assert!((last[1] + line).abs() <= 2.0, "{last:?}");
    }

    /// The banner of an alarm lies over the top of the vertical picture: the picture begins under it, so the newest words are seen, and goes back when
    /// the banner goes. The labels stay at the axis, and the pointer means what is under it.
    #[test]
    fn the_vertical_picture_begins_under_the_banner_of_an_alarm() {
        let ctx = context();
        let mut app = vertical("banner", 12.0);
        app.state.alert.configure("SP9XYZ", true, true, None);
        say(&mut app, 0, "SP9XYZ 5NN CQ", 6.0);
        let frame = |app: &mut CwApp, events: Vec<egui::Event>| {
            let size = egui::vec2(900.0, 300.0);
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                events,
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                app.alert_banner(ui);
                app.waterfall_panel(ui);
            });
            out.textures_delta.clear();
            out.shapes
        };
        app.ui_time_s = 100.0;
        let plain = frame(&mut app, vec![]);
        assert!(app.banner_bottom.is_none());
        app.ui_time_s = 1.5;
        frame(&mut app, vec![]);
        let under = frame(&mut app, vec![]);
        let banner = app.banner_bottom.expect("the banner");
        assert!((30.0..=60.0).contains(&banner), "{banner}");
        let place = |shapes: &[egui::epaint::ClippedShape], text: &str| {
            let words = outlined(shapes, &DARK);
            words.into_iter().find(|w| w.0 == text).map(|w| w.1)
        };
        let (before, after) = (place(&plain, "CQ").unwrap(), place(&under, "CQ").unwrap());
        assert!((after.left() - before.left()).abs() < 0.01);
        assert!(
            (after.top() - before.top() - banner).abs() <= 1.0,
            "{before:?} {after:?}"
        );
        // the line of the station begins under the banner and ends at the axis, where it ended before
        let (was, is) = (trace(&plain), trace(&under));
        assert!((is[0].y - banner).abs() < 0.01 && (is[1].y - was[1].y).abs() < 0.01);
        // a click on the moved word is on it
        let at = after.center();
        for events in [
            vec![egui::Event::PointerMoved(at)],
            vec![button(at, true)],
            vec![button(at, false)],
        ] {
            app.mode = ModeChoice::Multi;
            app.freq_hz = 600.0;
            frame(&mut app, events);
        }
        assert!((app.freq_hz - 800.0).abs() < 1e-3, "{}", app.freq_hz);
    }

    /// Under a banner the low picture of Ragchew has room for a line of words or a label, not for both: the words stay, and the label is back when the
    /// banner goes. Without the words the label stays, and so it does on a picture that is always so low.
    #[test]
    fn on_a_low_picture_under_a_banner_the_words_go_before_the_labels() {
        let ctx = context();
        let mut app = vertical("low", 12.0);
        say(&mut app, 0, "TU", 10.0);
        let seen = |app: &mut CwApp, height: f32, banner: Option<f32>| {
            app.banner_bottom = banner;
            let whole = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, height));
            let input = egui::RawInput {
                screen_rect: Some(whole),
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                let at = ui.allocate_rect(whole, egui::Sense::click_and_drag());
                app.draw_vertical(ui, whole, &at);
            });
            out.textures_delta.clear();
            let words = texts(&out.shapes, &DARK);
            (words, app.wf_label_hits.len(), app.wf_reader_labels.len())
        };
        let tu = "TU".to_string();
        assert_eq!(seen(&mut app, 84.0, None), (tu.clone(), 1, 1));
        assert_eq!(seen(&mut app, 84.0, Some(40.0)), (tu.clone(), 0, 1));
        assert_eq!(
            seen(&mut app, 124.0, Some(40.0)),
            (tu, 1, 1),
            "room for both"
        );
        app.extra.wf_letters = false;
        assert_eq!(seen(&mut app, 84.0, Some(40.0)), (String::new(), 1, 1));
        app.extra.wf_letters = true;
        assert_eq!(seen(&mut app, 44.0, None).1, 1, "no banner");
    }

    /// On a word the pointer means the trace of its station: the text at the cursor names its tone, and a click tunes to it. Beside the words it means
    /// the tone under it, as without letters.
    #[test]
    fn a_click_on_a_word_tunes_to_its_station() {
        let ctx = context();
        let mut app = app_with("click", 12.0);
        open(&mut app, 0, 800.0);
        say(&mut app, 0, "CQ DE", 1.0);
        let words = outlined(&frame(&ctx, &mut app), &DARK);
        let (first, second) = (words[0].1, words[1].1);
        let hovered = |shapes: &[egui::epaint::ClippedShape]| -> Vec<String> {
            let texts = shapes.iter().filter_map(|c| match &c.shape {
                egui::Shape::Text(t) if t.galley.text().ends_with(" Hz") => {
                    Some(t.galley.text().to_string())
                }
                _ => None,
            });
            texts.collect()
        };
        // 15 Hz a point on the whole band: 4 points above the middle of the letters, clear of them, and between two words
        let (word, between) = (first.center(), (first.right() + second.left()) / 2.0);
        // on a word it is the tone of the station itself, beside it that of the row, to about half a point
        for (x, up, tuned, off) in [
            (word.x, 4.0, 800.0, 1e-3),
            (word.x, 6.0, 710.0, 8.0),
            (between, 4.0, 740.0, 8.0),
        ] {
            let at = egui::pos2(x, word.y - up);
            app.mode = ModeChoice::Multi;
            frame_with(&ctx, &mut app, vec![egui::Event::PointerMoved(at)]);
            let texts = hovered(&frame(&ctx, &mut app));
            let near = texts.iter().any(|t| {
                let hz = t.strip_suffix(" Hz").and_then(|x| x.parse::<f64>().ok());
                hz.is_some_and(|hz| (hz - tuned).abs() <= off)
            });
            assert!(near, "at the cursor {tuned}: {texts:?}");
            click(&ctx, &mut app, at, egui::PointerButton::Primary);
            assert!(
                (app.freq_hz - tuned).abs() <= off,
                "{tuned}: {}",
                app.freq_hz
            );
            assert_eq!(app.mode, ModeChoice::Single);
        }

        // where two words meet, the nearer one
        let row =
            |y: f32| egui::Rect::from_center_size(egui::pos2(100.0, y), egui::vec2(40.0, 13.0));
        let words = [(row(50.0), 700.0), (row(61.0), 900.0)];
        let pic = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(110.0, 65.0));
        let at =
            |x: f32, y: f32| word_at(&words, pic, egui::pos2(x, y)).map(|hz| hz.round() as i64);
        assert_eq!(at(100.0, 55.0), Some(700));
        assert_eq!(at(100.0, 56.0), Some(900));
        assert_eq!(
            (at(100.0, 43.0), at(79.0, 50.0), at(100.0, 68.0)),
            (None, None, None)
        );
        // what the edges of the picture cut off a word is not there
        assert_eq!((at(100.0, 66.0), at(111.0, 50.0)), (None, None));
    }

    /// The menu of the right button is for the tone under the pointer: on a word that of its station, on the scale and on the labels beside the
    /// picture that of the row (in the vertical view of the column). The seconds have no tone, so no menu opens on them, and none is for the
    /// tone of an earlier click.
    #[test]
    fn the_menu_is_for_the_tone_under_the_pointer_and_the_seconds_have_none() {
        let ctx = context();
        let mut app = app_with("menu", 12.0);
        open(&mut app, 0, 800.0);
        say(&mut app, 0, "CQ DE", 1.0);
        let find = |shapes: &[egui::epaint::ClippedShape], wanted: &dyn Fn(&str) -> bool| {
            let mut places = shapes.iter().filter_map(|c| match &c.shape {
                egui::Shape::Text(t) if wanted(t.galley.text()) => {
                    Some(t.pos + 0.5 * t.galley.size())
                }
                _ => None,
            });
            places.next().expect("the text")
        };
        // the tone of the menu that a right click at `at` opens
        let menu = |app: &mut CwApp, at: egui::Pos2| {
            egui::Popup::close_all(&ctx);
            click(&ctx, app, at, egui::PointerButton::Secondary);
            egui::Popup::is_any_open(&ctx).then(|| app.menu_freq.expect("a tone"))
        };
        let shapes = frame(&ctx, &mut app);
        let word = outlined(&shapes, &DARK)[0].1.center();
        let label = find(&shapes, &|t| t == "800 Hz");
        let scale = find(&shapes, &|t| t == "3000");
        let second = find(&shapes, &|t| t.starts_with('-') && t.ends_with(" s"));
        let on_word = menu(&mut app, word + egui::vec2(0.0, 4.0)).expect("a menu");
        assert!((on_word - 800.0).abs() < 1e-3, "{on_word}");
        assert_eq!(menu(&mut app, second), None, "the seconds");
        for (at, hz) in [(label, 800.0), (scale, 3000.0)] {
            let tone = menu(&mut app, at).expect("a menu");
            assert!((tone - hz).abs() <= 15.0, "{hz}: {tone}");
        }
        app.extra.wf_orient = "vertical".into();
        let column = find(&frame(&ctx, &mut app), &|t| t == "3000");
        let tone = menu(&mut app, column).expect("a menu");
        assert!((tone - 3000.0).abs() <= 15.0, "the column: {tone}");
    }

    /// The labels of the vertical view take the clicks on them; in the horizontal view, whose labels take none, they must not stay behind.
    #[test]
    fn no_label_of_the_vertical_view_takes_a_click_in_the_horizontal_one() {
        let ctx = context();
        let mut app = app_with("hits", 1.0);
        open(&mut app, 3, 800.0);
        app.extra.wf_orient = "vertical".into();
        frame(&ctx, &mut app);
        assert_eq!(app.wf_label_hits.len(), 1);
        app.extra.wf_orient = "horizontal".into();
        frame(&ctx, &mut app);
        assert!(app.wf_label_hits.is_empty());
    }

    /// The own callsign, which the alarm marked in the text, is one box of its own colour however far its letters are from each other; the
    /// word beside it has none.
    #[test]
    fn the_own_callsign_stands_in_one_box() {
        let ctx = context();
        let mut app = app_with("own", 12.0);
        app.state.alert.configure("SP9XYZ", true, true, None);
        open(&mut app, 0, 800.0);
        say(&mut app, 0, "SP9XYZ 5NN", 1.0);
        let shapes = frame(&ctx, &mut app);
        assert_eq!(texts(&shapes, &DARK), "5NN");
        let boxes: Vec<egui::Rect> = shapes
            .iter()
            .filter_map(|c| match &c.shape {
                egui::Shape::Rect(r) if r.fill == DARK.own_back => Some(r.rect),
                _ => None,
            })
            .collect();
        assert_eq!(boxes.len(), 1, "{boxes:?}");
        let inside = shapes.iter().any(|c| match &c.shape {
            egui::Shape::Text(t)
                if t.galley.text() == "SP9XYZ" && t.pos.y > boxes[0].top() - 4.0 =>
            {
                boxes[0]
                    .expand(1.0)
                    .contains_rect(egui::Rect::from_x_y_ranges(
                        t.pos.x..=t.pos.x + t.galley.size().x,
                        boxes[0].y_range(),
                    ))
            }
            _ => false,
        });
        assert!(inside, "the callsign in {boxes:?}");
        // all of the box is the word, also where its letters have ended: 6 points above their middle
        let at = boxes[0].center() - egui::vec2(0.0, 6.0);
        click(&ctx, &mut app, at, egui::PointerButton::Primary);
        assert!((app.freq_hz - 800.0).abs() < 1e-3, "{}", app.freq_hz);
    }

    /// Two stations too close for the letters of both: those of the chosen one stand, and in the DX area those of the DX station.
    #[test]
    fn the_chosen_station_and_the_dx_station_keep_their_words() {
        let ctx = context();
        let mut app = app_with("front", 12.0);
        app.extra.workspace = "contest".into();
        for (channel, hz, text) in [(1, 800.0, "CQ DL1ABC"), (2, 815.0, "CQ ZL7DX")] {
            open(&mut app, channel, hz);
            say(&mut app, channel, text, 1.0);
        }
        let first = texts(&frame(&ctx, &mut app), &DARK);
        assert!(
            !first.contains("ZL7DX") && first.contains("DL1ABC"),
            "{first}"
        );
        // a click on the label of the station in the picture
        app.wf_stations = vec![crate::waterfall_ui::WfStation {
            channel: 2,
            ..Default::default()
        }];
        app.radar_focus = (Some(2), None);
        assert_eq!(app.letter_choices().unwrap().front, [2]);
        let chosen = texts(&frame(&ctx, &mut app), &DARK);
        assert!(
            chosen.contains("ZL7DX") && !chosen.contains("DL1ABC"),
            "{chosen}"
        );

        // the DX station by the callsign of the card, only in the DX area
        app.radar_focus = (None, None);
        app.extra.dx_call = " zl7dx ".into();
        assert!(
            app.letter_choices().unwrap().front.is_empty(),
            "no DX card in Contest"
        );
        app.extra.workspace = "dx".into();
        app.extra.per_channel_cards = true;
        app.state.exch.set_per_channel(true);
        for (channel, hz, text) in [
            (1, 800.0, "CQ CQ DE DL1ABC DL1ABC "),
            (2, 815.0, "CQ CQ DE ZL7DX ZL7DX "),
        ] {
            app.state.exch.set_channel_freq(channel, hz);
            for (k, token) in cw_core::token::encode(text)
                .unwrap()
                .into_iter()
                .enumerate()
            {
                let ch = cw_core::decoder::DecodedChar::new(token, 1.0 + 0.1 * k as f64, 0.9);
                app.state.exch.push(channel, &ch);
            }
        }
        app.state.exch.tick(60.0);
        assert_eq!(app.letter_choices().unwrap().front, [2]);
    }

    /// The marks of the letters and the reading (with the context or without it) are those of the text.
    #[test]
    fn the_letters_follow_the_settings_of_the_text() {
        let mut app = app_with("choices", 1.0);
        let c = app.letter_choices().unwrap();
        assert_eq!(c.uncertain_below, app.extra.uncertain_below);
        assert_eq!(c.revised, app.extra.context);
        app.extra.uncertain_below = 0.45;
        app.extra.unreadable_below = 0.2;
        app.extra.show_unreadable = true;
        assert_eq!(app.letter_choices().unwrap().unreadable_below, Some(0.2));
        app.extra.show_unreadable = false;
        app.extra.context = !app.extra.context;
        let other = app.letter_choices().unwrap();
        assert_eq!(
            (other.uncertain_below, other.unreadable_below),
            (0.45, None)
        );
        assert_eq!(other.revised, !c.revised);
    }

    /// The words are worked out again when a letter comes, a mark or the picture changes, not on every frame.
    #[test]
    fn the_words_are_worked_out_only_after_a_change() {
        let mut app = app_with("cache", 12.0);
        open(&mut app, 0, 800.0);
        say(&mut app, 0, "CQ", 1.0);
        let view = |app: &CwApp, w: f64| {
            letter_view(w, 111.0, (300.0, 1200.0), 256, 7.2, app.letter_choices()).unwrap()
        };
        let mut kept = LetterWords::default();
        let mut count = |app: &CwApp, w: f64, marks: &[Highlight], from_s: f64| {
            let log = &app.state.letters;
            let words = kept.of(log.version(), STRETCH_LIVE, view(app, w), marks, |v| {
                log.layout(v, marks, from_s)
            });
            words.iter().map(|w| w.letters.len()).sum::<usize>()
        };
        assert_eq!(count(&app, 757.0, &[], 0.0), 2);
        // the time of the left edge moves with every column: it is no reason
        assert_eq!(count(&app, 757.0, &[], 1e9), 2);
        let mark = Highlight {
            channel: 0,
            t_start: 1.0,
            t_end: 1.4,
            kind: cw_lang::owncall::OwnCallKind::Exact,
        };
        assert_eq!(count(&app, 757.0, &[mark], 1e9), 0, "a mark");
        assert_eq!(count(&app, 757.0, &[mark], 0.0), 0);
        assert_eq!(count(&app, 700.0, &[mark], 0.0), 2, "another picture");
        say(&mut app, 0, "DE", 3.0);
        assert_eq!(count(&app, 700.0, &[mark], 0.0), 4, "new letters");
    }

    /// What the letters add to a frame of the program (FUNC6.3, FUNC6.4), in both directions: ten stations that send all the time.
    /// `cargo test --release -p cw-app -- --ignored --nocapture the_cost_of_the_letters`
    #[test]
    #[ignore = "a measurement (release, seconds): the time of a frame with the letters and without them"]
    fn the_cost_of_the_letters() {
        let ctx = context();
        let mut app = app_with("cost", 33.0);
        app.extra.wf_span = "cw".into();
        for channel in 0..10 {
            open(&mut app, channel, 350.0 + 85.0 * f64::from(channel));
            let text = "CQ TEST SP9ABC SP9ABC TEST ".repeat(4);
            send(&mut app, channel, &text, 1.0, 0.3);
        }
        for (orient, ppp) in [
            ("horizontal", 1.0),
            ("horizontal", 2.0),
            ("vertical", 1.0),
            ("vertical", 2.0),
        ] {
            app.extra.wf_orient = orient.into();
            ctx.set_pixels_per_point(ppp);
            let mut medians = [0.0, 0.0];
            let mut letters = 0;
            for (k, on) in [false, true].into_iter().enumerate() {
                app.extra.wf_letters = on;
                // the first frame makes the texture and the letters of the font
                let shapes = frame(&ctx, &mut app);
                letters = texts(&shapes, &DARK).replace(' ', "").len();
                let mut ms: Vec<f64> = (0..400)
                    .map(|_| {
                        let t = std::time::Instant::now();
                        let shapes = frame(&ctx, &mut app);
                        std::hint::black_box(ctx.tessellate(shapes, ppp));
                        t.elapsed().as_secs_f64() * 1e3
                    })
                    .collect();
                ms.sort_by(f64::total_cmp);
                medians[k] = ms[ms.len() / 2];
            }
            println!(
                "{orient}, {ppp} px a point: {:.2} ms a frame without letters, {:.2} ms with {letters} letters: {:.2} ms",
                medians[0],
                medians[1],
                medians[1] - medians[0]
            );
        }
    }
}
