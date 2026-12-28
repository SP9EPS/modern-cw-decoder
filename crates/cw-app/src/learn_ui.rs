//! The text of the Learn area (M49, T49.3): the newest transmissions of one channel as one row each, the raw text of the decoder
//!, with the letters the learner has not had time to copy yet drawn as dots. The reveal logic
//! is `cw_lang::reveal` (the page runs the same code); the mask is a look of the screen only, the Copy button, the TNC and the
//! session file keep the full text.

use crate::app::CwApp;
use crate::monitor::View;
use crate::revision::DChar;
use crate::strings::{fill, s as txt};
use crate::textpanel::{display_spans, layout_job, Policy, Segment, Span};
use crate::theme::Theme;
use cw_lang::reveal::{LearnItem, LearnModel, RevealConfig, RevealUnit};
use cw_lang::words::WordKind;

/// What a hidden letter is drawn as.
pub const MASK: &str = "•";

pub(crate) fn plain_span(text: String, low_confidence: bool) -> Span {
    Span {
        text,
        low_confidence,
        changed: false,
        hover: None,
        warning: false,
        kind: WordKind::Plain,
        call: None,
        alarm: None,
        unsettled: false,
        alt_mark: None,
        sup: false,
        gone: false,
    }
}

/// The spans of one row: the revealed characters with the usual marks of uncertainty (grey, `?`, the runner-up), the hidden ones
/// as dots (spaces stay spaces, so the learner sees the length of the word and where it ends). A revealed word that is a term of the
/// glossary (T49.7) gets its explanation from `glossary` (the `glossary` text of the language) as the hover text of its spans; with an
/// empty `glossary` nothing is explained.
pub fn learn_spans(items: &[LearnItem], policy: &Policy, glossary: &str) -> Vec<Span> {
    let mut out = Vec::new();
    let mut shown: Vec<DChar> = Vec::new();
    let flush = |shown: &mut Vec<DChar>, out: &mut Vec<Span>| {
        if !shown.is_empty() {
            out.extend(display_spans(shown, &[], policy));
            shown.clear();
        }
    };
    // the terms by the first item of each: (end, explanation); only revealed words without a `?` have one
    let terms = cw_lang::glossary::spans(
        items,
        cw_lang::glossary::Policy {
            unreadable_below: policy.unreadable_below,
        },
    );
    let mut term_end: Option<(usize, String)> = None;
    let mut masked = String::new();
    for (idx, it) in items.iter().enumerate() {
        if let Some(t) = terms.iter().find(|t| t.from == idx) {
            // the term is spans of its own, so that the hover text is theirs alone
            flush(&mut shown, &mut out);
            if let Some(d) = cw_lang::glossary::describe(glossary, t.term) {
                term_end = Some((t.to, format!("{}: {d}", t.term)));
            }
        }
        let in_term = term_end.as_ref().is_some_and(|(to, _)| idx < *to);
        if !in_term && term_end.is_some() {
            term_end = None;
        }
        if it.revealed {
            if !masked.is_empty() {
                out.push(plain_span(std::mem::take(&mut masked), true));
            }
            shown.push(DChar {
                text: it.text.clone(),
                confidence: it.confidence,
                rev: None,
                changed: false,
                mark: None,
                alarm: None,
                unsettled: false,
                turned: false,
                begins: false,
                alt: it.alt.clone(),
                second: None,
            });
            // the last item of a term: its spans carry the explanation
            if let Some((to, tip)) = &term_end {
                if idx + 1 == *to {
                    let from = out.len();
                    out.extend(display_spans(&shown, &[], policy));
                    for sp in &mut out[from..] {
                        sp.hover = Some(tip.clone());
                    }
                    shown.clear();
                    term_end = None;
                }
            }
        } else {
            flush(&mut shown, &mut out);
            masked.push_str(if it.text == " " { " " } else { MASK });
        }
    }
    flush(&mut shown, &mut out);
    if !masked.is_empty() {
        out.push(plain_span(masked, true));
    }
    out
}

/// The memory slot of the request of `End` for the field of the rows of the Learn area.
fn rows_jump_id() -> egui::Id {
    egui::Id::unique("learn-rows-jump")
}

/// `End` in the Learn area (T61.3): the next frame scrolls the field of the rows to its newest row (the field then follows it again, as
/// `stick_to_bottom` does for a field that was not scrolled up). The page does the same in `LearnView.scrollToEnd`.
pub fn request_rows_jump(ctx: &egui::Context) {
    ctx.data_mut(|d| d.insert_temp(rows_jump_id(), true));
}

/// Whether a jump was asked for since the last frame (and forgets it).
fn take_rows_jump(ctx: &egui::Context) -> bool {
    ctx.data_mut(|d| d.remove_temp::<bool>(rows_jump_id()))
        .unwrap_or(false)
}

/// The controls of the Learn area as the window draws them (a copy of the settings: written back after the frame).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LearnControls {
    /// What the delay counts.
    pub unit: RevealUnit,
    /// The delay, in the unit.
    pub lag: u8,
    /// The mask is on.
    pub mask: bool,
    /// The live monitor plays the input on the output (T49.4).
    pub monitor: bool,
    /// The volume of the monitor, 0 to 1.
    pub volume: f32,
    /// The own tone is on: the station is played at `tone_hz` (T49.10).
    pub tone_on: bool,
    /// The tone to play, Hz.
    pub tone_hz: f32,
    /// The dots-and-dashes bar is shown (T49.6).
    pub keybar: bool,
    /// The quiz after an exchange is on (T49.12).
    pub quiz: bool,
    /// The line "where from" under a revealed callsign is on (T49.13).
    pub origin: bool,
    /// The hint: the country of a callsign that is still hidden (T49.13).
    pub origin_hint: bool,
    /// Repeats of an over are counted and hidden until "Show all" (T49.14).
    pub repeats: bool,
    /// The trace of speed and strength is shown (T49.15).
    pub trace: bool,
    /// The class of the hand of the operator is shown (T49.17).
    pub hand: bool,
    /// The automatic pace is on (T49.16).
    pub auto: bool,
    /// The panel "Sound" (listening, volume, output, own tone, Farnsworth) is open (T56.7; folded by default).
    pub sound_open: bool,
    /// The panel "Hints" (the switches under the text) is open (T56.7; folded by default).
    pub aids_open: bool,
}

/// A window lower than this (points; the page: CSS px of the window) drops the title of the first row (the button of the area says it), so that
/// the buttons of the two panels fit the row (T51.9; the measurement is in `docs/QUESTIONS.md`, 2026-12-15).
pub const LEARN_LOW_H: f32 = 720.0;

/// What the area needs besides the model and the monitor (T49.13): the country file for the line "where from".
#[derive(Clone, Copy, Default)]
pub struct LearnExtra<'a> {
    /// The country list (`cty.dat`), when it is loaded.
    pub cty: Option<&'a cw_lang::cty::CtyTable>,
    /// The repeats of the overs of the channels (T49.14), when the setting is on.
    pub repeats: Option<&'a cw_lang::repeat::RepeatTracker>,
    /// Stream times of the operator's "decoded wrongly" marks (T59.5): a row they cover has a line "✎ marked as decoded wrongly" under it.
    pub marks: &'a [f64],
    /// The controls stand in the side column of the new look ([`learn_side`]), not above the rows (M66).
    pub side: bool,
}

/// Which rows a mark covers (T59.5): a row lasts from its first letter to the first letter of the next one (the last one to the end of the
/// time), and a `bad` mark covers the 15 s before it ([`crate::session::mark_covers`], as the margin sign of the text).
pub fn rows_marked(starts: &[f64], marks: &[f64]) -> Vec<bool> {
    (0..starts.len())
        .map(|i| {
            let end = starts.get(i + 1).copied().unwrap_or(f64::INFINITY);
            marks
                .iter()
                .any(|m| crate::session::mark_covers(*m, starts[i], end))
        })
        .collect()
}

/// The line under a callsign (T49.13): `SP9ABC: Poland · CQ zone 15 · prefix SP9 + suffix ABC`, or for a hint `Country: Poland`.
pub fn origin_text(o: &cw_lang::origin::Origin) -> String {
    if o.hint {
        fill(txt().learn_origin_hint_line, &[&o.country])
    } else {
        fill(
            txt().learn_origin_line,
            &[
                &o.call,
                &o.country,
                &o.cq_zone.to_string(),
                &o.prefix,
                &o.suffix,
            ],
        )
    }
}

/// What the monitor row needs of the window (T49.4).
pub struct MonitorUi {
    /// A live input is received (a sound card or a receiver), so there is sound to listen to and to replay.
    pub available: bool,
    /// A WAV file is played (not a live input, not an IQ recording): it has no monitor sound, so the mask hides text that cannot be heard (T56.5).
    pub file_run: bool,
    /// The state of the monitor.
    pub view: View,
    /// The output devices.
    pub devices: Vec<String>,
    /// The output device chosen (`None`: the default one).
    pub device: Option<String>,
    /// The stream time the text follows while the sound is not the live sound.
    pub text_time: Option<f64>,
    /// The text of a loop is hidden until "Show all" (T49.11).
    pub hide_text: bool,
    /// The speed chosen for a replay (the setting; the monitor thread may not have it yet).
    pub speed: f32,
    /// The Farnsworth factor chosen (T49.20; 1.0 is off).
    pub farns: f32,
    /// The question of the quiz that is open and may be shown (T49.12); a copy, the model lives in the state.
    pub quiz: Option<cw_lang::quiz::Quiz>,
    /// The callsign of the open question that is not answered yet, masked in the rows also while a replay hides the question (T56.3).
    pub quiz_hold: Option<String>,
    /// The key-down stretches of the bar, cut to its window (T49.6; empty while the bar is off or nothing was keyed).
    pub bar: Vec<cw_lang::keybar::BarRun>,
    /// The trace of speed and strength under the last row (T49.15; `None` while it is off or has too few readings).
    pub trace: Option<cw_lang::trace::Trace>,
    /// The class of the hand of the operator of the last row (T49.17; `None` while it is off or has too few dots).
    pub hand: Option<cw_lang::hand::Hand>,
}

/// What a click in the monitor row asks for.
#[derive(Clone, Debug, PartialEq)]
pub enum LearnAct {
    /// Play the last seconds again.
    Replay(f64),
    /// Play again from the last word.
    Word,
    /// Pause, or go on.
    Pause,
    /// Back to the live sound.
    Live,
    /// Loop the last fragment, or end the loop (T49.11).
    Loop,
    /// Reveal all text now (the key `R` and the button).
    ShowAll,
    /// Another output device (`None`: the default one).
    Device(Option<String>),
    /// Another speed of the replay (T49.5: 1.0, 0.75, 0.5 or 0.35).
    Speed(f32),
    /// Another Farnsworth factor (T49.20: 1.0, 1.5, 2.0 or 3.0).
    Farns(f32),
    /// Answer `i` (0 to 3) of the quiz: the keys `1` to `4` and a click (T49.12).
    QuizAnswer(usize),
    /// Close the question of the quiz (`Esc` and the button; T49.12).
    QuizClose,
    /// Play from exactly this stream time: a click on the trace (T49.15).
    SeekTime(f64),
}

/// The speed that follows `speed` in the cycle of the key `S`: 100, 75, 50, 35 %, then 100 % again (T49.5).
pub fn next_speed(speed: f32) -> f32 {
    let speeds = cw_audio::monitor::SPEEDS;
    let i = speeds
        .iter()
        .position(|s| (s - speed).abs() < 0.01)
        .unwrap_or(0);
    speeds[(i + 1) % speeds.len()]
}

impl LearnControls {
    /// The reveal setting the model gets: with the mask off nothing is hidden.
    pub fn reveal(&self) -> RevealConfig {
        RevealConfig::new(self.unit, if self.mask { self.lag } else { 0 })
    }
}

impl CwApp {
    /// The channel the learner follows: the picked one of the table, else the one that spoke last.
    pub(crate) fn learn_channel(&self) -> Option<u32> {
        self.multi_selected
            .filter(|_| self.mode == crate::settings::ModeChoice::Multi)
            .or_else(|| self.state.learn.latest_channel())
    }

    /// The automatic pace (T49.16), once per frame: it reads the speed of the followed station every 0,5 s, and asks the monitor for the
    /// speed, for a skip over a silence or for the live sound as `cw_lang::autopace` plans (the page runs the same plan in `web/autopace.js`).
    /// Switching it off gives the speed of the setting back.
    pub(crate) fn learn_auto_step(&mut self, in_learn: bool) {
        use crate::monitor::Cmd;
        use cw_lang::autopace::{Input, Mode as PaceMode};
        let on = in_learn && self.extra.learn_auto && self.monitor.is_some();
        if !on {
            if self.auto_on {
                self.auto_on = false;
                self.pacer.clear();
                if let Some(m) = &self.monitor {
                    m.send(Cmd::Speed(self.extra.learn_speed));
                }
            }
            return;
        }
        self.auto_on = true;
        let ch = self.learn_channel();
        if ch != self.pacer_channel {
            self.pacer.clear();
            self.pacer_channel = ch;
        }
        let now = self.state.stream_time_s;
        if now < self.pacer_t {
            // the stream time went back: a new session, whose channel numbers start again (the readings are of another station)
            self.pacer.clear();
        }
        if now < self.pacer_t || now - self.pacer_t >= cw_lang::trace::STEP_S {
            self.pacer_t = now;
            let wpm = ch
                .and_then(|c| self.state.channels.iter().find(|x| x.id == c))
                .and_then(|c| c.wpm);
            self.pacer.on_reading(wpm);
        }
        let Some(m) = &self.monitor else { return };
        if std::time::Instant::now() < self.auto_next {
            return;
        }
        let v = m.view();
        let mode = match (v.mode, v.looping) {
            (_, true) => PaceMode::Looping,
            (cw_audio::monitor::Mode::Live, _) => PaceMode::Live,
            (cw_audio::monitor::Mode::Replay, _) => PaceMode::Replay,
            (cw_audio::monitor::Mode::Paused, _) => PaceMode::Paused,
        };
        let gap = ch
            .zip(v.heard_s)
            .and_then(|(c, h)| self.state.keybar.gap_at(c, h));
        let plan = self.pacer.plan(&Input {
            mode,
            heard_s: v.heard_s,
            head_s: v.head_s,
            speed: v.speed,
            max_wpm: self.extra.learn_max_wpm,
            gap,
        });
        if let Some(s) = plan.speed {
            m.send(Cmd::Speed(s));
        }
        if plan.live {
            m.send(Cmd::Live);
        } else if let Some(t) = plan.seek {
            self.replay_word = false;
            self.learn_follow = true;
            m.send(Cmd::SeekTime(t));
        }
        if plan.speed.is_some() || plan.live || plan.seek.is_some() {
            // the monitor thread needs a moment to answer: no second plan on the old view
            self.auto_next = std::time::Instant::now() + std::time::Duration::from_millis(100);
        }
    }

    /// Hands the tracker of repeats the live text of the channel the area follows (T49.14); nothing with the setting off.
    pub(crate) fn learn_repeats_step(&mut self, in_learn: bool) {
        if !in_learn || !self.extra.learn_repeats {
            return;
        }
        if let Some(c) = self.learn_channel() {
            let snap = self.state.learn.snapshot(c);
            self.state.repeats.observe_live(&snap);
        }
    }

    /// The trace under the last row of the channel the area follows (T49.15): from the start of that row to the end of the text that is
    /// shown (the sound that is heard while it is a replay, else the latest status).
    pub(crate) fn learn_trace(
        &self,
        channel: Option<u32>,
        text_time: Option<f64>,
    ) -> Option<cw_lang::trace::Trace> {
        if !self.extra.learn_trace {
            return None;
        }
        let ch = channel.or_else(|| self.state.learn.latest_channel())?;
        let from = self
            .state
            .learn
            .snapshot_at(ch, text_time)
            .rows
            .last()?
            .t_start;
        let to = text_time.or_else(|| self.state.trace.latest(ch))?;
        self.state.trace.trace(ch, from, to)
    }

    /// The class of the hand of the operator of the last row of the channel the area follows (T49.17): the key-down stretches from the start of
    /// that row to the end of the text that is shown (the sound that is heard while it is a replay, else the newest stretch).
    pub(crate) fn learn_hand(
        &self,
        channel: Option<u32>,
        text_time: Option<f64>,
    ) -> Option<cw_lang::hand::Hand> {
        if !self.extra.learn_hand {
            return None;
        }
        let ch = channel.or_else(|| self.state.learn.latest_channel())?;
        let from = self
            .state
            .learn
            .snapshot_at(ch, text_time)
            .rows
            .last()?
            .t_start;
        let to = text_time.or_else(|| self.state.keybar.latest_end(ch))?;
        let from = from.max(to - cw_lang::hand::WINDOW_S);
        cw_lang::hand::classify(&self.state.keybar.runs_between(ch, from, to))
    }

    /// The settings of the Learn area as the controls show them.
    pub(crate) fn learn_controls(&self) -> LearnControls {
        let cfg = self.extra.learn_reveal();
        LearnControls {
            unit: cfg.unit,
            lag: self.extra.learn_lag.min(cfg.unit.stored_max_lag()),
            mask: self.extra.learn_mask,
            monitor: self.extra.learn_monitor,
            volume: self.extra.learn_volume,
            tone_on: self.extra.learn_tone_on,
            tone_hz: self.extra.learn_tone_hz,
            keybar: self.extra.learn_keybar,
            quiz: self.extra.learn_quiz,
            origin: self.extra.learn_origin,
            origin_hint: self.extra.learn_origin_hint,
            repeats: self.extra.learn_repeats,
            trace: self.extra.learn_trace,
            hand: self.extra.learn_hand,
            auto: self.extra.learn_auto,
            sound_open: self.extra.learn_sound_open,
            aids_open: self.extra.learn_aids_open,
        }
    }

    /// Hands the quiz the state of the area (T49.12): it is switched off outside the Learn area, in the blind mode and with the setting
    /// off; it waits while the text is not all revealed or the sound is a replay, a pause or a loop (`live` is false then); otherwise a
    /// finished exchange of the card with a callsign the card is sure of opens a question. The finished exchanges are those of the card
    /// of the main model (all channels), the in-progress one counts when it has a report.
    pub(crate) fn learn_quiz_step(&mut self, in_learn: bool, live: bool) {
        use cw_lang::quiz::{gate, Gate};
        let g = if in_learn && self.extra.learn_quiz {
            gate(self.extra.learn_quiz, self.extra.learn_reveal().unit, live)
        } else {
            Gate::Off
        };
        let now = self.state.stream_time_s;
        if !self.state.quiz.needs_exchanges(g) {
            self.state.quiz.update(g, &[], None, now);
            return;
        }
        let exchanges = self
            .state
            .exch
            .exchanges_as_read(cw_lang::quiz::SESSION_SCAN, self.zone_table());
        self.state
            .quiz
            .update(g, &exchanges, self.scp_book.as_deref(), now);
    }

    /// The tone of the station the learner follows (the channel whose text is shown, else the only channel), Hz.
    fn learn_station_hz(&self) -> Option<f64> {
        let list = &self.state.channels;
        self.learn_channel()
            .and_then(|id| list.iter().find(|c| c.id == id))
            .or_else(|| (list.len() == 1).then(|| &list[0]))
            .map(|c| c.freq_hz)
            .filter(|f| f.is_finite())
    }

    /// Tells the monitor about Farnsworth (T49.20): off outside the Learn area, with the automatic pace, and at factor 1; otherwise the gaps
    /// of the key stretches of the station followed, made by `cw_stretch::farnsworth::plan`, sent again when the factor, the station or the
    /// newest stretch (in steps of half a second) changes. With no sure boundaries the plan is empty: the sound is played as it is.
    pub(crate) fn sync_learn_farns(&mut self) {
        use crate::monitor::Cmd;
        let Some(m) = &self.monitor else {
            self.farns_sent = None;
            return;
        };
        let factor = f64::from(self.extra.learn_farns);
        let on = self.extra.workspace_kind() == crate::workspace::Workspace::Learn
            && !self.extra.learn_auto
            && factor > 1.001;
        if !on {
            if self.farns_sent.take().is_some() {
                m.send(Cmd::Farnsworth(false, Vec::new()));
            }
            return;
        }
        let ch = self.learn_channel();
        let latest = ch.and_then(|c| self.state.keybar.latest_end(c));
        let key = (
            ch,
            (factor * 100.0).round() as i64,
            latest.map_or(-1, |t| (t * 2.0).floor() as i64),
        );
        if self.farns_sent == Some(key) {
            return;
        }
        let runs = ch.map_or_else(Vec::new, |c| {
            self.state.keybar.runs_between(c, 0.0, f64::MAX)
        });
        let plan = cw_stretch::farnsworth::plan(&runs, factor, factor);
        m.send(Cmd::Farnsworth(true, plan));
        self.farns_sent = Some(key);
    }

    /// Tells the monitor which tone the station sends and which tone to play (T49.10), when either changed: a drift of the tuning below
    /// 0.1 Hz is not sent.
    pub(crate) fn sync_learn_tone(&mut self) {
        let Some(m) = &self.monitor else {
            self.tone_sent = None;
            return;
        };
        let station = self.learn_station_hz();
        let target = self
            .extra
            .learn_tone_on
            .then(|| f64::from(self.extra.learn_tone_hz));
        let key = (
            station.map(|f| (f * 10.0).round() as i64),
            target.map(|f| f.round() as i64),
        );
        if self.tone_sent != Some(key) {
            m.send(crate::monitor::Cmd::Tone(station, target));
            self.tone_sent = Some(key);
        }
    }

    /// Does what a click or a key of the monitor row asks (T49.4). A replay or a pause makes the text follow the sound again.
    pub(crate) fn learn_act(&mut self, act: LearnAct) {
        use crate::monitor::Cmd;
        if act == LearnAct::ShowAll {
            self.learn_show_all();
            return;
        }
        match act {
            LearnAct::QuizAnswer(i) => {
                self.state.quiz.answer(i);
                return;
            }
            LearnAct::QuizClose => {
                self.state.quiz.dismiss();
                return;
            }
            _ => {}
        }
        let Some(m) = &self.monitor else { return };
        match act {
            LearnAct::Replay(secs) => {
                self.replay_secs = secs;
                self.replay_word = false;
                self.learn_follow = true;
                m.send(Cmd::ReplayLast(secs));
            }
            LearnAct::Word => {
                // from the last word of the sound that is heard (the live sound when it is live)
                let heard = m.view().heard_s;
                let ch = self.learn_channel();
                let t = ch.and_then(|c| self.state.learn.last_word_start(c, heard));
                if let Some(t) = t {
                    self.replay_word = true;
                    self.learn_follow = true;
                    m.send(Cmd::ReplayFromTime(t));
                }
            }
            LearnAct::Pause => {
                self.learn_follow = true;
                m.send(Cmd::TogglePause);
            }
            LearnAct::Live => m.send(Cmd::Live),
            LearnAct::Loop => {
                if m.view().looping {
                    m.send(Cmd::LoopEnd);
                } else if self.replay_word {
                    let heard = m.view().heard_s;
                    let ch = self.learn_channel();
                    let t = ch.and_then(|c| self.state.learn.last_word_start(c, heard));
                    if let Some(t) = t {
                        self.learn_follow = true;
                        self.loop_hidden = true;
                        m.send(Cmd::LoopFromTime(t));
                    }
                } else {
                    self.learn_follow = true;
                    self.loop_hidden = true;
                    m.send(Cmd::LoopLast(self.replay_secs));
                }
            }
            LearnAct::SeekTime(t) => {
                self.replay_word = false;
                self.learn_follow = true;
                m.send(Cmd::SeekTime(t));
            }
            LearnAct::ShowAll | LearnAct::QuizAnswer(_) | LearnAct::QuizClose => {}
            LearnAct::Speed(x) => {
                self.extra.learn_speed = x;
                m.send(Cmd::Speed(x));
            }
            LearnAct::Farns(x) => {
                // the next frame sends the plan (`sync_learn_farns`)
                self.extra.learn_farns = x;
                self.farns_sent = None;
            }
            LearnAct::Device(d) => {
                self.extra.monitor_device = d.clone();
                m.send(Cmd::Device(d));
            }
        }
    }

    /// "Show all" (the key `R` and the button): while a loop plays its text only stops being hidden and goes on at the pace of the
    /// sound; otherwise everything is revealed and the text lets go of the sound until the next replay (T49.11).
    pub(crate) fn learn_show_all(&mut self) {
        self.state.repeats.release();
        let looping = self.monitor.as_ref().is_some_and(|m| m.view().looping);
        if looping && self.loop_hidden {
            self.loop_hidden = false;
            return;
        }
        self.state.learn.show_all();
        self.learn_follow = false;
    }

    /// What a click or a change on the "Stations" card does (T49.8): the click picks the channel the learning view follows (in the mode
    /// with several channels it is the same pick as a row of the table; over a recording of IQ it also picks the track that is listened
    /// to), a change of the level or of a correction is kept in the settings.
    pub(crate) fn learn_stations_apply(&mut self, out: StationsOut) {
        if let Some(c) = out.collapsed {
            self.extra.learn_stations_collapsed = c;
        }
        if let Some(l) = out.limits {
            self.extra.learn_max_wpm = l.max_wpm;
            self.extra.learn_min_snr = l.min_snr_db;
            self.state.stations.set_limits(self.extra.learn_limits());
        }
        if let Some(id) = out.picked {
            self.multi_selected = Some(id);
            self.transcript_multi = crate::transcript::TranscriptView::default();
            let freq = self
                .state
                .channels
                .iter()
                .find(|c| c.id == id)
                .map(|c| c.freq_hz);
            if let (Some(f), Some(w)) = (freq, self.wide.as_mut()) {
                w.pick_listen_at_rf(f);
            }
        }
    }

    /// Takes the settings the controls changed in a frame.
    pub(crate) fn set_learn_controls(&mut self, c: LearnControls) {
        self.extra.learn_unit = c.unit.as_str().into();
        self.extra.learn_lag = c.lag.min(c.unit.stored_max_lag());
        self.extra.learn_mask = c.mask;
        self.extra.learn_monitor = c.monitor;
        self.extra.learn_volume = c.volume.clamp(0.0, 1.0);
        self.extra.learn_tone_on = c.tone_on;
        self.extra.learn_tone_hz = c.tone_hz.clamp(
            cw_stretch::shift::MIN_TARGET_HZ as f32,
            cw_stretch::shift::MAX_TARGET_HZ as f32,
        );
        self.extra.learn_keybar = c.keybar;
        self.extra.learn_quiz = c.quiz;
        self.extra.learn_origin = c.origin;
        self.extra.learn_origin_hint = c.origin_hint;
        self.extra.learn_repeats = c.repeats;
        self.extra.learn_trace = c.trace;
        self.extra.learn_hand = c.hand;
        self.extra.learn_auto = c.auto;
        self.extra.learn_sound_open = c.sound_open;
        self.extra.learn_aids_open = c.aids_open;
        self.sync_learn();
        if let Some(m) = &self.monitor {
            m.send(crate::monitor::Cmd::On(c.monitor));
            m.send(crate::monitor::Cmd::Volume(self.extra.learn_volume));
        }
    }
}

/// The margin of the rows of the Learn controls (V4, T51.8): their first label stands on the line of the text of the actions above them
/// (the frameless buttons have 4 points of padding and the content margin is added before it: 8 in all) and of the heading of the stations card.
fn row_margin() -> egui::Frame {
    egui::Frame::new().inner_margin(egui::Margin {
        left: 8,
        right: 0,
        top: 0,
        bottom: 0,
    })
}

/// The second row of the Learn controls: the aids under the text, each a switch.
fn learn_aids_row(ui: &mut egui::Ui, controls: &mut LearnControls, blind: bool) {
    row_margin().show(ui, |ui| {
        // M66 (T66.8a): the hints are chips (a framed button with a mark of its state), in a frame of their own
        egui::Frame::new()
            .stroke(ui.visuals().widgets.noninteractive.bg_stroke)
            .corner_radius(egui::CornerRadius::same(crate::theme::WIDGET_RADIUS))
            .inner_margin(egui::Margin::same(4))
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| aid_chips(ui, controls, blind));
            });
    });
}

/// The chips of the hints (the panel "Hints", or the card of the side column).
fn aid_chips(ui: &mut egui::Ui, controls: &mut LearnControls, blind: bool) {
    chip(
        ui,
        &mut controls.keybar,
        txt().learn_keybar,
        txt().learn_keybar_tip,
        true,
    );
    chip(
        ui,
        &mut controls.origin,
        txt().learn_origin,
        txt().learn_origin_tip,
        true,
    );
    let enabled = controls.origin && !blind;
    chip(
        ui,
        &mut controls.origin_hint,
        txt().learn_origin_hint,
        txt().learn_origin_hint_tip,
        enabled,
    );
    chip(
        ui,
        &mut controls.repeats,
        txt().learn_repeats,
        txt().learn_repeats_tip,
        true,
    );
    chip(
        ui,
        &mut controls.trace,
        txt().learn_trace,
        txt().learn_trace_tip,
        true,
    );
    chip(
        ui,
        &mut controls.hand,
        txt().learn_hand,
        txt().learn_hand_tip,
        true,
    );
    chip(
        ui,
        &mut controls.quiz,
        txt().learn_quiz,
        txt().learn_quiz_tip,
        true,
    );
}

/// A chip: a framed button that switches `on`, with a shape for the state (a check mark when on, so the state is not the colour alone).
fn chip(ui: &mut egui::Ui, on: &mut bool, label: &str, tip: &str, enabled: bool) {
    // the mark is the shortcut text of the button, a text of its own: the label stays what it is
    let r = ui
        .add_enabled(
            enabled,
            egui::Button::new(label)
                .shortcut_text(if *on { "\u{2713}" } else { "" })
                .selected(*on),
        )
        .on_hover_text(tip);
    if r.clicked() {
        *on = !*on;
    }
}

/// The transport under the text (M66, T66.8b): the warning about the feedback, the replay row and the notes about the sound. The height it took is kept for
/// the next frame, so that the rows leave room for it.
fn learn_transport(
    ui: &mut egui::Ui,
    controls: &mut LearnControls,
    mon: &MonitorUi,
    theme: &Theme,
    acts: &mut Vec<LearnAct>,
) {
    let top = ui.cursor().min.y;
    if mon.available && controls.monitor {
        // the warning about the feedback stays on the screen while the monitor is on, in the colour of a warning, panel open or folded (T49.19)
        ui.colored_label(theme.warn, format!("\u{26a0} {}", txt().learn_monitor_tip));
    }
    replay_row(ui, controls, mon, acts);
    // a file has no sound to listen to: say so where the greyed row is, since the mask hides text the learner cannot hear (T56.5)
    if mon.file_run && controls.mask {
        let mut text = format!("\u{26a0} {}", txt().learn_file_nosound);
        // the mask is not all that hides text (T67.50a)
        if controls.repeats {
            text.push(' ');
            text.push_str(&fill(
                txt().learn_file_nosound_repeats,
                &[txt().learn_repeats, txt().learn_show_all],
            ));
        }
        ui.colored_label(theme.warn, text);
    } else if mon.available && !controls.monitor && mon.view.heard_s.is_some() {
        // a replay with the monitor off moves the text back but plays nothing (T56.6)
        ui.weak(txt().learn_replay_quiet);
    }
    let h = ui.cursor().min.y - top;
    ui.data_mut(|d| d.insert_temp(egui::Id::unique("learn-transport-h"), h));
}

/// The mark of the button of a panel of the Learn area ("Sound", "Hints") and its tooltip for the state (T56.7): `▸` while it is folded (a click
/// opens it), `▾` while it is open.
pub fn panel_mark(open: bool) -> (&'static str, &'static str) {
    if open {
        ("\u{25be}", txt().learn_panel_hide)
    } else {
        ("\u{25b8}", txt().learn_panel_show)
    }
}

/// The button that folds or opens a panel: `▸ Hints`; true when it was clicked. It is a button of the keyboard order (Enter and Space press it)
/// and its tooltip says what a click does and lists what the panel holds (`content`, the labels of its controls).
fn panel_button(ui: &mut egui::Ui, open: bool, label: &str, content: &[&str]) -> bool {
    let (mark, tip) = panel_mark(open);
    ui.button(format!("{mark} {label}"))
        .on_hover_text(format!("{tip}\n{}", content.join(", ")))
        .clicked()
}

/// The labels of the panel "Hints" (its tooltip lists them, as the page's `LEARN_PANEL_CONTENT`).
pub(crate) fn aids_content() -> [&'static str; 6] {
    [
        txt().learn_keybar,
        txt().learn_origin,
        txt().learn_repeats,
        txt().learn_trace,
        txt().learn_hand,
        txt().learn_quiz,
    ]
}

/// The labels of the panel "Sound".
pub(crate) fn sound_content() -> [&'static str; 3] {
    [txt().learn_volume, txt().learn_tone, txt().learn_farns]
}

/// The delay of the mask: its label, the slider and the number (the first row, or the card "Learn on Air" of the side column).
fn lag_control(ui: &mut egui::Ui, controls: &mut LearnControls, blind: bool) {
    ui.label(txt().learn_lag);
    let mut lag = i32::from(controls.lag.min(controls.unit.max_lag()));
    // the blind mode has no delay and no mask: the text is hidden until "Show all"; the number says so (as on the page)
    if ui
        .add_enabled(
            !blind,
            egui::Slider::new(&mut lag, 0..=i32::from(controls.unit.max_lag())).show_value(false),
        )
        .on_hover_text(txt().learn_tip)
        .changed()
    {
        controls.lag = u8::try_from(lag).unwrap_or(1);
    }
    ui.label(lag_text(controls)).on_hover_text(txt().learn_tip);
}

/// The unit of the revealing: words, characters, blind.
fn unit_buttons(ui: &mut egui::Ui, controls: &mut LearnControls) {
    for (u, name, tip) in [
        (RevealUnit::Words, txt().learn_unit_words, txt().learn_tip),
        (RevealUnit::Chars, txt().learn_unit_chars, txt().learn_tip),
        (
            RevealUnit::Blind,
            txt().learn_unit_blind,
            txt().learn_unit_blind_tip,
        ),
    ] {
        if ui
            .selectable_label(controls.unit == u, name)
            .on_hover_text(tip)
            .clicked()
            && controls.unit != u
        {
            controls.unit = u;
            controls.lag = controls.lag.min(u.stored_max_lag());
        }
    }
}

/// The mask switch and "Show all".
fn mask_and_show(
    ui: &mut egui::Ui,
    controls: &mut LearnControls,
    blind: bool,
    acts: &mut Vec<LearnAct>,
) {
    ui.add_enabled(
        !blind,
        egui::Checkbox::new(&mut controls.mask, txt().learn_mask),
    );
    if ui
        .button(txt().learn_show_all)
        .on_hover_text(txt().learn_tip)
        .clicked()
    {
        acts.push(LearnAct::ShowAll);
    }
}

/// A window at least this wide (points), and not lower than [`SIDE_MIN_H`], puts the controls of the Learn area in a column of cards on
/// the right in the new look (M66; the page's `@media (min-width: 1200px) and (min-height: 640px)`).
pub const SIDE_MIN_W: f32 = 1200.0;

/// The lowest window (points) with the side column of the Learn area: a browser on a 1366 x 768 laptop has about 650 px of the page, the column
/// scrolls on its own (UX review of M66, 2026-12-21; it was [`LEARN_LOW_H`]).
pub const SIDE_MIN_H: f32 = 640.0;

/// The width of the side column of the Learn area, points (the page's `--learn-side-w`).
pub const SIDE_W: f32 = 340.0;

/// What the side column hands back: the acts of its controls and what the stations card did.
#[derive(Default)]
pub struct SideOut {
    /// The acts of the controls of the column (show all, the output, Farnsworth).
    pub acts: Vec<LearnAct>,
    /// The clicks of the stations card.
    pub stations: StationsOut,
}

/// The heading of a card of the side column: bold, 15 points.
fn side_heading(ui: &mut egui::Ui, text: &str) {
    ui.label(egui::RichText::new(text).strong().size(15.0));
    ui.add_space(2.0);
}

/// The side column of the Learn area in the new look (M66, the mockup "Nauka"): the cards "Learn on Air" (unit, delay, mask, show all),
/// "Hints", "Sound" and "Stations", each always open, so that the panel buttons of the first row are not needed.
#[allow(clippy::too_many_arguments)]
pub fn learn_side(
    ui: &mut egui::Ui,
    controls: &mut LearnControls,
    mon: &MonitorUi,
    theme: &Theme,
    stations: &[cw_lang::station_grade::Station],
    limits: cw_lang::station_grade::Limits,
    selected: Option<u32>,
    collapsed: bool,
) -> SideOut {
    let mut out = SideOut::default();
    let blind = controls.unit == RevealUnit::Blind;
    egui::ScrollArea::vertical()
        .id_salt("learn-side")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            let card = crate::card_kit::card_frame(theme);
            // the stations first: which one is too hard or too fast is what the learner looks at most (UX review of M66, 2026-12-21)
            card.show(ui, |ui| {
                ui.set_width(ui.available_width());
                out.stations = if collapsed {
                    show_stations_folded(ui, stations, &limits, selected, theme)
                } else {
                    show_stations(ui, stations, limits, selected, theme)
                };
            });
            ui.add_space(4.0);
            card.show(ui, |ui| {
                ui.set_width(ui.available_width());
                side_heading(ui, txt().ws_learn_name);
                ui.horizontal(|ui| unit_buttons(ui, controls));
                ui.horizontal(|ui| lag_control(ui, controls, blind));
                ui.horizontal_wrapped(|ui| mask_and_show(ui, controls, blind, &mut out.acts));
            });
            ui.add_space(4.0);
            card.show(ui, |ui| {
                ui.set_width(ui.available_width());
                side_heading(ui, txt().learn_aids);
                ui.horizontal_wrapped(|ui| aid_chips(ui, controls, blind));
            });
            ui.add_space(4.0);
            card.show(ui, |ui| {
                ui.set_width(ui.available_width());
                side_heading(ui, txt().learn_panel_sound);
                sound_panel(ui, controls, mon, &mut out.acts);
            });
        });
    out
}

/// The controls (delay, unit, mask, show all) and the rows of the Learn area for `channel`.
#[allow(clippy::too_many_arguments)]
pub fn show_learn(
    ui: &mut egui::Ui,
    controls: &mut LearnControls,
    model: &mut LearnModel,
    theme: &Theme,
    channel: Option<u32>,
    size: f32,
    policy: &Policy,
    mon: &MonitorUi,
    extra: &LearnExtra,
) -> Vec<LearnAct> {
    let mut acts = Vec::new();
    let blind = controls.unit == RevealUnit::Blind;
    // a low window drops the title of the first row, so that the buttons of the panels fit it (T51.9)
    let low = ui.ctx().content_rect().height() < LEARN_LOW_H;
    // both panels open from a taller window do not fit beside the rows of a low one: the aids stay, the sound panel folds (the choice is stored so; the
    // page does the same in `syncLearnPanels`), and a click that opens one panel folds the other (T56.7 review)
    if low && controls.aids_open && controls.sound_open {
        controls.sound_open = false;
    }
    // the first row: how the text is revealed (T49.19: the aids are a row of their own, so that neither row wraps on a laptop); with the side
    // column of the new look (M66) these controls are its cards and the area starts with the bar of the keys
    if !extra.side {
        ui.add_space(3.0);
        row_margin().show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                // a narrow window (the page's `@media (max-width: 860px)`): tighter spacing and a shorter slider, so that the second panel button does not
                // fall to a line of its own (Spanish, Dutch at 800 points; T56.7 review)
                if ui.ctx().content_rect().width() < NARROW_W {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    ui.spacing_mut().slider_width = 64.0;
                }
                // in a low window the title goes (the button of the area says it), so that the button of the folded rows fits the row (T51.9)
                if !low {
                    ui.strong(txt().ws_learn_name);
                    ui.separator();
                }
                lag_control(ui, controls, blind);
                ui.separator();
                unit_buttons(ui, controls);
                ui.separator();
                mask_and_show(ui, controls, blind, &mut acts);
                // the panels that the learner opens now and then (T56.7): the aids under the text, the sound; folded by default
                ui.separator();
                // a low window has room for one panel only: opening one folds the other (T56.7 review; the page does the same)
                if panel_button(ui, controls.aids_open, txt().learn_aids, &aids_content()) {
                    controls.aids_open = !controls.aids_open;
                    if controls.aids_open && low {
                        controls.sound_open = false;
                    }
                }
                if panel_button(
                    ui,
                    controls.sound_open,
                    txt().learn_panel_sound,
                    &sound_content(),
                ) {
                    controls.sound_open = !controls.sound_open;
                    if controls.sound_open && low {
                        controls.aids_open = false;
                    }
                }
            })
        });
    }
    // in a low window the rows keep less (T56.1 with a question of the quiz, T57.1 D2 always: the status bar stays free beside a playing file)
    let min_rows = min_rows_for(ui.ctx().content_rect().height());
    // the open panels may take what the rows and the lines that stay (the warning, the replays, the bar, the question) can spare, no more: when they do
    // not fit, they scroll and the rest keeps its place and the rows their least height (T56.7 review; the rule of `fit_below` for the lines below the
    // rows). The height of the lines that stay is the one of the last frame.
    let lower_id = egui::Id::unique("learn-lower-h");
    let lower_h: f32 = ui.data(|d| d.get_temp(lower_id)).unwrap_or(70.0);
    // M66 (T66.8b): the transport (the warning, the replays, the notes) stands under the text; its height is the one of the last frame
    let transport_id = egui::Id::unique("learn-transport-h");
    let transport_h: f32 = ui.data(|d| d.get_temp(transport_id)).unwrap_or(30.0);
    let above_cap = (ui.available_height()
        - min_rows
        - lower_h
        - transport_h
        - 2.0 * ui.spacing().item_spacing.y
        - SEPARATOR_H)
        .max(0.0);
    if !extra.side {
        egui::ScrollArea::vertical()
            .id_salt("learn-panels")
            .max_height(above_cap)
            .min_scrolled_height(0.0)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                if controls.aids_open {
                    learn_aids_row(ui, controls, blind);
                }
                if controls.sound_open {
                    sound_panel(ui, controls, mon, &mut acts);
                }
            });
    }
    let lower_top = ui.cursor().min.y;
    if controls.keybar {
        key_bar(ui, theme, mon);
    }
    let lower_now = ui.cursor().min.y - lower_top;
    ui.data_mut(|d| d.insert_temp(lower_id, lower_now));
    // the settings of this frame are in force for the rows below
    model.set_config(controls.reveal());
    ui.separator();
    // while the sound is a replay or a pause the text shows what the sound has reached (T49.4)
    let snapshot = channel
        .or_else(|| model.latest_channel())
        .map(|c| model.snapshot_at(c, mon.text_time))
        .filter(|s| !s.rows.is_empty());
    if mon.hide_text && snapshot.is_some() {
        ui.weak(txt().learn_loop_hidden);
        learn_transport(ui, controls, mon, theme, &mut acts);
        return acts;
    }
    let Some(mut snap) = snapshot else {
        ui.weak(txt().no_text);
        learn_transport(ui, controls, mon, theme, &mut acts);
        return acts;
    };
    // the question comes before the callsign: while it is open the callsign stays masked (T56.3, as on the page)
    if let Some(call) = &mon.quiz_hold {
        cw_lang::quiz::mask_call(&mut snap.rows, call);
    }
    // the repeats of an over are counted and stay hidden until "Show all" (T49.14)
    let notes: Vec<cw_lang::repeat::RowNote> = match (controls.repeats, extra.repeats) {
        (true, Some(r)) => r.apply(&mut snap),
        _ => vec![cw_lang::repeat::RowNote::default(); snap.rows.len()],
    };
    // where the callsigns of the rows are from (T49.13); the hint names the country of a hidden callsign, never in the blind mode
    let mut origins = match (controls.origin, extra.cty) {
        (true, Some(cty)) => cw_lang::origin::origins(
            &snap.rows,
            cty,
            cw_lang::origin::Policy {
                unreadable_below: policy.unreadable_below,
                hint: controls.origin_hint && controls.unit != RevealUnit::Blind,
            },
        ),
        _ => vec![Vec::new(); snap.rows.len()],
    };
    for (o, n) in origins.iter_mut().zip(&notes) {
        if n.held {
            o.clear(); // a held repeat gives nothing away, not even a country
        }
    }
    // the lines under the rows (the hand, the trace) get their height first: the area of the rows would take all that is left
    let gap = ui.spacing().item_spacing.y;
    let (show_hand, show_trace) = fit_below(
        ui.available_height() - transport_h,
        mon.hand.is_some().then_some(size * 0.7 * 1.6 + gap),
        mon.trace.is_some().then_some(TRACE_H + gap),
        min_rows,
    );
    let below = if show_hand {
        size * 0.7 * 1.6 + gap
    } else {
        0.0
    } + if show_trace { TRACE_H + gap } else { 0.0 };
    // `End` (T61.3): the field of the rows goes to the newest row and follows it again
    let jump_rows = take_rows_jump(ui.ctx());
    // the question of the quiz lies over the lower edge of the rows (M66, T66.8c): the field keeps its height, and the rows get room
    // under the newest one, as high as the question was in the last frame, so that the newest row stays above it
    let quiz_id = egui::Id::unique("learn-quiz-h");
    let quiz_h: f32 = if mon.quiz.is_some() {
        ui.data(|d| d.get_temp(quiz_id)).unwrap_or(0.0)
    } else {
        0.0
    };
    let rows_out = egui::ScrollArea::vertical()
        .id_salt("learn-rows")
        .max_height((ui.available_height() - below - transport_h).max(min_rows))
        .min_scrolled_height(min_rows)
        .stick_to_bottom(true)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let starts: Vec<f64> = snap.rows.iter().map(|r| r.t_start).collect();
            let marked = rows_marked(&starts, extra.marks);
            for (((row, origin), note), marked) in
                snap.rows.iter().zip(&origins).zip(&notes).zip(&marked)
            {
                row_ui(
                    ui,
                    &learn_spans(&row.raw, policy, txt().glossary),
                    size,
                    theme,
                );
                if *marked {
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(format!("\u{270e} {}", txt().mark_margin_tip))
                                .size(size * 0.7)
                                .color(theme.warn),
                        )
                        .selectable(false),
                    );
                }
                if let Some(n) = note.repeat {
                    let line = if note.held {
                        fill(txt().learn_repeat_held_line, &[&n.to_string()])
                    } else {
                        fill(txt().learn_repeat_line, &[&n.to_string()])
                    };
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(line)
                                .size(size * 0.7)
                                .color(theme.text_faint),
                        )
                        .selectable(false),
                    );
                }
                for o in origin {
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(origin_text(o))
                                .size(size * 0.7)
                                .color(theme.text_faint),
                        )
                        .selectable(false),
                    );
                }
                ui.add_space(size * 0.5);
            }
            ui.add_space(quiz_h);
            if jump_rows {
                ui.scroll_to_cursor_animation(
                    Some(egui::Align::BOTTOM),
                    egui::style::ScrollAnimation::none(),
                );
            }
        });
    if let Some(q) = &mon.quiz {
        let field = rows_out.inner_rect;
        let top = (field.bottom() - quiz_h.max(1.0)).max(field.top());
        let area = egui::Rect::from_min_max(egui::pos2(field.left(), top), field.right_bottom());
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(area)
                .layout(egui::Layout::bottom_up(egui::Align::Min)),
        );
        let used = egui::Frame::new()
            .fill(theme.bg_panel)
            .show(&mut child, |ui| {
                ui.set_width(area.width() - 12.0);
                quiz_panel(ui, q, &mut acts)
            })
            .response
            .rect
            .height();
        ui.data_mut(|d| d.insert_temp(quiz_id, used));
    }
    #[cfg(test)]
    ui.ctx().data_mut(|d| {
        d.insert_temp(egui::Id::unique("learn-rows"), rows_out.inner_rect);
        // how far the field is from its end, points (0: at the end)
        d.insert_temp(
            egui::Id::unique("learn-rows-from-end"),
            rows_out.content_size.y
                - rows_out.inner_rect.height()
                - rows_out.state.clamped_offset().y,
        );
    });
    #[cfg(not(test))]
    let _ = rows_out;
    if let Some(h) = mon.hand.as_ref().filter(|_| show_hand) {
        ui.add(
            egui::Label::new(
                egui::RichText::new(hand_text(h))
                    .size(size * 0.7)
                    .color(theme.text_faint),
            )
            .selectable(false),
        )
        .on_hover_text(txt().learn_hand_tip);
    }
    if let Some(tr) = mon.trace.as_ref().filter(|_| show_trace) {
        if let Some(t) = trace_strip(ui, theme, tr) {
            acts.push(LearnAct::SeekTime(t));
        }
    }
    learn_transport(ui, controls, mon, theme, &mut acts);
    acts
}

/// A window narrower than this (points) gets the tighter first row of the Learn area (the page's `@media (max-width: 860px)`).
const NARROW_W: f32 = 860.0;

/// The room that the separator under the replay rows and the rows' own spacing take, points (kept free when the part above the rows is limited).
const SEPARATOR_H: f32 = 8.0;

/// The height of the trace under the rows, points (the page's `.learn-trace` has the same).
const TRACE_H: f32 = 44.0;

/// The rows keep at least this much height, points (T49.19): in a short window the lines under them give way (the page's `minRowsPx` in `web/learn.js`).
pub const MIN_ROWS_H: f32 = 120.0;

/// A window lower than this (points) lets the lines under the rows take 56 points from them: they keep [`MIN_ROWS_H_LOW`] (the page's
/// `@media (max-height: 639.98px)`).
pub const LOW_H: f32 = 640.0;

/// The least height of the rows in a window lower than [`LOW_H`]: two rows, the newest in view.
pub const MIN_ROWS_H_LOW: f32 = 64.0;

/// The least height of the rows in a window `window_h` points high (the page's `minRowsPx`).
pub fn min_rows_for(window_h: f32) -> f32 {
    if window_h < LOW_H {
        MIN_ROWS_H_LOW
    } else {
        MIN_ROWS_H
    }
}

/// Which of the lines under the rows are drawn in `avail` points of height (T49.19): the hand (`hand`, its height) and the trace (`trace`), so
/// that the rows keep `min_rows` ([`MIN_ROWS_H`] as a rule) and nothing is drawn below the panel. The trace gives way first (it is the larger one), then the hand.
pub fn fit_below(avail: f32, hand: Option<f32>, trace: Option<f32>, min_rows: f32) -> (bool, bool) {
    let h = hand.unwrap_or(0.0);
    let show_trace = trace.is_some_and(|tr| avail - h - tr >= min_rows);
    let show_hand = hand.is_some() && avail - h >= min_rows;
    (show_hand, show_trace)
}

/// The number beside the slider of the delay: the delay in its unit, `∞` in the blind mode (T49.19, as on the page).
pub fn lag_text(c: &LearnControls) -> String {
    if c.unit == RevealUnit::Blind {
        "\u{221e}".to_string()
    } else {
        c.lag.min(c.unit.max_lag()).to_string()
    }
}

/// A number rounded as the page rounds it (`Math.round`: a half goes up), so that both editions write the same digits (T49.19; Rust's `{:.0}`
/// sends a half to the even neighbour).
pub fn round_half_up(x: f64) -> f64 {
    (x + 0.5).floor()
}

/// `x` with one decimal, rounded as the page rounds it (`Math.round(x * 10) / 10`), with the decimal mark of the language of the window.
pub fn one_decimal(x: f64) -> String {
    let s = format!("{:.1}", round_half_up(x * 10.0) / 10.0);
    if crate::strings::lang().decimal_comma() {
        s.replace('.', ",")
    } else {
        s
    }
}

/// A whole number of an `f32` reading, rounded as the page rounds it (see [`round_half_up`]).
fn whole(v: f32) -> String {
    format!("{:.0}", round_half_up(f64::from(v)))
}

/// The line about the hand of the operator (T49.17): the class in a neutral word and the variation of the dots in per cent.
pub fn hand_text(h: &cw_lang::hand::Hand) -> String {
    let pct = format!("{:.0}", round_half_up(h.dot_cv * 100.0));
    match h.class {
        cw_lang::hand::HandClass::Even => fill(txt().learn_hand_even_line, &[&pct]),
        cw_lang::hand::HandClass::Manual => fill(txt().learn_hand_manual_line, &[&pct]),
    }
}

/// The lines of one measure of the trace, `(time, value)`: the line is broken where a reading is missing, as on the page (T67.33f). A reading alone is
/// no line.
fn trace_runs(
    points: &[cw_lang::trace::TracePoint],
    pick: &dyn Fn(&cw_lang::trace::TracePoint) -> Option<f32>,
) -> Vec<Vec<(f64, f32)>> {
    points
        .split(|p| pick(p).is_none())
        .map(|run| run.iter().filter_map(|p| Some((p.t, pick(p)?))).collect())
        .filter(|run: &Vec<(f64, f32)>| run.len() > 1)
        .collect()
}

/// The height in points that the legend of the trace takes at the top of the strip (T67.38p, the page's `LEGEND_H`).
const TRACE_LEGEND_H: f32 = 14.0;

/// How far under the top edge of the strip of the trace a point stands: `share` 0 is the lowest value of the range, 1 the highest one, whose line,
/// `line` points thick, ends under the legend.
fn trace_y(share: f32, height: f32, line: f32) -> f32 {
    let bottom = height - 4.0;
    bottom - share * (bottom - TRACE_LEGEND_H - line / 2.0)
}

/// The trace of speed (thick line) and strength (thin line) of the last over (T49.15), with a legend in words; a click returns the stream time
/// of the point (the replay starts exactly there), the tooltip names the values at the pointer.
fn trace_strip(ui: &mut egui::Ui, theme: &Theme, tr: &cw_lang::trace::Trace) -> Option<f64> {
    let height = TRACE_H;
    let (rect, resp) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), height),
        egui::Sense::click(),
    );
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 3.0, theme.bg_widget);
    painter.rect_stroke(
        rect,
        3.0,
        egui::Stroke::new(1.0, theme.line),
        egui::StrokeKind::Inside,
    );
    let wpm = tr.range(|p| p.wpm, 6.0);
    let snr = tr.range(|p| p.snr_db, 6.0);
    let span = (tr.t1 - tr.t0).max(1e-6);
    let x_of = |t: f64| rect.left() + ((t - tr.t0) / span) as f32 * rect.width();
    let line = |pick: &dyn Fn(&cw_lang::trace::TracePoint) -> Option<f32>,
                range: Option<(f32, f32)>,
                stroke: egui::Stroke| {
        let Some((lo, hi)) = range else { return };
        for run in trace_runs(&tr.points, pick) {
            let pts: Vec<egui::Pos2> = run
                .into_iter()
                .map(|(t, v)| {
                    let y = rect.top() + trace_y((v - lo) / (hi - lo), rect.height(), stroke.width);
                    egui::pos2(x_of(t), y)
                })
                .collect();
            painter.add(egui::Shape::line(pts, stroke));
        }
    };
    line(&|p| p.snr_db, snr, egui::Stroke::new(1.0, theme.text_faint));
    line(&|p| p.wpm, wpm, egui::Stroke::new(2.0, theme.text));
    if let (Some((wl, wh)), Some((sl, sh))) = (wpm, snr) {
        painter.text(
            rect.left_top() + egui::vec2(4.0, 2.0),
            egui::Align2::LEFT_TOP,
            fill(
                txt().learn_trace_legend,
                &[&whole(wl), &whole(wh), &whole(sl), &whole(sh)],
            ),
            egui::FontId::proportional(10.0),
            theme.text_faint,
        );
    }
    // the time axis (M66, T66.8b): a tick and its distance from now along the lower edge
    for back in cw_lang::trace::axis_ticks(span) {
        let x = rect.right() - (back / span) as f32 * rect.width();
        painter.line_segment(
            [
                egui::pos2(x, rect.bottom() - 8.0),
                egui::pos2(x, rect.bottom() - 1.0),
            ],
            egui::Stroke::new(1.0, theme.text_dim),
        );
        painter.text(
            egui::pos2(x - 3.0, rect.bottom() - 2.0),
            egui::Align2::RIGHT_BOTTOM,
            format!("\u{2212}{back:.0} s"),
            egui::FontId::proportional(11.0),
            theme.text_dim,
        );
    }
    let at = |pos: egui::Pos2| tr.time_at(f64::from((pos.x - rect.left()) / rect.width().max(1.0)));
    let resp = if let Some(pos) = resp.hover_pos() {
        let t = at(pos);
        let near = tr
            .points
            .iter()
            .min_by(|a, b| (a.t - t).abs().total_cmp(&(b.t - t).abs()));
        let value = |v: Option<f32>| v.map_or("--".to_string(), whole);
        let text = near.map_or_else(String::new, |p| {
            fill(
                txt().learn_trace_hover,
                &[
                    &format!("{:.0}", round_half_up(p.t - tr.t1)),
                    &value(p.wpm),
                    &value(p.snr_db),
                ],
            )
        });
        resp.on_hover_text(text)
            .on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        resp
    };
    if resp.clicked() {
        return resp.interact_pointer_pos().map(at);
    }
    None
}

/// The question of the quiz (T49.12): the title, the answers as buttons (the keys `1` to `4` do the same), and after an answer the
/// verdict in words (not only in a colour) with the right callsign, which is also drawn as the chosen one. A small panel in the area:
/// it does not stop the sound and `Esc` or the button closes it.
fn quiz_panel(ui: &mut egui::Ui, quiz: &cw_lang::quiz::Quiz, acts: &mut Vec<LearnAct>) {
    ui.group(|ui| {
        ui.horizontal_wrapped(|ui| {
            ui.strong(txt().quiz_title);
            if ui.small_button(txt().quiz_close).clicked() {
                acts.push(LearnAct::QuizClose);
            }
        });
        ui.horizontal_wrapped(|ui| {
            for (i, call) in quiz.question.options.iter().enumerate() {
                let picked =
                    quiz.answer.is_some() && (quiz.answer == Some(i) || quiz.question.correct == i);
                // the wrong choice is struck through, the right one is bold (T56.3, as on the page)
                let mut label = egui::RichText::new(format!("{}  {call}", i + 1)).monospace();
                if quiz.answer.is_some() && quiz.question.correct == i {
                    label = label.strong();
                } else if quiz.answer == Some(i) {
                    label = label.strikethrough();
                }
                let open = quiz.answer.is_none();
                if ui
                    // a framed button, as on the page: a plain label did not look like something to click (UX review 2026-12-16)
                    .add_enabled_ui(open, |ui| ui.add(egui::Button::new(label).selected(picked)))
                    .inner
                    .clicked()
                {
                    acts.push(LearnAct::QuizAnswer(i));
                }
            }
        });
        match quiz.is_correct() {
            Some(true) => {
                ui.strong(txt().quiz_right);
            }
            Some(false) => {
                let chosen = quiz
                    .answer
                    .and_then(|a| quiz.question.options.get(a))
                    .map_or("", String::as_str);
                ui.strong(format!(
                    "{} {}",
                    fill(txt().quiz_chosen, &[chosen]),
                    fill(txt().quiz_wrong, &[quiz.question.correct_call()])
                ));
            }
            None => {}
        }
    });
}

/// What the "Stations" card asks for after a frame (T49.8).
#[derive(Debug, Default, PartialEq)]
pub struct StationsOut {
    /// The channel the learner clicked (the one that reveals its text from now on).
    pub picked: Option<u32>,
    /// The limits after a change of the level or of a manual correction.
    pub limits: Option<cw_lang::station_grade::Limits>,
    /// The new state of the fold of the card after a click on its button (T49.22): `true` = folded.
    pub collapsed: Option<bool>,
}

/// The mark of a light: a shape besides the colour (circle, triangle, square, "?") and the word of the light.
fn grade_mark(g: cw_lang::station_grade::Grade) -> (&'static str, &'static str) {
    use cw_lang::station_grade::Grade;
    match g {
        Grade::Ok => ("\u{25cf}", txt().stations_ok),
        Grade::Borderline => ("\u{25b2}", txt().stations_borderline),
        Grade::Hard => ("\u{25a0}", txt().stations_hard),
        Grade::Unknown => ("?", ""),
    }
}

/// The word of the class of a station (M66, T66.8a): within reach, too fast, too weak, or both; none while the light is grey.
pub fn reach_word(v: &cw_lang::station_grade::Verdict) -> Option<&'static str> {
    use cw_lang::station_grade::{reach, Reach};
    reach(v).map(|r| match r {
        Reach::InReach => txt().stations_reach_ok,
        Reach::TooFast => txt().stations_reach_fast,
        Reach::TooWeak => txt().stations_reach_weak,
        Reach::Both => txt().stations_reach_both,
    })
}

/// The reason of a light as the tooltip says it, e.g. "42 WPM at a limit of 18" (`limits` give the numbers), of the reading that the light stands
/// for: the numbers of the row can already be newer (T67.33a).
pub fn grade_reason(
    st: &cw_lang::station_grade::Station,
    limits: &cw_lang::station_grade::Limits,
) -> String {
    use cw_lang::station_grade::{Grade, Part};
    if st.verdict.grade == Grade::Unknown {
        return txt().stations_why_unknown.to_string();
    }
    let mut why: Vec<String> = Vec::new();
    if st.verdict.tempo != Part::Ok {
        why.push(fill(
            txt().stations_why_tempo,
            &[&whole(st.read_wpm.unwrap_or(0.0)), &whole(limits.max_wpm)],
        ));
    }
    if st.verdict.strength != Part::Ok {
        let limit = if st.verdict.strength == Part::Bad {
            limits.border_snr_db()
        } else {
            limits.min_snr_db
        };
        why.push(fill(
            txt().stations_why_strength,
            &[
                &one_decimal(f64::from(st.read_snr_db.unwrap_or(0.0))),
                &one_decimal(f64::from(limit)),
            ],
        ));
    }
    if why.is_empty() {
        txt().stations_why_ok.to_string()
    } else {
        why.join("; ")
    }
}

/// The "Stations" card in a panel at the top of the Learn area. `collapsed` (T49.22): only the bar with the title and the light of the
/// station that is followed is shown, in a panel that is not resizable (the size of the open card is kept for when it opens again).
pub fn stations_panel(
    ui: &mut egui::Ui,
    stations: &[cw_lang::station_grade::Station],
    limits: cw_lang::station_grade::Limits,
    selected: Option<u32>,
    theme: &Theme,
    collapsed: bool,
) -> StationsOut {
    let mut out = StationsOut::default();
    if collapsed {
        egui::Panel::top("stations-folded").show(ui, |ui| {
            out = show_stations_folded(ui, stations, &limits, selected, theme);
            // the bar and the row under it stand off the line between them, as on the page
            ui.add_space(3.0);
        });
        return out;
    }
    egui::Panel::top("stations")
        .resizable(true)
        .default_size(130.0)
        .show(ui, |ui| {
            out = show_stations(ui, stations, limits, selected, theme);
        });
    out
}

/// The title of the card as the button that folds or unfolds it (T49.22, T56.7 review): `\u{25be} Stations (2)` while the card is open (click folds),
/// `\u{25b8} Stations (2)` while it is folded, like the buttons of the panels; the number of the stations stands where there is a list to choose from.
fn fold_button(ui: &mut egui::Ui, collapsed: bool, count: usize, out: &mut StationsOut) {
    let (mark, tip) = fold_mark(collapsed);
    if ui
        .button(format!(
            "{mark} {}{}",
            txt().stations_title,
            count_text(count)
        ))
        .on_hover_text(format!("{tip}\n{}", txt().stations_tip))
        .clicked()
    {
        out.collapsed = Some(!collapsed);
    }
}

/// ` (n)` after the title of the card when it lists more than one station (the page's `#stations-count`), else nothing.
pub fn count_text(n: usize) -> String {
    if n > 1 {
        format!(" ({n})")
    } else {
        String::new()
    }
}

/// The mark of the fold button and its tooltip for the state of the card (T49.22).
pub fn fold_mark(collapsed: bool) -> (&'static str, &'static str) {
    if collapsed {
        ("\u{25b8}", txt().stations_expand)
    } else {
        ("\u{25be}", txt().stations_collapse)
    }
}

/// The label of a number field in a wrapping row: it goes to the next line together with its field, and does not break itself.
fn label_with_field(ui: &mut egui::Ui, text: &str) {
    /// The width of the field with its unit, points.
    const FIELD_W: f32 = 72.0;
    let font = egui::TextStyle::Body.resolve(ui.style());
    let label = ui
        .painter()
        .layout_no_wrap(text.to_string(), font, egui::Color32::WHITE)
        .size()
        .x;
    let need = label + ui.spacing().item_spacing.x + FIELD_W;
    if ui.available_size_before_wrap().x < need {
        ui.end_row();
    }
    ui.label(text);
}

/// The text of one station on the card: the light (shape and word), the frequency, the speed, the strength and the class of the station in a
/// word. The same line is a row of the open card and the summary of the folded one. Where it does not fit into `room` points it is two lines
/// instead of a break anywhere (B10): what the station is on the first, its numbers on the second, as the page has them.
fn station_job(
    ui: &egui::Ui,
    st: &cw_lang::station_grade::Station,
    theme: &Theme,
    room: f32,
) -> egui::text::LayoutJob {
    use cw_lang::station_grade::Grade;
    let colour = match st.grade {
        Grade::Ok => theme.ok,
        Grade::Borderline => theme.warn,
        Grade::Hard => theme.error,
        Grade::Unknown => theme.text_faint,
    };
    let (shape, word) = grade_mark(st.grade);
    let font = egui::TextStyle::Monospace.resolve(ui.style());
    let fmt = |c: egui::Color32| egui::TextFormat {
        font_id: font.clone(),
        color: c,
        ..Default::default()
    };
    let unit = if crate::textpanel::is_radio_freq(st.freq_hz) {
        "kHz"
    } else {
        "Hz"
    };
    let freq = crate::textpanel::freq_cell(st.freq_hz);
    let wpm = st.wpm.map_or("--".to_string(), whole);
    // one decimal, as the threshold of the strength (T49.19): a whole number could read 12 dB under a threshold of 11.7
    let snr = st
        .snr_db
        .map_or("--".to_string(), |v| one_decimal(f64::from(v)));
    // M66 (T66.8a): the class of the station in a word; it is whole on its line (`слишком быстрая` does not break in the middle, T66.10)
    let reach = reach_word(&st.verdict).map(|r| format!("  {}", r.replace(' ', "\u{a0}")));
    let mut line = egui::text::LayoutJob::default();
    line.append(&format!("{shape} {word:<10}"), 0.0, fmt(colour));
    line.append(
        &format!("{freq:>9} {unit}  {wpm:>3} WPM  {snr:>5} dB"),
        0.0,
        fmt(theme.text),
    );
    if let Some(r) = &reach {
        line.append(r, 0.0, fmt(theme.text_dim));
    }
    if ui.painter().layout_job(line.clone()).size().x <= room {
        return line;
    }
    let mut two = egui::text::LayoutJob::default();
    two.append(&format!("{shape} {word}"), 0.0, fmt(colour));
    if let Some(r) = &reach {
        two.append(r, 0.0, fmt(theme.text_dim));
    }
    two.append(
        &format!("\n{} {unit}  {wpm} WPM  {snr} dB", freq.trim_start()),
        0.0,
        fmt(theme.text),
    );
    two
}

/// The folded "Stations" card (T49.22): one bar with the fold button, the title and the light of the station that is followed (shape, colour and
/// word, as its row), so that the information is not lost; the rows are gone and the text rows below get the room.
pub fn show_stations_folded(
    ui: &mut egui::Ui,
    stations: &[cw_lang::station_grade::Station],
    limits: &cw_lang::station_grade::Limits,
    selected: Option<u32>,
    theme: &Theme,
) -> StationsOut {
    let mut out = StationsOut::default();
    // one row, not a wrapping one: a wrapping row puts the text below the middle of the button, on the line under the bar (B10)
    ui.horizontal(|ui| {
        fold_button(ui, true, stations.len(), &mut out);
        ui.separator();
        match stations.iter().find(|st| Some(st.channel) == selected) {
            Some(st) => {
                let job = station_job(ui, st, theme, ui.available_width());
                // a click on the bar opens the card, as the title does
                let r = ui
                    .add(egui::Label::new(job).wrap().sense(egui::Sense::click()))
                    .on_hover_text(format!(
                        "{}\n{}",
                        grade_reason(st, limits),
                        txt().stations_tip
                    ))
                    .on_hover_cursor(egui::CursorIcon::PointingHand);
                if r.clicked() {
                    out.collapsed = Some(false);
                }
            }
            none => {
                let text = match none {
                    None if stations.is_empty() => txt().stations_none,
                    _ => txt().stations_no_pick,
                };
                // in the side column a long translation takes two lines; one line made the column wider than the window (T67.51)
                ui.add(egui::Label::new(egui::RichText::new(text).weak()).wrap());
            }
        }
    });
    out
}

/// The "Stations" card (T49.8): the open channels with frequency, speed, strength and a light that says whether the station suits the
/// level of the learner (a word and a shape besides the colour; the reason in the tooltip), and the level with its two corrections. Never
/// the text of a station. A click on a row picks that channel for the learning view.
pub fn show_stations(
    ui: &mut egui::Ui,
    stations: &[cw_lang::station_grade::Station],
    limits: cw_lang::station_grade::Limits,
    selected: Option<u32>,
    theme: &Theme,
) -> StationsOut {
    use cw_lang::station_grade::Level;
    let mut out = StationsOut::default();
    let mut lim = limits;
    ui.horizontal_wrapped(|ui| {
        fold_button(ui, false, stations.len(), &mut out);
        ui.separator();
        ui.label(txt().stations_level)
            .on_hover_text(txt().stations_levels_tip);
        for (level, name) in [
            (Level::Beginner, txt().stations_level_beginner),
            (Level::Intermediate, txt().stations_level_intermediate),
            (Level::Advanced, txt().stations_level_advanced),
        ] {
            if ui
                .selectable_label(lim.level() == Some(level), name)
                .on_hover_text(txt().stations_levels_tip)
                .clicked()
            {
                lim = cw_lang::station_grade::Limits::of_level(level);
            }
        }
        label_with_field(ui, txt().stations_max_wpm);
        ui.add(
            egui::DragValue::new(&mut lim.max_wpm)
                .range(
                    cw_lang::station_grade::MAX_WPM_RANGE.0
                        ..=cw_lang::station_grade::MAX_WPM_RANGE.1,
                )
                .speed(0.2)
                .fixed_decimals(0)
                .suffix(" WPM"),
        )
        .on_hover_text(txt().stations_levels_tip);
        label_with_field(ui, txt().stations_min_snr);
        ui.add(
            egui::DragValue::new(&mut lim.min_snr_db)
                .range(
                    cw_lang::station_grade::MIN_SNR_RANGE.0
                        ..=cw_lang::station_grade::MIN_SNR_RANGE.1,
                )
                .speed(0.1)
                // the decimal mark of the language (T49.19), as the reason of a light writes the threshold
                .custom_formatter(|v, _| one_decimal(v))
                .custom_parser(crate::settings_ui::parse_decimal)
                .suffix(" dB"),
        )
        .on_hover_text(txt().stations_levels_tip);
    });
    if lim != limits {
        out.limits = Some(lim);
    }
    ui.separator();
    if stations.is_empty() {
        ui.weak(txt().stations_none);
        return out;
    }
    egui::ScrollArea::vertical()
        .id_salt("stations-rows")
        .auto_shrink([false, true])
        .show(ui, |ui| {
            let room = ui.available_width() - 2.0 * ui.spacing().button_padding.x;
            for st in stations {
                let job = station_job(ui, st, theme, room);
                let r = ui
                    .selectable_label(selected == Some(st.channel), job)
                    .on_hover_text(format!(
                        "{}\n{}",
                        grade_reason(st, &limits),
                        txt().stations_tip
                    ))
                    .on_hover_cursor(egui::CursorIcon::PointingHand);
                if r.clicked() {
                    out.picked = Some(st.channel);
                }
            }
        });
    out
}

/// The dots-and-dashes bar (T49.6): the key-down stretches of the last [`cw_lang::keybar::DEFAULT_WIDTH_S`] seconds as filled bars of their real
/// length on a dark strip, the newest at the right edge. Drawn from the key mask, so it names no letter.
fn key_bar(ui: &mut egui::Ui, theme: &Theme, mon: &MonitorUi) {
    let height = 18.0;
    let (rect, resp) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), height),
        egui::Sense::hover(),
    );
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 3.0, theme.bg_widget);
    painter.rect_stroke(
        rect,
        3.0,
        egui::Stroke::new(1.0, theme.line),
        egui::StrokeKind::Inside,
    );
    let per_s = rect.width() / cw_lang::keybar::DEFAULT_WIDTH_S as f32;
    for r in &mon.bar {
        let x0 = rect.left() + r.from as f32 * per_s;
        // a dot is at least a few pixels wide, so that it stays visible at 40 WPM
        let x1 = (rect.left() + r.to as f32 * per_s)
            .max(x0 + 3.0)
            .min(rect.right());
        let bar = egui::Rect::from_min_max(
            egui::pos2(x0, rect.top() + 4.0),
            egui::pos2(x1, rect.bottom() - 4.0),
        );
        painter.rect_filled(bar, 2.0, theme.text);
    }
    resp.on_hover_text(txt().learn_keybar_tip);
}

/// One row of the area (T49.3, T49.7): text that is only dots and words is one label that wraps; a word with an explanation is a label of its
/// own, underlined thinly, with the explanation as its tooltip (the glossary is shown for revealed text only).
fn row_ui(ui: &mut egui::Ui, spans: &[Span], size: f32, theme: &Theme) {
    if spans.iter().all(|s| s.hover.is_none()) {
        let job = layout_job(spans, size, theme);
        ui.add(egui::Label::new(job).wrap().selectable(false));
        return;
    }
    let segs =
        crate::textpanel::without_row_start_spaces(crate::textpanel::segments_marked(spans, false));
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        for seg in &segs {
            match seg {
                Segment::Hovered(s) => {
                    let mut job = layout_job(std::slice::from_ref(s), size, theme);
                    for sec in &mut job.sections {
                        sec.format.underline = egui::Stroke::new(1.0, theme.text_faint);
                    }
                    let r = ui.add(egui::Label::new(job).selectable(false));
                    if let Some(h) = &s.hover {
                        r.on_hover_text(h.as_str())
                            .on_hover_cursor(egui::CursorIcon::Help);
                    }
                }
                Segment::Job(v) | Segment::Call(_, v) => {
                    ui.add(egui::Label::new(layout_job(v, size, theme)).selectable(false));
                }
            }
        }
    });
}

/// The step of the own tone for the arrow keys, Hz (T49.19: the page's field steps the same).
pub const TONE_STEP_HZ: f64 = 10.0;

/// Starts a new line of a wrapped row when the widgets with these texts (buttons, labels; `extra` points for a box with no text) would not fit on
/// what is left of the line, so that a group (the speeds of a replay) wraps as one, as the inline group of the page does (T49.19).
fn keep_together(ui: &mut egui::Ui, texts: &[&str], extra: f32) {
    let font = egui::TextStyle::Button.resolve(ui.style());
    let pad = 2.0 * ui.spacing().button_padding.x + ui.spacing().item_spacing.x;
    let need: f32 = texts
        .iter()
        .map(|t| {
            ui.painter()
                .layout_no_wrap((*t).to_string(), font.clone(), egui::Color32::WHITE)
                .size()
                .x
                + pad
        })
        .sum::<f32>()
        + extra;
    if ui.available_size_before_wrap().x < need {
        ui.end_row();
    }
}

/// The panel "Sound" (T49.4, T56.7): how the sound is heard (volume, output, own tone) and Farnsworth. The switch "Listen" and the warning about the
/// feedback are not in it: the switch starts the replay row (the replays are silent without it) and the warning stays while listening is on.
fn sound_panel(
    ui: &mut egui::Ui,
    controls: &mut LearnControls,
    mon: &MonitorUi,
    acts: &mut Vec<LearnAct>,
) {
    row_margin().show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            if !mon.available {
                ui.disable();
            }
            // the label stands before its slider and the output list is a group of its own (T56.7 review)
            ui.label(txt().learn_volume);
            ui.add(egui::Slider::new(&mut controls.volume, 0.0..=1.0).show_value(false));
            ui.separator();
            let shown = mon.device.as_deref().unwrap_or(txt().device_default);
            egui::ComboBox::from_id_salt("monitor-device")
                .selected_text(shown)
                .truncate()
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_label(mon.device.is_none(), txt().device_default)
                        .clicked()
                    {
                        acts.push(LearnAct::Device(None));
                    }
                    for name in &mon.devices {
                        let on = mon.device.as_deref() == Some(name.as_str());
                        if ui.selectable_label(on, name).clicked() {
                            acts.push(LearnAct::Device(Some(name.clone())));
                        }
                    }
                })
                .response
                .on_hover_text(txt().learn_output);
            ui.separator();
            // the own tone (T49.10): the station is played at this tone whatever it sends; the arrows step it by 10 Hz, as on the page
            ui.checkbox(&mut controls.tone_on, txt().learn_tone)
                .on_hover_text(txt().learn_tone_tip);
            if controls.tone_on {
                let step = crate::topbar::arrow_step_hz(ui, TONE_STEP_HZ);
                controls.tone_hz += step as f32;
            }
            ui.add_enabled(
                controls.tone_on,
                egui::DragValue::new(&mut controls.tone_hz)
                    .range(
                        cw_stretch::shift::MIN_TARGET_HZ as f32
                            ..=cw_stretch::shift::MAX_TARGET_HZ as f32,
                    )
                    .speed(1.0)
                    .max_decimals(0)
                    .suffix(" Hz"),
            )
            .on_hover_text(txt().learn_tone_tip);
            ui.separator();
            // Farnsworth (T49.20): the gaps between the characters and the words are made longer, the characters are not
            keep_together(
                ui,
                &[
                    txt().learn_farns,
                    "1\u{d7}",
                    "1.5\u{d7}",
                    "2\u{d7}",
                    "3\u{d7}",
                ],
                30.0,
            );
            ui.label(txt().learn_farns)
                .on_hover_text(txt().learn_farns_tip);
            for x in cw_stretch::farnsworth::FACTORS {
                let on = (f64::from(mon.farns) - x).abs() < 0.01;
                let name = if (x - x.round()).abs() < 1e-9 {
                    format!("{}\u{d7}", x as u32)
                } else {
                    format!("{x:.1}\u{d7}")
                };
                if ui
                    .add_enabled(!controls.auto, egui::Button::selectable(on, name))
                    .on_hover_text(txt().learn_farns_tip)
                    .clicked()
                {
                    acts.push(LearnAct::Farns(x as f32));
                }
            }
        })
    });
}

/// The row of the replay (T49.4, T56.7): the switch "Listen", the replays, the loop, pause, live, how far behind, the speed with the automatic pace. Always shown.
fn replay_row(
    ui: &mut egui::Ui,
    controls: &mut LearnControls,
    mon: &MonitorUi,
    acts: &mut Vec<LearnAct>,
) {
    row_margin().show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            // the switch that makes the replays audible stands with them, whether the panel "Sound" is open or not (T56.7 review); it can be
            // set before Start (the monitor reads it when it starts), only a file has nothing to switch (T56.6)
            ui.add_enabled(
                !mon.file_run,
                egui::Checkbox::new(&mut controls.monitor, txt().learn_monitor),
            )
            .on_hover_text(txt().learn_monitor_tip);
            if !mon.available {
                ui.disable();
            }
            ui.separator();
            for secs in [5u32, 10, 20] {
                if ui
                    .button(format!("« {secs} s"))
                    .on_hover_text(format!(
                        "{}\n{}",
                        fill(txt().learn_replay_tip, &[&secs.to_string()]),
                        txt().sc_learn_replay
                    ))
                    .clicked()
                {
                    acts.push(LearnAct::Replay(f64::from(secs)));
                }
            }
            if ui
                .button(txt().learn_replay_word)
                .on_hover_text(txt().sc_learn_word)
                .clicked()
            {
                acts.push(LearnAct::Word);
            }
            // the loop plays the fragment the buttons on its left chose (T49.11); a framed button like its neighbours, lit while it plays
            if ui
                .add(egui::Button::new(txt().learn_loop).selected(mon.view.looping))
                .on_hover_text(txt().learn_loop_tip)
                .clicked()
            {
                acts.push(LearnAct::Loop);
            }
            ui.separator();
            let paused = mon.view.mode == cw_audio::monitor::Mode::Paused;
            let label = if paused {
                txt().learn_resume
            } else {
                txt().learn_pause
            };
            if ui
                .button(label)
                .on_hover_text(txt().sc_learn_pause)
                .clicked()
            {
                acts.push(LearnAct::Pause);
            }
            let behind = mon.view.mode != cw_audio::monitor::Mode::Live;
            if ui
                .add_enabled(behind, egui::Button::new(txt().learn_live))
                .on_hover_text(txt().sc_learn_live)
                .clicked()
            {
                acts.push(LearnAct::Live);
            }
            // "\u{2212}0 s" says nothing (T56.6)
            if mon.available && behind && round_half_up(mon.view.lag_s) >= 1.0 {
                let secs = format!("{:.0}", round_half_up(mon.view.lag_s));
                ui.label(format!("\u{2212}{secs} s"))
                    .on_hover_text(fill(txt().learn_behind_tip, &[&secs]));
            }
            ui.separator();
            // the speeds wrap as one group; the box of the automatic pace is about 30 points besides its text
            keep_together(
                ui,
                &[
                    txt().learn_speed,
                    "100 %",
                    "75 %",
                    "50 %",
                    "35 %",
                    txt().learn_auto,
                ],
                30.0,
            );
            ui.label(txt().learn_speed)
                .on_hover_text(txt().learn_speed_tip);
            let speed_tip = format!("{}\n{}", txt().learn_speed_tip, txt().sc_learn_speed);
            for x in cw_audio::monitor::SPEEDS {
                let pct = (x * 100.0).round() as u32;
                let on = (mon.speed - x).abs() < 0.01;
                if ui
                    .add_enabled(
                        !controls.auto,
                        egui::Button::selectable(on, format!("{pct} %")),
                    )
                    .on_hover_text(speed_tip.as_str())
                    .clicked()
                {
                    acts.push(LearnAct::Speed(x));
                }
            }
            ui.checkbox(&mut controls.auto, txt().learn_auto)
                .on_hover_text(txt().learn_auto_tip);
            if controls.auto {
                ui.weak(format!("{} %", (mon.view.speed * 100.0).round() as u32));
            }
            if let Some(e) = &mon.view.error {
                ui.colored_label(
                    ui.visuals().error_fg_color,
                    fill(txt().learn_monitor_error, &[e]),
                );
            }
        })
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_trace_is_broken_where_the_reading_is_missing() {
        // T67.33f, as `web/trace.js`
        let point = |t: f64, wpm: Option<f32>| cw_lang::trace::TracePoint {
            t,
            wpm,
            snr_db: Some(20.0),
        };
        let points = [
            point(0.0, Some(18.0)),
            point(0.5, Some(18.0)),
            point(1.0, None),
            point(1.5, None),
            point(2.0, Some(36.0)),
            point(2.5, Some(35.0)),
        ];
        let first = vec![(0.0, 18.0), (0.5, 18.0)];
        assert_eq!(
            trace_runs(&points, &|p| p.wpm),
            [first, vec![(2.0, 36.0), (2.5, 35.0)]]
        );
        assert_eq!(trace_runs(&points, &|p| p.snr_db).len(), 1);
        // one reading alone draws no line, and no reading draws nothing
        assert!(trace_runs(&points[1..3], &|p| p.wpm).is_empty());
        assert!(trace_runs(&[], &|p| p.wpm).is_empty());
    }

    #[test]
    fn the_lines_of_the_trace_stay_under_its_legend() {
        // the legend: 10 points high, 2 points under the top edge
        for line in [1.0_f32, 2.0] {
            let top = trace_y(1.0, TRACE_H, line);
            assert!(top - line / 2.0 >= 12.0, "{line}: {top}");
            assert!((trace_y(0.0, TRACE_H, line) - (TRACE_H - 4.0)).abs() < 1e-4);
            // a readable part of the strip is left for them
            assert!(trace_y(0.0, TRACE_H, line) - top >= TRACE_H / 3.0);
        }
    }

    #[test]
    fn a_mark_shows_in_the_rows_it_covers_and_in_no_other() {
        // T59.5: rows from 10, 40 and 80 s; a mark at 45 covers 30..45, so the row from 40 (and the one from 10 only if it lasts into
        // the 15 s: it ends at 40, which is after 30)
        let starts = [10.0, 40.0, 80.0];
        assert_eq!(rows_marked(&starts, &[]), vec![false, false, false]);
        assert_eq!(rows_marked(&starts, &[45.0]), vec![true, true, false]);
        assert_eq!(rows_marked(&starts, &[100.0]), vec![false, false, true]);
        assert_eq!(rows_marked(&starts, &[5.0]), vec![false, false, false]);
    }

    fn item(text: &str, confidence: f32, revealed: bool) -> LearnItem {
        LearnItem {
            text: text.into(),
            confidence,
            alt: None,
            revealed,
        }
    }

    /// The reason of a light (T49.8): the measures beyond the limit with their numbers, the lower bound of yellow for a red strength.
    #[test]
    fn the_reason_of_a_light_names_the_measure_and_its_limit() {
        use cw_lang::station_grade::{assess, Limits, Station};
        let lim = Limits::default();
        let st = |wpm: Option<f32>, snr: Option<f32>| Station {
            channel: 1,
            freq_hz: 600.0,
            wpm,
            snr_db: snr,
            grade: assess(&lim, wpm, snr).grade,
            verdict: assess(&lim, wpm, snr),
            read_wpm: wpm,
            read_snr_db: snr,
        };
        crate::strings::with_lang(crate::strings::Lang::En, || {
            assert_eq!(
                grade_reason(&st(Some(42.0), Some(30.0)), &lim),
                "42 WPM at a limit of 18"
            );
            assert_eq!(
                grade_reason(&st(Some(10.0), Some(9.5)), &lim),
                "strength 9.5 dB at a threshold of 10.8 dB"
            );
            assert_eq!(
                grade_reason(&st(Some(10.0), Some(30.0)), &lim),
                txt().stations_why_ok
            );
            assert_eq!(
                grade_reason(&st(None, Some(30.0)), &lim),
                txt().stations_why_unknown
            );
            // the light and its reason wait for three statuses: the reason has the number of its own reading, not the newest one (T67.33a)
            let waits = Station {
                snr_db: Some(25.0),
                ..st(Some(10.0), Some(9.5))
            };
            assert_eq!(
                grade_reason(&waits, &lim),
                "strength 9.5 dB at a threshold of 10.8 dB"
            );
        });
    }

    #[test]
    fn a_revealed_term_has_its_explanation_and_hidden_text_has_none() {
        let glossary = "QTH|location\nCQ|call to all";
        let word = |text: &str, revealed: bool| -> Vec<LearnItem> {
            text.chars()
                .map(|c| item(&c.to_string(), 0.9, revealed))
                .collect()
        };
        let mut items = word("CQ", true);
        items.push(item(" ", 1.0, true));
        items.extend(word("QTH", true));
        items.push(item(" ", 1.0, true));
        items.extend(word("QTH", false)); // the same word, still hidden
        let spans = learn_spans(&items, &Policy::default(), glossary);
        let tips: Vec<(String, Option<String>)> = spans
            .iter()
            .map(|s| (s.text.clone(), s.hover.clone()))
            .filter(|(t, _)| !t.trim().is_empty())
            .collect();
        assert_eq!(
            tips,
            vec![
                ("CQ".to_string(), Some("CQ: call to all".to_string())),
                ("QTH".to_string(), Some("QTH: location".to_string())),
                ("•••".to_string(), None),
            ]
        );
        // the text is the same with and without the glossary
        let plain: String = learn_spans(&items, &Policy::default(), "")
            .iter()
            .map(|s| s.text.as_str())
            .collect();
        assert_eq!(
            spans.iter().map(|s| s.text.as_str()).collect::<String>(),
            plain
        );
        // a doubtful letter shown as `?` leaves the word without an explanation
        let mut doubtful = word("QTH", true);
        doubtful[1].confidence = 0.05;
        let policy = Policy {
            unreadable_below: Some(0.3),
            ..Policy::default()
        };
        assert!(learn_spans(&doubtful, &policy, glossary)
            .iter()
            .all(|s| s.hover.is_none()));
    }

    /// The line under a callsign (T49.13): all five parts in the language of the window, and the hint with the country alone.
    #[test]
    fn the_line_where_from_names_the_parts_and_the_hint_only_the_country() {
        let o = cw_lang::origin::Origin {
            from: 0,
            to: 6,
            call: "SP9ABC".into(),
            country: "Poland".into(),
            cq_zone: 15,
            prefix: "SP9".into(),
            suffix: "ABC".into(),
            hint: false,
        };
        crate::strings::with_lang(crate::strings::Lang::En, || {
            assert_eq!(
                origin_text(&o),
                "SP9ABC: Poland \u{b7} CQ zone 15 \u{b7} prefix SP9 + suffix ABC"
            );
            let hint = cw_lang::origin::Origin {
                call: String::new(),
                hint: true,
                ..o.clone()
            };
            assert_eq!(origin_text(&hint), "Country: Poland");
        });
        crate::strings::with_lang(crate::strings::Lang::Pl, || {
            assert!(origin_text(&o).contains("strefa CQ 15"));
        });
    }

    /// The line about the hand (T49.17): a neutral word for each class and the variation of the dots in per cent, in the language of the window,
    /// and the line shows no text of the station.
    #[test]
    fn the_line_about_the_hand_names_the_class_and_the_variation() {
        let even = cw_lang::hand::Hand {
            class: cw_lang::hand::HandClass::Even,
            dot_cv: 0.0412,
            dots: 30,
        };
        let manual = cw_lang::hand::Hand {
            class: cw_lang::hand::HandClass::Manual,
            dot_cv: 0.1849,
            dots: 30,
        };
        crate::strings::with_lang(crate::strings::Lang::En, || {
            assert_eq!(
                hand_text(&even),
                "Operator's hand: even \u{b7} dot variation 4 %"
            );
            assert_eq!(
                hand_text(&manual),
                "Operator's hand: manual \u{b7} dot variation 18 %"
            );
        });
        crate::strings::with_lang(crate::strings::Lang::Pl, || {
            assert_eq!(
                hand_text(&manual),
                "R\u{119}ka operatora: r\u{119}czna \u{b7} zmienno\u{15b}\u{107} kropek 18 %"
            );
        });
    }

    /// T49.19: the number beside the delay, the room of the rows and the rounding the page shares.
    #[test]
    fn the_delay_says_infinity_in_the_blind_mode() {
        let mut c = LearnControls {
            unit: RevealUnit::Words,
            lag: 2,
            mask: true,
            monitor: false,
            volume: 0.5,
            tone_on: true,
            tone_hz: 600.0,
            keybar: true,
            quiz: false,
            origin: true,
            origin_hint: false,
            repeats: true,
            trace: true,
            hand: true,
            auto: false,
            sound_open: false,
            aids_open: false,
        };
        assert_eq!(lag_text(&c), "2");
        c.unit = RevealUnit::Blind;
        assert_eq!(lag_text(&c), "\u{221e}");
    }

    /// T56.7: the panels "Sound" and "Hints" are folded by default, their marks differ for the two states (the same vectors as
    /// `tools/web/test-learn.mjs`).
    #[test]
    fn the_panels_are_folded_by_default_and_their_marks_follow_the_state() {
        assert_eq!(
            LEARN_LOW_H, 720.0,
            "the limit of docs/QUESTIONS.md, 2026-12-15"
        );
        assert_eq!(panel_mark(false).0, "\u{25b8}");
        assert_eq!(panel_mark(true).0, "\u{25be}");
        assert_ne!(panel_mark(false).1, panel_mark(true).1);
        let d = crate::settings::Settings::default();
        assert!(!d.learn_sound_open && !d.learn_aids_open);
        assert!(d.learn_stations_collapsed, "the card of the stations too");
    }

    #[test]
    fn in_a_short_window_the_trace_gives_way_first_then_the_hand() {
        let (hand, trace) = (Some(20.0), Some(48.0));
        assert_eq!(fit_below(400.0, hand, trace, MIN_ROWS_H), (true, true));
        // room for the rows and the hand only
        assert_eq!(fit_below(150.0, hand, trace, MIN_ROWS_H), (true, false));
        // room for the rows alone
        assert_eq!(fit_below(100.0, hand, trace, MIN_ROWS_H), (false, false));
        // nothing to show is never shown
        assert_eq!(fit_below(400.0, None, None, MIN_ROWS_H), (false, false));
        assert_eq!(fit_below(200.0, None, trace, MIN_ROWS_H), (false, true));
        // a question of the quiz in a low window leaves the rows two rows: the hand fits where it did not (T56.1, as on the page)
        assert_eq!(fit_below(110.0, hand, trace, MIN_ROWS_H), (false, false));
        assert_eq!(fit_below(110.0, hand, trace, MIN_ROWS_H_LOW), (true, false));
    }

    #[test]
    fn a_window_lower_than_640_lets_the_rows_shrink_to_64() {
        assert_eq!(min_rows_for(600.0), 64.0);
        assert_eq!(min_rows_for(639.9), 64.0);
        assert_eq!(min_rows_for(640.0), 120.0);
        assert_eq!(min_rows_for(900.0), 120.0);
    }

    #[test]
    fn numbers_are_rounded_as_the_page_rounds_them() {
        // `Math.round`: a half goes up (Rust's `{:.0}` would write 2 and 0)
        assert_eq!(round_half_up(2.5), 3.0);
        assert_eq!(round_half_up(0.5), 1.0);
        assert_eq!(round_half_up(-2.5), -2.0);
        crate::strings::with_lang(crate::strings::Lang::En, || {
            assert_eq!(one_decimal(10.25), "10.3");
            assert_eq!(one_decimal(31.0), "31.0");
        });
        crate::strings::with_lang(crate::strings::Lang::Pl, || {
            assert_eq!(one_decimal(11.7), "11,7");
        });
    }

    #[test]
    fn every_language_explains_every_term() {
        for lang in crate::strings::Lang::ALL {
            let table = lang.strings().glossary;
            for term in cw_lang::glossary::TERMS {
                let d = cw_lang::glossary::describe(table, term);
                assert!(
                    d.is_some_and(|d| !d.is_empty()),
                    "{}: no text for {term}",
                    lang.code()
                );
            }
            assert_eq!(
                table.lines().count(),
                cw_lang::glossary::TERMS.len(),
                "{}: a line too many or too few",
                lang.code()
            );
        }
    }

    #[test]
    fn hidden_letters_are_dots_spaces_stay_and_revealed_ones_keep_their_marks() {
        let items = [
            item("C", 0.95, true),
            item("Q", 0.1, true), // below the "?" threshold of the policy
            item(" ", 1.0, true),
            item("D", 0.9, false),
            item("E", 0.9, false),
            item(" ", 1.0, false),
            item("K", 0.9, false),
        ];
        let spans = learn_spans(&items, &Policy::default(), "");
        let text: String = spans.iter().map(|s| s.text.as_str()).collect();
        assert_eq!(text, "C? •• •");
        // the dots are grey and the revealed `?` is a doubtful character
        assert!(spans.last().is_some_and(|s| s.low_confidence));
        // no text at all
        assert!(learn_spans(&[], &Policy::default(), "").is_empty());
    }

    /// T67.46c, B8: a file has no sound of the monitor, and the program warns of it only while the mask hides text that cannot be heard.
    #[test]
    fn a_file_is_warned_of_only_while_the_mask_hides_its_text() {
        let dir = cw_testkit::temp_dir().join(format!("cw-app-learn-mask-{}", std::process::id()));
        let app = CwApp::with_settings(Default::default(), dir.join("settings.json"));
        let mon = MonitorUi {
            available: false,
            file_run: true,
            view: View::default(),
            devices: Vec::new(),
            device: None,
            text_time: None,
            hide_text: false,
            speed: 1.0,
            farns: 1.0,
            quiz: None,
            quiz_hold: None,
            bar: Vec::new(),
            trace: None,
            hand: None,
        };
        for (mask, repeats) in [(true, true), (true, false), (false, true)] {
            let mut controls = LearnControls {
                mask,
                repeats,
                ..app.learn_controls()
            };
            let ctx = egui::Context::default();
            crate::glyphs::install(&ctx);
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                learn_transport(ui, &mut controls, &mon, &Theme::dark(), &mut Vec::new());
            });
            out.textures_delta.clear();
            let said = |text: &str| {
                out.shapes.iter().any(|c| match &c.shape {
                    egui::Shape::Text(t) => t.galley.text().contains(text),
                    _ => false,
                })
            };
            assert_eq!(said(txt().learn_file_nosound), mask);
            // the aid that hides repeats without the mask too is named while it is on (T67.50a)
            let more = fill(
                txt().learn_file_nosound_repeats,
                &[txt().learn_repeats, txt().learn_show_all],
            );
            assert_eq!(said(&more), mask && repeats);
        }
    }

    /// T67.46c, B10: a station that does not fit into one line of the card is two lines, what it is and its numbers, and nothing breaks
    /// anywhere else; where there is room it is one line.
    #[test]
    fn a_station_in_a_narrow_card_is_two_even_lines() {
        use cw_lang::station_grade::{assess, Limits, Station};
        let lim = Limits::default();
        for lang in crate::strings::Lang::ALL {
            for (wpm, snr) in [
                (15.0_f32, 25.0_f32),
                (20.0, 32.0),
                (42.0, 25.0),
                (15.0, 9.5),
            ] {
                let verdict = assess(&lim, Some(wpm), Some(snr));
                let st = Station {
                    channel: 1,
                    freq_hz: 600.0,
                    wpm: Some(wpm),
                    snr_db: Some(snr),
                    grade: verdict.grade,
                    verdict,
                    read_wpm: Some(wpm),
                    read_snr_db: Some(snr),
                };
                crate::strings::with_lang(lang, || {
                    let ctx = egui::Context::default();
                    crate::glyphs::install(&ctx);
                    let rows = |room: f32| -> Vec<String> {
                        let mut got = Vec::new();
                        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                            let mut job = station_job(ui, &st, &Theme::dark(), room);
                            job.wrap.max_width = room;
                            let g = ui.painter().layout_job(job);
                            got = g.rows.iter().map(|r| r.text()).collect();
                        });
                        out.textures_delta.clear();
                        got
                    };
                    let narrow = rows(290.0);
                    assert_eq!(narrow.len(), 2, "{lang:?} {wpm} WPM: {narrow:?}");
                    assert!(narrow[1].starts_with("600 Hz"), "{lang:?}: {narrow:?}");
                    assert_eq!(rows(900.0).len(), 1, "{lang:?}");
                });
            }
        }
    }

    /// T49.22: the fold button of the "Stations" card: a click on it asks to fold the open card and to unfold the folded one; the folded bar
    /// shows the station that is followed (its row is the same line); the mark and the tooltip say where a click goes.
    #[test]
    fn the_stations_card_folds_and_unfolds_with_its_button() {
        use cw_lang::station_grade::{assess, Limits, Station};
        let lim = Limits::default();
        let stations = vec![Station {
            channel: 7,
            freq_hz: 700.0,
            wpm: Some(15.0),
            snr_db: Some(25.0),
            grade: assess(&lim, Some(15.0), Some(25.0)).grade,
            verdict: assess(&lim, Some(15.0), Some(25.0)),
            read_wpm: Some(15.0),
            read_snr_db: Some(25.0),
        }];
        crate::strings::with_lang(crate::strings::Lang::En, || {
            assert_eq!(fold_mark(false), ("\u{25be}", "Collapse the Stations card"));
            assert_eq!(fold_mark(true), ("\u{25b8}", "Expand the Stations card"));
            let theme = Theme::dark();
            for folded in [false, true] {
                let ctx = egui::Context::default();
                crate::glyphs::install(&ctx);
                let frame = |events: Vec<egui::Event>| {
                    let mut got = StationsOut::default();
                    let mut out = ctx.run_ui(
                        egui::RawInput {
                            screen_rect: Some(egui::Rect::from_min_size(
                                egui::Pos2::ZERO,
                                egui::vec2(1100.0, 700.0),
                            )),
                            events,
                            ..Default::default()
                        },
                        |ui| {
                            got = stations_panel(ui, &stations, lim, Some(7), &theme, folded);
                        },
                    );
                    out.textures_delta.clear();
                    got
                };
                // the fold button is the first widget of the bar, at its top left
                let at = egui::pos2(16.0, 14.0);
                let button = |pressed| egui::Event::PointerButton {
                    pos: at,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                };
                assert_eq!(frame(vec![]).collapsed, None);
                frame(vec![egui::Event::PointerMoved(at)]);
                frame(vec![button(true)]);
                let out = frame(vec![button(false)]);
                assert_eq!(out.collapsed, Some(!folded), "folded: {folded}");
                assert_eq!(out.picked, None);
            }
        });
    }

    /// T56.7 review: the title of the "Stations" card gets the number of the stations only where there is a list to choose from.
    #[test]
    fn the_title_of_the_stations_card_counts_two_stations_and_more() {
        assert_eq!(count_text(0), "");
        assert_eq!(count_text(1), "");
        assert_eq!(count_text(2), " (2)");
        assert_eq!(count_text(12), " (12)");
    }
}
