// The keyboard shortcuts of the page: one table that gives both the mapping and the list shown to
// the operator (the desktop program has the same table in crates/cw-app/src/shortcuts.rs). No
// unmodified function key is used: F1 and F5 belong to the contest logger (N1MM: CQ and the other
// callsign), and F5 is the browser's reload. Keys that browsers keep for themselves (Ctrl+T, Ctrl+N,
// Ctrl+W, Ctrl+R, Ctrl+L, Ctrl+K) are not used; Alt+1/2/3/4 stand in for Ctrl+1/2/3/4, which switch tabs in
// some browsers. Ctrl+Enter alone is N1MM's "log without sending" and does nothing here: Start/Stop is
// Ctrl+Shift+Enter. Nothing fires while a text field has the focus (as in the program).

/** Each entry: `id` (the handler in app.js), `text` (the key of the line in strings.js), `keys` (what the line starts with, empty for words of the language), `match(event, ctrl)`. */
export const SHORTCUTS = [
  { id: 'start', text: 'sc_start_stop', keys: 'Ctrl+Shift+Enter', match: (e, ctrl) => ctrl && e.shiftKey && !e.altKey && e.key === 'Enter' },
  { id: 'about', text: 'sc_about', keys: 'Ctrl+F1', match: (e, ctrl) => ctrl && e.key === 'F1' },
  { id: 'clear', text: 'sc_clear', keys: 'Ctrl+Backspace', match: (e, ctrl) => ctrl && !e.shiftKey && e.key === 'Backspace' },
  { id: 'settings', text: 'sc_settings', keys: 'Ctrl+,', match: (e, ctrl) => ctrl && e.key === ',' },
  { id: 'area', text: 'sc_area', keys: 'Ctrl+1/2/3/4', match: (e, ctrl) => (ctrl || e.altKey) && ['1', '2', '3', '4'].includes(e.key) },
  { id: 'bar', text: 'sc_bar', keys: 'Ctrl+.', match: (e, ctrl) => ctrl && !e.shiftKey && e.key === '.' },
  { id: 'mode', text: 'sc_mode', keys: 'Ctrl+M', match: (e, ctrl) => ctrl && !e.shiftKey && e.key.toLowerCase() === 'm' },
  { id: 'rtty', text: 'sc_rtty', keys: 'Ctrl+Y', match: (e, ctrl) => ctrl && !e.shiftKey && e.key.toLowerCase() === 'y' },
  { id: 'mark', text: 'sc_mark', keys: 'Ctrl+B', match: (e, ctrl) => ctrl && !e.shiftKey && e.key.toLowerCase() === 'b' },
  { id: 'markText', text: 'sc_mark_text', keys: 'Ctrl+Shift+B', match: (e, ctrl) => ctrl && e.shiftKey && e.key.toLowerCase() === 'b' },
  { id: 'copyNewest', text: 'sc_copy_call', keys: 'Ctrl+Shift+C', match: (e, ctrl) => ctrl && e.shiftKey && !e.altKey && e.key.toLowerCase() === 'c' },
  { id: 'swap', text: 'sc_swap', keys: 'X', match: (e, ctrl) => !ctrl && !e.altKey && !e.shiftKey && e.key.toLowerCase() === 'x' },
  { id: 'tune', text: 'sc_tune', keys: '', match: (e, ctrl) => !ctrl && !e.altKey && !e.shiftKey && (e.key === 'ArrowLeft' || e.key === 'ArrowRight') },
  { id: 'tuneBig', text: 'sc_tune_big', keys: '', match: (e, ctrl) => !ctrl && !e.altKey && e.shiftKey && (e.key === 'ArrowLeft' || e.key === 'ArrowRight') },
  // the dial of a received SDR (M44): by 1 kHz, Shift by 10 kHz; it does nothing (and the key passes) when no SDR is received
  { id: 'sdrDial', text: 'sc_sdr_dial', keys: '', match: (e, ctrl) => !ctrl && !e.altKey && (e.key === 'PageUp' || e.key === 'PageDown') },
  { id: 'end', text: 'sc_end', keys: 'End', match: (e, ctrl) => !ctrl && !e.altKey && !e.shiftKey && e.key === 'End' },
  { id: 'textSize', text: 'sc_text_size', keys: 'Ctrl +/-/0', match: (e, ctrl) => ctrl && ['+', '=', '-', '_', '0'].includes(e.key) },
  // the keys of the Learn area (M49): `[` and `]` (also on layouts where AltGr makes them, so Ctrl together with Alt passes) and R, not Space, which presses the button that has the focus
  { id: 'learnLag', text: 'sc_learn_lag', keys: '[ / ]', match: (e, ctrl) => (e.key === '[' || e.key === ']') && (!ctrl || e.altKey) },
  { id: 'learnShow', text: 'sc_learn_show', keys: 'R', match: (e, ctrl) => !ctrl && !e.altKey && !e.shiftKey && e.key.toLowerCase() === 'r' },
  // the sound of the Learn area (T49.4): replay the last seconds (the length of the last replay button), from the last word, pause or resume, back to live
  { id: 'learnReplay', text: 'sc_learn_replay', keys: ',', match: (e, ctrl) => !ctrl && !e.altKey && !e.shiftKey && e.key === ',' },
  { id: 'learnWord', text: 'sc_learn_word', keys: 'W', match: (e, ctrl) => !ctrl && !e.altKey && !e.shiftKey && e.key.toLowerCase() === 'w' },
  { id: 'learnPause', text: 'sc_learn_pause', keys: 'P', match: (e, ctrl) => !ctrl && !e.altKey && !e.shiftKey && e.key.toLowerCase() === 'p' },
  { id: 'learnLive', text: 'sc_learn_live', keys: 'L', match: (e, ctrl) => !ctrl && !e.altKey && !e.shiftKey && e.key.toLowerCase() === 'l' },
  { id: 'learnLoop', text: 'sc_learn_loop', keys: 'O', match: (e, ctrl) => !ctrl && !e.altKey && !e.shiftKey && e.key.toLowerCase() === 'o' },
  // the quiz after an exchange (T49.12): 1 to 4 answer it while a question is open (with Ctrl or Alt they are the areas, above)
  { id: 'learnQuiz', text: 'sc_learn_quiz', keys: '1-4', match: (e, ctrl) => !ctrl && !e.altKey && !e.shiftKey && ['1', '2', '3', '4'].includes(e.key) },
  // the speed of a replay (T49.5): the next slower one, and from the slowest back to full speed
  { id: 'learnSpeed', text: 'sc_learn_speed', keys: 'S', match: (e, ctrl) => !ctrl && !e.altKey && !e.shiftKey && e.key.toLowerCase() === 's' },
  // the queue "Next Best Station" of the Contest area (M50, T50.4): next, pin or unpin, skip until the next CQ, listen (the sound of the page, never the radio), back
  { id: 'sapNext', text: 'sc_sap_next', keys: 'N', match: (e, ctrl) => !ctrl && !e.altKey && !e.shiftKey && e.key.toLowerCase() === 'n' },
  { id: 'sapPin', text: 'sc_sap_pin', keys: 'F', match: (e, ctrl) => !ctrl && !e.altKey && !e.shiftKey && e.key.toLowerCase() === 'f' },
  { id: 'sapSkip', text: 'sc_sap_skip', keys: 'K', match: (e, ctrl) => !ctrl && !e.altKey && !e.shiftKey && e.key.toLowerCase() === 'k' },
  { id: 'sapListen', text: 'sc_sap_listen', keys: 'H', match: (e, ctrl) => !ctrl && !e.altKey && !e.shiftKey && e.key.toLowerCase() === 'h' },
  { id: 'sapBack', text: 'sc_sap_back', keys: 'B', match: (e, ctrl) => !ctrl && !e.altKey && !e.shiftKey && e.key.toLowerCase() === 'b' },
  { id: 'wfSpeed', text: 'sc_wf_speed', keys: '+ / -', match: (e, ctrl) => !ctrl && !e.altKey && ['+', '=', '-'].includes(e.key) },
  { id: 'wfZoom', text: 'sc_wf_zoom', keys: 'Ctrl+↑ / Ctrl+↓', match: (e, ctrl) => ctrl && !e.altKey && !e.shiftKey && (e.key === 'ArrowUp' || e.key === 'ArrowDown') },
  { id: 'wfMove', text: 'sc_wf_move', keys: 'Ctrl+← / Ctrl+→', match: (e, ctrl) => ctrl && !e.altKey && !e.shiftKey && (e.key === 'ArrowLeft' || e.key === 'ArrowRight') },
  // the picture of the waterfall stopped, and live again (FUNC8.5)
  { id: 'wfStop', text: 'sc_wf_stop', keys: 'T', match: (e, ctrl) => !ctrl && !e.altKey && !e.shiftKey && e.key.toLowerCase() === 't' },
  { id: 'wfStep', text: 'sc_wf_step', keys: 'Shift+↑ / Shift+↓', match: (e, ctrl) => !ctrl && !e.altKey && e.shiftKey && (e.key === 'ArrowUp' || e.key === 'ArrowDown') },
  { id: 'wfBack', text: 'sc_wf_back', keys: 'Ctrl+Home', match: (e, ctrl) => ctrl && !e.altKey && !e.shiftKey && e.key === 'Home' },
  // "Magic selection" (M50, T50.7): Z opens it; while it is open the arrows, Enter, Space, S and Esc are its keys (`magnify-ui.js`, before this table)
  { id: 'magnify', text: 'sc_magnify', keys: 'Z', match: (e, ctrl) => !ctrl && !e.altKey && !e.shiftKey && e.key.toLowerCase() === 'z' },
  { id: 'replay', text: 'sc_replay', keys: 'V', match: (e, ctrl) => !ctrl && !e.altKey && !e.shiftKey && e.key.toLowerCase() === 'v' },
  // "A place for CQ" (FUNC4.3): opens and closes the panel; Esc closes it too (`onKeydown`, before this table)
  { id: 'cqPlace', text: 'sc_cq', keys: 'Q', match: (e, ctrl) => !ctrl && !e.altKey && !e.shiftKey && e.key.toLowerCase() === 'q' },
  // Space pauses and resumes the audio file that plays (T57.1, D3); with another focus than a button or a field of its own, and not for an IQ file (its Space is `wideKeys`)
  { id: 'filePause', text: 'sc_file_pause', keys: '', match: (e, ctrl) => !ctrl && !e.altKey && !e.shiftKey && e.key === ' ' },
  // the keys of an open IQ file (T43.3d): they act on the view, not on the tuning; the handling is `WidePanel.key`, before this table
  { id: 'wideKeys', text: 'sc_wide_keys', keys: '', match: () => false },
];

/** The shortcut of an event, or undefined. */
export function shortcutOf(e) {
  const ctrl = e.ctrlKey || e.metaKey;
  return SHORTCUTS.find((s) => s.match(e, ctrl));
}

/** The list of the window, one line each (`t` = the translator of app.js), with the tuning step of the settings in Hz. */
export function shortcutList(t, stepHz) {
  const n = (k) => String(Math.round(stepHz * k * 100) / 100);
  return SHORTCUTS.map((s) => t(s.text, s.id === 'tuneBig' ? n(5) : n(1))).join('\n');
}
