//! "Replay of the DX" in the program (FUNC5.5): the films of the contacts of the session, the window with their list, and the file with one of them
//! that the browser shows, plays and saves. What is in a film is worked out by `cw_lang::replay`, the sound and the search for the callsign are
//! `cw_engine::replay`; both are the code of the page. Nothing is written before the operator asks for it, and nothing is sent anywhere.

use crate::app::CwApp;
use crate::recording::recordings_dir;
use crate::strings::{fill, lang, s as txt, Lang};
use crate::transcript::utc_hms;
use cw_engine::replay::{film_file, FilmDesk, FilmFacts, FilmSound};
use cw_engine::utc::utc_iso;
use cw_engine::{AudioSource, EngineEvent};
use cw_lang::owncall::OwnCallKind;
use cw_lang::replay::{Script, Shelf};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// How often the contacts are looked at, seconds of the stream (as on the page).
const TICK_S: f64 = 0.5;
/// An alarm belongs to a film that holds its time, give or take this, seconds.
const NEAR_S: f64 = 1.0;
/// The height of the button of the cards, points (the page: at least 24 px).
const BUTTON_PT: f32 = 24.0;
/// The width of the window, points.
const WINDOW_PT: f32 = 400.0;

/// Passes the audio to the engine and a copy of it to the sound of the films.
struct FilmTap {
    inner: Box<dyn AudioSource>,
    sound: Arc<Mutex<FilmSound>>,
}

impl AudioSource for FilmTap {
    fn read(&mut self, buf: &mut [f32]) -> usize {
        let n = self.inner.read(buf);
        if n > 0 {
            if let (Ok(mut s), Some(part)) = (self.sound.lock(), buf.get(..n)) {
                s.push(part);
            }
        }
        n
    }

    fn is_finished(&self) -> bool {
        self.inner.is_finished()
    }

    fn take_discontinuity(&mut self) -> bool {
        self.inner.take_discontinuity()
    }

    fn take_hole(&mut self) -> Option<f64> {
        self.inner.take_hole()
    }
}

/// What goes with a film: its sound and what the program knew of the contact when it ended.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Reel {
    sound: Vec<i16>,
    facts: FilmFacts,
    /// The time of the answer as the alarms say it.
    clock: String,
    /// The number of the run the contact was in: the times of another run are others.
    run: u64,
}

/// The film the window is about.
#[derive(Clone, Debug, PartialEq)]
enum Chosen {
    /// One of the shelf.
    Kept(u64),
    /// The film so far of the contact that is going on (`Window::live`).
    Live,
}

/// The open window.
#[derive(Clone, Debug, PartialEq)]
struct Window {
    chosen: Option<Chosen>,
    /// The film so far of a contact that was going on when the window opened; it goes when the whole one is there.
    live: Option<Box<(Script, Reel)>>,
    /// The alarm the window was opened for.
    alarm_t: Option<f64>,
    /// The file written last, or why it could not be written.
    file: Option<Result<PathBuf, String>>,
    /// The control that had the focus when the window opened (T61.2).
    return_focus: Option<egui::Id>,
    fresh: bool,
}

/// The films of the program and their window.
#[derive(Default)]
pub(crate) struct Replay {
    desk: FilmDesk,
    sound: Option<Arc<Mutex<FilmSound>>>,
    shelf: Shelf<Reel>,
    window: Option<Window>,
    /// The files written for the films of the shelf: the button opens the same one again.
    files: Vec<(u64, Lang, PathBuf)>,
    run: u64,
    next_tick_s: f64,
    /// The running session plays a file: its films have no date and no band.
    from_file: bool,
    /// Where the files go in a test; else the folder of the recordings.
    #[cfg(test)]
    pub(crate) dir: Option<PathBuf>,
}

/// The button "Replay" of a card: whether it is there, and whether it was clicked.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct ReplayLink {
    /// There is a film to show.
    pub shown: bool,
    /// The button was clicked in this frame.
    pub clicked: bool,
}

impl ReplayLink {
    /// The width that the button takes at the right end of a heading, with the gap before it.
    pub(crate) fn room(&self, ui: &egui::Ui) -> f32 {
        if !self.shown {
            return 0.0;
        }
        let font = egui::TextStyle::Button.resolve(ui.style());
        let text =
            (ui.painter()).layout_no_wrap(txt().replay_btn.into(), font, egui::Color32::WHITE);
        text.size().x + 2.0 * ui.spacing().button_padding.x + ui.spacing().item_spacing.x
    }

    /// Draws the button at the right end of a heading whose place is `row`.
    pub(crate) fn button_at(&mut self, ui: &mut egui::Ui, row: egui::Rect) {
        if !self.shown {
            return;
        }
        // higher than the heading, about its middle
        let place = egui::Rect::from_min_max(
            egui::pos2(row.min.x, row.center().y - BUTTON_PT / 2.0),
            egui::pos2(ui.max_rect().right(), row.center().y + BUTTON_PT / 2.0),
        );
        // a child of its own: the rows under the heading stay where they are
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(place)
                .layout(egui::Layout::right_to_left(egui::Align::Center)),
        );
        let b = egui::Button::new(txt().replay_btn)
            .small()
            .min_size(egui::vec2(0.0, BUTTON_PT));
        if child.add(b).on_hover_text(txt().replay_tip).clicked() {
            self.clicked = true;
        }
    }
}

impl Replay {
    /// Whether the window is open (a modal one: the keys of the page do nothing under it).
    pub(crate) fn is_open(&self) -> bool {
        self.window.is_some()
    }

    /// The button of the cards: there when there is something to show.
    pub(crate) fn link(&self) -> ReplayLink {
        ReplayLink {
            shown: self.shelf.iter().next().is_some(),
            clicked: false,
        }
    }

    /// The clock of the stream starts over: the times of the films before are of another run.
    pub(crate) fn new_times(&mut self) {
        self.run += 1;
    }

    fn oldest_s(&self) -> Option<f64> {
        let s = self.sound.as_ref()?.lock().ok()?;
        Some(s.oldest_s())
    }
}

/// Whether `script` holds the stream time `t`.
fn holds(script: &Script, t: f64) -> bool {
    let first = script.pieces.first().map_or(f64::INFINITY, |p| p.0);
    let last = script.pieces.last().map_or(f64::NEG_INFINITY, |p| p.1);
    (first - NEAR_S..=last + NEAR_S).contains(&t)
}

/// The name of the file of a film without its extension: `cw-SP9QSO-VK0QRV-20261223-1742`, as the page names its films.
fn file_stem(facts: &FilmFacts) -> String {
    let part = |s: &str| {
        s.split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|p| !p.is_empty())
            .collect::<Vec<_>>()
            .join("-")
    };
    let dx = if facts.dx.is_empty() { "DX" } else { &facts.dx };
    let when = facts.when.trim_end_matches(" UTC").replace(['-', ':'], "");
    [
        "cw".to_string(),
        part(&facts.me),
        part(dx),
        when.replace(' ', "-"),
    ]
    .into_iter()
    .filter(|p| !p.is_empty())
    .collect::<Vec<_>>()
    .join("-")
}

/// Writes `html` to a new file in `dir`; a file that is there already is never overwritten.
fn write_new(dir: &Path, stem: &str, html: &str) -> Result<PathBuf, String> {
    let fail = |p: &Path, e: std::io::Error| format!("{}: {e}", p.display());
    std::fs::create_dir_all(dir).map_err(|e| fail(dir, e))?;
    let mut n = 1;
    loop {
        let name = match n {
            1 => format!("{stem}.html"),
            n => format!("{stem}-{n}.html"),
        };
        let path = dir.join(name);
        let open = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path);
        match open {
            Ok(mut f) => {
                return f
                    .write_all(html.as_bytes())
                    .map(|()| path.clone())
                    .map_err(|e| {
                        // half a page is of no use (a full disk)
                        let _ = std::fs::remove_file(&path);
                        fail(&path, e)
                    });
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && n < 1000 => n += 1,
            Err(e) => return Err(fail(&path, e)),
        }
    }
}

/// Asks the system for the browser. A path, not a URL: the library behind egui makes the URL of it (spaces, letters with marks, drives).
fn open_file(ctx: &egui::Context, path: &Path) {
    ctx.open_url(egui::OpenUrl::new_tab(path.display().to_string()));
}

/// Whether a key is held down: a button takes each repeat of Enter for a click.
fn key_repeats(ctx: &egui::Context) -> bool {
    let repeats = |e: &egui::Event| matches!(e, egui::Event::Key { repeat: true, .. });
    ctx.input(|i| i.events.iter().any(repeats))
}

impl CwApp {
    /// Passes the audio of a session on to the engine and to the films; `from_file`: it is a recording that is played.
    pub(crate) fn film_source(
        &mut self,
        source: Box<dyn AudioSource>,
        rate: u32,
        from_file: bool,
    ) -> Box<dyn AudioSource> {
        let r = &mut self.replay;
        r.desk = FilmDesk::new();
        r.next_tick_s = 0.0;
        r.from_file = from_file;
        let sound = Arc::new(Mutex::new(FilmSound::new(rate, 0.0)));
        r.sound = Some(sound.clone());
        self.sync_films();
        Box::new(FilmTap {
            inner: source,
            sound,
        })
    }

    /// The session has started: its sound begins where its times do (a file played over a capture goes on after it).
    pub(crate) fn film_begin(&mut self) {
        let start = self.state.session_start_s();
        if let Some(Ok(mut s)) = self.replay.sound.as_ref().map(|s| s.lock()) {
            s.start_at(start);
        }
    }

    /// The callsign and the decoder of the films follow the settings.
    pub(crate) fn sync_films(&mut self) {
        let stamp = self.letter_stamp_now();
        if self.replay.desk.changes(&self.extra.my_call, stamp) {
            // a contact that has just ended keeps its film, with the callsign it was made for
            self.film_flush();
        }
        let r = &mut self.replay;
        let book = self.scp_book.as_deref();
        if r.sound.is_some() && r.desk.configure(&self.extra.my_call, stamp, book) {
            if let Some(Ok(mut s)) = r.sound.as_ref().map(|s| s.lock()) {
                s.restart(r.desk.is_on());
            }
        }
    }

    /// An event of the engine, before the state of the window takes it.
    pub(crate) fn film_event(&mut self, ev: &EngineEvent) {
        use EngineEvent::{ChannelClosed, ChannelOpened, Char};
        if self.replay.sound.is_none()
            || !matches!(
                ev,
                Char { .. } | ChannelOpened { .. } | ChannelClosed { .. }
            )
        {
            return;
        }
        let ev = self.state.shifted_for_feed(ev);
        let tone = tone_of(&self.state.channels);
        self.replay.desk.event(&ev, tone);
    }

    /// The clock of the films, after the events: the contacts that are over come to the list.
    pub(crate) fn film_tick(&mut self) {
        let now = self.state.stream_time_s;
        if now < self.replay.next_tick_s {
            return;
        }
        let Some(oldest) = self.replay.oldest_s() else {
            return;
        };
        self.replay.next_tick_s = now + TICK_S;
        let tone = tone_of(&self.state.channels);
        let made = self.replay.desk.tick(now, oldest, &self.state.tx, tone);
        self.keep_films(made);
    }

    /// The session has ended: also the contact that was going on has its film.
    pub(crate) fn film_finish(&mut self) {
        self.film_flush();
        self.replay.sound = None;
    }

    /// The films not given out yet, also of a contact that is going on.
    fn film_flush(&mut self) {
        if let Some(oldest) = self.replay.oldest_s() {
            let now = self.state.stream_time_s;
            let made = self.replay.desk.finish(now, oldest, &self.state.tx);
            self.keep_films(made);
        }
    }

    fn keep_films(&mut self, made: Vec<Script>) {
        for script in made {
            let Some(reel) = self.reel(&script) else {
                continue;
            };
            let answer = script.answer_s;
            let run = reel.run;
            let id = self.replay.shelf.keep(script, reel);
            let film = self.replay.shelf.get(id).map(|k| &k.script);
            // the contact in the window has ended: the whole film takes the place of the one so far
            let Some(w) = &mut self.replay.window else {
                continue;
            };
            let ended = |l: &(Script, Reel)| l.1.run == run && holds(&l.0, answer);
            let mut take = false;
            if w.live.as_deref().is_some_and(ended) {
                w.live = None;
                take = w.chosen == Some(Chosen::Live);
            } else if w.chosen.is_none() {
                // the window that had no film gets the one it was opened for
                take = w.alarm_t.is_none_or(|t| film.is_some_and(|s| holds(s, t)));
            }
            if take {
                w.chosen = Some(Chosen::Kept(id));
                w.file = None;
            }
        }
    }

    /// The sound of a film and what the program knows of the contact now.
    fn reel(&self, script: &Script) -> Option<Reel> {
        let r = &self.replay;
        let sound = r.sound.as_ref()?.lock().ok()?.cut(script)?;
        let utc = self.utc_anchor.as_ref().map(|c| c.at(script.answer_s));
        let rig = self.rig_reading().filter(|_| !r.from_file);
        let typed = if self.extra.workspace_kind() == crate::workspace::Workspace::Dx {
            self.extra.dx_call.trim().to_uppercase()
        } else {
            String::new()
        };
        Some(Reel {
            sound,
            facts: FilmFacts {
                lang: lang().code().to_string(),
                me: r.desk.call().to_string(),
                dx: script.dx.clone().unwrap_or(typed),
                band: rig
                    .and_then(|x| cw_iq::info::band_name(x.state.freq_hz))
                    .unwrap_or_default()
                    .to_string(),
                when: utc
                    .filter(|u| !r.from_file && *u > 0.0)
                    .map(|u| film_date(u as u64))
                    .unwrap_or_default(),
                partial: false,
            },
            clock: utc.map_or_else(|| crate::recording::mmss(script.answer_s), utc_hms),
            run: r.run,
        })
    }

    /// Whether an alarm has the button: a film needs the whole own callsign (or one with a letter wrong) in CW, and sound. It is made of the first
    /// reading: there is none for a callsign that only the second opinion has (T67.16).
    pub(crate) fn alarm_has_film(&self, a: &cw_lang::alert::Alert) -> bool {
        let whole = a.watched.is_none() && a.kind != OwnCallKind::Partial;
        self.replay.desk.is_on() && whole && !a.second
    }

    /// Opens the window: with the film of an alarm at the stream time `t`, without one with the newest film.
    pub(crate) fn open_replay(&mut self, ctx: &egui::Context, t: Option<f64>) {
        let run = self.replay.run;
        let kept = self
            .replay
            .shelf
            .iter()
            .find(|k| t.is_none_or(|t| k.sound.run == run && holds(&k.script, t)))
            .map(|k| Chosen::Kept(k.id));
        let live = || {
            let now = self.state.stream_time_s;
            let oldest = self.replay.oldest_s()?;
            let script = self.replay.desk.latest(now, oldest, &self.state.tx)?;
            if t.is_some_and(|t| !holds(&script, t)) {
                return None;
            }
            let reel = self.reel(&script)?;
            Some(Box::new((script, reel)))
        };
        let live = if kept.is_none() { live() } else { None };
        let chosen = kept.or(live.as_ref().map(|_| Chosen::Live));
        self.replay.window = Some(Window {
            chosen,
            live,
            alarm_t: t,
            file: None,
            return_focus: ctx.memory(|m| m.focused()),
            fresh: true,
        });
    }

    /// Writes the file of the chosen film; the browser is asked to open it.
    fn film_to_browser(&mut self, ctx: &egui::Context) {
        let Some(w) = &self.replay.window else {
            return;
        };
        if let Some(Ok(path)) = w
            .file
            .as_ref()
            .filter(|f| f.as_ref().is_ok_and(|p| p.exists()))
        {
            // the file of this film is there already
            open_file(ctx, path);
            return;
        }
        let written = |(id, l, p): &&(u64, Lang, PathBuf)| {
            w.chosen == Some(Chosen::Kept(*id)) && *l == lang() && p.exists()
        };
        if let Some((_, _, path)) = self.replay.files.iter().find(written) {
            // so it is when the window was closed since
            let path = path.clone();
            open_file(ctx, &path);
            if let Some(w) = &mut self.replay.window {
                w.file = Some(Ok(path));
            }
            return;
        }
        let film = match &w.chosen {
            Some(Chosen::Kept(id)) => self.replay.shelf.get(*id).map(|k| (&k.script, &k.sound)),
            Some(Chosen::Live) => w.live.as_ref().map(|l| (&l.0, &l.1)),
            None => None,
        };
        let Some((script, reel)) = film else {
            return;
        };
        // the language of the window now, which may have changed since the contact
        let facts = FilmFacts {
            lang: lang().code().to_string(),
            partial: w.chosen == Some(Chosen::Live),
            ..reel.facts.clone()
        };
        let font = match lang() {
            Lang::Ja | Lang::Zh | Lang::Ko => Some(crate::glyphs::cjk_font(lang())),
            _ => None,
        };
        let html = film_file(&facts, script, &reel.sound, font);
        #[cfg(test)]
        let dir = self.replay.dir.clone().unwrap_or_else(recordings_dir);
        #[cfg(not(test))]
        let dir = recordings_dir();
        let made = write_new(&dir, &file_stem(&facts), &html);
        if let Ok(path) = &made {
            open_file(ctx, path);
        }
        if let Some(w) = &mut self.replay.window {
            if let (Some(Chosen::Kept(id)), Ok(path)) = (&w.chosen, &made) {
                self.replay.files.push((*id, lang(), path.clone()));
            }
            w.file = Some(made);
        }
    }

    /// The window (modal): the list of the contacts, the button that opens the film in the browser, and the path of the file.
    pub(crate) fn replay_window(&mut self, ctx: &egui::Context) {
        let Some(mut w) = self.replay.window.take() else {
            return;
        };
        let mut close = ctx.input(|i| i.key_pressed(egui::Key::Escape));
        let mut go = false;
        let dim = self.theme.text_dim;
        let modal = egui::Modal::new(egui::Id::unique("replay-modal")).show(ctx, |ui| {
            ui.set_width(WINDOW_PT.min(ctx.content_rect().width() - 40.0));
            ui.horizontal(|ui| {
                ui.heading(txt().replay_title);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::TOP), |ui| {
                    let x = ui.button("\u{2715}").on_hover_text(txt().settings_close);
                    if w.fresh && w.chosen.is_none() {
                        // the button below is grey and cannot have the focus
                        x.request_focus();
                    }
                    close |= x.clicked();
                });
            });
            ui.add_space(4.0);
            let live = w
                .live
                .as_ref()
                .map(|l| format!("{} ({})", row_text(&l.1), txt().replay_going_on));
            let kept: Vec<(u64, String)> = self
                .replay
                .shelf
                .iter()
                .map(|k| (k.id, row_text(&k.sound)))
                .collect();
            if live.is_some() || !kept.is_empty() {
                ui.label(egui::RichText::new(txt().replay_list).color(dim));
            }
            let mut pick = None;
            egui::ScrollArea::vertical()
                .max_height(220.0)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    if let Some(text) = live {
                        let on = w.chosen == Some(Chosen::Live);
                        let text = egui::RichText::new(text).monospace();
                        if ui.selectable_label(on, text).clicked() && !on {
                            pick = Some(Chosen::Live);
                        }
                    }
                    for (id, text) in kept {
                        let on = w.chosen == Some(Chosen::Kept(id));
                        let text = egui::RichText::new(text).monospace();
                        if ui.selectable_label(on, text).clicked() && !on {
                            pick = Some(Chosen::Kept(id));
                        }
                    }
                });
            if pick.is_some() {
                w.chosen = pick;
                w.file = None;
            }
            ui.add_space(6.0);
            match &w.chosen {
                Some(Chosen::Live) => {
                    ui.label(txt().replay_live);
                }
                Some(Chosen::Kept(_)) => {}
                None => {
                    ui.label(txt().replay_none);
                }
            }
            // without a film there is nothing to open
            if w.chosen.is_some() {
                let r = ui.button(txt().replay_open);
                if w.fresh {
                    r.request_focus();
                }
                go = r.clicked() && !key_repeats(ctx);
                match &w.file {
                    Some(Ok(path)) => {
                        let path = path.display().to_string();
                        ui.label(fill(txt().replay_file, &[&path]));
                        ui.label(egui::RichText::new(txt().replay_file_hint).color(dim));
                        if ui.button(txt().replay_copy_path).clicked() {
                            ctx.copy_text(path);
                        }
                    }
                    Some(Err(e)) => {
                        let text = fill(txt().replay_write_failed, &[e]);
                        ui.label(egui::RichText::new(text).color(self.theme.warn));
                    }
                    None => {
                        ui.label(egui::RichText::new(txt().replay_open_hint).color(dim));
                    }
                }
            }
            w.fresh = false;
            ui.add_space(4.0);
            ui.label(egui::RichText::new(txt().replay_local).small().color(dim));
        });
        if modal.backdrop_response.clicked() {
            close = true;
        }
        if close {
            // egui keeps the modal layer for one more frame (as the window of Ctrl+Shift+B)
            self.focus_restore = w.return_focus.map(|id| (id, 2));
            return;
        }
        self.replay.window = Some(w);
        if go {
            self.film_to_browser(ctx);
        }
    }
}

/// `2026-12-23 17:42 UTC`.
pub(crate) fn film_date(unix_s: u64) -> String {
    let iso = utc_iso(unix_s).replace('T', " ");
    format!("{} UTC", iso.get(..16).unwrap_or(&iso))
}

/// A contact in the list, as on the page.
fn row_text(r: &Reel) -> String {
    let dx = if r.facts.dx.is_empty() {
        "DX"
    } else {
        &r.facts.dx
    };
    format!("{}  {dx}", r.clock)
}

/// The tone of a channel.
fn tone_of(channels: &[crate::state::ChannelView]) -> impl Fn(u32) -> f64 + '_ {
    |id| {
        let c = channels.iter().rev().find(|c| c.id == id);
        c.map_or(0.0, |c| c.freq_hz)
    }
}

/// The scenes of the simulator that the tests of the films share.
#[cfg(test)]
#[allow(dead_code, clippy::unwrap_used)]
#[path = "../../cw-engine/tests/common/scene.rs"]
mod scene;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{ModeChoice, Settings};
    use crate::strings::with_lang;
    use cw_engine::Worker;
    use cw_lang::txgate::TxSource;
    use scene::{dx, scene, sound, Scene, ME};

    /// A source that gives its samples as fast as they are read.
    struct Samples(Vec<f32>, usize);
    impl AudioSource for Samples {
        fn read(&mut self, buf: &mut [f32]) -> usize {
            let n = buf.len().min(self.0.len() - self.1);
            buf[..n].copy_from_slice(&self.0[self.1..self.1 + n]);
            self.1 += n;
            n
        }
        fn is_finished(&self) -> bool {
            self.1 == self.0.len()
        }

        fn take_discontinuity(&mut self) -> bool {
            false
        }

        fn take_hole(&mut self) -> Option<f64> {
            None
        }
    }

    fn contact() -> Scene {
        scene(
            "a contact",
            vec![
                dx("TU VK0QRV UP", 4.0),
                dx("SP9QSO 5NN", 14.0),
                dx("TU VK0QRV UP", 22.0),
            ],
            vec![(10.0, 12.0), (19.4, 21.0)],
            34.0,
        )
    }

    fn app(name: &str) -> CwApp {
        let dir = cw_testkit::temp_dir().join(format!("cw-app-film-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut a = CwApp::with_settings(
            Settings {
                my_call: ME.into(),
                // the model that the session runs with: how the letters are stamped follows from it
                models_dir: concat!(env!("CARGO_MANIFEST_DIR"), "/../../models").into(),
                ..Settings::default()
            },
            dir.join("settings.json"),
        );
        a.replay.dir = Some(dir.join("zażółć films"));
        a.mode = ModeChoice::Single;
        a.freq_hz = 600.0;
        a.configure_alerts();
        a
    }

    /// Plays the first `seconds` of the scene through the engine thread, as a capture does; the session goes on.
    fn play(a: &mut CwApp, scene: &Scene, seconds: f64, from_file: bool) {
        let mut audio = sound(scene);
        audio.truncate((seconds * 8000.0) as usize);
        let mut cfg = a.current_settings().to_engine_config(8000);
        cfg.decoder = a.effective_decoder();
        assert!(matches!(cfg.decoder, cw_engine::DecoderKind::Neural { .. }));
        cfg.context = None;
        let source = a.film_source(Box::new(Samples(audio, 0)), 8000, from_file);
        let (worker, events) = Worker::spawn(cfg, source).expect("the engine starts");
        a.film_begin();
        for &(x, y) in &scene.tx {
            a.state.tx.report(TxSource::Radio, x, true);
            a.state.tx.report(TxSource::Radio, y, false);
        }
        a.utc_anchor = Some(1_766_511_720.0.into());
        while !worker.is_finished() {
            while let Ok(ev) = events.try_recv() {
                a.apply_event(ev);
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        a.worker = Some(worker);
        a.events = Some(events);
        a.drain_events();
    }

    fn letters(s: &Script) -> String {
        let v = serde_json::to_value(s).unwrap_or_default();
        let l = v["letters"].as_array().cloned().unwrap_or_default();
        l.iter().filter_map(|l| l["text"].as_str()).collect()
    }

    fn film_of(a: &CwApp) -> (Script, Reel) {
        let k = a.replay.shelf.iter().next().expect("kept");
        (k.script.clone(), k.sound.clone())
    }

    fn frame(a: &mut CwApp, ctx: &egui::Context, size: egui::Vec2) -> egui::FullOutput {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| {
            a.alert_banner(ui);
            let ctx = ui.ctx().clone();
            a.replay_window(&ctx);
        });
        out.textures_delta.clear();
        out
    }

    #[test]
    fn a_contact_becomes_one_film_and_a_file_that_the_browser_is_asked_to_open() {
        let scene = contact();
        let mut a = app("whole");
        play(&mut a, &scene, scene.len_s, false);
        assert!(a.replay.link().shown);
        a.stop();
        let made: Vec<_> = a.replay.shelf.iter().collect();
        assert_eq!(made.len(), 1, "one contact, one film");
        let film = made[0];
        // the film that the shared code makes of the same scene
        let want = &scene::films(&scene)[0];
        assert_eq!(letters(&film.script), letters(want));
        let facts = &film.sound.facts;
        assert_eq!((&*facts.me, &*facts.dx), (ME, "VK0QRV"));
        assert_eq!(facts.when, "2025-12-23 17:42 UTC");
        // the sound is that of the pieces, sample for sample
        let audio = sound(&scene);
        let mut heard = film.sound.sound.iter();
        for &(x, y) in &film.script.pieces {
            let at = |t: f64| (t * 8000.0).round() as usize;
            for want in &audio[at(x)..at(y)] {
                let got = f32::from(heard.next().copied().unwrap_or(0)) / 32768.0;
                assert!((want - got).abs() < 1e-3, "{want} {got}");
            }
        }
        let seconds: f64 = film.script.pieces.iter().map(|p| p.1 - p.0).sum();
        assert!((film.sound.sound.len() as f64 / 8000.0 - seconds).abs() < 0.001);

        let ctx = egui::Context::default();
        a.open_replay(&ctx, None);
        assert!(a.modal_open());
        a.film_to_browser(&ctx);
        a.film_to_browser(&ctx);
        let dir = a.replay.dir.clone().expect("set");
        let files = || std::fs::read_dir(&dir).map(Iterator::count).unwrap_or(0);
        assert_eq!(files(), 1, "the second click opens the same file");
        a.open_replay(&ctx, None);
        a.film_to_browser(&ctx);
        assert_eq!(files(), 1, "also in a window opened again");
        a.replay.files.clear(); // as another run of the program
        a.open_replay(&ctx, None);
        a.film_to_browser(&ctx);
        assert_eq!(files(), 2);
        let file = a.replay.window.as_ref().and_then(|w| w.file.clone());
        let path = file.expect("asked for").expect("written");
        assert!(
            path.ends_with("cw-SP9QSO-VK0QRV-20251223-1742-2.html"),
            "the second file does not overwrite the first: {path:?}"
        );
        let html = std::fs::read_to_string(&path).unwrap_or_default();
        assert!(html.contains("\"dx\":\"VK0QRV\"") && html.contains("Content-Security-Policy"));
        let mut out = ctx.run_ui(egui::RawInput::default(), |_| {});
        out.textures_delta.clear();
        let asked = out.platform_output.commands.iter().any(
            |c| matches!(c, egui::OutputCommand::OpenUrl(u) if u.url == path.display().to_string()),
        );
        assert!(asked, "the browser is asked for the file");
        // the last hand check of FUNC5.5: the file of the program itself, for tools/web/test-film-file.mjs
        if let Some(to) = std::env::var_os("CW_FILM_OUT") {
            std::fs::copy(&path, to).expect("copied");
        }
        let _ = std::fs::remove_dir_all(path.ancestors().nth(2).expect("the test's folder"));
    }

    #[test]
    fn a_contact_going_on_is_shown_so_far_and_replaced_when_it_ends() {
        let scene = contact();
        let mut a = app("live");
        play(&mut a, &scene, 19.0, true);
        assert!(!a.replay.link().shown);
        // the alarm has the button of the film, but not one for a callsign that only the second opinion has
        let alarm = |second: bool| cw_lang::alert::Alert {
            kind: OwnCallKind::Exact,
            channel: 0,
            t_start: 15.0,
            t_end: 16.0,
            t_para: 15.0,
            heard: ME.into(),
            freq_hz: 600.0,
            utc_unix_s: None,
            utc_para_unix_s: None,
            watched: None,
            quiet: false,
            second,
        };
        assert!(a.alarm_has_film(&alarm(false)) && !a.alarm_has_film(&alarm(true)));
        let ctx = egui::Context::default();
        a.open_replay(&ctx, Some(16.0));
        let live = |a: &CwApp| {
            let w = a.replay.window.as_ref();
            w.is_some_and(|w| w.chosen == Some(Chosen::Live) && w.live.is_some())
        };
        assert!(live(&a));
        a.film_to_browser(&ctx);
        let file = a.replay.window.as_ref().and_then(|w| w.file.clone());
        let html = std::fs::read_to_string(file.expect("asked").expect("written"));
        assert!(html.is_ok_and(|h| h.contains("\"partial\":true")));
        a.stop();
        assert!(!live(&a), "the whole film took its place");
        let film = a.replay.shelf.iter().next().expect("kept");
        assert_eq!(film.sound.facts.when, "", "a played file has no date");
        // an alarm that has no film
        a.open_replay(&ctx, Some(500.0));
        let w = a.replay.window.as_ref();
        assert!(w.is_some_and(|w| w.chosen.is_none()));
        // the film the window waits for comes: it is shown
        let (script, _) = film_of(&a);
        let answer = script.answer_s;
        let window = a.replay.window.as_mut().expect("open");
        window.alarm_t = Some(answer);
        a.replay.sound = Some(Arc::new(Mutex::new(FilmSound::new(8000, 0.0))));
        if let Some(Ok(mut s)) = a.replay.sound.as_ref().map(|s| s.lock()) {
            s.restart(true);
            s.push(&vec![0.0; 34 * 8000]);
        }
        a.keep_films(vec![script]);
        let w = a.replay.window.as_ref();
        assert!(w.is_some_and(|w| matches!(w.chosen, Some(Chosen::Kept(_)))));
    }

    #[test]
    fn no_films_without_a_callsign_or_in_rtty() {
        let scene = contact();
        let mut a = app("none");
        a.extra.my_call.clear();
        play(&mut a, &scene, scene.len_s, false);
        a.stop();
        assert!(!a.replay.link().shown);
        a.extra.my_call = ME.into();
        a.extra.rtty_enabled = true;
        let _source = a.film_source(Box::new(Samples(Vec::new(), 0)), 8000, false);
        assert!(!a.replay.desk.is_on());
    }

    #[test]
    fn a_change_of_the_callsign_or_of_the_decoder_keeps_the_film_of_the_contact() {
        let scene = contact();
        for rtty in [false, true] {
            let mut a = app(if rtty { "to-rtty" } else { "new-call" });
            play(&mut a, &scene, 25.8, false);
            assert!(!a.replay.link().shown, "the film is not given out yet");
            if rtty {
                a.extra.rtty_enabled = true;
            } else {
                a.extra.my_call = "SP9QS".into();
            }
            a.sync_films();
            let film = a.replay.shelf.iter().next().expect("kept");
            assert_eq!(film.sound.facts.me, ME);
        }
    }

    #[test]
    fn a_file_played_after_another_has_its_own_sound_at_its_own_times() {
        let scene = contact();
        let mut a = app("over");
        play(&mut a, &scene, 19.0, true);
        a.state.begin_session_not_before(40.0);
        let dir = a.replay.dir.clone().expect("set");
        std::fs::create_dir_all(&dir).expect("made");
        let audio = &sound(&scene)[4 * 8000..8 * 8000];
        let wav = dir.join("scene.wav");
        cw_sim::wav::write_wav_i16(&wav, audio, 8000).expect("written");
        a.wav_path = wav.display().to_string();
        a.start_file();
        a.wait_for_engine();
        assert!(a.worker.is_some(), "{:?}", a.ui_error);
        let start = a.state.session_start_s();
        assert!(start >= 40.0);
        std::thread::sleep(std::time::Duration::from_millis(1500));
        let script = Script {
            pieces: vec![(start + 0.25, start + 0.75)],
            ..Script::default()
        };
        let films = a.replay.sound.clone().expect("a session runs");
        let got = films
            .lock()
            .expect("not poisoned")
            .cut(&script)
            .expect("there");
        assert_eq!(got.len(), 4000);
        for (i, x) in got.iter().enumerate() {
            let want = audio[2000 + i];
            assert!((want - f32::from(*x) / 32768.0).abs() < 1e-3, "sample {i}");
        }
        a.stop();
    }

    #[test]
    fn a_key_held_down_is_told_from_a_key_pressed() {
        let ctx = egui::Context::default();
        let held: Vec<bool> = (0..2)
            .map(|_| {
                let key = egui::Event::Key {
                    key: egui::Key::Enter,
                    physical_key: None,
                    pressed: true,
                    repeat: false, // egui works it out itself
                    modifiers: egui::Modifiers::NONE,
                };
                let input = egui::RawInput {
                    events: vec![key],
                    ..Default::default()
                };
                let mut held = false;
                let mut out = ctx.run_ui(input, |ui| held = key_repeats(ui.ctx()));
                out.textures_delta.clear();
                held
            })
            .collect();
        assert_eq!(held, [false, true]);
    }

    #[test]
    fn a_text_from_the_air_makes_no_path() {
        let facts = FilmFacts {
            me: "SP9QSO/P".into(),
            dx: "../../X<Y>".into(),
            when: "2026-12-23 17:42 UTC".into(),
            ..FilmFacts::default()
        };
        assert_eq!(file_stem(&facts), "cw-SP9QSO-P-X-Y-20261223-1742");
        assert_eq!(file_stem(&FilmFacts::default()), "cw-DX");
        let bad = write_new(Path::new("/proc/no-such-folder"), "x", "");
        assert!(bad.is_err_and(|e| e.contains("no-such-folder")));
    }

    #[test]
    fn the_window_fits_in_every_language_and_esc_closes_it() {
        let scene = contact();
        let mut a = app("lang");
        play(&mut a, &scene, 19.0, false);
        let size = egui::vec2(1000.0, 600.0);
        for l in Lang::ALL {
            with_lang(l, || {
                let ctx = egui::Context::default();
                crate::glyphs::install(&ctx);
                a.open_replay(&ctx, None);
                if let Some(w) = &mut a.replay.window {
                    let long = "C:\\Users\\Operator\\Documents\\ModernCwDecoder\\cw-SP9QSO-VK0QRV-20261223-1742.html";
                    w.file = Some(Ok(PathBuf::from(long)));
                }
                for _ in 0..3 {
                    let out = frame(&mut a, &ctx, size);
                    for s in &out.shapes {
                        if let egui::Shape::Text(t) = &s.shape {
                            let r = t.visual_bounding_rect();
                            assert!(
                                s.clip_rect.expand(1.0).contains_rect(r)
                                    && r.width() <= WINDOW_PT + 2.0,
                                "{l:?}: {:?} at {r:?} in {:?}",
                                t.galley.text(),
                                s.clip_rect
                            );
                        }
                    }
                }
            });
        }
        let ctx = egui::Context::default();
        let esc = egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        let input = egui::RawInput {
            events: vec![esc],
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| {
            let ctx = ui.ctx().clone();
            a.replay_window(&ctx);
        });
        out.textures_delta.clear();
        assert!(!a.replay.is_open());
    }
}
