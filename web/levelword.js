// The level in words and the state of the TNC port as the page says them (T39.46): the same limits and the same
// sentences as `crates/cw-app/src/statusbar.rs` of the program. Pure functions, so that the tests run them in Node.

/** Peaks above this (dBFS) are "too loud": the meter's advice is to keep the peaks below -6 dBFS. */
export const LOUD_DBFS = -6;
/** Peaks below this (dBFS) are "too quiet" once they lasted `QUIET_AFTER_S`. */
export const QUIET_DBFS = -40;
export const QUIET_AFTER_S = 5;
/** The peak of a silent input: the meter's floor. */
export const SILENT_DBFS = -100;
/** The highest peak that is shown while the level of the sound is held by the level control of a receiver; below `LOUD_DBFS` (T44.38). */
export const HELD_MAX_DBFS = -7;

/**
 * The peak as the meter and the words show it. The level control of a receiver is wide open until it has heard something, so its first samples are at
 * full scale whatever comes from the antenna: with `held` such a peak is not "too loud" (`shown_peak` of the program). The receiver has its own light.
 */
export const shownPeak = (peak, held) => (held ? Math.min(peak, HELD_MAX_DBFS) : peak);

/** Keeps when the peak was last above the quiet and the silent limits (seconds of the page's clock); nothing running restarts both. */
export class LevelClock {
  constructor() {
    this.aboveQuietS = 0;
    this.aboveSilentS = 0;
  }

  /** One frame at `now` (seconds). */
  tick(now, running, peak) {
    if (!running || peak >= QUIET_DBFS) this.aboveQuietS = now;
    if (!running || peak > SILENT_DBFS) this.aboveSilentS = now;
  }
}

/**
 * The level in words for a running input: `'silent'` (no sound at all for five seconds, T67.38a), `'quiet'`, `'good'`, `'loud'`, or `null` without a
 * running input or in the first seconds of silence.
 * Overload and peaks above -6 dBFS are loud; a peak below -40 dBFS for five seconds is quiet.
 */
export function levelWord(running, peak, over, clock, now) {
  if (!running) return null;
  if (peak <= SILENT_DBFS && !over) return now - clock.aboveSilentS >= QUIET_AFTER_S ? 'silent' : null;
  if (over || peak > LOUD_DBFS) return 'loud';
  if (peak < QUIET_DBFS && now - clock.aboveQuietS >= QUIET_AFTER_S) return 'quiet';
  return 'good';
}

/**
 * The TNC mark: `'open'`, `'waiting'` (open, but the other side, N1MM, takes no text: not an error),
 * `'closedWhileRunning'` (an error) or `'idle'`; `running` is the decoder running and the port not closed by the user.
 */
export function tncMark(open, running, waiting = false) {
  if (open) return waiting ? 'waiting' : 'open';
  return running ? 'closedWhileRunning' : 'idle';
}

/**
 * The label of the TNC port: `● TNC COM16`, `◐ TNC COM16: waiting for N1MM`, `✕ TNC COM16: closed`, `○ TNC COM16`. `t` is the translator of the page. The page
 * does not know the name of a serial port the browser chose (`port` empty): the label says `TNC` alone.
 */
export function tncLabel(mark, port, t) {
  const name = port ? t('tnc_status', port) : 'TNC';
  if (mark === 'open') return `● ${name}`;
  if (mark === 'waiting') return `◐ ${name}: ${t('tnc_waiting_word')}`;
  if (mark === 'closedWhileRunning') return `✕ ${name}: ${t('tnc_closed_word')}`;
  return `○ ${name}`;
}

/** The level word of the footer (T51.9, as `level_word_for_footer` of the program): none while the reception indicator says `'overload'`, so the footer does not say it twice. The compact bar keeps the word. */
export function levelWordForFooter(rx, word) {
  return rx === 'overload' ? null : word;
}
