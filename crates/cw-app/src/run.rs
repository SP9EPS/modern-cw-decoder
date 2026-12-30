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

    /// Whether the callers of the DX station are read: the switch is on and the area is DX (the page: `Session::sync_pileup`).
    pub(crate) fn pileup_wanted(&self) -> bool {
        self.extra.dx_listen && self.extra.workspace_kind() == crate::workspace::Workspace::Dx
    }

    /// Whether the callers can be read now: one CW station, the neural decoder (`cw_engine::pileup::reads_callers`; the page: `renderDxListen`).
    pub(crate) fn pileup_possible(&self) -> bool {
        self.mode == ModeChoice::Single
            && !self.extra.rtty_enabled
            && matches!(self.effective_decoder(), DecoderKind::Neural { .. })
    }

    /// One engine event: to the TNC port (raw text), then to the window state.
    pub(crate) fn apply_event(&mut self, ev: EngineEvent) {
        #[cfg(test)]
        if let (Some(tape), false) = (
            &mut self.test_tape,
            matches!(ev, EngineEvent::Status { .. }),
        ) {
            tape.push(format!("{ev:?}"));
        }
        self.follow_outages();
        self.feed_spots(&ev);
        let e = self.tnc.event(&ev);
        self.tnc_report(e);
        if let EngineEvent::Status { stream_time_s, .. } = &ev {
            self.session_passes(*stream_time_s);
        }
        if let Some(s) = &mut self.session {
            s.event(&ev, system_unix_s().unwrap_or(0.0));
        }
        // the cards per channel exist in the multi mode only, and only when the switch is on
        let per = self.per_channel_wanted();
        // the models of the channels are fed with CW whatever the switch says: it only chooses what is drawn (with one signal the label at
        // its tone reads its model)
        let collect = !self.extra.rtty_enabled;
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
        // so is the country table, which tells whose a zone is (T67.18; the page: `Cards::new`)
        self.state.exch.set_zones(self.cty.as_ref());
        // and when the letters are stamped, by which the silence between two words is measured (T67.46d; the page: `Session::new`)
        self.state.exch.set_stamp(self.state.letter_stamp);
        // the same for the notes and the DX watch: they know whose callsign it is whatever card is drawn, and Clear keeps the DX
        // callsign (L8-b11, as the page's settings do)
        let my = self.extra.my_call.trim().to_uppercase();
        self.state.notes.set_my_call((!my.is_empty()).then_some(my));
        let dx = self.extra.dx_call.trim().to_uppercase();
        self.state.dx_listen.set_dx_call(Some(&dx));
        self.state.dx.set_dx_call((!dx.is_empty()).then_some(dx));
        // with an SDR a row of the picture is drawn only on the axis of its own dial (U1b)
        if !self.sdr_row_gate(&ev) {
            return;
        }
        self.film_event(&ev);
        let picture = matches!(ev, EngineEvent::Spectrum { .. });
        self.state.apply(ev);
        if !picture {
            // the cards take the callsigns of the labels at the traces, as on the page
            let known = self.state.radar_on && !self.extra.rtty_enabled;
            let calls = known.then(|| self.state.radar.tone_calls());
            let one = self.mode == crate::settings::ModeChoice::Single;
            self.state
                .exch
                .set_tone_calls(calls.unwrap_or_default(), one);
        }
        self.film_tick();
        for p in self.state.alert.take_pending() {
            let clock = self.utc_anchor.as_ref();
            let start = clock.map(|c| c.start_at(p.hit.t_end));
            if self.state.alert.register(p, start, self.ui_time_s) {
                if let (Some(s), Some(a)) = (&mut self.session, self.state.alert.latest()) {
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
                self.session = Some(s);
                self.session_audio(now);
            }
            Err(e) => self.ui_error = Some(e),
        }
    }

    /// Starts a file of the audio of the session, whose first sample is of the Unix time `start_unix_s`.
    fn session_audio(&self, start_unix_s: f64) {
        let day = self.session.as_ref().and_then(|s| s.path().parent());
        if let Some(day) = day.filter(|_| self.extra.session_audio) {
            self.send(Command::StartSegmentedRecording {
                dir: day.to_path_buf(),
                prefix: crate::session::AUDIO_PREFIX.into(),
                start_unix_s,
                segment_s: f64::from(self.extra.session_segment_min) * 60.0,
            });
        }
    }

    /// The stream is at `t` now: an outage of the receiver that it has passed goes to the journal, and the audio of the session goes on in a new file,
    /// because the hour of a file is that of its beginning (T44.41).
    fn session_passes(&mut self, t: f64) {
        let (Some(s), Some(clock)) = (&mut self.session, &self.utc_anchor) else {
            return;
        };
        if s.passes(clock, t) {
            let now = clock.at(t);
            self.session_audio(now);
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
        self.sync_letters();
        self.sync_films();
        self.state
            .set_dx_listen(self.pileup_wanted() && self.pileup_possible());
        let wanted = self.tnc_wanted();
        let e = self.tnc.sync(wanted.as_deref());
        self.tnc_report(e);
        self.tnc_clear_error();
        self.tnc.hold_words(self.sdr_receiving());
        if let Some(rx) = self.events.take() {
            while let Ok(ev) = rx.try_recv() {
                self.apply_event(ev);
            }
            self.events = Some(rx);
        }
        self.outage_step(self.outage_t0.elapsed().as_secs_f64());
        self.mark_dx_station();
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

    /// Tells the state how the running decoder stamps its letters (FUNC6): their places on the waterfall follow from it.
    fn sync_letters(&mut self) {
        self.state.letter_stamp = self.letter_stamp_now();
    }

    /// How the decoder of the settings stamps its letters; `None` for RTTY.
    pub(crate) fn letter_stamp_now(&self) -> Option<cw_lang::wf_letters::Stamp> {
        use cw_lang::wf_letters::Stamp;
        if self.effective_rtty().is_some() {
            None
        } else {
            Some(match self.effective_decoder() {
                cw_engine::DecoderKind::Neural { .. } => Stamp::AfterEnd,
                cw_engine::DecoderKind::Classic => Stamp::Start,
            })
        }
    }

    /// Hands the Radar (M50) what it reads with: it is fed in the Contest area only (the DX area has no Radar card since 2026-12-21), with the
    /// format of the contest and the callsign of the operator, and with the RTTY receiver when one runs (a change starts the board over).
    fn sync_radar(&mut self) {
        let on = radar_area(self.extra.workspace_kind());
        self.state.radar_on = on;
        if !on {
            // outside the Contest area nothing of the Radar stays on the waterfall: no stations of its labels, no queue (the page drops
            // `lastRadar` the same way when the area changes)
            self.wf_stations.clear();
            let epoch = self.state.radar.epoch();
            self.state.sap.update(self.state.stream_time_s, epoch, &[]);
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

/// The area that has the Radar card, the queue and its keys `N F K H B`: the Contest area only (a decision 2026-12-21: the DX area
/// has no Radar card; before it had the trimmed card of T50.11).
pub(crate) fn radar_area(w: crate::workspace::Workspace) -> bool {
    w == crate::workspace::Workspace::Contest
}
