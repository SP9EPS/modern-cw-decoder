//! All texts of the window (T15.3), in one place. `Strings` is a plain struct of
//! `&'static str` fields; templates use `{}` placeholders filled with [`fill`]. One instance per
//! language is a constant, so adding a language is adding one constant (T15.23).

/// Texts of the user interface.
pub struct Strings {
    /// What to do when the browser did not open.
    pub replay_file_hint: &'static str,
    /// The button that copies the path.
    pub replay_copy_path: &'static str,
    /// Beside a contact of the list that has not ended.
    pub replay_going_on: &'static str,
    /// The shortcut of the films (the list of shortcuts).
    pub sc_replay: &'static str,
    /// "A place for CQ" (FUNC4.3): A place for CQ
    pub cq_title: &'static str,
    /// "A place for CQ" (FUNC4.3): Is it quiet where you want to call CQ (Q)
    pub cq_tip: &'static str,
    /// "A place for CQ" (FUNC4.3): quiet for {}
    pub cq_quiet: &'static str,
    /// "A place for CQ" (FUNC4.3): Nearest signal: {} up, {}
    pub cq_up: &'static str,
    /// "A place for CQ" (FUNC4.3): Nearest signal: {} down, {}
    pub cq_down: &'static str,
    /// "A place for CQ" (FUNC4.3): Nearest signal: {} away, {}
    pub cq_beside: &'static str,
    /// "A place for CQ" (FUNC4.3): No signals heard nearby
    pub cq_no_near: &'static str,
    /// "A place for CQ" (FUNC4.3): weak
    pub cq_weak: &'static str,
    /// "A place for CQ" (FUNC4.3): strong
    pub cq_strong: &'static str,
    /// "A place for CQ" (FUNC4.3): “Quiet” means that nothing is heard here. Before a CQ listen and ask QRL?
    pub cq_ask: &'static str,
    /// "A place for CQ" (FUNC4.3): Listening to the band: {} of {}
    pub cq_early: &'static str,
    /// "A place for CQ" (FUNC4.3): A shorter time does not tell a quiet place from a station that pauses.
    pub cq_early_why: &'static str,
    /// "A place for CQ" (FUNC4.3): No quiet place in sight
    pub cq_crowd: &'static str,
    /// "A place for CQ" (FUNC4.3): The list appears by itself when a place falls quiet. Listening to {}–{} kHz.
    pub cq_crowd_why: &'static str,
    /// "A place for CQ" (FUNC4.3): The SDR hears {}–{} kHz, where there is no CW segment. Tune the SDR elsewhere.
    pub cq_no_segment: &'static str,
    /// "A place for CQ" (FUNC4.3): On the radio's frequency{}: quiet for {}
    pub cq_here: &'static str,
    /// "A place for CQ" (FUNC4.3): On the radio's frequency{}: a signal is heard
    pub cq_here_busy: &'static str,
    /// "A place for CQ" (FUNC4.3): An SDR shows the quiet places of the whole band: Settings, SDR.
    pub cq_here_sdr: &'static str,
    /// "A place for CQ" (FUNC4.3): tuned
    pub cq_tuned: &'static str,
    /// "A place for CQ" (FUNC4.3): Listen and ask QRL? before you call CQ.
    pub cq_tuned_ask: &'static str,
    /// "A place for CQ" (FUNC4.3): Back to {}
    pub cq_back: &'static str,
    /// "A place for CQ" (FUNC4.3): Show other places
    pub cq_more: &'static str,
    /// "A place for CQ" (FUNC4.3): Start live reception: a file cannot tell whether a place is quiet.
    pub cq_live: &'static str,
    /// "A place for CQ" (FUNC4.3): ≈ the SDR clock is not checked, the frequency may be off.
    pub cq_unsure: &'static str,
    /// "A place for CQ" (FUNC4.3): The place has just changed: press again
    pub cq_changed: &'static str,
    /// "A place for CQ" (FUNC4.3): On the radio's frequency{}: listening…
    pub cq_here_none: &'static str,
    /// "A place for CQ" (FUNC4.3): On the radio's frequency{}: quiet so far, for {}
    pub cq_here_early: &'static str,
    /// "A place for CQ" (FUNC4.3): The radio transmits: not listening
    pub cq_here_tx: &'static str,
    /// "A place for CQ" (FUNC4.3): No other signals in the filter of the radio
    pub cq_here_no_near: &'static str,
    /// "A place for CQ" (FUNC4.3): A narrow filter of the radio hides the neighbours: widen it for a moment.
    pub cq_filter: &'static str,
    /// "A place for CQ" (FUNC4.3): “Quiet” means that nothing is heard here. Before a CQ listen and ask whether the frequency is in use.
    pub cq_ask_rtty: &'static str,
    /// "A place for CQ" (FUNC4.3): A signal is heard: listen before you call
    pub cq_tuned_busy: &'static str,
    /// "A place for CQ" (FUNC4.3): quiet for at least {}
    pub cq_quiet_least: &'static str,
    /// "A place for CQ" (FUNC4.3): This place is outside of the CW segment: not tuning
    pub cq_refuse_segment: &'static str,
    /// "A place for CQ" (FUNC4.3): The SDR listens to another band than the radio: not tuning
    pub cq_refuse_band: &'static str,
    /// "A place for CQ" (FUNC4.3): Q A place for CQ: the arrows choose, Enter tunes the radio, Esc closes
    pub sc_cq: &'static str,
    /// "Replay of the DX" (FUNC5.5): the button on the banner of the alarm and in the cards.
    pub replay_btn: &'static str,
    /// Its hover text.
    pub replay_tip: &'static str,
    /// The title of its window.
    pub replay_title: &'static str,
    /// The heading of the list of contacts.
    pub replay_list: &'static str,
    /// The contact is still going on.
    pub replay_live: &'static str,
    /// There is no film of this contact.
    pub replay_none: &'static str,
    /// Nothing is sent anywhere.
    pub replay_local: &'static str,
    /// The button that writes the file and opens it.
    pub replay_open: &'static str,
    /// What the browser is for.
    pub replay_open_hint: &'static str,
    /// Template: the path of the file, always shown (`{}` = the path).
    pub replay_file: &'static str,
    /// Template: the file could not be written (`{}` = the reason).
    pub replay_write_failed: &'static str,
    /// Contest rules: nothing known about decoders.
    pub rule_unknown: &'static str,
    /// Template: when the rules were read (`{}` = date).
    pub rule_stamp: &'static str,
    /// The same without a date.
    pub rule_stamp_no_date: &'static str,
    /// Template: label of the source (`{}` = address and date).
    pub rule_source: &'static str,
    /// Status bar: the many-signals mode in a contest that forbids multi-channel decoders.
    pub rule_multi_warn: &'static str,
    /// Title of the exchange card.
    pub card_exchange: &'static str,
    /// Caption of the callsign field of the exchange card.
    pub card_call: &'static str,
    /// Caption of the report field.
    pub card_rst: &'static str,
    /// Caption of the zone field.
    pub card_zone: &'static str,
    /// Caption of the serial number field.
    pub card_serial: &'static str,
    /// Caption of any other field.
    pub card_field: &'static str,
    /// Caption of the power field.
    pub card_power: &'static str,
    /// Caption of the second field of a two-field exchange (the state or province of CQ WW RTTY).
    pub card_state: &'static str,
    /// The exchange card before the first exchange.
    pub card_exchange_none: &'static str,
    /// Hint beside the exchange card while the own callsign is empty (the card is then the CQ station's).
    pub card_exchange_call_hint: &'static str,
    /// The button of the exchange card that swaps the run station and the caller (T38.19).
    pub card_swap: &'static str,
    pub card_swap_tip: &'static str,
    pub card_swapped: &'static str,
    /// The mark of the exchange card with a value that only the first reading has.
    pub card_first: &'static str,
    /// Tooltip of that mark.
    pub card_first_tip: &'static str,
    /// Tooltip of the caller's number that was read in one transmission only (T67.45).
    pub card_by_ear: &'static str,
    /// What the tooltip of a callsign on the exchange card says first when it is one of the list: what the card has read itself.
    pub card_from_list: &'static str,
    /// The same in the message of the status bar that such a callsign was copied (`{}` is what the card has read).
    pub copied_from_list: &'static str,
    /// Heading of the previous exchanges.
    pub card_previous: &'static str,
    /// Tooltip of a card field (click copies).
    pub card_copy_tip: &'static str,
    /// Tooltip of the zone warning mark.
    pub card_zone_warn: &'static str,
    /// Title of the DX card.
    pub card_dx: &'static str,
    /// Label of the DX callsign field.
    pub card_dx_call: &'static str,
    /// Template of the listening line (`{}` = direction, age).
    pub card_dx_listens: &'static str,
    /// The listening line when nothing is known.
    pub card_dx_listens_none: &'static str,
    /// Template of the rate line (`{}` = stations per minute).
    pub card_dx_rate: &'static str,
    /// Heading of the list of stations worked.
    pub card_dx_worked: &'static str,
    /// Dot text: the DX station has just called or ended a QSO.
    pub card_dx_free: &'static str,
    /// In the place of "call now" while several signals are read and no DX callsign is typed: without it nobody knows which of them it is.
    pub card_dx_enter: &'static str,
    /// Template of the suggestion (`{}` = callsign).
    pub card_dx_suggest: &'static str,
    /// Button of the suggestion.
    pub card_dx_suggest_btn: &'static str,
    /// Tooltip of the DX card: what it does not know.
    pub card_dx_tip: &'static str,
    /// Template: seconds ago.
    pub ago_s: &'static str,
    /// Template: minutes ago.
    pub ago_min: &'static str,
    /// Title of the QSO notes card.
    pub card_notes: &'static str,
    /// Tooltip of the notes card.
    pub card_notes_tip: &'static str,
    /// Captions of the nine note fields, in the order of the card.
    pub note_labels: [&'static str; 9],
    /// Button: copy the note as one line.
    pub notes_copy: &'static str,
    /// Button: start a new QSO.
    pub notes_new: &'static str,
    /// Heading of the finished notes.
    pub notes_history: &'static str,
    /// Tooltip of an edited field.
    pub notes_edited_tip: &'static str,
    /// Label of the sender of the operator's own paragraphs.
    pub sender_me: &'static str,
    /// Template: the recording was interrupted (`{}` = file).
    pub rec_interrupted: &'static str,
    /// Template: zone does not fit the country (zone, callsign, zones).
    pub zone_mismatch: &'static str,
    /// Template: the contest is not in the catalogue (`{}` = id).
    pub note_no_contest: &'static str,
    /// Template: the catalogue cannot be read (`{}` = error).
    pub note_catalogue: &'static str,
    /// Template: exchange list file missing (`{}` = path).
    pub note_list_missing: &'static str,
    /// Template: exchange list unusable (`{}` = error).
    pub note_list_error: &'static str,
    /// Template: not a callsign (`{}` = text).
    pub note_bad_dx_call: &'static str,
    /// The catalogue file is missing.
    pub catalogue_missing: &'static str,
    /// Template: TNC port cannot be opened (port, error).
    pub tnc_open_error: &'static str,
    /// Template: TNC port write failed (port, error).
    pub tnc_write_error: &'static str,
    /// Template: TNC port does not answer, the other side is probably not open (`{}` = port).
    pub tnc_not_answering: &'static str,
    /// Template: an earlier connection of the program still holds the TNC port (`{}` = port).
    pub tnc_previous_busy: &'static str,
    /// Exchange choice: zone.
    pub exch_zone: &'static str,
    /// Exchange choice: serial number.
    pub exch_serial: &'static str,
    /// Exchange choice: list from a file.
    pub exch_list: &'static str,
    /// Exchange choice: any field.
    pub exch_any: &'static str,
    /// Decoder choice: classic.
    pub dec_classic: &'static str,
    /// Decoder choice: small neural model.
    pub dec_small: &'static str,
    /// Label of the language choice.
    pub language_label: &'static str,
    /// Input device: the system default.
    pub device_default: &'static str,
    /// Button: rescan devices and models.
    pub refresh: &'static str,
    /// Button: start capture.
    pub start: &'static str,
    /// Button: stop capture.
    pub stop: &'static str,
    /// Button: start recording.
    pub record: &'static str,
    /// Button text while recording (followed by the time).
    pub recording: &'static str,
    /// Checkbox: context.
    pub context: &'static str,
    /// Tooltip of the context checkbox.
    pub context_tip: &'static str,
    /// Tooltip when context needs the neural decoder.
    pub context_needs_neural: &'static str,
    /// Checkbox: revise the text as it goes (M48, T48.5).
    pub context_rolling: &'static str,
    /// Tooltip of that checkbox.
    pub context_rolling_tip: &'static str,
    /// Reason when it is greyed out because the area is a contest or DX one.
    pub context_rolling_general_only: &'static str,
    /// Reason when it is greyed out because the person switched the context off.
    pub context_rolling_needs_context: &'static str,
    /// Reason when the context is switched on but not in force (not the neural decoder, no language model file).
    pub context_rolling_inactive: &'static str,
    /// Reason when it is greyed out because an IQ file is being decoded.
    pub context_rolling_iq: &'static str,
    /// It does nothing in the band mode of the SDR (T67.19).
    pub context_rolling_band: &'static str,
    /// The standing line under the switch while it is in force: the dimmed end of the text may still change.
    pub context_rolling_hint: &'static str,
    /// Under the language model weight and the bonus for a known callsign, and in their tooltips, while "revise as it goes" is in
    /// force: both are fixed (T48.10, T48.13); the greyed fields show the values in force.
    pub context_rolling_fixed: &'static str,
    /// Template under the switch: the ragchew language model is missing (`{}` = folder and file name); the standard one is used.
    pub context_rolling_no_lm: &'static str,
    /// Template under the switch: the word list is missing (`{}` = folder and file name); no word bonus.
    pub context_rolling_no_words: &'static str,
    /// Label of the switch of the second opinion (T67.7).
    pub second_opinion: &'static str,
    /// Tooltip of that switch.
    pub second_opinion_tip: &'static str,
    /// Under the greyed out switches of what is for CW with the neural decoder only: the second opinion (RTTY, or the classic decoder) and
    /// "revise as it goes" (RTTY).
    pub second_opinion_cw: &'static str,
    /// The one line under the switches of the Context tab while the receiver is RTTY (T67.33a).
    pub context_rtty: &'static str,
    /// Under the switch while the option is in force: what waits for the second opinion, what starts with the first reading and what keeps it.
    pub second_opinion_hint: &'static str,
    /// Template under the switch: the character model of the second opinion is missing (`{}` = folder and file name).
    pub second_opinion_no_lm: &'static str,
    /// Label of the switch "Wait longer, correct better" (T74.1b).
    pub later_sound: &'static str,
    /// Tooltip of that switch, and the line under it while it is on and in force.
    pub later_sound_tip: &'static str,
    /// Under that switch, greyed out: the window decodes every signal.
    pub later_sound_single: &'static str,
    /// Under that switch, greyed out: "Revise as it goes" or the second opinion is off.
    pub later_sound_needs: &'static str,
    /// Under the switch of the second opinion while the band mode runs with the setting of its start.
    pub second_opinion_band: &'static str,
    /// Under the list of contests and in the strip of the band mode: the band runs with the area and the contest of its start.
    pub band_profile_old: &'static str,
    /// In the same places: an RTTY contest is chosen and the band mode reads CW only.
    pub band_rtty_contest: &'static str,
    /// In the same places: the settings of v0.0.7 had "Also decode RTTY" on, which is gone, and the band mode reads CW.
    pub band_no_both: &'static str,
    /// Under the switch of the second opinion (and in its tooltip) in the band mode, which has no callsign list, no notes and no N1MM.
    pub second_opinion_band_hint: &'static str,
    /// Template: the language model file is missing (`{}` = path).
    pub context_missing_file: &'static str,
    /// Label of the TNC port field.
    pub tnc_port: &'static str,
    /// Hint of the TNC port field.
    pub tnc_hint: &'static str,
    /// Tooltip of the TNC port field.
    pub tnc_tip: &'static str,
    pub tut_title: &'static str,
    pub tut_call_head: &'static str,
    pub tut_call_text: &'static str,
    pub tut_audio_head: &'static str,
    pub tut_audio_text: &'static str,
    pub tut_check: &'static str,
    pub tut_check_stop: &'static str,
    pub tut_check_help: &'static str,
    pub tut_mode_head: &'static str,
    pub tut_mode_text: &'static str,
    pub tut_where: &'static str,
    pub tut_areas_head: &'static str,
    pub tut_areas_text: &'static str,
    pub tut_area_ragchew: &'static str,
    pub tut_area_contest: &'static str,
    pub tut_area_dx: &'static str,
    pub tut_marks_head: &'static str,
    pub tut_marks_text: &'static str,
    pub tut_marks_example: &'static str,
    pub tut_marks_grey: &'static str,
    pub tut_marks_q: &'static str,
    pub tut_marks_orange: &'static str,
    pub tut_marks_noise: &'static str,
    pub tut_marks_purple: &'static str,
    pub tut_next: &'static str,
    pub tut_back: &'static str,
    pub tut_done: &'static str,
    pub tut_skip: &'static str,
    pub tut_skip_tip: &'static str,
    pub tut_show_again: &'static str,
    pub about_line: &'static str,
    pub tnc_ports_none: &'static str,
    pub tnc_ports_failed: &'static str,
    /// Tooltip when the TNC port is unavailable (many signals).
    pub tnc_single_only: &'static str,
    /// Tooltip of the open-port dot.
    pub port_open: &'static str,
    /// Template: model directory missing (`{}` models dir, `{}` name).
    pub model_dir_missing: &'static str,
    /// Template, status bar: chosen model missing (`{}` = name).
    pub model_missing: &'static str,
    /// Name of the hand-made contest entry.
    pub custom: &'static str,
    /// Label of the list of contests in the Context tab.
    pub contest_label: &'static str,
    /// Suffix of an unverified contest (after the name).
    pub unverified: &'static str,
    /// Template: contest missing from the catalogue (`{}` = id).
    pub not_in_catalogue: &'static str,
    /// Template: tooltip with the catalogue error (`{}` = error).
    pub catalogue_error: &'static str,
    /// Hint of the exchange list file field.
    pub list_file_hint: &'static str,
    /// Hint of the DX callsign field.
    pub dx_call_hint: &'static str,
    /// Template: profile reminder (`{}` = profile name).
    pub profile_reminder: &'static str,
    /// Template: the settings file was unreadable (`{}` backup note; the error itself is the hover text).
    pub settings_unreadable: &'static str,
    /// The settings file can be neither read nor set aside: nothing is saved.
    pub settings_held: &'static str,
    /// Backup note appended to the above.
    pub settings_backup_note: &'static str,
    /// Template: saving settings failed (`{}` = error).
    pub settings_save_error: &'static str,
    /// Template, status bar: stream time (`{}` = seconds).
    pub time: &'static str,
    /// Template, status bar: sound lost at the input (`{}` = seconds).
    pub overruns: &'static str,
    /// Its tooltip while the second opinion is in force: what the operator can switch off.
    pub overruns_tip: &'static str,
    /// Button: clear the text.
    pub clear: &'static str,
    /// Label of the uncertain threshold.
    pub uncertain_lt: &'static str,
    /// Tooltip of the uncertain threshold.
    pub uncertain_tip: &'static str,
    /// Checkbox: show `?` below the unreadable threshold.
    pub unreadable_for: &'static str,
    /// Tooltip of the unreadable threshold.
    pub unreadable_tip: &'static str,
    /// Callsign panel: the context is off, so no marks.
    pub marks_off_context: &'static str,
    /// Callsign panel: no language model file, so no marks.
    pub marks_off_lm: &'static str,
    /// Callsign panel: classic decoder, so no marks.
    pub marks_off_classic: &'static str,
    /// Callsign panel: book not found (`{}` = configured path).
    pub marks_off_book: &'static str,
    /// Callsign panel: book unreadable (`{}` = file, reason).
    pub marks_off_book_unreadable: &'static str,
    /// Settings: checkbox of the QSO notes card.
    pub show_qso_notes: &'static str,
    /// Its tooltip.
    pub show_qso_notes_tip: &'static str,
    /// Top bar and status bar: one-signal mode.
    pub mode_single: &'static str,
    /// Top bar and status bar: every-signal mode.
    pub mode_multi: &'static str,
    /// Tooltip of the mode switch.
    pub mode_tip: &'static str,
    /// Status bar template of the mode (`{}` = its name).
    pub status_mode: &'static str,
    /// Always-on-top switch of the window (and the mark in the bar).
    pub on_top_label: &'static str,
    /// Tooltip of the switch in the full window.
    pub on_top_tip: &'static str,
    /// Tooltip of the mark in the bar.
    pub on_top_bar_tip: &'static str,
    /// Header of the callsign panel.
    pub calls_header: &'static str,
    /// The list of callsigns while the second opinion has not judged those of the first reading.
    pub calls_wait: &'static str,
    /// Placeholder of an empty list.
    pub none: &'static str,
    /// Template: tooltip line with book matches (`{}` = list).
    pub call_matches: &'static str,
    /// Table column: frequency.
    pub col_hz: &'static str,
    /// Table column: speed.
    pub col_wpm: &'static str,
    /// Table column: text.
    pub col_text: &'static str,
    /// Tooltip prefix of a revised fragment in the table.
    pub revised_fragment: &'static str,
    /// Window title of the settings.
    pub settings_title: &'static str,
    /// Tooltip of the close button of the settings.
    pub settings_close: &'static str,
    /// Tooltip of the gear button (shortcuts follow).
    pub settings_tip: &'static str,
    /// Line of the shortcut list (keys and what they do).
    pub sc_start_stop: &'static str,
    /// Line of the shortcut list (keys and what they do).
    pub sc_about: &'static str,
    /// Line of the shortcut list (keys and what they do).
    pub sc_clear: &'static str,
    /// Line of the shortcut list (keys and what they do).
    pub sc_settings: &'static str,
    /// Line of the shortcut list (keys and what they do).
    pub sc_area: &'static str,
    /// Shortcut list: the delay of Learn on Air.
    pub sc_learn_lag: &'static str,
    /// Shortcut list: show all text in Learn on Air.
    pub sc_learn_show: &'static str,
    /// Line of the shortcut list (keys and what they do).
    pub sc_bar: &'static str,
    /// Line of the shortcut list (keys and what they do).
    pub sc_mode: &'static str,
    /// Line of the shortcut list (keys and what they do).
    pub sc_rtty: &'static str,
    /// Line of the shortcut list (keys and what they do).
    pub sc_on_top: &'static str,
    /// Line of the shortcut list (keys and what they do).
    pub sc_mark: &'static str,
    /// Line of the shortcut list (keys and what they do).
    pub sc_mark_text: &'static str,
    /// Line of the shortcut list (keys and what they do).
    pub sc_tune: &'static str,
    /// Line of the shortcut list (keys and what they do).
    pub sc_tune_big: &'static str,
    /// Line of the shortcut list (keys and what they do).
    pub sc_end: &'static str,
    /// The line of the shortcut list for the SDR dial (PgUp/PgDn).
    pub sc_sdr_dial: &'static str,
    /// Line of the shortcut list (keys and what they do).
    pub sc_text_size: &'static str,
    pub sc_wf_speed: &'static str,
    pub sc_wf_zoom: &'static str,
    /// The key that stops the waterfall (FUNC8.5).
    pub sc_wf_stop: &'static str,
    pub sc_wf_step: &'static str,
    pub sc_wf_move: &'static str,
    pub sc_wf_back: &'static str,
    /// Settings tab.
    pub tab_audio: &'static str,
    /// Settings tab.
    pub tab_decoder: &'static str,
    /// Settings tab.
    pub tab_context: &'static str,
    /// Settings tab.
    pub tab_text: &'static str,
    /// Settings tab.
    pub tab_n1mm: &'static str,
    pub tab_rig: &'static str,
    pub rig_source: &'static str,
    pub rig_source_off: &'static str,
    pub rig_source_manual: &'static str,
    pub rig_source_rigctld: &'static str,
    pub rig_source_flrig: &'static str,
    pub rig_addr: &'static str,
    pub rig_addr_tip: &'static str,
    pub rig_addr_remote: &'static str,
    pub rig_manual: &'static str,
    pub rig_display: &'static str,
    pub rig_display_signal: &'static str,
    pub rig_display_carrier: &'static str,
    pub rig_pitch: &'static str,
    pub rig_tune: &'static str,
    pub rig_tune_tip: &'static str,
    pub rig_axis_rf: &'static str,
    pub rig_status_qrg: &'static str,
    pub rig_status_stale: &'static str,
    pub rig_status_tx: &'static str,
    pub rig_status_error: &'static str,
    pub menu_tune_radio: &'static str,
    pub menu_tune_sdr: &'static str,
    pub rig_tuning: &'static str,
    pub rig_refuse_off: &'static str,
    pub rig_refuse_source: &'static str,
    pub rig_refuse_stale: &'static str,
    pub rig_refuse_tx: &'static str,
    pub rig_refuse_ptt: &'static str,
    pub rig_refuse_range: &'static str,
    /// The line of the shortcut list for the key that tunes the radio to the next station (FUNC2.7).
    pub sc_tune_next: &'static str,
    /// The line of the shortcut list for the key that takes the radio back (FUNC2.13).
    pub sc_tune_back: &'static str,
    /// Note: the radio has no place to come back to.
    pub rig_refuse_home: &'static str,
    /// Note: that place is on another band.
    pub rig_refuse_home_band: &'static str,
    /// Note: that place is not on the screen.
    pub rig_refuse_home_hidden: &'static str,
    /// Note: there is no station to tune to.
    pub rig_refuse_target: &'static str,
    /// Refusal: the station is not heard now, or the dial has moved away from it.
    pub rig_refuse_heard: &'static str,
    /// Refusal: the queue is not on the screen.
    pub rig_refuse_hidden: &'static str,
    /// Refusal: a file is played.
    pub rig_refuse_file: &'static str,
    /// Refusal: the next station has just changed.
    pub rig_refuse_changed: &'static str,
    /// The source of the frequency: N1MM (FUNC2.3).
    pub rig_source_n1mm: &'static str,
    /// A tuning through N1MM that was not confirmed.
    pub rig_tune_n1mm: &'static str,
    /// Refusal: N1MM has no link to the radio.
    pub rig_refuse_n1mm_radio: &'static str,
    /// Another radio became the active one of N1MM while a tuning waited.
    pub rig_n1mm_changed: &'static str,
    /// Under the switch of the tuning, with N1MM as the source: what the program cannot know, and where the keys work.
    pub rig_tune_n1mm_note: &'static str,
    /// The switch of the data from N1MM.
    pub n1mm_enable: &'static str,
    /// Its tip.
    pub n1mm_tip: &'static str,
    /// The label of the port.
    pub n1mm_port: &'static str,
    /// What to set in N1MM. One place: the port.
    pub n1mm_howto: &'static str,
    /// What N1MM does not report.
    pub n1mm_key_note: &'static str,
    /// Nothing has come from N1MM lately. One place: the port.
    pub n1mm_waiting: &'static str,
    /// Packets come, but none of them says the frequency.
    pub n1mm_no_radio: &'static str,
    /// Every packet is refused. One place: how many.
    pub n1mm_unreadable: &'static str,
    /// What to do about a taken port.
    pub n1mm_busy_help: &'static str,
    /// The button that takes the frequency from N1MM.
    pub n1mm_use: &'static str,
    /// Packets come. Two places: read, refused.
    pub n1mm_ok: &'static str,
    /// The port is taken. One place: the port.
    pub n1mm_busy: &'static str,
    /// The port cannot be opened. Two places: the port, the reason.
    pub n1mm_failed: &'static str,
    /// Set my callsign and the contest from N1MM
    pub n1mm_follow: &'static str,
    /// Only when N1MM reports a new value; what you change here later stays. The contest is known after the first logged contact.
    pub n1mm_follow_tip: &'static str,
    /// Close the exchange card when the contact is logged
    pub n1mm_close: &'static str,
    /// Off: the station is only marked B4 (worked before).
    pub n1mm_close_tip: &'static str,
    /// N1MM has no link to the radio: the frequency is the one typed in N1MM.
    pub n1mm_no_rig: &'static str,
    /// N1MM log: {}, contacts since the program started: {}
    pub n1mm_log: &'static str,
    /// Worked on this band at {} UTC (N1MM log)
    pub worked_tip: &'static str,
    /// Beside the callsign of a contact in the log: the second opinion reads {} instead (T67.22).
    pub logged_second: &'static str,
    /// The log has {}, the second opinion reads {}.
    pub logged_second_tip: &'static str,
    /// The next stations: every station read was worked already.
    pub next_worked: &'static str,
    /// The contest of the log of N1MM is not in the catalogue.
    pub n1mm_contest_unknown: &'static str,
    /// The check after a tuning (FUNC2.8): it is the station. One place: its callsign.
    pub check_target: &'static str,
    /// Another station is there. Places: its callsign, the one expected.
    pub check_other: &'static str,
    /// Nobody is read there. One place: the callsign expected.
    pub check_silence: &'static str,
    /// There is text without evidence. One place: the callsign expected.
    pub check_unknown: &'static str,
    /// Note: the station is outside the amateur bands.
    pub rig_refuse_band: &'static str,
    /// Note: the station is on another band than the radio.
    pub rig_refuse_other_band: &'static str,
    /// Note: the radio was tuned less than a second ago.
    pub rig_refuse_soon: &'static str,
    pub rig_tune_failed: &'static str,
    /// Spots for the logger (T41.4c): spots_title.
    pub spots_title: &'static str,
    /// Spots for the logger (T41.4c): spots_enable.
    pub spots_enable: &'static str,
    /// Spots for the logger (T41.4c): spots_tip.
    pub spots_tip: &'static str,
    /// Spots for the logger (T41.4c): spots_port.
    pub spots_port: &'static str,
    /// Spots for the logger (T41.4c): spots_port_tip.
    pub spots_port_tip: &'static str,
    /// Spots for the logger (T41.4c): spots_provisional.
    pub spots_provisional: &'static str,
    /// Spots for the logger (T41.4c): spots_category.
    pub spots_category: &'static str,
    /// Spots for the logger (T41.4c): spots_no_call.
    pub spots_no_call: &'static str,
    /// Spots for the logger (T41.4c): spots_no_qrg.
    pub spots_no_qrg: &'static str,
    /// Spots for the logger (T41.4c): spots_bar.
    pub spots_bar: &'static str,
    /// Spots for the logger (T41.4c): spots_busy.
    pub spots_busy: &'static str,
    /// Spots for the logger (T41.7e): spots_wait_live.
    pub spots_wait_live: &'static str,
    /// Spots for the logger: the Demo of the SDR is received, whose stations give no spots (T67.33b).
    pub spots_demo: &'static str,
    /// Spots for the logger (T41.7e): spots_bar_short.
    pub spots_bar_short: &'static str,
    /// Spots for the logger (T41.7e): spots_bar_wait.
    pub spots_bar_wait: &'static str,
    /// The short state of the spots in the status bar while the Demo of the SDR is received (T67.33b).
    pub spots_bar_demo: &'static str,
    /// Spots for the logger (T41.4d): spots_busy_help.
    pub spots_busy_help: &'static str,
    /// Spots for the logger (T41.4d): spots_failed.
    pub spots_failed: &'static str,
    /// Spots for the logger (T41.4d): spots_howto.
    pub spots_howto: &'static str,
    /// Label of the input device.
    pub input_device: &'static str,
    /// Label of the WAV file field.
    pub wav_file: &'static str,
    /// Help under the WAV field.
    pub drop_hint: &'static str,
    /// Mode button: radioteletype receiver.
    pub mode_rtty: &'static str,
    /// Heading of the RTTY decoder settings.
    pub rtty_heading: &'static str,
    /// Label of the tone shift.
    pub rtty_shift: &'static str,
    /// Label of the symbol rate.
    pub rtty_baud: &'static str,
    /// Checkbox: swap mark and space.
    pub rtty_reverse: &'static str,
    /// Checkbox: unshift on space.
    pub rtty_usos: &'static str,
    /// Tooltip of USOS.
    pub rtty_usos_tip: &'static str,
    /// The switch of the context after an RTTY transmission (T69.2).
    pub rtty_context: &'static str,
    /// Its tooltip.
    pub rtty_context_tip: &'static str,
    /// Status bar: RTTY symbol rate, `{}` is the number.
    pub status_rtty_baud: &'static str,
    /// Checkbox: automatic frequency control.
    pub afc: &'static str,
    /// Label of the capture range.
    pub capture_range: &'static str,
    /// Label of the decoder for many signals.
    pub decoder_multi_label: &'static str,
    /// Label of the channel limit.
    pub max_channels: &'static str,
    /// Label of the models directory.
    pub models_dir: &'static str,
    /// Heading of the context paths.
    pub context_files: &'static str,
    /// Label.
    pub lm_path: &'static str,
    /// Label.
    pub scp_path: &'static str,
    /// Line under the callsign database (T67.68): the callsigns of ordinary traffic, how many and from which days.
    pub active_calls: &'static str,
    /// The same while the list is only for the decoder of one station (`cw_engine::ACTIVE_CALLS_FOR_MANY`).
    pub active_calls_one: &'static str,
    /// The same when their file cannot be used.
    pub active_calls_bad: &'static str,
    /// Label.
    pub cty_path: &'static str,
    /// Label.
    pub lm_weight: &'static str,
    /// Label.
    pub call_bonus: &'static str,
    /// Label.
    pub text_size: &'static str,
    /// Label.
    pub theme_label: &'static str,
    /// Theme name.
    pub theme_dark: &'static str,
    /// Theme name.
    pub theme_light: &'static str,
    /// Theme name.
    pub theme_system: &'static str,
    /// Line between texts of two receivers (CW, RTTY): receiver and UTC time.
    pub rx_divider: &'static str,
    /// Label of a second value heard for a field of the exchange (`{}` is the value).
    pub card_alt: &'static str,
    /// Status-bar text when the callsign book is the reason there are no marks.
    pub marks_off_book_status: &'static str,
    /// The note under the Context tab when the book is missing; the path is in the tooltip.
    pub marks_off_book_short: &'static str,
    /// The same when the book cannot be read.
    pub marks_off_book_unreadable_short: &'static str,
    /// Under the input device and channel while the decoder runs (they are read at the start).
    pub input_locked_hint: &'static str,
    /// Checkbox: the time in front of each paragraph of the text.
    pub text_time_label: &'static str,
    /// The small tag next to the many-signals button in the Contest area.
    pub assisted_tag: &'static str,
    /// Label of the brightness slider of the waterfall picture.
    pub wf_brightness_label: &'static str,
    /// Tooltip of that slider.
    pub wf_brightness_tip: &'static str,
    /// Label of the automatic-level switch of the waterfall.
    pub wf_auto_label: &'static str,
    /// Tooltip of that switch.
    pub wf_auto_tip: &'static str,
    /// Label of the waterfall direction choice.
    pub wf_orient_label: &'static str,
    /// Choice: time runs down the picture.
    pub wf_orient_vertical: &'static str,
    /// Choice: time runs to the right, frequency down.
    pub wf_orient_horizontal: &'static str,
    /// Heading of the shortcuts list.
    pub shortcuts_heading: &'static str,
    /// TNC state.
    pub tnc_state_closed: &'static str,
    /// TNC state.
    pub tnc_state_off: &'static str,
    /// State next to the port field: open (`{}` = port).
    pub tnc_state_connected: &'static str,
    /// State: the operator disconnected.
    pub tnc_state_disconnected: &'static str,
    /// State: a failure (`{}` = message).
    pub tnc_state_error: &'static str,
    /// Button that opens the port.
    pub tnc_connect: &'static str,
    /// Button that closes the port.
    pub tnc_disconnect: &'static str,
    /// Tooltip of the two buttons.
    pub tnc_button_tip: &'static str,
    /// Short description of the N1MM link (three sentences).
    pub tnc_help: &'static str,
    /// What N1MM gets while the second opinion is on, under the help of the TNC port.
    pub tnc_second: &'static str,
    /// Template, status bar: the input (`{}` name, `{}` rate).
    pub input_label: &'static str,
    /// Status bar: the source is a file.
    pub input_file: &'static str,
    /// Template, status bar (`{}` = model).
    pub model_label: &'static str,
    /// Status bar: classic decoder.
    pub model_classic: &'static str,
    /// Template, status bar (`{}` = port).
    pub tnc_status: &'static str,
    /// Prefix of an interface error.
    pub interface_error: &'static str,
    /// Prefix of an engine error.
    pub engine_error: &'static str,
    /// Banner: the decoder stopped because its model failed.
    pub decoder_failed_note: &'static str,
    /// The same in the place of the state.
    pub state_decoder_failed: &'static str,
    /// Banner: the output of the alarm was lost.
    pub sound_lost_note: &'static str,
    /// Placeholder of the speed.
    pub no_wpm: &'static str,
    /// Unit of the speed.
    pub wpm_unit: &'static str,
    /// Tooltip of the profile label.
    pub profile_tip: &'static str,
    /// Banner: exact hit.
    pub alert_exact: &'static str,
    /// Banner: near hit.
    pub alert_near: &'static str,
    /// Banner: partial hit.
    pub alert_partial: &'static str,
    /// Banner button.
    pub alert_dismiss: &'static str,
    /// Button of the banner of an alarm of the second opinion: shows its place in the text.
    pub alert_show: &'static str,
    /// Template: banner line (`{}` heard, `{}` time, `{}` Hz).
    pub alert_line: &'static str,
    /// Template: received text in the quotation marks of the language (the Radar).
    pub quoted: &'static str,
    /// Header of the alarm history.
    pub alerts_header: &'static str,
    /// Tooltip of an alarm history row.
    pub alert_hist_tip: &'static str,
    /// Settings tab.
    pub tab_mycall: &'static str,
    /// Name of the session tab.
    pub tab_session: &'static str,
    /// Checkbox: write the session log.
    pub session_log_label: &'static str,
    /// Tooltip of the session log checkbox.
    pub session_log_tip: &'static str,
    /// Checkbox: record the audio of the session.
    pub session_audio_label: &'static str,
    /// Help under the audio checkbox.
    pub session_audio_help: &'static str,
    /// Label of the session folder.
    pub session_dir_label: &'static str,
    /// Hint of the session folder.
    pub session_dir_hint: &'static str,
    /// Label of the keep-days field.
    pub session_keep_label: &'static str,
    /// Help of the keep-days field.
    pub session_keep_help: &'static str,
    /// Help: what a session holds and that it is private.
    pub session_help: &'static str,
    /// Status bar: the place was marked.
    pub marked: &'static str,
    /// Status bar: marked, but no session log is written.
    pub marked_no_log: &'static str,
    /// Title of the window for the real text of a bad place.
    pub mark_title: &'static str,
    /// Label in that window.
    pub mark_prompt: &'static str,
    /// Button in that window.
    pub mark_ok: &'static str,
    /// Tooltip of the margin mark of a marked transmission.
    pub mark_margin_tip: &'static str,
    /// The line of a mark in the copy of the text (`{}` is its time), as the page's line in the text.
    pub mark_line: &'static str,
    /// Button under the text: marks the last 15 s as decoded wrongly (T59.4).
    pub mark_btn: &'static str,
    /// Tooltip of that button (the shortcuts and the long press).
    pub mark_btn_tip: &'static str,
    /// Tooltip of "Copy all" while there is no text (T59.5).
    pub no_text_yet: &'static str,
    /// Label.
    pub my_call_label: &'static str,
    /// Top bar: invitation shown while no callsign is set.
    pub my_call_invite: &'static str,
    /// Tooltip of the callsign in the bar.
    pub my_call_tip: &'static str,
    /// Hint.
    pub my_call_hint: &'static str,
    /// Help under the field.
    pub my_call_help: &'static str,
    /// Message for an invalid callsign.
    pub my_call_invalid: &'static str,
    /// Checkbox.
    pub alert_near_label: &'static str,
    /// Checkbox.
    pub alert_partial_label: &'static str,
    /// Checkbox.
    pub alert_attention_label: &'static str,
    /// Checkbox.
    pub alert_sound_label: &'static str,
    /// Label.
    pub alert_volume_label: &'static str,
    /// Label.
    pub alert_device_label: &'static str,
    /// Button.
    pub alert_test: &'static str,
    /// Help.
    pub alert_sound_help: &'static str,
    /// Prefix of the sound error in the status bar.
    pub sound_error: &'static str,
    /// Template: channel label on the waterfall (`{}` Hz, `{}` WPM).
    pub channel_label: &'static str,
    /// Tooltip of the waterfall while many signals are decoded.
    pub click_listen_tip: &'static str,
    /// Context menu entry.
    pub menu_listen: &'static str,
    /// Context menu entry.
    pub menu_copy_freq: &'static str,
    pub menu_zoom_here: &'static str,
    /// Tooltip of the level meter.
    pub meter_tip: &'static str,
    /// Warning of the level meter.
    pub overload: &'static str,
    /// Label.
    pub wf_range_label: &'static str,
    /// Tooltip of the contrast: with Auto on it is only an offset (T39.15).
    pub wf_range_tip: &'static str,
    /// Placeholder of the bar when nothing was decoded.
    pub no_text: &'static str,
    /// Tooltip of the button that leaves the bar.
    pub compact_back_tip: &'static str,
    /// Tooltip of the bar button.
    pub compact_tip: &'static str,
    /// Top bar button: switch to the always-on-top bar.
    pub compact_btn: &'static str,
    /// Bar button: back to the full window.
    pub compact_back_btn: &'static str,
    /// Work area.
    pub ws_ragchew: &'static str,
    /// Work area.
    pub ws_contest: &'static str,
    /// Work area.
    pub ws_dx: &'static str,
    /// Work area (short name on the button).
    pub ws_learn: &'static str,
    /// Work area: the full name of Learn on Air.
    pub ws_learn_name: &'static str,
    /// Learn on Air: the delay counts characters.
    pub learn_unit_chars: &'static str,
    /// Learn on Air: the delay counts words.
    pub learn_unit_words: &'static str,
    /// Learn on Air (T49.9): the blind mode (the text is hidden until "Show all").
    pub learn_unit_blind: &'static str,
    /// Learn on Air (T49.9): tooltip of the blind mode.
    pub learn_unit_blind_tip: &'static str,
    /// Learn on Air: the slider of the delay.
    pub learn_lag: &'static str,
    /// Learn on Air: button that reveals all text now.
    pub learn_show_all: &'static str,
    /// Learn on Air: the switch of the mask.
    pub learn_mask: &'static str,
    /// Learn on Air (T49.6): the checkbox of the dots-and-dashes bar.
    pub learn_keybar: &'static str,
    /// Learn on Air (T49.6): tooltip of the bar and its checkbox.
    pub learn_keybar_tip: &'static str,
    /// Learn on Air (T49.8): title of the "Stations" card.
    pub stations_title: &'static str,
    /// Learn on Air: tooltip of the "Stations" card (only frequency, speed and strength; click picks the station).
    pub stations_tip: &'static str,
    /// Learn on Air: caption of the choice of the level of skill.
    pub stations_level: &'static str,
    /// Learn on Air: level of skill, beginner (10 WPM).
    pub stations_level_beginner: &'static str,
    /// Learn on Air: level of skill, intermediate (18 WPM).
    pub stations_level_intermediate: &'static str,
    /// Learn on Air: level of skill, advanced (28 WPM).
    pub stations_level_advanced: &'static str,
    /// Learn on Air: tooltip of the level and of the two corrections.
    pub stations_levels_tip: &'static str,
    /// Learn on Air: caption of the maximum speed (WPM) of the skill.
    pub stations_max_wpm: &'static str,
    /// Learn on Air: caption of the minimum signal strength (dB) of the skill.
    pub stations_min_snr: &'static str,
    /// Learn on Air: the word of the green light (the second carrier besides the colour).
    pub stations_ok: &'static str,
    /// Learn on Air: the word of the yellow light.
    pub stations_borderline: &'static str,
    /// Learn on Air: the word of the red light.
    pub stations_hard: &'static str,
    /// Learn on Air: the reason of a speed that is too high ("{} WPM at a limit of {}").
    pub stations_why_tempo: &'static str,
    /// Learn on Air: the reason of a signal that is too weak ("strength {} dB at a threshold of {} dB").
    pub stations_why_strength: &'static str,
    /// Learn on Air: the reason of a green light.
    pub stations_why_ok: &'static str,
    pub stations_reach_ok: &'static str,
    pub stations_reach_fast: &'static str,
    pub stations_reach_weak: &'static str,
    pub stations_reach_both: &'static str,
    /// Learn on Air: the reason of a grey light (no reading yet).
    pub stations_why_unknown: &'static str,
    /// Learn on Air: the card has no station.
    pub stations_none: &'static str,
    pub radar_title: &'static str,
    pub radar_tip: &'static str,
    pub radar_collapse: &'static str,
    pub radar_expand: &'static str,
    /// The tooltip and the name of the fold button of the exchange card while it is open (review T66.12).
    pub exchange_collapse: &'static str,
    /// The same while the card is folded.
    pub exchange_expand: &'static str,
    pub radar_summary: &'static str,
    /// The name of the map of the Radar for a screen reader, with its keys (T66.11).
    pub radar_map_label: &'static str,
    /// The name of the list of the waterfall labels for a screen reader (T66.11).
    pub wf_labels_sr: &'static str,
    pub radar_live: &'static str,
    pub radar_recent: &'static str,
    pub radar_old: &'static str,
    pub radar_stopped: &'static str,
    pub radar_closed: &'static str,
    pub radar_phase_cq: &'static str,
    pub radar_phase_exchange: &'static str,
    pub radar_phase_repeat: &'static str,
    pub radar_phase_closing: &'static str,
    pub radar_phase_none: &'static str,
    pub radar_fact: &'static str,
    pub radar_guess: &'static str,
    pub radar_src_words: &'static str,
    pub radar_src_automaton: &'static str,
    pub radar_src_station: &'static str,
    pub radar_ongoing: &'static str,
    pub radar_call_unsure: &'static str,
    pub radar_doubt: &'static str,
    pub radar_level_tip: &'static str,
    pub sap_own_tempo: &'static str,
    pub sap_own_tempo_tip: &'static str,
    pub sap_strategy: &'static str,
    pub sap_strategy_easy: &'static str,
    pub sap_strategy_fast: &'static str,
    pub sap_strategy_quiet: &'static str,
    pub sap_strategy_tip: &'static str,
    pub sap_group_window: &'static str,
    pub sap_group_prepare: &'static str,
    pub sap_group_watch: &'static str,
    pub sap_r_cq_ended: &'static str,
    pub sap_r_cq_going: &'static str,
    pub sap_r_ending: &'static str,
    pub sap_r_exchange: &'static str,
    pub sap_r_repeat: &'static str,
    pub sap_r_tempo_ok: &'static str,
    pub sap_r_tempo_fast: &'static str,
    pub sap_r_tempo_slow: &'static str,
    pub sap_r_strong: &'static str,
    pub sap_r_weak: &'static str,
    pub sap_r_text_clean: &'static str,
    pub sap_r_cq_repeat: &'static str,
    pub sap_r_call_sure: &'static str,
    pub sap_r_call_unsure: &'static str,
    pub sap_r_call_none: &'static str,
    pub sap_r_doubt: &'static str,
    pub sap_r_no_data: &'static str,
    /// Time left of the window to call, `{}` seconds (T50.10, P1).
    pub sap_window_left: &'static str,
    /// Heading of the folded scoring settings of the Radar card (T50.10, P2).
    pub sap_settings: &'static str,
    /// The line of the compact bar with the next station of the queue, `{}` is its mark, pitch, callsign and points (T50.10, P5).
    pub bar_next: &'static str,
    /// The hint of the exchange card of RTTY while no contest is chosen (T50.10, P7).
    pub card_exchange_contest_hint: &'static str,
    pub sap_q_lost: &'static str,
    pub sap_q_next: &'static str,
    pub sap_q_pin: &'static str,
    pub sap_q_unpin: &'static str,
    pub sap_q_skip: &'static str,
    pub sap_q_listen: &'static str,
    pub sap_q_back: &'static str,
    /// The title of the card of the next stations (FUNC2.9).
    pub next_title: &'static str,
    /// The card while there is no proposal.
    pub next_none: &'static str,
    /// Beside the title of the card of the next stations while it is one line: no station has stood in it yet (T67.33a).
    pub next_empty: &'static str,
    /// The level of a station.
    pub next_heard: &'static str,
    /// In the place of the level: the callsign of the list that the exchange card shows for the station (T67.20).
    pub next_card: &'static str,
    /// A text of the card of the next stations or of the compact bar (FUNC2.9).
    pub next_free_waiting: &'static str,
    /// A text of the card of the next stations or of the compact bar (FUNC2.9).
    pub next_free_cq: &'static str,
    /// A text of the card of the next stations or of the compact bar (FUNC2.9).
    pub next_free_repeats: &'static str,
    /// A text of the card of the next stations or of the compact bar (FUNC2.9).
    pub next_free_ending: &'static str,
    /// A text of the card of the next stations or of the compact bar (FUNC2.9).
    pub next_free_busy: &'static str,
    /// A text of the card of the next stations or of the compact bar (FUNC2.9).
    pub next_free_unknown: &'static str,
    /// A text of the card of the next stations or of the compact bar (FUNC2.9).
    pub bar_free: &'static str,
    /// A text of the card of the next stations or of the compact bar (FUNC2.9).
    pub bar_busy: &'static str,
    /// A text of the card of the next stations or of the compact bar (FUNC2.9).
    pub next_away: &'static str,
    /// A text of the card of the next stations or of the compact bar (FUNC2.9).
    pub next_away_cq: &'static str,
    /// A text of the card of the next stations or of the compact bar (FUNC2.9).
    pub next_away_tip: &'static str,
    /// The button that tunes the radio; the callsign.
    pub next_tune: &'static str,
    /// A text of the card of the next stations or of the compact bar (FUNC2.9).
    pub here_radio: &'static str,
    /// A text of the card of the next stations or of the compact bar (FUNC2.9).
    pub here_checking: &'static str,
    /// A text of the card of the next stations or of the compact bar (FUNC2.9).
    pub here_target: &'static str,
    /// A text of the card of the next stations or of the compact bar (FUNC2.9).
    pub here_other: &'static str,
    /// Who is on the frequency instead.
    pub here_other_who: &'static str,
    /// How many other stations the station answered since the tuning.
    pub here_busy: &'static str,
    /// A text of the card of the next stations or of the compact bar (FUNC2.9).
    pub here_silence: &'static str,
    /// Title of the section of the SDR in the background (FUNC2.12).
    pub ears_title: &'static str,
    /// Its switch.
    pub ears_enable: &'static str,
    /// Its tooltip.
    pub ears_tip: &'static str,
    /// The SDR is the main source, so there is none in the background.
    pub ears_main: &'static str,
    /// No receiver is chosen.
    pub ears_pick: &'static str,
    /// No fresh frequency of the radio.
    pub ears_wait: &'static str,
    /// Nothing is received yet that the SDR could add to.
    pub ears_wait_rx: &'static str,
    /// Template of its state (from kHz, to kHz, signals).
    pub ears_run: &'static str,
    /// Template of the correction of its clock (`{}` = ppm).
    pub ears_clock: &'static str,
    /// The clock was not compared with the radio yet.
    pub ears_clock_new: &'static str,
    /// The button that removes the correction.
    pub ears_clock_forget: &'static str,
    /// Its tooltip.
    pub ears_clock_forget_tip: &'static str,
    /// The button "Listen" for a station only the SDR hears.
    pub ears_listen: &'static str,
    /// Bar: the SDR in the background does not work.
    pub ears_off: &'static str,
    /// The same with the reason (settings and tooltip).
    pub ears_fail: &'static str,
    /// Card and compact bar: the SDR does not work.
    pub ears_card_off: &'static str,
    /// Its tooltip.
    pub ears_card_off_tip: &'static str,
    /// Bar: the clock of the SDR has not been compared with the radio.
    pub ears_unchecked: &'static str,
    /// Card: nothing was read after a tuning by an SDR whose clock is not checked.
    pub ears_quiet: &'static str,
    /// The category of a contest, beside the switch.
    pub ears_category: &'static str,
    /// The SDR in the background needs a radio that is connected.
    pub ears_rig: &'static str,
    /// Tooltip of a station only the SDR hears.
    pub ears_row_tip: &'static str,
    /// The stations with a decoder.
    pub ears_signals: &'static str,
    /// The input of the SDR is overdriven.
    pub ears_over: &'static str,
    /// Why the receiver cannot be changed now.
    pub ears_locked: &'static str,
    /// A text of the card of the next stations or of the compact bar (FUNC2.9).
    pub here_unknown: &'static str,
    pub sap_q_tip: &'static str,
    pub sc_sap_next: &'static str,
    pub sc_sap_pin: &'static str,
    pub sc_sap_skip: &'static str,
    pub sc_sap_listen: &'static str,
    pub sc_sap_back: &'static str,
    pub fc_setting: &'static str,
    pub fc_setting_tip: &'static str,
    pub fc_label: &'static str,
    pub fc_tip: &'static str,
    pub mg_title: &'static str,
    pub mg_hint: &'static str,
    pub mg_sel: &'static str,
    pub mg_confirm: &'static str,
    pub mg_play: &'static str,
    pub mg_stop: &'static str,
    pub mg_tone: &'static str,
    pub mg_tone_tip: &'static str,
    pub mg_original: &'static str,
    pub mg_reread: &'static str,
    pub mg_reading: &'static str,
    pub mg_empty: &'static str,
    pub mg_close: &'static str,
    pub mg_keys: &'static str,
    pub mg_ref_time: &'static str,
    pub mg_ref_band: &'static str,
    pub mg_ref_expired: &'static str,
    pub mg_ref_nosound: &'static str,
    pub mg_no_monitor: &'static str,
    pub sc_magnify: &'static str,
    /// T57.1 (D3, D4, D7): sc_file_pause.
    pub sc_file_pause: &'static str,
    /// T57.1 (D3, D4, D7): file_pause_tip.
    pub file_pause_tip: &'static str,
    /// T57.1 (D3, D4, D7): start_file_tip.
    pub start_file_tip: &'static str,
    /// T57.1 (D3, D4, D7): radar_idle.
    pub radar_idle: &'static str,
    /// Learn on Air (T49.7): the glossary of the area, one line `TERM|explanation` for each term of `cw_lang::glossary::TERMS`.
    pub glossary: &'static str,
    /// Learn on Air: the keys of the area.
    pub learn_tip: &'static str,
    /// Learn on Air: the switch of the live monitor (the input is played on the output).
    pub learn_monitor: &'static str,
    /// Learn on Air: what the monitor does and the warning about feedback.
    pub learn_monitor_tip: &'static str,
    /// The Learn area while a WAV file plays: the file has no monitor sound, so the mask hides text that cannot be heard (T56.5).
    pub learn_file_nosound: &'static str,
    /// After it while the aid "Repeats" (`{}`) is on: that one hides text without the mask too (T67.50a).
    pub learn_file_nosound_repeats: &'static str,
    /// The Learn area: a replay with the monitor off moves the text back but plays nothing (T56.6).
    pub learn_replay_quiet: &'static str,
    /// Learn on Air: the volume of the monitor.
    pub learn_volume: &'static str,
    /// Learn on Air (T49.10): the checkbox of the own tone of the listening.
    pub learn_tone: &'static str,
    /// Learn on Air (T49.10): tooltip of the own tone.
    pub learn_tone_tip: &'static str,
    /// Learn on Air: the output device of the monitor.
    pub learn_output: &'static str,
    /// Learn on Air: tooltip of the replay buttons (`{}` seconds).
    pub learn_replay_tip: &'static str,
    /// Learn on Air: replay from the last word.
    pub learn_replay_word: &'static str,
    /// Learn on Air: pause the sound.
    pub learn_pause: &'static str,
    /// Learn on Air: go on after a pause.
    pub learn_resume: &'static str,
    /// Learn on Air: back to the live sound.
    pub learn_live: &'static str,
    /// The button that loops the last replay fragment (T49.11).
    pub learn_loop: &'static str,
    /// Tooltip of the loop button (T49.11).
    pub learn_loop_tip: &'static str,
    /// Shown instead of the text while a loop plays and the text is hidden (T49.11).
    pub learn_loop_hidden: &'static str,
    /// The checkbox of the quiz after an exchange (T49.12).
    pub learn_quiz: &'static str,
    /// Tooltip of the quiz checkbox (T49.12).
    pub learn_quiz_tip: &'static str,
    /// The question of the quiz (T49.12).
    pub quiz_title: &'static str,
    /// The quiz: the answer was right.
    pub quiz_right: &'static str,
    /// The quiz: the answer was wrong; `{}` is the right callsign.
    pub quiz_wrong: &'static str,
    /// The quiz: the verdict names the callsign the learner chose; `{}` is that callsign (T56.3).
    pub quiz_chosen: &'static str,
    /// The quiz: the button that closes the question.
    pub quiz_close: &'static str,
    /// Learn on Air (T49.5): the label of the speed buttons of a replay.
    pub learn_speed: &'static str,
    /// Learn on Air (T49.5): tooltip of the speed buttons.
    pub learn_speed_tip: &'static str,
    /// Learn on Air: how far the sound is behind the live signal (`{}` seconds).
    pub learn_behind_tip: &'static str,
    /// Learn on Air: the output cannot be opened (`{}` the reason).
    pub learn_monitor_error: &'static str,
    /// Shortcut list: replay in the Learn area.
    pub sc_learn_replay: &'static str,
    /// Shortcut list: replay from the last word.
    pub sc_learn_word: &'static str,
    /// Shortcut list: pause or resume.
    pub sc_learn_pause: &'static str,
    /// Shortcut list: back to live.
    pub sc_learn_live: &'static str,
    /// Shortcut list line (T49.11).
    pub sc_learn_loop: &'static str,
    /// Shortcut list line: the keys 1 to 4 answer the quiz (T49.12).
    pub sc_learn_quiz: &'static str,
    /// Learn on Air (T49.13): the switch of the line "where from" under a callsign.
    pub learn_origin: &'static str,
    /// Learn on Air (T49.13): tooltip of the switch "where from".
    pub learn_origin_tip: &'static str,
    /// Learn on Air (T49.13): the switch of the country hint.
    pub learn_origin_hint: &'static str,
    /// Learn on Air (T49.13): tooltip of the country hint.
    pub learn_origin_hint_tip: &'static str,
    /// Learn on Air (T49.13): the line under a callsign; the five {} are the callsign, the country, the CQ zone, the prefix and the suffix.
    pub learn_origin_line: &'static str,
    /// Learn on Air (T49.13): the line of the country hint; the {} is the country.
    pub learn_origin_hint_line: &'static str,
    /// Learn on Air (T49.14): the switch of the counting of repeats.
    pub learn_repeats: &'static str,
    /// Learn on Air (T49.14): tooltip of the switch of repeats.
    pub learn_repeats_tip: &'static str,
    /// Learn on Air (T49.14): the line under a repeat that is shown ({} = the count).
    pub learn_repeat_line: &'static str,
    /// Learn on Air (T49.14): the line under a repeat whose text is hidden ({} = the count).
    pub learn_repeat_held_line: &'static str,
    /// Learn on Air (T49.15): the switch of the trace of speed and strength.
    pub learn_trace: &'static str,
    /// Learn on Air (T49.15): tooltip of the switch of the trace.
    pub learn_trace_tip: &'static str,
    /// Learn on Air (T49.15): the legend in the trace ({} = speed low, high, strength low, high).
    pub learn_trace_legend: &'static str,
    /// Learn on Air (T49.15): the tooltip at a point of the trace ({} = seconds before the end, speed, strength).
    pub learn_trace_hover: &'static str,
    /// Learn on Air (T49.17): the switch of the class of the hand of the operator.
    pub learn_hand: &'static str,
    /// Learn on Air (T49.17): tooltip of the switch and of the line.
    pub learn_hand_tip: &'static str,
    /// Learn on Air (T49.17): the line for an even key ({} = the variation of the dots in per cent).
    pub learn_hand_even_line: &'static str,
    /// Learn on Air (T49.17): the line for a manual key ({} = the variation of the dots in per cent).
    pub learn_hand_manual_line: &'static str,
    /// Learn on Air (T49.16): the switch of the automatic pace.
    pub learn_auto: &'static str,
    /// Learn on Air (T49.16): tooltip of the automatic pace.
    pub learn_auto_tip: &'static str,
    /// Learn on Air (T49.20): the label of the Farnsworth factors (a name).
    pub learn_farns: &'static str,
    /// Learn on Air (T49.20): tooltip of the Farnsworth factors.
    pub learn_farns_tip: &'static str,
    /// Learn on Air (T49.19, T56.7): the label of the panel of the aids under the text (dots and dashes, where from, repeats, trace, hand, quiz).
    pub learn_aids: &'static str,
    /// Learn on Air (T56.7): the label of the button of the panel "Sound" (listening, volume, own tone, Farnsworth); the panel "Hints" has `learn_aids`.
    pub learn_panel_sound: &'static str,
    /// Learn on Air (T56.7): the tooltip of the button of a panel while it is folded (a click opens it; the choice is kept).
    pub learn_panel_show: &'static str,
    /// Learn on Air (T56.7): the tooltip of the button of a panel while it is open.
    pub learn_panel_hide: &'static str,
    /// The "Stations" card (T49.22): the tooltip of the button that folds the card.
    pub stations_collapse: &'static str,
    /// The "Stations" card (T49.22): the tooltip of the button that unfolds the card.
    pub stations_expand: &'static str,
    /// The "Stations" card (T49.22): the folded bar when stations are heard and none is followed.
    pub stations_no_pick: &'static str,
    /// Shortcut list: the speed of the replay.
    pub sc_learn_speed: &'static str,
    /// Tooltip of the area switch (shortcuts).
    pub ws_tip: &'static str,
    /// Template: the line in the transcript after a switch (`{}` area, `{}` detail).
    pub ws_divider: &'static str,
    /// Detail of the line for the general profile.
    pub ws_general: &'static str,
    /// Tooltip of the grey profile label when context cannot work.
    pub ws_no_context: &'static str,
    /// Label.
    pub alt_label: &'static str,
    /// Choice.
    pub alt_off: &'static str,
    /// Choice.
    pub alt_hover: &'static str,
    /// Choice.
    pub alt_inline: &'static str,
    /// Label.
    pub alt_min_label: &'static str,
    /// Label.
    pub alt_max_label: &'static str,
    /// Chip order.
    pub sort_newest: &'static str,
    /// Chip order.
    pub sort_surest: &'static str,
    /// Tooltip of the order button.
    pub sort_tip: &'static str,
    /// Template: tooltip of a chip (`{}` Hz, `{}` min, `{}` mean confidence, `{}` first, `{}` last).
    pub chip_tip: &'static str,
    /// Template of the button that jumps to the newest text (`{}` = count).
    pub new_paragraphs: &'static str,
    /// Template: country and zones of a callsign (`{}` country, `{}` zones).
    pub call_place: &'static str,
    /// Template: status bar after a click on a callsign (`{}` = call).
    pub copied_call: &'static str,
    /// Ctrl+Shift+C with no callsign to copy.
    pub copied_none: &'static str,
    /// A copied value that only the first reading has.
    pub first_reading: &'static str,
    /// Tooltip of a callsign: what a click does.
    pub call_click_tip: &'static str,
    /// Tooltip of that button.
    pub new_paragraphs_tip: &'static str,
    /// Button: copy the whole transcript.
    pub copy_all: &'static str,
    /// Tooltip of the copy button.
    pub copy_all_tip: &'static str,
    /// Template: tooltip of a multi-signal row (`{}` = hint).
    pub row_tip: &'static str,
    /// Button and tooltip text that open the About window.
    pub about_btn: &'static str,
    /// Tooltip of the About button.
    pub about_tip: &'static str,
    /// Label of the author line.
    pub about_author: &'static str,
    /// Label of the e-mail line.
    pub about_contact: &'static str,
    /// Label of the licence line.
    pub about_license: &'static str,
    /// Text of the link to the LICENSE file.
    pub about_license_link: &'static str,
    /// Label of the repository line.
    pub about_repo: &'static str,
    /// Hover text and screen reader name of the link to the repository in the status bar (T39.68).
    pub repo_link_tip: &'static str,
    /// Button that opens the Buy Me a Coffee page (hidden while the address is empty).
    pub about_coffee: &'static str,
    /// Label of the callsign database row of the About tab (Super Check Partial).
    pub about_scp_label: &'static str,
    /// Template: the release of the loaded callsign book, after the name of the database (`{}` = release).
    pub about_scp_release: &'static str,
    /// The note after the name of the database when no callsign book is loaded.
    pub about_scp_missing: &'static str,
    /// Label of the acknowledgements row of the About tab.
    pub about_data_label: &'static str,
    /// Template of the acknowledgements text; `{}` = the link to reversebeacon.net.
    pub about_rbn: &'static str,
    /// Tooltip of the record button.
    pub record_tip: &'static str,
    /// Template: how many times the exchange field was heard (`{}` = count).
    pub card_seen: &'static str,
    /// Tooltip of the input device row while the decoder runs.
    pub device_locked_tip: &'static str,
    /// Heading of the collapsed section with the expert settings.
    pub advanced: &'static str,
    /// Label of the decoder choice.
    pub decoder_label: &'static str,
    /// Explains the "All" mode in the decoder tab.
    pub mode_multi_help: &'static str,
    /// Label of the choice that marks doubtful characters.
    pub marking_label: &'static str,
    /// Marking: off.
    pub marking_off: &'static str,
    /// Marking: gentle.
    pub marking_soft: &'static str,
    /// Marking: clear.
    pub marking_strong: &'static str,
    /// Marking: the thresholds were set by hand.
    pub marking_custom: &'static str,
    /// Tooltip of the marking choice.
    pub marking_tip: &'static str,
    /// Checkbox: dim the closed transmissions of low mean confidence (B2).
    pub dim_label: &'static str,
    /// Tooltip of the dimming switch.
    pub dim_tip: &'static str,
    /// Tooltip and visible line of the dimming switch while it cannot apply (classic decoder, RTTY).
    pub dim_inactive_tip: &'static str,
    /// Tooltip of the sign of a dimmed transmission; `{}` is the mean confidence.
    pub dim_row_tip: &'static str,
    /// Visible line under the dimming switch while it applies: what the sign of a dimmed line looks like.
    pub dim_hint: &'static str,
    /// Visible line under the dimming switch in the Multi mode (it shows channels, not transmissions).
    pub dim_multi_tip: &'static str,
    /// Status bar: the callsign marks are not active (the reason is in the tooltip).
    pub marks_off_status: &'static str,
    /// Tooltip of the arrow that lists serial ports.
    pub tnc_port_list_tip: &'static str,
    /// Context tab in the Ragchew area.
    pub ctx_area_general: &'static str,
    /// Label of the tuning step setting.
    pub tune_step_label: &'static str,
    /// Tooltip of the tuning step.
    pub tune_step_tip: &'static str,
    /// Button: open a WAV file (the system file dialog; plays at once).
    pub open_wav: &'static str,
    /// Button next to a path field: opens the system dialog that chooses the file or the folder.
    pub browse: &'static str,
    /// Label of the input channel choice.
    pub input_channel_label: &'static str,
    /// Input channel: left.
    pub channel_left: &'static str,
    /// Input channel: right.
    pub channel_right: &'static str,
    /// Input channel: the mean of all channels.
    pub channel_mix: &'static str,
    /// Tooltip of the input channel choice.
    pub input_channel_tip: &'static str,
    /// Label of the text history length.
    pub history_label: &'static str,
    /// Tooltip of the history length.
    pub history_tip: &'static str,
    /// Label of the number of callsign chips.
    pub chips_max_label: &'static str,
    /// Label of the chip fading time.
    pub chip_fade_label: &'static str,
    /// Tooltip of the fading time.
    pub chip_fade_tip: &'static str,
    /// Label of the session audio file length.
    pub session_segment_label: &'static str,
    /// Banner title of an alarm about a watched callsign (the callsign heard exactly).
    pub alert_watch_exact: &'static str,
    /// Banner title: a watched callsign one mistake away.
    pub alert_watch_near: &'static str,
    /// Banner title: a fragment of a watched callsign.
    pub alert_watch_partial: &'static str,
    /// Label of the list of watched callsigns.
    pub watch_label: &'static str,
    /// Hint in the field of watched callsigns.
    pub watch_hint: &'static str,
    /// Explains the watch list.
    pub watch_help: &'static str,
    /// Template: entries of the watch list that are not callsigns.
    pub watch_invalid: &'static str,
    /// Palette choice: high contrast.
    pub theme_contrast: &'static str,
    /// Checkbox: colours readable with colour vision deficiency.
    pub safe_colors_label: &'static str,
    /// Tooltip of the colour-safe palette.
    pub safe_colors_tip: &'static str,
    /// Label of the waterfall span choice.
    pub wf_span_label: &'static str,
    /// Waterfall span: the whole band (200-4000 Hz).
    pub wf_span_full: &'static str,
    /// Waterfall span: wide CW (200-2000 Hz).
    pub wf_span_wide: &'static str,
    /// Waterfall span: narrow CW (300-1200 Hz).
    pub wf_span_cw: &'static str,
    /// Waterfall span of RTTY, wide and narrow: no "CW" in the name (T39.34).
    pub wf_span_wide_any: &'static str,
    pub wf_span_narrow_any: &'static str,
    /// Tutorial step 6 text (T39.24).
    pub tut_panel_head: &'static str,
    /// Tutorial step 6 text (T39.24).
    pub tut_panel_where: &'static str,
    /// Tutorial step 6 text (T39.24).
    pub tut_panel_now: &'static str,
    /// Tutorial step 6 text (T39.24).
    pub tut_panel_presets: &'static str,
    /// Tutorial step 6 text (T39.24): where the version, author and licence are (T39.21).
    pub tut_about: &'static str,
    /// Tutorial step 6 text (T39.24).
    pub tut_panel_esc: &'static str,
    /// Tutorial step 7 text (T39.53).
    pub tut_rtty_head: &'static str,
    /// Tutorial step 7 text (T39.53).
    pub tut_rtty_text: &'static str,
    /// Tutorial step 8 title: the Learn area.
    pub tut_learn_head: &'static str,
    /// Tutorial step 8 text: the Learn area.
    pub tut_learn_text: &'static str,
    /// The last step: what to do first (T67.38a).
    pub tut_begin_text: &'static str,
    /// Waterfall panel text (T39.23).
    pub wf_panel_button: &'static str,
    /// Waterfall panel text (T39.23).
    pub wf_panel_tip: &'static str,
    /// Waterfall panel text (T39.23).
    pub wf_panel_title: &'static str,
    /// Waterfall look and animation text (T39.22).
    pub wf_look_label: &'static str,
    /// Waterfall look and animation text (T39.22).
    pub wf_look_classic: &'static str,
    /// Waterfall look and animation text (T39.22).
    pub wf_look_ice: &'static str,
    /// Waterfall look and animation text (T39.22).
    pub wf_look_magma: &'static str,
    /// Waterfall look and animation text (T39.22).
    pub wf_look_neon: &'static str,
    /// Waterfall look and animation text (T39.22).
    pub wf_look_amber: &'static str,
    /// Waterfall look and animation text (T39.22).
    pub wf_look_phosphor: &'static str,
    /// Waterfall look and animation text (T39.22).
    pub wf_look_viridis: &'static str,
    /// Waterfall look and animation text (T39.22).
    pub wf_look_aurora: &'static str,
    /// Waterfall look and animation text (T39.22).
    pub wf_look_paper: &'static str,
    /// Waterfall look and animation text (T39.22).
    pub wf_look_ridges: &'static str,
    /// Waterfall look and animation text (T39.22).
    pub wf_anim_head: &'static str,
    /// Waterfall look and animation text (T39.22).
    pub wf_scroll_label: &'static str,
    /// Waterfall look and animation text (T39.22).
    pub wf_scroll_smooth: &'static str,
    /// Waterfall look and animation text (T39.22).
    pub wf_scroll_stepped: &'static str,
    /// Waterfall look and animation text (T39.22).
    pub wf_image_label: &'static str,
    /// Waterfall look and animation text (T39.22).
    pub wf_image_smooth: &'static str,
    /// Waterfall look and animation text (T39.22).
    pub wf_image_sharp: &'static str,
    /// Waterfall look and animation text (T39.22).
    pub wf_fade_label: &'static str,
    pub wf_speed_label: &'static str,
    pub wf_speed_unit: &'static str,
    pub wf_speed_tip: &'static str,
    pub wf_seen: &'static str,
    /// The tooltip of the picture (FUNC8): how it is zoomed and moved.
    pub wf_view_tip: &'static str,
    /// The button that stops the picture (FUNC8.5).
    pub wf_back_pause: &'static str,
    /// A quarter of a picture back in time (FUNC8.5).
    pub wf_back_older: &'static str,
    /// A quarter of a picture forward in time (FUNC8.5).
    pub wf_back_newer: &'static str,
    /// Back to the picture that goes on (FUNC8.5).
    pub wf_back_live: &'static str,
    /// The plate on a stopped picture; `{}` is its age, m:ss.
    pub wf_back_mark: &'static str,
    /// Where the radio was at the time of a stopped picture, in its mark; `{}` is kHz.
    pub wf_back_then: &'static str,
    /// The mark of a stopped picture while the decoder does not run, and what a screen reader hears then.
    pub wf_back_still: &'static str,
    pub wf_back_sr_still: &'static str,
    /// Told once to the screen reader.
    pub wf_back_sr_stopped: &'static str,
    /// Told once to the screen reader.
    pub wf_back_sr_live: &'static str,
    /// Added to the tooltip of a picture that has a past.
    pub wf_back_tip: &'static str,
    /// Over the sign of a station at the edge of the picture: what a click does (its tone, Hz).
    pub wf_back_to: &'static str,
    /// Waterfall look and animation text (T39.22).
    pub wf_bloom_label: &'static str,
    /// Waterfall look and animation text (T39.22).
    pub wf_edge_label: &'static str,
    /// Waterfall look and animation text (T39.22).
    pub wf_labels_label: &'static str,
    pub wf_labels_off: &'static str,
    pub wf_labels_call: &'static str,
    pub wf_labels_full: &'static str,
    /// The decoded letters on the traces of the horizontal waterfall (FUNC6.3).
    pub wf_letters_label: &'static str,
    pub wf_letters_tip: &'static str,
    pub qso_steps_label: &'static str,
    pub qso_step_call: &'static str,
    pub role_cq: &'static str,
    pub role_caller: &'static str,
    pub field_sure: &'static str,
    pub field_unsure: &'static str,
    pub field_missing: &'static str,
    pub prev_complete: &'static str,
    pub prev_partial: &'static str,
    /// Waterfall look and animation text (T39.22).
    pub wf_preset_label: &'static str,
    /// Waterfall look and animation text (T39.22).
    pub wf_preset_calm: &'static str,
    /// Waterfall look and animation text (T39.22).
    pub wf_preset_live: &'static str,
    /// Waterfall look and animation text (T39.22).
    pub wf_preset_crt: &'static str,
    /// Notice after Clear: the text was cleared (an Undo button follows).
    pub cleared: &'static str,
    /// Button of the notice after Clear: takes the clear back.
    pub undo: &'static str,
    /// Tooltip of the Undo button after Clear.
    pub undo_tip: &'static str,
    /// Inline note of a zone that does not fit: zone, callsign, zones of its country.
    pub zone_inline: &'static str,
    /// The night palette (dim, warm).
    pub theme_night: &'static str,
    /// Label and bar prefix of the mark tone (the one RTTY is tuned by).
    pub rtty_mark: &'static str,
    /// Both tones of the RTTY pair, `{}` are the mark and the space frequency.
    pub rtty_tones: &'static str,
    /// Status message: a tuning change was rejected because a tone would leave 100–3900 Hz.
    pub tone_out_of_band: &'static str,
    /// Note under the shift buttons when the mark tone was moved to fit a wide shift (`{}` is the new mark).
    pub rtty_fit_note: &'static str,
    /// Status note: a typed CW tone is outside the tuning range (`{}` = lowest, `{}` = highest, `{}` = the tuning that stays, Hz).
    pub cw_tone_range: &'static str,
    /// Tip under the cursor on the part of the waterfall outside the tuning range ("out of range"; a click there tunes nothing).
    pub wf_out_of_range: &'static str,
    /// Under the cursor of the waterfall: a station stands beyond the capture range (T39.67); `{}` is its frequency in Hz.
    pub wf_station_far: &'static str,
    /// The IQ bar (T43.4c): Decode selection.
    pub iq_run_decode: &'static str,
    /// The IQ bar (T43.4c): From.
    pub iq_run_from: &'static str,
    /// The IQ bar (T43.4c): to.
    pub iq_run_to: &'static str,
    /// The IQ bar (T43.4c): Start and end of the stretch to decode: seconds, m:ss or h:mm:ss. Empty: the whole recording..
    pub iq_run_time_tip: &'static str,
    /// The IQ bar (T43.4c): Stop.
    pub iq_run_stop: &'static str,
    /// The IQ bar (T43.4c): Reading levels….
    pub iq_run_stats: &'static str,
    /// The IQ bar (T43.4c): Looking for tracks {}%.
    pub iq_run_scan: &'static str,
    /// The IQ bar (T43.4c): Decoding {}%.
    pub iq_run_decoding: &'static str,
    /// The IQ bar (T43.4c): {} tracks decoded.
    pub iq_run_done: &'static str,
    /// The IQ bar (T43.4c): Stopped, {} tracks.
    pub iq_run_aborted: &'static str,
    /// The IQ bar (T43.4c): Decoding failed: {}.
    pub iq_run_failed: &'static str,
    /// The IQ bar (T43.4c): Bad time (for example 1:30).
    pub iq_run_bad_time: &'static str,
    /// The IQ bar (T43.4c): Play.
    pub iq_run_play: &'static str,
    /// The IQ bar (T43.4c): Pause.
    pub iq_run_pause: &'static str,
    /// The IQ bar (T43.4c): From cursor.
    pub iq_run_from_cursor: &'static str,
    /// The IQ bar (T43.4c): Playback speed.
    pub iq_run_speed_tip: &'static str,
    /// The IQ bar (T43.4c): All.
    pub iq_run_whole: &'static str,
    /// The IQ bar (T43.4c): waiting for the decoding.
    pub iq_run_wait: &'static str,
    /// The IQ bar (T43.4c): Scans the chosen stretch for signals and decodes them, as the many-signals mode does.
    pub iq_run_decode_tip: &'static str,
    /// The IQ bar (T43.4c): The decoding model is missing.
    pub iq_run_no_model: &'static str,
    /// The listening row: what is listened to ({} = kHz of the radio).
    pub iq_listen_label: &'static str,
    /// The listening row: the button that ends the listening.
    pub iq_listen_off: &'static str,
    /// The listening row: volume.
    pub iq_listen_volume: &'static str,
    /// The listening row: the pitch of the tone.
    pub iq_listen_pitch: &'static str,
    /// The listening row: the width of the filter.
    pub iq_listen_width: &'static str,
    /// The listening row: how the listening is started, left and what it does.
    pub iq_listen_tip: &'static str,
    /// The listening row: there is sound at 1x only.
    pub iq_listen_paused: &'static str,
    /// The listening row: the sound does not play (the backend text).
    pub iq_listen_no_device: &'static str,
    /// Settings, sound tab: the output device of the sound of a track of an IQ recording.
    pub listen_device_label: &'static str,
    /// Settings: why the listening output is its own setting (VOX).
    pub listen_device_help: &'static str,
    /// The listening row, a file without a centre frequency: the offset from the centre of the band.
    pub iq_listen_offset: &'static str,
    /// The listening row tooltip: the output device in use.
    pub iq_listen_on_device: &'static str,
    /// The listening row: how many times the device found no sound to play (the count of the 10-minute check).
    pub iq_listen_underruns: &'static str,
    /// The listening row: the system has no audio output.
    pub iq_listen_err_no_output: &'static str,
    /// The listening row: the chosen output device is not available (the name).
    pub iq_listen_err_device: &'static str,
    /// The listening row: the file cannot be read for the sound (the system text).
    pub iq_listen_err_file: &'static str,
    /// The listening row: mute button.
    pub iq_listen_mute: &'static str,
    /// The listening row: the button that ends the mute.
    pub iq_listen_unmute: &'static str,
    /// The listening row: the playback is paused, so there is no sound.
    pub iq_listen_pause_note: &'static str,
    /// The listening row: the tone was raised because the filter was widened ({} Hz).
    pub iq_listen_pitch_raised: &'static str,
    /// The hover readout over a track: a click gives its sound.
    pub iq_listen_hover: &'static str,
    /// The tip of the picture (a track exists): the click on a track.
    pub wide_view_tip_track: &'static str,
    /// A click on a row of the table found no track of the run.
    pub iq_listen_no_rf: &'static str,
    /// The tip of the frequency cell of a row over an IQ file.
    pub row_tip_iq: &'static str,
    /// {} → {} Hz
    pub wf_snap_to: &'static str,
    /// {}–{} Hz
    pub iq_run_band_hz: &'static str,
    /// {}–{} kHz
    pub iq_run_band_khz: &'static str,
    /// The playback goes to this window only, not to N1MM or the TNC port
    pub iq_run_no_n1mm: &'static str,
    /// Remove the selection: the whole recording and the whole band
    pub iq_run_band_clear: &'static str,
    /// Status bar: automatic tuning is on.
    pub afc_on: &'static str,
    /// Status bar: automatic tuning is off.
    pub afc_off: &'static str,
    /// Message when the system file dialog did not open at all (no portal or zenity on Linux).
    pub no_file_dialog: &'static str,
    /// Title of the panel of an opened IQ recording.
    pub iq_title: &'static str,
    /// IQ panel: label of the file name.
    pub iq_name: &'static str,
    /// IQ panel: label of the file size.
    pub iq_size: &'static str,
    /// IQ panel: label of the length of the recording.
    pub iq_duration: &'static str,
    /// IQ panel: label of the sample rate.
    pub iq_rate: &'static str,
    /// IQ panel: label of the sample format.
    pub iq_format: &'static str,
    /// IQ panel: label of the centre frequency.
    pub iq_center: &'static str,
    /// IQ panel: label of the start time (UTC).
    pub iq_start: &'static str,
    /// IQ panel: value of a field the file does not give.
    pub iq_unknown: &'static str,
    /// IQ panel: label of the decoding row.
    pub iq_decode: &'static str,
    /// IQ panel: decoding is possible at the sample rate of the file.
    pub iq_decode_ok: &'static str,
    /// IQ panel: decoding is not possible at the sample rate of the file (the band can still be shown).
    pub iq_decode_no: &'static str,
    /// IQ panel: hint of the field for a centre frequency the file does not give.
    pub iq_center_tip: &'static str,
    /// IQ panel: the typed centre frequency is outside 1 kHz to 6 GHz.
    pub iq_center_bad: &'static str,
    /// IQ panel: button that closes the file.
    pub iq_close: &'static str,
    /// IQ panel: label of the remarks of the reader about the file.
    pub iq_notes: &'static str,
    /// Error: the sample rate of an IQ file cannot be shown (`{}` = Hz).
    pub iq_rate_range: &'static str,
    /// Error: an IQ file has no samples.
    pub iq_empty: &'static str,
    /// IQ panel: the band view and the decoding are not there yet.
    pub iq_soon: &'static str,
    /// IQ panel: where a value came from (`{}` = one of the three sources).
    pub iq_used: &'static str,
    /// IQ panel: the source `.xattr` file.
    pub iq_src_xattr: &'static str,
    /// IQ panel: the source file name.
    pub iq_src_name: &'static str,
    /// IQ panel: the source header of the file.
    pub iq_src_header: &'static str,
    /// IQ panel: what was typed for the centre frequency is not a number.
    pub iq_center_not_number: &'static str,
    /// IQ panel: the typed frequency is small and has a decimal mark; MHz meant? (`{}` = how it was read).
    pub iq_center_hint_mhz: &'static str,
    /// IQ panel: the typed frequency without a unit is above 30 MHz (`{}` = how it was read).
    pub iq_center_hint_high: &'static str,
    /// IQ panel: what the field of the centre frequency takes (shown under the empty field).
    pub iq_center_help: &'static str,
    /// IQ panel remark: the data size of the header wrapped around.
    pub iq_note_wrapped: &'static str,
    /// IQ panel remark: bytes after the last complete frame were ignored (`{}` = how many).
    pub iq_note_trailing: &'static str,
    /// IQ panel remark: an attribute of the `.xattr` file is not in quotes (`{}` = its name).
    pub iq_note_unquoted: &'static str,
    /// IQ panel remark: a line of the `.xattr` file was not understood (`{}` = the line).
    pub iq_note_line: &'static str,
    /// IQ panel remark: the sample rate of the header and of the `.xattr` file differ (`{}` the header's, `{}` the file's).
    pub iq_note_rate: &'static str,
    /// IQ panel remark: two sources give different start times (`{}` = by how much, then the two sources).
    pub iq_note_start: &'static str,
    /// IQ panel remark: two sources give different centre frequencies (`{}` = by how much, then the two sources).
    pub iq_note_center: &'static str,
    /// IQ panel remark: how many more remarks there were than are shown (`{}`).
    pub iq_note_more: &'static str,
    /// IQ panel remark: the `.xattr` file is larger than 1 MiB and was not used.
    pub iq_note_xattr_large: &'static str,
    /// IQ panel remark: the `.xattr` file is not UTF-8 text and was not used.
    pub iq_note_xattr_utf8: &'static str,
    /// IQ panel: decoding is not possible, the sample rate is below 16 kHz (`{}` = the rate).
    pub iq_decode_low: &'static str,
    /// Only a `.xattr` file was chosen or dropped (`{}` = its name).
    pub iq_only_dump: &'static str,
    /// Status bar: the IQ file that is open (`{}` = name, `{}` = sample rate).
    pub iq_status: &'static str,
    pub iq_open_as_audio: &'static str,
    pub iq_open_as_audio_tip: &'static str,
    pub wide_building: &'static str,
    pub wide_cancel: &'static str,
    pub wide_cancel_tip: &'static str,
    pub wide_cancelled: &'static str,
    pub wide_failed: &'static str,
    pub wide_detail: &'static str,
    pub wide_plane_label: &'static str,
    pub wide_plane_mean: &'static str,
    pub wide_plane_peak: &'static str,
    pub wide_plane_tip: &'static str,
    pub wide_na_iq: &'static str,
    pub wide_only_iq: &'static str,
    pub wide_mode_iq: &'static str,
    pub wide_follow: &'static str,
    pub wide_follow_tip: &'static str,
    pub wide_to_cursor: &'static str,
    pub wide_zoom_t: &'static str,
    pub wide_zoom_f: &'static str,
    pub wide_whole: &'static str,
    pub wide_zt_in: &'static str,
    pub wide_zt_out: &'static str,
    pub wide_zf_in: &'static str,
    pub wide_zf_out: &'static str,
    pub wide_gap_tip: &'static str,
    pub wide_pad_tip: &'static str,
    pub wide_center_unknown: &'static str,
    pub wide_unusable_tip: &'static str,
    pub wide_info_button: &'static str,
    pub wide_info_tip: &'static str,
    pub wide_map_tip: &'static str,
    pub wide_view_tip: &'static str,
    pub sc_wide_keys: &'static str,
    pub wide_mem_note: &'static str,
    pub wide_busy_note: &'static str,
    pub iq_open_as_iq: &'static str,
    pub iq_open_as_iq_tip: &'static str,
    pub iq_why_audio: &'static str,
    pub iq_why_chosen: &'static str,
    pub iq_why_marks: &'static str,
    pub iq_why_rate: &'static str,
    pub iq_why_bits: &'static str,
    pub wav_rate: &'static str,
    pub rate_hint: &'static str,
    pub wav_why_empty: &'static str,
    pub wav_why_not_wav: &'static str,
    pub wav_why_truncated: &'static str,
    pub wav_why_format: &'static str,
    pub wav_why_other: &'static str,
    /// The file bar: pauses the file that plays (also the word of the status while it is paused; T55.6).
    pub file_pause: &'static str,
    /// The file bar: goes on with the file that is paused (T55.6).
    pub file_resume: &'static str,
    /// The file bar: the button that goes 10 seconds back (T55.6).
    pub file_back: &'static str,
    /// The file bar: the button that goes 10 seconds forward (T55.6).
    pub file_fwd: &'static str,
    /// The file bar: the tip of the button that goes 10 seconds back.
    pub file_back_tip: &'static str,
    /// The file bar: the tip of the button that goes 10 seconds forward.
    pub file_fwd_tip: &'static str,
    /// Why a WAV file does not open: its data chunk holds no sample (T55.3).
    pub wav_why_no_audio: &'static str,
    /// Several files were dropped or chosen: one plays, `{}` is how many were not opened (T55.5).
    pub files_extra: &'static str,
    pub iq_center_hint_hz: &'static str,
    pub iq_decode_soon: &'static str,
    /// Tooltip of the button that opens a file.
    pub open_wav_tip: &'static str,
    /// Error: a file cannot be opened (`{}` = its name, `{}` = why).
    pub wav_failed: &'static str,
    /// Small line under the exchange card when the sender is unknown (`{}` = the callsign the report was sent to).
    pub card_to: &'static str,
    /// Line in the transcript where a file starts to play over the text of a sound-card capture (`{}` = the file name).
    pub file_divider: &'static str,
    pub file_loading: &'static str,
    pub file_loading_text: &'static str,
    /// The rules of a contest: a CW decoder is assistance (Assisted category); the name of the contest is the argument.
    pub rule_assisted: &'static str,
    /// The rules of a contest: multi-channel decoders are forbidden outside Unlimited.
    pub rule_multi_forbidden: &'static str,
    /// The rules of a contest: assistance is allowed everywhere.
    pub rule_allowed_all: &'static str,
    /// The rules of a contest: assistance is allowed except in the Classic overlay.
    pub rule_allowed_no_classic: &'static str,
    /// The rules of a contest: every decoder is forbidden.
    pub rule_forbidden: &'static str,
    /// The same, short, in the status bar.
    pub rule_forbidden_status: &'static str,
    /// The line about the rules of the contest while the RTTY receiver is on: they were checked for CW decoders only (L7-U6).
    pub rule_rtty: &'static str,
    /// Quiet note under the exchange card when the zone does not fit the sender's country but the sender is not sure: callsign, zones of its country.
    pub zone_hint: &'static str,
    /// Caption of the run station's area of the exchange card.
    pub area_run: &'static str,
    /// Caption of the caller's area of the exchange card (the station worked).
    pub area_caller: &'static str,
    /// Switch: in the multi mode every channel has a card of its own.
    pub per_channel_cards: &'static str,
    /// Tooltip of the per-channel cards switch.
    pub per_channel_cards_tip: &'static str,
    /// Switch: the callers of the DX station are read too (FUNC3.3).
    pub dx_listen_label: &'static str,
    /// Its tooltip.
    pub dx_listen_tip: &'static str,
    /// The line under it when it is on in the DX area and cannot work (many signals, the classic decoder).
    pub dx_listen_off: &'static str,
    /// Heading of the list of the channel cards.
    pub card_channels: &'static str,
    /// The toggle of the list of channel cards: the card follows the channel that spoke last.
    pub card_follow: &'static str,
    /// Tooltip of that toggle.
    pub card_follow_tip: &'static str,
    /// Tooltip of a revised fragment: the raw text of the decoder.
    pub rev_raw: &'static str,
    /// Tooltip of a revised fragment: the other hypotheses of the context.
    pub rev_other: &'static str,
    /// First line of the tooltip of a fragment that the second opinion read.
    pub rev_second: &'static str,
    /// First line of the tooltip of the sign that stands where the second opinion took the whole text away.
    pub rev_nobody: &'static str,
    /// The small word that stands alone in the row of a paragraph whose whole text the second opinion took away.
    pub rev_noise: &'static str,
    /// Tooltip of a revised fragment, in the place of the raw text: nothing stood there.
    pub rev_nothing: &'static str,
    /// The tick in the callsign settings for a listener without a callsign: the bar and the card stop asking for one.
    pub listen_only: &'static str,
    /// Tooltip of that tick.
    pub listen_only_tip: &'static str,
    /// The state place of the bar while the decoder is stopped (T39.43).
    pub bar_stopped: &'static str,
    /// The state place of the bar while the input is silent (T39.43).
    pub bar_no_input: &'static str,
    /// Label of the bar while its window has the keyboard (T39.43).
    pub bar_keyboard: &'static str,
    /// Status line of the level in words: `poziom: dobrze` (T39.46).
    pub level_status: &'static str,
    /// The level word: too quiet for five seconds (T39.46).
    pub level_quiet: &'static str,
    /// The place of the level: no sound at all for five seconds (T67.38a).
    pub level_silent: &'static str,
    /// The level word: a good level (T39.46).
    pub level_good: &'static str,
    /// The level word: peaks above -6 dBFS or the overload (T39.46).
    pub level_loud: &'static str,
    /// Tooltip of the word too quiet (T39.46).
    pub level_quiet_tip: &'static str,
    /// Tooltip of the word too loud (T39.46).
    pub level_loud_tip: &'static str,
    /// Reception-state indicator (T51.2).
    pub rx_stopped: &'static str,
    pub rx_file: &'static str,
    pub rx_overload: &'static str,
    pub rx_waiting: &'static str,
    pub rx_receiving: &'static str,
    pub rx_stopped_tip: &'static str,
    pub rx_file_tip: &'static str,
    pub rx_overload_tip: &'static str,
    pub rx_waiting_tip: &'static str,
    /// The empty text area: a clear signal at another tone than the one the decoder listens at (T67.38a).
    pub tone_elsewhere: &'static str,
    pub rx_receiving_tip: &'static str,
    /// The TNC port is closed while the decoder runs: `✕ COM16: closed` (T39.46).
    pub tnc_closed_word: &'static str,
    /// The TNC port waits for the other side: `◐ COM16: waiting for N1MM`; also the state word in the settings.
    pub tnc_waiting_word: &'static str,
    /// Error banner button when no input device works: opens the Audio tab (T39.44).
    pub pick_input_btn: &'static str,
    /// Error banner button: opens the Audio tab of the settings (T39.44).
    pub audio_settings_btn: &'static str,
    /// Error banner button: opens the Decoder tab of the settings (T39.44).
    pub decoder_settings_btn: &'static str,
    /// The button of the error banner for a fault of the SDR.
    pub sdr_settings_btn: &'static str,
    /// Error banner button: closes the banner (Esc too) (T39.44).
    pub close_error_btn: &'static str,
    /// The short text of a missing audio input in the error banner (S-10).
    pub input_short: &'static str,
    /// Prefix of an error of the audio input's stream, in place of the engine's (T39.62).
    pub input_stream_error: &'static str,
    /// Short text: the audio input's buffer overran, samples were lost (T39.62).
    pub stream_overrun: &'static str,
    /// Short text: the audio input is busy (T39.62).
    pub stream_busy: &'static str,
    /// Short text: no permission to use the audio input (T39.62).
    pub stream_permission: &'static str,
    /// Shortcut line: Ctrl+Shift+C copies the newest callsign (T39.45).
    pub sc_copy_call: &'static str,
    pub sc_swap: &'static str,
    pub card_dx_listen_caption: &'static str,
    /// The switch of the reader of the callers on the DX card (the same setting as `dx_listen_label`).
    pub card_dx_read: &'static str,
    /// Caption of the measured listening place.
    pub card_dx_measured: &'static str,
    /// The place is not known.
    pub card_dx_unknown: &'static str,
    /// `{}` of the last `{}` answers have a place.
    pub card_dx_count: &'static str,
    /// The listening place moves to higher frequencies.
    pub card_dx_up: &'static str,
    /// ... to lower ones.
    pub card_dx_down: &'static str,
    /// ... stays.
    pub card_dx_steady: &'static str,
    /// Tooltip of the measured place.
    pub card_dx_measured_tip: &'static str,
    pub tab_sdr: &'static str,
    pub sdr_source: &'static str,
    pub sdr_src_card: &'static str,
    pub sdr_src_sdr: &'static str,
    pub sdr_receiver: &'static str,
    /// Beside the turning wheel while the receivers are looked for.
    pub sdr_searching: &'static str,
    /// In its place after the search: `{}` = the receivers it found; then what is still to do (`{}` = `sdr_source`, `sdr_src_sdr`).
    pub sdr_found: &'static str,
    pub sdr_found_pick: &'static str,
    pub sdr_found_source: &'static str,
    pub sdr_demo: &'static str,
    pub sdr_no_helper: &'static str,
    pub sdr_no_device: &'static str,
    /// The chosen receiver is not among those the helper sees: its name.
    pub sdr_not_seen: &'static str,
    /// The first opening of a receiver failed: its name and the words of the driver.
    pub sdr_not_opened: &'static str,
    /// The helper did not start, did not answer or has ended; `{}`: the technical words.
    pub sdr_helper_failed: &'static str,
    pub sdr_dial: &'static str,
    pub sdr_dial_tip: &'static str,
    pub sdr_dial_bad: &'static str,
    pub sdr_dial_unit: &'static str,
    pub sdr_rate: &'static str,
    pub sdr_rate_tip: &'static str,
    pub sdr_gain: &'static str,
    pub sdr_gain_keep: &'static str,
    pub sdr_device_agc: &'static str,
    pub sdr_follow_rig: &'static str,
    pub sdr_follow_rig_tip: &'static str,
    pub sdr_audio_agc: &'static str,
    pub sdr_antenna: &'static str,
    #[cfg_attr(not(debug_assertions), allow(dead_code))]
    pub sdr_helper: &'static str,
    #[cfg_attr(not(debug_assertions), allow(dead_code))]
    pub sdr_helper_default: &'static str,
    #[cfg_attr(not(debug_assertions), allow(dead_code))]
    pub sdr_driver_head: &'static str,
    #[cfg_attr(not(debug_assertions), allow(dead_code))]
    pub sdr_driver_warn: &'static str,
    #[cfg_attr(not(debug_assertions), allow(dead_code))]
    pub sdr_driver_confirm: &'static str,
    #[cfg_attr(not(debug_assertions), allow(dead_code))]
    pub sdr_driver_later: &'static str,
    pub sdr_link_connecting: &'static str,
    pub sdr_link_running: &'static str,
    pub sdr_link_stuck: &'static str,
    pub sdr_link_reconnecting: &'static str,
    pub sdr_link_ended: &'static str,
    /// The empty text area while a receiver is being opened.
    pub sdr_opening: &'static str,
    /// How long the sound of the receiver was lost, in seconds and in minutes; the number of frames is in the tooltip.
    pub sdr_lost: &'static str,
    pub sdr_lost_min: &'static str,
    pub sdr_lost_tip: &'static str,
    /// Holes come so often that callsigns are missing from the list.
    pub sdr_lossy: &'static str,
    pub sdr_rf: &'static str,
    pub sdr_rec: &'static str,
    pub sdr_rec_stop: &'static str,
    pub sdr_rec_state: &'static str,
    pub sdr_rec_tip: &'static str,
    pub sdr_status: &'static str,
    pub sdr_overload_tip: &'static str,
    /// A change the receiver refused (also said by the page when the bridge refuses); the reason is the driver's text.
    pub sdr_page_failed: &'static str,
    pub sdr_mode: &'static str,
    pub sdr_mode_receiver: &'static str,
    pub sdr_mode_band: &'static str,
    pub sdr_mode_tip: &'static str,
    pub sdr_max_tracks: &'static str,
    /// On hover over the number of decoders of the band mode: the automatic number of this computer and the largest one.
    pub sdr_max_tracks_tip: &'static str,
    pub band_centre: &'static str,
    pub band_centre_tip: &'static str,
    pub band_status: &'static str,
    /// In the status row of the band mode while the program has fewer decoders than the settings ask for, with their number.
    pub band_slow: &'static str,
    /// What the line above says on hover: the number asked for and the number in force.
    pub band_slow_tip: &'static str,
    /// What a zoomed picture of the band shows: two radio frequencies and the width, kHz.
    pub band_seen: &'static str,
    /// Over the sign of the station that is heard at the edge of the picture of the band: what a click does (its radio frequency, kHz).
    pub band_back_to: &'static str,
    pub band_listening: &'static str,
    pub band_listen_stop: &'static str,
    /// The listened station drifted out of the filter: where it is now, and the button that goes after it.
    pub band_moved: &'static str,
    pub band_follow: &'static str,
    /// Beside the line in the picture of the band where sound is missing: for how long.
    pub band_away: &'static str,
    pub band_click_tip: &'static str,
    pub band_volume: &'static str,
    pub band_empty: &'static str,
    pub band_stopped: &'static str,
    /// [`Strings::band_stopped`] while the next receiver is being opened.
    pub band_stopped_opening: &'static str,
    pub band_col_freq: &'static str,
    pub band_col_snr: &'static str,
    pub band_col_state: &'static str,
    pub band_col_text: &'static str,
    pub band_state_decoding: &'static str,
    pub band_state_ended: &'static str,
    pub band_state_skipped: &'static str,
    pub band_state_broken: &'static str,
}

/// Fills `{}` placeholders in `template` with `args`, in order; missing arguments leave the
/// placeholder as it is, extra arguments are ignored.
pub fn fill(template: &str, args: &[&str]) -> String {
    let mut out = String::with_capacity(template.len() + 16);
    let mut it = args.iter();
    let mut rest = template;
    while let Some(i) = rest.find("{}") {
        out.push_str(&rest[..i]);
        match it.next() {
            Some(a) => out.push_str(a),
            None => out.push_str("{}"),
        }
        rest = &rest[i + 2..];
    }
    out.push_str(rest);
    out
}

mod cs;
mod de;
mod en;
mod es;
mod fr;
mod it;
mod ja;
mod ko;
mod nl;
/// The texts of the languages: Polish and English are written by hand (the reference), the other fourteen are generated by
/// `tools/i18n/gen.py` from `tools/i18n/langs/`; every module fills every field of [`Strings`], so a missing text is a
/// compile error.
mod pl;
mod pt;
mod pt_br;
mod ru;
mod sv;
mod uk;
mod zh;

pub use cs::CS;
pub use de::DE;
pub use en::EN;
pub use es::ES;
pub use fr::FR;
pub use it::IT;
pub use ja::JA;
pub use ko::KO;
pub use nl::NL;
pub use pl::PL;
pub use pt::PT;
pub use pt_br::PT_BR;
pub use ru::RU;
pub use sv::SV;
pub use uk::UK;
pub use zh::ZH;

use std::sync::atomic::{AtomicU8, Ordering};

/// The language of the interface (T15.23; sixteen languages since 2026-11-30: Portuguese in the Brazilian and the European form).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Lang {
    /// Polish (the default).
    #[default]
    Pl,
    /// English.
    En,
    /// German.
    De,
    /// Spanish.
    Es,
    /// French.
    Fr,
    /// Italian.
    It,
    /// Portuguese as written in Brazil.
    PtBr,
    /// Portuguese as written in Portugal.
    Pt,
    /// Russian.
    Ru,
    /// Ukrainian.
    Uk,
    /// Czech.
    Cs,
    /// Dutch.
    Nl,
    /// Swedish.
    Sv,
    /// Japanese.
    Ja,
    /// Chinese (simplified).
    Zh,
    /// Korean.
    Ko,
}

impl Lang {
    /// All languages in the order of the list: Polish, English, then the others.
    pub const ALL: [Lang; 16] = [
        Lang::Pl,
        Lang::En,
        Lang::De,
        Lang::Es,
        Lang::Fr,
        Lang::It,
        Lang::PtBr,
        Lang::Pt,
        Lang::Ru,
        Lang::Uk,
        Lang::Cs,
        Lang::Nl,
        Lang::Sv,
        Lang::Ja,
        Lang::Zh,
        Lang::Ko,
    ];

    /// The language of a code stored in the settings or of a system locale name (`de`, `de_DE.UTF-8`, `zh-Hans`, `pt_BR`):
    /// the part before the first `_`, `-` or `.` decides; anything unknown is Polish (the settings default).
    pub fn parse(s: &str) -> Lang {
        Lang::from_locale(s).unwrap_or(Lang::Pl)
    }

    /// Like [`Lang::parse`], `None` for a name that is no supported language.
    pub fn from_locale(s: &str) -> Option<Lang> {
        let s = s.trim().to_ascii_lowercase();
        let mut parts = s.split(['_', '-', '.', '@', ':']);
        let head = parts.next().unwrap_or("");
        // `pt-BR` is the Brazilian texts, every other `pt…` (`pt`, `pt_PT`) the European ones
        if head == "pt" {
            return Some(if parts.next() == Some("br") {
                Lang::PtBr
            } else {
                Lang::Pt
            });
        }
        Lang::ALL.into_iter().find(|l| l.code() == head)
    }

    /// The value stored in the settings: the two-letter code (`zh` is simplified Chinese, `pt` the European
    /// Portuguese of the settings of earlier versions, `pt-BR` the Brazilian).
    pub fn code(self) -> &'static str {
        match self {
            Lang::Pl => "pl",
            Lang::En => "en",
            Lang::De => "de",
            Lang::Es => "es",
            Lang::Fr => "fr",
            Lang::It => "it",
            Lang::PtBr => "pt-BR",
            Lang::Pt => "pt",
            Lang::Ru => "ru",
            Lang::Uk => "uk",
            Lang::Cs => "cs",
            Lang::Nl => "nl",
            Lang::Sv => "sv",
            Lang::Ja => "ja",
            Lang::Zh => "zh",
            Lang::Ko => "ko",
        }
    }

    /// The name of the language in that language.
    pub fn name(self) -> &'static str {
        match self {
            Lang::Pl => "Polski",
            Lang::En => "English",
            Lang::De => "Deutsch",
            Lang::Es => "Español",
            Lang::Fr => "Français",
            Lang::It => "Italiano",
            Lang::PtBr => "Português (Brasil)",
            Lang::Pt => "Português (Portugal)",
            Lang::Ru => "Русский",
            Lang::Uk => "Українська",
            Lang::Cs => "Čeština",
            Lang::Nl => "Nederlands",
            Lang::Sv => "Svenska",
            Lang::Ja => "日本語",
            Lang::Zh => "中文（简体）",
            Lang::Ko => "한국어",
        }
    }

    /// The texts of this language.
    pub fn strings(self) -> &'static Strings {
        match self {
            Lang::Pl => &PL,
            Lang::En => &EN,
            Lang::De => &DE,
            Lang::Es => &ES,
            Lang::Fr => &FR,
            Lang::It => &IT,
            Lang::PtBr => &PT_BR,
            Lang::Pt => &PT,
            Lang::Ru => &RU,
            Lang::Uk => &UK,
            Lang::Cs => &CS,
            Lang::Nl => &NL,
            Lang::Sv => &SV,
            Lang::Ja => &JA,
            Lang::Zh => &ZH,
            Lang::Ko => &KO,
        }
    }

    /// True for the languages that write the decimal comma (all but English, Japanese, Chinese and Korean).
    pub fn decimal_comma(self) -> bool {
        !matches!(self, Lang::En | Lang::Ja | Lang::Zh | Lang::Ko)
    }

    /// The language the system speaks, or English: on Windows the locale name of the user (`GetUserDefaultLocaleName`,
    /// `crate::syslang`, decision 2026-11-30), then the locale variables (`LC_ALL`, `LC_MESSAGES`, `LANGUAGE`, `LANG`;
    /// the first that names a supported language), which are what Unix systems have. A language the program has no texts
    /// in gives English.
    pub fn detect() -> Lang {
        Lang::detect_with(
            |name| std::env::var(name).ok(),
            crate::syslang::system_locale_name,
            cfg!(windows),
        )
    }

    /// [`Lang::detect`] with the variables and the locale name given (tests); `locale_first` asks the locale name before
    /// the variables (Windows: a shell there may set `LANG` without the person having chosen it).
    pub fn detect_with(
        var: impl Fn(&str) -> Option<String>,
        locale_name: impl Fn() -> Option<String>,
        locale_first: bool,
    ) -> Lang {
        let from_locale = || locale_name().and_then(|n| crate::syslang::lang_of_locale_name(&n));
        let from_vars = || Lang::detect_vars(&var);
        let found = if locale_first {
            from_locale().or_else(from_vars)
        } else {
            from_vars().or_else(from_locale)
        };
        found.unwrap_or(Lang::En)
    }

    /// [`Lang::detect`] from the variables only, with the variables given (tests).
    #[cfg(test)]
    pub fn detect_from(var: impl Fn(&str) -> Option<String>) -> Lang {
        Lang::detect_vars(&var).unwrap_or(Lang::En)
    }

    fn detect_vars(var: &impl Fn(&str) -> Option<String>) -> Option<Lang> {
        for name in ["LC_ALL", "LC_MESSAGES", "LANGUAGE", "LANG"] {
            if let Some(v) = var(name) {
                // LANGUAGE is a list: de:en
                if let Some(l) = v.split(':').find_map(crate::syslang::lang_of_locale_name) {
                    return Some(l);
                }
            }
        }
        None
    }
}

static LANG: AtomicU8 = AtomicU8::new(0);

/// Sets the language of the window; the next frame draws with it (no restart).
pub fn set_lang(l: Lang) {
    // inside `with_lang` (tests) the language of the thread is set, not the global of the other tests
    #[cfg(test)]
    if TEST_LANG.with(|c| c.get().is_some()) {
        TEST_LANG.with(|c| c.set(Some(l)));
        return;
    }
    LANG.store(
        Lang::ALL.iter().position(|x| *x == l).unwrap_or(0) as u8,
        Ordering::Relaxed,
    );
}

#[cfg(test)]
thread_local! {
    /// The language of one test thread (tests run in parallel and the language is a global of the program).
    static TEST_LANG: std::cell::Cell<Option<Lang>> = const { std::cell::Cell::new(None) };
}

/// Runs `f` with `l` as the language of this thread only (tests).
#[cfg(test)]
pub fn with_lang<T>(l: Lang, f: impl FnOnce() -> T) -> T {
    let before = TEST_LANG.with(|c| c.replace(Some(l)));
    let out = f();
    TEST_LANG.with(|c| c.set(before));
    out
}

/// The language in use.
pub fn lang() -> Lang {
    #[cfg(test)]
    if let Some(l) = TEST_LANG.with(std::cell::Cell::get) {
        return l;
    }
    Lang::ALL
        .get(usize::from(LANG.load(Ordering::Relaxed)))
        .copied()
        .unwrap_or_default()
}

/// The texts in use.
pub fn s() -> &'static Strings {
    lang().strings()
}

impl Strings {
    /// Every text field with its name (the notes captions as `note_labels[i]`), for the tests
    /// that compare the languages.
    #[cfg(test)]
    pub fn all(&self) -> Vec<(String, &'static str)> {
        let mut v: Vec<(String, &'static str)> = vec![
            ("rule_unknown".to_string(), self.rule_unknown),
            ("rule_stamp".to_string(), self.rule_stamp),
            ("rule_stamp_no_date".to_string(), self.rule_stamp_no_date),
            ("rule_source".to_string(), self.rule_source),
            ("rule_multi_warn".to_string(), self.rule_multi_warn),
            ("card_exchange".to_string(), self.card_exchange),
            ("card_call".to_string(), self.card_call),
            ("card_rst".to_string(), self.card_rst),
            ("card_zone".to_string(), self.card_zone),
            ("card_serial".to_string(), self.card_serial),
            ("card_field".to_string(), self.card_field),
            ("card_power".to_string(), self.card_power),
            ("card_state".to_string(), self.card_state),
            ("card_exchange_none".to_string(), self.card_exchange_none),
            (
                "card_exchange_call_hint".to_string(),
                self.card_exchange_call_hint,
            ),
            ("card_swap".to_string(), self.card_swap),
            ("card_swap_tip".to_string(), self.card_swap_tip),
            ("card_swapped".to_string(), self.card_swapped),
            ("card_first".to_string(), self.card_first),
            ("card_first_tip".to_string(), self.card_first_tip),
            ("card_by_ear".to_string(), self.card_by_ear),
            ("card_from_list".to_string(), self.card_from_list),
            ("copied_from_list".to_string(), self.copied_from_list),
            ("card_previous".to_string(), self.card_previous),
            ("card_copy_tip".to_string(), self.card_copy_tip),
            ("card_zone_warn".to_string(), self.card_zone_warn),
            ("card_dx".to_string(), self.card_dx),
            ("card_dx_call".to_string(), self.card_dx_call),
            ("card_dx_listens".to_string(), self.card_dx_listens),
            (
                "card_dx_listens_none".to_string(),
                self.card_dx_listens_none,
            ),
            ("card_dx_rate".to_string(), self.card_dx_rate),
            ("card_dx_worked".to_string(), self.card_dx_worked),
            ("card_dx_free".to_string(), self.card_dx_free),
            ("card_dx_enter".to_string(), self.card_dx_enter),
            ("card_dx_suggest".to_string(), self.card_dx_suggest),
            ("card_dx_suggest_btn".to_string(), self.card_dx_suggest_btn),
            ("card_dx_tip".to_string(), self.card_dx_tip),
            ("ago_s".to_string(), self.ago_s),
            ("ago_min".to_string(), self.ago_min),
            ("card_notes".to_string(), self.card_notes),
            ("card_notes_tip".to_string(), self.card_notes_tip),
            ("notes_copy".to_string(), self.notes_copy),
            ("notes_new".to_string(), self.notes_new),
            ("notes_history".to_string(), self.notes_history),
            ("notes_edited_tip".to_string(), self.notes_edited_tip),
            ("sender_me".to_string(), self.sender_me),
            ("rec_interrupted".to_string(), self.rec_interrupted),
            ("zone_mismatch".to_string(), self.zone_mismatch),
            ("note_no_contest".to_string(), self.note_no_contest),
            ("note_catalogue".to_string(), self.note_catalogue),
            ("note_list_missing".to_string(), self.note_list_missing),
            ("note_list_error".to_string(), self.note_list_error),
            ("note_bad_dx_call".to_string(), self.note_bad_dx_call),
            ("catalogue_missing".to_string(), self.catalogue_missing),
            ("tnc_open_error".to_string(), self.tnc_open_error),
            ("tnc_write_error".to_string(), self.tnc_write_error),
            ("tnc_not_answering".to_string(), self.tnc_not_answering),
            ("tnc_previous_busy".to_string(), self.tnc_previous_busy),
            ("exch_zone".to_string(), self.exch_zone),
            ("exch_serial".to_string(), self.exch_serial),
            ("exch_list".to_string(), self.exch_list),
            ("exch_any".to_string(), self.exch_any),
            ("dec_classic".to_string(), self.dec_classic),
            ("dec_small".to_string(), self.dec_small),
            ("language_label".to_string(), self.language_label),
            ("device_default".to_string(), self.device_default),
            ("refresh".to_string(), self.refresh),
            ("start".to_string(), self.start),
            ("stop".to_string(), self.stop),
            ("record".to_string(), self.record),
            ("recording".to_string(), self.recording),
            ("context".to_string(), self.context),
            ("context_tip".to_string(), self.context_tip),
            (
                "context_needs_neural".to_string(),
                self.context_needs_neural,
            ),
            ("context_rolling".to_string(), self.context_rolling),
            ("context_rolling_tip".to_string(), self.context_rolling_tip),
            (
                "context_rolling_general_only".to_string(),
                self.context_rolling_general_only,
            ),
            (
                "context_rolling_needs_context".to_string(),
                self.context_rolling_needs_context,
            ),
            (
                "context_rolling_inactive".to_string(),
                self.context_rolling_inactive,
            ),
            ("context_rolling_iq".to_string(), self.context_rolling_iq),
            (
                "context_rolling_band".to_string(),
                self.context_rolling_band,
            ),
            (
                "context_rolling_hint".to_string(),
                self.context_rolling_hint,
            ),
            (
                "context_rolling_fixed".to_string(),
                self.context_rolling_fixed,
            ),
            (
                "context_rolling_no_lm".to_string(),
                self.context_rolling_no_lm,
            ),
            (
                "context_rolling_no_words".to_string(),
                self.context_rolling_no_words,
            ),
            ("second_opinion".to_string(), self.second_opinion),
            ("second_opinion_tip".to_string(), self.second_opinion_tip),
            ("second_opinion_cw".to_string(), self.second_opinion_cw),
            ("context_rtty".to_string(), self.context_rtty),
            ("second_opinion_hint".to_string(), self.second_opinion_hint),
            (
                "second_opinion_no_lm".to_string(),
                self.second_opinion_no_lm,
            ),
            ("later_sound".to_string(), self.later_sound),
            ("later_sound_tip".to_string(), self.later_sound_tip),
            ("later_sound_single".to_string(), self.later_sound_single),
            ("later_sound_needs".to_string(), self.later_sound_needs),
            ("second_opinion_band".to_string(), self.second_opinion_band),
            ("band_profile_old".to_string(), self.band_profile_old),
            ("band_rtty_contest".to_string(), self.band_rtty_contest),
            ("band_no_both".to_string(), self.band_no_both),
            (
                "second_opinion_band_hint".to_string(),
                self.second_opinion_band_hint,
            ),
            (
                "context_missing_file".to_string(),
                self.context_missing_file,
            ),
            ("tnc_port".to_string(), self.tnc_port),
            ("tnc_hint".to_string(), self.tnc_hint),
            ("tnc_tip".to_string(), self.tnc_tip),
            ("tut_title".to_string(), self.tut_title),
            ("tut_call_head".to_string(), self.tut_call_head),
            ("tut_call_text".to_string(), self.tut_call_text),
            ("tut_audio_head".to_string(), self.tut_audio_head),
            ("tut_audio_text".to_string(), self.tut_audio_text),
            ("tut_check".to_string(), self.tut_check),
            ("tut_check_stop".to_string(), self.tut_check_stop),
            ("tut_check_help".to_string(), self.tut_check_help),
            ("tut_mode_head".to_string(), self.tut_mode_head),
            ("tut_mode_text".to_string(), self.tut_mode_text),
            ("tut_where".to_string(), self.tut_where),
            ("tut_areas_head".to_string(), self.tut_areas_head),
            ("tut_areas_text".to_string(), self.tut_areas_text),
            ("tut_area_ragchew".to_string(), self.tut_area_ragchew),
            ("tut_area_contest".to_string(), self.tut_area_contest),
            ("tut_area_dx".to_string(), self.tut_area_dx),
            ("tut_marks_head".to_string(), self.tut_marks_head),
            ("tut_marks_text".to_string(), self.tut_marks_text),
            ("tut_marks_example".to_string(), self.tut_marks_example),
            ("tut_marks_grey".to_string(), self.tut_marks_grey),
            ("tut_marks_q".to_string(), self.tut_marks_q),
            ("tut_marks_orange".to_string(), self.tut_marks_orange),
            ("tut_marks_noise".to_string(), self.tut_marks_noise),
            ("tut_marks_purple".to_string(), self.tut_marks_purple),
            ("tut_next".to_string(), self.tut_next),
            ("tut_back".to_string(), self.tut_back),
            ("tut_done".to_string(), self.tut_done),
            ("tut_skip".to_string(), self.tut_skip),
            ("tut_skip_tip".to_string(), self.tut_skip_tip),
            ("tut_show_again".to_string(), self.tut_show_again),
            ("about_line".to_string(), self.about_line),
            ("tnc_ports_none".to_string(), self.tnc_ports_none),
            ("tnc_ports_failed".to_string(), self.tnc_ports_failed),
            ("tnc_single_only".to_string(), self.tnc_single_only),
            ("port_open".to_string(), self.port_open),
            ("model_dir_missing".to_string(), self.model_dir_missing),
            ("model_missing".to_string(), self.model_missing),
            ("custom".to_string(), self.custom),
            ("contest_label".to_string(), self.contest_label),
            ("unverified".to_string(), self.unverified),
            ("not_in_catalogue".to_string(), self.not_in_catalogue),
            ("catalogue_error".to_string(), self.catalogue_error),
            ("list_file_hint".to_string(), self.list_file_hint),
            ("dx_call_hint".to_string(), self.dx_call_hint),
            ("profile_reminder".to_string(), self.profile_reminder),
            ("settings_unreadable".to_string(), self.settings_unreadable),
            ("settings_held".to_string(), self.settings_held),
            (
                "settings_backup_note".to_string(),
                self.settings_backup_note,
            ),
            ("settings_save_error".to_string(), self.settings_save_error),
            ("time".to_string(), self.time),
            ("overruns".to_string(), self.overruns),
            ("overruns_tip".to_string(), self.overruns_tip),
            ("clear".to_string(), self.clear),
            ("uncertain_lt".to_string(), self.uncertain_lt),
            ("uncertain_tip".to_string(), self.uncertain_tip),
            ("unreadable_for".to_string(), self.unreadable_for),
            ("unreadable_tip".to_string(), self.unreadable_tip),
            ("marks_off_context".to_string(), self.marks_off_context),
            ("marks_off_lm".to_string(), self.marks_off_lm),
            ("marks_off_classic".to_string(), self.marks_off_classic),
            ("marks_off_book".to_string(), self.marks_off_book),
            (
                "marks_off_book_unreadable".to_string(),
                self.marks_off_book_unreadable,
            ),
            ("show_qso_notes".to_string(), self.show_qso_notes),
            ("show_qso_notes_tip".to_string(), self.show_qso_notes_tip),
            ("mode_single".to_string(), self.mode_single),
            ("mode_multi".to_string(), self.mode_multi),
            ("mode_tip".to_string(), self.mode_tip),
            ("status_mode".to_string(), self.status_mode),
            ("on_top_label".to_string(), self.on_top_label),
            ("on_top_tip".to_string(), self.on_top_tip),
            ("on_top_bar_tip".to_string(), self.on_top_bar_tip),
            ("calls_header".to_string(), self.calls_header),
            ("calls_wait".to_string(), self.calls_wait),
            ("none".to_string(), self.none),
            ("call_matches".to_string(), self.call_matches),
            ("col_hz".to_string(), self.col_hz),
            ("col_wpm".to_string(), self.col_wpm),
            ("col_text".to_string(), self.col_text),
            ("revised_fragment".to_string(), self.revised_fragment),
            ("settings_title".to_string(), self.settings_title),
            ("settings_close".to_string(), self.settings_close),
            ("settings_tip".to_string(), self.settings_tip),
            ("sc_start_stop".to_string(), self.sc_start_stop),
            ("sc_about".to_string(), self.sc_about),
            ("sc_clear".to_string(), self.sc_clear),
            ("sc_settings".to_string(), self.sc_settings),
            ("sc_area".to_string(), self.sc_area),
            ("sc_learn_lag".to_string(), self.sc_learn_lag),
            ("sc_learn_show".to_string(), self.sc_learn_show),
            ("sc_bar".to_string(), self.sc_bar),
            ("sc_mode".to_string(), self.sc_mode),
            ("sc_rtty".to_string(), self.sc_rtty),
            ("sc_on_top".to_string(), self.sc_on_top),
            ("sc_mark".to_string(), self.sc_mark),
            ("sc_mark_text".to_string(), self.sc_mark_text),
            ("sc_tune".to_string(), self.sc_tune),
            ("sc_tune_big".to_string(), self.sc_tune_big),
            ("sc_end".to_string(), self.sc_end),
            ("sc_sdr_dial".to_string(), self.sc_sdr_dial),
            ("sc_text_size".to_string(), self.sc_text_size),
            ("sc_wf_speed".to_string(), self.sc_wf_speed),
            ("sc_wf_zoom".to_string(), self.sc_wf_zoom),
            ("sc_wf_stop".to_string(), self.sc_wf_stop),
            ("sc_wf_step".to_string(), self.sc_wf_step),
            ("sc_wf_move".to_string(), self.sc_wf_move),
            ("sc_wf_back".to_string(), self.sc_wf_back),
            ("tab_audio".to_string(), self.tab_audio),
            ("tab_decoder".to_string(), self.tab_decoder),
            ("tab_context".to_string(), self.tab_context),
            ("tab_text".to_string(), self.tab_text),
            ("tab_n1mm".to_string(), self.tab_n1mm),
            ("tab_rig".to_string(), self.tab_rig),
            ("rig_source".to_string(), self.rig_source),
            ("rig_source_off".to_string(), self.rig_source_off),
            ("rig_source_manual".to_string(), self.rig_source_manual),
            ("rig_source_rigctld".to_string(), self.rig_source_rigctld),
            ("rig_source_flrig".to_string(), self.rig_source_flrig),
            ("rig_addr".to_string(), self.rig_addr),
            ("rig_addr_tip".to_string(), self.rig_addr_tip),
            ("rig_addr_remote".to_string(), self.rig_addr_remote),
            ("rig_manual".to_string(), self.rig_manual),
            ("rig_display".to_string(), self.rig_display),
            ("rig_display_signal".to_string(), self.rig_display_signal),
            ("rig_display_carrier".to_string(), self.rig_display_carrier),
            ("rig_pitch".to_string(), self.rig_pitch),
            ("rig_tune".to_string(), self.rig_tune),
            ("rig_tune_tip".to_string(), self.rig_tune_tip),
            ("rig_axis_rf".to_string(), self.rig_axis_rf),
            ("rig_status_qrg".to_string(), self.rig_status_qrg),
            ("rig_status_stale".to_string(), self.rig_status_stale),
            ("rig_status_tx".to_string(), self.rig_status_tx),
            ("rig_status_error".to_string(), self.rig_status_error),
            ("menu_tune_radio".to_string(), self.menu_tune_radio),
            ("menu_tune_sdr".to_string(), self.menu_tune_sdr),
            ("rig_tuning".to_string(), self.rig_tuning),
            ("rig_refuse_off".to_string(), self.rig_refuse_off),
            ("rig_refuse_source".to_string(), self.rig_refuse_source),
            ("rig_refuse_stale".to_string(), self.rig_refuse_stale),
            ("rig_refuse_tx".to_string(), self.rig_refuse_tx),
            ("rig_refuse_ptt".to_string(), self.rig_refuse_ptt),
            ("rig_refuse_range".to_string(), self.rig_refuse_range),
            ("sc_tune_next".to_string(), self.sc_tune_next),
            ("sc_tune_back".to_string(), self.sc_tune_back),
            ("rig_refuse_home".to_string(), self.rig_refuse_home),
            (
                "rig_refuse_home_band".to_string(),
                self.rig_refuse_home_band,
            ),
            (
                "rig_refuse_home_hidden".to_string(),
                self.rig_refuse_home_hidden,
            ),
            ("rig_refuse_target".to_string(), self.rig_refuse_target),
            ("rig_refuse_heard".to_string(), self.rig_refuse_heard),
            ("rig_refuse_hidden".to_string(), self.rig_refuse_hidden),
            ("rig_refuse_file".to_string(), self.rig_refuse_file),
            ("rig_refuse_changed".to_string(), self.rig_refuse_changed),
            ("rig_source_n1mm".to_string(), self.rig_source_n1mm),
            ("rig_tune_n1mm".to_string(), self.rig_tune_n1mm),
            (
                "rig_refuse_n1mm_radio".to_string(),
                self.rig_refuse_n1mm_radio,
            ),
            ("rig_n1mm_changed".to_string(), self.rig_n1mm_changed),
            ("rig_tune_n1mm_note".to_string(), self.rig_tune_n1mm_note),
            ("n1mm_enable".to_string(), self.n1mm_enable),
            ("n1mm_tip".to_string(), self.n1mm_tip),
            ("n1mm_port".to_string(), self.n1mm_port),
            ("n1mm_howto".to_string(), self.n1mm_howto),
            ("n1mm_key_note".to_string(), self.n1mm_key_note),
            ("n1mm_waiting".to_string(), self.n1mm_waiting),
            ("n1mm_no_radio".to_string(), self.n1mm_no_radio),
            ("n1mm_unreadable".to_string(), self.n1mm_unreadable),
            ("n1mm_busy_help".to_string(), self.n1mm_busy_help),
            ("n1mm_use".to_string(), self.n1mm_use),
            ("n1mm_ok".to_string(), self.n1mm_ok),
            ("n1mm_busy".to_string(), self.n1mm_busy),
            ("n1mm_failed".to_string(), self.n1mm_failed),
            ("n1mm_follow".to_string(), self.n1mm_follow),
            ("n1mm_follow_tip".to_string(), self.n1mm_follow_tip),
            ("n1mm_close".to_string(), self.n1mm_close),
            ("n1mm_close_tip".to_string(), self.n1mm_close_tip),
            ("n1mm_no_rig".to_string(), self.n1mm_no_rig),
            ("n1mm_log".to_string(), self.n1mm_log),
            ("worked_tip".to_string(), self.worked_tip),
            ("logged_second".to_string(), self.logged_second),
            ("logged_second_tip".to_string(), self.logged_second_tip),
            ("next_worked".to_string(), self.next_worked),
            (
                "n1mm_contest_unknown".to_string(),
                self.n1mm_contest_unknown,
            ),
            ("check_target".to_string(), self.check_target),
            ("check_other".to_string(), self.check_other),
            ("check_silence".to_string(), self.check_silence),
            ("check_unknown".to_string(), self.check_unknown),
            ("rig_refuse_band".to_string(), self.rig_refuse_band),
            (
                "rig_refuse_other_band".to_string(),
                self.rig_refuse_other_band,
            ),
            ("rig_refuse_soon".to_string(), self.rig_refuse_soon),
            ("rig_tune_failed".to_string(), self.rig_tune_failed),
            ("spots_title".to_string(), self.spots_title),
            ("spots_enable".to_string(), self.spots_enable),
            ("spots_tip".to_string(), self.spots_tip),
            ("spots_port".to_string(), self.spots_port),
            ("spots_port_tip".to_string(), self.spots_port_tip),
            ("spots_provisional".to_string(), self.spots_provisional),
            ("spots_category".to_string(), self.spots_category),
            ("spots_no_call".to_string(), self.spots_no_call),
            ("spots_no_qrg".to_string(), self.spots_no_qrg),
            ("spots_bar".to_string(), self.spots_bar),
            ("spots_busy".to_string(), self.spots_busy),
            ("spots_wait_live".to_string(), self.spots_wait_live),
            ("spots_demo".to_string(), self.spots_demo),
            ("spots_bar_short".to_string(), self.spots_bar_short),
            ("spots_bar_wait".to_string(), self.spots_bar_wait),
            ("spots_bar_demo".to_string(), self.spots_bar_demo),
            ("spots_busy_help".to_string(), self.spots_busy_help),
            ("spots_failed".to_string(), self.spots_failed),
            ("spots_howto".to_string(), self.spots_howto),
            ("input_device".to_string(), self.input_device),
            ("wav_file".to_string(), self.wav_file),
            ("drop_hint".to_string(), self.drop_hint),
            ("mode_rtty".to_string(), self.mode_rtty),
            ("rtty_heading".to_string(), self.rtty_heading),
            ("rtty_shift".to_string(), self.rtty_shift),
            ("rtty_baud".to_string(), self.rtty_baud),
            ("rtty_reverse".to_string(), self.rtty_reverse),
            ("rtty_usos".to_string(), self.rtty_usos),
            ("rtty_usos_tip".to_string(), self.rtty_usos_tip),
            ("rtty_context".to_string(), self.rtty_context),
            ("rtty_context_tip".to_string(), self.rtty_context_tip),
            ("status_rtty_baud".to_string(), self.status_rtty_baud),
            ("afc".to_string(), self.afc),
            ("capture_range".to_string(), self.capture_range),
            ("decoder_multi_label".to_string(), self.decoder_multi_label),
            ("max_channels".to_string(), self.max_channels),
            ("models_dir".to_string(), self.models_dir),
            ("context_files".to_string(), self.context_files),
            ("lm_path".to_string(), self.lm_path),
            ("scp_path".to_string(), self.scp_path),
            ("active_calls".to_string(), self.active_calls),
            ("active_calls_one".to_string(), self.active_calls_one),
            ("active_calls_bad".to_string(), self.active_calls_bad),
            ("cty_path".to_string(), self.cty_path),
            ("lm_weight".to_string(), self.lm_weight),
            ("call_bonus".to_string(), self.call_bonus),
            ("text_size".to_string(), self.text_size),
            ("theme_label".to_string(), self.theme_label),
            ("theme_dark".to_string(), self.theme_dark),
            ("theme_light".to_string(), self.theme_light),
            ("theme_system".to_string(), self.theme_system),
            ("rx_divider".to_string(), self.rx_divider),
            ("card_alt".to_string(), self.card_alt),
            (
                "marks_off_book_status".to_string(),
                self.marks_off_book_status,
            ),
            (
                "marks_off_book_short".to_string(),
                self.marks_off_book_short,
            ),
            (
                "marks_off_book_unreadable_short".to_string(),
                self.marks_off_book_unreadable_short,
            ),
            ("input_locked_hint".to_string(), self.input_locked_hint),
            ("text_time_label".to_string(), self.text_time_label),
            ("assisted_tag".to_string(), self.assisted_tag),
            ("wf_brightness_label".to_string(), self.wf_brightness_label),
            ("wf_brightness_tip".to_string(), self.wf_brightness_tip),
            ("wf_auto_label".to_string(), self.wf_auto_label),
            ("wf_auto_tip".to_string(), self.wf_auto_tip),
            ("wf_orient_label".to_string(), self.wf_orient_label),
            ("wf_orient_vertical".to_string(), self.wf_orient_vertical),
            (
                "wf_orient_horizontal".to_string(),
                self.wf_orient_horizontal,
            ),
            ("shortcuts_heading".to_string(), self.shortcuts_heading),
            ("tnc_state_closed".to_string(), self.tnc_state_closed),
            ("tnc_state_off".to_string(), self.tnc_state_off),
            ("tnc_state_connected".to_string(), self.tnc_state_connected),
            (
                "tnc_state_disconnected".to_string(),
                self.tnc_state_disconnected,
            ),
            ("tnc_state_error".to_string(), self.tnc_state_error),
            ("tnc_connect".to_string(), self.tnc_connect),
            ("tnc_disconnect".to_string(), self.tnc_disconnect),
            ("tnc_button_tip".to_string(), self.tnc_button_tip),
            ("tnc_help".to_string(), self.tnc_help),
            ("tnc_second".to_string(), self.tnc_second),
            ("input_label".to_string(), self.input_label),
            ("input_file".to_string(), self.input_file),
            ("model_label".to_string(), self.model_label),
            ("model_classic".to_string(), self.model_classic),
            ("tnc_status".to_string(), self.tnc_status),
            ("interface_error".to_string(), self.interface_error),
            ("engine_error".to_string(), self.engine_error),
            ("decoder_failed_note".to_string(), self.decoder_failed_note),
            (
                "state_decoder_failed".to_string(),
                self.state_decoder_failed,
            ),
            ("sound_lost_note".to_string(), self.sound_lost_note),
            ("no_wpm".to_string(), self.no_wpm),
            ("wpm_unit".to_string(), self.wpm_unit),
            ("profile_tip".to_string(), self.profile_tip),
            ("replay_btn".to_string(), self.replay_btn),
            ("replay_tip".to_string(), self.replay_tip),
            ("replay_title".to_string(), self.replay_title),
            ("replay_list".to_string(), self.replay_list),
            ("replay_live".to_string(), self.replay_live),
            ("replay_none".to_string(), self.replay_none),
            ("replay_local".to_string(), self.replay_local),
            ("replay_open".to_string(), self.replay_open),
            ("replay_open_hint".to_string(), self.replay_open_hint),
            ("replay_file".to_string(), self.replay_file),
            ("replay_write_failed".to_string(), self.replay_write_failed),
            ("replay_file_hint".to_string(), self.replay_file_hint),
            ("replay_copy_path".to_string(), self.replay_copy_path),
            ("replay_going_on".to_string(), self.replay_going_on),
            ("sc_replay".to_string(), self.sc_replay),
            ("cq_title".to_string(), self.cq_title),
            ("cq_tip".to_string(), self.cq_tip),
            ("cq_quiet".to_string(), self.cq_quiet),
            ("cq_up".to_string(), self.cq_up),
            ("cq_down".to_string(), self.cq_down),
            ("cq_beside".to_string(), self.cq_beside),
            ("cq_no_near".to_string(), self.cq_no_near),
            ("cq_weak".to_string(), self.cq_weak),
            ("cq_strong".to_string(), self.cq_strong),
            ("cq_ask".to_string(), self.cq_ask),
            ("cq_early".to_string(), self.cq_early),
            ("cq_early_why".to_string(), self.cq_early_why),
            ("cq_crowd".to_string(), self.cq_crowd),
            ("cq_crowd_why".to_string(), self.cq_crowd_why),
            ("cq_no_segment".to_string(), self.cq_no_segment),
            ("cq_here".to_string(), self.cq_here),
            ("cq_here_busy".to_string(), self.cq_here_busy),
            ("cq_here_sdr".to_string(), self.cq_here_sdr),
            ("cq_tuned".to_string(), self.cq_tuned),
            ("cq_tuned_ask".to_string(), self.cq_tuned_ask),
            ("cq_back".to_string(), self.cq_back),
            ("cq_more".to_string(), self.cq_more),
            ("cq_live".to_string(), self.cq_live),
            ("cq_unsure".to_string(), self.cq_unsure),
            ("cq_changed".to_string(), self.cq_changed),
            ("cq_here_none".to_string(), self.cq_here_none),
            ("cq_here_early".to_string(), self.cq_here_early),
            ("cq_here_tx".to_string(), self.cq_here_tx),
            ("cq_here_no_near".to_string(), self.cq_here_no_near),
            ("cq_filter".to_string(), self.cq_filter),
            ("cq_ask_rtty".to_string(), self.cq_ask_rtty),
            ("cq_tuned_busy".to_string(), self.cq_tuned_busy),
            ("cq_quiet_least".to_string(), self.cq_quiet_least),
            ("cq_refuse_segment".to_string(), self.cq_refuse_segment),
            ("cq_refuse_band".to_string(), self.cq_refuse_band),
            ("sc_cq".to_string(), self.sc_cq),
            ("alert_exact".to_string(), self.alert_exact),
            ("alert_near".to_string(), self.alert_near),
            ("alert_partial".to_string(), self.alert_partial),
            ("alert_dismiss".to_string(), self.alert_dismiss),
            ("alert_show".to_string(), self.alert_show),
            ("alert_line".to_string(), self.alert_line),
            ("quoted".to_string(), self.quoted),
            ("alerts_header".to_string(), self.alerts_header),
            ("alert_hist_tip".to_string(), self.alert_hist_tip),
            ("tab_mycall".to_string(), self.tab_mycall),
            ("tab_session".to_string(), self.tab_session),
            ("session_log_label".to_string(), self.session_log_label),
            ("session_log_tip".to_string(), self.session_log_tip),
            ("session_audio_label".to_string(), self.session_audio_label),
            ("session_audio_help".to_string(), self.session_audio_help),
            ("session_dir_label".to_string(), self.session_dir_label),
            ("session_dir_hint".to_string(), self.session_dir_hint),
            ("session_keep_label".to_string(), self.session_keep_label),
            ("session_keep_help".to_string(), self.session_keep_help),
            ("session_help".to_string(), self.session_help),
            ("marked".to_string(), self.marked),
            ("marked_no_log".to_string(), self.marked_no_log),
            ("mark_title".to_string(), self.mark_title),
            ("mark_prompt".to_string(), self.mark_prompt),
            ("mark_ok".to_string(), self.mark_ok),
            ("mark_margin_tip".to_string(), self.mark_margin_tip),
            ("mark_line".to_string(), self.mark_line),
            ("mark_btn".to_string(), self.mark_btn),
            ("mark_btn_tip".to_string(), self.mark_btn_tip),
            ("no_text_yet".to_string(), self.no_text_yet),
            ("my_call_label".to_string(), self.my_call_label),
            ("my_call_invite".to_string(), self.my_call_invite),
            ("my_call_tip".to_string(), self.my_call_tip),
            ("my_call_hint".to_string(), self.my_call_hint),
            ("my_call_help".to_string(), self.my_call_help),
            ("my_call_invalid".to_string(), self.my_call_invalid),
            ("alert_near_label".to_string(), self.alert_near_label),
            ("alert_partial_label".to_string(), self.alert_partial_label),
            (
                "alert_attention_label".to_string(),
                self.alert_attention_label,
            ),
            ("alert_sound_label".to_string(), self.alert_sound_label),
            ("alert_volume_label".to_string(), self.alert_volume_label),
            ("alert_device_label".to_string(), self.alert_device_label),
            ("alert_test".to_string(), self.alert_test),
            ("alert_sound_help".to_string(), self.alert_sound_help),
            ("sound_error".to_string(), self.sound_error),
            ("channel_label".to_string(), self.channel_label),
            ("click_listen_tip".to_string(), self.click_listen_tip),
            ("menu_listen".to_string(), self.menu_listen),
            ("menu_copy_freq".to_string(), self.menu_copy_freq),
            ("menu_zoom_here".to_string(), self.menu_zoom_here),
            ("meter_tip".to_string(), self.meter_tip),
            ("overload".to_string(), self.overload),
            ("wf_range_label".to_string(), self.wf_range_label),
            ("wf_range_tip".to_string(), self.wf_range_tip),
            ("no_text".to_string(), self.no_text),
            ("compact_back_tip".to_string(), self.compact_back_tip),
            ("compact_tip".to_string(), self.compact_tip),
            ("compact_btn".to_string(), self.compact_btn),
            ("compact_back_btn".to_string(), self.compact_back_btn),
            ("ws_ragchew".to_string(), self.ws_ragchew),
            ("ws_contest".to_string(), self.ws_contest),
            ("ws_dx".to_string(), self.ws_dx),
            ("ws_learn".to_string(), self.ws_learn),
            ("ws_learn_name".to_string(), self.ws_learn_name),
            ("learn_unit_chars".to_string(), self.learn_unit_chars),
            ("learn_unit_words".to_string(), self.learn_unit_words),
            ("learn_unit_blind".to_string(), self.learn_unit_blind),
            (
                "learn_unit_blind_tip".to_string(),
                self.learn_unit_blind_tip,
            ),
            ("learn_lag".to_string(), self.learn_lag),
            ("learn_show_all".to_string(), self.learn_show_all),
            ("learn_mask".to_string(), self.learn_mask),
            ("learn_keybar".to_string(), self.learn_keybar),
            ("learn_keybar_tip".to_string(), self.learn_keybar_tip),
            ("stations_title".to_string(), self.stations_title),
            ("stations_tip".to_string(), self.stations_tip),
            ("stations_level".to_string(), self.stations_level),
            (
                "stations_level_beginner".to_string(),
                self.stations_level_beginner,
            ),
            (
                "stations_level_intermediate".to_string(),
                self.stations_level_intermediate,
            ),
            (
                "stations_level_advanced".to_string(),
                self.stations_level_advanced,
            ),
            ("stations_levels_tip".to_string(), self.stations_levels_tip),
            ("stations_max_wpm".to_string(), self.stations_max_wpm),
            ("stations_min_snr".to_string(), self.stations_min_snr),
            ("stations_ok".to_string(), self.stations_ok),
            ("stations_borderline".to_string(), self.stations_borderline),
            ("stations_hard".to_string(), self.stations_hard),
            ("stations_why_tempo".to_string(), self.stations_why_tempo),
            (
                "stations_why_strength".to_string(),
                self.stations_why_strength,
            ),
            ("stations_why_ok".to_string(), self.stations_why_ok),
            ("stations_reach_ok".to_string(), self.stations_reach_ok),
            ("stations_reach_fast".to_string(), self.stations_reach_fast),
            ("stations_reach_weak".to_string(), self.stations_reach_weak),
            ("stations_reach_both".to_string(), self.stations_reach_both),
            (
                "stations_why_unknown".to_string(),
                self.stations_why_unknown,
            ),
            ("stations_none".to_string(), self.stations_none),
            ("radar_title".to_string(), self.radar_title),
            ("radar_tip".to_string(), self.radar_tip),
            ("radar_collapse".to_string(), self.radar_collapse),
            ("radar_expand".to_string(), self.radar_expand),
            ("exchange_collapse".to_string(), self.exchange_collapse),
            ("exchange_expand".to_string(), self.exchange_expand),
            ("radar_summary".to_string(), self.radar_summary),
            ("radar_map_label".to_string(), self.radar_map_label),
            ("wf_labels_sr".to_string(), self.wf_labels_sr),
            ("radar_live".to_string(), self.radar_live),
            ("radar_recent".to_string(), self.radar_recent),
            ("radar_old".to_string(), self.radar_old),
            ("radar_stopped".to_string(), self.radar_stopped),
            ("radar_closed".to_string(), self.radar_closed),
            ("radar_phase_cq".to_string(), self.radar_phase_cq),
            (
                "radar_phase_exchange".to_string(),
                self.radar_phase_exchange,
            ),
            ("radar_phase_repeat".to_string(), self.radar_phase_repeat),
            ("radar_phase_closing".to_string(), self.radar_phase_closing),
            ("radar_phase_none".to_string(), self.radar_phase_none),
            ("radar_fact".to_string(), self.radar_fact),
            ("radar_guess".to_string(), self.radar_guess),
            ("radar_src_words".to_string(), self.radar_src_words),
            ("radar_src_automaton".to_string(), self.radar_src_automaton),
            ("radar_src_station".to_string(), self.radar_src_station),
            ("radar_ongoing".to_string(), self.radar_ongoing),
            ("radar_call_unsure".to_string(), self.radar_call_unsure),
            ("radar_doubt".to_string(), self.radar_doubt),
            ("radar_level_tip".to_string(), self.radar_level_tip),
            ("sap_own_tempo".to_string(), self.sap_own_tempo),
            ("sap_own_tempo_tip".to_string(), self.sap_own_tempo_tip),
            ("sap_strategy".to_string(), self.sap_strategy),
            ("sap_strategy_easy".to_string(), self.sap_strategy_easy),
            ("sap_strategy_fast".to_string(), self.sap_strategy_fast),
            ("sap_strategy_quiet".to_string(), self.sap_strategy_quiet),
            ("sap_strategy_tip".to_string(), self.sap_strategy_tip),
            ("sap_group_window".to_string(), self.sap_group_window),
            ("sap_group_prepare".to_string(), self.sap_group_prepare),
            ("sap_group_watch".to_string(), self.sap_group_watch),
            ("sap_r_cq_ended".to_string(), self.sap_r_cq_ended),
            ("sap_r_cq_going".to_string(), self.sap_r_cq_going),
            ("sap_r_ending".to_string(), self.sap_r_ending),
            ("sap_r_exchange".to_string(), self.sap_r_exchange),
            ("sap_r_repeat".to_string(), self.sap_r_repeat),
            ("sap_r_tempo_ok".to_string(), self.sap_r_tempo_ok),
            ("sap_r_tempo_fast".to_string(), self.sap_r_tempo_fast),
            ("sap_r_tempo_slow".to_string(), self.sap_r_tempo_slow),
            ("sap_r_strong".to_string(), self.sap_r_strong),
            ("sap_r_weak".to_string(), self.sap_r_weak),
            ("sap_r_text_clean".to_string(), self.sap_r_text_clean),
            ("sap_r_cq_repeat".to_string(), self.sap_r_cq_repeat),
            ("sap_r_call_sure".to_string(), self.sap_r_call_sure),
            ("sap_r_call_unsure".to_string(), self.sap_r_call_unsure),
            ("sap_r_call_none".to_string(), self.sap_r_call_none),
            ("sap_r_doubt".to_string(), self.sap_r_doubt),
            ("sap_r_no_data".to_string(), self.sap_r_no_data),
            ("sap_window_left".to_string(), self.sap_window_left),
            ("sap_settings".to_string(), self.sap_settings),
            ("bar_next".to_string(), self.bar_next),
            (
                "card_exchange_contest_hint".to_string(),
                self.card_exchange_contest_hint,
            ),
            ("sap_q_lost".to_string(), self.sap_q_lost),
            ("sap_q_next".to_string(), self.sap_q_next),
            ("sap_q_pin".to_string(), self.sap_q_pin),
            ("sap_q_unpin".to_string(), self.sap_q_unpin),
            ("sap_q_skip".to_string(), self.sap_q_skip),
            ("sap_q_listen".to_string(), self.sap_q_listen),
            ("sap_q_back".to_string(), self.sap_q_back),
            ("next_title".to_string(), self.next_title),
            ("next_none".to_string(), self.next_none),
            ("next_empty".to_string(), self.next_empty),
            ("next_heard".to_string(), self.next_heard),
            ("next_card".to_string(), self.next_card),
            ("next_free_waiting".to_string(), self.next_free_waiting),
            ("next_free_cq".to_string(), self.next_free_cq),
            ("next_free_repeats".to_string(), self.next_free_repeats),
            ("next_free_ending".to_string(), self.next_free_ending),
            ("next_free_busy".to_string(), self.next_free_busy),
            ("next_free_unknown".to_string(), self.next_free_unknown),
            ("bar_free".to_string(), self.bar_free),
            ("bar_busy".to_string(), self.bar_busy),
            ("next_away".to_string(), self.next_away),
            ("next_away_cq".to_string(), self.next_away_cq),
            ("next_away_tip".to_string(), self.next_away_tip),
            ("next_tune".to_string(), self.next_tune),
            ("here_radio".to_string(), self.here_radio),
            ("here_checking".to_string(), self.here_checking),
            ("here_target".to_string(), self.here_target),
            ("here_other".to_string(), self.here_other),
            ("here_other_who".to_string(), self.here_other_who),
            ("here_busy".to_string(), self.here_busy),
            ("here_silence".to_string(), self.here_silence),
            ("ears_title".to_string(), self.ears_title),
            ("ears_enable".to_string(), self.ears_enable),
            ("ears_tip".to_string(), self.ears_tip),
            ("ears_main".to_string(), self.ears_main),
            ("ears_pick".to_string(), self.ears_pick),
            ("ears_wait".to_string(), self.ears_wait),
            ("ears_wait_rx".to_string(), self.ears_wait_rx),
            ("ears_run".to_string(), self.ears_run),
            ("ears_clock".to_string(), self.ears_clock),
            ("ears_clock_new".to_string(), self.ears_clock_new),
            ("ears_clock_forget".to_string(), self.ears_clock_forget),
            (
                "ears_clock_forget_tip".to_string(),
                self.ears_clock_forget_tip,
            ),
            ("ears_listen".to_string(), self.ears_listen),
            ("ears_off".to_string(), self.ears_off),
            ("ears_fail".to_string(), self.ears_fail),
            ("ears_card_off".to_string(), self.ears_card_off),
            ("ears_card_off_tip".to_string(), self.ears_card_off_tip),
            ("ears_unchecked".to_string(), self.ears_unchecked),
            ("ears_quiet".to_string(), self.ears_quiet),
            ("ears_category".to_string(), self.ears_category),
            ("ears_rig".to_string(), self.ears_rig),
            ("ears_row_tip".to_string(), self.ears_row_tip),
            ("ears_signals".to_string(), self.ears_signals),
            ("ears_over".to_string(), self.ears_over),
            ("ears_locked".to_string(), self.ears_locked),
            ("here_unknown".to_string(), self.here_unknown),
            ("sap_q_tip".to_string(), self.sap_q_tip),
            ("sc_sap_next".to_string(), self.sc_sap_next),
            ("sc_sap_pin".to_string(), self.sc_sap_pin),
            ("sc_sap_skip".to_string(), self.sc_sap_skip),
            ("sc_sap_listen".to_string(), self.sc_sap_listen),
            ("sc_sap_back".to_string(), self.sc_sap_back),
            ("fc_setting".to_string(), self.fc_setting),
            ("fc_setting_tip".to_string(), self.fc_setting_tip),
            ("fc_label".to_string(), self.fc_label),
            ("fc_tip".to_string(), self.fc_tip),
            ("mg_title".to_string(), self.mg_title),
            ("mg_hint".to_string(), self.mg_hint),
            ("mg_sel".to_string(), self.mg_sel),
            ("mg_confirm".to_string(), self.mg_confirm),
            ("mg_play".to_string(), self.mg_play),
            ("mg_stop".to_string(), self.mg_stop),
            ("mg_tone".to_string(), self.mg_tone),
            ("mg_tone_tip".to_string(), self.mg_tone_tip),
            ("mg_original".to_string(), self.mg_original),
            ("mg_reread".to_string(), self.mg_reread),
            ("mg_reading".to_string(), self.mg_reading),
            ("mg_empty".to_string(), self.mg_empty),
            ("mg_close".to_string(), self.mg_close),
            ("mg_keys".to_string(), self.mg_keys),
            ("mg_ref_time".to_string(), self.mg_ref_time),
            ("mg_ref_band".to_string(), self.mg_ref_band),
            ("mg_ref_expired".to_string(), self.mg_ref_expired),
            ("mg_ref_nosound".to_string(), self.mg_ref_nosound),
            ("mg_no_monitor".to_string(), self.mg_no_monitor),
            ("sc_magnify".to_string(), self.sc_magnify),
            ("sc_file_pause".to_string(), self.sc_file_pause),
            ("file_pause_tip".to_string(), self.file_pause_tip),
            ("start_file_tip".to_string(), self.start_file_tip),
            ("radar_idle".to_string(), self.radar_idle),
            ("glossary".to_string(), self.glossary),
            ("learn_tip".to_string(), self.learn_tip),
            ("learn_monitor".to_string(), self.learn_monitor),
            ("learn_monitor_tip".to_string(), self.learn_monitor_tip),
            ("learn_file_nosound".to_string(), self.learn_file_nosound),
            (
                "learn_file_nosound_repeats".to_string(),
                self.learn_file_nosound_repeats,
            ),
            ("learn_replay_quiet".to_string(), self.learn_replay_quiet),
            ("learn_volume".to_string(), self.learn_volume),
            ("learn_tone".to_string(), self.learn_tone),
            ("learn_tone_tip".to_string(), self.learn_tone_tip),
            ("learn_output".to_string(), self.learn_output),
            ("learn_replay_tip".to_string(), self.learn_replay_tip),
            ("learn_replay_word".to_string(), self.learn_replay_word),
            ("learn_pause".to_string(), self.learn_pause),
            ("learn_resume".to_string(), self.learn_resume),
            ("learn_live".to_string(), self.learn_live),
            ("learn_loop".to_string(), self.learn_loop),
            ("learn_loop_tip".to_string(), self.learn_loop_tip),
            ("learn_loop_hidden".to_string(), self.learn_loop_hidden),
            ("learn_quiz".to_string(), self.learn_quiz),
            ("learn_quiz_tip".to_string(), self.learn_quiz_tip),
            ("quiz_title".to_string(), self.quiz_title),
            ("quiz_right".to_string(), self.quiz_right),
            ("quiz_wrong".to_string(), self.quiz_wrong),
            ("quiz_chosen".to_string(), self.quiz_chosen),
            ("quiz_close".to_string(), self.quiz_close),
            ("learn_speed".to_string(), self.learn_speed),
            ("learn_speed_tip".to_string(), self.learn_speed_tip),
            ("learn_behind_tip".to_string(), self.learn_behind_tip),
            ("learn_monitor_error".to_string(), self.learn_monitor_error),
            ("sc_learn_replay".to_string(), self.sc_learn_replay),
            ("sc_learn_word".to_string(), self.sc_learn_word),
            ("sc_learn_pause".to_string(), self.sc_learn_pause),
            ("sc_learn_live".to_string(), self.sc_learn_live),
            ("sc_learn_loop".to_string(), self.sc_learn_loop),
            ("sc_learn_quiz".to_string(), self.sc_learn_quiz),
            ("learn_origin".to_string(), self.learn_origin),
            ("learn_origin_tip".to_string(), self.learn_origin_tip),
            ("learn_origin_hint".to_string(), self.learn_origin_hint),
            (
                "learn_origin_hint_tip".to_string(),
                self.learn_origin_hint_tip,
            ),
            ("learn_origin_line".to_string(), self.learn_origin_line),
            (
                "learn_origin_hint_line".to_string(),
                self.learn_origin_hint_line,
            ),
            ("learn_repeats".to_string(), self.learn_repeats),
            ("learn_repeats_tip".to_string(), self.learn_repeats_tip),
            ("learn_repeat_line".to_string(), self.learn_repeat_line),
            (
                "learn_repeat_held_line".to_string(),
                self.learn_repeat_held_line,
            ),
            ("learn_trace".to_string(), self.learn_trace),
            ("learn_trace_tip".to_string(), self.learn_trace_tip),
            ("learn_trace_legend".to_string(), self.learn_trace_legend),
            ("learn_trace_hover".to_string(), self.learn_trace_hover),
            ("learn_hand".to_string(), self.learn_hand),
            ("learn_hand_tip".to_string(), self.learn_hand_tip),
            (
                "learn_hand_even_line".to_string(),
                self.learn_hand_even_line,
            ),
            (
                "learn_hand_manual_line".to_string(),
                self.learn_hand_manual_line,
            ),
            ("learn_auto".to_string(), self.learn_auto),
            ("learn_auto_tip".to_string(), self.learn_auto_tip),
            ("learn_farns".to_string(), self.learn_farns),
            ("learn_farns_tip".to_string(), self.learn_farns_tip),
            ("learn_aids".to_string(), self.learn_aids),
            ("learn_panel_sound".to_string(), self.learn_panel_sound),
            ("learn_panel_show".to_string(), self.learn_panel_show),
            ("learn_panel_hide".to_string(), self.learn_panel_hide),
            ("stations_collapse".to_string(), self.stations_collapse),
            ("stations_expand".to_string(), self.stations_expand),
            ("stations_no_pick".to_string(), self.stations_no_pick),
            ("sc_learn_speed".to_string(), self.sc_learn_speed),
            ("ws_tip".to_string(), self.ws_tip),
            ("ws_divider".to_string(), self.ws_divider),
            ("ws_general".to_string(), self.ws_general),
            ("ws_no_context".to_string(), self.ws_no_context),
            ("alt_label".to_string(), self.alt_label),
            ("alt_off".to_string(), self.alt_off),
            ("alt_hover".to_string(), self.alt_hover),
            ("alt_inline".to_string(), self.alt_inline),
            ("alt_min_label".to_string(), self.alt_min_label),
            ("alt_max_label".to_string(), self.alt_max_label),
            ("sort_newest".to_string(), self.sort_newest),
            ("sort_surest".to_string(), self.sort_surest),
            ("sort_tip".to_string(), self.sort_tip),
            ("chip_tip".to_string(), self.chip_tip),
            ("new_paragraphs".to_string(), self.new_paragraphs),
            ("call_place".to_string(), self.call_place),
            ("copied_call".to_string(), self.copied_call),
            ("copied_none".to_string(), self.copied_none),
            ("first_reading".to_string(), self.first_reading),
            ("call_click_tip".to_string(), self.call_click_tip),
            ("new_paragraphs_tip".to_string(), self.new_paragraphs_tip),
            ("copy_all".to_string(), self.copy_all),
            ("copy_all_tip".to_string(), self.copy_all_tip),
            ("row_tip".to_string(), self.row_tip),
            ("listen_only_tip".to_string(), self.listen_only_tip),
            (
                "card_dx_listen_caption".to_string(),
                self.card_dx_listen_caption,
            ),
            ("card_dx_read".to_string(), self.card_dx_read),
            ("card_dx_measured".to_string(), self.card_dx_measured),
            ("card_dx_unknown".to_string(), self.card_dx_unknown),
            ("card_dx_count".to_string(), self.card_dx_count),
            ("card_dx_up".to_string(), self.card_dx_up),
            ("card_dx_down".to_string(), self.card_dx_down),
            ("card_dx_steady".to_string(), self.card_dx_steady),
            (
                "card_dx_measured_tip".to_string(),
                self.card_dx_measured_tip,
            ),
            ("tab_sdr".to_string(), self.tab_sdr),
            ("sdr_source".to_string(), self.sdr_source),
            ("sdr_src_card".to_string(), self.sdr_src_card),
            ("sdr_src_sdr".to_string(), self.sdr_src_sdr),
            ("sdr_receiver".to_string(), self.sdr_receiver),
            ("sdr_searching".to_string(), self.sdr_searching),
            ("sdr_found".to_string(), self.sdr_found),
            ("sdr_found_pick".to_string(), self.sdr_found_pick),
            ("sdr_found_source".to_string(), self.sdr_found_source),
            ("sdr_demo".to_string(), self.sdr_demo),
            ("sdr_no_helper".to_string(), self.sdr_no_helper),
            ("sdr_no_device".to_string(), self.sdr_no_device),
            ("sdr_not_seen".to_string(), self.sdr_not_seen),
            ("sdr_not_opened".to_string(), self.sdr_not_opened),
            ("sdr_helper_failed".to_string(), self.sdr_helper_failed),
            ("sdr_dial".to_string(), self.sdr_dial),
            ("sdr_dial_tip".to_string(), self.sdr_dial_tip),
            ("sdr_dial_bad".to_string(), self.sdr_dial_bad),
            ("sdr_dial_unit".to_string(), self.sdr_dial_unit),
            ("sdr_rate".to_string(), self.sdr_rate),
            ("sdr_rate_tip".to_string(), self.sdr_rate_tip),
            ("sdr_gain".to_string(), self.sdr_gain),
            ("sdr_gain_keep".to_string(), self.sdr_gain_keep),
            ("sdr_device_agc".to_string(), self.sdr_device_agc),
            ("sdr_follow_rig".to_string(), self.sdr_follow_rig),
            ("sdr_follow_rig_tip".to_string(), self.sdr_follow_rig_tip),
            ("sdr_audio_agc".to_string(), self.sdr_audio_agc),
            ("sdr_antenna".to_string(), self.sdr_antenna),
            ("sdr_helper".to_string(), self.sdr_helper),
            ("sdr_helper_default".to_string(), self.sdr_helper_default),
            ("sdr_driver_head".to_string(), self.sdr_driver_head),
            ("sdr_driver_warn".to_string(), self.sdr_driver_warn),
            ("sdr_driver_confirm".to_string(), self.sdr_driver_confirm),
            ("sdr_driver_later".to_string(), self.sdr_driver_later),
            ("sdr_link_connecting".to_string(), self.sdr_link_connecting),
            ("sdr_link_running".to_string(), self.sdr_link_running),
            ("sdr_link_stuck".to_string(), self.sdr_link_stuck),
            (
                "sdr_link_reconnecting".to_string(),
                self.sdr_link_reconnecting,
            ),
            ("sdr_link_ended".to_string(), self.sdr_link_ended),
            ("sdr_opening".to_string(), self.sdr_opening),
            ("sdr_lost".to_string(), self.sdr_lost),
            ("sdr_lost_min".to_string(), self.sdr_lost_min),
            ("sdr_lost_tip".to_string(), self.sdr_lost_tip),
            ("sdr_lossy".to_string(), self.sdr_lossy),
            ("sdr_rf".to_string(), self.sdr_rf),
            ("sdr_rec".to_string(), self.sdr_rec),
            ("sdr_rec_stop".to_string(), self.sdr_rec_stop),
            ("sdr_rec_state".to_string(), self.sdr_rec_state),
            ("sdr_rec_tip".to_string(), self.sdr_rec_tip),
            ("sdr_status".to_string(), self.sdr_status),
            ("sdr_overload_tip".to_string(), self.sdr_overload_tip),
            ("sdr_page_failed".to_string(), self.sdr_page_failed),
            ("sdr_mode".to_string(), self.sdr_mode),
            ("sdr_mode_receiver".to_string(), self.sdr_mode_receiver),
            ("sdr_mode_band".to_string(), self.sdr_mode_band),
            ("sdr_mode_tip".to_string(), self.sdr_mode_tip),
            ("sdr_max_tracks".to_string(), self.sdr_max_tracks),
            ("sdr_max_tracks_tip".to_string(), self.sdr_max_tracks_tip),
            ("band_centre".to_string(), self.band_centre),
            ("band_centre_tip".to_string(), self.band_centre_tip),
            ("band_status".to_string(), self.band_status),
            ("band_slow".to_string(), self.band_slow),
            ("band_slow_tip".to_string(), self.band_slow_tip),
            ("band_seen".to_string(), self.band_seen),
            ("band_back_to".to_string(), self.band_back_to),
            ("band_listening".to_string(), self.band_listening),
            ("band_listen_stop".to_string(), self.band_listen_stop),
            ("band_moved".to_string(), self.band_moved),
            ("band_follow".to_string(), self.band_follow),
            ("band_away".to_string(), self.band_away),
            ("band_click_tip".to_string(), self.band_click_tip),
            ("band_volume".to_string(), self.band_volume),
            ("band_empty".to_string(), self.band_empty),
            ("band_stopped".to_string(), self.band_stopped),
            (
                "band_stopped_opening".to_string(),
                self.band_stopped_opening,
            ),
            ("band_col_freq".to_string(), self.band_col_freq),
            ("band_col_snr".to_string(), self.band_col_snr),
            ("band_col_state".to_string(), self.band_col_state),
            ("band_col_text".to_string(), self.band_col_text),
            ("band_state_decoding".to_string(), self.band_state_decoding),
            ("band_state_ended".to_string(), self.band_state_ended),
            ("band_state_skipped".to_string(), self.band_state_skipped),
            ("band_state_broken".to_string(), self.band_state_broken),
            ("listen_only".to_string(), self.listen_only),
            ("bar_stopped".to_string(), self.bar_stopped),
            ("bar_no_input".to_string(), self.bar_no_input),
            ("bar_keyboard".to_string(), self.bar_keyboard),
            ("level_status".to_string(), self.level_status),
            ("level_quiet".to_string(), self.level_quiet),
            ("level_silent".to_string(), self.level_silent),
            ("level_good".to_string(), self.level_good),
            ("level_loud".to_string(), self.level_loud),
            ("level_quiet_tip".to_string(), self.level_quiet_tip),
            ("level_loud_tip".to_string(), self.level_loud_tip),
            ("rx_stopped".to_string(), self.rx_stopped),
            ("rx_file".to_string(), self.rx_file),
            ("rx_overload".to_string(), self.rx_overload),
            ("rx_waiting".to_string(), self.rx_waiting),
            ("rx_receiving".to_string(), self.rx_receiving),
            ("rx_stopped_tip".to_string(), self.rx_stopped_tip),
            ("rx_file_tip".to_string(), self.rx_file_tip),
            ("rx_overload_tip".to_string(), self.rx_overload_tip),
            ("rx_waiting_tip".to_string(), self.rx_waiting_tip),
            ("tone_elsewhere".to_string(), self.tone_elsewhere),
            ("rx_receiving_tip".to_string(), self.rx_receiving_tip),
            ("tnc_closed_word".to_string(), self.tnc_closed_word),
            ("tnc_waiting_word".to_string(), self.tnc_waiting_word),
            ("pick_input_btn".to_string(), self.pick_input_btn),
            ("audio_settings_btn".to_string(), self.audio_settings_btn),
            (
                "decoder_settings_btn".to_string(),
                self.decoder_settings_btn,
            ),
            ("sdr_settings_btn".to_string(), self.sdr_settings_btn),
            ("close_error_btn".to_string(), self.close_error_btn),
            ("input_short".to_string(), self.input_short),
            ("input_stream_error".to_string(), self.input_stream_error),
            ("stream_overrun".to_string(), self.stream_overrun),
            ("stream_busy".to_string(), self.stream_busy),
            ("stream_permission".to_string(), self.stream_permission),
            ("sc_copy_call".to_string(), self.sc_copy_call),
            ("sc_swap".to_string(), self.sc_swap),
            ("rev_other".to_string(), self.rev_other),
            ("rev_raw".to_string(), self.rev_raw),
            ("rev_second".to_string(), self.rev_second),
            ("rev_nobody".to_string(), self.rev_nobody),
            ("rev_noise".to_string(), self.rev_noise),
            ("rev_nothing".to_string(), self.rev_nothing),
            ("card_follow_tip".to_string(), self.card_follow_tip),
            ("card_follow".to_string(), self.card_follow),
            ("card_channels".to_string(), self.card_channels),
            (
                "per_channel_cards_tip".to_string(),
                self.per_channel_cards_tip,
            ),
            ("per_channel_cards".to_string(), self.per_channel_cards),
            ("dx_listen_label".to_string(), self.dx_listen_label),
            ("dx_listen_tip".to_string(), self.dx_listen_tip),
            ("dx_listen_off".to_string(), self.dx_listen_off),
            ("area_caller".to_string(), self.area_caller),
            ("area_run".to_string(), self.area_run),
            ("zone_hint".to_string(), self.zone_hint),
            ("rule_rtty".to_string(), self.rule_rtty),
            (
                "rule_allowed_no_classic".to_string(),
                self.rule_allowed_no_classic,
            ),
            ("rule_forbidden".to_string(), self.rule_forbidden),
            (
                "rule_forbidden_status".to_string(),
                self.rule_forbidden_status,
            ),
            ("rule_allowed_all".to_string(), self.rule_allowed_all),
            (
                "rule_multi_forbidden".to_string(),
                self.rule_multi_forbidden,
            ),
            ("rule_assisted".to_string(), self.rule_assisted),
            ("file_divider".to_string(), self.file_divider),
            ("file_loading".to_string(), self.file_loading),
            ("file_loading_text".to_string(), self.file_loading_text),
            ("card_to".to_string(), self.card_to),
            ("no_file_dialog".to_string(), self.no_file_dialog),
            ("iq_title".to_string(), self.iq_title),
            ("iq_name".to_string(), self.iq_name),
            ("iq_size".to_string(), self.iq_size),
            ("iq_duration".to_string(), self.iq_duration),
            ("iq_rate".to_string(), self.iq_rate),
            ("iq_format".to_string(), self.iq_format),
            ("iq_center".to_string(), self.iq_center),
            ("iq_start".to_string(), self.iq_start),
            ("iq_unknown".to_string(), self.iq_unknown),
            ("iq_decode".to_string(), self.iq_decode),
            ("iq_decode_ok".to_string(), self.iq_decode_ok),
            ("iq_decode_no".to_string(), self.iq_decode_no),
            ("iq_center_tip".to_string(), self.iq_center_tip),
            ("iq_center_bad".to_string(), self.iq_center_bad),
            ("iq_close".to_string(), self.iq_close),
            ("iq_notes".to_string(), self.iq_notes),
            ("iq_rate_range".to_string(), self.iq_rate_range),
            ("iq_empty".to_string(), self.iq_empty),
            ("iq_soon".to_string(), self.iq_soon),
            ("iq_used".to_string(), self.iq_used),
            ("iq_src_xattr".to_string(), self.iq_src_xattr),
            ("iq_src_name".to_string(), self.iq_src_name),
            ("iq_src_header".to_string(), self.iq_src_header),
            (
                "iq_center_not_number".to_string(),
                self.iq_center_not_number,
            ),
            ("iq_center_hint_mhz".to_string(), self.iq_center_hint_mhz),
            ("iq_center_hint_high".to_string(), self.iq_center_hint_high),
            ("iq_center_help".to_string(), self.iq_center_help),
            ("iq_note_wrapped".to_string(), self.iq_note_wrapped),
            ("iq_note_trailing".to_string(), self.iq_note_trailing),
            ("iq_note_unquoted".to_string(), self.iq_note_unquoted),
            ("iq_note_line".to_string(), self.iq_note_line),
            ("iq_note_rate".to_string(), self.iq_note_rate),
            ("iq_note_start".to_string(), self.iq_note_start),
            ("iq_note_center".to_string(), self.iq_note_center),
            ("iq_note_more".to_string(), self.iq_note_more),
            ("iq_note_xattr_large".to_string(), self.iq_note_xattr_large),
            ("iq_note_xattr_utf8".to_string(), self.iq_note_xattr_utf8),
            ("iq_decode_low".to_string(), self.iq_decode_low),
            ("iq_only_dump".to_string(), self.iq_only_dump),
            ("iq_status".to_string(), self.iq_status),
            ("iq_open_as_audio".to_string(), self.iq_open_as_audio),
            (
                "iq_open_as_audio_tip".to_string(),
                self.iq_open_as_audio_tip,
            ),
            ("wide_building".to_string(), self.wide_building),
            ("wide_cancel".to_string(), self.wide_cancel),
            ("wide_cancel_tip".to_string(), self.wide_cancel_tip),
            ("wide_cancelled".to_string(), self.wide_cancelled),
            ("wide_failed".to_string(), self.wide_failed),
            ("wide_detail".to_string(), self.wide_detail),
            ("wide_plane_label".to_string(), self.wide_plane_label),
            ("wide_plane_mean".to_string(), self.wide_plane_mean),
            ("wide_plane_peak".to_string(), self.wide_plane_peak),
            ("wide_plane_tip".to_string(), self.wide_plane_tip),
            ("wide_na_iq".to_string(), self.wide_na_iq),
            ("wide_only_iq".to_string(), self.wide_only_iq),
            ("wide_mode_iq".to_string(), self.wide_mode_iq),
            ("wide_follow".to_string(), self.wide_follow),
            ("wide_follow_tip".to_string(), self.wide_follow_tip),
            ("wide_to_cursor".to_string(), self.wide_to_cursor),
            ("wide_zoom_t".to_string(), self.wide_zoom_t),
            ("wide_zoom_f".to_string(), self.wide_zoom_f),
            ("wide_whole".to_string(), self.wide_whole),
            ("wide_zt_in".to_string(), self.wide_zt_in),
            ("wide_zt_out".to_string(), self.wide_zt_out),
            ("wide_zf_in".to_string(), self.wide_zf_in),
            ("wide_zf_out".to_string(), self.wide_zf_out),
            ("wide_gap_tip".to_string(), self.wide_gap_tip),
            ("wide_pad_tip".to_string(), self.wide_pad_tip),
            ("wide_center_unknown".to_string(), self.wide_center_unknown),
            ("wide_unusable_tip".to_string(), self.wide_unusable_tip),
            ("wide_info_button".to_string(), self.wide_info_button),
            ("wide_info_tip".to_string(), self.wide_info_tip),
            ("wide_map_tip".to_string(), self.wide_map_tip),
            ("wide_view_tip".to_string(), self.wide_view_tip),
            ("sc_wide_keys".to_string(), self.sc_wide_keys),
            ("wide_mem_note".to_string(), self.wide_mem_note),
            ("wide_busy_note".to_string(), self.wide_busy_note),
            ("iq_open_as_iq".to_string(), self.iq_open_as_iq),
            ("iq_open_as_iq_tip".to_string(), self.iq_open_as_iq_tip),
            ("iq_why_audio".to_string(), self.iq_why_audio),
            ("iq_why_chosen".to_string(), self.iq_why_chosen),
            ("iq_why_marks".to_string(), self.iq_why_marks),
            ("iq_why_rate".to_string(), self.iq_why_rate),
            ("iq_why_bits".to_string(), self.iq_why_bits),
            ("wav_rate".to_string(), self.wav_rate),
            ("rate_hint".to_string(), self.rate_hint),
            ("wav_why_empty".to_string(), self.wav_why_empty),
            ("wav_why_not_wav".to_string(), self.wav_why_not_wav),
            ("wav_why_truncated".to_string(), self.wav_why_truncated),
            ("wav_why_format".to_string(), self.wav_why_format),
            ("wav_why_other".to_string(), self.wav_why_other),
            ("file_pause".to_string(), self.file_pause),
            ("file_resume".to_string(), self.file_resume),
            ("file_back".to_string(), self.file_back),
            ("file_fwd".to_string(), self.file_fwd),
            ("file_back_tip".to_string(), self.file_back_tip),
            ("file_fwd_tip".to_string(), self.file_fwd_tip),
            ("wav_why_no_audio".to_string(), self.wav_why_no_audio),
            ("files_extra".to_string(), self.files_extra),
            ("iq_center_hint_hz".to_string(), self.iq_center_hint_hz),
            ("iq_decode_soon".to_string(), self.iq_decode_soon),
            ("open_wav_tip".to_string(), self.open_wav_tip),
            ("wav_failed".to_string(), self.wav_failed),
            ("afc_off".to_string(), self.afc_off),
            ("afc_on".to_string(), self.afc_on),
            ("rtty_fit_note".to_string(), self.rtty_fit_note),
            ("cw_tone_range".to_string(), self.cw_tone_range),
            ("wf_out_of_range".to_string(), self.wf_out_of_range),
            ("wf_station_far".to_string(), self.wf_station_far),
            ("iq_run_decode".to_string(), self.iq_run_decode),
            ("iq_run_from".to_string(), self.iq_run_from),
            ("iq_run_to".to_string(), self.iq_run_to),
            ("iq_run_time_tip".to_string(), self.iq_run_time_tip),
            ("iq_run_stop".to_string(), self.iq_run_stop),
            ("iq_run_stats".to_string(), self.iq_run_stats),
            ("iq_run_scan".to_string(), self.iq_run_scan),
            ("iq_run_decoding".to_string(), self.iq_run_decoding),
            ("iq_run_done".to_string(), self.iq_run_done),
            ("iq_run_aborted".to_string(), self.iq_run_aborted),
            ("iq_run_failed".to_string(), self.iq_run_failed),
            ("iq_run_bad_time".to_string(), self.iq_run_bad_time),
            ("iq_run_play".to_string(), self.iq_run_play),
            ("iq_run_pause".to_string(), self.iq_run_pause),
            ("iq_run_from_cursor".to_string(), self.iq_run_from_cursor),
            ("iq_run_speed_tip".to_string(), self.iq_run_speed_tip),
            ("iq_run_whole".to_string(), self.iq_run_whole),
            ("iq_run_wait".to_string(), self.iq_run_wait),
            ("iq_run_decode_tip".to_string(), self.iq_run_decode_tip),
            ("iq_run_no_model".to_string(), self.iq_run_no_model),
            ("iq_listen_label".to_string(), self.iq_listen_label),
            ("iq_listen_off".to_string(), self.iq_listen_off),
            ("iq_listen_volume".to_string(), self.iq_listen_volume),
            ("iq_listen_pitch".to_string(), self.iq_listen_pitch),
            ("iq_listen_width".to_string(), self.iq_listen_width),
            ("iq_listen_tip".to_string(), self.iq_listen_tip),
            ("iq_listen_paused".to_string(), self.iq_listen_paused),
            ("iq_listen_no_device".to_string(), self.iq_listen_no_device),
            ("listen_device_label".to_string(), self.listen_device_label),
            ("listen_device_help".to_string(), self.listen_device_help),
            ("iq_listen_offset".to_string(), self.iq_listen_offset),
            ("iq_listen_on_device".to_string(), self.iq_listen_on_device),
            ("iq_listen_underruns".to_string(), self.iq_listen_underruns),
            (
                "iq_listen_err_no_output".to_string(),
                self.iq_listen_err_no_output,
            ),
            (
                "iq_listen_err_device".to_string(),
                self.iq_listen_err_device,
            ),
            ("iq_listen_err_file".to_string(), self.iq_listen_err_file),
            ("iq_listen_mute".to_string(), self.iq_listen_mute),
            ("iq_listen_unmute".to_string(), self.iq_listen_unmute),
            (
                "iq_listen_pause_note".to_string(),
                self.iq_listen_pause_note,
            ),
            (
                "iq_listen_pitch_raised".to_string(),
                self.iq_listen_pitch_raised,
            ),
            ("iq_listen_hover".to_string(), self.iq_listen_hover),
            ("wide_view_tip_track".to_string(), self.wide_view_tip_track),
            ("iq_listen_no_rf".to_string(), self.iq_listen_no_rf),
            ("row_tip_iq".to_string(), self.row_tip_iq),
            ("wf_snap_to".to_string(), self.wf_snap_to),
            ("iq_run_band_hz".to_string(), self.iq_run_band_hz),
            ("iq_run_band_khz".to_string(), self.iq_run_band_khz),
            ("iq_run_no_n1mm".to_string(), self.iq_run_no_n1mm),
            ("iq_run_band_clear".to_string(), self.iq_run_band_clear),
            ("tone_out_of_band".to_string(), self.tone_out_of_band),
            ("rtty_tones".to_string(), self.rtty_tones),
            ("rtty_mark".to_string(), self.rtty_mark),
            ("theme_night".to_string(), self.theme_night),
            ("zone_inline".to_string(), self.zone_inline),
            ("undo_tip".to_string(), self.undo_tip),
            ("undo".to_string(), self.undo),
            ("cleared".to_string(), self.cleared),
            ("wf_span_cw".to_string(), self.wf_span_cw),
            ("wf_span_wide_any".to_string(), self.wf_span_wide_any),
            ("wf_span_narrow_any".to_string(), self.wf_span_narrow_any),
            ("tut_panel_head".to_string(), self.tut_panel_head),
            ("tut_panel_where".to_string(), self.tut_panel_where),
            ("tut_panel_now".to_string(), self.tut_panel_now),
            ("tut_panel_presets".to_string(), self.tut_panel_presets),
            ("tut_about".to_string(), self.tut_about),
            ("tut_panel_esc".to_string(), self.tut_panel_esc),
            ("tut_rtty_head".to_string(), self.tut_rtty_head),
            ("tut_rtty_text".to_string(), self.tut_rtty_text),
            ("tut_learn_head".to_string(), self.tut_learn_head),
            ("tut_learn_text".to_string(), self.tut_learn_text),
            ("tut_begin_text".to_string(), self.tut_begin_text),
            ("wf_panel_button".to_string(), self.wf_panel_button),
            ("wf_panel_tip".to_string(), self.wf_panel_tip),
            ("wf_panel_title".to_string(), self.wf_panel_title),
            ("wf_look_label".to_string(), self.wf_look_label),
            ("wf_look_classic".to_string(), self.wf_look_classic),
            ("wf_look_ice".to_string(), self.wf_look_ice),
            ("wf_look_magma".to_string(), self.wf_look_magma),
            ("wf_look_neon".to_string(), self.wf_look_neon),
            ("wf_look_amber".to_string(), self.wf_look_amber),
            ("wf_look_phosphor".to_string(), self.wf_look_phosphor),
            ("wf_look_viridis".to_string(), self.wf_look_viridis),
            ("wf_look_aurora".to_string(), self.wf_look_aurora),
            ("wf_look_paper".to_string(), self.wf_look_paper),
            ("wf_look_ridges".to_string(), self.wf_look_ridges),
            ("wf_anim_head".to_string(), self.wf_anim_head),
            ("wf_scroll_label".to_string(), self.wf_scroll_label),
            ("wf_scroll_smooth".to_string(), self.wf_scroll_smooth),
            ("wf_scroll_stepped".to_string(), self.wf_scroll_stepped),
            ("wf_image_label".to_string(), self.wf_image_label),
            ("wf_image_smooth".to_string(), self.wf_image_smooth),
            ("wf_image_sharp".to_string(), self.wf_image_sharp),
            ("wf_fade_label".to_string(), self.wf_fade_label),
            ("wf_speed_label".to_string(), self.wf_speed_label),
            ("wf_speed_unit".to_string(), self.wf_speed_unit),
            ("wf_speed_tip".to_string(), self.wf_speed_tip),
            ("wf_seen".to_string(), self.wf_seen),
            ("wf_view_tip".to_string(), self.wf_view_tip),
            ("wf_back_pause".to_string(), self.wf_back_pause),
            ("wf_back_older".to_string(), self.wf_back_older),
            ("wf_back_newer".to_string(), self.wf_back_newer),
            ("wf_back_live".to_string(), self.wf_back_live),
            ("wf_back_mark".to_string(), self.wf_back_mark),
            ("wf_back_then".to_string(), self.wf_back_then),
            ("wf_back_still".to_string(), self.wf_back_still),
            ("wf_back_sr_still".to_string(), self.wf_back_sr_still),
            ("wf_back_sr_stopped".to_string(), self.wf_back_sr_stopped),
            ("wf_back_sr_live".to_string(), self.wf_back_sr_live),
            ("wf_back_tip".to_string(), self.wf_back_tip),
            ("wf_back_to".to_string(), self.wf_back_to),
            ("wf_bloom_label".to_string(), self.wf_bloom_label),
            ("wf_edge_label".to_string(), self.wf_edge_label),
            ("wf_labels_label".to_string(), self.wf_labels_label),
            ("wf_labels_off".to_string(), self.wf_labels_off),
            ("wf_labels_call".to_string(), self.wf_labels_call),
            ("wf_labels_full".to_string(), self.wf_labels_full),
            ("wf_letters_label".to_string(), self.wf_letters_label),
            ("wf_letters_tip".to_string(), self.wf_letters_tip),
            ("qso_steps_label".to_string(), self.qso_steps_label),
            ("qso_step_call".to_string(), self.qso_step_call),
            ("role_cq".to_string(), self.role_cq),
            ("role_caller".to_string(), self.role_caller),
            ("field_sure".to_string(), self.field_sure),
            ("field_unsure".to_string(), self.field_unsure),
            ("field_missing".to_string(), self.field_missing),
            ("prev_complete".to_string(), self.prev_complete),
            ("prev_partial".to_string(), self.prev_partial),
            ("wf_preset_label".to_string(), self.wf_preset_label),
            ("wf_preset_calm".to_string(), self.wf_preset_calm),
            ("wf_preset_live".to_string(), self.wf_preset_live),
            ("wf_preset_crt".to_string(), self.wf_preset_crt),
            ("wf_span_wide".to_string(), self.wf_span_wide),
            ("wf_span_full".to_string(), self.wf_span_full),
            ("wf_span_label".to_string(), self.wf_span_label),
            ("safe_colors_tip".to_string(), self.safe_colors_tip),
            ("safe_colors_label".to_string(), self.safe_colors_label),
            ("theme_contrast".to_string(), self.theme_contrast),
            ("watch_invalid".to_string(), self.watch_invalid),
            ("watch_help".to_string(), self.watch_help),
            ("watch_hint".to_string(), self.watch_hint),
            ("watch_label".to_string(), self.watch_label),
            ("alert_watch_partial".to_string(), self.alert_watch_partial),
            ("alert_watch_near".to_string(), self.alert_watch_near),
            ("alert_watch_exact".to_string(), self.alert_watch_exact),
            (
                "session_segment_label".to_string(),
                self.session_segment_label,
            ),
            ("chip_fade_tip".to_string(), self.chip_fade_tip),
            ("chip_fade_label".to_string(), self.chip_fade_label),
            ("chips_max_label".to_string(), self.chips_max_label),
            ("history_tip".to_string(), self.history_tip),
            ("history_label".to_string(), self.history_label),
            ("input_channel_tip".to_string(), self.input_channel_tip),
            ("channel_mix".to_string(), self.channel_mix),
            ("channel_right".to_string(), self.channel_right),
            ("channel_left".to_string(), self.channel_left),
            ("input_channel_label".to_string(), self.input_channel_label),
            ("open_wav".to_string(), self.open_wav),
            ("browse".to_string(), self.browse),
            ("tune_step_tip".to_string(), self.tune_step_tip),
            ("tune_step_label".to_string(), self.tune_step_label),
            ("ctx_area_general".to_string(), self.ctx_area_general),
            ("tnc_port_list_tip".to_string(), self.tnc_port_list_tip),
            ("marks_off_status".to_string(), self.marks_off_status),
            ("marking_tip".to_string(), self.marking_tip),
            ("dim_label".to_string(), self.dim_label),
            ("dim_tip".to_string(), self.dim_tip),
            ("dim_inactive_tip".to_string(), self.dim_inactive_tip),
            ("dim_row_tip".to_string(), self.dim_row_tip),
            ("dim_hint".to_string(), self.dim_hint),
            ("dim_multi_tip".to_string(), self.dim_multi_tip),
            ("marking_custom".to_string(), self.marking_custom),
            ("marking_strong".to_string(), self.marking_strong),
            ("marking_soft".to_string(), self.marking_soft),
            ("marking_off".to_string(), self.marking_off),
            ("marking_label".to_string(), self.marking_label),
            ("mode_multi_help".to_string(), self.mode_multi_help),
            ("decoder_label".to_string(), self.decoder_label),
            ("advanced".to_string(), self.advanced),
            ("device_locked_tip".to_string(), self.device_locked_tip),
            ("card_seen".to_string(), self.card_seen),
            ("record_tip".to_string(), self.record_tip),
            ("about_coffee".to_string(), self.about_coffee),
            ("about_scp_label".to_string(), self.about_scp_label),
            ("about_scp_release".to_string(), self.about_scp_release),
            ("about_scp_missing".to_string(), self.about_scp_missing),
            ("about_data_label".to_string(), self.about_data_label),
            ("about_rbn".to_string(), self.about_rbn),
            ("about_repo".to_string(), self.about_repo),
            ("repo_link_tip".to_string(), self.repo_link_tip),
            ("about_license_link".to_string(), self.about_license_link),
            ("about_license".to_string(), self.about_license),
            ("about_contact".to_string(), self.about_contact),
            ("about_author".to_string(), self.about_author),
            ("about_tip".to_string(), self.about_tip),
            ("about_btn".to_string(), self.about_btn),
        ];
        for (i, l) in self.note_labels.iter().enumerate() {
            v.push((format!("note_labels[{i}]"), l));
        }
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_label_does_not_repeat_its_unit_in_brackets() {
        for l in [&PL, &EN] {
            assert!(
                !l.session_keep_label.contains('('),
                "{}",
                l.session_keep_label
            );
        }
    }

    /// T51.9: the button of the waterfall panel carries the word the language uses for the waterfall in the rest of its texts: "Waterfall" is
    /// the term in Polish and English (all their texts say it), the other fourteen translate it, and the tutorial that quotes the button
    /// quotes that word (no stray English term left in them).
    #[test]
    fn the_waterfall_panel_button_is_translated_in_every_language() {
        for l in Lang::ALL {
            let t = l.strings();
            let term = matches!(l, Lang::Pl | Lang::En);
            assert_eq!(t.wf_panel_button == "Waterfall", term, "{:?}", l);
            assert!(
                t.tut_panel_where.contains(t.wf_panel_button),
                "{:?}: the tutorial names the button",
                l
            );
            if !term {
                for (name, text) in [
                    ("tut_panel_where", t.tut_panel_where),
                    ("tut_panel_now", t.tut_panel_now),
                    ("tut_areas_text", t.tut_areas_text),
                ] {
                    assert!(
                        !text.to_lowercase().contains("waterfall"),
                        "{:?} {name}: {text}",
                        l
                    );
                }
            }
        }
    }

    #[test]
    fn the_session_audio_help_takes_the_length_and_names_the_button_as_it_is_called() {
        for t in [&pl::PL, &en::EN] {
            assert_eq!(t.session_audio_help.matches("{}").count(), 1);
            assert!(
                t.session_audio_help.contains(&format!("\"{}\"", t.record))
                    || t.session_audio_help.contains(&format!("„{}”", t.record)),
                "{}",
                t.session_audio_help
            );
        }
    }

    #[test]
    fn fill_replaces_in_order() {
        assert_eq!(fill("a {} b {}", &["1", "2"]), "a 1 b 2");
        assert_eq!(fill("a {} b {}", &["1"]), "a 1 b {}");
        assert_eq!(fill("none", &["x"]), "none");
        assert_eq!(fill("{}{}", &["ą", "ę"]), "ąę");
    }

    #[test]
    fn templates_have_the_expected_placeholders() {
        let t = s();
        assert_eq!(t.model_dir_missing.matches("{}").count(), 2);
        assert!(!t.start.is_empty() && !t.stop.is_empty());
    }

    #[test]
    fn the_about_line_shows_the_version_in_every_language() {
        let v = env!("CARGO_PKG_VERSION");
        for lang in Lang::ALL {
            let l = lang.strings();
            assert_eq!(l.about_line.matches("{}").count(), 1, "{}", lang.code());
            let line = fill(l.about_line, &[v]);
            assert!(
                line.contains(v) && line.contains("Modern CW Decoder"),
                "{line}"
            );
            assert!(!line.contains("{}"), "{line}");
        }
    }

    #[test]
    fn every_field_of_every_language_is_filled() {
        for lang in Lang::ALL {
            let all = lang.strings().all();
            assert!(all.len() > 200, "{}", all.len());
            for (field, text) in all {
                assert!(!text.is_empty(), "{}.{field} is empty", lang.code());
            }
        }
    }

    #[test]
    fn every_language_has_the_placeholders_of_the_english_text() {
        let en = EN.all();
        for lang in Lang::ALL {
            for ((n, t), (_, e)) in lang.strings().all().into_iter().zip(&en) {
                assert_eq!(
                    t.matches("{}").count(),
                    e.matches("{}").count(),
                    "{}.{n}: {t}",
                    lang.code()
                );
            }
        }
    }

    /// The texts that may equal the English one (names, units, ham terms): `tools/i18n/identical.json`, the list of every
    /// language and the list of the language itself. Everything else that is the same as the English text was left
    /// untranslated.
    fn identical_allowed(code: &str) -> Vec<String> {
        let list: serde_json::Value =
            serde_json::from_str(include_str!("../../../../tools/i18n/identical.json"))
                .expect("identical.json is JSON");
        ["all", code]
            .iter()
            .flat_map(|k| list[k].as_array().cloned().unwrap_or_default())
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect()
    }

    #[test]
    fn no_added_language_leaves_an_english_text_untranslated() {
        let en = EN.all();
        for lang in Lang::ALL {
            if matches!(lang, Lang::Pl | Lang::En) {
                continue;
            }
            let allowed = identical_allowed(lang.code());
            for ((n, t), (_, e)) in lang.strings().all().into_iter().zip(&en) {
                // the notes captions are `note_0` .. `note_8` in the source lists
                let key = n
                    .strip_prefix("note_labels[")
                    .and_then(|i| i.strip_suffix(']'))
                    .map_or(n.clone(), |i| format!("note_{i}"));
                if t == *e && !n.starts_with("sc_") {
                    assert!(
                        allowed.contains(&key),
                        "{}.{n} is the English text and not on the list: {t}",
                        lang.code()
                    );
                }
            }
        }
    }

    #[test]
    fn the_cyrillic_languages_have_no_latin_words_outside_the_terms() {
        // a sentence of a Russian or Ukrainian text that is only Latin letters was left in English
        for lang in [Lang::Ru, Lang::Uk] {
            let allowed = identical_allowed(lang.code());
            for (n, t) in lang.strings().all() {
                let letters: Vec<char> = t.chars().filter(|c| c.is_alphabetic()).collect();
                let cyr = letters
                    .iter()
                    .filter(|c| ('\u{400}'..='\u{4FF}').contains(*c))
                    .count();
                if letters.len() > 12 && cyr == 0 && !n.starts_with("sc_") {
                    assert!(allowed.contains(&n), "{}.{n}: {t}", lang.code());
                }
            }
        }
    }

    #[test]
    fn the_field_list_covers_every_field_of_the_struct() {
        // a field added to the struct and forgotten in `all()` fails here
        let src = include_str!("mod.rs");
        let declared = src
            .lines()
            .filter(|l| l.starts_with("    pub ") && l.contains(": &'static str,"))
            .count();
        for lang in Lang::ALL {
            assert_eq!(
                lang.strings().all().len(),
                declared + PL.note_labels.len(),
                "{}",
                lang.code()
            );
        }
    }

    /// The fields whose text is a name, a unit, a symbol or a ham term and so is the same in the languages (the key list of
    /// the shortcut dialog, `sc_*`, is exempt).
    pub(crate) const SAME_IN_EVERY_LANGUAGE: [&str; 59] = [
        "here_radio",
        "file_back",
        "file_fwd",
        "learn_quiz",
        "stations_ok",
        "tab_sdr",
        "band_col_snr",
        "sdr_rec_stop",
        "sdr_rec_state",
        "sdr_status",
        "card_rst",
        "wf_look_neon",
        "wf_look_viridis",
        "wf_preset_crt",
        "wf_auto_label",
        "card_serial",
        "card_dx",
        "start",
        "stop",
        "col_hz",
        "col_wpm",
        "tab_n1mm",
        "tab_rig",
        "spots_port",
        "rig_source_rigctld",
        "rig_source_flrig",
        "rig_source_n1mm",
        "rig_status_qrg",
        "mode_rtty",
        "rtty_heading",
        "status_rtty_baud",
        "assisted_tag",
        "model_label",
        "tnc_status",
        "no_wpm",
        "wpm_unit",
        "channel_label",
        "no_text",
        "ws_ragchew",
        "ws_contest",
        "ws_dx",
        "ws_divider",
        "rtty_tones",
        "ears_run",
        "rtty_mark",
        "note_labels[2]",
        "note_labels[3]",
        "wf_panel_button",
        "iq_format",
        "iq_src_xattr",
        "iq_run_band_khz",
        "iq_run_band_hz",
        "wf_snap_to",
        "radar_title",
        "radar_phase_cq",
        "role_cq",
        "mg_sel",
        "mg_stop",
        "learn_farns",
    ];

    #[test]
    fn english_has_no_polish_letters_and_differs_from_polish() {
        let polish = "ąćęłńóśźżĄĆĘŁŃÓŚŹŻ";
        let mut same = Vec::new();
        for ((n, en), (_, pl)) in EN.all().into_iter().zip(PL.all()) {
            assert!(!en.chars().any(|c| polish.contains(c)), "en.{n}: {en}");
            // placeholders must match, or `fill` would drop or invent an argument
            assert_eq!(en.matches("{}").count(), pl.matches("{}").count(), "{n}");
            // a line of the shortcut list that is only keys (Ctrl+Enter Start/Stop) is the same too
            if en == pl && !n.starts_with("sc_") {
                same.push(n);
            }
        }
        // only the words that are the same in both languages (names, units, symbols): an explicit list, so that a string that
        // was left untranslated shows up here and a new one cannot hide behind a limit
        let allowed = SAME_IN_EVERY_LANGUAGE;
        let unexpected: Vec<_> = same
            .iter()
            .filter(|n| !allowed.contains(&n.as_str()))
            .collect();
        assert!(
            unexpected.is_empty(),
            "same in Polish and English but not on the list: {unexpected:?}"
        );
        let stale: Vec<_> = allowed
            .iter()
            .filter(|n| !same.iter().any(|s| s == *n))
            .collect();
        assert!(stale.is_empty(), "on the list but different now: {stale:?}");
    }

    #[test]
    fn the_language_is_read_and_written_by_its_code() {
        assert_eq!(Lang::parse("en"), Lang::En);
        assert_eq!(Lang::parse(" EN "), Lang::En);
        assert_eq!(Lang::parse("pl"), Lang::Pl);
        assert_eq!(Lang::parse("de"), Lang::De);
        assert_eq!(Lang::parse("zh_CN.UTF-8"), Lang::Zh);
        // Portuguese: `pt-BR` is the Brazilian texts, every other `pt…` and the code of the earlier settings the European ones
        assert_eq!(Lang::parse("pt-BR"), Lang::PtBr);
        assert_eq!(Lang::parse("pt_br.UTF-8"), Lang::PtBr);
        assert_eq!(Lang::parse("pt"), Lang::Pt);
        assert_eq!(Lang::parse("pt_PT.UTF-8"), Lang::Pt);
        assert_eq!(Lang::parse("pt-AO"), Lang::Pt);
        assert_eq!(Lang::PtBr.name(), "Português (Brasil)");
        assert_eq!(Lang::Pt.name(), "Português (Portugal)");
        assert_eq!(Lang::parse("xx"), Lang::Pl, "unknown: the settings default");
        assert_eq!(Lang::parse(""), Lang::Pl);
        assert_eq!(Lang::ALL.len(), 16);
        for l in Lang::ALL {
            assert_eq!(Lang::parse(l.code()), l);
            assert!(!l.name().is_empty());
        }
        assert_eq!(Lang::En.strings().start, "Start");
        assert_eq!(Lang::Pl.strings().clear, "Wyczyść");
        assert_eq!(Lang::En.strings().clear, "Clear");
        assert_eq!(Lang::De.strings().clear, "Löschen");
        assert_eq!(Lang::Ja.name(), "日本語");
    }

    #[test]
    fn the_language_of_a_thread_is_its_own() {
        // the global one is not touched; a test thread can use another language (the layout tests do)
        with_lang(Lang::De, || {
            assert_eq!(lang(), Lang::De);
            assert_eq!(s().start, "Start");
            assert_eq!(s().stop, "Stopp");
        });
        with_lang(Lang::Ru, || assert_eq!(s().stop, "Стоп"));
    }

    #[test]
    fn the_decimal_comma_is_written_in_twelve_languages_and_the_point_in_four() {
        let comma: Vec<&str> = Lang::ALL
            .into_iter()
            .filter(|l| l.decimal_comma())
            .map(Lang::code)
            .collect();
        assert_eq!(
            comma,
            ["pl", "de", "es", "fr", "it", "pt-BR", "pt", "ru", "uk", "cs", "nl", "sv"]
        );
        for l in [Lang::En, Lang::Ja, Lang::Zh, Lang::Ko] {
            assert!(!l.decimal_comma());
        }
    }

    #[test]
    fn the_language_of_windows_comes_from_its_locale_name_and_then_the_variables() {
        let none = |_: &str| None::<String>;
        let name = |n: &'static str| move || Some(n.to_string());
        // Windows: the locale name first; a stored LANG of a shell does not win over it
        let lang = |k: &str| (k == "LANG").then(|| "de_DE.UTF-8".to_string());
        assert_eq!(Lang::detect_with(lang, name("pt-BR"), true), Lang::PtBr);
        assert_eq!(Lang::detect_with(none, name("ja-JP"), true), Lang::Ja);
        // a locale without texts: the variables, then English
        assert_eq!(Lang::detect_with(lang, name("fi-FI"), true), Lang::De);
        assert_eq!(Lang::detect_with(none, name("fi-FI"), true), Lang::En);
        assert_eq!(Lang::detect_with(none, || None, true), Lang::En);
        // elsewhere the variables first
        assert_eq!(Lang::detect_with(lang, name("ja-JP"), false), Lang::De);
        assert_eq!(Lang::detect_with(none, name("ja-JP"), false), Lang::Ja);
    }

    #[test]
    fn traditional_chinese_is_english_on_every_detection_path() {
        let none = |_: &str| None::<String>;
        let name = |n: &'static str| move || Some(n.to_string());
        let var = |v: &'static str| move |k: &str| (k == "LANG").then(|| v.to_string());
        // the variables of Unix, the locale name of Windows, a list in LANGUAGE (L6-6)
        assert_eq!(
            Lang::detect_with(var("zh_TW.UTF-8"), || None, false),
            Lang::En
        );
        assert_eq!(
            Lang::detect_with(var("zh_HK.UTF-8"), || None, false),
            Lang::En
        );
        assert_eq!(Lang::detect_with(none, name("zh-TW"), true), Lang::En);
        assert_eq!(Lang::detect_with(none, name("zh-Hant-HK"), false), Lang::En);
        let list = |k: &str| (k == "LANGUAGE").then(|| "zh_TW:de".to_string());
        assert_eq!(Lang::detect_with(list, || None, false), Lang::En);
        // simplified Chinese is still Chinese
        assert_eq!(
            Lang::detect_with(var("zh_CN.UTF-8"), || None, false),
            Lang::Zh
        );
        assert_eq!(Lang::detect_with(none, name("zh-CN"), true), Lang::Zh);
    }

    #[test]
    fn the_language_of_the_system_comes_from_the_locale_variables() {
        let env = |pairs: &'static [(&'static str, &'static str)]| {
            move |k: &str| {
                pairs
                    .iter()
                    .find(|(n, _)| *n == k)
                    .map(|(_, v)| (*v).to_string())
            }
        };
        assert_eq!(Lang::detect_from(env(&[("LANG", "de_DE.UTF-8")])), Lang::De);
        assert_eq!(
            Lang::detect_from(env(&[("LC_ALL", "ja_JP.UTF-8"), ("LANG", "de_DE")])),
            Lang::Ja,
            "LC_ALL first"
        );
        assert_eq!(
            Lang::detect_from(env(&[("LANGUAGE", "xx:fr:en")])),
            Lang::Fr
        );
        assert_eq!(
            Lang::detect_from(env(&[("LANG", "C")])),
            Lang::En,
            "unknown: English"
        );
        assert_eq!(Lang::detect_from(env(&[])), Lang::En, "nothing: English");
    }
}

#[cfg(test)]
mod parity_tests {
    use std::collections::BTreeMap;

    /// The texts of one of the program's language files: the lines `    key: "text",` (JSON-escaped).
    fn program_texts(src: &str) -> BTreeMap<String, String> {
        let mut out = BTreeMap::new();
        for line in src.lines() {
            let Some(rest) = line.strip_prefix("    ") else {
                continue;
            };
            let Some((key, value)) = rest.split_once(": ") else {
                continue;
            };
            let Some(json) = value.strip_suffix(',') else {
                continue;
            };
            if let Ok(text) = serde_json::from_str::<String>(json) {
                out.insert(key.to_string(), text);
            }
        }
        out
    }

    /// The texts of the page's `web/strings.js` in one language: the lines `    key: 'text',` of its block.
    fn web_texts(src: &str, lang: &str) -> BTreeMap<String, String> {
        let split = src.find("\n  en: {").expect("the English block");
        let block = if lang == "pl" {
            &src[..split]
        } else {
            &src[split..]
        };
        let mut out = BTreeMap::new();
        for line in block.lines() {
            let Some(rest) = line.strip_prefix("    ") else {
                continue;
            };
            let Some((key, value)) = rest.split_once(": '") else {
                continue;
            };
            let Some(raw) = value.strip_suffix("',") else {
                continue;
            };
            let mut text = String::new();
            let mut chars = raw.chars();
            while let Some(c) = chars.next() {
                if c == '\\' {
                    match chars.next() {
                        Some('n') => text.push('\n'),
                        Some(other) => text.push(other),
                        None => {}
                    }
                } else {
                    text.push(c);
                }
            }
            out.insert(key.to_string(), text);
        }
        out
    }

    /// Keys shared by the program and the page whose texts differ on purpose, with the reason (T23.16, T39.56). Each one is a
    /// difference of the window and the page (the platform), not wording that is simply older in one of them.
    const EXCEPTIONS: &[(&str, &str)] = &[
        ("tut_where", "the tutorial's map names the parts of each edition: the program's window and the page's"),
        ("drop_hint", "the program takes a WAV file dropped on the window, the page one dropped on the page"),
        ("compact_tip", "the bar is a window of its own in the program and a folded part of the page on the web"),
        ("tnc_help", "the page only writes to the port and reads nothing from it; the program's hint names N1MM's CW Reader"),
        ("ws_tip", "the browser keeps Ctrl+1/2/3/4 for its own tabs, so the page takes Alt+1/2/3/4 only"),
        ("cq_here_sdr", "only the program can listen to a whole band: the page names the program"),
        ("second_opinion_hint", "on a phone the page shows the first reading of a letter on a tap; the program has only the mouse"),
        ("tut_marks_orange", "the same: a tap on the page"),
        ("tut_marks_noise", "the same: a tap on the page"),
        ("sc_wf_back", "only the program has the Band mode, where Ctrl+Home shows the whole band (FUNC8.4)"),
        ("tnc_connect", "the page's button asks the browser for a port (its picker); the program connects to the port in its field"),
    ];

    #[test]
    fn the_keys_of_both_editions_have_the_same_text_except_the_listed_ones() {
        let app = [
            ("pl", program_texts(include_str!("pl.rs"))),
            ("en", program_texts(include_str!("en.rs"))),
        ];
        let web = include_str!("../../../../web/strings.js");
        let mut differ = Vec::new();
        for (lang, app_texts) in &app {
            let page_texts = web_texts(web, lang);
            for (key, text) in app_texts {
                let Some(page) = page_texts.get(key) else {
                    continue;
                };
                let listed = EXCEPTIONS.iter().any(|(k, _)| k == key);
                if page != text && !listed {
                    differ.push(format!("{lang} {key}: {text:?} / {page:?}"));
                }
            }
        }
        assert!(
            differ.is_empty(),
            "texts that differ:\n{}",
            differ.join("\n")
        );
    }

    #[test]
    fn every_exception_is_a_difference_that_exists() {
        // an exception that no longer differs is removed, so the list stays a list of real differences
        let app_pl = program_texts(include_str!("pl.rs"));
        let web = include_str!("../../../../web/strings.js");
        let web_pl = web_texts(web, "pl");
        for (key, _) in EXCEPTIONS {
            if let (Some(a), Some(w)) = (app_pl.get(*key), web_pl.get(*key)) {
                assert_ne!(a, w, "{key} is listed but the texts are equal");
            }
        }
    }
}
