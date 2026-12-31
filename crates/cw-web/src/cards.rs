//! The side cards of the page (T18.6): callsign chips and, for the active work area only, the
//! exchange of the contest, the DX station's rhythm or the notes of the ragchew QSO. The trackers
//! are the ones of the desktop window (`cw_lang`); this module feeds them with the engine's
//! events and turns their views into JSON. The page only draws.

use cw_core::decoder::DecodedChar;
use cw_core::token::SPACE;
use cw_engine::paragraph::clock_for;
use cw_engine::utc::{Ages, StreamClock};
use cw_engine::waterfall::TUNE_BAND_HZ;
use cw_lang::calltracker::{CallCandidate, CallStatus};
use cw_lang::cty::CtyTable;
use cw_lang::dxlisten::{DxListenTracker, Trend};
use cw_lang::dxwatch::{DxView, DxWatch, FREE_SHOWN_S};
use cw_lang::exchtracker::{display_field, ExchangeView};
use cw_lang::firstwords::{AreaFirst, First, FirstWords};
use cw_lang::qso::QsoBank;
use cw_lang::qsonotes::{NoteField, NotesView, QsoNotes};
use cw_lang::reread::{Cleared as ClearedText, FinalText, Judged, KEEP_S};
use cw_lang::{CallBook, ExchangeFormat};
use serde::Serialize;
use std::collections::VecDeque;
use std::sync::Arc;

/// Callsign candidates the session keeps (newest first). The page shows the newest N of them
/// (setting "number of callsigns", 4-40, 12 by default as in the window).
pub const MAX_CALLS: usize = 40;
/// How many finished exchanges the card lists.
pub const PREVIOUS_SHOWN: usize = 5;

/// The work area whose card is computed.
pub use cw_lang::workspace::Workspace;

/// One chip of the callsign panel.
#[derive(Serialize)]
struct Chip {
    /// The number of the candidate (`CallCandidate::id`): the same station keeps its place on the page (T38.17).
    id: u32,
    call: String,
    count: u32,
    exact: bool,
    partial: bool,
    country: Option<String>,
    prefix: Option<String>,
    alts: Vec<String>,
    min_conf: f32,
    t_last: f64,
}

#[derive(Serialize)]
struct Previous {
    clock: String,
    call: Option<String>,
    report: Option<String>,
    field: Option<String>,
    /// The zone of this exchange does not fit its sender (the page marks the line, as the program does).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    warn: bool,
}

#[derive(Serialize)]
struct ExchangeCard {
    /// `zone`, `serial`, `power` or `field`: which caption the page puts over the third field.
    caption: &'static str,
    /// The exchange has a second field after the first (CQ WW RTTY: the state or province, T52.9): the page draws a fourth column.
    /// Left out for any other exchange, so that their JSON is as it was.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    two_fields: bool,
    call: Option<String>,
    report: Option<String>,
    field: Option<String>,
    field_display: Option<String>,
    times: u32,
    alts: Vec<String>,
    zone_ok: Option<bool>,
    /// The zone check's finding: the zone sent, the callsign it was checked against, the zones of its country.
    zone_note: Option<ZoneNoteJson>,
    /// `call` is the sender the text names (`<to> DE <from>`).
    sender: bool,
    /// The run station (CQ / run) and the caller (the station worked): the two fixed areas of the card.
    run: AreaJson,
    caller: AreaJson,
    /// The operator swapped the roles of this exchange (UX38-6): the card says so, and the button is pressed.
    swapped: bool,
    /// A swap can do anything now: there is a current exchange (UX38-10). The button and the key X are on only then.
    swappable: bool,
    /// The cards per channel (multi mode, the switch on), in the order of frequency; left out when the switch is off.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    channels: Vec<ChannelCardJson>,
    /// The channel whose card is shown while the page follows the last speaker (`QsoBank::selected_channel` with no pick).
    #[serde(skip_serializing_if = "Option::is_none")]
    follow: Option<u32>,
    previous: Vec<Previous>,
}

/// The card of one channel.
#[derive(Serialize)]
struct ChannelCardJson {
    channel: u32,
    /// Older channel ids whose card this one took over (a selection that names one of them is this channel's).
    was: Vec<u32>,
    hz: f64,
    /// Stream time of the newest exchange of the channel, `None` before one was heard.
    t_last: Option<f64>,
    /// Seconds since the channel closed, `None` while it is open (the line is drawn dimmed with the age, RU-5).
    closed_for: Option<f64>,
    /// The line of the list: both stations with what they sent and whether a zone does not fit (RU-18).
    row: ChannelRowJson,
    run: AreaJson,
    caller: AreaJson,
    /// The swap state of this channel's card (UX38-6, UX38-10).
    swapped: bool,
    swappable: bool,
    /// The list under this card (RU-7).
    previous: Vec<Previous>,
}

/// What a line of the list of channels says besides the frequency (`cw_lang::qso::ChannelRow`).
#[derive(Serialize)]
struct ChannelRowJson {
    run: String,
    caller: String,
    warn: bool,
    run_warn: bool,
    caller_warn: bool,
}

/// One of the two fixed areas of the exchange card (the run station, the caller).
#[derive(Serialize)]
struct AreaJson {
    /// The callsign the area shows: `?` when the role is not known, `None` for an empty area.
    call: Option<String>,
    /// The callsign heard in front of the report when the sender is not known (`to S52AB`).
    to: Option<String>,
    report: Option<String>,
    field: Option<String>,
    field_display: Option<String>,
    times: u32,
    alts: Vec<String>,
    /// The second field of a two-field exchange (the state or province of CQ WW RTTY, T52.9); left out for any other exchange.
    #[serde(skip_serializing_if = "Option::is_none")]
    field2: Option<String>,
    /// The other readings of the second field.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    alts2: Vec<String>,
    zone_ok: Option<bool>,
    zone_note: Option<ZoneNoteJson>,
    /// What the first reading had in the places of the values that only the second opinion read (T67.16); left out when there is none, so that the
    /// JSON without a second opinion is as it was.
    #[serde(skip_serializing_if = "Option::is_none")]
    first: Option<AreaFirstJson>,
    /// The values ([`VALUES`]) that only the first reading has so far: the second opinion has not judged them (T67.16). Left out when there are none.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    unjudged: Vec<&'static str>,
    /// What the card itself has read where `call` is a callsign of the list (T67.20); left out where it is not.
    #[serde(skip_serializing_if = "Option::is_none")]
    read: Option<String>,
    /// The caller's field was read in one transmission only (T67.45, [`cw_lang::exch_card::check_by_ear`]); left out where it is not so.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    by_ear: bool,
}

/// The names of the values of an area, in the order of [`cw_lang::qso::Unjudged`].
const VALUES: [&str; 4] = ["call", "report", "field", "field2"];

/// The marks of the values of an area ([`cw_lang::firstwords::AreaFirst`]), by the names of the values; one without a mark is left out.
#[derive(Serialize)]
struct AreaFirstJson {
    #[serde(skip_serializing_if = "Option::is_none")]
    call: Option<FirstJson>,
    #[serde(skip_serializing_if = "Option::is_none")]
    report: Option<FirstJson>,
    #[serde(skip_serializing_if = "Option::is_none")]
    field: Option<FirstJson>,
    #[serde(skip_serializing_if = "Option::is_none")]
    field2: Option<FirstJson>,
}

/// One mark: what the card showed in the place of the value or the first reading had there (empty: nothing), and whether the value is of the second decoder
/// (else the context changed the first reading).
#[derive(Serialize)]
struct FirstJson {
    text: String,
    second: bool,
}

impl AreaFirstJson {
    /// `None` when no value of the area has a mark.
    fn of(marks: AreaFirst) -> Option<Self> {
        if marks == AreaFirst::default() {
            return None;
        }
        let json = |m: Option<First>| {
            m.map(|m| FirstJson {
                text: m.text,
                second: m.second,
            })
        };
        Some(AreaFirstJson {
            call: json(marks.call),
            report: json(marks.report),
            field: json(marks.field),
            field2: json(marks.field2),
        })
    }
}

#[derive(Serialize)]
struct ZoneNoteJson {
    zone: u8,
    call: String,
    allowed: Vec<u8>,
}

#[derive(Serialize)]
struct Worked {
    clock: String,
    call: String,
    country: Option<String>,
    partial: bool,
    mine: bool,
    /// Where it called, Hz above the DX station (FUNC3); `None` = unknown.
    #[serde(skip_serializing_if = "Option::is_none")]
    offset_hz: Option<f64>,
}

#[derive(Serialize)]
struct Listening {
    text: String,
    t: f64,
}

#[derive(Serialize)]
struct ListensAt {
    /// The caller answered last minus the DX station, Hz; `None` = unknown.
    offset_hz: Option<f64>,
    /// Stream time of that answer.
    t: Option<f64>,
    /// The places of the last answers, newest first (the marks on the waterfall).
    places: Vec<f64>,
    /// The place is from before a change of the tone.
    moved: bool,
    /// Answers with a known place among the last `recent`.
    known: usize,
    recent: usize,
    /// `up`, `down`, `steady`; `None` = no direction yet.
    trend: Option<&'static str>,
}

#[derive(Serialize)]
struct DxCard {
    dx_call: Option<String>,
    free: bool,
    listening: Option<Listening>,
    rate_per_min: f32,
    /// The rate as stations per hour; `None` while there is no data (the card shows a dash).
    rate_per_hour: Option<u32>,
    suggest: Option<String>,
    /// The report of the DX station (`5NN`), `None` when it was not heard (T39.54: the card's caption row).
    rst: Option<String>,
    worked: Vec<Worked>,
    /// The card shows something that the second opinion has not judged yet (T67.30).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    unjudged: bool,
    /// Where the station really listens (FUNC3); `None` while the callers are not read.
    #[serde(skip_serializing_if = "Option::is_none")]
    listens_at: Option<ListensAt>,
}

#[derive(Serialize)]
struct NoteFieldJson {
    id: &'static str,
    value: String,
    seen: u32,
    edited: bool,
}

#[derive(Serialize)]
struct NotesCard {
    fields: Vec<NoteFieldJson>,
    rst_display: String,
    line: String,
    history: Vec<String>,
}

#[derive(Serialize)]
struct Body {
    workspace: Workspace,
    calls: Vec<Chip>,
    /// The first reading has a callsign that the second opinion has not judged yet: the list may be about to get it (T67.16). Left out when it has not.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    calls_wait: bool,
    /// The labels of the tracks at their tones, in every work area (T39.36, T39.59), as the program's: of every card per channel in the multi
    /// mode, of the one channel otherwise; empty when no track has a known call.
    channel_calls: Vec<ChannelCallJson>,
    exchange: Option<ExchangeCard>,
    dx: Option<DxCard>,
    notes: Option<NotesCard>,
}

/// The label of one track ([`track_label`]) and its channel.
#[derive(Serialize)]
struct ChannelCallJson {
    channel: u32,
    call: String,
}

/// Whether the DX card shows something that only the first reading has (T67.30; `dx_unjudged` of the program is the twin): a station it answered, where it listens or
/// "free now" was read from one of the characters `heard`, which the second opinion has not judged yet.
fn dx_unjudged(v: &DxView, heard: &VecDeque<(u32, f64)>) -> bool {
    let cq = v.last_cq_or_qrz_t.filter(|_| v.free_since.is_some());
    let shown = (v.worked.iter().map(|w| w.t)).chain(v.listening.iter().map(|l| l.t));
    let waits = |t: f64| heard.iter().any(|(_, h)| (h - t).abs() < 1e-3);
    shown.chain(cq).any(waits)
}

/// The report of the DX station (T39.54): the newest exchange of the area that shows its callsign (the run station first),
/// `None` while the DX callsign is not set or no report of it was heard. Where the card shows a callsign of the list, `read` is what it has
/// read itself: the DX station may be that one too (T67.20). Same rule as the program's DX card.
fn dx_report(
    areas: &cw_lang::qso::Areas,
    read: &[Option<String>; 2],
    dx_call: Option<&str>,
) -> Option<String> {
    let dx = dx_call?.trim().to_uppercase();
    if dx.is_empty() {
        return None;
    }
    [&areas.run, &areas.caller]
        .into_iter()
        .zip(read)
        .find(|(a, read)| cw_lang::exch_card::is_station(a, read.as_deref(), &dx))
        .and_then(|(a, _)| a.exchange.as_ref())
        .and_then(|e| e.report.clone())
}

/// A number rounded to a fixed step (`scale` 1000 = three decimals): the JSON must not depend on the last bits of the model's output.
fn round(v: f32, scale: f32) -> f32 {
    (v * scale).round() / scale
}

/// The name of a note field in the JSON (and in `edit_note`).
pub fn note_id(f: NoteField) -> &'static str {
    match f {
        NoteField::TheirCall => "their_call",
        NoteField::Name => "name",
        NoteField::Qth => "qth",
        NoteField::RstForMe => "rst_for_me",
        NoteField::Rig => "rig",
        NoteField::Pwr => "pwr",
        NoteField::Ant => "ant",
        NoteField::Wx => "wx",
        NoteField::Age => "age",
    }
}

/// The note field of a name from [`note_id`].
pub fn note_field(id: &str) -> Option<NoteField> {
    NoteField::ALL.into_iter().find(|f| note_id(*f) == id)
}

/// Which caption goes over the field after the report.
fn caption(f: &ExchangeFormat) -> &'static str {
    // an exchange with two fields (T52.9): the caption of the first one; the page names the second `card_state`
    match f.first_field() {
        ExchangeFormat::RstZone | ExchangeFormat::RstItuZone => "zone",
        ExchangeFormat::RstSerial => "serial",
        ExchangeFormat::RstPower => "power",
        _ => "field",
    }
}

/// The field of a line of the list of finished exchanges: the first field as the card shows it and, for a two-field exchange, the second
/// after it (`05 CA`, T52.9).
fn previous_field(v: &ExchangeView, fmt: &ExchangeFormat) -> Option<String> {
    let first = v.field.as_deref().map(|f| display_field(f, fmt));
    match (first, v.field2.as_deref()) {
        (Some(a), Some(b)) => Some(format!("{a} {b}")),
        (None, Some(b)) => Some(b.to_string()),
        (a, None) => a,
    }
}

/// Everything the cards show, fed by the engine's events.
pub struct Cards {
    workspace: Workspace,
    format: ExchangeFormat,
    dx_call: Option<String>,
    my_call: String,
    clock: Option<StreamClock>,
    /// (stream time, seconds): there the receiver had been away for so long, and the clock did not know it yet.
    away: (f64, f64),
    cty: Option<Arc<CtyTable>>,
    /// The country list for the check of the zone on the card as the field is read: set only where the engine's zone check
    /// runs too (a contest profile with a CQ zone, with the language model), so that the card never warns without it.
    zone_cty: Option<Arc<CtyTable>>,
    calls: Vec<CallCandidate>,
    exch: QsoBank,
    /// The mode with one signal: its channel is labelled with the station heard on it.
    one_signal: bool,
    /// The open channels.
    open: std::collections::BTreeSet<u32>,
    dx: DxWatch,
    /// Where the DX station listens (FUNC3); fed only while `dx_listen_on`.
    dx_listen: DxListenTracker,
    dx_listen_on: bool,
    notes: QsoNotes,
    last: Option<String>,
    /// The time of the last letter that the cards were given.
    last_char_s: Option<f64>,
    /// What the last "clear" took away, for "Undo".
    cleared: Option<Cleared>,
    /// The final text of what was sent before that "clear", which came since then (T67.16).
    cleared_text: ClearedText,
    /// Both readings of the channels with a second opinion, for the marks of the exchange card. A "clear" and the end of a channel leave them: a
    /// callsign that the first reading had some minutes ago has no mark.
    first_words: FirstWords,
    /// See [`Cards::set_calls_wait`].
    calls_wait: bool,
    /// The channel and the time of the characters that wait for the second opinion, and whether the DX card shows one of them.
    heard: VecDeque<(u32, f64)>,
    dx_unjudged: bool,
    /// The zone warnings of the engine (as the page's JSON events) that wait for the evidence of the card (RU5-3).
    zone_hold: cw_lang::qso::ZoneSignHold<String>,
}

/// The text-derived data a "clear" took away.
struct Cleared {
    calls: Vec<CallCandidate>,
    /// The channels that were open then.
    open: std::collections::BTreeSet<u32>,
    exch: QsoBank,
    dx: DxWatch,
    dx_listen: DxListenTracker,
    notes: QsoNotes,
}

impl Cards {
    /// Cards for a work area. `my_call` is the operator's callsign (may be empty).
    pub fn new(
        workspace: Workspace,
        format: ExchangeFormat,
        dx_call: Option<String>,
        my_call: &str,
        clock: Option<StreamClock>,
        cty: Option<Arc<CtyTable>>,
    ) -> Self {
        let mine = my_call.trim().to_uppercase();
        let mut exch = QsoBank::new(format.clone(), &mine);
        exch.set_zones(cty.as_ref());
        Cards {
            workspace,
            exch,
            one_signal: false,
            open: std::collections::BTreeSet::new(),
            format,
            dx: DxWatch::new(dx_call.clone()),
            dx_listen: DxListenTracker::new(),
            dx_listen_on: false,
            dx_call,
            notes: QsoNotes::new((!mine.is_empty()).then(|| mine.clone())),
            my_call: mine,
            clock,
            away: (0.0, 0.0),
            cty,
            zone_cty: None,
            calls: Vec::new(),
            last: None,
            last_char_s: None,
            cleared: None,
            cleared_text: ClearedText::default(),
            first_words: FirstWords::default(),
            calls_wait: false,
            heard: VecDeque::new(),
            dx_unjudged: false,
            zone_hold: cw_lang::qso::ZoneSignHold::new(),
        }
    }

    /// Switches the check of the zone on the card as the field is read on (`Some(list)`) or off. The caller does it where the
    /// engine's zone check runs too, so that the card warns the same way the text does, only sooner (L7-U4).
    pub fn set_zone_list(&mut self, list: Option<Arc<CtyTable>>) {
        self.zone_cty = list;
    }

    /// The known callsigns, for those that the cards take from the list ([`QsoBank::set_book`]).
    pub fn set_book(&mut self, book: Option<Arc<CallBook>>) {
        self.exch.set_book(book);
    }

    /// When the decoder stamps its letters ([`QsoBank::set_stamp`]); `None` for RTTY.
    pub fn set_stamp(&mut self, stamp: Option<cw_lang::wf_letters::Stamp>) {
        self.exch.set_stamp(stamp);
    }

    /// The hidden card engine (T38.20 B2–B4): the old card, or the automaton beside it (`?card=b`); see [`cw_lang::qso::CardEngine`].
    pub fn set_card_engine(&mut self, engine: cw_lang::qso::CardEngine) {
        self.exch.set_engine(engine);
    }

    /// The receive frequency changed by `moved_hz`, `stepped_hz` of it with steps of the keys or of the wheel: the automaton's cards are empty (plan
    /// B 2.4, decision 2026-12-04 3). The old card is not touched, so the `Legacy` engine has no effect on it (CRB2-1). When the mode until now had
    /// one signal, the callsign at its tone goes unless this was fine tuning (T39.36, [`QsoBank::tune_signal`]).
    pub fn retune(&mut self, moved_hz: f64, stepped_hz: f64) {
        self.exch.retune();
        if self.one_signal {
            self.exch.tune_signal(moved_hz, stepped_hz);
        }
    }

    /// The dial of the radio was turned by hand and the band moved by `delta_hz`, read at the stream time `at_s`; `tone_hz` is the one
    /// tone that is listened to ([`QsoBank::turn_dial`], [`QsoBank::note_turn`]).
    pub fn turn_dial(&mut self, delta_hz: f64, tone_hz: Option<f64>, at_s: f64) {
        self.exch.note_turn(delta_hz, at_s);
        self.exch.turn_dial(delta_hz, tone_hz, TUNE_BAND_HZ);
    }

    /// The radio hears the band the other way round ([`QsoBank::mirror_freqs`]).
    pub fn mirror_freqs(&mut self, c_hz: f64) {
        self.exch.mirror_freqs(c_hz);
    }

    /// The one signal, if the mode has one, was tuned to `hz`; the receiver follows it by `follows_hz` ([`QsoBank::tune_to`]).
    pub fn tune_to(&mut self, hz: f64, follows_hz: f64) {
        if self.one_signal {
            self.exch.tune_to(hz, follows_hz);
        }
    }

    /// The one card is of a station that is not there any more ([`QsoBank::leave_card`]).
    pub fn leave_card(&mut self) {
        self.exch.leave_card();
    }

    /// The radio went somewhere else: no callsign heard before names a tone there ([`QsoBank::leave_place`]).
    pub fn leave_place(&mut self) {
        self.exch.leave_place();
    }

    /// The whole spectrum moved by `delta_hz` (the radio was tuned): the cards of the channels move with it ([`QsoBank::shift_freqs`]).
    pub fn shift_freqs(&mut self, delta_hz: f64) {
        self.exch.shift_freqs(delta_hz, TUNE_BAND_HZ);
    }

    /// Every channel has a card of its own (the multi mode, behind a switch that is off by default).
    pub fn set_per_channel(&mut self, on: bool) {
        self.exch.set_per_channel(on);
    }

    /// The models of the channels are fed (CW in every mode) whether or not they are drawn (RU5-6).
    pub fn set_collect_channels(&mut self, on: bool) {
        self.exch.set_collect_channels(on);
    }

    /// Whether the mode has one signal: the label of its channel is then in the JSON without the cards per channel (T39.36).
    pub fn set_one_signal(&mut self, on: bool) {
        if on && !self.one_signal {
            self.exch.pick_signal();
        }
        self.one_signal = on;
    }

    /// The callsigns the Radar has for the open channels ([`cw_lang::qso::QsoBank::set_tone_calls`]).
    pub fn set_tone_calls(&mut self, calls: Vec<(u32, cw_lang::qso::AtTone)>) {
        self.exch.set_tone_calls(calls, self.one_signal);
    }

    /// Whether the mode has one signal ([`Cards::set_one_signal`]).
    pub fn one_signal(&self) -> bool {
        self.one_signal
    }

    /// The engine opened `channel` at `hz`. `true`: the dial of the radio brought another station to the one tone ([`QsoBank::open_channel`]).
    pub fn open_channel(&mut self, channel: u32, hz: f64) -> bool {
        self.open.insert(channel);
        let next = self.exch.open_channel(channel, hz);
        self.dx.set_tones(self.exch.tones());
        next
    }

    /// The frequency of an open channel (the label of its card, the callsigns that belong to it).
    pub fn set_channel_freq(&mut self, channel: u32, hz: f64) {
        self.open.insert(channel);
        self.exch.set_channel_freq(channel, hz);
    }

    /// The key silence of a channel with a key mask (T38.6): the three trackers that read the words
    /// end a word on it (`cw_lang::wordfeed`).
    pub fn set_key_silence(&mut self, channel: u32, silence_s: Option<f64>) {
        self.exch.set_key_silence(channel, silence_s);
        self.dx.set_key_silence(channel, silence_s);
        self.notes.set_key_silence(channel, silence_s);
    }

    /// The key of `channel` was down from `t_start` to `t_end` ([`DxWatch::key_run`], T67.46d).
    pub fn key_run(&mut self, channel: u32, t_start: f64, t_end: f64) {
        self.dx.key_run(channel, t_start, t_end);
    }

    /// The key of `channel` went down at `t` after a rest ([`DxWatch::key_down`], T67.46d).
    pub fn key_down(&mut self, channel: u32, t: f64) {
        self.dx.key_down(channel, t);
    }

    /// Whether the check of the zone as the field is read is on.
    pub fn checks_zone(&self) -> bool {
        self.zone_cty.is_some()
    }

    /// Changes the work area, the exchange of the contest, the DX callsign and the own callsign
    /// (what the card needs); the collected data stays.
    pub fn set_view(
        &mut self,
        workspace: Workspace,
        format: ExchangeFormat,
        dx_call: Option<String>,
        my_call: &str,
    ) {
        self.workspace = workspace;
        if format != self.format {
            self.exch.set_format(format.clone());
            self.format = format;
        }
        if dx_call != self.dx_call {
            self.dx.set_dx_call(dx_call.clone());
            self.dx_listen.set_dx_call(dx_call.as_deref());
            self.dx_call = dx_call;
        }
        let mine = my_call.trim().to_uppercase();
        self.notes
            .set_my_call((!mine.is_empty()).then(|| mine.clone()));
        self.exch.set_own_call(&mine);
        self.my_call = mine;
    }

    /// One source of the certainty of a callsign: a row of the Radar whose callsign stands on the main card or
    /// on a card of a channel is as sure as the card shows it (`cw_lang::exch_card::card_certainty`; the program does the same in `radar_frame`).
    pub fn card_certainty(&self, rows: &mut [cw_lang::radar::RadarRow]) {
        let cards = self.exch.cards_as_heard(self.zone_cty.as_deref());
        cw_lang::exch_card::card_certainty(rows, &cards.iter().collect::<Vec<_>>());
    }

    /// At the stream time `now_s` the receiver has been away for `away_s` seconds (0: it is there), for the ages.
    pub fn set_away(&mut self, away_s: f64, now_s: f64) {
        self.away = (now_s, away_s);
    }

    /// The ages at the stream time `now_s`: the outage counts until the sound that came after it is as long, or the clock knows it.
    pub fn ages(&self, now_s: f64) -> Ages {
        let (at, away_s) = self.away;
        let known = self.clock.as_ref().is_some_and(|c| c.breaks(at, now_s));
        let left = if known {
            0.0
        } else {
            away_s - (now_s - at).max(0.0)
        };
        Ages::new(self.clock.as_ref(), left.max(0.0))
    }

    /// The clock of the stream knows more now: the receiver came back after an outage (T44.41).
    pub fn set_clock(&mut self, clock: Option<StreamClock>) {
        self.clock = clock;
    }

    /// Changes the own callsign (the notes and the DX card's own line).
    pub fn set_my_call(&mut self, my_call: &str) {
        let mine = my_call.trim().to_uppercase();
        self.notes
            .set_my_call((!mine.is_empty()).then(|| mine.clone()));
        self.exch.set_own_call(&mine);
        self.my_call = mine;
    }

    /// Whether the callers of the DX station are read (FUNC3.3). Switched off, what is known of them is forgotten.
    pub fn set_dx_listen(&mut self, on: bool) {
        if self.dx_listen_on && !on {
            self.dx_listen.clear();
        }
        self.dx_listen_on = on;
    }

    /// The offsets read so far no longer hold (another tone).
    pub fn on_pileup_reset(&mut self) {
        self.dx_listen.forget_readings();
    }

    /// A callsign read among the callers.
    pub fn on_pileup_word(&mut self, w: &cw_engine::PileupWord) {
        self.dx_listen.heard(&w.word, w.offset_hz);
    }

    /// A decoded character.
    pub fn on_char(&mut self, channel: u32, ch: &DecodedChar) {
        self.hear(channel, ch, false);
    }

    /// [`Cards::on_char`] for a character that `waits` for the second opinion (T67.16): the exchange and the DX card show it until
    /// [`Cards::final_text`] brings the judged text, the notes read only that.
    pub fn hear(&mut self, channel: u32, ch: &DecodedChar, waits: bool) {
        if ch.token != SPACE && !ch.is_word_cut() {
            self.last_char_s = Some(ch.time_s);
        }
        self.exch.hear(channel, ch, waits);
        self.dx.hear(channel, ch, waits);
        if waits {
            if !ch.is_word_cut() {
                self.first_words.push(channel, ch);
                self.heard.push_back((channel, ch.time_s));
            }
        } else {
            self.notes.push(channel, ch);
        }
    }

    /// The second decoder read what `channel` sent between these times (a revision of the second opinion; its text comes with [`Cards::final_text`]).
    pub fn second_reading(&mut self, channel: u32, t_start: f64, t_end: f64) {
        self.first_words.second(channel, t_start, t_end);
    }

    /// The second opinion has judged the text of `channel` up to `t` ([`cw_engine::EngineEvent::FinalText`]): the list of callsigns and the notes read
    /// it for the first time, the exchange and the DX card in the place of the first reading (from the next [`Cards::on_tick`] on).
    pub fn final_text(
        &mut self,
        channel: u32,
        t: f64,
        mut chars: Vec<DecodedChar>,
        mut calls: Vec<CallCandidate>,
    ) {
        self.exch.final_text(channel, t, &chars, &calls);
        self.dx.final_text(channel, t, &chars);
        self.first_words.final_text(channel, t, &chars);
        self.cleared_text
            .take_out(channel, t, &mut chars, &mut calls);
        self.notes.final_text(channel, &chars);
        self.list_final(calls);
    }

    /// Whether the list of callsigns waits for the second opinion, as [`Cards::json`] says next: `judged` knows what the first reading has that is not
    /// judged yet at the stream time `now_s`. A callsign from before the "clear" does not count. The mark of the DX card comes from it too.
    pub fn set_calls_wait(&mut self, judged: &Judged, now_s: f64) {
        self.calls_wait = judged.calls_wait(&self.cleared_text, now_s);
        let waits =
            |c: u32, t: f64| t >= now_s - KEEP_S && judged.awaits(c) && !judged.covers(c, t);
        self.heard.retain(|(c, t)| waits(*c, *t));
        self.dx_unjudged = !self.heard.is_empty() && dx_unjudged(&self.dx.view(now_s), &self.heard);
    }

    /// A channel was closed.
    pub fn on_closed(&mut self, channel: u32) {
        self.open.remove(&channel);
        self.exch.end_channel(channel);
        self.dx.end_channel(channel);
        self.notes.end_channel(channel);
    }

    /// Stream time advanced.
    pub fn on_tick(&mut self, now_s: f64) {
        self.exch.tick(now_s);
        self.dx.set_tones(self.exch.tones());
        self.dx.tick(now_s);
        if self.dx_listen_on {
            self.dx_listen.follow(&self.dx.view(now_s), now_s);
        }
        self.notes.tick(now_s);
    }

    /// The tracker found a callsign (or more evidence for one): the chip and the exchange's call.
    pub fn on_call(&mut self, c: &CallCandidate) {
        self.candidate(c, false);
    }

    /// [`Cards::on_call`] for a callsign that `waits` for the second opinion (T67.16): it holds on the exchange until [`Cards::final_text`] says which
    /// callsigns there were, and makes no chip.
    pub fn candidate(&mut self, c: &CallCandidate, waits: bool) {
        self.exch.candidate(c, waits);
        if !waits {
            self.list_call(c.clone());
        }
    }

    /// Puts a callsign at the top of the list. One chip per callsign: the same reading from an earlier session ("Set", a new file) is the same station
    /// (RU5-16).
    fn list_call(&mut self, c: CallCandidate) {
        self.calls
            .retain(|x| x.id != c.id && (x.text != c.text || c.text.contains('?')));
        self.calls.insert(0, c);
        self.calls.truncate(MAX_CALLS);
    }

    /// Puts the callsigns of a final text on the list, but for the pieces ([`cw_lang::calltracker::listed`]).
    fn list_final(&mut self, calls: impl IntoIterator<Item = CallCandidate>) {
        let whole = calls.into_iter().filter(cw_lang::calltracker::listed);
        whole.for_each(|c| self.list_call(c));
    }

    /// A zone warning of the engine about `call` in the transmission of `channel` from `t_start` to `t_end`: the page's JSON event waits
    /// until the card of that channel has its evidence (RU5-3, RC6-4).
    pub fn hold_zone_sign(
        &mut self,
        channel: u32,
        t_start: f64,
        t_end: f64,
        call: &str,
        json: String,
    ) {
        self.zone_hold.hold(channel, t_start, t_end, call, json);
    }

    /// The zone signs due at stream time `now_s` (all at the end of a stream) that the card is sure about, as JSON events; the others
    /// are dropped (the card's quiet note says them).
    pub fn release_zone_signs(&mut self, now_s: f64, all: bool) -> Vec<String> {
        self.zone_hold.release(now_s, all, &self.exch)
    }

    /// The operator corrected a note field (empty text removes the correction).
    pub fn edit_note(&mut self, f: NoteField, text: &str) {
        self.notes.edit(f, text);
    }

    /// The notes go to the history and a new conversation starts.
    pub fn new_qso(&mut self) {
        self.notes.new_qso();
    }

    /// Forgets the text-derived data (the "clear" button); [`Cards::undo_clear`] gets it back. `judged` knows the channels whose text from before is not
    /// judged yet.
    pub fn clear(&mut self, judged: &Judged) {
        let fresh = self.exch.fresh();
        self.zone_hold.clear();
        self.cleared_text.clear(self.last_char_s, judged);
        self.cleared = Some(Cleared {
            calls: std::mem::take(&mut self.calls),
            open: self.open.clone(),
            exch: std::mem::replace(&mut self.exch, fresh),
            dx: std::mem::replace(&mut self.dx, DxWatch::new(self.dx_call.clone())),
            dx_listen: std::mem::take(&mut self.dx_listen),
            notes: self.notes.clone(),
        });
        self.notes.new_qso();
    }

    /// Takes back the last [`Cards::clear`]: the chips come back (the ones that arrived since stay on
    /// top), the exchange, the DX rhythm and the notes are the ones from before, with what the second opinion has said since then of
    /// the text from before. Without a clear to take back it does nothing and returns false.
    pub fn undo_clear(&mut self) -> bool {
        self.undo_clear_with().is_some()
    }

    /// [`Cards::undo_clear`] that gives, for the Radar, the final texts of what was sent before the clear, which came since then, and the channels that
    /// closed since; `None` without a clear.
    pub fn undo_clear_with(&mut self) -> Option<(Vec<FinalText>, Vec<u32>)> {
        let old = self.cleared.take()?;
        let late = self.cleared_text.undo();
        // the chips that arrived since stay on top; an old chip of the same callsign (or of the same candidate) is dropped, because the
        // newer one has the tracker's whole count (the tracker is not cleared), so there is one chip per callsign as `on_call` keeps it
        let newer = std::mem::replace(&mut self.calls, old.calls);
        self.list_final(late.iter().flat_map(|x| x.calls.iter().cloned()));
        let older = std::mem::replace(&mut self.calls, newer);
        for c in older {
            let same = self
                .calls
                .iter()
                .any(|x| x.id == c.id || (x.text == c.text && !c.text.contains('?')));
            if !same {
                self.calls.push(c);
            }
        }
        self.calls.truncate(MAX_CALLS);
        self.exch.take_back(old.exch);
        // the DX station of now: the operator may have changed it since the clear
        self.dx = old.dx;
        self.dx.set_dx_call(self.dx_call.clone());
        if self.dx_listen_on {
            self.dx_listen = old.dx_listen;
            self.dx_listen.set_dx_call(self.dx_call.as_deref());
        }
        self.notes = old.notes;
        for x in &late {
            self.exch.final_text(x.channel, x.t, &x.chars, &x.calls);
            self.dx.final_text(x.channel, x.t, &x.chars);
            self.notes.final_text(x.channel, &x.chars);
        }
        // the cards from before heard nothing of the channels that closed since the clear
        let closed: Vec<u32> = old.open.difference(&self.open).copied().collect();
        for channel in &closed {
            self.exch.end_channel(*channel);
            self.dx.end_channel(*channel);
            self.notes.end_channel(*channel);
        }
        Some((late, closed))
    }

    /// Swaps the roles of the exchange on the card (T38.19): the run station and the caller trade their callsigns, reports and
    /// fields, for the current exchange only. `channel` is the card picked with the cards per channel (`None`: the one that spoke
    /// last, as the card shows it).
    pub fn swap_roles(&mut self, channel: Option<u32>) {
        self.exch.swap_roles(channel);
    }

    fn country(&self, call: &str) -> Option<(String, String)> {
        if call.contains('?') {
            return None;
        }
        let m = self.cty.as_ref()?.lookup(call)?;
        Some((
            m.entity.name.clone(),
            m.entity.prefix.trim_start_matches('*').to_string(),
        ))
    }

    fn chips(&self) -> Vec<Chip> {
        self.calls
            .iter()
            .map(|c| {
                let place = self.country(&c.text);
                let mut alts = c.alts.clone();
                if c.status == CallStatus::Partial {
                    for m in &c.matches {
                        if !alts.contains(m) {
                            alts.push(m.clone());
                        }
                    }
                }
                Chip {
                    id: c.id,
                    call: c.text.clone(),
                    count: c.seen,
                    exact: c.status == CallStatus::Exact,
                    partial: c.status == CallStatus::Partial,
                    country: place.as_ref().map(|p| p.0.clone()),
                    prefix: place.map(|p| p.1),
                    alts,
                    min_conf: round(c.min_conf, 1000.0),
                    t_last: c.t_last,
                }
            })
            .collect()
    }

    /// The finished exchanges of the card (the newest [`cw_lang::quiz::SESSION_SCAN`], oldest first) and the one in progress when it has a
    /// report: what the quiz of the Learn area asks about (T49.12).
    pub fn quiz_exchanges(&self) -> Vec<ExchangeView> {
        self.exch
            .exchanges_as_read(cw_lang::quiz::SESSION_SCAN, self.zone_cty.as_deref())
    }

    fn exchange_card(&mut self, now_s: f64) -> ExchangeCard {
        // the zone is checked as the field is read, not when the engine's check of the transmission arrives (L7-U4)
        let view: ExchangeView = self.exch.view(self.zone_cty.as_deref()).unwrap_or_default();
        let fmt = &self.format;
        let areas = self.exch.areas(self.zone_cty.as_deref());
        type Area = cw_lang::qso::Area;
        let area = |a: &Area, marks: AreaFirst, unjudged: [bool; 4], read: Option<String>| {
            let v = a.exchange.clone().unwrap_or_default();
            let names = VALUES.into_iter().zip(unjudged);
            AreaJson {
                call: a.call.clone(),
                to: a.to.clone(),
                report: v.report.clone(),
                field: v.field.clone(),
                field_display: v.field.as_deref().map(|f| display_field(f, fmt)),
                times: v.field_seen,
                alts: v.field_alts.iter().map(|x| display_field(x, fmt)).collect(),
                field2: v.field2.clone(),
                alts2: v.field2_alts.clone(),
                zone_ok: v.zone_ok,
                zone_note: v.zone_note.as_ref().map(|n| ZoneNoteJson {
                    zone: n.zone,
                    call: n.call.clone(),
                    allowed: n.allowed.clone(),
                }),
                first: AreaFirstJson::of(marks),
                unjudged: names.filter_map(|(name, is)| is.then_some(name)).collect(),
                read,
                by_ear: false,
            }
        };
        let of_caller = |a: &Area, json: AreaJson| {
            let by_ear = |v| cw_lang::exch_card::check_by_ear(v, fmt);
            AreaJson {
                by_ear: a.exchange.as_ref().is_some_and(by_ear),
                ..json
            }
        };
        let previous = |views: Vec<ExchangeView>| -> Vec<Previous> {
            views
                .iter()
                .rev()
                .map(|v| Previous {
                    clock: clock_for(self.clock.as_ref(), v.t_first),
                    call: v.sender_text(),
                    report: v.report.clone(),
                    field: previous_field(v, fmt),
                    warn: v.zone_ok == Some(false),
                })
                .collect()
        };
        let mut cards = self.exch.channel_cards(self.zone_cty.as_deref());
        let ages = self.ages(now_s);
        for age in cards.iter_mut().filter_map(|c| c.closed_for.as_mut()) {
            *age += ages.more(now_s - *age, now_s);
        }
        let follow = self.exch.selected_channel(&cards, None);
        let channels = cards
            .iter()
            .map(|c| {
                let row = c.row(fmt);
                let (exch, card) = (&self.exch, Some(c.channel));
                let own = |id: u32| exch.resolve(id) == c.channel;
                let put = exch.put_on(card, &c.areas);
                let [run, caller] = self.first_words.of_card(card, &c.areas, put, own);
                let [run_first, caller_first] = exch.unjudged(card, &c.areas);
                let [run_read, caller_read] = exch.read_on(card, &c.areas);
                ChannelCardJson {
                    channel: c.channel,
                    was: self.exch.was(c.channel),
                    hz: c.hz,
                    t_last: c.t_last,
                    closed_for: c.closed_for.map(|a| (a * 10.0).round() / 10.0),
                    row: ChannelRowJson {
                        run: row.run,
                        caller: row.caller,
                        warn: row.warn,
                        run_warn: row.run_warn,
                        caller_warn: row.caller_warn,
                    },
                    run: area(&c.areas.run, run, run_first, run_read),
                    caller: of_caller(
                        &c.areas.caller,
                        area(&c.areas.caller, caller, caller_first, caller_read),
                    ),
                    swapped: self.exch.swap_state(Some(c.channel)).swapped,
                    swappable: self.exch.swap_state(Some(c.channel)).swappable,
                    previous: previous(self.exch.channel_previous(
                        c.channel,
                        PREVIOUS_SHOWN,
                        self.zone_cty.as_deref(),
                    )),
                }
            })
            .collect();
        let put = self.exch.put_on(None, &areas);
        let [run, caller] = self.first_words.of_card(None, &areas, put, |_| true);
        let [run_first, caller_first] = self.exch.unjudged(None, &areas);
        let [run_read, caller_read] = self.exch.read_on(None, &areas);
        ExchangeCard {
            run: area(&areas.run, run, run_first, run_read),
            caller: of_caller(
                &areas.caller,
                area(&areas.caller, caller, caller_first, caller_read),
            ),
            swapped: self.exch.roles_swapped(),
            swappable: self.exch.can_swap(),
            channels,
            follow,
            caption: caption(fmt),
            two_fields: fmt.second_field().is_some(),
            call: view.call.clone(),
            report: view.report.clone(),
            field_display: view.field.as_deref().map(|f| display_field(f, fmt)),
            field: view.field.clone(),
            times: view.field_seen,
            alts: view
                .field_alts
                .iter()
                .map(|a| display_field(a, fmt))
                .collect(),
            zone_ok: view.zone_ok,
            zone_note: view.zone_note.as_ref().map(|n| ZoneNoteJson {
                zone: n.zone,
                call: n.call.clone(),
                allowed: n.allowed.clone(),
            }),
            sender: view.call_is_sender,
            previous: previous(self.exch.previous(PREVIOUS_SHOWN, self.zone_cty.as_deref())),
        }
    }

    fn dx_card(&self, now_s: f64) -> DxCard {
        let v: DxView = self.dx.view(now_s);
        let ages = self.ages(now_s);
        let per_hour = v.rate_per_hour();
        let at = self.dx_listen.view(now_s);
        let areas = self.exch.areas(self.zone_cty.as_deref());
        let read = self.exch.read_on(None, &areas);
        let rst = dx_report(&areas, &read, self.dx_call.as_deref());
        DxCard {
            dx_call: self.dx_call.clone(),
            rst,
            free: (v.free_since).is_some_and(|t| ages.of(t, now_s) < FREE_SHOWN_S),
            listening: v.listening.map(|l| Listening {
                text: l.text,
                t: l.t,
            }),
            rate_per_min: round(v.rate_per_min, 10.0),
            rate_per_hour: per_hour,
            suggest: v.suggest,
            unjudged: self.dx_unjudged,
            worked: v
                .worked
                .iter()
                .rev()
                .map(|w| Worked {
                    clock: clock_for(self.clock.as_ref(), w.t),
                    country: self.country(&w.call).map(|c| c.0),
                    mine: !self.my_call.is_empty() && w.call == self.my_call,
                    partial: w.partial,
                    offset_hz: at
                        .links
                        .iter()
                        .find(|l| l.call == w.call && l.t == w.t)
                        .and_then(|l| l.offset_hz)
                        .map(f64::round),
                    call: w.call.clone(),
                })
                .collect(),
            listens_at: self.dx_listen_on.then_some(ListensAt {
                offset_hz: at.offset_hz.map(f64::round),
                t: at.offset_t,
                moved: at.moved,
                places: at.places.iter().map(|p| p.round()).collect(),
                known: at.known,
                recent: at.recent,
                trend: at.trend.map(|t| match t {
                    Trend::Up => "up",
                    Trend::Down => "down",
                    Trend::Steady => "steady",
                }),
            }),
        }
    }

    fn notes_card(&self) -> NotesCard {
        let v: NotesView = self.notes.view();
        let clock = clock_for(self.clock.as_ref(), v.t_start);
        NotesCard {
            fields: NoteField::ALL
                .into_iter()
                .map(|f| {
                    let x = v.get(f);
                    NoteFieldJson {
                        id: note_id(f),
                        value: x.map_or(String::new(), |x| x.value.clone()),
                        seen: x.map_or(0, |x| x.seen),
                        edited: x.is_some_and(|x| x.edited),
                    }
                })
                .collect(),
            rst_display: v.rst_display(),
            line: v.line(&clock),
            history: self
                .notes
                .history()
                .iter()
                .rev()
                .map(|h| h.line(&clock_for(self.clock.as_ref(), h.t_start)))
                .collect(),
        }
    }

    /// The label of every track: in the multi mode in the order of the channel cards (T39.59), with one signal the call heard on its channel
    /// (T39.36), not the one of the exchange card, which keeps the last QSO of any station. In the DX area the DX station has its label by its
    /// callsign (T66.7). A track without a known call is left out.
    fn channel_calls(&self, now_s: f64) -> Vec<ChannelCallJson> {
        let (exch, zones) = (&self.exch, self.zone_cty.as_deref());
        let dx = (self.workspace == Workspace::Dx)
            .then(|| self.dx.station(now_s))
            .flatten();
        let named = |channel: u32, call: String| ChannelCallJson { channel, call };
        if self.one_signal {
            return self
                .open
                .iter()
                .filter_map(|c| Some(named(*c, exch.channel_label(*c, zones, dx)?)))
                .collect();
        }
        exch.channel_cards(zones)
            .iter()
            .filter_map(|c| Some(named(c.channel, exch.card_label(c.channel, &c.areas, dx)?)))
            .collect()
    }

    /// The JSON of the cards at stream time `now_s`: the chips and the card of the active work
    /// area (the others are `null` and are not computed).
    pub fn json(&mut self, now_s: f64) -> String {
        let body = Body {
            workspace: self.workspace,
            calls: self.chips(),
            calls_wait: self.calls_wait,
            channel_calls: self.channel_calls(now_s),
            exchange: (self.workspace == Workspace::Contest).then(|| self.exchange_card(now_s)),
            dx: (self.workspace == Workspace::Dx).then(|| self.dx_card(now_s)),
            notes: (self.workspace == Workspace::Ragchew).then(|| self.notes_card()),
        };
        serde_json::to_string(&body).unwrap_or_else(|_| "{}".to_string())
    }

    /// The empty cards of every work area as a JSON object by the name of the area, for a session that has ended: the page shows them when the text
    /// is cleared later, with no session to ask (T67.38a). It takes the content away.
    pub fn emptied(&mut self, judged: &Judged, now_s: f64) -> String {
        self.clear(judged);
        let areas = [
            ("ragchew", Workspace::Ragchew),
            ("contest", Workspace::Contest),
            ("dx", Workspace::Dx),
        ];
        let bodies = areas.map(|(name, area)| {
            self.workspace = area;
            format!("\"{name}\":{}", self.json(now_s))
        });
        format!("{{{}}}", bodies.join(","))
    }

    /// The JSON of the cards when they differ from the last one handed out, else `None`.
    pub fn take_changed(&mut self, now_s: f64) -> Option<String> {
        let json = self.json(now_s);
        if self.last.as_deref() == Some(json.as_str()) {
            return None;
        }
        self.last = Some(json.clone());
        Some(json)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cw_core::decoder::DecodedChar;

    fn type_text(c: &mut Cards, text: &str, t0: f64) {
        for (i, ch) in text.chars().enumerate() {
            let tokens = if ch == ' ' {
                vec![cw_core::token::SPACE]
            } else {
                cw_core::token::encode(&ch.to_string()).unwrap_or_default()
            };
            for tok in tokens {
                c.on_char(0, &DecodedChar::new(tok, t0 + 0.1 * i as f64, 0.9));
            }
        }
    }

    /// T67.46d: a pause of a second between two words tells two transmissions apart for the stamps of a CW decoder; without the stamps (RTTY) it does not.
    #[test]
    fn the_cards_measure_the_pause_by_the_stamp_of_the_letters() {
        let caller = |stamp| {
            let format = ExchangeFormat::RstSerial;
            let mut c = Cards::new(Workspace::Contest, format, None, "", None, None);
            c.set_stamp(stamp);
            c.set_one_signal(true);
            c.set_tone_calls(Vec::new());
            c.set_book(Some(Arc::new(CallBook::from_calls(["K1ABC".into()]))));
            c.on_call(&candidate(1, "K1ABC"));
            let mut t = 1.0;
            for text in ["CQ TEST OK2XYZ ", "K1ABD ", "K1ABD 5NN 428 "] {
                // 30 WPM: about 0.4 s for a letter with its space
                for ch in text.chars() {
                    type_text(&mut c, &ch.to_string(), t);
                    t += if ch == ' ' { 0.2 } else { 0.4 };
                }
                t += 0.6;
            }
            let json: serde_json::Value = serde_json::from_str(&c.json(t)).unwrap();
            json["exchange"]["caller"]["call"].clone()
        };
        assert_eq!(caller(Some(cw_lang::wf_letters::Stamp::Start)), "K1ABD");
        assert_eq!(
            caller(None),
            "K1ABC",
            "read once: the known callsign of the list"
        );
    }

    /// T67.46d: what the card has read stays in the JSON as long as the card shows another callsign, also after the tracker itself took that of the list.
    #[test]
    fn the_json_has_what_the_card_has_read_all_the_time() {
        let format = ExchangeFormat::RstSerial;
        let mut c = Cards::new(Workspace::Contest, format, None, "", None, None);
        c.set_one_signal(true);
        c.set_tone_calls(Vec::new());
        c.set_book(Some(Arc::new(CallBook::from_calls(["K1ABC".into()]))));
        c.on_call(&candidate(1, "K1ABC"));
        type_text(&mut c, "CQ TEST OK2XYZ ", 1.0);
        type_text(&mut c, "K1ABD 5NN ", 5.0);
        c.on_call(&candidate(1, "K1ABC"));
        let look = |c: &mut Cards, now_s: f64| {
            let json: serde_json::Value = serde_json::from_str(&c.json(now_s)).unwrap();
            let caller = &json["exchange"]["caller"];
            format!("{} {}", caller["call"], caller["read"])
        };
        assert_eq!(look(&mut c, 6.5), "\"K1ABC\" \"K1ABD\"");
        type_text(&mut c, "428 ", 6.0);
        c.on_call(&candidate(1, "K1ABC"));
        for now_s in [6.6, 7.5, 9.0] {
            c.on_tick(now_s);
            assert_eq!(look(&mut c, now_s), "\"K1ABC\" \"K1ABD\"", "{now_s}");
        }
    }

    /// T67.38a: what the page shows after a Clear with no session: nothing of the station in any area, and the shape of each card.
    #[test]
    fn the_emptied_cards_have_every_area_and_nothing_in_it() {
        let mut c = Cards::new(
            Workspace::Contest,
            ExchangeFormat::RstZone,
            None,
            "",
            None,
            None,
        );
        type_text(
            &mut c,
            "CQ TEST DE SP9ABC SP9ABC TEST DE DL1XYZ 5NN 14 ",
            1.0,
        );
        c.on_call(&candidate(1, "SP9ABC"));
        assert!(c.json(9.0).contains("SP9ABC"));
        let text = c.emptied(&Judged::default(), 9.0);
        let mut v: serde_json::Value = serde_json::from_str(&text).unwrap();
        // the notes of the station are in the history, as after every Clear
        v["ragchew"]["notes"]["history"] = serde_json::Value::Null;
        let text = v.to_string();
        assert!(
            !text.contains("SP9ABC") && !text.contains("DL1XYZ"),
            "{text}"
        );
        for (area, card) in [("ragchew", "notes"), ("contest", "exchange"), ("dx", "dx")] {
            assert_eq!(v[area]["workspace"], area);
            assert!(v[area][card].is_object(), "{area}");
            assert_eq!(v[area]["calls"].as_array().map(Vec::len), Some(0));
        }
    }

    /// The labels of the tracks in the JSON of the cards.
    fn labels(c: &mut Cards, now_s: f64) -> serde_json::Value {
        let v: serde_json::Value = serde_json::from_str(&c.json(now_s)).unwrap();
        v["channel_calls"].clone()
    }

    /// Review T66.12: a callsign on the card is as sure on the Radar as on the card; one off the card keeps the tracker's flag.
    #[test]
    fn t6612_the_radar_takes_the_certainty_of_a_callsign_from_the_card() {
        let mut c = Cards::new(
            Workspace::Contest,
            ExchangeFormat::RstZone,
            None,
            "SP9XYZ",
            None,
            None,
        );
        type_text(&mut c, "CQ TEST DL1ABC TEST ", 1.0);
        c.on_tick(4.0);
        let row = |channel: u32, text: &str| cw_lang::radar::RadarRow {
            channel,
            mode: cw_lang::radar::RadarMode::Cw,
            freq_hz: 700.0,
            call: Some(cw_lang::radar::RadarCall {
                text: text.into(),
                uncertain: true,
                in_book: true,
            }),
            first_call: false,
            last_read_s: None,
            age_s: None,
            freshness: cw_lang::radar::Freshness::Live,
            closed_for_s: None,
            wpm: None,
            last_wpm: None,
            baud: None,
            shift_hz: None,
            snr_db: None,
            doubt: None,
            tail: String::new(),
            phase: None,
            cq_count: 0,
            events: Vec::new(),
        };
        let mut rows = vec![row(1, "DL1ABC"), row(2, "G4AAA")];
        c.card_certainty(&mut rows);
        let unsure: Vec<bool> = rows
            .iter()
            .map(|r| r.call.as_ref().is_some_and(|x| x.uncertain))
            .collect();
        assert_eq!(unsure, [false, true]);
    }

    #[test]
    fn a_two_field_exchange_gives_the_second_field_in_the_json_and_any_other_does_not() {
        // T52.9: CQ WW RTTY has a zone and a state or province after the report; the page draws a fourth column from `field2`
        let two = || {
            ExchangeFormat::AllOf(vec![
                ExchangeFormat::RstZone,
                ExchangeFormat::RstList(vec!["CA".into(), "ON".into()]),
            ])
        };
        let mut c = Cards::new(Workspace::Contest, two(), None, "SP9XYZ", None, None);
        type_text(&mut c, "CQ TEST DL1ABC TEST ", 1.0);
        c.on_tick(4.0);
        type_text(&mut c, "S52AB 5NN 05 CA 05 CA ", 6.0);
        c.on_tick(12.0);
        let v: serde_json::Value = serde_json::from_str(&c.json(12.0)).expect("json");
        let x = &v["exchange"];
        assert_eq!(x["two_fields"], true);
        assert_eq!(x["caption"], "zone");
        let a = &x["run"];
        assert_eq!(
            (&a["field"], &a["field2"]),
            (&serde_json::json!("05"), &serde_json::json!("CA")),
            "{a}"
        );
        // an exchange of one field has none of it in its JSON (the page draws three columns)
        let mut one = Cards::new(
            Workspace::Contest,
            ExchangeFormat::RstZone,
            None,
            "SP9XYZ",
            None,
            None,
        );
        type_text(&mut one, "CQ TEST DL1ABC TEST ", 1.0);
        one.on_tick(4.0);
        type_text(&mut one, "S52AB 5NN 05 CA 05 CA ", 6.0);
        one.on_tick(12.0);
        let text = one.json(12.0);
        let v: serde_json::Value = serde_json::from_str(&text).expect("json");
        assert!(v["exchange"].get("two_fields").is_none(), "{text}");
        assert!(v["exchange"]["run"].get("field2").is_none(), "{text}");
        assert!(
            !text.contains("field2") && !text.contains("alts2"),
            "{text}"
        );
    }

    #[test]
    fn the_card_knows_the_countries_also_without_the_zone_list() {
        // T67.18: both stations are in zone 14, so only their countries tell that the second 14 is the number of DK5AB and not the
        // repeat of the first
        let table = "Fed. Rep. of Germany: 14: 28: EU: 51: -10: -1.0: DL:\n    DL,DK;\n";
        let table = CtyTable::parse(table).expect("a table");
        for (cty, want) in [
            (None, serde_json::Value::Null),
            (Some(Arc::new(table)), serde_json::json!("14")),
        ] {
            let mut c = Cards::new(
                Workspace::Contest,
                ExchangeFormat::RstZone,
                None,
                "",
                None,
                cty,
            );
            type_text(&mut c, "CQ TEST DL1ABC TEST ", 1.0);
            type_text(&mut c, "DK5AB DK5AB 5NN 14 5NN 14 TU ", 8.0);
            let v: serde_json::Value = serde_json::from_str(&c.json(12.0)).expect("json");
            assert_eq!(v["exchange"]["caller"]["call"], "DK5AB", "{v}");
            assert_eq!(v["exchange"]["caller"]["field"], want, "{v}");
        }
    }

    #[test]
    fn the_page_json_is_built_from_the_model_the_program_reads() {
        // invariant I6 (testdata/scenarios/INVARIANTS.md): the card the page draws and the card of the program are one model. The
        // JSON areas of the exchange are the areas of the `QsoBank` the cards keep, for the same words (the run and the caller)
        let mut c = Cards::new(
            Workspace::Contest,
            ExchangeFormat::RstZone,
            None,
            "SP9XYZ",
            None,
            None,
        );
        type_text(&mut c, "CQ TEST DL1ABC TEST ", 1.0);
        c.on_tick(4.0);
        type_text(&mut c, "S52AB 5NN 15 ", 6.0);
        c.on_tick(12.0);
        let v: serde_json::Value = serde_json::from_str(&c.json(12.0)).expect("json");
        let model = c.exch.areas(c.zone_cty.as_deref());
        assert_eq!(
            v["exchange"]["run"]["call"],
            serde_json::json!(model.run.call)
        );
        assert_eq!(
            v["exchange"]["caller"]["call"],
            serde_json::json!(model.caller.call)
        );
        assert_eq!(
            v["exchange"]["caller"]["report"],
            serde_json::json!(model
                .caller
                .exchange
                .as_ref()
                .and_then(|e| e.report.clone()))
        );
        assert_eq!(
            v["exchange"]["run"]["report"],
            serde_json::json!(model.run.exchange.as_ref().and_then(|e| e.report.clone()))
        );
        assert_eq!(model.run.call.as_deref(), Some("DL1ABC"));
        assert_eq!(model.caller.call.as_deref(), Some("S52AB"));

        // the same with the cards per channel (two channels) and a swap of the operator on channel 0: the JSON channel cards and
        // their swap flags are the channel cards of the model, and the main card's swap flag is the main model's
        let mut m = Cards::new(
            Workspace::Contest,
            ExchangeFormat::RstZone,
            None,
            "SP9XYZ",
            None,
            None,
        );
        m.set_per_channel(true);
        m.set_channel_freq(0, 600.0);
        m.set_channel_freq(1, 900.0);
        type_on(&mut m, 0, "CQ TEST DL1ABC TEST ", 1.0);
        type_on(&mut m, 0, "S52AB 5NN 15 ", 6.0);
        type_on(&mut m, 1, "CQ TEST SP9ABC TEST ", 20.0);
        m.swap_roles(Some(0));
        m.on_tick(30.0);
        assert!(
            m.exch.swap_state(Some(0)).swapped,
            "the swap is on channel 0"
        );
        let v: serde_json::Value = serde_json::from_str(&m.json(30.0)).expect("json");
        let chans = v["exchange"]["channels"].as_array().expect("channel cards");
        let cards = m.exch.channel_cards(m.zone_cty.as_deref());
        assert_eq!(cards.len(), 2, "two channel cards in the model");
        for c in &cards {
            let j = chans
                .iter()
                .find(|j| j["channel"].as_u64() == Some(u64::from(c.channel)))
                .expect("the channel card is in the JSON");
            assert_eq!(j["run"]["call"], serde_json::json!(c.areas.run.call));
            assert_eq!(j["caller"]["call"], serde_json::json!(c.areas.caller.call));
            assert_eq!(
                j["swapped"].as_bool(),
                Some(m.exch.swap_state(Some(c.channel)).swapped),
                "the swap flag of channel {}",
                c.channel
            );
        }
        assert_eq!(
            v["exchange"]["swapped"],
            serde_json::json!(m.exch.roles_swapped())
        );
    }

    #[test]
    fn a_retune_empties_the_automaton_card_and_the_page_reads_the_swap_of_the_engine() {
        // CRB2-1 (a new receive frequency empties the automaton's card) and CRB2-2/3 (the swap flags come from the bank's own answers)
        let mut c = Cards::new(
            Workspace::Contest,
            ExchangeFormat::RstZone,
            None,
            "SP9XYZ",
            None,
            None,
        );
        c.set_card_engine(cw_lang::qso::CardEngine::Automaton);
        type_on(&mut c, 0, "CQ DL1ABC ", 1.0);
        type_on(&mut c, 0, "DL1ABC 5NN 14 ", 3.0);
        let before: serde_json::Value = serde_json::from_str(&c.json(10.0)).expect("json");
        assert_eq!(
            before["exchange"]["run"]["call"],
            serde_json::json!("DL1ABC")
        );
        assert_eq!(before["exchange"]["swappable"], serde_json::json!(true));
        c.retune(50.0, 0.0);
        let after: serde_json::Value = serde_json::from_str(&c.json(10.0)).expect("json");
        assert!(
            after["exchange"]["run"]["call"].is_null(),
            "the automaton's card is empty"
        );
        assert_eq!(after["exchange"]["swappable"], serde_json::json!(false));
    }

    /// Types `text` on `channel` from `t0`, as the decoder does (one stamp every 0.1 s).
    fn type_on(c: &mut Cards, channel: u32, text: &str, t0: f64) {
        for (i, ch) in text.chars().enumerate() {
            let tokens = if ch == ' ' {
                vec![cw_core::token::SPACE]
            } else {
                cw_core::token::encode(&ch.to_string()).unwrap_or_default()
            };
            for tok in tokens {
                c.on_char(channel, &DecodedChar::new(tok, t0 + 0.1 * i as f64, 0.9));
            }
        }
    }

    /// T67.30: the DX card says that it shows the first reading, until the second opinion has judged what it shows. Without one nothing is said.
    #[test]
    fn the_dx_card_tells_that_it_shows_the_first_reading() {
        let format = ExchangeFormat::RstZone;
        let dx = Some("ZL7DX".to_string());
        let mut c = Cards::new(Workspace::Dx, format, dx, "SP9XYZ", None, None);
        let mut judged = Judged::default();
        let text = "DL1ABC 5NN TU ZL7DX UP ";
        let read = |c: &mut Cards, judged: &mut Judged, waits: bool, t0: f64| {
            for (i, x) in text.chars().enumerate() {
                let token = match x {
                    ' ' => SPACE,
                    x => cw_core::token::encode(&x.to_string()).unwrap()[0],
                };
                let ch = DecodedChar::new(token, t0 + 0.1 * i as f64, 0.9);
                judged.hear(0, ch.time_s);
                c.hear(0, &ch, waits);
            }
        };
        let mark = |c: &mut Cards, judged: &Judged, now_s: f64| {
            c.on_tick(now_s);
            c.set_calls_wait(judged, now_s);
            c.json(now_s).contains("\"unjudged\":true")
        };
        read(&mut c, &mut judged, false, 1.0);
        assert!(!mark(&mut c, &judged, 4.0), "no second opinion");
        judged.final_text(0, 4.0, &mut Vec::new(), &mut Vec::new());
        read(&mut c, &mut judged, true, 10.0);
        assert!(mark(&mut c, &judged, 13.0));
        judged.final_text(0, 13.0, &mut Vec::new(), &mut Vec::new());
        assert!(!mark(&mut c, &judged, 13.5), "judged");
        read(&mut c, &mut judged, true, 20.0);
        assert!(mark(&mut c, &judged, 23.0));
        assert!(!mark(&mut c, &judged, 120.0), "it is never judged");
    }

    #[test]
    fn an_undone_clear_keeps_the_dx_callsign_of_now() {
        let mut c = Cards::new(
            Workspace::Dx,
            ExchangeFormat::RstAny,
            Some("ZL7DX".into()),
            "",
            None,
            None,
        );
        c.set_collect_channels(true);
        c.set_one_signal(true);
        c.set_channel_freq(0, 600.0);
        c.clear(&Judged::default());
        c.set_view(
            Workspace::Dx,
            ExchangeFormat::RstAny,
            Some("VK9DX".into()),
            "",
        );
        assert!(c.undo_clear());
        type_on(&mut c, 0, "TU VK9DX UP ", 1.0);
        let named = serde_json::json!([{"channel": 0, "call": "VK9DX"}]);
        assert_eq!(labels(&mut c, 5.0), named);
    }

    fn candidate(id: u32, text: &str) -> CallCandidate {
        CallCandidate {
            id,
            text: text.into(),
            min_conf: 0.9,
            mean_conf: 0.9,
            seen: 1,
            agree: 1,
            pos_conf: vec![0.9; text.len()],
            t_first: 0.0,
            t_last: 1.0,
            status: CallStatus::Unknown,
            matches: Vec::new(),
            alts: Vec::new(),
            freq_min_hz: 600.0,
            freq_max_hz: 600.0,
            channel: 0,
        }
    }

    /// T59.5: the chip of a callsign heard before the Clear and again after it is one chip after "Undo", and it keeps the whole count
    /// of the tracker (the tracker is not cleared, so the newer candidate has the total).
    #[test]
    fn undo_after_clear_keeps_one_chip_per_callsign_with_the_newest_count() {
        let mut c = Cards::new(
            Workspace::Contest,
            ExchangeFormat::RstZone,
            None,
            "SP9XYZ",
            None,
            None,
        );
        let mut g3 = candidate(1, "G3XYZ");
        g3.seen = 2;
        c.on_call(&g3);
        c.on_call(&candidate(2, "DL1ABC"));
        c.clear(&Judged::default());
        // heard again after the Clear: the tracker keeps counting (seen 3), the id is the old one
        let mut again = candidate(1, "G3XYZ");
        again.seen = 3;
        c.on_call(&again);
        assert!(c.undo_clear());
        let chips = c.chips();
        let g: Vec<u32> = chips
            .iter()
            .filter(|x| x.call == "G3XYZ")
            .map(|x| x.count)
            .collect();
        assert_eq!(
            g,
            vec![3],
            "one chip of G3XYZ with the count of the tracker"
        );
        assert!(
            chips.iter().any(|x| x.call == "DL1ABC"),
            "the old chip is back"
        );
    }

    /// T67.20: the areas have the callsign of the list, and `read` says what the card itself has read there; without that the JSON is as it was.
    #[test]
    fn the_json_has_the_callsign_of_the_list_and_what_the_card_has_read() {
        for per_channel in [false, true] {
            let zone = ExchangeFormat::RstZone;
            let mut c = Cards::new(Workspace::Contest, zone, None, "SP9XYZ", None, None);
            c.set_one_signal(true);
            c.set_tone_calls(Vec::new());
            c.set_per_channel(per_channel);
            type_on(&mut c, 0, "CQ TEST DK1AXC TEST ", 1.0);
            c.on_call(&candidate(1, "DL1ABC"));
            let all = |c: &mut Cards| -> serde_json::Value {
                serde_json::from_str(&c.json(5.0)).unwrap()
            };
            let card = |c: &mut Cards| {
                let json = all(c);
                match per_channel {
                    true => json["exchange"]["channels"][0].clone(),
                    false => json["exchange"].clone(),
                }
            };
            let before = card(&mut c);
            assert_eq!(before["run"]["call"], "DK1AXC", "no book");
            assert!(before["run"].get("read").is_none());
            let mut rest = all(&mut c);
            c.set_book(Some(Arc::new(CallBook::from_calls(["DL1ABC".into()]))));
            // the list, the Radar and all else beside the exchange card stay as they were
            let mut same = all(&mut c);
            for json in [&mut rest, &mut same] {
                assert!(json.as_object_mut().unwrap().remove("exchange").is_some());
            }
            assert_eq!(rest, same);
            let now = card(&mut c);
            assert_eq!(now["run"]["call"], "DL1ABC");
            assert_eq!(now["run"]["read"], "DK1AXC");
            assert!(now["caller"].get("read").is_none());
            // the quiz asks about the text
            type_on(&mut c, 0, "S52AB 5NN 14 ", 10.0);
            let asked = c.quiz_exchanges().pop().unwrap();
            assert_eq!(asked.call.as_deref(), Some("DK1AXC"));
        }
    }

    /// T67.20: the DX card has the report of its station by the callsign that the card shows and by the one that it has read.
    #[test]
    fn the_dx_card_knows_its_station_by_both_callsigns_of_the_card() {
        for (dx, rst) in [
            ("DL1ABC", Some("5NN")),
            ("DK1AXC", Some("5NN")),
            ("S52AB", None),
        ] {
            let zone = ExchangeFormat::RstZone;
            let mut c = Cards::new(Workspace::Dx, zone, Some(dx.into()), "SP9XYZ", None, None);
            c.set_one_signal(true);
            c.set_tone_calls(Vec::new());
            c.set_book(Some(Arc::new(CallBook::from_calls(["DL1ABC".into()]))));
            type_on(&mut c, 0, "CQ TEST DK1AXC TEST ", 1.0);
            type_on(&mut c, 0, "S52AB 5NN 14 ", 10.0);
            c.on_call(&CallCandidate {
                t_first: 1.0,
                t_last: 3.0,
                ..candidate(1, "DL1ABC")
            });
            let areas = c.exch.areas(None);
            assert_eq!(areas.run.call.as_deref(), Some("DL1ABC"));
            assert_eq!(c.dx_card(15.0).rst.as_deref(), rst, "{dx}");
        }
    }

    /// T67.16: `DL6` of the second opinion is most often a piece of a callsign: it gets a chip when it was heard again. The first reading alone gives it one as
    /// before, and the undo of a Clear brings none either.
    #[test]
    fn a_piece_of_a_callsign_gets_a_chip_when_the_second_opinion_reads_it_again() {
        let list = |c: &Cards| -> Vec<String> { c.chips().into_iter().map(|x| x.call).collect() };
        let at = |id: u32, text: &str, seen: u32, t: f64| CallCandidate {
            seen,
            t_first: t - 0.3,
            t_last: t,
            ..candidate(id, text)
        };
        let cards = || {
            let zone = ExchangeFormat::RstZone;
            Cards::new(Workspace::Contest, zone, None, "SP9XYZ", None, None)
        };
        let mut c = cards();
        c.on_call(&at(9, "OK1", 1, 1.0));
        assert_eq!(list(&c), ["OK1"], "no second opinion");
        let mut c = cards();
        let both = vec![at(0, "DL6", 1, 1.0), at(1, "DL1ABC", 1, 2.0)];
        c.final_text(0, 3.0, Vec::new(), both);
        assert_eq!(list(&c), ["DL1ABC"]);
        c.final_text(0, 5.0, Vec::new(), vec![at(0, "DL6", 2, 4.0)]);
        assert_eq!(list(&c), ["DL6", "DL1ABC"]);
        let mut judged = Judged::default();
        judged.open(0);
        judged.final_text(0, 5.0, &mut Vec::new(), &mut Vec::new());
        type_on(&mut c, 0, "TEST RA3 OK1ABC ", 6.0);
        c.clear(&judged);
        let both = vec![at(2, "RA3", 1, 6.8), at(3, "OK1ABC", 1, 7.4)];
        c.final_text(0, 8.0, Vec::new(), both);
        assert!(list(&c).is_empty());
        assert!(c.undo_clear());
        assert_eq!(list(&c), ["OK1ABC", "DL6", "DL1ABC"]);
    }

    #[test]
    fn the_swap_of_the_roles_is_in_the_json_and_a_second_one_takes_it_back() {
        // T38.19: the run and the caller areas of the card trade places (words included); a second swap is the first undone
        let mut c = Cards::new(
            Workspace::Contest,
            ExchangeFormat::RstZone,
            None,
            "SP9XYZ",
            None,
            None,
        );
        type_text(&mut c, "CQ TEST DL1ABC TEST ", 1.0);
        c.on_tick(4.0);
        type_text(&mut c, "S52AB 5NN 15 ", 6.0);
        c.on_tick(12.0);
        let areas = |c: &mut Cards| {
            let v: serde_json::Value = serde_json::from_str(&c.json(12.0)).expect("json");
            (
                v["exchange"]["run"].clone(),
                v["exchange"]["caller"].clone(),
            )
        };
        let (run, caller) = areas(&mut c);
        assert_ne!(run, caller, "two areas with their own words");
        c.swap_roles(None);
        let (run2, caller2) = areas(&mut c);
        assert_eq!((run2, caller2), (caller.clone(), run.clone()));
        let v: serde_json::Value = serde_json::from_str(&c.json(12.0)).expect("json");
        assert_eq!(
            v["exchange"]["swapped"], true,
            "the card says the roles are swapped"
        );
        c.swap_roles(None);
        assert_eq!(areas(&mut c), (run, caller));
        // UX38-6, UX38-10: the card says the roles are swapped while they are, and the swap is on only with a current exchange
        let flags = |c: &mut Cards| {
            let v: serde_json::Value = serde_json::from_str(&c.json(12.0)).expect("json");
            (
                v["exchange"]["swapped"].as_bool(),
                v["exchange"]["swappable"].as_bool(),
            )
        };
        assert_eq!(flags(&mut c), (Some(false), Some(true)));
    }

    #[test]
    fn a_zone_sign_waits_in_the_cards_until_the_card_of_its_channel_is_sure() {
        // RU5-3, RC6-4: held with the channel and the transmission, released after the hold when the card is sure of the sender
        let mut c = Cards::new(
            Workspace::Contest,
            ExchangeFormat::RstZone,
            None,
            "SP9XYZ",
            None,
            None,
        );
        c.set_collect_channels(true);
        c.set_channel_freq(0, 600.0);
        // OK1ABC is named after DE: the card is sure; S52AB is nobody the card heard
        type_text(&mut c, "SP9XYZ DE OK1ABC 5NN 14 ", 1.0);
        c.on_tick(8.0);
        c.hold_zone_sign(0, 1.0, 3.0, "OK1ABC", "sure".to_string());
        c.hold_zone_sign(0, 1.0, 3.0, "S52AB", "unknown".to_string());
        assert!(
            c.release_zone_signs(5.9, false).is_empty(),
            "not before the hold is over"
        );
        assert_eq!(c.release_zone_signs(6.0, false), ["sure"]);
        assert!(
            c.release_zone_signs(60.0, true).is_empty(),
            "the other was dropped, nothing is left"
        );
        c.hold_zone_sign(0, 1.0, 3.0, "OK1ABC", "late".to_string());
        assert_eq!(c.release_zone_signs(0.0, true), ["late"], "all: at the end");
    }

    #[test]
    fn an_unread_cq_station_that_answers_the_operator_is_the_run_row_with_the_operator_as_addressee(
    ) {
        // T38.11: S&P as SP9XYZ; `CQ TEST` whose callsign was not read, then the station that ran sends `SP9XYZ 5NN 14` to the
        // operator. The run area is `?` with the addressee, its report and field; the caller area is empty (the page and the program
        // draw the addressee as `do SP9XYZ`, without an arrow, T38.12).
        let mut c = Cards::new(
            Workspace::Contest,
            ExchangeFormat::RstZone,
            None,
            "SP9XYZ",
            None,
            None,
        );
        type_text(&mut c, "CQ TEST ", 1.0);
        type_text(&mut c, "SP9XYZ ", 3.4);
        type_text(&mut c, "SP9XYZ 5NN 14 ", 5.0);
        c.on_tick(9.0);
        let v: serde_json::Value = serde_json::from_str(&c.json(9.0)).unwrap();
        let run = &v["exchange"]["run"];
        assert_eq!(run["call"], "?", "{v}");
        assert_eq!(run["to"], "SP9XYZ", "{v}");
        assert_eq!(run["report"], "5NN", "{v}");
        assert_eq!(run["field"], "14", "{v}");
        assert!(v["exchange"]["caller"]["call"].is_null(), "{v}");
        assert!(v["exchange"]["caller"]["to"].is_null(), "{v}");
        assert!(v["exchange"]["call"].is_null(), "{v}");
    }

    #[test]
    fn up_after_cq_is_not_a_run_station_for_the_caller_who_follows() {
        // T38.12: the pile-up's `CQ UP` with no DX callsign in it: `DL1ABC 5NN 14` after a pause is the caller, not the run station
        // (before the rule the run row showed `DL1ABC`)
        let mut c = Cards::new(
            Workspace::Contest,
            ExchangeFormat::RstZone,
            None,
            "SP9XYZ",
            None,
            None,
        );
        type_text(&mut c, "CQ UP ", 1.0);
        type_text(&mut c, "DL1ABC 5NN 14 ", 3.0);
        c.on_tick(6.0);
        let v: serde_json::Value = serde_json::from_str(&c.json(6.0)).unwrap();
        assert!(v["exchange"]["run"]["call"].is_null(), "{v}");
        assert!(v["exchange"]["run"]["to"].is_null(), "{v}");
        assert_eq!(v["exchange"]["caller"]["call"], "?", "{v}");
        assert_eq!(v["exchange"]["caller"]["report"], "5NN", "{v}");
    }

    #[test]
    fn the_operators_own_tu_over_after_an_exchange_to_him_is_not_on_the_card() {
        // T38.11: as the scene `scene-snp-nocall-tu-8k.wav`: `SP9XYZ 5NN 14` is sent to the operator, `TU 5NN 15` in the same over is
        // his own over: the run row keeps `?` with the field 14 and no alternative (`alts` empty), the caller row stays empty
        let mut c = Cards::new(
            Workspace::Contest,
            ExchangeFormat::RstZone,
            None,
            "SP9XYZ",
            None,
            None,
        );
        type_text(&mut c, "CQ TEST ", 1.0);
        type_text(&mut c, "SP9XYZ ", 3.4);
        type_text(&mut c, "SP9XYZ 5NN 14 ", 5.0);
        type_text(&mut c, "TU 5NN 15 ", 7.0);
        c.on_tick(9.0);
        let v: serde_json::Value = serde_json::from_str(&c.json(9.0)).unwrap();
        let run = &v["exchange"]["run"];
        assert_eq!(run["call"], "?", "{v}");
        assert_eq!(run["to"], "SP9XYZ", "{v}");
        assert_eq!(run["report"], "5NN", "{v}");
        assert_eq!(run["field"], "14", "{v}");
        assert!(run["alts"].as_array().is_none_or(|a| a.is_empty()), "{v}");
        assert!(v["exchange"]["caller"]["call"].is_null(), "{v}");
    }

    #[test]
    fn the_main_track_label_is_the_call_it_heard_in_every_work_area() {
        // T39.36: the label of the single mode (as the program's): `CQ <call>` of its channel, whatever the work area; none while no call is known
        let mut c = Cards::new(
            Workspace::Ragchew,
            ExchangeFormat::RstZone,
            None,
            "",
            None,
            None,
        );
        c.set_collect_channels(true);
        c.set_one_signal(true);
        c.set_channel_freq(0, 600.0);
        assert_eq!(labels(&mut c, 0.0), serde_json::json!([]));
        type_text(&mut c, "CQ CQ DE SP9ABC SP9ABC K ", 1.0);
        assert_eq!(
            labels(&mut c, 9.0),
            serde_json::json!([{"channel": 0, "call": "CQ SP9ABC"}])
        );
    }

    #[test]
    fn the_label_of_one_signal_is_the_call_heard_on_its_channel() {
        // found in FUNC6.3: after a click on one of many stations the exchange card still shows the last QSO heard, of another station, and its
        // callsign stood at the tone of the station that was clicked
        let mut c = Cards::new(
            Workspace::Contest,
            ExchangeFormat::RstZone,
            None,
            "",
            None,
            None,
        );
        c.set_collect_channels(true);
        c.set_per_channel(true);
        c.set_channel_freq(0, 460.0);
        c.set_channel_freq(1, 820.0);
        type_on(&mut c, 0, "CQ TEST DL5QSL TEST ", 1.0);
        type_on(&mut c, 1, "CQ TEST G4QRN TEST ", 5.0);
        // the page tells the switch of the cards later or never: the labels follow the mode, not the switch
        for switch in [true, false] {
            c.set_per_channel(switch);
            c.set_one_signal(true);
            assert_eq!(
                labels(&mut c, 8.0),
                serde_json::json!([
                    {"channel": 0, "call": "CQ DL5QSL"},
                    {"channel": 1, "call": "CQ G4QRN"},
                ]),
                "before the channels close"
            );
        }
        c.on_closed(0);
        c.on_closed(1);
        c.set_channel_freq(2, 455.0);
        let v: serde_json::Value = serde_json::from_str(&c.json(8.0)).unwrap();
        // the card begins anew with what is heard at the tone (T67.33c)
        assert!(v["exchange"]["run"]["call"].is_null(), "{v}");
        let clicked = serde_json::json!([{"channel": 2, "call": "CQ DL5QSL"}]);
        assert_eq!(v["channel_calls"], clicked, "at once");
        type_on(&mut c, 2, "TEST ", 9.0);
        assert_eq!(labels(&mut c, 10.0), clicked, "and after its next words");
        // a tone where nothing was read has no callsign
        c.on_closed(2);
        c.set_channel_freq(3, 640.0);
        assert_eq!(labels(&mut c, 11.0), serde_json::json!([]));
    }

    #[test]
    fn the_dx_station_that_works_split_has_its_label_without_a_cq() {
        // the UX review of T66.7: it names itself after `TU` and before `UP`; its tone had no callsign or that of the station it worked
        for (one_signal, own, signed) in [
            (true, "TU ZL7DX UP ", true),
            (false, "TU ZL7DX UP ", true),
            (true, "TU ZL7DX ", false),
            (false, "TU ZL7DX ", false),
        ] {
            let dx = Some("ZL7DX".to_string());
            let mut c = Cards::new(Workspace::Dx, ExchangeFormat::RstAny, dx, "", None, None);
            c.set_collect_channels(true);
            c.set_per_channel(!one_signal);
            c.set_one_signal(one_signal);
            c.set_channel_freq(0, 600.0);
            let split = |c: &mut Cards, channel: u32, t0: f64| {
                type_on(c, channel, "SP9QSO 5NN ", t0);
                let before = labels(c, t0 + 3.0);
                type_on(c, channel, own, t0 + 4.0);
                type_on(c, channel, "DL5QSL 5NN ", t0 + 10.0);
                before
            };
            let named = |call: &str| serde_json::json!([{"channel": 0, "call": call}]);
            assert_eq!(
                split(&mut c, 0, 1.0),
                serde_json::json!([]),
                "the one it works"
            );
            assert_eq!(
                labels(&mut c, 13.0),
                named("ZL7DX"),
                "one signal: {one_signal}"
            );
            // the other areas do not know the DX station, only the callsign that a station signs with (`TU ZL7DX UP`), in doubt until it signs again
            c.set_view(
                Workspace::Ragchew,
                ExchangeFormat::RstAny,
                Some("ZL7DX".into()),
                "",
            );
            let elsewhere = match signed {
                true => named("ZL7DX?"),
                false => serde_json::json!([]),
            };
            assert_eq!(labels(&mut c, 13.0), elsewhere, "{own:?}");
            c.set_view(
                Workspace::Dx,
                ExchangeFormat::RstAny,
                Some("ZL7DX".into()),
                "",
            );
            if one_signal {
                // a click on a caller and back: the callsign is there at once, in doubt until the station names itself again
                c.retune(975.0, 0.0);
                c.retune(-975.0, 0.0);
                c.on_closed(0);
                c.set_channel_freq(1, 605.0);
                let back = serde_json::json!([{"channel": 1, "call": "ZL7DX?"}]);
                assert_eq!(labels(&mut c, 14.0), back);
                assert_eq!(split(&mut c, 1, 15.0), back);
                let again = serde_json::json!([{"channel": 1, "call": "ZL7DX"}]);
                assert_eq!(labels(&mut c, 28.0), again);
            }
        }
    }

    #[test]
    fn an_undone_clear_ends_the_channels_that_closed_in_the_meantime() {
        // the review of T39.36: Clear, a click on one of many stations, Undo: the old channels came back as open ones and stayed for good, and
        // the clicked station had no callsign
        let mut c = Cards::new(
            Workspace::Contest,
            ExchangeFormat::RstZone,
            None,
            "",
            None,
            None,
        );
        c.set_collect_channels(true);
        c.set_per_channel(true);
        c.set_channel_freq(0, 460.0);
        c.set_channel_freq(1, 820.0);
        type_on(&mut c, 0, "CQ TEST DL5QSL TEST ", 1.0);
        type_on(&mut c, 1, "CQ TEST G4QRN TEST ", 5.0);
        c.clear(&Judged::default());
        c.on_closed(0);
        c.set_per_channel(false);
        c.set_one_signal(true);
        c.set_channel_freq(2, 460.0);
        assert!(c.undo_clear());
        assert_eq!(
            labels(&mut c, 8.0),
            serde_json::json!([
                {"channel": 1, "call": "CQ G4QRN"},
                {"channel": 2, "call": "CQ DL5QSL"},
            ])
        );
        assert!(c.exch.closed_for(0).is_some());
        assert!(c.exch.closed_for(1).is_none(), "still open");
    }

    #[test]
    fn the_dx_card_carries_the_report_of_the_dx_station_only_when_it_was_heard() {
        // T39.54: `rst` is the newest report of the DX callsign's exchange (run station first); null without a DX callsign,
        // before a report of it, and for another station's report
        let table = Arc::new(
            CtyTable::parse(
                "Fed. Rep. of Germany: 14: 28: EU: 51: -10: -1.0: DL:\n    DL,DK;\nCzech Republic: 15: 28: EU: 50: -15: -1.0: OK:\n    OK;\n",
            )
            .expect("a table"),
        );
        let dx_card = |dx: Option<&str>, texts: &[(&str, f64)]| {
            let mut c = Cards::new(
                Workspace::Dx,
                ExchangeFormat::RstZone,
                dx.map(str::to_string),
                "",
                None,
                Some(Arc::clone(&table)),
            );
            for (text, t0) in texts {
                type_text(&mut c, text, *t0);
            }
            c.on_tick(30.0);
            let v: serde_json::Value = serde_json::from_str(&c.json(30.0)).expect("json");
            v["dx"]["rst"].clone()
        };
        let cq = ("CQ TEST DL1ABC TEST ", 1.0);
        let answer = ("OK1ABC ", 6.0);
        let report = ("OK1ABC DE OK1ABC 5NN 15 ", 9.0);
        assert_eq!(
            dx_card(Some("OK1ABC"), &[cq, answer, report]),
            serde_json::json!("5NN"),
            "the DX station's report"
        );
        assert!(
            dx_card(None, &[cq, answer, report]).is_null(),
            "no DX callsign: nothing"
        );
        assert!(
            dx_card(Some("OK1ABC"), &[cq, answer]).is_null(),
            "no report yet"
        );
        assert!(
            dx_card(Some("DL1ABC"), &[cq, answer, report]).is_null(),
            "the run station sent no report of its own: nothing"
        );
    }

    #[test]
    fn the_multi_mode_labels_every_track_with_its_call_in_every_work_area() {
        // T39.59: `channel_calls` gives each track its label (CQ <call>, else the caller), also in DX and Ragchew,
        // where the cards per channel were not in the JSON; the single mode has none
        let say = |c: &mut Cards, ch: u32, t0: f64, text: &str| {
            let mut toks = cw_core::token::encode(text).unwrap();
            toks.push(cw_core::token::SPACE);
            for (i, t) in toks.into_iter().enumerate() {
                c.on_char(ch, &DecodedChar::new(t, t0 + 0.1 * i as f64, 0.9));
            }
        };
        let build = |ws: Workspace, on: bool| {
            let mut c = Cards::new(ws, ExchangeFormat::RstZone, None, "", None, None);
            c.set_per_channel(on);
            c.set_channel_freq(0, 600.0);
            c.set_channel_freq(1, 900.0);
            say(&mut c, 0, 1.0, "CQ TEST DL1ABC TEST");
            say(&mut c, 1, 2.0, "CQ TEST SP9ABC TEST");
            c.on_tick(30.0);
            serde_json::from_str::<serde_json::Value>(&c.json(30.0)).unwrap()
        };
        let dx = build(Workspace::Dx, true);
        let calls = dx["channel_calls"].as_array().unwrap();
        assert_eq!(calls.len(), 2, "{dx}");
        assert_eq!(
            (calls[0]["channel"].as_u64(), calls[0]["call"].as_str()),
            (Some(0), Some("CQ DL1ABC")),
            "{dx}"
        );
        assert_eq!(
            (calls[1]["channel"].as_u64(), calls[1]["call"].as_str()),
            (Some(1), Some("CQ SP9ABC")),
            "{dx}"
        );
        let ragchew = build(Workspace::Ragchew, true);
        assert_eq!(ragchew["channel_calls"].as_array().unwrap().len(), 2);
        assert!(build(Workspace::Dx, false)["channel_calls"]
            .as_array()
            .unwrap()
            .is_empty());
    }

    #[test]
    fn the_models_of_the_channels_are_collected_only_when_asked() {
        // RU5-6: with the collection on a channel has a card model (drawn or not), with it off the one card is all there is
        let mut c = Cards::new(
            Workspace::Contest,
            ExchangeFormat::RstZone,
            None,
            "SP9XYZ",
            None,
            None,
        );
        assert!(!c.exch.collects_channels());
        c.set_collect_channels(true);
        assert!(c.exch.collects_channels());
        c.set_collect_channels(false);
        assert!(!c.exch.collects_channels());
    }

    #[test]
    fn one_chip_per_callsign_across_sessions() {
        // RU5-16: the same callsign heard again after a restart of the session (another id) is one chip
        let mut c = Cards::new(
            Workspace::Contest,
            ExchangeFormat::RstZone,
            None,
            "SP9XYZ",
            None,
            None,
        );
        c.on_call(&candidate(0, "ZL7DX"));
        c.on_call(&candidate(1, "OK1ABC"));
        c.on_call(&candidate(40, "ZL7DX"));
        let json = c.json(2.0);
        assert_eq!(json.matches("\"call\":\"ZL7DX\"").count(), 1, "{json}");
        assert_eq!(json.matches("\"call\":\"OK1ABC\"").count(), 1, "{json}");
    }

    #[test]
    fn the_card_warns_as_the_field_is_read_only_where_the_zone_list_is_set() {
        // L7-U4: DL1ABC (zone 14, the CQ station the operator listens to) sends 15; the engine's check of the transmission comes later
        let table = Arc::new(
            CtyTable::parse(
                "Fed. Rep. of Germany: 14: 28: EU: 51: -10: -1.0: DL:\n    DL,DK;\nCzech Republic: 15: 28: EU: 50: -15: -1.0: OK:\n    OK;\n",
            )
            .expect("a table"),
        );
        let zone_ok = |zone_list: bool| {
            let mut c = Cards::new(
                Workspace::Contest,
                ExchangeFormat::RstZone,
                None,
                "SP9XYZ",
                None,
                Some(Arc::clone(&table)),
            );
            if zone_list {
                c.set_zone_list(Some(Arc::clone(&table)));
            }
            assert_eq!(c.checks_zone(), zone_list);
            type_text(&mut c, "CQ TEST DL1ABC TEST ", 1.0);
            type_text(&mut c, "OK1ABC ", 6.0);
            type_text(&mut c, "OK1ABC 5NN 15 ", 9.0);
            c.on_tick(30.0);
            let v: serde_json::Value = serde_json::from_str(&c.json(30.0)).expect("json");
            v["exchange"]["zone_ok"].clone()
        };
        assert_eq!(zone_ok(true), serde_json::Value::Bool(false));
        assert_eq!(
            zone_ok(false),
            serde_json::Value::Null,
            "no check without the zone list"
        );
    }

    /// T44.44: the age that the page writes for a closed card counts from its last letter, also across an outage of the receiver ("2 min ago").
    #[test]
    fn a_closed_card_is_as_old_as_its_last_letter_also_across_an_outage() {
        let format = ExchangeFormat::RstZone;
        let mut c = Cards::new(Workspace::Contest, format, None, "", None, None);
        c.set_per_channel(true);
        c.set_channel_freq(0, 600.0);
        type_on(&mut c, 0, "DL1ABC", 9.5);
        c.on_tick(25.0);
        c.on_closed(0);
        c.on_tick(30.0);
        let mut clock = StreamClock::new(1000.0);
        // the sound stood at 12.5 s for 120 s
        clock.set(12.5, 1132.5);
        c.set_clock(Some(clock));
        let v: serde_json::Value = serde_json::from_str(&c.json(30.0)).unwrap();
        let age = v["exchange"]["channels"][0]["closed_for"].as_f64().unwrap();
        // the page rounds to minutes from 60 s on (`ageText` of radar.js): 2 min
        assert!((90.0..150.0).contains(&age), "{age}");
        assert!((age - 140.0).abs() < 0.2, "{age}");
    }

    #[test]
    fn with_the_switch_on_every_channel_has_its_own_card_and_off_leaves_the_json_as_it_was() {
        let say = |c: &mut Cards, ch: u32, t0: f64, text: &str| {
            let mut toks = cw_core::token::encode(text).unwrap();
            toks.push(cw_core::token::SPACE);
            for (i, t) in toks.into_iter().enumerate() {
                c.on_char(ch, &DecodedChar::new(t, t0 + 0.1 * i as f64, 0.9));
            }
        };
        let build = |on: bool| {
            let mut c = Cards::new(
                Workspace::Contest,
                ExchangeFormat::RstZone,
                None,
                "",
                None,
                None,
            );
            c.set_per_channel(on);
            c.set_channel_freq(0, 600.0);
            c.set_channel_freq(1, 900.0);
            say(&mut c, 0, 1.0, "CQ TEST DL1ABC TEST");
            say(&mut c, 1, 2.0, "CQ TEST K3LR TEST");
            say(&mut c, 0, 8.0, "OK1ABC 5NN 14");
            say(&mut c, 1, 8.5, "SP9ABC 5NN 05");
            c.on_tick(30.0);
            c.json(30.0)
        };
        let off: serde_json::Value = serde_json::from_str(&build(false)).unwrap();
        assert!(off["exchange"].get("channels").is_none(), "{off}");
        let on: serde_json::Value = serde_json::from_str(&build(true)).unwrap();
        let ch = on["exchange"]["channels"].as_array().unwrap();
        assert_eq!(ch.len(), 2);
        assert_eq!(
            (ch[0]["hz"].as_f64(), ch[0]["run"]["call"].as_str()),
            (Some(600.0), Some("DL1ABC"))
        );
        assert_eq!(
            (ch[1]["hz"].as_f64(), ch[1]["run"]["call"].as_str()),
            (Some(900.0), Some("K3LR"))
        );
        // the rest of the card is the same with the switch on or off
        // (the list of the channels, the channel the card follows and the labels of the tracks are what the switch adds)
        let mut a = on.clone();
        a["exchange"].as_object_mut().unwrap().remove("channels");
        a["exchange"].as_object_mut().unwrap().remove("follow");
        let mut o = off.clone();
        a.as_object_mut().unwrap().remove("channel_calls");
        o.as_object_mut().unwrap().remove("channel_calls");
        assert_eq!(a, o);
        assert!(off["exchange"].get("follow").is_none(), "{off}");
        // each line says what the list shows (R5: the run station's field, the caller's, the sign), its own list under the card
        assert_eq!(ch[0]["row"]["run"].as_str(), Some("DL1ABC 14"), "{on}");
        assert_eq!(ch[1]["row"]["run"].as_str(), Some("K3LR 05"), "{on}");
        assert_eq!(ch[0]["row"]["warn"].as_bool(), Some(false));
        assert!(ch[0]["closed_for"].is_null() && ch[0]["was"].as_array().unwrap().is_empty());
        assert_eq!(
            on["exchange"]["follow"].as_u64(),
            Some(1),
            "the channel that spoke last"
        );
        assert!(ch[1]["previous"].is_array());
    }
}
