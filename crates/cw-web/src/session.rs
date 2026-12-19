//! One decoding session: audio in, JSON events and serial-port bytes out.

use crate::assets::Assets;
use crate::cards::{note_field, Cards};
use crate::config::{check_my_call, check_view, parse_view, WebMode};
use crate::config::{parse_config, WebConfig, WebDecoder};
use crate::error::WebError;
use crate::journal::{Journal, LIMIT_BYTES};
use crate::json::{channels_to_json, event_to_json, join_objects, mycall_json, paragraph_json};
use crate::paragraphs::ParagraphTracker;
use crate::senders::{sender_json, SenderTracker};
use crate::spectrum::SpectrumRows;
use crate::words::{words_json, Word, WordTracker};
use cw_core::token::{token_str, SPACE};
use cw_engine::engine::peak_dbfs as engine_peak_dbfs;
use cw_engine::text_sink::{finish_line, write_event, write_tick};
use cw_engine::{
    scorer_from_parts_with_words, AsciiLineSink, ChannelInfo, ContextConfig, DecoderKind, Engine,
    EngineConfig, EngineEvent, EngineParts, Mode, StreamOffsets,
};
use cw_lang::alert::AlertCenter;
use cw_lang::cty::CtyTable;
use cw_lang::CallBook;
use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;

/// The level of the loudest sample of `samples` in dBFS (full scale 1.0 = 0 dBFS), at least -120.
/// Non-finite samples are ignored; an empty block is silence.
pub fn peak_dbfs(samples: &[f32]) -> f32 {
    let peak = samples
        .iter()
        .filter(|x| x.is_finite())
        .fold(0.0f32, |m, x| m.max(x.abs()));
    engine_peak_dbfs(peak)
}

/// Closed channels whose per-channel data (words for revisions, paragraph, frequency) is kept
///. Channel ids are never reused and the engine sends a
/// channel's revisions before its `ChannelClosed`, so nothing reads this data afterwards except
/// the callsign matcher's tick, which looks up the frequency of a hit of a channel that closed
/// seconds ago; 64 channels cover that with a wide margin. The data of open channels is never
/// dropped (there are at most `max_channels` of them).
pub const MAX_CLOSED_CHANNELS_KEPT: usize = 64;

/// A decoding session over [`Engine`]. The page pushes audio blocks of any length; the session
/// returns events as JSON and collects the bytes for the serial port (the raw text, lines ended
/// with CRLF, as `cw-cli decode --tnc-port` writes it).
pub struct Session {
    engine: Engine,
    decoder: WebDecoder,
    sink: AsciiLineSink,
    tnc_requested: bool,
    tnc_enabled: bool,
    tnc: Vec<u8>,
    events: Vec<EngineEvent>,
    spectrum: SpectrumRows,
    paragraphs: ParagraphTracker,
    words: WordTracker,
    alert: AlertCenter,
    cards: Cards,
    my_call: String,
    /// The watched callsigns as given (K4); kept to configure them again when the own one changes.
    watch_calls: Vec<String>,
    journal: Journal,
    senders: SenderTracker,
    /// When the operator transmitted (the page's PTT of the radio, T40.9): what is decoded then raises no alarm and makes no card or chip.
    tx: cw_lang::txgate::TxGate,
    /// The feed of spots for the logger (M41, T41.7c); `None` while the page has not asked for it.
    spots: Option<crate::spots::WebSpots>,
    book: Option<CallBook>,
    anchor_unix_s: Option<f64>,
    freqs: BTreeMap<u32, f64>,
    /// The receive frequency the session was started or last configured with (a change retunes the cards, CRB2-1).
    rx_hz: f64,
    closed: VecDeque<u32>,
    max_closed_kept: usize,
    next_tick_s: f64,
    peak: f32,
    finished: bool,
    /// Time and id shift of the current engine (it is replaced when the context changes).
    offsets: StreamOffsets,
    /// The time of the file a playback of IQ results is at (T43.5): then the session has no audio and this is its clock.
    play_time_s: Option<f64>,
    /// The learning view (M49): the reveal logic shared with the program (`cw_lang::reveal`).
    learn: LearnState,
    /// The Contest Radar (M50, T50.1 and T50.2): the stations of the received slice, from the same events as the cards; read only.
    radar: cw_lang::radar::RadarBoard,
    /// Smart S&P and the queue "Next Best Station" over the rows of the radar (M50, T50.3 and T50.4).
    sap: cw_lang::sap::SapBoard,
    /// The radar is fed (the work area is the Contest); a board that is off keeps nothing and the page gets no list.
    radar_on: bool,
    /// The JSON of the last list taken (a list is sent only when it changed).
    radar_json: String,
}

/// The snapshot of the learning view as the page gets it: the rows of `cw_lang::reveal` and, for each, the words that have an explanation
/// in the glossary (T49.7): `{"channel":…,"rows":[{"t_start":…,"raw":[…],"terms":[{"from":0,"to":2,"term":"CQ"}],"origins":[…]}]}`. Only words of
/// which every letter is revealed are in `terms`, so no hidden letter reaches the page; the page leaves out a word that it draws with a `?`.
/// `repeat` (T49.14) is the count of a repeated over (2 or more) and `held` says its text is hidden until "Show all" (`cw_lang::repeat`).
/// `origins` (T49.13) are the callsigns of the row with their country, zone, prefix and suffix (`cw_lang::origin`); a hint has the country only.
fn learn_snapshot_json(
    snap: &cw_lang::reveal::LearnSnapshot,
    origins: Vec<Vec<cw_lang::origin::Origin>>,
    notes: &[cw_lang::repeat::RowNote],
) -> Option<String> {
    #[derive(serde::Serialize)]
    struct Row<'a> {
        t_start: f64,
        raw: &'a [cw_lang::reveal::LearnItem],
        terms: Vec<cw_lang::glossary::TermSpan>,
        origins: Vec<cw_lang::origin::Origin>,
        repeat: Option<u32>,
        held: bool,
    }
    #[derive(serde::Serialize)]
    struct Snap<'a> {
        channel: u32,
        rows: Vec<Row<'a>>,
    }
    let no_marking = cw_lang::glossary::Policy {
        unreadable_below: None,
    };
    let out = Snap {
        channel: snap.channel,
        rows: snap
            .rows
            .iter()
            .zip(origins)
            .zip(notes)
            .map(|((r, origins), note)| Row {
                t_start: r.t_start,
                raw: &r.raw,
                terms: cw_lang::glossary::spans(&r.raw, no_marking),
                origins,
                repeat: note.repeat,
                held: note.held,
            })
            .collect(),
    };
    serde_json::to_string(&out).ok()
}

/// The most key-down stretches held until the page takes them (T49.6).
const MAX_PENDING_RUNS: usize = 4000;

/// The settings of the learning view and its model.
struct LearnState {
    model: cw_lang::reveal::LearnModel,
    /// The view is on (the page is in the Learn area).
    on: bool,
    /// The channel followed; `None` = the one that spoke last.
    channel: Option<u32>,
    /// The JSON of the last snapshot taken (a snapshot is sent only when it changed).
    last_json: String,
    /// The stream time of the sound that is heard while it is a replay or a pause (T49.4): the text shows what the sound has
    /// reached. `None` while the sound is live.
    view_time: Option<f64>,
    /// The bar of the key pattern is asked for (T49.6): the engine reports the key-down stretches while the view is on too.
    keys: bool,
    /// The stretches since the last `take_keyruns`: `(channel, start, end)` in stream time.
    runs: Vec<(u32, f64, f64)>,
    /// The "Stations" card (T49.8): the light of every open channel, fed by the status events (every 0.5 s, so three statuses are 1.5 s).
    stations: cw_lang::station_grade::StationBoard,
    /// The JSON of the last list taken (a list is sent only when it changed).
    stations_json: String,
    /// The quiz after an exchange is on (T49.12; off until the page asks).
    quiz_on: bool,
    /// The quiz of the Learn area: the question that is open (T49.12); nothing of it is saved.
    quiz: cw_lang::quiz::QuizModel,
    /// The JSON of the last question taken (`null` when none is shown); sent only when it changed.
    quiz_json: String,
    /// The callsign the rows keep masked while a question is open (T56.3).
    quiz_hold: Option<String>,
    /// The country list for the line "where from" (T49.13), the same as the cards use.
    cty: Option<Arc<CtyTable>>,
    /// The line "where from" is on (T49.13; on until the page says otherwise, as in the program).
    origin_on: bool,
    /// The hint: the country of a callsign that is still hidden (T49.13; off by default).
    origin_hint: bool,
    /// Characters below this confidence are drawn as `?` by the page (the page's `UNREADABLE_BELOW`), so a callsign that has one is not sure.
    unreadable_below: Option<f32>,
    /// Repeats of an over are counted and held (T49.14; on until the page says otherwise, as in the program).
    repeats_on: bool,
    /// The chain of overs of each channel (T49.14).
    repeats: cw_lang::repeat::RepeatTracker,
    /// The trace of speed and strength is asked for (T49.15; on until the page says otherwise, as in the program).
    trace_on: bool,
    /// The speed and strength of the channels in time (T49.15).
    trace: cw_lang::trace::TraceBoard,
    /// The JSON of the last trace taken (`null` when none is shown); sent only when it changed.
    trace_json: String,
    /// The class of the hand of the operator is asked for (T49.17; off until the page asks, because it makes the engine report the key-down
    /// stretches).
    hand_on: bool,
    /// The key-down stretches of the channels for the class of the hand (T49.17).
    hand_runs: cw_lang::keybar::KeyBar,
    /// The JSON of the last class taken (`null` when none is shown); sent only when it changed.
    hand_json: String,
    /// The Farnsworth factor of the replay (T49.20; 1 = off). While it is above 1 the engine reports the key-down stretches and they are
    /// kept in `gap_runs`, from which [`WebSession::farnsworth_plan`] makes the gaps to lengthen.
    farns: f64,
    /// The key-down stretches of the channels for the Farnsworth plan (T49.20).
    gap_runs: cw_lang::keybar::KeyBar,
    /// Counts the stretches taken in for the plan, so that the worker makes a new plan only when something came.
    gap_version: u32,
}

/// What the engine of a session is made of: its configuration and the loaded data (the model, the
/// scorer of the context, the callsign book, the country table).
fn engine_setup(
    config: &WebConfig,
    assets: &Assets,
) -> Result<(EngineConfig, EngineParts), WebError> {
    config.validate()?;
    let mut parts = EngineParts::default();
    let decoder = match config.decoder {
        // RTTY runs through `EngineConfig.rtty`; the CW decoder is not built then
        WebDecoder::Rtty | WebDecoder::Classic => DecoderKind::Classic,
        WebDecoder::Neural => {
            parts.model = Some(Arc::new(assets.model()?));
            // the path is never read: the model comes from `parts`
            DecoderKind::Neural {
                model_dir: "<memory>".into(),
            }
        }
    };
    let cty = assets.cty_table()?.map(Arc::new);
    let rtty = (config.decoder == WebDecoder::Rtty).then(|| config.rtty_config());
    if rtty.is_some() {
        // RTTY has no context, but the callsign book gives the callsign candidates their marks (T52.4); without a book none
        parts.book = assets.book().map(Arc::new);
    }
    let context = match (&config.context, &rtty) {
        // no context revisions for RTTY yet
        (Some(c), None) => {
            let mut cc = ContextConfig {
                lm_path: "<memory>".into(),
                scp_path: None,
                lm_weight: c.lm_weight,
                call_bonus: c.call_bonus,
                profile: c.profile.clone(),
                cty_path: None,
                length_bonus: c.length_bonus,
                beam: c.beam,
                n_best: c.n_best,
                lm_mode: c.lm_mode,
                memory: c.memory,
                rolling: c.rolling,
                words_path: None,
                abbrev_path: None,
                word_bonus: 0.0,
                word_letter_bonus: 0.0,
            };
            // the configuration of T48.8 (T48.10): the general profile with the segments, the page's choice
            let mut words = None;
            if c.rolling
                && c.rolling_preset
                && matches!(c.profile, cw_engine::ContextProfile::General)
            {
                words = assets.word_list()?.map(Arc::new);
                let path = |on: bool| on.then(|| std::path::PathBuf::from("<memory>"));
                cc = cw_engine::rolling_context(
                    cc,
                    "<memory>".into(),
                    path(words.is_some()),
                    path(words.is_some() && assets.abbrev.is_some()),
                );
            }
            let book = assets.book();
            parts.scorer = Some(scorer_from_parts_with_words(
                &cc,
                assets.lm()?,
                book.as_ref(),
                words,
            )?);
            parts.book = book.map(Arc::new);
            parts.cty = cty.clone();
            Some(cc)
        }
        _ => None,
    };
    let engine_config = EngineConfig {
        rtty,
        sample_rate: config.sample_rate,
        mode: config.engine_mode(),
        decoder,
        afc: config.afc,
        emit_spectrum: true,
        capture_features: false,
        context,
    };
    Ok((engine_config, parts))
}

/// The country list the card checks the zone with as the field is read: only where the engine's zone check runs too, which
/// needs the neural decoder and a contest profile with a CQ zone (`engine.rs`: no scorer, no check for the classic one), so
/// that the card never warns where the text does not (L7-U4, L8-a5).
pub(crate) fn zone_list_for(
    config: &WebConfig,
    cty: &Option<Arc<CtyTable>>,
) -> Option<Arc<CtyTable>> {
    match &config.context {
        Some(c)
            if config.decoder == WebDecoder::Neural
                && matches!(&c.profile, cw_engine::ContextProfile::Contest { exchange } if exchange.has_cq_zone()) =>
        {
            cty.clone()
        }
        _ => None,
    }
}

/// The areas that have the Radar card and the queue: the Contest and the DX area (T50.10, P6; the program's `run::radar_area`).
fn radar_area(w: cw_lang::workspace::Workspace) -> bool {
    matches!(
        w,
        cw_lang::workspace::Workspace::Contest | cw_lang::workspace::Workspace::Dx
    )
}

impl Session {
    /// Creates a session. The neural decoder needs the model in `assets`; context needs the
    /// language model too. Nothing is read from a file.
    pub fn new(config: &WebConfig, assets: &Assets) -> Result<Self, WebError> {
        let (engine_config, parts) = engine_setup(config, assets)?;
        let cty = assets.cty_table()?.map(Arc::new);
        let cty_for_learn = cty.clone();
        let book = assets.book();
        let mut alert = AlertCenter::default();
        alert.configure(
            config.my_call.as_deref().unwrap_or(""),
            config.alert_near,
            config.alert_partial,
            book.as_ref(),
        );
        alert.configure_watch(&config.watch_calls, book.as_ref());
        alert.set_quiet(&config.watch_quiet);
        let engine = Engine::with_parts(engine_config, parts)?;
        // one text stream per port: not in `multi` (SPEC §14)
        let tnc_enabled = config.tnc && !matches!(config.engine_mode(), Mode::Multi { .. });
        // the card checks the zone as the field is read where the engine's zone check runs too (L7-U4)
        let zone_list = zone_list_for(config, &cty);
        let mut session = Session {
            engine,
            decoder: config.decoder,
            sink: AsciiLineSink::new(),
            tnc_requested: config.tnc,
            tnc_enabled,
            tnc: Vec::new(),
            events: Vec::new(),
            spectrum: SpectrumRows::default(),
            paragraphs: ParagraphTracker::new(config.anchor_unix_s),
            words: WordTracker::default(),
            alert,
            cards: Cards::new(
                config.workspace,
                config.exchange.clone(),
                config
                    .dx_call
                    .clone()
                    .filter(|c| !c.trim().is_empty())
                    .map(|c| c.trim().to_uppercase()),
                config.my_call.as_deref().unwrap_or(""),
                config.anchor_unix_s,
                cty,
            ),
            journal: Journal::new(
                config.sample_rate,
                match config.mode {
                    WebMode::Fixed => "fixed",
                    WebMode::Single => "single",
                    WebMode::Multi => "multi",
                },
                match config.decoder {
                    WebDecoder::Neural => "neural",
                    WebDecoder::Rtty => "rtty",
                    WebDecoder::Classic => "classic",
                },
                config.anchor_unix_s,
                LIMIT_BYTES,
            ),
            watch_calls: config.watch_calls.clone(),
            my_call: config
                .my_call
                .as_deref()
                .unwrap_or("")
                .trim()
                .to_uppercase(),
            senders: SenderTracker::new(config.my_call.as_deref().unwrap_or("")),
            tx: cw_lang::txgate::TxGate::new(),
            spots: None,
            book,
            anchor_unix_s: config.anchor_unix_s,
            freqs: BTreeMap::new(),
            rx_hz: config.freq_hz,
            closed: VecDeque::new(),
            max_closed_kept: MAX_CLOSED_CHANNELS_KEPT,
            next_tick_s: 0.5,
            peak: 0.0,
            finished: false,
            offsets: StreamOffsets::default(),
            play_time_s: None,
            learn: LearnState {
                model: cw_lang::reveal::LearnModel::new(cw_lang::reveal::RevealConfig::default()),
                on: false,
                channel: None,
                last_json: String::new(),
                view_time: None,
                keys: false,
                runs: Vec::new(),
                stations: cw_lang::station_grade::StationBoard::default(),
                stations_json: String::new(),
                quiz_on: false,
                quiz: cw_lang::quiz::QuizModel::new(),
                quiz_json: "null".to_string(),
                quiz_hold: None,
                cty: cty_for_learn,
                origin_on: true,
                origin_hint: false,
                repeats_on: true,
                repeats: cw_lang::repeat::RepeatTracker::new(),
                trace_on: true,
                trace: cw_lang::trace::TraceBoard::new(),
                trace_json: String::new(),
                hand_on: false,
                hand_runs: cw_lang::keybar::KeyBar::new(),
                hand_json: String::new(),
                farns: 1.0,
                gap_runs: cw_lang::keybar::KeyBar::new(),
                gap_version: 0,
                unreadable_below: Some(0.3),
            },
            radar: cw_lang::radar::RadarBoard::new(),
            sap: cw_lang::sap::SapBoard::new(),
            radar_on: radar_area(config.workspace),
            radar_json: String::new(),
        };
        session.radar_rtty(config);
        session.radar.configure(
            config.exchange.clone(),
            config.my_call.as_deref().unwrap_or(""),
        );
        session.cards.set_zone_list(zone_list);
        session.cards.set_collect_channels(config.collect_channels);
        session.cards.set_per_channel(config.per_channel);
        session
            .cards
            .set_card_engine(cw_lang::qso::CardEngine::from_flag(&config.card));
        Ok(session)
    }

    /// Feeds a block of mono audio at the configured rate (any length, also 1 sample) and
    /// returns the events it produced as a JSON array. After [`Session::finish`] the audio is
    /// dropped and the result is `[]`.
    pub fn push_audio(&mut self, audio: &[f32]) -> String {
        if self.finished {
            return "[]".to_string();
        }
        self.peak = self.peak.max(
            audio
                .iter()
                .filter(|x| x.is_finite())
                .fold(0.0f32, |m, x| m.max(x.abs())),
        );
        self.events.clear();
        self.engine.push_audio(audio, &mut self.events);
        self.offsets.shift(&mut self.events);
        self.feed_sink(false);
        self.events_json()
    }

    /// Ends the stream: flushes the decoders, closes the channels and ends the text line.
    /// Returns the remaining events as a JSON array. Calling it again returns `[]`.
    pub fn finish(&mut self) -> String {
        if self.finished {
            return "[]".to_string();
        }
        self.finished = true;
        self.events.clear();
        self.engine.finish(&mut self.events);
        self.offsets.shift(&mut self.events);
        self.feed_sink(true);
        let json = self.events_json();
        // after the last characters were fed: the learning view shows the tail it was still hiding (M49)
        self.learn.model.stop();
        // the stream time stops: an open question would never expire and its callsign would stay masked in the last rows (T56.2)
        self.learn.quiz.dismiss();
        self.learn.quiz_hold = None;
        self.learn.last_json.clear();
        json
    }

    /// The receive frequency `hz`: when it differs from the one the session has, the cards are retuned (CRB2-1) and it is kept.
    fn retune_if_moved(&mut self, hz: f64) {
        if (hz - self.rx_hz).abs() > f64::EPSILON {
            self.cards.retune();
            self.radar.reset();
            self.rx_hz = hz;
        }
    }

    /// Switches the channel mode or the frequency while running: all channels are closed (the
    /// text line ends) and the mode of `config_json` starts. Only `mode`, `freq_hz`,
    /// `capture_hz`, `max_channels` and `tnc` of the configuration are used; the rest (rate,
    /// decoder, AFC, context) needs a new session. RTTY also applies its tone and baud settings. Returns the events as a JSON array.
    pub fn set_mode(&mut self, config_json: &str) -> Result<String, WebError> {
        let config = parse_config(config_json)?;
        if self.finished {
            return Err(WebError::Config("the session has ended".into()));
        }
        let rtty = self.decoder == WebDecoder::Rtty;
        if rtty != (config.decoder == WebDecoder::Rtty) {
            return Err(WebError::Config("restart to change decoder".into()));
        }
        self.events.clear();
        if rtty {
            self.engine
                .tune_rtty(config.rtty_config(), &mut self.events)?;
        } else {
            self.engine.set_mode(config.engine_mode(), &mut self.events);
        }
        // after the change of mode, so that a refused RTTY setting leaves the card as it was (round 2 CRB3-10)
        self.retune_if_moved(config.freq_hz);
        self.radar_rtty(&config);
        self.offsets.shift(&mut self.events);
        self.tnc_requested = config.tnc;
        self.tnc_enabled = config.tnc && !matches!(config.engine_mode(), Mode::Multi { .. });
        self.feed_sink(false);
        Ok(self.events_json())
    }

    /// Replaces the decoding context while running (the profile of the work area changed): the
    /// engine is rebuilt with the new scorer, its open channels end (the text line ends) and start
    /// again; times and channel ids go on, and everything the session collected (words, senders,
    /// alarms, cards, the journal) stays. Only the context part of the configuration is used, plus
    /// the mode, the frequency, the capture range and the channel count, which the new engine
    /// starts with. Returns the events as a JSON array. The decoder (neural or classic, RTTY or CW)
    /// cannot change here: that needs a new session. Without the data the context needs, the
    /// session stays as it was and the error says what is missing.
    pub fn set_context(&mut self, config_json: &str, assets: &Assets) -> Result<String, WebError> {
        let config = parse_config(config_json)?;
        if self.finished {
            return Err(WebError::Config("the session has ended".into()));
        }
        if config.decoder != self.decoder {
            return Err(WebError::Config("restart to change decoder".into()));
        }
        let (engine_config, parts) = engine_setup(&config, assets)?;
        let new = Engine::with_parts(engine_config, parts)?;
        self.retune_if_moved(config.freq_hz);
        self.events.clear();
        self.engine.finish(&mut self.events);
        self.offsets.shift(&mut self.events);
        self.offsets.advance(self.engine.stream_time_s());
        self.engine = new;
        self.sync_key_runs();
        let from = self.events.len();
        self.engine.push_audio(&[], &mut self.events);
        self.offsets.shift(&mut self.events[from..]);
        self.tnc_requested = config.tnc;
        self.tnc_enabled = config.tnc && !matches!(config.engine_mode(), Mode::Multi { .. });
        // the context changed: the card's early zone check follows the engine's (L8-a5)
        let cty = assets.cty_table()?.map(Arc::new);
        self.cards.set_zone_list(zone_list_for(&config, &cty));
        self.feed_sink(false);
        Ok(self.events_json())
    }

    /// The open channels with the ids the events carry (also the key silence of each, T38.6).
    pub fn channels(&self) -> Vec<ChannelInfo> {
        let mut channels = self.engine.channels_shown();
        for c in &mut channels {
            c.channel = c.channel.saturating_add(self.offsets.id_offset);
        }
        channels
    }

    /// The events of the last engine call as the page's JSON array, with the start of a
    /// paragraph (T18.2) put before the first letter of each.
    fn events_json(&mut self) -> String {
        let events = std::mem::take(&mut self.events);
        let mut out: Vec<String> = Vec::new();
        for e in &events {
            self.journal.event(e);
            self.feed_learn(e);
            // spots are for CW: the characters of an RTTY channel are no callsigns of a CW signal on this frequency
            if let (Some(sp), true) = (self.spots.as_mut(), self.decoder != WebDecoder::Rtty) {
                let tx = &self.tx;
                sp.event(e, |t| tx.covers(t));
            }
            // events that have no JSON of their own feed the cards
            // (not one read while the operator transmitted: the own CQ makes no card, T40.9)
            if let EngineEvent::CallCandidate(c) = e {
                if !self.tx.overlaps(c.t_first, c.t_last) {
                    self.cards.on_call(c);
                    if self.radar_on {
                        self.radar.on_call(c);
                    }
                }
            }
            let Some(json) = event_to_json(e) else {
                continue;
            };
            match e {
                EngineEvent::ChannelOpened {
                    channel, freq_hz, ..
                } => {
                    self.freqs.insert(*channel, *freq_hz);
                    self.cards.set_channel_freq(*channel, *freq_hz);
                    if self.radar_on {
                        if let EngineEvent::ChannelOpened { time_s, .. } = e {
                            self.radar.on_opened(*channel, *freq_hz, *time_s);
                        }
                    }
                    out.push(json);
                }
                EngineEvent::Char { channel, ch } => {
                    if let Some(p) = self.paragraphs.on_char(
                        *channel,
                        ch.time_s,
                        ch.token == SPACE,
                        ch.line_break,
                    ) {
                        // the word before a new paragraph is finished
                        let done = self.words.finish_channel(*channel).into_iter().collect();
                        self.announce(&mut out, done);
                        self.senders.on_paragraph(*channel, p.t_start);
                        out.push(paragraph_json(&p));
                    }
                    out.push(json);
                    if let Some(text) = token_str(ch.token) {
                        let done = self
                            .words
                            .on_char(*channel, ch.time_s, text, ch.confidence)
                            .into_iter()
                            .collect();
                        self.announce(&mut out, done);
                    }
                    let freq = self.freqs.get(channel).copied().unwrap_or(0.0);
                    if self.tx.covers(ch.time_s) {
                        // the operator's own transmission: the text stays in the transcript, labelled as the operator's, nothing else reads it
                        if let Some(s) = self.senders.mark_own(*channel) {
                            out.push(sender_json(&s));
                        }
                    } else {
                        self.alert.on_char(*channel, ch, freq);
                        self.cards.on_char(*channel, ch);
                        if self.radar_on {
                            self.radar.on_char(*channel, ch);
                        }
                    }
                    self.drain_alerts(&mut out, ch.time_s);
                }
                EngineEvent::ChannelClosed { channel, time_s } => {
                    self.paragraphs.on_closed(*channel);
                    let done = self.words.finish_channel(*channel).into_iter().collect();
                    self.announce(&mut out, done);
                    let freq = self.freqs.get(channel).copied().unwrap_or(0.0);
                    self.alert.on_closed(*channel, freq);
                    self.cards.on_closed(*channel);
                    if self.radar_on {
                        self.radar.on_closed(*channel, *time_s);
                    }
                    self.drain_alerts(&mut out, *time_s);
                    out.push(json);
                    self.forget_old_channels(*channel);
                }
                // the sign of a zone warning is drawn when the card is sure about the sender (RU5-3): it waits for the card's evidence
                EngineEvent::ZoneWarnings {
                    channel,
                    t_start,
                    t_end,
                    warnings,
                    ..
                } => {
                    for w in warnings {
                        let j = crate::json::zone_event_json(*channel, *t_end, w);
                        self.cards
                            .hold_zone_sign(*channel, *t_start, *t_end, &w.call, j);
                    }
                }
                EngineEvent::Revision {
                    channel,
                    t_start,
                    t_end,
                    ctx,
                    ..
                } => {
                    out.push(json);
                    out.extend(words_json(
                        &self.words.on_revision(*channel, *t_start, *t_end, ctx),
                    ));
                }
                _ => out.push(json),
            }
        }
        self.events = events;
        out.extend(
            self.cards
                .release_zone_signs(self.stream_time_s(), self.finished),
        );
        // the matcher's clock ticks every half second of stream time, whatever the block size
        for c in self.channels() {
            self.freqs.insert(c.channel, c.freq_hz);
            self.cards.set_channel_freq(c.channel, c.freq_hz);
            self.cards.set_key_silence(c.channel, c.key_silence_s);
        }
        let now = self.stream_time_s();
        for c in self.channels() {
            self.learn.model.on_status(c.channel, c.key_silence_s, now);
        }
        // the session has no status events of its own (the program's worker makes them): the "Stations" card takes the channels once
        // per call that crosses a tick, every 0.5 s of stream time like a status (the worker, too, makes at most one status per block:
        // a long block must not count as three statuses of the same reading); a played IQ result brings status events instead (`feed_learn`)
        if self.play_time_s.is_none() && self.next_tick_s <= now {
            let live = self.channels();
            self.learn
                .stations
                .on_status(live.iter().map(|c| (c.channel, c.freq_hz, c.wpm, c.snr_db)));
            self.learn
                .trace
                .on_status(now, live.iter().map(|c| (c.channel, c.wpm, c.snr_db)));
            if self.radar_on {
                self.radar.on_status(
                    now,
                    live.iter()
                        .map(|c| (c.channel, c.freq_hz, c.wpm, c.snr_db, c.key_silence_s)),
                );
            }
        }
        while self.next_tick_s <= now {
            let t = self.next_tick_s;
            let freqs = &self.freqs;
            self.alert
                .on_tick(t, |id| freqs.get(&id).copied().unwrap_or(0.0));
            self.cards.on_tick(t);
            self.journal.tick(t);
            self.drain_alerts(&mut out, t);
            self.next_tick_s += 0.5;
        }
        join_objects(&out)
    }

    /// Feeds the learning view with an engine event.
    fn feed_learn(&mut self, e: &EngineEvent) {
        let m = &mut self.learn.model;
        match e {
            EngineEvent::Char { channel, ch } => m.on_char(*channel, ch),
            EngineEvent::ChannelClosed { channel, .. } => m.on_closed(*channel),
            EngineEvent::Status {
                channels,
                stream_time_s,
                ..
            } => {
                self.learn.stations.on_status(
                    channels
                        .iter()
                        .map(|c| (c.channel, c.freq_hz, c.wpm, c.snr_db)),
                );
                self.learn.trace.on_status(
                    *stream_time_s,
                    channels.iter().map(|c| (c.channel, c.wpm, c.snr_db)),
                );
                if self.radar_on {
                    self.radar.on_status(
                        *stream_time_s,
                        channels
                            .iter()
                            .map(|c| (c.channel, c.freq_hz, c.wpm, c.snr_db, c.key_silence_s)),
                    );
                }
            }
            // a bounded list: the page takes it after every call, a caller that never does cannot grow it
            EngineEvent::KeyRun {
                channel,
                t_start,
                t_end,
            } => {
                if self.learn.hand_on {
                    self.learn.hand_runs.on_run(*channel, *t_start, *t_end);
                }
                if self.learn.farns > 1.0 {
                    self.learn.gap_runs.on_run(*channel, *t_start, *t_end);
                    self.learn.gap_version = self.learn.gap_version.wrapping_add(1);
                }
                if self.learn.keys && self.learn.runs.len() < MAX_PENDING_RUNS {
                    self.learn.runs.push((*channel, *t_start, *t_end));
                }
            }
            _ => {}
        }
    }

    /// The key-down stretches of the channels since the last call as JSON `[[channel, start, end], ...]` (stream time), or `None` when
    /// there are none (T49.6; only while the view asks for them, see [`WebSession::set_learn`]).
    pub fn take_keyruns(&mut self) -> Option<String> {
        if self.learn.runs.is_empty() {
            return None;
        }
        let runs = std::mem::take(&mut self.learn.runs);
        serde_json::to_string(&runs).ok()
    }

    /// Makes the engine report the key-down stretches while the Learn view is on and asks for the bar.
    fn sync_key_runs(&mut self) {
        let on = self.learn.on && (self.learn.keys || self.learn.hand_on || self.learn.farns > 1.0);
        if self.engine.key_runs() != on {
            self.engine.set_key_runs(on);
        }
        if !(self.learn.on && self.learn.keys) {
            self.learn.runs.clear();
        }
        if !(self.learn.on && self.learn.hand_on) {
            self.learn.hand_runs.clear();
        }
        if !(self.learn.on && self.learn.farns > 1.0) {
            self.learn.gap_runs.clear();
        }
    }

    /// The gaps of the replay that Farnsworth makes longer (T49.20), as a flat list `[start, end, extra, ...]` of source samples (8 kHz;
    /// the numbers of the monitor's buffer): the gaps of the key-down stretches of the channel followed, as `cw_stretch::farnsworth::plan`
    /// makes them for the factor of `set_learn` (`"farns"`, 1 = off). Empty when it is off or the boundaries are not sure.
    pub fn farnsworth_plan(&self) -> Vec<f64> {
        let f = self.learn.farns;
        if !self.learn.on || f <= 1.0 {
            return Vec::new();
        }
        let Some(ch) = self
            .learn
            .channel
            .or_else(|| self.learn.model.latest_channel())
        else {
            return Vec::new();
        };
        let runs = self.learn.gap_runs.runs_between(ch, 0.0, f64::MAX);
        cw_stretch::farnsworth::plan(&runs, f, f)
            .iter()
            .flat_map(|g| [g.start as f64, g.end as f64, g.extra as f64])
            .collect()
    }

    /// Changes whenever a key-down stretch came in for the Farnsworth plan (a worker makes a new plan only then).
    pub fn farnsworth_version(&self) -> u32 {
        self.learn.gap_version
    }

    /// Configures the learning view (M49): `{"on":true,"unit":"words","lag":1,"channel":null}`. A missing field
    /// keeps its value; the lag is limited to the range of the unit. Turning it off clears nothing.
    pub fn set_learn(&mut self, json: &str) -> Result<(), WebError> {
        let v: serde_json::Value =
            serde_json::from_str(json).map_err(|e| WebError::Config(format!("learn: {e}")))?;
        if v.get("clear").and_then(|x| x.as_bool()) == Some(true) {
            self.learn.model.clear();
            self.learn.quiz.clear();
            self.learn.repeats.clear();
            self.learn.trace.clear();
            self.learn.trace_json.clear();
            self.learn.hand_runs.clear();
            self.learn.hand_json.clear();
            self.learn.gap_runs.clear();
        }
        if let Some(o) = v.get("hand").and_then(|x| x.as_bool()) {
            self.learn.hand_on = o;
        }
        if let Some(f) = v.get("farns").and_then(|x| x.as_f64()) {
            self.learn.farns = if f.is_finite() {
                f.clamp(1.0, cw_stretch::farnsworth::MAX_FACTOR)
            } else {
                1.0
            };
        }
        if let Some(o) = v.get("trace").and_then(|x| x.as_bool()) {
            self.learn.trace_on = o;
        }
        if let Some(o) = v.get("repeats").and_then(|x| x.as_bool()) {
            self.learn.repeats_on = o;
            self.learn.last_json.clear();
        }
        if let Some(q) = v.get("quiz").and_then(|x| x.as_bool()) {
            self.learn.quiz_on = q;
        }
        if let Some(o) = v.get("origin").and_then(|x| x.as_bool()) {
            self.learn.origin_on = o;
        }
        if let Some(o) = v.get("origin_hint").and_then(|x| x.as_bool()) {
            self.learn.origin_hint = o;
        }
        if let Some(u) = v.get("unreadable_below") {
            self.learn.unreadable_below = u.as_f64().map(|x| x as f32);
        }
        let cur = self.learn.model.config();
        let unit = v
            .get("unit")
            .and_then(|x| x.as_str())
            .map_or(cur.unit, cw_lang::reveal::RevealUnit::parse);
        let lag = v
            .get("lag")
            .and_then(|x| x.as_u64())
            .map_or(cur.lag, |x| x.min(u64::from(u8::MAX)) as u8);
        self.learn
            .model
            .set_config(cw_lang::reveal::RevealConfig::new(unit, lag));
        if let Some(on) = v.get("on").and_then(|x| x.as_bool()) {
            self.learn.on = on;
        }
        if let Some(ch) = v.get("channel") {
            self.learn.channel = ch.as_u64().and_then(|c| u32::try_from(c).ok());
        }
        if let Some(k) = v.get("keys").and_then(|x| x.as_bool()) {
            self.learn.keys = k;
        }
        // the limits of the learner for the "Stations" card (T49.8); a missing one keeps its value, a number out of range is put into it
        let cur = self.learn.stations.limits();
        let num = |key: &str, dflt: f32| {
            v.get(key)
                .and_then(|x| x.as_f64())
                .map_or(dflt, |x| x as f32)
        };
        self.learn
            .stations
            .set_limits(cw_lang::station_grade::Limits {
                max_wpm: num("max_wpm", cur.max_wpm),
                min_snr_db: num("min_snr_db", cur.min_snr_db),
            });
        self.learn.stations_json.clear();
        self.sync_key_runs();
        self.learn.last_json.clear();
        Ok(())
    }

    /// The sound of the learning view is a replay or a pause at stream time `t` (T49.4): the next snapshots show the text as it was
    /// revealed at that moment of the sound. `None` goes back to the live view.
    pub fn set_learn_time(&mut self, t: Option<f64>) {
        if self.learn.view_time != t {
            self.learn.view_time = t;
            self.learn.last_json.clear();
        }
    }

    /// The stream time of the first letter of the newest word of the followed channel that began by `upto` (`None`: now); where "from
    /// the last word" starts (T49.4).
    pub fn learn_word_start(&self, upto: Option<f64>) -> Option<f64> {
        let ch = self
            .learn
            .channel
            .or_else(|| self.learn.model.latest_channel())?;
        self.learn.model.last_word_start(ch, upto)
    }

    /// "Show all" of the learning view: everything decoded so far is revealed.
    pub fn learn_show_all(&mut self) {
        self.learn.model.show_all();
        self.learn.repeats.release();
        self.learn.last_json.clear();
    }

    /// The snapshot of the learning view as JSON when it changed since the last call, else `None` (also while the view is off).
    /// Call it once after each `push_audio`.
    pub fn take_learn(&mut self) -> Option<String> {
        if !self.learn.on {
            return None;
        }
        let ch = self
            .learn
            .channel
            .or_else(|| self.learn.model.latest_channel())?;
        let mut snap = self.learn.model.snapshot_at(ch, self.learn.view_time);
        if let Some(call) = &self.learn.quiz_hold {
            cw_lang::quiz::mask_call(&mut snap.rows, call); // the question comes before the callsign (T56.3)
        }
        let notes = if self.learn.repeats_on {
            let live = self.learn.model.snapshot(ch);
            self.learn.repeats.observe_live(&live);
            self.learn.repeats.apply(&mut snap)
        } else {
            vec![cw_lang::repeat::RowNote::default(); snap.rows.len()]
        };
        let mut origins = match (&self.learn.cty, self.learn.origin_on) {
            (Some(cty), true) => cw_lang::origin::origins(
                &snap.rows,
                cty,
                cw_lang::origin::Policy {
                    unreadable_below: self.learn.unreadable_below,
                    hint: self.learn.origin_hint
                        && self.learn.model.config().unit != cw_lang::reveal::RevealUnit::Blind,
                },
            ),
            _ => vec![Vec::new(); snap.rows.len()],
        };
        for (o, n) in origins.iter_mut().zip(&notes) {
            if n.held {
                o.clear(); // a held repeat gives nothing away, not even a country
            }
        }
        let json = learn_snapshot_json(&snap, origins, &notes)?;
        if json == self.learn.last_json {
            return None;
        }
        self.learn.last_json.clone_from(&json);
        Some(json)
    }

    /// The question of the quiz after an exchange (T49.12) as JSON when it changed since the last call, else `None`:
    /// `{"options":["DL1ABC",...],"answer":null}`, with `"correct"` (the index of the right one) only after the answer, and `null` when no
    /// question is shown. The question is made here from the finished exchanges of the cards and waits for the live sound (`cw_lang::quiz::gate`); it is dropped in the blind mode, outside the Learn area and with the quiz off. Call it once after
    /// each `push_audio`.
    pub fn take_quiz(&mut self) -> Option<String> {
        use cw_lang::quiz::{gate, Gate};
        let g = if self.learn.on {
            gate(
                self.learn.quiz_on,
                self.learn.model.config().unit,
                self.learn.view_time.is_none(),
            )
        } else {
            Gate::Off
        };
        let now = self.stream_time_s();
        if !self.learn.quiz.needs_exchanges(g) {
            self.learn.quiz.update(g, &[], None, now);
        } else {
            let exchanges = self.cards.quiz_exchanges();
            self.learn
                .quiz
                .update(g, &exchanges, self.book.as_ref(), now);
        }
        // the callsign of an open question is masked in the rows (T56.3): the rows are drawn again when that changes
        let hold = self.learn.quiz.hold_call().map(str::to_string);
        if hold != self.learn.quiz_hold {
            self.learn.quiz_hold = hold;
            self.learn.last_json.clear();
        }
        let json = match self.learn.quiz.visible() {
            None => "null".to_string(),
            Some(q) => {
                let correct = q.answer.map(|_| q.question.correct);
                serde_json::json!({
                    "options": q.question.options,
                    "answer": q.answer,
                    "correct": correct,
                })
                .to_string()
            }
        };
        if json == self.learn.quiz_json {
            return None;
        }
        self.learn.quiz_json.clone_from(&json);
        Some(json)
    }

    /// The learner chose answer `i` of the quiz (T49.12); false when there is no open question or no such answer.
    pub fn quiz_answer(&mut self, i: usize) -> bool {
        self.learn.last_json.clear(); // the callsign is shown again (T56.3)
        self.learn.quiz.answer(i)
    }

    /// Closes the question of the quiz (T49.12).
    pub fn quiz_dismiss(&mut self) {
        self.learn.quiz.dismiss();
        self.learn.last_json.clear();
    }

    /// The trace of speed and strength under the last row (T49.15) as JSON when it changed since the last call, else `None`:
    /// `{"channel":0,"t0":12.5,"t1":40.0,"points":[[t,wpm,snr_db],...]}` (a missing reading is `null`; `t` is stream time), or `null` when no
    /// trace is shown (the view or the trace is off, or there are fewer than three readings in the last over). The window is the last row
    /// shown and ends at the sound that is heard (`set_learn_time`) or at the latest status. Call it once after each `push_audio`.
    pub fn take_trace(&mut self) -> Option<String> {
        let json = self.trace_json_now().unwrap_or_else(|| "null".to_string());
        if json == self.learn.trace_json || (json == "null" && self.learn.trace_json.is_empty()) {
            return None;
        }
        self.learn.trace_json.clone_from(&json);
        Some(json)
    }

    /// The class of the hand of the operator (T49.17) as JSON when it changed since the last call, else `None`:
    /// `{"channel":0,"class":"even","dot_cv":0.012,"dots":31}` or `null` when none is shown (the view or the switch is off, or there are fewer
    /// than `MIN_DOTS` dots in the last row). The window is the last row shown and ends at the sound that is heard (`set_learn_time`) or at
    /// the newest stretch. Call it once after each `push_audio`.
    pub fn take_hand(&mut self) -> Option<String> {
        let json = self.hand_json_now().unwrap_or_else(|| "null".to_string());
        if json == self.learn.hand_json || (json == "null" && self.learn.hand_json.is_empty()) {
            return None;
        }
        self.learn.hand_json.clone_from(&json);
        Some(json)
    }

    /// The class of the hand as JSON, `None` when none is shown.
    fn hand_json_now(&self) -> Option<String> {
        if !self.learn.on || !self.learn.hand_on {
            return None;
        }
        let ch = self
            .learn
            .channel
            .or_else(|| self.learn.model.latest_channel())?;
        let from = self
            .learn
            .model
            .snapshot_at(ch, self.learn.view_time)
            .rows
            .last()?
            .t_start;
        let to = self
            .learn
            .view_time
            .or_else(|| self.learn.hand_runs.latest_end(ch))?;
        let from = from.max(to - cw_lang::hand::WINDOW_S);
        let runs = self.learn.hand_runs.runs_between(ch, from, to);
        let h = cw_lang::hand::classify(&runs)?;
        serde_json::to_string(&serde_json::json!({
            "channel": ch,
            "class": h.class.name(),
            "dot_cv": h.dot_cv,
            "dots": h.dots,
        }))
        .ok()
    }

    /// The trace as JSON, `None` when none is shown.
    fn trace_json_now(&self) -> Option<String> {
        if !self.learn.on || !self.learn.trace_on {
            return None;
        }
        let ch = self
            .learn
            .channel
            .or_else(|| self.learn.model.latest_channel())?;
        let from = self
            .learn
            .model
            .snapshot_at(ch, self.learn.view_time)
            .rows
            .last()?
            .t_start;
        let to = self
            .learn
            .view_time
            .or_else(|| self.learn.trace.latest(ch))?;
        let tr = self.learn.trace.trace(ch, from, to)?;
        let points: Vec<(f64, Option<f32>, Option<f32>)> =
            tr.points.iter().map(|p| (p.t, p.wpm, p.snr_db)).collect();
        serde_json::to_string(&serde_json::json!({
            "channel": tr.channel,
            "t0": tr.t0,
            "t1": tr.t1,
            "points": points,
        }))
        .ok()
    }

    /// The "Stations" card as JSON when it changed since the last call, else `None` (also while the view is off): the limits in force
    /// (`max_wpm`, `min_snr_db`, `border_snr_db`, for the reason in the tooltip) and `rows`, for each open
    /// channel `{"channel","freq_hz","wpm","snr_db","grade","tempo","strength"}` (`wpm` and `snr_db` are `null` without a reading; `grade` is
    /// the light that is shown, `tempo` and `strength` the two measures of the latest status, for the reason in the tooltip). Never any text.
    pub fn take_stations(&mut self) -> Option<String> {
        if !self.learn.on {
            return None;
        }
        let rows: Vec<serde_json::Value> = self
            .learn
            .stations
            .stations()
            .iter()
            .map(|s| {
                serde_json::json!({
                    "channel": s.channel,
                    "freq_hz": s.freq_hz,
                    "wpm": s.wpm,
                    "snr_db": s.snr_db,
                    "grade": s.grade.as_str(),
                    "tempo": s.verdict.tempo.as_str(),
                    "strength": s.verdict.strength.as_str(),
                })
            })
            .collect();
        let lim = self.learn.stations.limits();
        let json = serde_json::json!({
            "max_wpm": lim.max_wpm,
            "min_snr_db": lim.min_snr_db,
            "border_snr_db": lim.border_snr_db(),
            "rows": rows,
        })
        .to_string();
        if json == self.learn.stations_json {
            return None;
        }
        self.learn.stations_json.clone_from(&json);
        Some(json)
    }

    /// Remembers that `channel` closed and drops the data of the channels closed longer ago than
    /// [`MAX_CLOSED_CHANNELS_KEPT`] closings.
    fn forget_old_channels(&mut self, channel: u32) {
        self.closed.push_back(channel);
        while self.closed.len() > self.max_closed_kept {
            if let Some(old) = self.closed.pop_front() {
                self.words.forget(old);
                self.senders.forget(old);
                self.freqs.remove(&old);
            }
        }
    }

    /// A finished word is announced where it ended: before the paragraph or the closing it ended
    /// with, after the space that ended it; the sender of its paragraph follows when it became known.
    fn announce(&mut self, out: &mut Vec<String>, words: Vec<Word>) {
        out.extend(words_json(&words));
        for w in &words {
            if let Some(s) = self.senders.on_word(w.channel, &w.text) {
                out.push(sender_json(&s));
            }
        }
    }

    /// Registers the hits the matcher found and adds an alarm event for each one that is enabled.
    fn drain_alerts(&mut self, out: &mut Vec<String>, now_s: f64) {
        for p in self.alert.take_pending() {
            if self.alert.register(p, self.anchor_unix_s, now_s) {
                if let Some(a) = self.alert.history().next() {
                    out.push(mycall_json(a));
                    self.journal
                        .mycall(a.kind.as_str(), &a.heard, a.channel, a.t_start, a.t_end);
                }
            }
        }
    }

    /// Changes the own callsign and the kinds of alarm while running (a new matcher; the history
    /// stays). An empty callsign switches the alarm off.
    pub fn set_alert(&mut self, my_call: &str, near: bool, partial: bool) -> Result<(), WebError> {
        let call = check_my_call(my_call)?;
        self.alert
            .configure(&call, near, partial, self.book.as_ref());
        // the list of watched callsigns leaves out the own one
        self.alert
            .configure_watch(&self.watch_calls, self.book.as_ref());
        self.cards.set_my_call(&call);
        self.senders.set_my_call(&call);
        self.my_call = call;
        Ok(())
    }

    /// Switches AFC on or off while running (the open channels and the later ones; no channel is
    /// closed and the text goes on). The RTTY receiver has no AFC and ignores it.
    pub fn set_afc(&mut self, on: bool) {
        self.engine.set_afc(on);
    }

    /// The page's radio says (`true`) or no longer says (`false`) that the operator transmits (T40.9): from the stream time now on, until the
    /// next call with `false`, what is decoded is the operator's own transmission (see `cw_lang::txgate`).
    pub fn set_transmitting(&mut self, transmitting: bool) {
        let t = self.stream_time_s();
        self.tx
            .report(cw_lang::txgate::TxSource::Radio, t, transmitting);
    }

    /// The whole spectrum was shifted by `delta_hz` (the radio was retuned, T40.6/T40.11): the open channels, the detector's tracks and
    /// the mode's frequency move by it, nothing is closed (`Engine::shift_tracks`). 0 and values that are not finite change nothing.
    pub fn shift_tracks(&mut self, delta_hz: f64) {
        self.engine.shift_tracks(delta_hz);
    }

    /// Changes the watched callsigns while running (`["3Y0J","ZL7DX"]`, or `{"calls":[...],"quiet":[...]}` with the callsigns that
    /// alarm once and stay quiet while they are heard, PD-3; a new list replaces the old one, the history stays). Entries that are
    /// not callsigns are left out.
    pub fn set_watch(&mut self, json: &str) -> Result<(), WebError> {
        #[derive(serde::Deserialize)]
        #[serde(untagged)]
        enum Watch {
            List(Vec<String>),
            Both {
                calls: Vec<String>,
                #[serde(default)]
                quiet: Vec<String>,
            },
        }
        let (calls, quiet) = match serde_json::from_str::<Watch>(json)
            .map_err(|e| WebError::Config(format!("watch_calls: {e}")))?
        {
            Watch::List(calls) => (calls, Vec::new()),
            Watch::Both { calls, quiet } => (calls, quiet),
        };
        crate::config::check_watch(&calls)?;
        crate::config::check_watch(&quiet)?;
        self.alert.configure_watch(&calls, self.book.as_ref());
        self.alert.set_quiet(&quiet);
        self.watch_calls = calls;
        Ok(())
    }

    /// Changes what the cards show while running: `{"workspace":"dx","exchange":"RstZone",
    /// "dx_call":"ZL7DX"}` (the fields of the configuration, each optional; the collected data
    /// stays).
    pub fn set_view(&mut self, json: &str) -> Result<(), WebError> {
        let v = parse_view(json)?;
        check_view(&v.exchange, v.dx_call.as_deref())?;
        let dx = v
            .dx_call
            .map(|c| c.trim().to_uppercase())
            .filter(|c| !c.is_empty());
        self.radar_on = radar_area(v.workspace);
        self.radar.configure(v.exchange.clone(), &self.my_call);
        self.cards
            .set_view(v.workspace, v.exchange, dx, &self.my_call);
        self.cards.set_collect_channels(v.collect_channels);
        self.cards.set_per_channel(v.per_channel);
        self.cards
            .set_card_engine(cw_lang::qso::CardEngine::from_flag(&v.card));
        Ok(())
    }

    /// Starts (or, with an empty string or `null`, stops) the feed of spots for the logger: `{"node":"SP0XXX","start_unix":1795867200}`, the
    /// operator's callsign and the Unix time of stream time 0. Starting again begins a new feed (nothing of the old one is kept).
    pub fn set_spots(&mut self, json: &str) -> Result<(), WebError> {
        let j = json.trim();
        self.spots = if j.is_empty() || j == "null" {
            None
        } else {
            Some(crate::spots::WebSpots::from_json(j)?)
        };
        Ok(())
    }

    /// The radio the spots take their frequencies from, on every reading of it: `{"freq_hz":7030000,"mode":"cw","display":"signal",
    /// "pitch_hz":600}`; `null` (no reading, a stale one or the radio being tuned) gives characters no frequency, so no spot. No effect
    /// while the feed is off.
    pub fn set_spots_radio(&mut self, json: &str) -> Result<(), WebError> {
        match self.spots.as_mut() {
            Some(s) => s.set_radio(json),
            None => Ok(()),
        }
    }

    /// The spots made since the last call as a JSON array for the bridge (`[{"call","freq_hz","snr_db","wpm","cq"}]`), `None` when
    /// there are none. Call it once after each `push_audio`.
    pub fn take_spots(&mut self) -> Option<String> {
        self.spots.as_mut().and_then(|s| s.take_json())
    }

    /// The cards (chips and the card of the work area) when they changed since the last call.
    /// Call it once after each `push_audio`.
    pub fn take_cards(&mut self) -> Option<String> {
        self.cards.take_changed(self.stream_time_s())
    }

    /// The operator corrected a field of the notes (`their_call`, `name`, `qth`, `rst_for_me`,
    /// `rig`, `pwr`, `ant`, `wx`, `age`); empty text removes the correction.
    pub fn edit_note(&mut self, field: &str, text: &str) -> Result<(), WebError> {
        let f = note_field(field)
            .ok_or_else(|| WebError::Config(format!("unknown note field '{field}'")))?;
        self.cards.edit_note(f, text);
        Ok(())
    }

    /// The operator marks the present moment (`bad` = decoded wrongly, `good` or `note`; `text`
    /// is what was really sent, may be empty). Returns the stream time of the mark. A `bad`
    /// mark covers the 15 seconds before it ([`cw_engine::eventlog::MARK_BAD_SPAN_S`]).
    pub fn mark(&mut self, kind: &str, text: &str) -> Result<f64, WebError> {
        let t = self.stream_time_s();
        self.mark_at(kind, text, t)
    }

    /// Like [`Session::mark`], at the stream time `t` (the operator opened the window of the mark at `t` and typed the text
    /// later, T59.2). `t` is limited to `0..=now`; a value that is not a number is the present moment.
    pub fn mark_at(&mut self, kind: &str, text: &str, t: f64) -> Result<f64, WebError> {
        if !matches!(kind, "bad" | "good" | "note") {
            return Err(WebError::Config(format!(
                "a mark is bad, good or note, not '{kind}'"
            )));
        }
        let now = self.stream_time_s();
        let t = if t.is_finite() {
            t.clamp(0.0, now.max(0.0))
        } else {
            now
        };
        self.journal.mark(t, kind, text);
        Ok(t)
    }

    /// The session journal so far: the event log of SPEC §12.5 as the bytes of a `.jsonl` file
    /// (header, anchors, characters, revisions, callsigns, alarms, marks). No audio.
    pub fn journal_bytes(&self) -> Vec<u8> {
        self.journal.bytes()
    }

    /// True when the journal reached its limit (20 MB) and stopped growing.
    pub fn journal_full(&self) -> bool {
        self.journal.is_full()
    }

    /// The notes go to the history and a new conversation starts.
    pub fn new_qso(&mut self) {
        self.cards.new_qso();
    }

    /// Swaps the roles of the exchange on the card (T38.19); `channel` is the picked card (`None`: the one that spoke last).
    pub fn swap_exchange_roles(&mut self, channel: Option<u32>) {
        self.cards.swap_roles(channel);
    }

    /// Forgets the text-derived data of the cards (the "clear" button).
    pub fn clear_cards(&mut self) {
        self.cards.clear();
        self.radar.reset();
        // the zone check of the engine forgets its CQ station as well (L8-a15); the text is not changed
        self.engine.forget_zone_stations();
    }

    /// Takes back the last "clear" of the cards (see [`Cards::undo_clear`]); returns whether there was one.
    pub fn undo_clear_cards(&mut self) -> bool {
        self.cards.undo_clear()
    }

    /// Tells the Radar which receiver its rows are signals of: the RTTY receiver of the configuration (baud rate and shift), or CW.
    fn radar_rtty(&mut self, config: &WebConfig) {
        self.radar
            .set_rtty(
                (config.decoder == WebDecoder::Rtty).then_some(cw_lang::radar::RttyParams {
                    baud: config.rtty_baud,
                    shift_hz: config.rtty_shift_hz,
                }),
            );
    }

    /// The list of the Contest Radar as JSON when it changed since the last call, else `None` (M50, T50.1 and T50.2): `{"epoch":N,"running":bool,
    /// "rows":[`[`cw_lang::radar::RadarRow`]`...]}`, the rows ordered by pitch. `None` while the work area is not the Contest (the board is not fed
    /// then). The times are stream times; the page draws the ages from `age_s`, which is the age at the moment of the list.
    pub fn take_radar(&mut self) -> Option<String> {
        if !self.radar_on {
            return None;
        }
        let now = self.stream_time_s();
        let mut rows = self.radar.rows(now, !self.finished);
        // the score and the queue are worked out from the exact rows (the program does the same); the whole seconds are for the JSON only
        let sap = self.sap.update(now, self.radar.epoch(), &rows);
        for r in &mut rows {
            r.age_s = r.age_s.map(f64::floor);
            r.closed_for_s = r.closed_for_s.map(f64::floor);
        }
        // the forecasts of the end of a QSO (T50.5; empty while the setting is off): a supposition, drawn beside the rows
        let forecasts = self.radar.forecast_view(now);
        let json = serde_json::json!({
            "epoch": self.radar.epoch(),
            "running": !self.finished,
            "rows": rows,
            "sap": sap,
            "forecasts": forecasts,
        })
        .to_string();
        if json == self.radar_json {
            return None;
        }
        self.radar_json.clone_from(&json);
        Some(json)
    }

    /// Switches the forecast of the end of a QSO on the Radar (M50, T50.5; off by default and never for RTTY): the next list carries
    /// `"forecasts":[{"channel":3,"from_s":4,"to_s":7,"cycles":3}]`, a supposition from the earlier cycles of the channel.
    pub fn set_forecast(&mut self, on: bool) {
        self.radar.set_forecast(on);
        self.radar_json.clear();
    }

    /// Sets the preferences of Smart S&P (M50, T50.3): `{"own_wpm":18,"strategy":"easy"}` (`easy`, `fast`, `quiet`); a missing field keeps
    /// its value, a speed outside 5 to 60 WPM is put into the range.
    pub fn set_sap(&mut self, json: &str) -> Result<(), WebError> {
        let v: serde_json::Value =
            serde_json::from_str(json).map_err(|e| WebError::Config(format!("sap: {e}")))?;
        let mut p = self.sap.profile();
        if let Some(w) = v.get("own_wpm").and_then(|x| x.as_f64()) {
            p.own_wpm = w as f32;
        }
        if let Some(name) = v.get("strategy").and_then(|x| x.as_str()) {
            p.strategy = cw_lang::sap::Strategy::parse(name)
                .ok_or_else(|| WebError::Config(format!("sap: unknown strategy {name:?}")))?;
        }
        self.sap.set_profile(p);
        // the next list carries the new scores
        self.radar_json.clear();
        Ok(())
    }

    /// An action on the queue "Next Best Station" (M50, T50.4): `{"kind":"next|pin|skip|back|listen|select","epoch":0,"channel":3}` (`channel`
    /// may be null: the current choice). The key (epoch and channel) is that of the moment the key or the button was pressed; an action
    /// whose key is old is cancelled. Returns `{"outcome":"applied|cancelled|listen","channel":3,"freq_hz":612.0}` (the last two for `listen`
    /// only: the page tunes its sound, nothing is sent to a radio).
    pub fn sap_action(&mut self, json: &str) -> Result<String, WebError> {
        use cw_lang::sap::{Action, ActionKind, Outcome};
        let v: serde_json::Value =
            serde_json::from_str(json).map_err(|e| WebError::Config(format!("sap action: {e}")))?;
        let kind = match v.get("kind").and_then(|x| x.as_str()) {
            Some("next") => ActionKind::Next,
            Some("pin") => ActionKind::TogglePin,
            Some("skip") => ActionKind::Skip,
            Some("back") => ActionKind::Back,
            Some("listen") => ActionKind::Listen,
            Some("select") => ActionKind::Select,
            other => {
                return Err(WebError::Config(format!(
                    "sap action: unknown kind {other:?}"
                )))
            }
        };
        let epoch = v.get("epoch").and_then(|x| x.as_u64()).unwrap_or(u64::MAX) as u32;
        let channel = v.get("channel").and_then(|x| x.as_u64()).map(|c| c as u32);
        let now = self.stream_time_s();
        let out = self.sap.act(
            Action {
                kind,
                epoch,
                channel,
            },
            now,
        );
        // the list is sent again with the new choice
        self.radar_json.clear();
        Ok(match out {
            Outcome::Applied => serde_json::json!({"outcome": "applied"}),
            Outcome::Cancelled => serde_json::json!({"outcome": "cancelled"}),
            Outcome::Listen(c) => {
                let hz = self
                    .radar
                    .rows(now, !self.finished)
                    .iter()
                    .find(|r| r.channel == c)
                    .map(|r| r.freq_hz);
                serde_json::json!({"outcome": "listen", "channel": c, "freq_hz": hz})
            }
        }
        .to_string())
    }

    fn feed_sink(&mut self, finish: bool) {
        for e in &self.events {
            if let EngineEvent::Spectrum { power, .. } = e {
                self.spectrum.push(power);
            }
        }
        if !self.tnc_enabled {
            return;
        }
        // writing to a `Vec` cannot fail
        for e in &self.events {
            let _ = write_event(&mut self.sink, e, &mut self.tnc);
        }
        if finish {
            let _ = finish_line(&mut self.sink, &mut self.tnc);
        } else {
            // a line also ends after a pause in the text
            let now = self.stream_time_s();
            let _ = write_tick(&mut self.sink, now, &mut self.tnc);
        }
    }

    /// The waterfall rows made since the last call as RGBA bytes (`486 * 4` per row, oldest
    /// first, palette of the desktop window). Not part of the JSON events.
    pub fn take_spectrum_rows(&mut self) -> Vec<u8> {
        self.spectrum.take()
    }

    /// The waterfall's bins in dB since the last call: `COLS` little-endian `f32` per row, oldest first. The page draws its
    /// colours from them (automatic level and contrast; T39.3). Not part of the JSON events.
    pub fn take_spectrum_db(&mut self) -> Vec<u8> {
        self.spectrum.take_db()
    }

    /// Frequencies (Hz) of the confirmed tracks seen in the spectrum rows, ascending (T39.67).
    pub fn track_freqs(&self) -> Vec<f64> {
        self.spectrum.track_freqs()
    }

    /// Sets the dynamic range of the waterfall colours in dB (25 to 70; the rows made from now on).
    pub fn set_contrast_db(&mut self, db: f32) {
        self.spectrum.set_contrast_db(db);
    }

    /// The open channels (frequency after AFC, speed) as a JSON array.
    pub fn channels_json(&self) -> String {
        channels_to_json(&self.channels())
    }

    /// The bytes for the serial port produced since the last call (may be empty).
    pub fn take_tnc_bytes(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.tnc)
    }

    /// The peak level of the audio pushed since the previous call, in dBFS (-120 for silence).
    /// This is the level at the input rate, before resampling.
    pub fn level_dbfs(&mut self) -> f32 {
        engine_peak_dbfs(std::mem::take(&mut self.peak))
    }

    /// Seconds of audio the session has processed so far (also before a change of the context).
    pub fn stream_time_s(&self) -> f64 {
        self.play_time_s
            .unwrap_or_else(|| self.engine.stream_time_s() + self.offsets.time_offset_s)
    }

    /// Takes the events of a playback of the results of an IQ job (`cw_iq::play`), up to the time `time_s` of the file, as if the
    /// engine had produced them (T43.5): the cards, the words, the alarms and the journal follow them as they follow a live
    /// session, and the answer is the JSON of the events that the page draws. The session has no audio then; `time_s` is its clock.
    pub fn push_events(&mut self, events: Vec<EngineEvent>, time_s: f64) -> String {
        if self.finished {
            return "[]".to_string();
        }
        self.play_time_s = Some(self.play_time_s.map_or(time_s, |t| t.max(time_s)));
        self.events = events;
        self.events_json()
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
    use super::*;
    use crate::{parse_config, Assets};
    use cw_core::decoder::DecodedChar;
    use cw_core::token::{encode, SPACE};

    #[test]
    fn the_cards_zone_check_follows_the_context_of_the_engine() {
        // L8-a5: where the engine's zone check runs (neural decoder, contest with a CQ zone) the card checks too
        let cty = Some(Arc::new(
            CtyTable::parse("Poland: 15: 28: EU: 52: -18: -1.0: SP:\n    SP;\n").expect("a table"),
        ));
        let config = |json: &str| parse_config(json).expect("a config");
        let cq_ww = config(
            r#"{"decoder":"neural","context":{"profile":{"Contest":{"exchange":"RstZone"}}}}"#,
        );
        assert!(zone_list_for(&cq_ww, &cty).is_some());
        let wpx = config(
            r#"{"decoder":"neural","context":{"profile":{"Contest":{"exchange":"RstSerial"}}}}"#,
        );
        assert!(
            zone_list_for(&wpx, &cty).is_none(),
            "no CQ zone in the exchange"
        );
        let general = config(r#"{"decoder":"neural","context":{"profile":"General"}}"#);
        assert!(zone_list_for(&general, &cty).is_none());
        let no_context = config(r#"{"decoder":"neural"}"#);
        assert!(zone_list_for(&no_context, &cty).is_none());
        assert!(zone_list_for(&cq_ww, &None).is_none(), "no country list");
    }

    fn session() -> Session {
        Session::new(
            &parse_config(r#"{"mode":"multi","decoder":"classic"}"#).unwrap(),
            &Assets::default(),
        )
        .unwrap()
    }

    /// The glossary of the Learn area (T49.7): the snapshot names the words that have an explanation, and only revealed ones.
    #[test]
    fn the_snapshot_names_the_revealed_terms_only() {
        let mut s = session();
        for (i, ch) in "CQ DE QTH".chars().enumerate() {
            let tok = if ch == ' ' {
                SPACE
            } else {
                encode(&ch.to_string()).unwrap()[0]
            };
            s.feed_learn(&EngineEvent::Char {
                channel: 3,
                ch: DecodedChar::new(tok, 1.0 + 0.2 * i as f64, 0.9),
            });
        }
        s.set_learn(r#"{"on":true,"unit":"words","lag":1}"#)
            .unwrap();
        let terms = |json: &str| -> Vec<String> {
            let v: serde_json::Value = serde_json::from_str(json).unwrap();
            v["rows"][0]["terms"]
                .as_array()
                .unwrap()
                .iter()
                .map(|t| t["term"].as_str().unwrap().to_string())
                .collect()
        };
        let first = s.take_learn().expect("a snapshot");
        assert_eq!(terms(&first), vec!["CQ", "DE"], "QTH is still hidden");
        assert!(!first.contains("QTH"), "no hidden letter in the document");
        s.learn_show_all();
        assert_eq!(terms(&s.take_learn().unwrap()), vec!["CQ", "DE", "QTH"]);
    }

    /// The "Stations" card (T49.8): only while the view is on, once per change, the limits of `set_learn` (out of range put into it,
    /// a missing one kept) and no text of a channel.
    #[test]
    fn the_stations_card_follows_the_status_and_the_limits_and_has_no_text() {
        let mut s = session();
        s.feed_learn(&EngineEvent::Char {
            channel: 3,
            ch: DecodedChar::new(encode("Q").unwrap()[0], 1.0, 0.9),
        });
        let status = |wpm: f32| EngineEvent::Status {
            stream_time_s: 2.0,
            channels: vec![ChannelInfo {
                channel: 3,
                freq_hz: 700.0,
                wpm: Some(wpm),
                key_silence_s: None,
                snr_db: Some(20.0),
            }],
            recording_s: None,
            input_peak_dbfs: -20.0,
        };
        s.feed_learn(&status(30.0));
        assert!(s.take_stations().is_none(), "the view is off");
        s.set_learn(r#"{"on":true,"max_wpm":28}"#).unwrap();
        let v: serde_json::Value = serde_json::from_str(&s.take_stations().unwrap()).unwrap();
        // red at the default 18 WPM, yellow at once with 28 (30 <= 1.25 x 28)
        assert_eq!(v["rows"][0]["grade"], "borderline");
        assert!(s.take_stations().is_none(), "sent once");
        s.set_learn(r#"{"min_snr_db":500}"#).unwrap();
        let json = s.take_stations().unwrap();
        let v: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(v["max_wpm"], 28.0, "a missing limit keeps its value");
        assert_eq!(v["min_snr_db"], 40.0, "a limit out of range is put into it");
        assert_eq!(v["rows"][0]["strength"], "bad");
        assert!(!json.contains('Q'), "no text of a channel");
    }

    /// The key-down stretches of the bar (T49.6): the engine reports them only while the Learn view is on and asks for them, and the page
    /// takes each one once.
    #[test]
    fn the_key_stretches_reach_the_page_only_when_the_bar_is_asked_for() {
        let mut s = session();
        assert!(!s.engine.key_runs(), "off by default");
        s.set_learn(r#"{"on":true}"#).unwrap();
        assert!(!s.engine.key_runs(), "the view alone does not ask for them");
        s.set_learn(r#"{"keys":true}"#).unwrap();
        assert!(s.engine.key_runs());
        s.feed_learn(&EngineEvent::KeyRun {
            channel: 2,
            t_start: 1.0,
            t_end: 1.06,
        });
        let json = s.take_keyruns().expect("one stretch");
        assert_eq!(json, "[[2,1.0,1.06]]");
        assert!(s.take_keyruns().is_none(), "taken once");
        // the view goes away: the engine stops reporting and nothing is held
        s.set_learn(r#"{"on":false}"#).unwrap();
        assert!(!s.engine.key_runs());
    }

    /// The learning view (M49): off it sends nothing, on it sends a masked snapshot once per change, "show all" and the end of the
    /// session reveal the tail, `clear` forgets the text.
    #[test]
    fn the_learning_view_is_masked_until_show_all_or_the_end() {
        let mut s = session();
        for (i, ch) in "CQ DE SP".chars().enumerate() {
            let tok = if ch == ' ' {
                SPACE
            } else {
                encode(&ch.to_string()).unwrap()[0]
            };
            s.feed_learn(&EngineEvent::Char {
                channel: 3,
                ch: DecodedChar::new(tok, 1.0 + 0.2 * i as f64, 0.9),
            });
        }
        assert!(s.take_learn().is_none(), "off: nothing");
        s.set_learn(r#"{"on":true,"unit":"words","lag":1}"#)
            .unwrap();
        let revealed = |json: &str| -> Vec<bool> {
            let v: serde_json::Value = serde_json::from_str(json).unwrap();
            v["rows"][0]["raw"]
                .as_array()
                .unwrap()
                .iter()
                .map(|i| i["revealed"].as_bool().unwrap())
                .collect()
        };
        let first = s.take_learn().expect("a snapshot");
        assert_eq!(
            revealed(&first).iter().filter(|r| !**r).count(),
            2,
            "SP hidden"
        );
        assert!(s.take_learn().is_none(), "no change, nothing sent");
        s.learn_show_all();
        assert!(revealed(&s.take_learn().unwrap()).iter().all(|r| *r));
        assert!(s.set_learn("not json").is_err());
        s.set_learn(r#"{"clear":true}"#).unwrap();
        assert!(s.take_learn().is_none(), "no text after clear");
        // the end of the session reveals what the decoder flushed last
        s.feed_learn(&EngineEvent::Char {
            channel: 3,
            ch: DecodedChar::new(encode("K").unwrap()[0], 9.0, 0.9),
        });
        assert!(!revealed(&s.take_learn().unwrap())[0]);
        s.finish();
        assert!(revealed(&s.take_learn().unwrap()).iter().all(|r| *r));
    }

    /// Types `text` on channel 0 of the session's card, from `t0` (one stamp every 0.1 s), as the decoder does.
    fn type_on(s: &mut Session, text: &str, t0: f64) {
        for (i, ch) in text.chars().enumerate() {
            let tokens = if ch == ' ' {
                vec![SPACE]
            } else {
                encode(&ch.to_string()).unwrap()
            };
            for tok in tokens {
                s.cards
                    .on_char(0, &DecodedChar::new(tok, t0 + 0.1 * i as f64, 0.9));
            }
        }
    }

    /// The run station the session's card shows at `now_s`.
    fn run_call(s: &Session, now_s: f64) -> serde_json::Value {
        let card: serde_json::Value = serde_json::from_str(&s.cards.json(now_s)).unwrap();
        card["exchange"]["run"]["call"].clone()
    }

    #[test]
    fn a_new_frequency_in_set_mode_empties_the_automaton_card_and_leaves_the_old_one() {
        // round 2 CRB3-10: `set_mode` with a new `freq_hz` empties the automaton's card; the old card is not touched by a retune
        for (card, emptied) in [("b", true), ("", false)] {
            let config = format!(
                r#"{{"mode":"multi","decoder":"classic","card":"{card}","freq_hz":700,"workspace":"contest","exchange":"RstZone"}}"#
            );
            let mut s = Session::new(&parse_config(&config).unwrap(), &Assets::default()).unwrap();
            type_on(&mut s, "CQ DL1ABC ", 1.0);
            type_on(&mut s, "DL1ABC 5NN 14 ", 3.0);
            assert_eq!(
                run_call(&s, 10.0),
                serde_json::json!("DL1ABC"),
                "card {card:?}"
            );
            s.set_mode(r#"{"mode":"multi","decoder":"classic","freq_hz":900}"#)
                .unwrap();
            let after = run_call(&s, 10.0);
            if emptied {
                assert!(
                    after.is_null(),
                    "the automaton's card is empty after a retune"
                );
            } else {
                assert_eq!(after, serde_json::json!("DL1ABC"), "the old card is kept");
            }
            // the same with `set_context` (a new frequency in the context): the card is typed again first
            type_on(&mut s, "CQ DL1ABC ", 20.0);
            type_on(&mut s, "DL1ABC 5NN 14 ", 22.0);
            assert_eq!(
                run_call(&s, 30.0),
                serde_json::json!("DL1ABC"),
                "card {card:?}, again"
            );
            s.set_context(
                r#"{"mode":"multi","decoder":"classic","card":"{card}","freq_hz":1100,"workspace":"contest","exchange":"RstZone"}"#
                    .replace("{card}", card)
                    .as_str(),
                &Assets::default(),
            )
            .unwrap();
            let after_ctx = run_call(&s, 30.0);
            if emptied {
                assert!(
                    after_ctx.is_null(),
                    "set_context with a new frequency empties the automaton's card"
                );
            } else {
                assert_eq!(
                    after_ctx,
                    serde_json::json!("DL1ABC"),
                    "the old card is kept by set_context"
                );
            }
        }
    }

    /// The events of channel `id`: opened, `DE G3XYZ K` as characters, a revision of the text,
    /// closed. Channel ids rise and are never reused, as in the engine.
    fn channel_events(id: u32) -> Vec<EngineEvent> {
        let t0 = f64::from(id) * 20.0;
        let mut ev = vec![EngineEvent::ChannelOpened {
            channel: id,
            freq_hz: 600.0 + f64::from(id % 50),
            time_s: t0,
        }];
        let mut t = t0 + 1.0;
        for word in ["DE", "G3XYZ", "K"] {
            for tok in encode(word).unwrap() {
                ev.push(EngineEvent::Char {
                    channel: id,
                    ch: DecodedChar::new(tok, t, 1.0),
                });
                t += 0.1;
            }
            ev.push(EngineEvent::Char {
                channel: id,
                ch: DecodedChar::new(SPACE, t, 1.0),
            });
            t += 0.1;
        }
        ev.push(EngineEvent::Revision {
            channel: id,
            t_start: t0 + 1.0,
            t_end: t,
            raw: "DE G3XYZ K".into(),
            ctx: "DE G3XYZ K".into(),
            alternatives: Vec::new(),
            raw_tokens: encode("DE G3XYZ K").unwrap(),
            ctx_tokens: encode("DE G3XYZ K").unwrap(),
        });
        ev.push(EngineEvent::ChannelClosed {
            channel: id,
            time_s: t + 1.0,
        });
        ev
    }

    /// Feeds channels `from..to` in batches; returns the JSON of every batch.
    fn feed(s: &mut Session, from: u32, to: u32) -> Vec<String> {
        let mut out = Vec::new();
        for start in (from..to).step_by(100) {
            s.events = (start..(start + 100).min(to))
                .flat_map(channel_events)
                .collect();
            out.push(s.events_json());
        }
        out
    }

    /// The Contest Radar (M50, T50.1 and T50.2): off outside the Contest, in the Contest a list of the channels with the phase of the newest
    /// transmission, sent once per change; the speed of a CW row is the engine's, an RTTY row has baud and shift and no speed.
    #[test]
    fn the_radar_list_is_fed_in_the_contest_only_and_carries_the_phase() {
        let mut s = session();
        s.events = channel_events(1);
        let _ = s.events_json();
        assert!(
            s.take_radar().is_none(),
            "the radar is off outside the Contest"
        );
        s.set_view(r#"{"workspace":"contest"}"#).unwrap();
        // the channel opened before the radar was on is not in it; a new one is
        let mut ev = vec![EngineEvent::ChannelOpened {
            channel: 7,
            freq_hz: 640.0,
            time_s: 100.0,
        }];
        let mut t = 101.0;
        for word in ["CQ", "TEST", "DL1ABC"] {
            for tok in encode(word).unwrap() {
                ev.push(EngineEvent::Char {
                    channel: 7,
                    ch: DecodedChar::new(tok, t, 0.9),
                });
                t += 0.2;
            }
            ev.push(EngineEvent::Char {
                channel: 7,
                ch: DecodedChar::new(SPACE, t, 1.0),
            });
            t += 0.2;
        }
        ev.push(EngineEvent::Status {
            stream_time_s: t,
            channels: vec![ChannelInfo {
                channel: 7,
                freq_hz: 640.0,
                wpm: Some(24.0),
                key_silence_s: None,
                snr_db: Some(15.5),
            }],
            recording_s: None,
            input_peak_dbfs: -20.0,
        });
        s.play_time_s = Some(t);
        s.events = ev;
        let _ = s.events_json();
        let json = s.take_radar().expect("a list");
        let v: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(v["running"], true);
        let rows = v["rows"].as_array().unwrap();
        assert_eq!(rows.len(), 1, "{json}");
        let r = &rows[0];
        assert_eq!(
            (r["channel"].as_u64(), r["mode"].as_str()),
            (Some(7), Some("cw"))
        );
        assert_eq!(
            (r["wpm"].as_f64(), r["snr_db"].as_f64()),
            (Some(24.0), Some(15.5))
        );
        assert!(r["baud"].is_null() && r["shift_hz"].is_null());
        assert_eq!(r["phase"]["kind"], "cq");
        assert_eq!(r["phase"]["source"], "words");
        assert!(s.take_radar().is_none(), "sent once per change");
        // the clear button forgets the rows
        s.clear_cards();
        let v: serde_json::Value = serde_json::from_str(&s.take_radar().unwrap()).unwrap();
        assert_eq!(v["rows"].as_array().unwrap().len(), 0);
        assert_ne!(v["epoch"], 0, "a new epoch");
    }

    /// T50.10, P6: the DX area has the Radar and the queue too; the Ragchew area does not.
    #[test]
    fn the_radar_list_is_fed_in_the_dx_area_too_and_not_in_ragchew() {
        let mut s = session();
        s.set_view(r#"{"workspace":"dx"}"#).unwrap();
        assert!(s.take_radar().is_some(), "the DX area has the list");
        s.set_view(r#"{"workspace":"ragchew"}"#).unwrap();
        assert!(s.take_radar().is_none(), "ragchew has none");
    }

    /// Smart S&P and the queue (M50, T50.3 and T50.4) ride on the list of the radar: scores per row, the three places, the profile from
    /// `set_sap`, an action with an old key is cancelled, and nothing of it is a command of a radio (the session has no radio at all).
    #[test]
    fn the_radar_list_carries_the_scores_the_queue_and_the_actions() {
        let mut s = session();
        s.set_view(r#"{"workspace":"contest"}"#).unwrap();
        let mut ev = vec![EngineEvent::ChannelOpened {
            channel: 7,
            freq_hz: 640.0,
            time_s: 100.0,
        }];
        let mut t = 101.0;
        for word in ["CQ", "TEST", "DL1ABC"] {
            for tok in encode(word).unwrap() {
                ev.push(EngineEvent::Char {
                    channel: 7,
                    ch: DecodedChar::new(tok, t, 0.9),
                });
                t += 0.2;
            }
            ev.push(EngineEvent::Char {
                channel: 7,
                ch: DecodedChar::new(SPACE, t, 1.0),
            });
            t += 0.2;
        }
        // 2 s of silence after the CQ: it has ended, the window is open
        t += 2.0;
        ev.push(EngineEvent::Status {
            stream_time_s: t,
            channels: vec![ChannelInfo {
                channel: 7,
                freq_hz: 640.0,
                wpm: Some(22.0),
                key_silence_s: None,
                snr_db: Some(15.5),
            }],
            recording_s: None,
            input_peak_dbfs: -20.0,
        });
        s.play_time_s = Some(t);
        s.events = ev;
        let _ = s.events_json();
        let v: serde_json::Value = serde_json::from_str(&s.take_radar().unwrap()).unwrap();
        assert_eq!(v["sap"]["version"], "sap-1");
        let sc = &v["sap"]["scores"][0];
        assert_eq!(
            (sc["channel"].as_u64(), sc["group"].as_str()),
            (Some(7), Some("window"))
        );
        assert!(sc["points"].as_u64().unwrap() > 50, "{sc}");
        // T50.10, P1: the window says how many whole seconds are left of it (8 s, the CQ ended about 2 s ago)
        assert!(
            sc["window_left_s"]
                .as_u64()
                .is_some_and(|n| (1..=8).contains(&n)),
            "{sc}"
        );
        assert_eq!(sc["reasons"][0]["kind"], "cq_ended");
        assert_eq!(v["sap"]["queue"]["slots"][0], 7);
        let epoch = v["epoch"].as_u64().unwrap();
        // the profile changes the points, not the group
        s.set_sap(r#"{"own_wpm":8,"strategy":"quiet"}"#).unwrap();
        let w: serde_json::Value = serde_json::from_str(&s.take_radar().unwrap()).unwrap();
        assert_eq!(w["sap"]["profile"]["strategy"], "quiet");
        assert_eq!(w["sap"]["profile"]["own_wpm"], 8.0);
        assert!(w["sap"]["scores"][0]["points"].as_u64() < sc["points"].as_u64());
        assert!(s.set_sap(r#"{"strategy":"x"}"#).is_err());
        // an action with the key of the moment
        let ok = s
            .sap_action(&format!(
                r#"{{"kind":"listen","epoch":{epoch},"channel":7}}"#
            ))
            .unwrap();
        let ok: serde_json::Value = serde_json::from_str(&ok).unwrap();
        assert_eq!(
            (ok["outcome"].as_str(), ok["freq_hz"].as_f64()),
            (Some("listen"), Some(640.0))
        );
        // the key of an old epoch, or of a station that is not there, does nothing
        let old = s
            .sap_action(r#"{"kind":"pin","epoch":99,"channel":7}"#)
            .unwrap();
        assert!(old.contains("cancelled"));
        let gone = s
            .sap_action(&format!(r#"{{"kind":"pin","epoch":{epoch},"channel":8}}"#))
            .unwrap();
        assert!(gone.contains("cancelled"));
        assert!(s.sap_action(r#"{"kind":"fly"}"#).is_err());
        let pinned = s
            .sap_action(&format!(r#"{{"kind":"pin","epoch":{epoch},"channel":7}}"#))
            .unwrap();
        assert!(pinned.contains("applied"));
        let x: serde_json::Value = serde_json::from_str(&s.take_radar().unwrap()).unwrap();
        assert_eq!(x["sap"]["queue"]["pinned"], 7);
        assert!(
            x["sap"]["queue"]["slots"].as_array().unwrap().is_empty(),
            "the pinned station is not in the three too"
        );
        // the clear button: a new epoch drops the pin
        s.clear_cards();
        let y: serde_json::Value = serde_json::from_str(&s.take_radar().unwrap()).unwrap();
        assert!(y["sap"]["queue"]["pinned"].is_null());
    }

    #[test]
    fn an_rtty_session_has_rtty_rows_with_baud_and_shift() {
        let config =
            parse_config(r#"{"decoder":"rtty","rtty_baud":50.0,"rtty_shift_hz":425.0}"#).unwrap();
        let mut s = Session::new(&config, &Assets::default()).unwrap();
        s.set_view(r#"{"workspace":"contest"}"#).unwrap();
        s.play_time_s = Some(5.0);
        s.events = vec![EngineEvent::ChannelOpened {
            channel: 0,
            freq_hz: 2210.0,
            time_s: 0.0,
        }];
        let _ = s.events_json();
        let v: serde_json::Value = serde_json::from_str(&s.take_radar().unwrap()).unwrap();
        let r = &v["rows"][0];
        assert_eq!(r["mode"], "rtty");
        assert_eq!(
            (r["baud"].as_f64(), r["shift_hz"].as_f64()),
            (Some(50.0), Some(425.0))
        );
        assert!(
            r["wpm"].is_null() && r["snr_db"].is_null(),
            "an RTTY row has no WPM and no level"
        );
    }

    #[test]
    fn a_long_session_keeps_bounded_data_per_channel() {
        let mut s = session();
        feed(&mut s, 0, 50_000);
        let (wc, wchars) = s.words.retained();
        let (pc, pwords) = s.senders.retained();
        assert!(wc <= MAX_CLOSED_CHANNELS_KEPT, "word histories: {wc}");
        assert!(wchars <= MAX_CLOSED_CHANNELS_KEPT * 12, "{wchars}");
        assert!(pc <= MAX_CLOSED_CHANNELS_KEPT, "paragraphs: {pc}");
        assert!(pwords <= MAX_CLOSED_CHANNELS_KEPT * 3, "{pwords}");
        assert!(
            s.freqs.len() <= MAX_CLOSED_CHANNELS_KEPT,
            "{}",
            s.freqs.len()
        );
        assert!(s.closed.len() <= MAX_CLOSED_CHANNELS_KEPT);
    }

    #[test]
    fn dropping_old_channels_changes_nothing_the_page_shows() {
        // 300 channels pass the limit of 64 several times; the events are the same as with
        // nothing ever dropped (a normal session of a few channels never reaches the limit)
        let mut kept = session();
        let mut all = session();
        all.max_closed_kept = usize::MAX;
        let a = feed(&mut kept, 0, 300);
        let b = feed(&mut all, 0, 300);
        assert_eq!(a, b);
        assert!(
            a.iter().any(|j| j.contains("\"sender\"")),
            "senders were announced"
        );
        assert!(a.iter().any(|j| j.contains("\"words\"")));
        assert!(a.iter().any(|j| j.contains("\"revision\"")));
        assert!(kept.freqs.len() < all.freqs.len());
        assert_eq!(all.words.retained().0, 300);
    }
}
