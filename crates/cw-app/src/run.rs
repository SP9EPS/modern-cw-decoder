//! The running side of the window: recording, the TNC port, engine events and the session log.

use crate::app::{system_unix_s, CwApp, KEEP_CLOSED_S, TRIM_STEP};
use crate::recording::{format_rec_log, rec_file_name, recordings_dir};
use crate::settings::ModeChoice;
use cw_engine::{Command, DecoderKind, EngineEvent};
use std::time::Instant;

impl CwApp {
    /// Starts or stops the recording of the input (8 kHz WAV).
    pub(crate) fn toggle_recording(&mut self) {
        if self.rec_path.is_some() {
            self.send(Command::StopRecording);
            return;
        }
        let dir = recordings_dir();
        if let Err(e) = std::fs::create_dir_all(&dir) {
            self.ui_error = Some(format!("{}: {e}", dir.display()));
            return;
        }
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let mut path = dir.join(rec_file_name(now));
        // stopping and starting within one second must not overwrite the previous file
        let mut n = 1;
        while path.exists() {
            n += 1;
            path = dir.join(rec_file_name(now).replace(".wav", &format!("-{n}.wav")));
        }
        self.send(Command::StartRecording(path.clone()));
        self.rec_path = Some(path);
    }

    /// Writes the transcript next to a recording that has just ended.
    pub(crate) fn flush_recording_log(&mut self) {
        if let Some(log) = self.state.take_recording_log() {
            if let Some(wav) = self.rec_path.take() {
                // a recording that could not start leaves no file and no transcript
                if wav.exists() {
                    let txt = wav.with_extension("txt");
                    if let Err(e) = std::fs::write(&txt, format_rec_log(&log)) {
                        self.ui_error = Some(format!("{}: {e}", txt.display()));
                    }
                }
            }
        }
    }

    pub(crate) fn send(&self, cmd: Command) {
        if let Some(w) = &self.worker {
            w.send(cmd);
        }
    }

    /// The TNC port that should be open now: while decoding, in single-signal mode only.
    pub(crate) fn tnc_wanted(&self) -> Option<String> {
        (self.worker.is_some()
            && self.mode == ModeChoice::Single
            && !self.extra.rtty_enabled
            && !self.tnc_disconnected)
            .then(|| self.extra.tnc_port.clone())
    }

    /// Remembers a TNC failure (the banner and the state next to the port field). It is a field of
    /// its own, not `ui_error`, so that it is never mistaken for an interface error and is cleared
    /// by the port itself (see [`CwApp::tnc_clear_error`]).
    pub(crate) fn tnc_report(&mut self, e: Option<String>) {
        if let Some(e) = e {
            self.tnc_error = Some(e);
            // a new hard failure of the port shows the banner again, also when an earlier one was
            // closed with Esc; a soft one (N1MM restarted: the amber waiting state) does not, or each
            // restart of N1MM would bring back the banner of another error the user has closed
            if !self.tnc.soft_error() {
                self.error_closed = None;
            }
        }
    }

    /// Forgets the TNC failure once it is over: the port answers again (N1MM came back), or the port
    /// is not wanted any more (stopped, many signals, disconnected), so an old error does not stay.
    pub(crate) fn tnc_clear_error(&mut self) {
        if self.tnc_error.is_some() && (self.tnc.is_open() || self.tnc_wanted().is_none()) {
            self.tnc_error = None;
        }
    }

    /// The "Disconnect" button: closes the port now and keeps it closed.
    pub(crate) fn tnc_disconnect(&mut self) {
        self.tnc_disconnected = true;
        self.tnc_error = None;
        let e = self.tnc.disconnect();
        self.tnc_report(e);
    }

    /// The "Connect" button: allows the port again and tries to open it (at once while decoding
    /// in single-signal mode, else when decoding starts).
    pub(crate) fn tnc_connect(&mut self) {
        self.tnc_disconnected = false;
        self.tnc_error = None;
        let e = self.tnc.reopen();
        self.tnc_report(e);
    }

    /// Whether the port waits for the other side (N1MM not open or closed again): a failure of the
    /// kind "takes no text", which is not an error. The bar, the tab and the status bar say
    /// "waiting for N1MM" (amber) and the banner stays away.
    pub(crate) fn tnc_waiting(&self) -> bool {
        self.tnc_error.is_some() && self.tnc.soft_error() && !self.tnc.is_open()
    }

    /// The hover text of the waiting state: the explanation and the system's own words.
    pub(crate) fn tnc_wait_hover(&self) -> Option<String> {
        let e = self.tnc_error.as_ref()?;
        Some(match self.tnc.detail() {
            Some(d) => format!("{e}\n{d}"),
            None => e.clone(),
        })
    }

    /// What the settings window says about the port.
    pub(crate) fn tnc_state(&self) -> crate::tnc::TncState {
        crate::tnc::tnc_state(
            &self.extra.tnc_port,
            self.tnc_disconnected,
            self.tnc.is_open(),
            self.tnc_error.as_deref(),
            self.tnc.soft_error(),
        )
    }

    /// Whether every channel has a card of its own: the switch is on, the mode NOW is many signals (not the mode the program
    /// started in) and it is not RTTY (the page does the same, RC-1).
    pub(crate) fn per_channel_wanted(&self) -> bool {
        self.extra.per_channel_cards
            && self.mode == crate::settings::ModeChoice::Multi
            && !self.extra.rtty_enabled
    }

    /// One engine event: to the TNC port (raw text), then to the window state.
    pub(crate) fn apply_event(&mut self, ev: EngineEvent) {
        self.feed_spots(&ev);
        let e = self.tnc.event(&ev);
        self.tnc_report(e);
        if let Some(s) = &mut self.session {
            s.event(&ev, system_unix_s().unwrap_or(0.0));
        }
        // the cards per channel exist in the multi mode only, and only when the switch is on
        let per = self.per_channel_wanted();
        // the models of the channels are fed in the multi mode (not RTTY) whatever the switch says: it only chooses what is drawn
        let collect = self.mode == crate::settings::ModeChoice::Multi && !self.extra.rtty_enabled;
        if self.state.exch.collects_channels() != collect {
            self.state.exch.set_collect_channels(collect);
        }
        if self.state.exch.per_channel() != per {
            self.state.exch.set_per_channel(per);
        }
        // the hidden card engine switch (T38.20 B2): the old card is drawn unless the setting names the automaton
        let engine = cw_lang::qso::CardEngine::from_flag(&self.extra.card_engine);
        if self.state.exch.engine() != engine {
            self.state.exch.set_engine(engine);
        }
        // the own callsign is in the tracker whatever card is drawn (L7-5), as on the page
        if self.state.exch.own_call() != Some(self.extra.my_call.trim().to_uppercase().as_str()) {
            self.state.exch.set_own_call(&self.extra.my_call);
        }
        // the same for the notes and the DX watch: they know whose callsign it is whatever card is drawn, and Clear keeps the DX
        // callsign (L8-b11, as the page's settings do)
        let my = self.extra.my_call.trim().to_uppercase();
        self.state.notes.set_my_call((!my.is_empty()).then_some(my));
        let dx = self.extra.dx_call.trim().to_uppercase();
        self.state.dx.set_dx_call((!dx.is_empty()).then_some(dx));
        // with an SDR a row of the picture is drawn only on the axis of its own dial (U1b)
        if !self.sdr_row_gate(&ev) {
            return;
        }
        self.state.apply(ev);
        for p in self.state.alert.take_pending() {
            if self
                .state
                .alert
                .register(p, self.utc_anchor, self.ui_time_s)
            {
                if let (Some(s), Some(a)) = (&mut self.session, self.state.alert.history().next()) {
                    s.mycall(a.kind.as_str(), &a.heard, a.channel, a.t_start, a.t_end);
                }
            }
        }
        if let Some(e) = self.session.as_mut().and_then(|s| s.take_error()) {
            self.ui_error = Some(e);
        }
    }

    /// Opens the session log (and the audio of the session) for a live run.
    pub(crate) fn start_session(&mut self, sample_rate: u32) {
        if !self.extra.session_log {
            return;
        }
        let Some(now) = system_unix_s() else { return };
        let dir = crate::session::session_dir(&self.extra.session_dir);
        let mode = match self.mode {
            ModeChoice::Single => "single",
            ModeChoice::Multi => "multi",
        };
        let decoder = match self.effective_decoder() {
            _ if self.extra.rtty_enabled => "rtty",
            DecoderKind::Classic => "classic",
            DecoderKind::Neural { .. } => "neural",
        };
        match crate::session::SessionLog::open(&dir, now, sample_rate, mode, decoder) {
            Ok(s) => {
                if self.extra.session_audio {
                    if let Some(day) = s.path().parent() {
                        self.send(Command::StartSegmentedRecording {
                            dir: day.to_path_buf(),
                            prefix: crate::session::AUDIO_PREFIX.into(),
                            start_unix_s: now,
                            segment_s: f64::from(self.extra.session_segment_min) * 60.0,
                        });
                    }
                }
                self.session = Some(s);
            }
            Err(e) => self.ui_error = Some(e),
        }
    }

    /// Deletes the day folders older than the limit (once, at program start).
    pub(crate) fn purge_sessions(&mut self) {
        if self.extra.session_keep_days == 0 {
            return;
        }
        let dir = crate::session::session_dir(&self.extra.session_dir);
        let now = system_unix_s().map_or(0, |t| t as u64);
        if let Err(e) = crate::session::purge_old_days(&dir, now, self.extra.session_keep_days) {
            self.ui_error = Some(e);
        }
    }

    /// Marks the last seconds as decoded wrongly (Ctrl+B); `text` is what was really sent.
    pub(crate) fn mark_bad(&mut self, text: &str) {
        let t = self.state.stream_time_s;
        self.mark_bad_at(text, t);
    }

    /// Marks the 15 s before the stream time `t` as decoded wrongly (the window of Ctrl+Shift+B passes the time it was opened, T59.2).
    pub(crate) fn mark_bad_at(&mut self, text: &str, t: f64) {
        self.state.marks.push(t);
        let logged = match &mut self.session {
            Some(s) if s.is_writing() => {
                s.mark(t, "bad", text);
                true
            }
            _ => false,
        };
        self.mark_notice = Some((logged, Instant::now()));
    }

    pub(crate) fn drain_events(&mut self) {
        // before the events of the frame: a new session, a changed area or setting is known to the state first (T48.5)
        self.sync_rolling_state();
        self.sync_radar();
        let wanted = self.tnc_wanted();
        let e = self.tnc.sync(wanted.as_deref());
        self.tnc_report(e);
        self.tnc_clear_error();
        if let Some(rx) = self.events.take() {
            while let Ok(ev) = rx.try_recv() {
                self.apply_event(ev);
            }
            self.events = Some(rx);
        }
        self.flush_recording_log();
        let max_chars = self.extra.history_chars;
        let over = self
            .state
            .channels
            .iter()
            .any(|c| c.chars.len() > max_chars + TRIM_STEP);
        self.state
            .prune(KEEP_CLOSED_S, if over { max_chars } else { usize::MAX });
        self.state.calls_limit = self.extra.chips_max;
    }

    /// Hands the Radar (M50) what it reads with: it is fed in the Contest and DX areas (T50.10, P6: the pile-up wants the queue too), with the
    /// format of the contest and the callsign of the operator, and with the RTTY receiver when one runs (a change starts the board over).
    fn sync_radar(&mut self) {
        let on = radar_area(self.extra.workspace_kind());
        self.state.radar_on = on;
        if !on {
            return;
        }
        self.state
            .radar
            .configure(self.exchange_format(), &self.extra.my_call);
        self.state
            .radar
            .set_rtty(self.effective_rtty().map(|r| cw_lang::radar::RttyParams {
                baud: r.baud,
                shift_hz: r.shift_hz,
            }));
    }
}

/// The area whose keys `N F K H B` act on the queue: the Contest area only (T50.11); the trimmed card of the DX area has the buttons.
pub(crate) fn sap_keys_area(w: crate::workspace::Workspace) -> bool {
    w == crate::workspace::Workspace::Contest
}

/// The areas that have the Radar card and the queue: the Contest and the DX area (T50.10, P6).
pub(crate) fn radar_area(w: crate::workspace::Workspace) -> bool {
    matches!(
        w,
        crate::workspace::Workspace::Contest | crate::workspace::Workspace::Dx
    )
}
