//! "Magic selection" (M50, T50.7, F08): a rectangle of time and frequency marked on the waterfall is listened to from the buffer of the
//! monitor (a band-pass round it, the own tone, a slower speed) and read once more, and the new reading stands NEXT to the original one.
//! It is a reader only: the main decoder, its text, the cards, the radar and the learning never see the selection or its reading. The
//! sums that need no window are in `cw_lang::magnify` and `cw_stretch::magnify`; this file holds the job thread, the geometry of the
//! picture and the panel.

use crate::app::CwApp;
use crate::strings::{fill, s as txt};
use cw_core::token::token_str;
use cw_engine::{Engine, EngineConfig, EngineEvent, Mode};
use cw_lang::magnify::{compare, Latest, Refusal, Selection, Word};
use egui::{Color32, Pos2, Rect};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::time::Duration;

/// The sound of a selection as the monitor cut it out.
#[derive(Debug, Clone)]
pub struct Clip {
    /// The samples (8 kHz): a margin, the selection, a margin.
    pub samples: Vec<f32>,
    /// The samples before the selection.
    pub lead: usize,
    /// The samples of the selection.
    pub len: usize,
}

/// What a job brings back.
pub enum Done {
    /// The re-reading of selection number `id`.
    Read {
        /// The number of the selection the job was made for.
        id: u64,
        /// The text read, or why it could not be read.
        text: Result<String, String>,
    },
    /// The made sound of selection number `id`, to be played.
    Played {
        /// The number of the selection the job was made for.
        id: u64,
        /// The sound (8 kHz).
        audio: Vec<f32>,
    },
}

/// The state of the selection and its panel.
pub struct MagnifyState {
    /// The panel is open (the keys and the mouse belong to the selection).
    pub open: bool,
    /// The rectangle (the drag is not fitted to the limits until it ends).
    pub sel: Option<Selection>,
    /// The number that tells the result of the current selection from a late one.
    pub latest: Latest,
    /// What the monitor gave for the confirmed selection.
    pub clip: Option<Arc<Clip>>,
    /// The main reading in the confirmed selection, taken when it was confirmed.
    pub original: String,
    /// The re-reading; `None` while it is made or when there is none yet.
    pub reread: Option<Result<String, String>>,
    /// Why the selection was refused.
    pub refusal: Option<Refusal>,
    /// The index of the speed in [`cw_audio::monitor::SPEEDS`].
    pub speed_idx: usize,
    /// The sound is played at the own tone of the Learn area.
    pub own_tone: bool,
    /// The corner where the drag began (time, Hz).
    pub drag_from: Option<(f64, f64)>,
    /// The sound of the selection is being made or played.
    pub playing: bool,
    /// The context of the window (a job asks it to repaint when it is done).
    ctx: Option<egui::Context>,
    tx: Sender<Done>,
    rx: Receiver<Done>,
}

impl Default for MagnifyState {
    fn default() -> Self {
        let (tx, rx) = mpsc::channel();
        MagnifyState {
            open: false,
            sel: None,
            latest: Latest::default(),
            clip: None,
            original: String::new(),
            reread: None,
            refusal: None,
            speed_idx: 0,
            own_tone: true,
            drag_from: None,
            playing: false,
            ctx: None,
            tx,
            rx,
        }
    }
}

/// Reads the selection of `clip` again with an engine of its own and returns the text of the characters that lie in the selection. The
/// clip is the sound as it was (not the band-passed one: a decoder that finds a band with no noise round the tone keys on the noise at
/// the start, measured CER 0.38 against 0.00; the engine's own narrow capture at the middle of the band does the isolating).
/// `cfg` is the configuration of the main decoder with the sample rate, the tracking mode and the spectrum changed.
pub fn reread(cfg: EngineConfig, clip: &[f32], lead: usize, len: usize) -> Result<String, String> {
    let mut engine = Engine::new(cfg).map_err(|e| e.to_string())?;
    let mut events = Vec::new();
    for block in clip.chunks(2000) {
        engine.push_audio(block, &mut events);
    }
    engine.finish(&mut events);
    let rate = f64::from(cw_stretch::RATE);
    let (a, b) = (lead as f64 / rate - 0.05, (lead + len) as f64 / rate + 0.05);
    let mut text = String::new();
    for ev in &events {
        if let EngineEvent::Char { ch, .. } = ev {
            if (a..=b).contains(&ch.time_s) {
                text.push_str(token_str(ch.token).unwrap_or(""));
            }
        }
    }
    Ok(text.split_whitespace().collect::<Vec<_>>().join(" "))
}

/// The configuration for the re-reading: the one of the main decoder, at 8 kHz, following the middle of the band (CW), with no context and no
/// spectrum.
pub fn reread_config(mut cfg: EngineConfig, centre_hz: f64) -> EngineConfig {
    cfg.sample_rate = cw_stretch::RATE;
    cfg.emit_spectrum = false;
    cfg.capture_features = false;
    cfg.context = None;
    if cfg.rtty.is_none() {
        cfg.mode = Mode::Fixed { freq_hz: centre_hz };
    }
    cfg
}

/// What the picture of the waterfall means: where the rectangle of the picture is, which way it runs and how much time it holds.
#[derive(Debug, Clone, Copy)]
pub struct Geo {
    /// The picture.
    pub pic: Rect,
    /// The part of it that is seen: a banner over the top of the vertical view moves the picture down, and the axis hides the rest (FUNC6.4).
    pub shown: Rect,
    /// Time runs to the right (the newest at the right edge) and the frequency down.
    pub horizontal: bool,
    /// The span of the picture (the name of the preset).
    pub view: cw_engine::zoom::View,
    /// The stream time of the newest row.
    pub head_s: f64,
    /// The time the whole picture holds.
    pub span_s: f64,
}

impl Geo {
    /// The time and the frequency under a point of the picture.
    pub fn to_tf(self, p: Pos2) -> (f64, f64) {
        let pic = self.pic;
        let (age, f) = if self.horizontal {
            (
                f64::from((pic.right() - p.x) / pic.width()),
                (p.y - pic.top()) / pic.height(),
            )
        } else {
            (
                f64::from((p.y - pic.top()) / pic.height()),
                (p.x - pic.left()) / pic.width(),
            )
        };
        let hz = self.view.hz_at(f);
        (cw_lang::magnify::time_at(self.head_s, age, self.span_s), hz)
    }

    /// The point of the picture of a time and a frequency (outside the picture when it is not shown).
    pub fn to_pos(self, t_s: f64, hz: f64) -> Pos2 {
        let pic = self.pic;
        let age = cw_lang::magnify::age_frac(self.head_s, t_s, self.span_s) as f32;
        let f = self.view.frac_of(hz);
        if self.horizontal {
            Pos2::new(
                pic.right() - age * pic.width(),
                pic.top() + f * pic.height(),
            )
        } else {
            Pos2::new(pic.left() + f * pic.width(), pic.top() + age * pic.height())
        }
    }

    /// The rectangle of a selection on the picture.
    pub fn rect_of(&self, s: &Selection) -> Rect {
        Rect::from_two_pos(self.to_pos(s.t0, s.f_lo), self.to_pos(s.t1, s.f_hi))
    }
}

/// The words of a reading as the panel draws them: the ones the other reading lacks in the colour of an error.
fn words_job(ui: &mut egui::Ui, words: &[Word], err: Color32) {
    ui.horizontal_wrapped(|ui| {
        for w in words {
            let t = egui::RichText::new(&w.text).monospace();
            ui.label(if w.differs {
                t.color(err).underline()
            } else {
                t
            });
        }
    });
}

impl CwApp {
    /// The stream time of the newest sound of the monitor, if there is a monitor.
    fn magnify_head(&self) -> Option<f64> {
        self.monitor.as_ref().map(|m| m.view().head_s)
    }

    /// Opens the panel with the default selection (the last 6 s around the tuning), or closes it.
    pub(crate) fn magnify_toggle(&mut self) {
        if self.magnify.open {
            self.magnify_close();
            return;
        }
        self.magnify.open = true;
        if self.magnify.sel.is_none() {
            // the newest edge of the picture that is seen: the selection of a stopped one is of the past (FUNC8.5). Of a picture older
            // than the kept sound there is none: it would stand somewhere else than what is looked at.
            let kept = self
                .monitor
                .as_ref()
                .map(|m| m.view())
                .map(|v| (self.seen_head_s(v.head_s), v));
            if let Some((head, v)) = kept.filter(|(head, v)| *head > v.oldest_s) {
                let mut sel = Selection::default_around(head, self.freq_hz);
                sel.start_not_before(v.oldest_s, v.head_s);
                self.magnify.sel = Some(sel);
            }
        }
    }

    /// Closes the panel and forgets the selection; a result that comes later is dropped.
    pub(crate) fn magnify_close(&mut self) {
        if let Some(m) = &self.monitor {
            m.send(crate::monitor::Cmd::StopClip);
        }
        let st = &mut self.magnify;
        st.open = false;
        st.sel = None;
        st.clip = None;
        st.reread = None;
        st.refusal = None;
        st.original.clear();
        st.playing = false;
        st.drag_from = None;
        st.latest.cancel();
    }

    /// Confirms the selection: the monitor cuts the sound out, the original reading is taken, and a job re-reads and makes the sound.
    pub(crate) fn magnify_confirm(&mut self) {
        let (Some(mon), Some(mut sel)) = (self.monitor.as_ref(), self.magnify.sel) else {
            return;
        };
        let v = mon.view();
        sel.fit(v.head_s);
        self.magnify.sel = Some(sel);
        self.magnify.refusal = None;
        if let Err(r) = sel.check(v.oldest_s, v.head_s) {
            self.magnify.refusal = Some(r);
            return;
        }
        let (tx, rx) = mpsc::channel();
        mon.send(crate::monitor::Cmd::Clip(tx, sel));
        let clip = match rx.recv_timeout(Duration::from_millis(500)) {
            Ok(Ok((samples, lead, len))) => Clip { samples, lead, len },
            Ok(Err(r)) => {
                self.magnify.refusal = Some(r);
                return;
            }
            Err(_) => {
                self.magnify.refusal = Some(Refusal::NoSamples);
                return;
            }
        };
        let id = self.magnify.latest.advance();
        self.magnify.clip = Some(Arc::new(clip));
        self.magnify.original = self.state.heard.text_in(&sel);
        self.magnify.reread = None;
        let cfg = reread_config(
            self.current_settings().to_engine_config(cw_stretch::RATE),
            sel.centre_hz(),
        );
        self.magnify_job(id, Some(cfg), true);
    }

    /// Makes the sound of the confirmed selection again (the speed or the tone changed, or "Play") and plays it.
    pub(crate) fn magnify_play(&mut self) {
        let id = self.magnify.latest.current();
        if self.magnify.clip.is_some() {
            self.magnify_job(id, None, true);
        }
    }

    /// Starts the thread: it re-reads when it has a configuration and makes the sound when `play`.
    fn magnify_job(&mut self, id: u64, cfg: Option<EngineConfig>, play: bool) {
        let (Some(clip), Some(sel)) = (self.magnify.clip.clone(), self.magnify.sel) else {
            return;
        };
        let speed = f64::from(cw_audio::monitor::SPEEDS[self.magnify.speed_idx.min(3)]);
        let tone = self
            .magnify
            .own_tone
            .then(|| f64::from(self.extra.learn_tone_hz));
        let tx = self.magnify.tx.clone();
        self.magnify.playing = play;
        let ctx = self.magnify.ctx.clone();
        let _ = std::thread::Builder::new()
            .name("cw-magnify".into())
            .spawn(move || {
                let r = cw_stretch::magnify::render(
                    &clip.samples,
                    clip.lead,
                    clip.len,
                    sel.f_lo,
                    sel.f_hi,
                    tone,
                    speed,
                );
                if play {
                    let _ = tx.send(Done::Played { id, audio: r.play });
                }
                if let Some(cfg) = cfg {
                    let text = reread(cfg, &clip.samples, clip.lead, clip.len);
                    let _ = tx.send(Done::Read { id, text });
                }
                if let Some(c) = ctx {
                    c.request_repaint();
                }
            });
    }

    /// Takes what the job threads have finished; a result of an earlier selection is dropped.
    pub(crate) fn magnify_poll(&mut self) {
        while let Ok(done) = self.magnify.rx.try_recv() {
            match done {
                Done::Read { id, text } if self.magnify.latest.is_current(id) => {
                    self.magnify.reread = Some(text);
                }
                Done::Played { id, audio } if self.magnify.latest.is_current(id) => {
                    if let Some(m) = &self.monitor {
                        m.send(crate::monitor::Cmd::PlayClip(audio));
                    }
                }
                _ => {}
            }
        }
        let playing = self.monitor.as_ref().is_some_and(|m| m.view().clip_playing);
        self.magnify.playing = playing;
    }

    /// The keys of the open panel (the arrows, Enter, Space, S, Esc); true when the key was taken. Not called while a text field is edited.
    pub(crate) fn magnify_key(&mut self, key: egui::Key, mods: egui::Modifiers) -> bool {
        use egui::Key;
        if !self.magnify.open {
            return false;
        }
        let Some(head) = self.magnify_head() else {
            return key == Key::Escape && {
                self.magnify_close();
                true
            };
        };
        let Some(sel) = self.magnify.sel.as_mut() else {
            return false;
        };
        let (dx, dy) = match key {
            Key::ArrowLeft => (-1, 0),
            Key::ArrowRight => (1, 0),
            Key::ArrowUp => (0, 1),
            Key::ArrowDown => (0, -1),
            _ => (0, 0),
        };
        if dx != 0 || dy != 0 {
            match (mods.shift, dx != 0) {
                (false, true) => sel.move_time(dx, head),
                (false, false) => sel.move_freq(dy, head),
                (true, true) => sel.resize_time(dx, head),
                (true, false) => sel.resize_freq(dy, head),
            }
            self.magnify.refusal = None;
            return true;
        }
        match key {
            Key::Enter => self.magnify_confirm(),
            Key::Space => self.magnify_play(),
            Key::S => {
                self.magnify.speed_idx =
                    (self.magnify.speed_idx + 1) % cw_audio::monitor::SPEEDS.len();
                if self.magnify.clip.is_some() {
                    self.magnify_play();
                }
            }
            Key::Escape => self.magnify_close(),
            _ => return false,
        }
        true
    }

    /// The drag on the picture while the panel is open: the corner where it began and the one under the pointer make the rectangle;
    /// when it ends the rectangle is fitted to the limits and confirmed. Also paints the rectangle.
    pub(crate) fn magnify_picture(
        &mut self,
        painter: &egui::Painter,
        resp: &egui::Response,
        geo: Geo,
    ) {
        if !self.magnify.open {
            return;
        }
        if resp.drag_started() {
            if let Some(p) = resp
                .interact_pointer_pos()
                .filter(|p| geo.shown.contains(*p))
            {
                self.magnify.drag_from = Some(geo.to_tf(p));
                self.magnify.reread = None;
            }
        }
        if let (Some((t, hz)), Some(p)) = (self.magnify.drag_from, resp.interact_pointer_pos()) {
            let (t2, hz2) = geo.to_tf(geo.shown.clamp(p));
            self.magnify.sel = Some(Selection::new(t, t2, hz, hz2));
        }
        if resp.drag_stopped() && self.magnify.drag_from.take().is_some() {
            self.magnify_confirm();
        }
        if let Some(sel) = self.magnify.sel {
            let r = geo.rect_of(&sel).intersect(geo.shown);
            if r.width() > 0.0 && r.height() > 0.0 {
                let ink = self.theme.ok;
                painter.rect_filled(r, 0.0, ink.gamma_multiply(0.18));
                painter.rect_stroke(
                    r,
                    0.0,
                    egui::Stroke::new(2.0, ink),
                    egui::StrokeKind::Inside,
                );
            }
        }
    }

    /// The panel: the rectangle in words, the sound, and the two readings side by side.
    pub(crate) fn magnify_panel(&mut self, ctx: &egui::Context) {
        self.magnify.ctx = Some(ctx.clone());
        self.magnify_poll();
        if !self.magnify.open {
            return;
        }
        if self.magnify.clip.is_some() && self.magnify.reread.is_none() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        let mut close = false;
        let (mut play, mut confirm) = (false, false);
        let mut speed_idx = self.magnify.speed_idx;
        let mut own_tone = self.magnify.own_tone;
        let (a, b) = match &self.magnify.reread {
            Some(Ok(t)) => compare(&self.magnify.original, t),
            _ => compare(&self.magnify.original, ""),
        };
        let err = self.theme.error;
        let dim = self.theme.text_dim;
        let (x, w) = panel_place(
            ctx.content_rect().width(),
            self.side_width_now(ctx.content_rect().width()),
        );
        egui::Window::new(txt().mg_title)
            .anchor(egui::Align2::RIGHT_BOTTOM, [x, -36.0])
            .collapsible(false)
            .resizable(false)
            .default_width(w)
            .show(ctx, |ui| {
                ui.set_max_width(w);
                if self.monitor.is_none() {
                    ui.colored_label(err, txt().mg_no_monitor);
                } else if let Some(s) = self.magnify.sel {
                    ui.label(fill(
                        txt().mg_sel,
                        &[
                            &format!("{:.1}", s.len_s()),
                            &format!("{:.0}", s.f_lo),
                            &format!("{:.0}", s.f_hi),
                        ],
                    ));
                } else {
                    ui.label(egui::RichText::new(txt().mg_hint).color(dim));
                }
                if let Some(r) = self.magnify.refusal {
                    ui.colored_label(err, refusal_text(r));
                }
                ui.horizontal_wrapped(|ui| {
                    if ui.button(txt().mg_confirm).clicked() {
                        confirm = true;
                    }
                    let label = if self.magnify.playing {
                        txt().mg_stop
                    } else {
                        txt().mg_play
                    };
                    if ui
                        .add_enabled(self.magnify.clip.is_some(), egui::Button::new(label))
                        .clicked()
                    {
                        play = true;
                    }
                    for (i, sp) in cw_audio::monitor::SPEEDS.iter().enumerate() {
                        let name = format!("{:.0}%", sp * 100.0);
                        if ui.selectable_label(speed_idx == i, name).clicked() {
                            speed_idx = i;
                        }
                    }
                });
                ui.checkbox(&mut own_tone, txt().mg_tone)
                    .on_hover_text(txt().mg_tone_tip);
                ui.separator();
                ui.columns(2, |cols| {
                    cols[0].label(egui::RichText::new(txt().mg_original).strong());
                    if self.magnify.original.is_empty() {
                        cols[0].label(egui::RichText::new(txt().mg_empty).color(dim));
                    } else {
                        words_job(&mut cols[0], &a, err);
                    }
                    cols[1].label(egui::RichText::new(txt().mg_reread).strong());
                    match &self.magnify.reread {
                        None if self.magnify.clip.is_some() => {
                            cols[1].label(egui::RichText::new(txt().mg_reading).color(dim));
                        }
                        None => {}
                        Some(Err(e)) => {
                            cols[1].colored_label(err, e);
                        }
                        Some(Ok(t)) if t.is_empty() => {
                            cols[1].label(egui::RichText::new(txt().mg_empty).color(dim));
                        }
                        Some(Ok(_)) => words_job(&mut cols[1], &b, err),
                    }
                });
                ui.separator();
                // (in one line the keys made the panel wider than its width, in some languages wider than a small window, T67.51)
                ui.horizontal_wrapped(|ui| {
                    ui.label(egui::RichText::new(txt().mg_keys).small().color(dim));
                    if ui.button(txt().mg_close).clicked() {
                        close = true;
                    }
                });
            });
        let st = &mut self.magnify;
        let changed = speed_idx != st.speed_idx || own_tone != st.own_tone;
        st.speed_idx = speed_idx;
        st.own_tone = own_tone;
        if close {
            self.magnify_close();
        } else if confirm {
            self.magnify_confirm();
        } else if play && self.magnify.playing {
            if let Some(m) = &self.monitor {
                m.send(crate::monitor::Cmd::StopClip);
            }
        } else if play || (changed && self.magnify.clip.is_some()) {
            self.magnify_play();
        }
    }
}

/// The width of the panel of the Magic selection.
pub const PANEL_W: f32 = 440.0;

/// Where the panel stands (T50.10, P3): in the bottom right corner of the part of the window to the left of the side panel (of width
/// `side`, 0 when there is none), so that the queue and the rows of the Radar stay visible. Returns the offset of the anchor (negative: to
/// the left) and the width of the panel, which gets narrower in a narrow window but not under 280 points.
pub fn panel_place(window_w: f32, side: f32) -> (f32, f32) {
    let free = (window_w - side - 16.0).max(0.0);
    let w = free.clamp(280.0, PANEL_W);
    (-(side + 8.0), w)
}

/// The sentence for a refusal.
pub fn refusal_text(r: Refusal) -> &'static str {
    match r {
        Refusal::TooShort | Refusal::TooLong => txt().mg_ref_time,
        Refusal::BandTooNarrow | Refusal::BandTooWide | Refusal::AboveLimit => txt().mg_ref_band,
        Refusal::Expired => txt().mg_ref_expired,
        Refusal::NoSamples => txt().mg_ref_nosound,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cw_core::score::CerAccum;
    use cw_engine::DecoderKind;
    use cw_sim::fading::Fading;
    use cw_sim::keying::Fist;
    use cw_sim::render::render;
    use cw_sim::rx::RxParams;
    use cw_sim::scenario::{QrmStation, Scenario, Station};
    use cw_sim::tx::TxParams;

    fn base_cfg() -> EngineConfig {
        EngineConfig {
            rtty: None,
            sample_rate: 8000,
            mode: Mode::Fixed { freq_hz: 600.0 },
            decoder: DecoderKind::Classic,
            afc: true,
            emit_spectrum: true,
            capture_features: false,
            context: None,
        }
    }

    fn station(text: &str, hz: f64) -> Station {
        Station {
            text: text.into(),
            fist: Fist::machine(18.0),
            tx: TxParams::clean(hz),
            fading: Fading::None,
        }
    }

    fn clip_of(seed: u64, text: &str, neighbour: bool) -> (Vec<f32>, usize) {
        let sc = Scenario {
            seed,
            lead_in_s: 1.0,
            lead_out_s: 1.0,
            min_content_s: 0.0,
            primary: station(text, 700.0),
            callsigns: vec![],
            snr_db: 15.0,
            qrm: if neighbour {
                vec![QrmStation {
                    station: station("CQ TEST DE W1AW W1AW K CQ TEST", 820.0),
                    rel_db: 0.0,
                    start_s: 0.0,
                }]
            } else {
                vec![]
            },
            qrn: vec![],
            carriers: vec![],
            rx: RxParams::default(),
            tune_err_hz: 0.0,
            noise: Default::default(),
        };
        let (audio, _) = render(&sc);
        let lead = 8000; // the selection starts where the main station starts
        (audio, lead)
    }

    #[test]
    fn the_config_for_the_reading_is_the_main_one_at_8_khz_following_the_middle_of_the_band() {
        let mut c = base_cfg();
        c.sample_rate = 48_000;
        c.emit_spectrum = true;
        let r = reread_config(c, 735.0);
        assert_eq!(r.sample_rate, 8000);
        assert!(!r.emit_spectrum && r.context.is_none());
        assert!(matches!(r.mode, Mode::Fixed { freq_hz } if (freq_hz - 735.0).abs() < 1e-9));
    }

    /// G5: the re-reading of a selection round a station with a neighbour 120 Hz away reads it (CER at most 0.15 over 12 clips).
    #[test]
    fn g5_the_reading_of_a_selection_with_a_neighbour_is_close_to_the_text() {
        let texts = [
            "CQ CQ DE DL1ABC DL1ABC K",
            "DL1ABC DE W7XYZ 599 14 K",
            "TEST DE JA1ZZZ JA1ZZZ",
            "W7XYZ 5NN 03 TU",
        ];
        let mut cer = CerAccum::default();
        for i in 0..12u64 {
            let text = texts[(i % 4) as usize];
            let (audio, lead) = clip_of(100 + i, text, true);
            let len = audio.len() - lead - 4000;
            let got = reread(reread_config(base_cfg(), 700.0), &audio, lead, len).unwrap();
            cer.add(text, &got);
        }
        assert!(cer.cer() <= 0.15, "CER {}", cer.cer());
    }

    /// G1: the same clip and the same selection give the same sound and the same reading, bit for bit, whatever the order of the work.
    #[test]
    fn g1_the_render_and_the_reading_are_reproducible() {
        let (audio, lead) = clip_of(7, "CQ TEST DE DL1ABC K", false);
        let len = audio.len() - lead - 4000;
        let a = cw_stretch::magnify::render(&audio, lead, len, 650.0, 750.0, Some(600.0), 0.5);
        let b = cw_stretch::magnify::render(&audio, lead, len, 650.0, 750.0, Some(600.0), 0.5);
        assert_eq!(a, b);
        let ra = reread(reread_config(base_cfg(), 700.0), &audio, lead, len).unwrap();
        let rb = reread(reread_config(base_cfg(), 700.0), &audio, lead, len).unwrap();
        assert_eq!(ra, rb);
    }

    /// G3: a point of the picture and its time and frequency map back and forth within a row and a hertz, in both directions of the picture.
    #[test]
    fn g3_the_picture_and_the_time_and_frequency_map_back_and_forth() {
        for horizontal in [false, true] {
            for span in ["full", "wide", "cw"] {
                let pic = Rect::from_min_size(Pos2::new(50.0, 20.0), egui::vec2(800.0, 300.0));
                let geo = Geo {
                    pic,
                    shown: pic,
                    horizontal,
                    view: cw_engine::zoom::View::span(span),
                    head_s: 123.4,
                    span_s: 25.6,
                };
                for (t, hz) in [(120.0, 700.0), (110.0, 450.0), (100.0, 900.0)] {
                    let p = geo.to_pos(t, hz);
                    if !geo.pic.contains(p) {
                        continue;
                    }
                    let (t2, hz2) = geo.to_tf(p);
                    let row_s = geo.span_s / 256.0;
                    assert!((t - t2).abs() <= row_s, "{span} {horizontal}: {t} {t2}");
                    assert!((hz - hz2).abs() <= 1.0, "{span} {horizontal}: {hz} {hz2}");
                }
            }
        }
    }

    /// G7: refusals are shown and nothing is started, and a late result is dropped.
    #[test]
    fn g7_a_late_result_is_dropped_and_a_refusal_has_a_sentence() {
        let mut st = MagnifyState::default();
        let first = st.latest.advance();
        let second = st.latest.advance();
        st.tx
            .send(Done::Read {
                id: first,
                text: Ok("OLD".into()),
            })
            .unwrap();
        st.tx
            .send(Done::Read {
                id: second,
                text: Ok("NEW".into()),
            })
            .unwrap();
        let mut got = Vec::new();
        while let Ok(Done::Read { id, text }) = st.rx.try_recv() {
            if st.latest.is_current(id) {
                got.push(text.unwrap());
            }
        }
        assert_eq!(got, vec!["NEW".to_string()]);
        for r in [
            Refusal::TooShort,
            Refusal::TooLong,
            Refusal::BandTooNarrow,
            Refusal::BandTooWide,
            Refusal::AboveLimit,
            Refusal::Expired,
            Refusal::NoSamples,
        ] {
            assert!(!refusal_text(r).is_empty());
        }
    }

    /// Review M50: a stop forgets the selection (its times belong to the stream that ended), and a late result is dropped.
    #[test]
    fn t5010_p3_the_panel_stands_left_of_the_side_panel_and_keeps_its_size_where_it_fits() {
        // no side panel: the old place, the corner
        assert_eq!(panel_place(1100.0, 0.0), (-8.0, PANEL_W));
        // 1100 wide with a 380 wide side panel: the corner of the free part, 8 points from the side panel; 440 fits (1100 - 380 - 16)
        let (x, w) = panel_place(1100.0, 380.0);
        assert_eq!((x, w), (-388.0, PANEL_W));
        // the panel never covers the side panel: its left edge is right of 0 and its right edge left of the side panel
        assert!(1100.0 + x - w >= 0.0 && 1100.0 + x <= 1100.0 - 380.0);
        // a narrow free part makes it narrower, not under 280
        assert_eq!(panel_place(800.0, 380.0).1, 404.0);
        assert_eq!(panel_place(600.0, 380.0).1, 280.0);
    }

    #[test]
    fn a_stop_forgets_the_selection() {
        let dir = cw_testkit::temp_dir().join(format!("cw-app-mg-stop-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        let mut app = CwApp::with_settings(
            crate::settings::Settings::default(),
            dir.join("settings.json"),
        );
        app.magnify.open = true;
        app.magnify.sel = Some(Selection::new(1.0, 5.0, 600.0, 800.0));
        app.magnify.original = "CQ".into();
        let id = app.magnify.latest.advance();
        app.stop();
        assert!(!app.magnify.open);
        assert!(app.magnify.sel.is_none() && app.magnify.original.is_empty());
        assert!(!app.magnify.latest.is_current(id));
        std::fs::remove_dir_all(&dir).ok();
    }
}
