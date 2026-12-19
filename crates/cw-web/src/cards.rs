//! The side cards of the page (T18.6): callsign chips and, for the active work area only, the
//! exchange of the contest, the DX station's rhythm or the notes of the ragchew QSO. The trackers
//! are the ones of the desktop window (`cw_lang`); this module feeds them with the engine's
//! events and turns their views into JSON. The page only draws.

use cw_core::decoder::DecodedChar;
use cw_engine::paragraph::clock_for;
use cw_lang::calltracker::{CallCandidate, CallStatus};
use cw_lang::cty::CtyTable;
use cw_lang::dxwatch::{DxView, DxWatch, FREE_SHOWN_S};
use cw_lang::exchtracker::{display_field, ExchangeView};
use cw_lang::qso::QsoBank;
use cw_lang::qsonotes::{NoteField, NotesView, QsoNotes};
use cw_lang::ExchangeFormat;
use serde::Serialize;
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
}

#[derive(Serialize)]
struct Listening {
    text: String,
    t: f64,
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
    /// The label of the main track in the single mode (T39.36): `CQ <call>` when the station runs, else the caller's call,
    /// from the exchange bank of every work area (as the program's label); `None` while no call is known.
    main_call: Option<String>,
    /// The label of every track in the multi mode (T39.59): the same rule as `main_call` on the card of each channel, so
    /// the page can label the tones in every work area; empty when no track has a known call or the mode is single.
    channel_calls: Vec<ChannelCallJson>,
    exchange: Option<ExchangeCard>,
    dx: Option<DxCard>,
    notes: Option<NotesCard>,
}

/// The label of one track of the multi mode (T39.59): its channel and its `main_call`-style label.
#[derive(Serialize)]
struct ChannelCallJson {
    channel: u32,
    call: String,
}

/// The label of the main track (T39.36, as `card_label` of the program): `CQ <call>` when the station runs, else the caller's
/// call; a call with `?` is not known.
/// The report of the DX station (T39.54): the newest exchange of the area that shows its callsign (the run station first),
/// `None` while the DX callsign is not set or no report of it was heard. Same rule as the program's DX card.
fn dx_report(areas: &cw_lang::qso::Areas, dx_call: Option<&str>) -> Option<String> {
    let dx = dx_call?.trim().to_uppercase();
    if dx.is_empty() {
        return None;
    }
    [&areas.run, &areas.caller]
        .into_iter()
        .find(|a| a.call.as_deref() == Some(dx.as_str()))
        .and_then(|a| a.exchange.as_ref())
        .and_then(|e| e.report.clone())
}

fn main_call_label(areas: &cw_lang::qso::Areas) -> Option<String> {
    let known = |c: &str| !c.is_empty() && !c.contains('?');
    if let Some(r) = areas.run.call.as_deref().filter(|r| known(r)) {
        return Some(format!("CQ {r}"));
    }
    areas
        .caller
        .call
        .as_deref()
        .filter(|c| known(c))
        .map(str::to_string)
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
    anchor_unix_s: Option<f64>,
    cty: Option<Arc<CtyTable>>,
    /// The country list for the check of the zone on the card as the field is read: set only where the engine's zone check
    /// runs too (a contest profile with a CQ zone, with the language model), so that the card never warns without it.
    zone_cty: Option<Arc<CtyTable>>,
    calls: Vec<CallCandidate>,
    exch: QsoBank,
    dx: DxWatch,
    notes: QsoNotes,
    last: Option<String>,
    /// What the last "clear" took away, for "Undo".
    cleared: Option<Cleared>,
    /// The zone warnings of the engine (as the page's JSON events) that wait for the evidence of the card (RU5-3).
    zone_hold: cw_lang::qso::ZoneSignHold<String>,
}

/// The text-derived data a "clear" took away.
struct Cleared {
    calls: Vec<CallCandidate>,
    exch: QsoBank,
    dx: DxWatch,
    notes: QsoNotes,
}

impl Cards {
    /// Cards for a work area. `my_call` is the operator's callsign (may be empty).
    pub fn new(
        workspace: Workspace,
        format: ExchangeFormat,
        dx_call: Option<String>,
        my_call: &str,
        anchor_unix_s: Option<f64>,
        cty: Option<Arc<CtyTable>>,
    ) -> Self {
        let mine = my_call.trim().to_uppercase();
        let exch = QsoBank::new(format.clone(), &mine);
        Cards {
            workspace,
            exch,
            format,
            dx: DxWatch::new(dx_call.clone()),
            dx_call,
            notes: QsoNotes::new((!mine.is_empty()).then(|| mine.clone())),
            my_call: mine,
            anchor_unix_s,
            cty,
            zone_cty: None,
            calls: Vec::new(),
            last: None,
            cleared: None,
            zone_hold: cw_lang::qso::ZoneSignHold::new(),
        }
    }

    /// Switches the check of the zone on the card as the field is read on (`Some(list)`) or off. The caller does it where the
    /// engine's zone check runs too, so that the card warns the same way the text does, only sooner (L7-U4).
    pub fn set_zone_list(&mut self, list: Option<Arc<CtyTable>>) {
        self.zone_cty = list;
    }

    /// The hidden card engine (T38.20 B2–B4): the old card, or the automaton beside it (`?card=b`); see [`cw_lang::qso::CardEngine`].
    pub fn set_card_engine(&mut self, engine: cw_lang::qso::CardEngine) {
        self.exch.set_engine(engine);
    }

    /// The receive frequency changed: the automaton's cards are empty (plan B 2.4, decision 2026-12-04 3). The old card is not
    /// touched, so the `Legacy` engine has no effect (CRB2-1).
    pub fn retune(&mut self) {
        self.exch.retune();
    }

    /// Every channel has a card of its own (the multi mode, behind a switch that is off by default).
    pub fn set_per_channel(&mut self, on: bool) {
        self.exch.set_per_channel(on);
    }

    /// The models of the channels are fed (the multi mode) whether or not they are drawn (RU5-6).
    pub fn set_collect_channels(&mut self, on: bool) {
        self.exch.set_collect_channels(on);
    }

    /// The frequency of a channel (the label of its card, the callsigns that belong to it).
    pub fn set_channel_freq(&mut self, channel: u32, hz: f64) {
        self.exch.set_channel_freq(channel, hz);
    }

    /// The key silence of a channel with a key mask (T38.6): the three trackers that read the words
    /// end a word on it (`cw_lang::wordfeed`).
    pub fn set_key_silence(&mut self, channel: u32, silence_s: Option<f64>) {
        self.exch.set_key_silence(channel, silence_s);
        self.dx.set_key_silence(channel, silence_s);
        self.notes.set_key_silence(channel, silence_s);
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
            self.dx_call = dx_call;
        }
        let mine = my_call.trim().to_uppercase();
        self.notes
            .set_my_call((!mine.is_empty()).then(|| mine.clone()));
        self.exch.set_own_call(&mine);
        self.my_call = mine;
    }

    /// Changes the own callsign (the notes' "JA" and the DX card's own line).
    pub fn set_my_call(&mut self, my_call: &str) {
        let mine = my_call.trim().to_uppercase();
        self.notes
            .set_my_call((!mine.is_empty()).then(|| mine.clone()));
        self.exch.set_own_call(&mine);
        self.my_call = mine;
    }

    /// A decoded character.
    pub fn on_char(&mut self, channel: u32, ch: &DecodedChar) {
        self.exch.push(channel, ch);
        self.dx.push(channel, ch);
        self.notes.push(channel, ch);
    }

    /// A channel was closed.
    pub fn on_closed(&mut self, channel: u32) {
        self.exch.end_channel(channel);
        self.dx.end_channel(channel);
        self.notes.end_channel(channel);
    }

    /// Stream time advanced.
    pub fn on_tick(&mut self, now_s: f64) {
        self.exch.tick(now_s);
        self.dx.tick(now_s);
        self.notes.tick(now_s);
    }

    /// The tracker found a callsign (or more evidence for one): the chip and the exchange's call.
    pub fn on_call(&mut self, c: &CallCandidate) {
        self.exch.set_call_for(&c.text, c.channel);
        // one chip per callsign: the same reading from an earlier session ("Set", a new file) is the same station (RU5-16)
        self.calls
            .retain(|x| x.id != c.id && (x.text != c.text || c.text.contains('?')));
        self.calls.insert(0, c.clone());
        self.calls.truncate(MAX_CALLS);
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

    /// Forgets the text-derived data (the "clear" button); [`Cards::undo_clear`] gets it back.
    pub fn clear(&mut self) {
        let fresh = self.exch.fresh();
        self.zone_hold.clear();
        self.cleared = Some(Cleared {
            calls: std::mem::take(&mut self.calls),
            exch: std::mem::replace(&mut self.exch, fresh),
            dx: std::mem::replace(&mut self.dx, DxWatch::new(self.dx_call.clone())),
            notes: self.notes.clone(),
        });
        self.notes.new_qso();
    }

    /// Takes back the last [`Cards::clear`]: the chips come back (the ones that arrived since stay on
    /// top), the exchange, the DX rhythm and the notes are the ones from before. Without a clear to take
    /// back it does nothing and returns false.
    pub fn undo_clear(&mut self) -> bool {
        let Some(old) = self.cleared.take() else {
            return false;
        };
        // the chips that arrived since stay on top; an old chip of the same callsign (or of the same candidate) is dropped, because the
        // newer one has the tracker's whole count (the tracker is not cleared), so there is one chip per callsign as `on_call` keeps it
        let newer = std::mem::take(&mut self.calls);
        self.calls = newer;
        for c in old.calls {
            let same = self
                .calls
                .iter()
                .any(|x| x.id == c.id || (x.text == c.text && !c.text.contains('?')));
            if !same {
                self.calls.push(c);
            }
        }
        self.calls.truncate(MAX_CALLS);
        self.exch = old.exch;
        self.dx = old.dx;
        self.notes = old.notes;
        true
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
        let mut all = self
            .exch
            .previous(cw_lang::quiz::SESSION_SCAN, self.zone_cty.as_deref());
        all.extend(
            self.exch
                .view(self.zone_cty.as_deref())
                .filter(|v| v.report.is_some()),
        );
        all
    }

    fn exchange_card(&self) -> ExchangeCard {
        // the zone is checked as the field is read, not when the engine's check of the transmission arrives (L7-U4)
        let view: ExchangeView = self.exch.view(self.zone_cty.as_deref()).unwrap_or_default();
        let fmt = &self.format;
        let areas = self.exch.areas(self.zone_cty.as_deref());
        let area = |a: &cw_lang::qso::Area| -> AreaJson {
            let v = a.exchange.clone().unwrap_or_default();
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
            }
        };
        let previous = |views: Vec<ExchangeView>| -> Vec<Previous> {
            views
                .iter()
                .rev()
                .map(|v| Previous {
                    clock: clock_for(self.anchor_unix_s, v.t_start),
                    call: v.sender_text(),
                    report: v.report.clone(),
                    field: previous_field(v, fmt),
                    warn: v.zone_ok == Some(false),
                })
                .collect()
        };
        let cards = self.exch.channel_cards(self.zone_cty.as_deref());
        let follow = self.exch.selected_channel(&cards, None);
        let channels = cards
            .iter()
            .map(|c| {
                let row = c.row(fmt);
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
                    run: area(&c.areas.run),
                    caller: area(&c.areas.caller),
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
        ExchangeCard {
            run: area(&areas.run),
            caller: area(&areas.caller),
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
        let per_hour = v.rate_per_hour();
        let rst = dx_report(
            &self.exch.areas(self.zone_cty.as_deref()),
            self.dx_call.as_deref(),
        );
        DxCard {
            dx_call: self.dx_call.clone(),
            rst,
            free: v
                .last_cq_or_qrz_t
                .is_some_and(|t| now_s >= t && now_s - t < FREE_SHOWN_S),
            listening: v.listening.map(|l| Listening {
                text: l.text,
                t: l.t,
            }),
            rate_per_min: round(v.rate_per_min, 10.0),
            rate_per_hour: per_hour,
            suggest: v.suggest,
            worked: v
                .worked
                .iter()
                .rev()
                .map(|w| Worked {
                    clock: clock_for(self.anchor_unix_s, w.t_start),
                    country: self.country(&w.call).map(|c| c.0),
                    mine: !self.my_call.is_empty() && w.call == self.my_call,
                    partial: w.partial,
                    call: w.call.clone(),
                })
                .collect(),
        }
    }

    fn notes_card(&self) -> NotesCard {
        let v: NotesView = self.notes.view();
        let clock = clock_for(self.anchor_unix_s, v.t_start);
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
                .map(|h| h.line(&clock_for(self.anchor_unix_s, h.t_start)))
                .collect(),
        }
    }

    /// The label of every track of the multi mode (T39.59), in the order of the channel cards; a track without a known call
    /// is left out.
    fn channel_calls(&self) -> Vec<ChannelCallJson> {
        self.exch
            .channel_cards(self.zone_cty.as_deref())
            .iter()
            .filter_map(|c| {
                main_call_label(&c.areas).map(|call| ChannelCallJson {
                    channel: c.channel,
                    call,
                })
            })
            .collect()
    }

    /// The JSON of the cards at stream time `now_s`: the chips and the card of the active work
    /// area (the others are `null` and are not computed).
    pub fn json(&self, now_s: f64) -> String {
        let body = Body {
            workspace: self.workspace,
            calls: self.chips(),
            main_call: main_call_label(&self.exch.areas(self.zone_cty.as_deref())),
            channel_calls: self.channel_calls(),
            exchange: (self.workspace == Workspace::Contest).then(|| self.exchange_card()),
            dx: (self.workspace == Workspace::Dx).then(|| self.dx_card(now_s)),
            notes: (self.workspace == Workspace::Ragchew).then(|| self.notes_card()),
        };
        serde_json::to_string(&body).unwrap_or_else(|_| "{}".to_string())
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
        c.retune();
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
        c.clear();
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
        let areas = |c: &Cards| {
            let v: serde_json::Value = serde_json::from_str(&c.json(12.0)).expect("json");
            (
                v["exchange"]["run"].clone(),
                v["exchange"]["caller"].clone(),
            )
        };
        let (run, caller) = areas(&c);
        assert_ne!(run, caller, "two areas with their own words");
        c.swap_roles(None);
        let (run2, caller2) = areas(&c);
        assert_eq!((run2, caller2), (caller.clone(), run.clone()));
        let v: serde_json::Value = serde_json::from_str(&c.json(12.0)).expect("json");
        assert_eq!(
            v["exchange"]["swapped"], true,
            "the card says the roles are swapped"
        );
        c.swap_roles(None);
        assert_eq!(areas(&c), (run, caller));
        // UX38-6, UX38-10: the card says the roles are swapped while they are, and the swap is on only with a current exchange
        let flags = |c: &Cards| {
            let v: serde_json::Value = serde_json::from_str(&c.json(12.0)).expect("json");
            (
                v["exchange"]["swapped"].as_bool(),
                v["exchange"]["swappable"].as_bool(),
            )
        };
        assert_eq!(flags(&c), (Some(false), Some(true)));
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
        // T39.36: `main_call` is the label of the single mode (as the program's): `CQ <call>` from the exchange bank, whatever the
        // work area; null while no call is known
        let mut c = Cards::new(
            Workspace::Ragchew,
            ExchangeFormat::RstZone,
            None,
            "",
            None,
            None,
        );
        let before: serde_json::Value = serde_json::from_str(&c.json(0.0)).unwrap();
        assert!(before["main_call"].is_null(), "{before}");
        type_text(&mut c, "CQ CQ DE SP9ABC SP9ABC K ", 1.0);
        let v: serde_json::Value = serde_json::from_str(&c.json(9.0)).unwrap();
        assert_eq!(v["main_call"], "CQ SP9ABC", "{v}");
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
