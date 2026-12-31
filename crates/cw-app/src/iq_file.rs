//! An opened IQ recording (T43.2, M43): the panel that replaces the audio waterfall while a file is open. It shows what the
//! header says (the texts are those of `cw_iq::info`, the same strings the page shows), asks for the centre frequency when the
//! file has none, and closes the file. Opening is all it does: the wide-band waterfall and the decoding of the tracks come later.

use crate::app::CwApp;
use crate::strings::{fill, s as txt};
use cw_iq::info::{
    center_has_unit, center_line_for, center_text, confirm_center_text, khz_text,
    parse_center_input, CenterHint, CenterInput, DecodeState, IqFileInfo, NoteArg, NoteView,
    Refusal, WavProblem,
};
use cw_iq::iqfile::Source;

/// The IQ file that is open.
#[derive(Clone, Debug, PartialEq)]
pub struct IqOpen {
    /// What the header says.
    pub info: IqFileInfo,
    /// The centre frequency as typed (kHz), when the file has none.
    pub center_text: String,
    /// Where the file is, for "Open as audio" (`None` for the tests and the screenshots that build the panel by hand).
    pub path: Option<std::path::PathBuf>,
    /// The next frame puts the keyboard focus on the field of the frequency (after "Open as IQ").
    pub focus_center: bool,
}

impl IqOpen {
    /// An open file with nothing typed yet.
    pub fn new(info: IqFileInfo) -> Self {
        IqOpen {
            info,
            center_text: String::new(),
            path: None,
            focus_center: false,
        }
    }

    /// The centre frequency to use, Hz: the file's, or the one typed when it is valid.
    #[allow(dead_code)] // read by the wide-band waterfall (T43.3); here it is checked by the tests
    pub fn center_hz(&self) -> Option<f64> {
        self.info.center_hz.or_else(|| self.typed_hz())
    }

    /// The typed centre frequency, Hz, when it is a valid one.
    pub fn typed_hz(&self) -> Option<f64> {
        match parse_center_input(&self.center_text) {
            CenterInput::Valid { hz, .. } => Some(hz),
            _ => None,
        }
    }

    /// How the typed text is read (only meaningful when the file has no centre frequency).
    pub fn typed(&self) -> CenterInput {
        parse_center_input(&self.center_text)
    }

    /// The typed centre frequency is not a frequency in range (an empty field is not wrong, just empty).
    pub fn center_text_is_bad(&self) -> bool {
        self.info.center_hz.is_none()
            && matches!(
                self.typed(),
                CenterInput::NotNumber | CenterInput::OutOfRange
            )
    }

    /// Enter in the field: the text becomes the number of kHz it was read as (`7,048 MHz` -> `7048`), with the decimal mark of
    /// the language (`14025,3` in Polish; both marks are read back).
    pub fn confirm_center(&mut self) {
        if let Some(plain) = confirm_center_text(&self.center_text) {
            self.center_text = local(&plain);
        }
    }
}

/// A text from `cw_iq::info` with the decimal mark of the language (a comma in Polish): the texts carry a point.
pub fn local(text: &str) -> String {
    if crate::strings::lang().decimal_comma() {
        text.replace('.', ",")
    } else {
        text.to_string()
    }
}

/// The reason a file does not open as a WAV file, in the language of the program: the code that the first bytes of the file give
/// (`problem`, the same one the page gets) or, when none fits, the raw text of the reader in brackets.
pub fn wav_reason(problem: Option<WavProblem>, raw: &str) -> String {
    match problem {
        Some(WavProblem::Empty) => txt().wav_why_empty.to_string(),
        Some(WavProblem::NotWav) => txt().wav_why_not_wav.to_string(),
        Some(WavProblem::Truncated) => txt().wav_why_truncated.to_string(),
        Some(WavProblem::UnsupportedFormat) => txt().wav_why_format.to_string(),
        Some(WavProblem::NoAudio) => txt().wav_why_no_audio.to_string(),
        None => fill(txt().wav_why_other, &[raw.trim().trim_end_matches('.')]),
    }
}

/// The error text for a file that is refused.
pub fn refusal_text(r: &Refusal) -> String {
    match r {
        Refusal::RateRange { rate } => fill(txt().iq_rate_range, &[&rate.to_string()]),
        Refusal::NoFrames => txt().iq_empty.to_string(),
    }
}

/// The translated template of a remark or a source (`iq_note_start`, `iq_src_name`); an unknown key is shown as it is.
fn template(key: &str) -> &str {
    let t = txt();
    match key {
        "iq_note_wrapped" => t.iq_note_wrapped,
        "iq_note_trailing" => t.iq_note_trailing,
        "iq_note_unquoted" => t.iq_note_unquoted,
        "iq_note_line" => t.iq_note_line,
        "iq_note_rate" => t.iq_note_rate,
        "iq_note_start" => t.iq_note_start,
        "iq_note_center" => t.iq_note_center,
        "iq_note_more" => t.iq_note_more,
        "iq_note_xattr_large" => t.iq_note_xattr_large,
        "iq_note_xattr_utf8" => t.iq_note_xattr_utf8,
        "iq_src_xattr" => t.iq_src_xattr,
        "iq_src_name" => t.iq_src_name,
        "iq_src_header" => t.iq_src_header,
        other => other,
    }
}

/// The text of a remark of the reader in the language of the program.
pub fn note_text(n: &NoteView) -> String {
    let args: Vec<String> = n
        .args
        .iter()
        .map(|a| match a {
            NoteArg::N(x) => local(x),
            NoteArg::T(x) => x.clone(),
            NoteArg::K(k) => template(k).to_string(),
        })
        .collect();
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    fill(template(&n.key), &refs)
}

/// `7028 kHz (40 m) ± 48 kHz → 6980–7076 kHz (used: header)`: the centre frequency of a file that has one.
pub fn center_line(info: &IqFileInfo) -> Option<String> {
    let c = info.center_text.as_deref()?;
    let band = info.band_text.as_deref().unwrap_or_default();
    Some(with_source(&format!("{c} {band}"), info.center_source))
}

/// `text (used: file name)` when the source is known.
fn with_source(text: &str, source: Option<Source>) -> String {
    let text = local(text);
    match source {
        Some(s) => {
            let name = template(match s {
                Source::Attributes => "iq_src_xattr",
                Source::FileName => "iq_src_name",
                Source::Header => "iq_src_header",
            });
            format!("{} ({})", text.trim_end(), fill(txt().iq_used, &[name]))
        }
        None => text,
    }
}

/// The row of the decoding: the text and whether it is a warning. For a rate that will be decoded the row says that the decoding of
/// IQ recordings is not there yet (the sentence under the table can be out of sight in a small window); a rate that cannot be
/// decoded says only that (a "coming soon" after "not possible" would contradict it).
pub fn decode_line(info: &IqFileInfo) -> (String, bool) {
    match info.decode {
        DecodeState::Ok => (
            format!("{} {}", txt().iq_decode_ok, txt().iq_decode_soon),
            false,
        ),
        DecodeState::TooLow => (fill(txt().iq_decode_low, &[&local(&info.rate_text)]), true),
        DecodeState::Other => (txt().iq_decode_no.to_string(), true),
    }
}

/// The line of the panel that says why the file is shown as an IQ recording, and for a rate above 48 kHz what to do if it is a
/// recording of a sound card; `None` when the file was described without it.
pub fn why_text(info: &IqFileInfo) -> Option<String> {
    use cw_iq::info::IqWhy;
    Some(match info.why? {
        IqWhy::Bits24 => txt().iq_why_bits.to_string(),
        IqWhy::Rate => {
            let line = fill(txt().iq_why_rate, &[&local(&info.rate_text)]);
            if info.audio_offer {
                format!("{line} {}", txt().iq_why_audio)
            } else {
                line
            }
        }
        IqWhy::Marks => txt().iq_why_marks.to_string(),
        IqWhy::Chosen => txt().iq_why_chosen.to_string(),
    })
}

/// The lines under the field of the centre frequency: what was typed, as it was read, and a question about it. Each is the text
/// and whether it is a warning (the error colour for the first of a bad entry).
pub fn center_lines(open: &IqOpen) -> Vec<(String, Level)> {
    match open.typed() {
        CenterInput::Empty => vec![(txt().iq_center_help.to_string(), Level::Dim)],
        CenterInput::NotNumber => vec![(txt().iq_center_not_number.to_string(), Level::Error)],
        CenterInput::OutOfRange => vec![(txt().iq_center_bad.to_string(), Level::Error)],
        CenterInput::NeedsUnit { hz } => vec![(
            fill(
                txt().iq_center_hint_hz,
                &[&format!("{} Hz", hz as u64), &local(&center_text(hz))],
            ),
            Level::Warn,
        )],
        CenterInput::Valid { hz, hint } => {
            let mut v = vec![(
                local(&center_line_for(hz, open.info.sample_rate, hint)),
                Level::Normal,
            )];
            match hint {
                Some(CenterHint::MaybeMhz) => v.push((
                    fill(txt().iq_center_hint_mhz, &[&local(&khz_text(hz))]),
                    Level::Warn,
                )),
                Some(CenterHint::Above30Mhz) => v.push((
                    fill(txt().iq_center_hint_high, &[&local(&khz_text(hz))]),
                    Level::Warn,
                )),
                None => {}
            }
            v
        }
    }
}

/// How a line of the panel is coloured.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    /// The colour of the text.
    Normal,
    /// The dim colour.
    Dim,
    /// The warning colour.
    Warn,
    /// The error colour.
    Error,
}

/// Height of a row of the table of the panel, points.
const ROW_H: f32 = 24.0;
/// Height of the title row and the padding of the panel, points.
const HEAD_H: f32 = 40.0;
/// Size of the title of the panel, points (the page's is the same).
const TITLE_PT: f32 = 15.0;

/// The height the panel opens at: the rows of its table (the ten fixed ones, the line that says why the file is IQ among them, the lines under the field of the frequency and the
/// remarks, and the room under the error banner, `banner` points), at most half of the window, at least what a short window can hold (60 points). What does not fit scrolls.
pub fn panel_height(open: &IqOpen, window_h: f32, banner: f32) -> f32 {
    let typed_lines = if open.info.center_hz.is_none() {
        center_lines(open).len()
    } else {
        0
    };
    let rows = 10 + typed_lines + open.info.notes.len();
    (HEAD_H + banner + ROW_H * rows as f32)
        .min(window_h * 0.5)
        .clamp(60.0, 400.0)
}

/// What to do with the files dropped on the window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Dropped {
    /// Open this file: the first that is not a `.xattr` dump (the dump is found next to it by itself).
    Open(std::path::PathBuf),
    /// Only a `.xattr` dump was dropped (its name): say that it needs its recording.
    OnlyDump(String),
    /// Nothing that can be opened.
    Nothing,
}

/// Which of the dropped files to open (the page does the same, `splitChosen` of `web/iq-info.js`): a recording dropped with its
/// `.xattr` dump is the recording; a dump alone is not opened.
pub fn pick_dropped(paths: &[std::path::PathBuf]) -> Dropped {
    let is_dump = |p: &std::path::PathBuf| {
        p.extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("xattr"))
    };
    if let Some(p) = paths.iter().find(|p| !is_dump(p)) {
        return Dropped::Open(p.clone());
    }
    match paths.first() {
        Some(p) => Dropped::OnlyDump(
            p.file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
        ),
        None => Dropped::Nothing,
    }
}

/// How many of the dropped files are not opened (one file plays at a time): all but the recording and its own `.xattr` dump
/// (`splitChosen` / `skippedFiles` of the page; T55.5).
pub fn skipped_count(paths: &[std::path::PathBuf]) -> usize {
    let Dropped::Open(opened) = pick_dropped(paths) else {
        return 0;
    };
    let dump = {
        let mut name = opened.clone().into_os_string();
        name.push(".xattr");
        std::path::PathBuf::from(name)
    };
    paths
        .iter()
        .filter(|p| **p != opened && **p != dump)
        .count()
}

/// The short name of a file for the bar of the compact window: at most `max` characters, the start and the end of the name with
/// `…` between them (the names of recorders begin with the same date; their end tells the files apart).
pub fn short_name(name: &str, max: usize) -> String {
    let chars: Vec<char> = name.chars().collect();
    if chars.len() <= max || max < 3 {
        return name.to_string();
    }
    let head = max / 2;
    let tail = max - 1 - head;
    let start: String = chars[..head].iter().collect();
    let end: String = chars[chars.len() - tail..].iter().collect();
    format!("{start}\u{2026}{end}")
}

/// What the bar of the compact window says of an open IQ file: `IQ 7028 kHz` when the centre frequency is known (the file's or the
/// one typed), else `IQ` and a short form of the name.
pub fn compact_label(open: &IqOpen) -> String {
    match open.center_hz() {
        Some(hz) => format!("IQ {}", local(&khz_text(hz))),
        None => format!("IQ {}", short_name(&open.info.name, 14)),
    }
}

impl CwApp {
    /// Opens a described IQ file: a running source stops (the file is not played; the audio waterfall gives way to the panel).
    pub(crate) fn open_iq_file(&mut self, info: IqFileInfo, path: std::path::PathBuf) {
        self.back_live();
        self.give_up_starts();
        if self.receiving() {
            self.stop();
        }
        // an audio file that waited for Start is not the source any more
        self.file_resume = None;
        self.iq_offer = None;
        let mut open = IqOpen::new(info);
        // the frequency typed before the file went to audio and back is still there
        if let Some((typed_for, text)) = self.iq_typed_center.take() {
            if typed_for == path && open.info.center_hz.is_none() {
                open.center_text = text;
            }
        }
        open.path = Some(path);
        self.iq_file = Some(open);
        self.drop_stopped_band();
        self.ui_error = None;
        self.state.last_error = None;
        self.state.decoder_failed = None;
    }

    /// Closes the IQ file; the audio waterfall is back.
    pub(crate) fn close_iq_file(&mut self) {
        self.iq_file = None;
        self.reading = None;
    }

    /// The panel of the IQ file is drawn in the place of the waterfall: a file is open and no source runs (a source that is
    /// started over it takes the place and keeps what was typed; the panel comes back when the source stops).
    pub(crate) fn iq_panel_shown(&self) -> bool {
        // (the last table of the stopped band mode is read first; a Clear gives the place back to the file)
        let table = self.band.is_none() && self.band_shown();
        self.iq_file.is_some() && !table && (!self.receiving() || self.iq_over_scene)
    }

    /// The panel of the open IQ file, in the place of the waterfall.
    pub(crate) fn iq_panel(&mut self, ui: &mut egui::Ui) {
        // the error banner is drawn over the top of this place and takes no room: the panel starts under it, so that its title
        // and the button that closes the file stay in sight (the page's banner pushes the panel down in the same way)
        let banner = self.error_banner_height();
        let Some(open) = self.iq_file.as_mut() else {
            return;
        };
        let (dim, text, warn, error) = (
            self.theme.text_dim,
            self.theme.text,
            self.theme.warn,
            self.theme.error,
        );
        let colour = |l: Level| match l {
            Level::Normal => text,
            Level::Dim => dim,
            Level::Warn => warn,
            Level::Error => error,
        };
        let mut close = false;
        let mut to_audio = false;
        egui::ScrollArea::vertical()
            .id_salt("iq-panel")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.add_space(banner);
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new(txt().iq_title)
                            .strong()
                            .size(TITLE_PT)
                            .color(text),
                    );
                    // the buttons are made left to right, so that Tab goes through them in the order they stand ("Open as audio"
                    // before "Close", as on the page); the room before them is measured
                    let audio = open.info.audio_offer && open.path.is_some();
                    let width = |ui: &egui::Ui, t: &str| {
                        ui.painter()
                            .layout_no_wrap(
                                t.to_string(),
                                egui::TextStyle::Button.resolve(ui.style()),
                                egui::Color32::WHITE,
                            )
                            .size()
                            .x
                            + 2.0 * ui.spacing().button_padding.x
                    };
                    let spacing = ui.spacing().item_spacing.x;
                    let mut need = width(ui, txt().iq_close);
                    if audio {
                        need += width(ui, txt().iq_open_as_audio) + spacing;
                    }
                    ui.add_space((ui.available_width() - need - spacing).max(8.0));
                    // the audio readers can read the file and it is not an IQ recording beyond doubt: play it as sound instead
                    if audio
                        && ui
                            .button(txt().iq_open_as_audio)
                            .on_hover_text(txt().iq_open_as_audio_tip)
                            .clicked()
                    {
                        to_audio = true;
                    }
                    if ui.button(txt().iq_close).clicked() {
                        close = true;
                    }
                });
                let label = |ui: &mut egui::Ui, t: &str| {
                    ui.label(egui::RichText::new(t).color(dim));
                };
                let value = |ui: &mut egui::Ui, t: &str, c: egui::Color32| {
                    ui.add(egui::Label::new(egui::RichText::new(t).color(c)).wrap());
                };
                let info = open.info.clone();
                let mut confirm = false;
                egui::Grid::new("iq-info")
                    .num_columns(2)
                    .spacing([16.0, 4.0])
                    .show(ui, |ui| {
                        label(ui, txt().iq_name);
                        value(ui, &info.name, text);
                        ui.end_row();
                        label(ui, txt().iq_size);
                        value(ui, &local(&info.size_text), text);
                        ui.end_row();
                        label(ui, txt().iq_duration);
                        value(ui, &info.duration_text, text);
                        ui.end_row();
                        label(ui, txt().iq_rate);
                        value(ui, &local(&info.rate_text), text);
                        ui.end_row();
                        label(ui, txt().iq_format);
                        value(ui, &info.format_text, text);
                        ui.end_row();
                        label(ui, txt().iq_center);
                        match center_line(&info) {
                            Some(c) => value(ui, &c, text),
                            None => {
                                let bad = open.center_text_is_bad();
                                ui.vertical(|ui| {
                                    ui.horizontal(|ui| {
                                        let r = ui
                                            .add(
                                                egui::TextEdit::singleline(&mut open.center_text)
                                                    .id_salt("iq-center")
                                                    .desired_width(110.0)
                                                    .text_color(if bad { error } else { text }),
                                            )
                                            .on_hover_text(txt().iq_center_tip);
                                        // after "Open as IQ" the field is what is next
                                        if std::mem::take(&mut open.focus_center) {
                                            r.request_focus();
                                        }
                                        // the unit beside the field is dimmed when the entry has its own (`7 MHz`)
                                        let unit_colour = if center_has_unit(&open.center_text) {
                                            dim.gamma_multiply(0.35)
                                        } else {
                                            dim
                                        };
                                        ui.label(egui::RichText::new("kHz").color(unit_colour));
                                        if r.lost_focus()
                                            && ui.input(|i| i.key_pressed(egui::Key::Enter))
                                        {
                                            confirm = true;
                                        }
                                    });
                                    for (line, level) in center_lines_for(&info, &open.center_text)
                                    {
                                        value(ui, &line, colour(level));
                                    }
                                });
                            }
                        }
                        ui.end_row();
                        label(ui, txt().iq_start);
                        match &info.start_text {
                            Some(t) => value(ui, &with_source(t, info.start_source), text),
                            None => value(ui, txt().iq_unknown, text),
                        }
                        ui.end_row();
                        label(ui, txt().iq_decode);
                        let (line, is_warn) = decode_line(&info);
                        value(ui, &line, if is_warn { warn } else { text });
                        ui.end_row();
                        for (i, n) in info.notes.iter().enumerate() {
                            if i == 0 {
                                label(ui, txt().iq_notes);
                            } else {
                                ui.label("");
                            }
                            value(ui, &note_text(n), dim);
                            ui.end_row();
                        }
                    });
                ui.add_space(4.0);
                if let Some(why) = why_text(&info) {
                    ui.add(egui::Label::new(egui::RichText::new(why).color(dim)).wrap());
                }
                ui.label(egui::RichText::new(txt().iq_soon).color(dim));
                if confirm {
                    open.confirm_center();
                }
            });
        if to_audio {
            self.open_iq_as_audio();
        } else if close {
            self.close_iq_file();
        }
    }
}

/// [`center_lines`] for a typed text (the panel has the file's info and the text in separate places).
fn center_lines_for(info: &IqFileInfo, typed: &str) -> Vec<(String, Level)> {
    center_lines(&IqOpen {
        info: info.clone(),
        center_text: typed.to_string(),
        path: None,
        focus_center: false,
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use cw_iq::info::{probe_reader, Probe};
    use cw_iq::iqfile::{header_bytes, IqHeader, SampleFormat};
    use std::io::Cursor;

    pub(crate) fn info(center: Option<f64>) -> IqFileInfo {
        let bytes = header_bytes(
            &IqHeader {
                sample_rate: 96_000,
                format: SampleFormat::S24,
                center_hz: center,
                start_unix: None,
            },
            Some(0),
        )
        .to_vec();
        let mut all = bytes.clone();
        all.extend(vec![0u8; 6 * 960]);
        let len = all.len() as u64;
        match probe_reader(Cursor::new(all), len, len, "t.wav", None, None) {
            Probe::Iq { info } => *info,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn the_centre_frequency_is_the_files_or_the_typed_one() {
        let mut open = IqOpen::new(info(Some(7_048_000.0)));
        assert_eq!(open.center_hz(), Some(7_048_000.0));
        // what is typed does not replace what the file says
        open.center_text = "14025".into();
        assert_eq!(open.center_hz(), Some(7_048_000.0));
        assert!(!open.center_text_is_bad());
        let mut none = IqOpen::new(info(None));
        assert_eq!(none.center_hz(), None);
        assert!(!none.center_text_is_bad(), "an empty field is not wrong");
        none.center_text = "14025,3".into();
        assert!(none
            .center_hz()
            .is_some_and(|c| (c - 14_025_300.0).abs() < 1e-6));
        // Enter writes the number with the decimal mark of the language
        none.confirm_center();
        assert_eq!(
            none.center_text,
            if crate::strings::lang().decimal_comma() {
                "14025,3"
            } else {
                "14025.3"
            }
        );
        assert!(none
            .center_hz()
            .is_some_and(|c| (c - 14_025_300.0).abs() < 1e-6));
        none.center_text = "seven".into();
        assert_eq!(none.center_hz(), None);
        assert!(none.center_text_is_bad());
    }

    #[test]
    fn the_panel_opens_as_high_as_its_table_up_to_half_of_the_window() {
        let open = IqOpen::new(info(Some(7_048_000.0)));
        assert!((panel_height(&open, 900.0, 0.0) - (HEAD_H + 10.0 * ROW_H)).abs() < 1e-3);
        // a short window: half of it, and never under 60 points
        assert!((panel_height(&open, 300.0, 0.0) - 150.0).abs() < 1e-3);
        assert!((panel_height(&open, 80.0, 0.0) - 60.0).abs() < 1e-3);
        let mut with_notes = open.clone();
        with_notes.info.notes = vec![
            NoteView {
                key: "iq_note_wrapped".into(),
                args: vec![],
            };
            2
        ];
        assert!(panel_height(&with_notes, 900.0, 0.0) > panel_height(&open, 900.0, 0.0));
        // an error banner over the top of the place makes the panel taller by its height
        assert!(
            (panel_height(&open, 900.0, 34.0) - panel_height(&open, 900.0, 0.0) - 34.0).abs()
                < 1e-3
        );
    }

    #[test]
    fn the_compact_bar_names_the_frequency_or_the_middle_of_the_name() {
        let open = IqOpen::new(info(Some(7_028_000.0)));
        assert_eq!(compact_label(&open), "IQ 7028 kHz");
        let mut none = IqOpen::new(info(None));
        none.info.name = "20261128T000000Z_7048000_linear.wav".into();
        assert_eq!(compact_label(&none), "IQ 2026112\u{2026}ar.wav");
        assert_eq!(
            short_name("20261128T000000Z_7048000_linear.wav", 14)
                .chars()
                .count(),
            14
        );
        assert_eq!(short_name("short.wav", 14), "short.wav");
        // a typed frequency counts as the frequency
        none.center_text = "7028".into();
        assert_eq!(compact_label(&none), "IQ 7028 kHz");
    }

    #[test]
    fn a_wav_that_does_not_open_gets_the_reason_of_the_page_too() {
        for (p, text) in [
            (Some(WavProblem::Empty), txt().wav_why_empty),
            (Some(WavProblem::NotWav), txt().wav_why_not_wav),
            (Some(WavProblem::Truncated), txt().wav_why_truncated),
            (Some(WavProblem::UnsupportedFormat), txt().wav_why_format),
            (Some(WavProblem::NoAudio), txt().wav_why_no_audio),
        ] {
            assert_eq!(wav_reason(p, "Failed to read enough bytes."), text);
        }
        // no code fits: the raw text of the reader in brackets, without its full stop
        let other = wav_reason(None, "Failed to read enough bytes.");
        assert!(other.contains("(Failed to read enough bytes)"), "{other}");
    }

    #[test]
    fn a_refusal_has_a_text_with_the_rate() {
        let t = refusal_text(&Refusal::RateRange { rate: 500 });
        assert!(t.contains("500"), "{t}");
        assert!(!refusal_text(&Refusal::NoFrames).is_empty());
    }

    #[test]
    fn enter_leaves_a_text_that_would_be_read_differently() {
        let mut open = IqOpen::new(info(None));
        // the units of 100 MHz and more stay (`430000` would be asked about as Hz); the bands of 4 m, 70 cm and 23 cm are known
        for (typed, after, lines) in [
            ("100 MHz", "100 MHz", 1),
            ("430 MHz", "430000", 1),
            ("433,92 MHz", "433920", 1),
            ("1296 MHz", "1296000", 1),
            ("70,2 MHz", "70200", 1),
            ("40 MHz", "40 MHz", 1),
        ] {
            open.center_text = typed.into();
            open.confirm_center();
            assert_eq!(open.center_text, after, "{typed}");
            // what the field says after Enter is read as before, with no question the first text did not have
            assert_eq!(center_lines(&open).len(), lines, "{typed} -> {after}");
            assert!(open.typed_hz().is_some(), "{typed} -> {after}");
        }
        // `14,025` may be MHz: the line has no span from 0 kHz until that is answered
        open.center_text = "14,025".into();
        let l = center_lines(&open);
        assert_eq!(l[0].0, "= 14,025 kHz");
        assert_eq!(l[1].1, Level::Warn);
        open.center_text = "14,025 MHz".into();
        assert!(
            center_lines(&open)[0].0.contains("14 025")
                || center_lines(&open)[0].0.contains("14025")
        );
    }

    #[test]
    fn the_decode_row_does_not_say_coming_soon_after_not_possible() {
        let mut i = info(None);
        i.decode = DecodeState::TooLow;
        i.rate_text = "12 kHz".into();
        let (line, warn) = decode_line(&i);
        assert!(warn && !line.contains(txt().iq_decode_soon), "{line}");
        i.decode = DecodeState::Other;
        let (line, warn) = decode_line(&i);
        assert!(warn && !line.contains(txt().iq_decode_soon), "{line}");
    }

    #[test]
    fn the_panel_says_why_the_file_is_iq() {
        let i = info(None);
        assert_eq!(i.why, Some(cw_iq::info::IqWhy::Bits24));
        assert_eq!(why_text(&i).as_deref(), Some(txt().iq_why_bits));
        let mut r = i.clone();
        r.why = Some(cw_iq::info::IqWhy::Rate);
        r.audio_offer = true;
        let line = why_text(&r).unwrap();
        assert!(
            line.contains(&local(&r.rate_text)) && line.ends_with(txt().iq_why_audio),
            "{line}"
        );
        r.audio_offer = false;
        assert!(!why_text(&r).unwrap().contains(txt().iq_why_audio));
        r.why = None;
        assert_eq!(why_text(&r), None);
    }

    #[test]
    fn a_typed_frequency_is_read_back_and_enter_makes_it_a_plain_number() {
        let mut open = IqOpen::new(info(None));
        let lines = |o: &IqOpen| center_lines(o);
        // empty: the help stands under the field
        assert_eq!(lines(&open).len(), 1);
        assert_eq!(lines(&open)[0].1, Level::Dim);
        open.center_text = "7,048 MHz".into();
        let l = lines(&open);
        assert!(l[0].0.starts_with("= 7048 kHz (40 m)"), "{l:?}");
        assert_eq!(l.len(), 1);
        open.confirm_center();
        assert_eq!(open.center_text, "7048");
        // a small number with a decimal mark: read, and the question about MHz
        open.center_text = "7.048".into();
        let l = lines(&open);
        assert_eq!(l.len(), 2);
        assert_eq!(l[1].1, Level::Warn);
        // above 30 MHz without a unit and not in a band: the question too; in a band (50313 is 6 m, 144050 is 2 m) none
        open.center_text = "40000".into();
        assert_eq!(lines(&open).len(), 2);
        for in_band in ["50313", "50100", "144050"] {
            open.center_text = in_band.into();
            assert_eq!(lines(&open).len(), 1, "{in_band}");
        }
        // a whole number of 100000 or more without a unit is asked about as Hz, and is not taken
        open.center_text = "3528000".into();
        let l = lines(&open);
        assert_eq!(l.len(), 1);
        assert_eq!(l[0].1, Level::Warn);
        assert!(
            l[0].0.contains("3528000 Hz") && l[0].0.contains("3528 kHz (80 m)"),
            "{l:?}"
        );
        assert_eq!(open.typed_hz(), None);
        assert!(!open.center_text_is_bad());
        open.confirm_center();
        assert_eq!(
            open.center_text, "3528000",
            "Enter leaves a text that is not a frequency"
        );
        // not a number, and out of range, are errors with their own texts
        open.center_text = "seven".into();
        assert_eq!(
            lines(&open),
            vec![(txt().iq_center_not_number.to_string(), Level::Error)]
        );
        assert!(open.center_text_is_bad());
        open.center_text = "7000000 MHz".into();
        assert_eq!(
            lines(&open),
            vec![(txt().iq_center_bad.to_string(), Level::Error)]
        );
        // Enter on a bad text leaves it as it is
        open.confirm_center();
        assert_eq!(open.center_text, "7000000 MHz");
    }

    #[test]
    fn the_numbers_and_remarks_of_the_panel_are_texts_in_human_units() {
        let mut f = info(Some(7_028_000.0));
        f.center_source = None;
        assert_eq!(
            center_line(&f).as_deref(),
            Some("7028 kHz (40 m) \u{b1} 48 kHz \u{2192} 6980\u{2013}7076 kHz")
        );
        // with the source: where the value came from, in the language of the program
        f.center_source = Some(Source::FileName);
        let with = center_line(&f).unwrap();
        assert!(
            with.ends_with(&format!(" ({})", fill(txt().iq_used, &[txt().iq_src_name]))),
            "{with}"
        );
        let (line, warn) = decode_line(&f);
        assert!(!warn && line == format!("{} {}", txt().iq_decode_ok, txt().iq_decode_soon));
        let mut slow = f.clone();
        slow.decode = DecodeState::TooLow;
        slow.rate_text = "12 kHz".into();
        let (line, warn) = decode_line(&slow);
        assert!(warn && line.contains("12") && line.contains("16"), "{line}");
        let n = NoteView {
            key: "iq_note_start".into(),
            args: vec![
                NoteArg::N("36 h".into()),
                NoteArg::K("iq_src_xattr".into()),
                NoteArg::K("iq_src_name".into()),
            ],
        };
        let t = note_text(&n);
        assert!(
            t.contains("36 h") && t.contains(".xattr") && !t.contains("{}"),
            "{t}"
        );
        // the text taken from a file is shown as it is, a point in it stays
        let n = NoteView {
            key: "iq_note_line".into(),
            args: vec![NoteArg::T("user.a.b 1.5".into())],
        };
        assert!(note_text(&n).contains("user.a.b 1.5"));
        // a number gets the mark of the language: the point of the texts is a comma in Polish
        assert_eq!(
            crate::strings::lang().decimal_comma(),
            local("1.2 GiB").contains(',')
        );
    }

    #[test]
    fn a_recording_dropped_with_its_dump_is_the_recording_and_a_dump_alone_is_not_opened() {
        use std::path::PathBuf;
        let p = |s: &str| PathBuf::from(s);
        assert_eq!(
            pick_dropped(&[p("/d/a.wav.xattr"), p("/d/a.wav")]),
            Dropped::Open(p("/d/a.wav"))
        );
        assert_eq!(pick_dropped(&[p("/d/a.wav")]), Dropped::Open(p("/d/a.wav")));
        assert_eq!(
            pick_dropped(&[p("/d/a.WAV.XATTR")]),
            Dropped::OnlyDump("a.WAV.XATTR".into())
        );
        assert_eq!(pick_dropped(&[]), Dropped::Nothing);
    }

    #[test]
    fn files_that_are_not_opened_are_counted() {
        use std::path::PathBuf;
        let p = |s: &str| PathBuf::from(s);
        assert_eq!(skipped_count(&[]), 0);
        assert_eq!(skipped_count(&[p("/d/a.wav")]), 0);
        // the recording with its own dump is one file
        assert_eq!(skipped_count(&[p("/d/a.wav.xattr"), p("/d/a.wav")]), 0);
        assert_eq!(
            skipped_count(&[p("/d/a.wav"), p("/d/b.wav"), p("/d/c.wav")]),
            2
        );
        // a dump of another file is not opened either
        assert_eq!(skipped_count(&[p("/d/a.wav"), p("/d/b.wav.xattr")]), 1);
        assert_eq!(skipped_count(&[p("/d/a.xattr")]), 0);
    }
}
