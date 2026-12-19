// The reception-state indicator (T51.2): one of five states and the recording beside it, the same definition as
// `crates/cw-app/src/rxstate.rs` of the program (docs/QUESTIONS.md, 2026-12-15). Pure functions, so that the tests run them in Node.

/** Seconds of stream time without a decoded character after which a live input is "waiting for signal". */
export const WAIT_S = 10;

/**
 * The state for the inputs, the first matching condition: `'stopped'` (nothing runs), `'file'` (a WAV or IQ file plays; its overload is
 * not a state), `'overload'` (a live input with a peak above -1 dBFS in the last 2 s), `'waiting'` (a live input whose stream has not
 * begun, or with no character decoded for `WAIT_S` seconds), else `'receiving'`.
 * `{ running, file, overload, quietS, started }`; `quietS` is the stream time since the later of the session start and the last character.
 */
export function rxState({ running, file, overload, quietS, started }) {
  if (!running) return 'stopped';
  if (file) return 'file';
  if (overload) return 'overload';
  if (!started || quietS >= WAIT_S) return 'waiting';
  return 'receiving';
}

/** The symbol before the word, so that the state does not depend on the colour alone. */
export const RX_SYMBOL = { stopped: '○', file: '▶', overload: '▲', waiting: '◐', receiving: '●' };

/** `mm:ss`, as the program writes the time of a recording. */
export function mmss(seconds) {
  const s = Math.max(0, Math.floor(seconds));
  return `${String(Math.floor(s / 60)).padStart(2, '0')}:${String(s % 60).padStart(2, '0')}`;
}

/** The recording beside the state: `● Nagrywanie 01:23`; `t` is the translator of the page. */
export function recLabel(seconds, t) {
  return `● ${t('recording')} ${mmss(seconds)}`;
}
