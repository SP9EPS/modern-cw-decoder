//! The JavaScript side (`wasm-bindgen`): thin wrappers, no logic of their own. Compiled only for
//! wasm targets; everything it calls is tested natively.

use crate::assets::Assets;
use crate::session::{Second, Session};
use wasm_bindgen::prelude::*;

/// The files a session needs, handed over one by one by the page.
#[wasm_bindgen]
pub struct WebAssets {
    inner: Assets,
}

#[wasm_bindgen]
impl WebAssets {
    /// An empty set.
    #[wasm_bindgen(constructor)]
    pub fn new() -> WebAssets {
        WebAssets {
            inner: Assets::default(),
        }
    }

    /// The model: text of `model.json` and bytes of `model-stream.onnx` (the streaming form; the
    /// windowed `model.onnx` is not needed).
    pub fn set_model(&mut self, meta_json: &str, stream_onnx: &[u8]) {
        self.inner.model_meta = meta_json.to_string();
        self.inner.model_stream = stream_onnx.to_vec();
    }

    /// The n-gram model (`lm-v1.json`), for decoding with context.
    pub fn set_lm(&mut self, json: &str) {
        self.inner.lm_json = Some(json.to_string());
    }

    /// The character model of the second opinion (`lm-v1.json` whatever `set_lm` got, T67.7), for a context with `second`.
    pub fn set_second_lm(&mut self, json: &str) {
        self.inner.second_lm_json = Some(json.to_string());
    }

    /// The language model of the conversations that are not in English (`lm-ragchew-foreign-v2.json`, T74.5), for the sessions and readers that are
    /// made later.
    pub fn set_foreign_lm(&mut self, json: &str) {
        self.inner.foreign_lm_json = Some(json.to_string());
    }

    /// A `MASTER.SCP` callsign book.
    pub fn set_scp(&mut self, bytes: &[u8]) {
        self.inner.scp = Some(bytes.to_vec());
    }

    /// The callsigns of ordinary traffic (`active-calls.txt`, T67.68); a file that is no such list is not used.
    pub fn set_active(&mut self, bytes: &[u8]) {
        self.inner.set_active(bytes);
    }

    /// What the settings say about that list: `{"calls":64139,"days":["2025-12-14","2026-11-25"]}` (`days` may be `null`), `null` without it.
    pub fn active_json(&self) -> String {
        crate::json::active_json(self.inner.active.as_ref())
    }

    /// The text of `cty.dat`.
    pub fn set_cty(&mut self, text: &str) {
        self.inner.cty = Some(text.to_string());
    }

    /// The English word list (`scowl-60.txt`) of the "revise as it goes" configuration (T48.10).
    pub fn set_words(&mut self, text: &str) {
        self.inner.words = Some(text.to_string());
    }

    /// The list of CW abbreviations (`cw-abbrev.txt`) of that configuration; used together with the word list.
    pub fn set_abbrev(&mut self, text: &str) {
        self.inner.abbrev = Some(text.to_string());
    }

    /// The release of the callsign book given with `set_scp` (`# Release …` in its header), if it has one.
    pub fn scp_release(&self) -> Option<String> {
        self.inner.book_release()
    }

    /// Whether another worker makes the readings of the second opinion from now on ([`WebSecond`]). When it is switched off, the sessions make
    /// them, also those that were ordered.
    pub fn read_elsewhere(&self, on: bool) {
        self.inner.desk.set_open(on);
    }

    /// The next order of a reading, for [`WebSecond::read`].
    pub fn take_order(&self) -> Option<Vec<u8>> {
        self.inner.desk.take()
    }

    /// The answer to an order: whether a session waits for it and it is not a refusal.
    pub fn answer_order(&self, answer: Vec<u8>) -> bool {
        self.inner.desk.answer(answer)
    }

    /// How many orders have no answer yet.
    pub fn orders_waiting(&self) -> usize {
        self.inner.desk.waiting()
    }

    /// How many orders have got no answer in time, so that the text of the network stayed.
    pub fn orders_left_out(&self) -> usize {
        self.inner.desk.left_out()
    }
}

/// The second opinion in a worker of its own (see [`crate::session::Second`]).
#[wasm_bindgen]
pub struct WebSecond {
    inner: Second,
}

#[wasm_bindgen]
impl WebSecond {
    /// The reader of a session with this configuration and the same assets (the model is not needed).
    #[wasm_bindgen(constructor)]
    pub fn new(config_json: &str, assets: &WebAssets) -> Result<WebSecond, JsError> {
        let config = crate::config::parse_config(config_json)?;
        Ok(WebSecond {
            inner: Second::new(&config, &assets.inner)?,
        })
    }

    /// Makes the reading of an order.
    pub fn read(&self, order: &[u8]) -> Vec<u8> {
        self.inner.read(order)
    }

    /// Gives the reader the language model of the conversations that are not in English, before the session gets it.
    pub fn learn_foreign(&self, json: &str) -> Result<bool, JsError> {
        Ok(self.inner.learn_foreign(json)?)
    }
}

impl Default for WebAssets {
    fn default() -> Self {
        Self::new()
    }
}

/// The letters of the waterfall between two sessions (see [`crate::letters::Letters`]).
#[wasm_bindgen]
pub struct WebLetters {
    inner: crate::letters::Letters,
}

#[wasm_bindgen]
impl WebLetters {
    /// The picture changed: JSON as `WebSession::set_letters`.
    pub fn set_letters(&mut self, json: &str) -> Result<(), JsError> {
        Ok(self.inner.set(json)?)
    }

    /// The words as JSON when they changed since the last call, else an empty string.
    pub fn take_letters(&mut self) -> String {
        self.inner.take().unwrap_or_default()
    }
}

/// The finer picture of the zoomed waterfall (see [`crate::zoom::PageZoom`]); one for the whole life of the worker.
#[wasm_bindgen]
#[derive(Default)]
pub struct WebZoom {
    inner: crate::zoom::PageZoom,
}

#[wasm_bindgen]
impl WebZoom {
    /// Without sound and without a piece.
    #[wasm_bindgen(constructor)]
    pub fn new() -> WebZoom {
        WebZoom::default()
    }

    /// Chooses the piece of the band (`cw_engine::zoom::Piece`); `cols` 0 for none.
    pub fn set(&mut self, thin: u32, first: u32, cols: u32) {
        self.inner.set(thin, first, cols);
    }

    /// Takes the sound of the rows that `session` made since the last call; call it with every `take_spectrum_db`.
    pub fn feed(&mut self, session: &mut WebSession) {
        session.inner.feed_zoom(&mut self.inner);
    }

    /// The numbers of the rows fed since the last call.
    pub fn take_numbers(&mut self) -> Vec<f64> {
        self.inner.take_numbers()
    }

    /// The finer rows made since the last call, dB: for each number the row before it.
    pub fn take_rows(&mut self) -> Vec<f32> {
        self.inner.take_rows()
    }

    /// A column of the past, dB: the loudest of the `rows` rows that end with the row `no`; empty when its sound is gone.
    pub fn column(&mut self, no: f64, rows: u32) -> Vec<f32> {
        self.inner.column(no, rows)
    }

    /// A column of the past as today's picture draws it (FUNC8.5), dB; empty when its sound is gone.
    pub fn plain(&mut self, no: f64, rows: u32) -> Vec<f32> {
        self.inner.plain(no, rows)
    }
}

/// A film of a contact (see [`crate::replay::Film`]).
#[wasm_bindgen]
pub struct WebFilm {
    inner: crate::replay::Film,
}

#[wasm_bindgen]
impl WebFilm {
    /// The script as JSON.
    pub fn json(&self) -> String {
        self.inner.json.clone()
    }

    /// The sound at 8 kHz.
    pub fn sound(&self) -> Vec<i16> {
        self.inner.sound.clone()
    }
}

/// One decoding session (see [`crate::session::Session`]).
#[wasm_bindgen]
pub struct WebSession {
    inner: Session,
}

#[wasm_bindgen]
impl WebSession {
    /// Starts a session from the configuration JSON and the assets; throws on a bad
    /// configuration or damaged assets.
    #[wasm_bindgen(constructor)]
    pub fn new(config_json: &str, assets: &WebAssets) -> Result<WebSession, JsError> {
        let config = crate::config::parse_config(config_json)?;
        Ok(WebSession {
            inner: Session::new(&config, &assets.inner)?,
        })
    }

    /// Feeds a block of mono audio; returns the events as a JSON array.
    pub fn push_audio(&mut self, audio: &[f32]) -> String {
        self.inner.push_audio(audio)
    }

    /// Ends the stream; returns the remaining events as a JSON array.
    pub fn finish(&mut self) -> String {
        self.inner.finish()
    }

    /// Ends the reading in the middle of the sound (see `Session::stop`); returns the remaining events as a JSON array.
    pub fn stop(&mut self) -> String {
        self.inner.stop()
    }

    /// Switches mode or frequency while running (see `Session::set_mode`); returns the events.
    pub fn set_mode(&mut self, config_json: &str) -> Result<String, JsError> {
        Ok(self.inner.set_mode(config_json)?)
    }

    /// Replaces the decoding context while running (see `Session::set_context`); returns the
    /// events. The notes, words, alarms and journal of the session stay.
    pub fn set_context(
        &mut self,
        config_json: &str,
        assets: &WebAssets,
    ) -> Result<String, JsError> {
        Ok(self.inner.set_context(config_json, &assets.inner)?)
    }

    /// Whether a station speaks a language that is not English and the second opinion needs its model (T74.5).
    pub fn wants_foreign(&self) -> bool {
        self.inner.wants_foreign()
    }

    /// Gives the second opinion that model (`lm-ragchew-foreign-v2.json`); its worker gets it first ([`WebSecond::learn_foreign`]).
    pub fn learn_foreign(&self, json: &str) -> Result<bool, JsError> {
        Ok(self.inner.learn_foreign(json)?)
    }

    /// The waterfall rows since the last call, RGBA, `486 * 4` bytes per row, oldest first.
    pub fn take_spectrum_rows(&mut self) -> Vec<u8> {
        self.inner.take_spectrum_rows()
    }

    /// The waterfall's bins in dB since the last call: `COLS` little-endian `f32` per row, oldest first (T39.3).
    pub fn take_spectrum_db(&mut self) -> Vec<u8> {
        self.inner.take_spectrum_db()
    }

    /// The times of the rows of `take_spectrum_db`, the middle of each in seconds on the clock of the picture (FUNC6.2).
    pub fn take_spectrum_times(&mut self) -> Vec<f64> {
        self.inner.take_spectrum_times()
    }

    /// Tells the speed of the picture and asks for the letters of the waterfall (FUNC6.2), JSON as `Session::set_letters`.
    pub fn set_letters(&mut self, json: &str) -> Result<(), JsError> {
        Ok(self.inner.set_letters(json)?)
    }

    /// The words of the waterfall as JSON when they changed since the last call, else an empty string.
    pub fn take_letters(&mut self) -> String {
        self.inner.take_letters().unwrap_or_default()
    }

    /// The next film of a contact that is over (FUNC5.4), or nothing.
    pub fn take_film(&mut self) -> Option<WebFilm> {
        self.inner.take_film().map(|inner| WebFilm { inner })
    }

    /// The film of the latest contact as it is now.
    pub fn film_now(&self) -> Option<WebFilm> {
        self.inner.film_now().map(|inner| WebFilm { inner })
    }

    /// The letters of a session that ended: the picture stays on the screen.
    pub fn release_letters(&mut self) -> WebLetters {
        WebLetters {
            inner: self.inner.release_letters(),
        }
    }

    /// The letters of the session before this one go on in it; call it before the first audio.
    pub fn adopt_letters(&mut self, letters: WebLetters) {
        self.inner.adopt_letters(letters.inner);
    }

    /// Frequencies (Hz) of the confirmed tracks seen in the spectrum rows, ascending (T39.67).
    pub fn track_freqs(&self) -> Vec<f64> {
        self.inner.track_freqs()
    }

    /// Dynamic range of the waterfall colours, dB.
    pub fn set_contrast_db(&mut self, db: f32) {
        self.inner.set_contrast_db(db);
    }

    /// Changes the own callsign of the alarm (empty = off) and the kinds of alarm.
    pub fn set_alert(&mut self, my_call: &str, near: bool, partial: bool) -> Result<(), JsError> {
        Ok(self.inner.set_alert(my_call, near, partial)?)
    }

    /// Switches AFC on or off while running; no channel is closed.
    pub fn set_afc(&mut self, on: bool) {
        self.inner.set_afc(on);
    }

    /// The radio's PTT: `true` while the operator transmits (what is decoded then is the own transmission: no alarm, card or chip).
    pub fn set_transmitting(&mut self, transmitting: bool) {
        self.inner.set_transmitting(transmitting);
    }

    /// The tone of a clear signal somewhere else than where the decoder listens, between the edges of the picture (`Session::elsewhere`), Hz.
    pub fn elsewhere(
        &mut self,
        tone_hz: f64,
        reach_hz: f64,
        from_hz: f64,
        to_hz: f64,
    ) -> Option<f64> {
        self.inner.elsewhere(tone_hz, reach_hz, (from_hz, to_hz))
    }

    /// How long nothing has been heard at the tone, JSON (`Session::quiet_here`), or nothing before the first sound.
    pub fn quiet_here(&self, tone_hz: f64) -> Option<String> {
        self.inner.quiet_here(tone_hz)
    }

    /// The radio went to another frequency (`Session::quiet_reset`).
    pub fn quiet_reset(&mut self) {
        self.inner.quiet_reset();
    }

    /// The whole audio spectrum was shifted by this many Hz (the radio was retuned): the channels follow, nothing is closed.
    pub fn shift_tracks(&mut self, delta_hz: f64) {
        self.inner.shift_tracks(delta_hz);
    }

    /// A new reading of the radio the sound comes from (`{"freq_hz","mode","ptt","display","pitch_hz"}`, `null` = none), taken at `at_s` seconds of
    /// the page's clock: the channels and the callsigns follow a dial turned by hand. Returns the events as a JSON array.
    pub fn read_dial(&mut self, json: &str, at_s: f64) -> Result<String, JsError> {
        Ok(self.inner.read_dial(json, at_s)?)
    }

    /// Changes the watched callsigns of the alarm: a JSON array of callsigns.
    pub fn set_watch(&mut self, json: &str) -> Result<(), JsError> {
        Ok(self.inner.set_watch(json)?)
    }

    /// Changes the cards' view: `{"workspace":"dx","exchange":"RstZone","dx_call":"ZL7DX"}`.
    pub fn set_view(&mut self, json: &str) -> Result<(), JsError> {
        Ok(self.inner.set_view(json)?)
    }

    /// The receiver of the bridge came back after an outage: the second `t_s` of the stream was the Unix time `unix_s`.
    pub fn set_clock_point(&mut self, t_s: f64, unix_s: f64) {
        self.inner.set_clock_point(t_s, unix_s);
    }

    /// Sound is missing before the sample `offset` of the block that comes next (see `Session::sound_hole`).
    pub fn sound_hole(&mut self, offset: usize, filled_s: f64) {
        self.inner.sound_hole(offset, filled_s);
    }

    /// The sound is that of a receiver (see `Session::set_receiver`).
    pub fn set_receiver(&mut self, on: bool) {
        self.inner.set_receiver(on);
    }

    /// The receiver of the bridge has been away for `away_s` seconds (0: it is there), for the ages of the cards and the Radar.
    pub fn set_away(&mut self, away_s: f64) {
        self.inner.set_away(away_s);
    }

    /// Starts or stops (`""`/`null`) the spots for the logger: `{"node":"SP0XXX","start_unix":1795867200}`.
    pub fn set_spots(&mut self, json: &str) -> Result<(), JsError> {
        Ok(self.inner.set_spots(json)?)
    }

    /// The radio the spots take their frequencies from (`{"freq_hz","mode","display","pitch_hz"}`, `null` = none).
    pub fn set_spots_radio(&mut self, json: &str) -> Result<(), JsError> {
        Ok(self.inner.set_spots_radio(json)?)
    }

    /// The spots made since the last call as JSON for the bridge, else an empty string.
    pub fn take_spots(&mut self) -> String {
        self.inner.take_spots().unwrap_or_default()
    }

    /// The cards as JSON when they changed since the last call, else an empty string.
    pub fn take_cards(&mut self) -> String {
        self.inner.take_cards().unwrap_or_default()
    }

    /// Configures the learning view (M49), JSON: `{"on":true,"unit":"words","lag":1,"channel":null,"clear":false,"keys":true}`.
    pub fn set_learn(&mut self, json: &str) -> Result<(), JsError> {
        Ok(self.inner.set_learn(json)?)
    }

    /// The sound of the learning view is a replay or a pause at stream time `t` seconds (T49.4); NaN goes back to the live view.
    pub fn set_learn_time(&mut self, t: f64) {
        self.inner.set_learn_time(t.is_finite().then_some(t));
    }

    /// The stream time of the first letter of the newest word that began by `upto` (NaN: now); NaN when there is none (T49.4).
    pub fn learn_word_start(&self, upto: f64) -> f64 {
        self.inner
            .learn_word_start(upto.is_finite().then_some(upto))
            .unwrap_or(f64::NAN)
    }

    /// "Show all" of the learning view.
    pub fn learn_show_all(&mut self) {
        self.inner.learn_show_all();
    }

    /// The key-down stretches of the channels since the last call as JSON `[[channel, start, end], ...]` in stream time, else an
    /// empty string (T49.6; `set_learn` with `"keys":true` asks for them).
    pub fn take_keyruns(&mut self) -> String {
        self.inner.take_keyruns().unwrap_or_default()
    }

    /// The gaps Farnsworth makes longer in a replay (T49.20), flat `[start, end, extra, ...]` in samples of the monitor's buffer; empty when it
    /// is off (`set_learn` `"farns"`) or the boundaries are not sure.
    pub fn farnsworth_plan(&self) -> Vec<f64> {
        self.inner.farnsworth_plan()
    }

    /// Changes whenever a key-down stretch came in for the Farnsworth plan.
    pub fn farnsworth_version(&self) -> u32 {
        self.inner.farnsworth_version()
    }

    /// The snapshot of the learning view as JSON when it changed since the last call, else an empty string.
    pub fn take_learn(&mut self) -> String {
        self.inner.take_learn().unwrap_or_default()
    }

    /// The question of the quiz after an exchange as JSON (`null` when none) when it changed since the last call, else an empty string
    /// (T49.12; `set_learn` with `"quiz":true` switches it on).
    pub fn take_quiz(&mut self) -> String {
        self.inner.take_quiz().unwrap_or_default()
    }

    /// The learner chose answer `i` (0 to 3) of the quiz; false when there is none to answer.
    pub fn quiz_answer(&mut self, i: u32) -> bool {
        self.inner.quiz_answer(i as usize)
    }

    /// Closes the question of the quiz.
    pub fn quiz_dismiss(&mut self) {
        self.inner.quiz_dismiss();
    }

    /// The trace of speed and strength under the last row as JSON when it changed since the last call, else an empty string; `null` takes it
    /// away (T49.15; `set_learn` has `"trace"`).
    pub fn take_trace(&mut self) -> String {
        self.inner.take_trace().unwrap_or_default()
    }

    /// The class of the hand of the operator under the last row as JSON when it changed since the last call, else an empty string; `null`
    /// takes it away (T49.17; `set_learn` has `"hand"`).
    pub fn take_hand(&mut self) -> String {
        self.inner.take_hand().unwrap_or_default()
    }

    /// The list of the Contest Radar as JSON when it changed since the last call, else an empty string (M50, T50.1 and T50.2; only while the
    /// work area is the Contest).
    pub fn take_radar(&mut self) -> String {
        self.inner.take_radar().unwrap_or_default()
    }

    /// Switches the forecast of the end of a QSO on the Radar (M50, T50.5; off by default).
    pub fn set_forecast(&mut self, on: bool) {
        self.inner.set_forecast(on);
    }

    /// Sets the preferences of Smart S&P, JSON `{"own_wpm":18,"strategy":"easy"}` (M50, T50.3).
    pub fn set_sap(&mut self, json: &str) -> Result<(), JsError> {
        Ok(self.inner.set_sap(json)?)
    }

    /// An action on the queue "Next Best Station", JSON `{"kind":"next","epoch":0,"channel":3}`; the answer is `{"outcome":...}` (M50, T50.4).
    pub fn sap_action(&mut self, json: &str) -> Result<String, JsError> {
        Ok(self.inner.sap_action(json)?)
    }

    /// The list of the "Stations" card as JSON when it changed since the last call, else an empty string (T49.8; `set_learn` gives the
    /// limits `max_wpm` and `min_snr_db`).
    pub fn take_stations(&mut self) -> String {
        self.inner.take_stations().unwrap_or_default()
    }

    /// A field of the notes was corrected by the operator.
    pub fn edit_note(&mut self, field: &str, text: &str) -> Result<(), JsError> {
        Ok(self.inner.edit_note(field, text)?)
    }

    /// The operator marks the present moment (`bad`, `good` or `note`); returns its stream time.
    pub fn mark(&mut self, kind: &str, text: &str) -> Result<f64, JsError> {
        Ok(self.inner.mark(kind, text)?)
    }

    /// The operator marks the stream time `t` (the time a window was opened, not the time it was saved); returns the time used.
    pub fn mark_at(&mut self, kind: &str, text: &str, t: f64) -> Result<f64, JsError> {
        Ok(self.inner.mark_at(kind, text, t)?)
    }

    /// Part `i` of the session journal (event log, JSON Lines) so far, as bytes; `undefined` after the last one.
    pub fn journal_part(&self, i: usize) -> Option<Vec<u8>> {
        self.inner.journal_part(i)
    }

    /// The size of the session journal, in bytes.
    pub fn journal_size(&self) -> usize {
        self.inner.journal_size()
    }

    /// Whether the journal reached its limit and stopped growing.
    pub fn journal_full(&self) -> bool {
        self.inner.journal_full()
    }

    /// The notes go to the history and a new conversation starts.
    pub fn new_qso(&mut self) {
        self.inner.new_qso();
    }

    /// Swaps the roles of the exchange on the card (T38.19): `channel` is the picked card, or none (the one that spoke last).
    pub fn swap_exchange_roles(&mut self, channel: Option<u32>) {
        self.inner.swap_exchange_roles(channel);
    }

    /// Forgets the text-derived data of the cards.
    pub fn clear_cards(&mut self) {
        self.inner.clear_cards();
    }

    /// The empty cards of every work area, JSON by the name of the area (`Session::emptied_cards`): the last question to a session, it forgets them.
    pub fn emptied_cards(&mut self) -> String {
        self.inner.emptied_cards()
    }

    /// Takes back the last "clear" of the cards; false when there is nothing to take back.
    pub fn undo_clear_cards(&mut self) -> bool {
        self.inner.undo_clear_cards()
    }

    /// The open channels as a JSON array of `{channel, freq_hz, wpm}`.
    pub fn channels_json(&self) -> String {
        self.inner.channels_json()
    }

    /// The bytes for the serial port produced since the last call.
    pub fn take_tnc_bytes(&mut self) -> Vec<u8> {
        self.inner.take_tnc_bytes()
    }

    /// The input peak since the last call, dBFS.
    pub fn level_dbfs(&mut self) -> f32 {
        self.inner.level_dbfs()
    }

    /// Seconds of audio processed so far.
    pub fn stream_time_s(&self) -> f64 {
        self.inner.stream_time_s()
    }
}

/// Checks a configuration JSON; throws with the reason when it is not acceptable.
#[wasm_bindgen]
pub fn check_config(config_json: &str) -> Result<(), JsError> {
    crate::config::parse_config(config_json)?;
    Ok(())
}

/// Whether a decoder of ordinary traffic for one station or, with `many`, for many uses the callsigns of `active-calls.txt` when they are
/// there (T67.68).
#[wasm_bindgen]
pub fn active_calls_for(many: bool) -> bool {
    cw_engine::active_calls_wanted(&cw_engine::ContextProfile::General, many)
}

/// Checks the own callsign the way the alarm does; returns it in upper case ("" for none) or
/// throws when it has no callsign shape.
#[wasm_bindgen]
pub fn check_my_call(call: &str) -> Result<String, JsError> {
    Ok(crate::config::check_my_call(call)?)
}

/// The peak level of a block of samples, dBFS.
#[wasm_bindgen]
pub fn peak_dbfs(samples: &[f32]) -> f32 {
    crate::session::peak_dbfs(samples)
}

/// Version of this build.
#[wasm_bindgen]
pub fn version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

/// Whether this build was compiled with WebAssembly SIMD.
#[wasm_bindgen]
pub fn simd_enabled() -> bool {
    cfg!(target_feature = "simd128")
}

/// Feature frames of 8 kHz audio for one channel (diagnostics, SPEC §9.5).
#[wasm_bindgen]
pub fn diag_features(audio_8k: &[f32], freq_hz: f64) -> Vec<f32> {
    crate::diag::channel_features(audio_8k, freq_hz)
}

/// Largest difference between the model and its reference outputs (diagnostics).
#[wasm_bindgen]
pub fn diag_model_parity(
    meta_json: &str,
    stream_onnx: &[u8],
    feats: &[f32],
    logits: &[f32],
    key: &[f32],
) -> Result<f32, JsError> {
    Ok(crate::diag::model_parity(
        meta_json,
        stream_onnx,
        feats,
        logits,
        key,
    )?)
}

/// The geometry of the waterfall image and its axis, as JSON.
#[wasm_bindgen]
pub fn waterfall_geometry() -> String {
    crate::spectrum::geometry_json()
}

/// The tuning frequency of a click at `frac` (0 to 1 of the image width), Hz.
#[wasm_bindgen]
pub fn waterfall_click_freq(frac: f32) -> f64 {
    crate::spectrum::click_frequency(frac)
}

/// The tuning frequency after one wheel notch, Hz.
#[wasm_bindgen]
pub fn waterfall_wheel_freq(freq_hz: f64, delta: f32, shift: bool) -> f64 {
    crate::spectrum::wheel_frequency(freq_hz, delta, shift)
}

/// The tuning frequency after one wheel notch with the operator's step (`step_hz`), Hz.
#[wasm_bindgen]
pub fn waterfall_wheel_freq_by(freq_hz: f64, delta: f32, step_hz: f64) -> f64 {
    crate::spectrum::wheel_frequency_by(freq_hz, delta, step_hz)
}

/// The names of the list files a contest catalogue (`contests.json`) refers to, as a JSON array.
#[wasm_bindgen]
pub fn contest_list_names(catalogue_json: &str) -> String {
    serde_json::to_string(&crate::contests::list_names(catalogue_json)).unwrap_or_default()
}

/// The contest catalogue for the page as a JSON array; `lists_json` is an object that maps the
/// names of the list files to their text.
#[wasm_bindgen]
pub fn contest_catalogue(catalogue_json: &str, lists_json: &str) -> Result<String, JsError> {
    let lists: std::collections::BTreeMap<String, String> =
        serde_json::from_str(lists_json).map_err(|e| JsError::new(&e.to_string()))?;
    Ok(crate::contests::catalogue_json(catalogue_json, &lists)?)
}

/// What the page does with a file the person chose, by its header (T43.2): `header` is the start of the file (the first
/// `HEADER_PROBE_BYTES`), `file_len` its size, `xattr` the first bytes (at most 1 MiB + 1) of the `<file>.xattr` dump when the person chose one with it: the same rule as the program's
/// decides whether it is used.
/// `as_iq` is "Open as IQ": a file with two channels opens as an IQ recording whatever its marks.
/// Returns JSON: `{"kind":"iq","info":{...}}`, `{"kind":"refused","refusal":{...}}`, `{"kind":"audio"}` (with `problem` when the
/// first bytes say what is wrong with the WAV file, and `iq_offer` when the file can be opened as IQ) or `{"kind":"header_too_long"}`.
#[wasm_bindgen]
pub fn iq_probe(
    header: &[u8],
    file_len: f64,
    name: &str,
    xattr: Option<Vec<u8>>,
    as_iq: bool,
) -> String {
    crate::iqinfo::probe_json(header, file_len, name, xattr.as_deref(), as_iq)
}

/// The index of an IQ file for the wide-band view (see [`crate::wideindex::WideIndex`]).
#[wasm_bindgen]
pub struct WebWideIndex {
    inner: crate::wideindex::WideIndex,
}

#[wasm_bindgen]
impl WebWideIndex {
    /// Starts the index of `bytes` (the file or its first 256 MiB); `center_hz` is the typed centre frequency (NaN: none).
    /// Throws the text of the reader when the bytes are not an IQ file.
    #[wasm_bindgen(constructor)]
    pub fn new(
        bytes: Vec<u8>,
        name: &str,
        xattr: Option<Vec<u8>>,
        center_hz: f64,
    ) -> Result<WebWideIndex, JsError> {
        let text = xattr.map(|b| String::from_utf8_lossy(&b).into_owned());
        let typed = center_hz.is_finite().then_some(center_hz);
        crate::wideindex::WideIndex::new(bytes, name, text.as_deref(), typed)
            .map(|inner| WebWideIndex { inner })
            .map_err(|e| JsError::new(&e))
    }

    /// Reads up to `max_frames` more frames; true when the index is complete.
    pub fn step(&mut self, max_frames: f64) -> bool {
        self.inner.step(max_frames.max(1.0) as u64)
    }

    /// The reason the index failed, empty when it did not.
    pub fn error(&self) -> String {
        self.inner.error().to_string()
    }

    /// The share `0..=1` of the fragment that is read.
    pub fn progress(&self) -> f64 {
        self.inner.progress()
    }

    /// The extent and the state of the index, JSON.
    pub fn extent(&self) -> String {
        self.inner.extent_json()
    }

    /// Draws a view from what is stored; false when it is not valid. `plane` 0 is the mean, 1 the peak.
    #[allow(clippy::too_many_arguments)]
    pub fn render(
        &mut self,
        t0: f64,
        t1: f64,
        f0: f64,
        f1: f64,
        px_time: u32,
        px_freq: u32,
        plane: u8,
    ) -> bool {
        self.inner.render(t0, t1, f0, f1, px_time, px_freq, plane)
    }

    /// Prepares the detail of a short view that the stored levels do not draw finely enough; false when none is needed.
    #[allow(clippy::too_many_arguments)]
    pub fn detail_begin(
        &mut self,
        t0: f64,
        t1: f64,
        f0: f64,
        f1: f64,
        px_time: u32,
        px_freq: u32,
        plane: u8,
    ) -> bool {
        self.inner
            .detail_begin(t0, t1, f0, f1, px_time, px_freq, plane)
    }

    /// Computes up to `max_rows` more rows of the detail; true when the grid is complete.
    pub fn detail_step(&mut self, max_rows: u32) -> bool {
        self.inner.detail_step(max_rows)
    }

    /// Rows of the detail done and rows to do, as `[done, total]`.
    pub fn detail_progress(&self) -> Vec<f64> {
        let (d, t) = self.inner.detail_progress();
        vec![d as f64, t as f64]
    }

    /// Drops the detail that is being computed.
    pub fn detail_cancel(&mut self) {
        self.inner.detail_cancel();
    }

    /// Width of the last grid in pixels.
    pub fn grid_w(&self) -> u32 {
        self.inner.grid_w()
    }

    /// Height of the last grid in pixels.
    pub fn grid_h(&self) -> u32 {
        self.inner.grid_h()
    }

    /// Whether the last grid is as fine as the pixels ask.
    pub fn grid_exact(&self) -> bool {
        self.inner.grid_exact()
    }

    /// The codes of the last grid.
    pub fn grid_codes(&self) -> Vec<u8> {
        self.inner.grid_codes()
    }

    /// How busy every row of the last grid is (-1 for a gap), for the map.
    pub fn grid_occupancy(&self) -> Vec<f32> {
        self.inner.grid_occupancy()
    }

    /// The noise level of every row of the last grid, dB.
    pub fn grid_floor(&self) -> Vec<f32> {
        self.inner.grid_floor()
    }

    /// The peak level of every row of the last grid, dB.
    pub fn grid_peak(&self) -> Vec<f32> {
        self.inner.grid_peak()
    }
}

/// The rules of the wide-band view (zoom, pan, axes): JSON request in, JSON answer out (see [`crate::wideindex::wide_call`]).
#[wasm_bindgen]
pub fn wide_call(request: &str) -> String {
    crate::wideindex::wide_call(request)
}

/// The scan and decoding of the file of a wide-band index, in steps (see [`crate::iqjob::IqJobRun`]), and the playback of its results
/// into a session.
#[wasm_bindgen]
pub struct WebIqJob {
    inner: crate::iqjob::IqJobRun,
}

#[wasm_bindgen]
impl WebIqJob {
    /// Starts a job on the (complete) index for the stretch `from_s`..`to_s` (NaN: unlimited) and the baseband band
    /// `band_lo`..`band_hi` Hz (NaN: all), with the model and the context of `config_json` as a session has them. Throws the reason.
    #[wasm_bindgen(constructor)]
    pub fn new(
        index: &WebWideIndex,
        assets: &WebAssets,
        config_json: &str,
        from_s: f64,
        to_s: f64,
        band_lo: f64,
        band_hi: f64,
    ) -> Result<WebIqJob, JsError> {
        let config = crate::config::parse_config(config_json)?;
        let band = (band_lo.is_finite() && band_hi.is_finite()).then_some((band_lo, band_hi));
        crate::iqjob::IqJobRun::new(&index.inner, &assets.inner, &config, from_s, to_s, band)
            .map(|inner| WebIqJob { inner })
            .map_err(|e| JsError::new(&e))
    }

    /// Works on about `max_frames` frames; the state as JSON.
    pub fn step(&mut self, max_frames: f64) -> String {
        self.inner.step(max_frames.max(1.0) as u64)
    }

    /// The centre frequency typed for a file that has none, Hz (NaN: none): the tracks and the next plan have the radio frequencies of it.
    pub fn set_center(&mut self, center_hz: f64) {
        self.inner
            .set_center(center_hz.is_finite().then_some(center_hz));
    }

    /// Stops the job (what was decoded stays).
    pub fn abort(&mut self) {
        self.inner.abort();
    }

    /// The state as JSON.
    pub fn state(&self) -> String {
        self.inner.state_json()
    }

    /// The decoded tracks as a JSON array (`iq scan` lines).
    pub fn tracks(&self) -> String {
        self.inner.tracks_json()
    }

    /// The time up to which the playback may go (seconds; negative infinity-safe: `1e300` once it ended).
    pub fn playable_until(&self) -> f64 {
        let t = self.inner.playable_until();
        if t.is_finite() {
            t
        } else {
            1e300
        }
    }

    /// Makes a new plan when there is more to play; true when it did.
    pub fn replan(&mut self, max_channels: u32) -> bool {
        self.inner.replan(max_channels as usize)
    }

    /// True (once) when the last plan has events before the time the playback was at: the page must make the session anew and play again.
    pub fn take_stale(&mut self) -> bool {
        self.inner.take_stale()
    }

    /// The first and the last time of the plan as `[start, end]` JSON, `null` before a plan.
    pub fn plan_span(&self) -> String {
        match self.inner.plan_span() {
            Some((a, b)) => format!("[{a},{b}]"),
            None => "null".to_string(),
        }
    }

    /// Plays the plan up to `t_s` into `session`; the answer is the JSON of the events for the page.
    pub fn play_into(&mut self, session: &mut WebSession, t_s: f64) -> String {
        self.inner.play_into(&mut session.inner, t_s)
    }

    /// Back to the start of the plan.
    pub fn rewind(&mut self) {
        self.inner.rewind();
    }

    /// Whether the whole plan has been played.
    pub fn finished(&self) -> bool {
        self.inner.finished()
    }
}

/// The listening to one track of the file of a wide-band index (see [`crate::iqlisten::ListenRun`]).
#[wasm_bindgen]
pub struct WebListener {
    inner: crate::iqlisten::ListenRun,
}

#[wasm_bindgen]
impl WebListener {
    /// Listens to the baseband frequency `bb_hz` from `start_s` seconds, tone `pitch_hz`, filter `width_hz` wide. Throws the reason.
    #[wasm_bindgen(constructor)]
    pub fn new(
        index: &WebWideIndex,
        bb_hz: f64,
        start_s: f64,
        pitch_hz: f64,
        width_hz: f64,
    ) -> Result<WebListener, JsError> {
        crate::iqlisten::ListenRun::new(&index.inner, bb_hz, start_s, pitch_hz, width_hz)
            .map(|inner| WebListener { inner })
            .map_err(|e| JsError::new(&e))
    }

    /// Up to `max` samples of 8 kHz audio; fewer at the end of the file. Throws the reason.
    pub fn read(&mut self, max: u32) -> Result<Vec<f32>, JsError> {
        self.inner.read(max as usize).map_err(|e| JsError::new(&e))
    }

    /// The time of the file the next audio is from, seconds.
    pub fn position_s(&self) -> f64 {
        self.inner.position_s()
    }

    /// Whether the audio has come to the end of the file.
    pub fn finished(&self) -> bool {
        self.inner.finished()
    }
}

/// The sound of a selection of the waterfall (M50, T50.7): the same `cw_stretch::magnify::render` the program runs. `clip` holds the selection with a
/// margin before it (`lead` samples) and after it; `len` is the length of the selection; the band is `f_lo`..`f_hi` Hz; `tone` is the pitch to play
/// (NaN: the band as it is); `speed` is 1, 0.75, 0.5 or 0.35. Returns the sound to play (8 kHz).
#[wasm_bindgen]
pub fn magnify_render(
    clip: &[f32],
    lead: u32,
    len: u32,
    f_lo: f64,
    f_hi: f64,
    tone: f64,
    speed: f64,
) -> Vec<f32> {
    cw_stretch::magnify::render(
        clip,
        lead as usize,
        len as usize,
        f_lo,
        f_hi,
        tone.is_finite().then_some(tone),
        speed,
    )
    .play
}

/// The time stretch of the slow replay of the Learn area (T49.5): the same `cw_stretch::Stretcher` the program runs.
#[wasm_bindgen]
pub struct WebStretcher {
    inner: cw_stretch::Stretcher,
}

#[wasm_bindgen]
impl WebStretcher {
    /// A stretcher at `speed` (0.2 to 2; 0.5 is half speed) for input whose first sample has the number `origin`.
    #[wasm_bindgen(constructor)]
    pub fn new(speed: f64, origin: f64) -> WebStretcher {
        WebStretcher {
            inner: cw_stretch::Stretcher::new(speed, origin.max(0.0) as u64),
        }
    }

    /// Takes the next 8 kHz samples; returns the stretched sound that is ready (empty while it waits for more).
    pub fn push(&mut self, input: &[f32]) -> Vec<f32> {
        let mut out = Vec::new();
        self.inner.push(input, &mut out);
        out
    }

    /// The number of the input sample that the next output sample belongs to.
    pub fn source_pos(&self) -> f64 {
        self.inner.source_pos()
    }
}

/// Farnsworth in the replay of the Learn area (T49.20): the same `cw_stretch::Farnsworth` the program runs, before the stretcher.
#[wasm_bindgen]
pub struct WebFarnsworth {
    inner: cw_stretch::Farnsworth,
}

#[wasm_bindgen]
impl WebFarnsworth {
    /// A stream with an empty plan (it passes the sound as it is).
    #[wasm_bindgen(constructor)]
    pub fn new() -> WebFarnsworth {
        WebFarnsworth {
            inner: cw_stretch::Farnsworth::new(),
        }
    }

    /// Replaces the plan: a flat list `[start, end, extra, ...]` of source samples (`WebSession::farnsworth_plan`).
    pub fn set_plan(&mut self, flat: &[f64]) {
        let plan = flat
            .as_chunks::<3>()
            .0
            .iter()
            .filter(|c| c.iter().all(|x| x.is_finite() && *x >= 0.0) && c[1] > c[0])
            .map(|c| cw_stretch::farnsworth::Gap {
                start: c[0] as u64,
                end: c[1] as u64,
                extra: c[2] as u64,
            })
            .collect();
        self.inner.set_plan(plan);
    }

    /// Takes the source samples `input`, the first of them number `src`; returns the output that is ready.
    pub fn push_at(&mut self, src: f64, input: &[f32]) -> Vec<f32> {
        let mut out = Vec::new();
        self.inner.push_at(src.max(0.0) as u64, input, &mut out);
        out
    }

    /// The output samples given so far.
    pub fn out_len(&self) -> f64 {
        self.inner.out_len() as f64
    }

    /// The places in the output between `from` and `to` where the map to the source changes, flat `[fo, src, flat, ...]` (`flat` 1 where the
    /// source stands still).
    pub fn marks(&self, from: f64, to: f64) -> Vec<f64> {
        self.inner
            .marks(from, to)
            .iter()
            .flat_map(|m| [m.fo, m.src, if m.flat { 1.0 } else { 0.0 }])
            .collect()
    }

    /// The source sample heard at output sample `fo`.
    pub fn to_source(&self, fo: f64) -> f64 {
        self.inner.to_source(fo)
    }
}

impl Default for WebFarnsworth {
    fn default() -> Self {
        Self::new()
    }
}

/// The own tone of the Learn area (T49.10): the same `cw_stretch::ToneShifter` the program runs. The page plays the sound with its own port of the
/// code in the audio worklet (`web/tone-shift.js`); this binding is for the test that compares the two.
#[wasm_bindgen]
pub struct WebToneShifter {
    inner: cw_stretch::ToneShifter,
}

#[wasm_bindgen]
impl WebToneShifter {
    /// A shifter that does nothing until it knows a station and a tone.
    #[wasm_bindgen(constructor)]
    pub fn new() -> WebToneShifter {
        WebToneShifter {
            inner: cw_stretch::ToneShifter::new(),
        }
    }

    /// The tone of the station, Hz (NaN: none, the sound is played as it is).
    pub fn set_station(&mut self, hz: f64) {
        self.inner.set_station(Some(hz).filter(|f| f.is_finite()));
    }

    /// The tone to play, Hz (NaN: none).
    pub fn set_target(&mut self, hz: f64) {
        self.inner.set_target(Some(hz).filter(|f| f.is_finite()));
    }

    /// Forgets the history of the filter.
    pub fn reset(&mut self) {
        self.inner.reset();
    }

    /// Shifts the samples; returns the shifted ones.
    pub fn process(&mut self, input: &[f32]) -> Vec<f32> {
        let mut out = input.to_vec();
        self.inner.process(&mut out);
        out
    }
}

impl Default for WebToneShifter {
    fn default() -> Self {
        Self::new()
    }
}
