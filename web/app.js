// Page logic (main thread): controls, audio capture, messages to and from the decoder worker.
//
//   getUserMedia -> AudioContext -> AudioWorklet (capture-processor.js)
//        -- MessagePort (a pool of transferred buffers) --> decoder-worker.js (wasm)
//   decoder-worker.js -- postMessage --> this file: events, levels, bytes for the serial port
import { text as tr, STRINGS, LANGUAGES, languageFor, loadLanguage } from './strings.js';
import { SCP_NAME, SCP_URL, RBN_DOMAIN, RBN_URL, scpLine, splitAtLink } from './about.js';
import { LearnView, QuizView, panelMark, minRowsPx, LEARN_LOW_H } from './learn.js';
import { resolveLevel, labelText, labelCall } from './wflabel.js';
import { roleOf, listedStation } from './exchcard.js';
import { RadarView, QueueView, PressGate, ageText, queueTag, radarFoldMark, readForecastOn, readSapProfile, ownTempoApplies, nextLines, nextIsFree, SAP_LEVELS, SAP_WPM_RANGE, SAP_STRATEGIES } from './radar.js';
import { StationsView, foldMark, readLimits, levelOf, LEVELS, S5_DB, MAX_WPM_RANGE, MIN_SNR_RANGE, clampNum } from './stations.js';
import { TraceView } from './trace.js';
import { HandView } from './hand.js';
import { Pacer } from './autopace.js';
import { KeyRuns, drawBar, WIDTH_S as KEYBAR_S } from './keybar.js';
import { Transcript, diffText, dimMeanText, MARKING, markingName, UNREADABLE_BELOW } from './transcript.js';
import { TncPort } from './tnc.js';
import { Waterfall } from './waterfall.js';
import { REPEAT_AFTER_MS, REPEAT_MS } from './waterfall-back.js';
import { BAND_HZ, HERE_HZ, khzFixed, narrowestSpan, viewAround, viewName } from './zoom.js';
import { LOOKS, PRESETS, styleOf } from './waterfall-looks.js';
import { SPEED_MIN, SPEED_MAX, SPEED_DEFAULT, SPEED_DEFAULT_V, resolveClick } from './waterfall-levels.js';
import { LISTEN_STALE_S, SideCards, updateSideVisibility, newestCallable } from './cards.js';
import { LevelClock, levelWord, levelWordForFooter, shownPeak, tncMark, tncLabel } from './levelword.js';
import { rxState, RX_SYMBOL, recLabel, WAIT_S } from './rxstate.js';
import { initSegmented, roving, syncSegmented } from './segmented.js';
import { makeWav, openWav } from './wav.js';
import { HEADER_PROBE_BYTES, confirmCenterText, parseCenterInput, parseCenterKhz, centerLineFor, centerText, centerHasUnit, bandName, khzText, splitChosen, skippedFiles, onlyDumpName, refusalText, noteText, readXattrBytes, shortName, wavReason } from './iq-info.js';
import { SHORTCUTS, shortcutOf, shortcutList } from './shortcuts.js';
import { MagnifyUi } from './magnify-ui.js';
import { CqPanel } from './cqplace.js';
import { ReplayUi } from './replay-ui.js';
import { SpotsLink, spotsNode, spotsRadio } from './spots.js';
import { RigLink, operatorTransmits, planTune, audioToRf, radioJson, radioToneOfRf, khzText as rigKhzText, STALE_AFTER_S, DEFAULT_PITCH_HZ, FREQ_MIN_HZ, FREQ_MAX_HZ } from './rig.js';
import { parseThreshold, parseNumberText, settleNumber, normalizeBridgeBase, oneOf, storageWorks, validDxCall } from './settings.js';
import { Usage, usageWanted } from './usage.js';
import { SdrLink, parseDial, dialText, dialForClick, LISTEN_TONE_HZ, unixAt, awayBetween, Outage, AUDIO_RATE as SDR_RATE, lostText, LostWatch } from './sdr.js';
import { BAR, BAR_STEPS } from './bar-plan.js';
import { WidePanel, FOLLOW_AVAILABLE } from './waterfall-wide.js';

const WIDE_FRAGMENT_BYTES = 256 * 1024 * 1024; // the most of a file the page indexes (cw_iq::info::PAGE_FRAGMENT_MAX_BYTES)

const ALLOWED_RATES = [8000, 12000, 16000, 22050, 44100, 48000, 88200, 96000, 176400, 192000];
const WANTED_RATE = 48000;
const BLOCK = 2048;
// the microphone's blocks are BLOCK frames at this rate (about 43 ms); a file plays in blocks of the same length of time (UX38b-6)
const CAPTURE_RATE = 48000;
// Blocks the capture worklet may have out at the same time: 6 s of the microphone. The worker is one thread: a second reading of a
// transmission (the second opinion, T67.7) runs inside `push_audio` and holds it up, and the blocks that come meanwhile must wait in
// the pool instead of being dropped (16 blocks were 0.68 s; a reading of a long transmission takes longer). The cost is 141 blocks of
// 8 KB, and a worker that cannot keep up lets the text run up to 6 s late before the overruns begin.
const POOL = Math.ceil((6 * CAPTURE_RATE) / BLOCK);
const HEADER = 2;

const $ = (id) => document.getElementById(id);

// Per-viewer conveniences only: the page works without storage.
const store = {
  get(key, fallback) {
    try {
      const v = localStorage.getItem(`cw.${key}`);
      return v === null ? fallback : v;
    } catch {
      return fallback;
    }
  },
  set(key, value) {
    try {
      localStorage.setItem(`cw.${key}`, String(value));
    } catch {
      // private window, blocked storage or a full one: the page works, but the settings are not kept (the note in Settings says so)
      storageFailed = true;
      renderStorageNote();
    }
  },
};
let storageFailed = false;
/** The anonymous counts of the published page (FUNC9); silent everywhere else. */
const usage = new Usage({ wanted: () => $('usage-check').checked });

/**
 * A numeric field after the typing: the text is clamped to the range of the field (`min`, `max`, whole numbers) and written back, so the field shows the
 * value the decoder uses and the storage keeps it; a text that is no number gives `fallback`. Returns the value.
 */
function settleField(id, fallback) {
  const el = $(id);
  const { value } = settleNumber(el.value, { min: Number(el.min), max: Number(el.max), whole: true, fallback });
  if (el.value !== String(value)) el.value = String(value);
  return value;
}

/** A number as a numeric field of the Learn area shows it: the decimal mark of the language (a comma in Polish), no trailing zeros (T56.4). */
function fieldNumText(n) {
  const text = String(Math.round(n * 10) / 10);
  return DECIMAL_COMMA.has(app.lang) ? text.replace('.', ',') : text;
}

/**
 * A numeric field of the Learn area after the typing (T56.4, T56.6): a comma or a point is the decimal mark; the value is clamped to the range of the
 * field and written back, so the field shows what is used and the storage keeps it; a text that is no number keeps `current`. A text that had to be
 * clamped or refused gets a visible note (`field_note`) in `noteId`, a good one clears it. Returns the value in force.
 */
function settleRangedField(id, noteId, current, whole) {
  const el = $(id);
  const lo = Number(el.min);
  const hi = Number(el.max);
  const typed = el.value.trim();
  const { value } = settleNumber(typed, { min: lo, max: hi, whole, fallback: current });
  const n = parseNumberText(typed);
  const fine = n !== null && Math.abs(n - value) < 1e-9;
  el.value = fieldNumText(value);
  const note = $(noteId);
  note.hidden = fine;
  keepText(note, fine ? null : () => t('field_note', fieldNumText(lo), fieldNumText(hi), fieldNumText(value)));
  return value;
}

/** Fills a numeric field from the storage with the value in force (a stored value out of the range, or no number, is mended). */
function loadField(id, key, fallback) {
  const el = $(id);
  el.value = String(settleNumber(store.get(key, String(fallback)), { min: Number(el.min), max: Number(el.max), whole: true, fallback }).value);
}

/** The address typed in a bridge field, normalised (`http://` added, spaces and a closing slash dropped): `{base, bad}`, see `normalizeBridgeBase`. */
function bridgeAddress(id) {
  return normalizeBridgeBase($(id).value);
}

/** The bridge field after the typing: a good address is written back as it is used (with `http://`) and stored. */
function settleBridgeField(id, key) {
  const { base, bad } = bridgeAddress(id);
  if (!bad) $(id).value = base;
  store.set(key, bad ? $(id).value.trim() : base);
}

/** The note in Settings that the settings will not be remembered (storage blocked or full), shown once something shows it is so. */
function renderStorageNote() {
  const note = document.getElementById('storage-note');
  if (note) note.hidden = !storageFailed;
}

/** An enum-like setting from the storage: a stored value that is no option of the list is replaced by `fallback` and the storage is mended. */
function storedChoice(id, key, fallback) {
  const raw = store.get(key, fallback);
  const value = oneOf(raw, [...$(id).options].map((o) => o.value), fallback);
  if (value !== raw) store.set(key, value);
  return value;
}

const app = {
  listen: null, // listening to a track of the file (T43.8)
  lang: 'pl',
  state: 'idle', // idle | starting | running | stopping
  pointerFocus: null, // the button the mouse focused last (its Space is the audio file's, T57.1)
  worker: null,
  workerReady: null,
  loaded: null, // {ms, simd, model, version}
  loadFailed: false, // the model or the decoder did not load: the state says so and Start is off (T39.44)
  levelClock: new LevelClock(), // when the level was last above the quiet and the silent limits (the words of the level, T39.46)
  tncUserClosed: false, // the user closed the TNC port: that is not an error (T39.46)
  waiters: new Map(), // message type -> queue of {resolve, reject}: the worker answers in the order it was asked
  ctx: null,
  stream: null,
  source: null,
  node: null,
  wavRun: null,
  secondPlace: null, // {on, why} from the decoder worker, null before the first session
  sdrRun: null, // the SDR of the bridge that is received (the same object as `wavRun`: it swaps sessions and stops like a file) or null
  tracks: [], // the confirmed tracks (Hz) seen in the spectrum, from the decoder (T39.67)
  textKept: false, // the text of an earlier session stays under a file that was opened over a capture (its cards start fresh)
  captureStopped: false, // a file was opened over a running capture, which it stopped (L6-U6)
  wavFile: null, // the file that is opened or plays (a File), else null: Start is the sound card
  wavResume: null, // the file that was played last: {file, frame, total, rate, ended}; its bar stays, Start goes on from `frame` unless `ended` (T55.6, T62.2)
  wavScrub: false, // the slider of the file is being dragged: the progress does not move it
  iq: null, // the IQ recording that is open: {file, xattr, info, centerText} (T43.2), else null
  iqOffer: null, // a two-channel file that plays as audio and can be opened as IQ: {file, xattr} (T43.2b), else null
  focusRun: false, // the next time Start can take the focus it gets it (after "Open as audio")
  iqTyped: null, // the frequency typed for an IQ file that went to audio, for the way back: {file, text} (T43.2b), else null
  idleWaiters: [], // resolved when the state becomes idle (a new file waits for the old one to end)
  recording: null,
  inputLabel: '',
  rate: 0,
  level: -120,
  soundStopped: null, // since when the browser gives no sound of the running capture (`performance.now()`), null while it does
  clipUntil: 0,
  otherTone: null, // a clear signal somewhere else than where the decoder listens, Hz (T67.38a)
  lastCharT: null, // stream time of the last decoded character that is not a space (the reception state, T51.2)
  stats: { dropped: 0, streamTime: 0, busyMs: 0, audioS: 0, calls: 0, maxCallMs: 0 },
  wavSeconds: null, // the place in the playing file, seconds
  note: null, // the RTTY tuning note of the status bar
  fileDivider: null, // the name of a file that starts over a capture (a line in the transcript)
  inputChannelCount: 0, // channels of the device of the last capture start (T39.63), 0 = not known
  wavLoaded: null, // a file that openWavFile has read and checked, for startWav
  wpm: null,
  rtty: false, // the RTTY receiver is selected (a mode button of the bar, as on the desktop)
  transcript: null,
  ws: 'ragchew',
  offlineReady: false,
  offlineAsk: null, // the timer of the next question to the service worker about it
  scpText: '',
  scpName: '',
  scpSeq: 0, // the number of the last question about the callsign book; an older answer is ignored
  scpInfo: null, // the callsign book the About tab shows: {loaded, release}, from the worker
  contextNote: null, // () => the text of the note by the context switch, made when it is drawn (the language)
  secondFile: null, // whether the worker read the character model of the second opinion (T67.7); null before or when not asked for
  contextFailed: false, // the files of the context could not be read: the text goes on without it, the choice of the person stays (T67.39)
  contextMissing: 0, // how many files the network did not give (Infinity: the context does not work without them); they are asked for again
  contextBusy: 0, // reads of the context files going on
  contextRetry: null, // the timer of the next try
  contextWait: 0, // its delay in ms
  contextError: '', // the message about them while it may stand in the banner
  rttyFailed: false, // the same for RTTY, whose switch goes off until the next try
  rollingFiles: null, // {lm, words}: which files of the "revise as it goes" configuration the worker read (T48.10); null before or when not asked for
  tnc: null,
  tncMessage: '',
  tncDroppedShown: false, // the warning about text that did not reach the port is on the warning banner
  onTnc: null,
  wf: null,
  modeBeforeIq: null, // the view and the receiver chosen before an IQ file took the window (syncIqMode)
  startedWith: '', // the settings the last session was started with (settingsKey)
  sessionContext: '', // the context (switch and profile) of the running session, see contextKey()
  contextSeq: 0, // numbers the changes of the context of a running session (the newest wins)
  fileSession: false, // the running session (or the last one) plays a file
  sessionDecoder: null, // the decoder of the running session: neural, classic or rtty
  swapping: false, // the receiver is being replaced in a running session
  lastReceiver: null, // CW or RTTY: the receiver of the latest session
  tutorial: null, // {step} while the first-run tutorial is open
  pendingBeep: null, // the alarm whose beep is played at the end of the batch of events
  stopRequested: false, // Stop was pressed during that
  sdrOpens: null, // the bridge is opening its receiver and Start waits for it: { cancelled } (T44.38)
  transcriptChannels: new Map(),
  iqText: null, // {file, hz}: the open IQ file whose text is the newest one, and the centre frequency that its rows have (0: none)
  iqCenterTimer: 0,
  chList: [], // open channels as last reported: {channel, freq_hz, wpm}
  channelCalls: new Map(), // channel -> the callsign label at its tone (T39.2): `CQ <call>` or the caller's call
  tuneSeq: 0,
  tuneWaiters: new Map(),
  flash: null,
  anchorMs: 0,
  outage: new Outage(), // whether the receiver of the bridge is away, and since when
  away: 0, // the seconds without a receiver that the hours do not know, as of the last look
  awayTold: 0, // the same, as the worker was told them last
  clockPoints: [], // {t, unix}: where the receiver of the bridge came back after an outage (T44.41)
  sideCards: null,
  catalogue: [], // the contests: {id, name, exchange, rule, note, checked, ...}
  contest: '', // id of the chosen contest or '' for the manual exchange
  myCall: '',
  myCallSeq: 0,
  watchSeq: 0,
  watchValid: [], // the watched callsigns that passed the check
  alerts: [], // newest first, at most 20
  alertsReplaced: [], // the latest alarms for a similar callsign whose row an exact one of the final text has (T67.16)
  banner: null, // {alert, shownAt}
  alarmMarks: new Map(), // channel -> until (ms)
  titleMarked: false,
  alertCtx: null,
  shortcutLog: [], // the ids of the shortcuts that did something (read by the tests)
  tncChosen: false, // a serial port was chosen in this visit (the status bar shows the TNC state only then)
  keyRuns: new KeyRuns(), // the key-down stretches of the dots-and-dashes bar (T49.6)
  learnPick: null, // the channel the learner picked on the card of the stations (T49.8); null = the one that spoke last
  stationsView: null,
  radarView: null, // the Radar card of the Contest area (M50)
  queueView: null, // the buttons of the queue "Next Best Station" (T50.4)
  radarGate: null, // keeps the Radar card still while one of its buttons is held down (`PressGate`)
  sapReveal: 0, // the id of the last action of the queue that brings the line of its station into view
  sapId: 0,
  lastRadar: null, // the last list of the Radar (read by the tests)
  traceView: null,
  lastTrace: null,
  handView: null, // the class of the hand of the operator under the last row (T49.17)
  lastHand: null,
  quizView: null, // the question of the quiz after an exchange (T49.12)
  lastQuiz: null, // the last question the session sent (read by the tests)
  cq: null, // "A place for CQ" (FUNC4.3): `CqPanel`, made at the start of the page
  magnify: null, // "Magic selection" (T50.7): `MagnifyUi`, made at the start of the page
  replay: null, // "Replay of the DX" (FUNC5.4): `ReplayUi`, made at the start of the page
  monitor: null, // the monitor of the running capture (T49.4): {node, view, follow, replaySecs}
  clearUndo: null, // {taken, until}: what the last Clear took away, for Undo
  clearUndoTimer: 0,
  beeps: [], // what was played (read by the tests)
};
window.__cw = app; // read by the tests
app.viewConfig = viewConfig; // the view the decoder gets (tests)

function t(key, ...args) {
  return tr(app.lang, key, ...args);
}

/** The list of shortcuts in the settings, with the tuning step of the settings in it. */
/** A number with the decimal mark of the language: a comma in Polish, a point in English. */
export function decimalText(n, decimals, lang = app.lang) {
  const text = Number(n).toFixed(decimals);
  return DECIMAL_COMMA.has(lang) ? text.replace('.', ',') : text;
}

/** The value by every slider: `20 pt`, `45,0 dB`, `100 %`, `0,30` (the program shows the same). */
function renderRangeValues() {
  $('text-size-out').textContent = `${$('text-size').value} pt`;
  $('contrast-out').textContent = `${decimalText($('contrast-range').value, 1)} dB`;
  $('brightness-out').textContent = `${$('wf-brightness').value} %`;
  $('volume-out').textContent = decimalText($('alert-volume').value, 2);
  $('speed-out').textContent = wfSpeedText(); // its unit is a word
}

function renderShortcuts() {
  $('shortcuts-text').textContent = shortcutList(t, tuneStep());
  renderWaterfallLabel();
}

/** The spoken label of the waterfall names the tuning step of the settings. */
function renderWaterfallLabel() {
  const step = tuneStep();
  $('waterfall').setAttribute('aria-label', t('wf_aria', step, Math.round(step * 5 * 100) / 100));
}

// ---------- language and theme ----------

/** Sets the copies of the waterfall panel from the originals (set by `setupWfPanel`); the language change calls it too. */
let syncWfPanel = () => {};

/** The elements that `selector` finds on the page and in the window of the compact bar, which has a document of its own. */
function everywhere(selector) {
  return [document, compact.win?.document].flatMap((doc) => (doc ? [...doc.querySelectorAll(selector)] : []));
}

const keptTexts = new Map(); // element -> () => its text

/** Puts a text with values in it (a warning, "use a number from 5 to 60") into an element where it stays: kept as the function that makes it, for a change of the language. `null` empties the element. */
function keepText(el, make) {
  if (make) keptTexts.set(el, make);
  else keptTexts.delete(el);
  const text = make ? make() : '';
  if (el.textContent !== text) el.textContent = text;
}

function applyLanguage(lang) {
  app.lang = LANGUAGES.some((l) => l.code === lang) ? lang : 'en';
  document.documentElement.lang = app.lang === 'zh' ? 'zh-Hans' : app.lang;
  if (compact.win) compact.win.document.documentElement.lang = document.documentElement.lang;
  for (const el of everywhere('[data-i18n]')) el.textContent = t(el.dataset.i18n);
  syncSpanQuick();
  for (const el of everywhere('[data-i18n-title]')) el.title = t(el.dataset.i18nTitle);
  for (const [el, make] of keptTexts) keepText(el, make);
  for (const el of document.querySelectorAll('[data-i18n-aria]')) el.setAttribute('aria-label', t(el.dataset.i18nAria));
  for (const el of document.querySelectorAll('[data-i18n-placeholder]')) el.placeholder = t(el.dataset.i18nPlaceholder);
  syncSegmented(); // the labels of the button groups
  syncWfBack();
  app.learnView?.render();
  app.quizView?.render();
  app.stationsView?.render();
  if (app.stationsView) { syncStationsFold(); syncStationsControls(); } // (the decimal mark of the level)
  syncLearnPanels();
  app.radarView?.render();
  app.queueView?.render(); // the buttons of the queue over the cards
  if (app.radarView) { syncRadarFold(); syncExchangeFold(); }
  app.traceView?.render();
  app.handView?.render();
  renderMonitor();
  renderFileBar();
  renderChannelInfo();
  renderDecoder();
  syncRolling();
  renderIq(); // the texts of an open IQ recording follow the language
  app.wide?.requestDraw(); // and the notes in its picture
  const dial = parseDial($('sdr-dial').value);
  if (dial !== null) $('sdr-dial').value = dialText(dial, commaLang());
  renderSdr(); // and those of the SDR
  sdrDialChanged(); // (and the name of the Demo in the label of the input)
  app.replay?.languageChanged();
  fitCqButton();
  app.cq?.render();
  if (app.magnify?.open) app.magnify.render(); // and those of the magic selection
  renderListen();
  void refreshListenDevices(); // the default entry of the list of the listening output
  showRttyBaud();
  $('lang-select').value = app.lang;
  fillAboutTab(); // the texts of the About tab follow the language
  renderActiveCalls();
  markTitle(app.titleMarked);
  renderBar();
  renderShortcuts();
  renderRangeValues();
  if (app.wf) app.wf.dirty = true; // (its tooltip)
  syncWfQuick(); // the range that is seen, and what − and + do
  syncWfPanel(); // the copies in the waterfall panel, after what they copy: the labels of the button groups and the values of the sliders
  refreshThresholds();
  if (app.sideCards) {
    app.sideCards.relabel();
    renderRule();
  }
  if (app.transcript) {
    // the texts of the page in the rows of the text, the ones that are there too
    app.transcript.setTexts({
      call: t('call_tip'),
      me: t('sender_me'),
      revised: t('revised_fragment'),
      second: t('rev_second'),
      nobody: t('rev_nobody'),
      noise: t('rev_noise'),
      nothing: t('rev_nothing'),
      raw: (text) => t('rev_raw', text),
      zone: (w) => t('zone_mismatch', w.zone, w.call, w.allowed.join(', ')),
      mark: (clock) => t('mark_line', clock),
    });
    syncTextButtons(); // the tooltip of the off buttons follows the language
    syncDim(); // the tooltip of the switch and of the signs follows the language
    renderNewButton();
    renderAlertList();
    renderBanner();
  }
}

function applyTheme(theme) {
  const th = ['dark', 'light', 'system', 'contrast', 'night'].includes(theme) ? theme : 'dark';
  document.documentElement.dataset.theme = th;
  $('theme-select').value = th;
  if (app.wf) app.wf.dirty = true;
}

/** The colour-blind-safe state colours (the Okabe-Ito set) on or off. */
function applySafeColors(on) {
  document.documentElement.dataset.safe = on ? '1' : '0';
  $('safe-colors').checked = on;
  if (app.wf) app.wf.dirty = true;
}

// ---------- banners and status ----------

/** The error banner; `retry` adds the button that loads the page again (S-7: a model that did not load). */
function showError(message, retry = false) {
  const el = $('error-banner');
  el.textContent = message;
  el.title = '';
  if (retry) {
    const btn = document.createElement('button');
    btn.type = 'button';
    btn.dataset.i18n = 'retry_load'; // a change of the language finds it; the message keeps the words of its moment, as in the program
    btn.textContent = t('retry_load');
    btn.addEventListener('click', () => location.reload());
    el.append(' ', btn);
  }
  // the close button of the program's banner (Esc does the same)
  const close = document.createElement('button');
  close.type = 'button';
  close.className = 'banner-close';
  close.dataset.i18n = 'close_error_btn';
  close.textContent = t('close_error_btn');
  close.addEventListener('click', clearError);
  el.append(' ', close);
  el.hidden = false;
}

/** Takes away the banner that said the context could not be read; another message stays. */
function clearContextError() {
  if (app.contextError && $('error-banner').textContent.startsWith(app.contextError)) clearError();
  app.contextError = '';
}

function clearError() {
  $('error-banner').hidden = true;
  $('error-banner').textContent = '';
}

/** Shows the warning that `make` words, or takes the warning away (`null`). It may stay for hours, so it follows the language. */
function showWarning(make) {
  keepText($('warning-banner'), make);
  $('warning-banner').hidden = !make;
}

/** A short message in the status line (1.5 s unless said otherwise) that the regular updates do not overwrite. */
function flashStatus(text, ms = 1500) {
  app.flash = { text, until: Date.now() + ms };
  renderStatus();
  setTimeout(renderStatus, ms + 50);
}

/** Languages that write the decimal comma (the program's `number_text`; the others write a point). */
export const DECIMAL_COMMA = new Set(['pl', 'de', 'es', 'fr', 'it', 'pt', 'pt-BR', 'ru', 'uk', 'cs', 'nl', 'sv']);

/** A number as it is written in the language of the page, without trailing zeros: `45,45` in Polish, `45.45` in English. */
export function number(n, lang = app.lang) {
  const text = String(n);
  return DECIMAL_COMMA.has(lang) ? text.replace('.', ',') : text;
}

/** The note about the RTTY tuning ("tone out of band", "mark moved"): its own segment of the status bar, in the warning colour, for six seconds (as the program). */
const RTTY_NOTE_MS = 6000;
function noteStatus(text) {
  app.note = { text, until: Date.now() + RTTY_NOTE_MS };
  renderStatus();
  setTimeout(renderStatus, RTTY_NOTE_MS + 50);
}

/** Drops the note of the status bar (a note about the tuning of the receiver that was left does not belong to the new one). */
function clearNote() {
  if (!app.note) return;
  app.note = null;
  renderStatus();
}

function stateText() {
  if (app.flash && Date.now() < app.flash.until) return app.flash.text;
  if (app.loadFailed) return t('state_load_failed');
  if (app.sdrOpens) return t('sdr_link_connecting');
  if (app.state === 'starting') return t('state_starting');
  if (app.state === 'stopping') return t('state_stopping');
  // a file that plays is not the card that listens (L6-U6); after a file over a stopped capture the status says the capture is stopped
  if (app.state === 'running' && app.wavRun?.paused && !app.sdrRun) return t('file_pause');
  // stays when the banner is closed: without it a stopped decoder looks like a quiet band (FUNC7.8)
  if (app.state === 'running' && app.decoderFailed) return t('state_decoder_failed');
  if (app.state === 'running') return t((app.wavRun && !app.sdrRun) || app.iqRun ? 'state_file' : 'state_running');
  if (!app.loaded && app.workerReady) return t('state_loading');
  if (app.captureStopped) return t('state_capture_stopped');
  return t('state_idle');
}

/** The RTTY receiver in the status bar: `45,45 Bd · 170 Hz · NOR · Mark 2125 Hz` (the same as `rtty_status_text` of the program). */
export function rttyStatusText() {
  const { rtty_shift_hz: shift, rtty_reverse: reverse } = rttySettings();
  return t('status_baud', number(boundedNumber('rtty-baud', 45.45)), number(shift), reverse ? 'REV' : 'NOR', number(rttyTones().mark));
}

/** What the reception-state indicator reads now (the same inputs as `rx_inputs` of the program, T51.2). */
function rxInputs() {
  const lost = sdrLinkLost() !== null; // it brings nothing: the last text and level are old
  const running = app.state === 'running' || app.sdrOpens !== null;
  const t0 = app.stats.streamTime;
  const heard = app.lastCharT !== null && app.lastCharT <= t0 ? app.lastCharT : -Infinity;
  return {
    running,
    file: running && ((app.wavRun && !app.sdrRun) || Boolean(app.iqRun)),
    overload: !lost && (performance.now() < app.clipUntil || Boolean(app.sdrRun && sdrUi.link?.state?.overload)),
    // the stream time stands while the browser gives no sound: its own seconds count then
    quietS: Math.max(0, t0 - Math.max(heard, 0)) + (app.soundStopped === null ? 0 : (performance.now() - app.soundStopped) / 1000),
    started: !lost && t0 > 0,
  };
}

/** Draws the reception state and the recording beside it (the first two places of the status bar). */
function renderRxState() {
  const state = rxState(rxInputs());
  const chip = $('status-rx');
  const lost = sdrLinkLost(); // an SDR that brings nothing says its own state, as in the program
  const word = t(lost ?? `rx_${state}`);
  const text = `${RX_SYMBOL[state]} ${word}`;
  if (chip.textContent !== text) {
    // the symbol in a box of its own: the half circle is drawn by the style at the size of the others (T51.9)
    const symbol = document.createElement('span');
    symbol.className = 'rx-sym';
    symbol.textContent = RX_SYMBOL[state];
    chip.replaceChildren(symbol, ` ${word}`);
  }
  if (chip.dataset.state !== state) chip.dataset.state = state;
  const tip = lost ? sdrStatusText() : t(`rx_${state}_tip`);
  if (chip.title !== tip) chip.title = tip;
  const rec = $('status-rec');
  const recText = app.recording ? recLabel(app.recording.bytes / 2 / app.recording.rate, t) : '';
  if (rec.textContent !== recText) rec.textContent = recText;
  rec.hidden = !recText;
}

/**
 * The line of the empty text area when a clear signal is somewhere else than where the decoder listens (T67.38a; the program's `elsewhere_line`):
 * one signal, CW, a live input or a sound file that plays, nothing decoded for WAIT_S and no text there. The worker is asked only while the line may show.
 */
function renderElsewhere() {
  const inputs = rxInputs();
  // (for the state a file is "playing", whatever it has; the operator looks at the same empty text, T67.46b)
  const waits = rxState(inputs) === 'waiting' || (inputs.file && inputs.quietS >= WAIT_S);
  const wanted = app.wf && $('mode-select').value !== 'multi' && !rttySelected() && !app.iqRun && inputs.started && waits && !app.transcript.hasText();
  const ask = wanted ? { hz: readNumber('freq-input', 600), reach: Math.min(500, Math.max(10, readNumber('capture-input', 100))), shown: app.wf.edgesHz() } : null; // to be clicked, the tone has to be in the picture
  const key = JSON.stringify(ask);
  if (app.otherAsk?.key !== key || app.otherAsk.worker !== app.worker) {
    const asked = app.otherAsk?.worker === app.worker;
    app.otherAsk = { key, worker: app.worker };
    app.otherTone = null; // the answer was for another tone
    if (ask || asked) app.worker?.postMessage({ type: 'othertone', ask }); // a worker that was asked nothing has nothing to end
  }
  const line = $('tone-elsewhere');
  putText(line, app.otherTone === null ? '' : t('tone_elsewhere', number(Math.round(app.otherTone / 10) * 10)));
  putHidden(line, app.otherTone === null);
  renderEmptyText();
}

/**
 * What the empty text area says (T67.46b; the program's `empty_text_line`): that the input is silent or too quiet, before the first start how to begin, else that
 * the text comes here. The line of a signal on another tone stands instead of it (`renderElsewhere`).
 */
function renderEmptyText() {
  const rtty = rttySelected();
  if (app.state === 'running') app.hasRun = true;
  const word = levelWordNow();
  const sentence = (text) => text.charAt(0).toLocaleUpperCase() + text.slice(1);
  const level = word === 'silent' ? sentence(t('level_silent')) : word === 'quiet' ? `${sentence(t('level_status', t('level_quiet')))}. ${t('level_quiet_tip')}` : null;
  const begin = !app.hasRun && !rtty && $('mode-select').value !== 'multi';
  const text = level ?? t(app.sdrOpens ? 'sdr_opening' : begin ? 'tut_begin_text' : rtty ? 'rtty_empty' : 'text_empty');
  const field = $('decoded-text');
  if (field.dataset.placeholder !== text) field.dataset.placeholder = text;
  field.toggleAttribute('data-warn', level !== null);
}

function renderStatus() {
  const status = $('status-state');
  const stateLabel = stateText();
  if (status.textContent !== stateLabel) status.textContent = stateLabel;
  // the plain states are said by the indicator in front of it (T51.2); a transition, a failure or a note stays here
  status.hidden = stateLabel === t('state_idle') || stateLabel === t('state_running') || stateLabel === t('state_file');
  renderRxState();
  renderElsewhere();
  // as the status bar of the desktop window: time, input, model (the baud rate in RTTY), mode, TNC
  // an IQ file that plays: the place in the file (the last channel of the plan closes after the end of the file: not past it)
  const iqAt = app.iqRun && app.iqRun.pos && app.iqRun.pos.t !== null ? Math.min(app.iqRun.pos.t, app.wide && app.wide.ext ? app.wide.ext.duration_s : Infinity) : null;
  // a file that waits after Stop shows its place, not "0,0 s" (T57.1 D4)
  const seconds = app.state !== 'running' ? (fileWaits() && app.wavSeconds !== null ? app.wavSeconds : 0) : iqAt !== null ? iqAt : app.wavRun && app.wavSeconds !== null ? app.wavSeconds : app.stats.streamTime;
  $('status-time').textContent = t('time', decimalText(seconds, 1));
  $('status-input').textContent = app.iqRun && app.iq ? t('iq_status', app.iq.info.name, loc(app.iq.info.rate_text)) : app.state === 'running' && app.rate ? t('input_label', app.inputLabel, app.rate) : app.iq && app.state === 'idle' ? t('iq_status', app.iq.info.name, loc(app.iq.info.rate_text)) : '';
  $('status-input').title = $('status-input').textContent; // a long name is cut by the bar: the whole of it is here (T55.5)
  const decoder = $('decoder-select').value;
  const label = decoder === 'neural' && app.loaded?.model ? t('model_label', app.loaded.model) : t('decoder_' + decoder);
  $('status-model').textContent = app.rtty ? rttyStatusText()
    : app.loaded && !app.loadFailed ? `${label} · ${app.loaded.simd ? t('simd_on') : t('simd_off')}` : '';
  // CW only: the RTTY receiver has no AFC
  $('status-afc').textContent = app.rtty ? '' : t($('afc-check').checked ? 'afc_on' : 'afc_off');
  $('status-rig').textContent = rigSource() === 'off' ? '' : rigStatusText();
  // an open IQ file has the many-signals view only (the single-signal and RTTY modes are inactive there)
  const iqView = !!app.iq && app.state === 'idle';
  $('status-mode').textContent = t('status_mode', iqView ? t('bar_many') : app.rtty ? 'RTTY' : $('mode-select').value === 'multi' ? t('bar_many') : t('bar_one'));
  const note = $('status-note');
  const noteText = app.note && Date.now() < app.note.until ? app.note.text : '';
  if (note.textContent !== noteText) note.textContent = noteText;
  $('status-offline').textContent = app.offlineReady ? t('offline_ready') : '';
  $('status-overruns').textContent = app.stats.dropped > 0 ? t('overruns', decimalText(Math.max(0.1, app.stats.dropped / (app.rate || 48000)), 1)) : '';
  // what costs the most processor time and can be left out (T67.30)
  $('status-overruns').title = app.stats.dropped > 0 && secondWanted() && secondOffReason() === null ? t('overruns_tip') : '';
  syncContextNote();
  renderTnc();
}

function tncStateText() {
  if (!app.tnc || !app.tnc.supported) return t('tnc_state_off');
  // the other side of the pair (N1MM) takes nothing: not an error, the page waits and goes on decoding
  if (app.tnc.state === 'open') return app.tnc.stalled ? t('tnc_waiting_word') : t('tnc_state_open');
  if (app.tnc.state === 'error') return t('tnc_state_error', app.tncMessage);
  if (app.tnc.busy) return t('tnc_state_busy');
  return t('tnc_state_closed');
}

function renderTnc() {
  const tnc = app.tnc;
  if (!tnc) return;
  const supported = tnc.supported;
  $('tnc-unsupported').hidden = supported;
  $('tnc-help').hidden = !supported;
  // Connect works in the error state too (it releases the old port and asks for a port again)
  $('tnc-connect-btn').disabled = !supported || tnc.state === 'open' || tnc.connecting;
  $('tnc-disconnect-btn').disabled = !supported || tnc.state === 'closed';
  $('tnc-test-btn').disabled = !supported || tnc.state !== 'open';
  // T12.7: the grants to serial ports are forgotten by the browser on request; older browsers cannot
  $('tnc-forget-btn').disabled = !supported || !tnc.canForget || tnc.connecting; // not while a port is being chosen: it would forget it
  $('tnc-forget-btn').title = supported && !tnc.canForget ? t('tnc_forget_unsupported') : '';
  const el = $('tnc-status');
  el.textContent = supported ? tncStateText() : '';
  const waiting = tnc.state === 'open' && tnc.stalled;
  el.className = supported ? (waiting ? 'waiting' : tnc.state === 'closed' && tnc.busy ? 'busy' : tnc.state) : '';
  const multi = $('mode-select').value === 'multi';
  // the long explanation of the waiting state (the banner is not used: N1MM not yet started is the normal order)
  const note = $('tnc-wait-note');
  note.hidden = !(supported && waiting);
  note.textContent = waiting ? t('tnc_stalled') : '';
  $('tnc-single-only').hidden = !(supported && multi); // in the many-signal mode nothing is sent to the port
  $('tnc-second').hidden = !supported || multi || !secondWanted() || secondOffReason() !== null;
  // as in the program: only once a port was chosen, and in the one-signal mode (the port has one text stream)
  // the port as the program says it: open, closed while the decoder runs (an error), or idle (T39.46)
  const show = supported && app.tncChosen && !rttySelected() && !multi;
  const mark = tncMark(tnc.state === 'open', app.state === 'running' && !app.tncUserClosed, waiting);
  const statusTnc = $('status-tnc');
  statusTnc.textContent = show ? tncLabel(mark, '', t) : '';
  statusTnc.className = show ? `tnc-${mark}` : '';
  statusTnc.title = show && waiting ? t('tnc_stalled') : '';
}

function onTncState(s) {
  keepText($('tnc-forget-result'), null); // the answer of the last click is stale once the port changes
  if (s.state === 'open' || s.state === 'error') app.tncChosen = true; // a port was chosen: the status bar names the state from now on
  if (s.kind === 'open' && s.error) showError(t('tnc_error_open', s.error));
  else if (s.kind === 'write') {
    app.tncMessage = s.error;
    showError(t('tnc_error_write', s.error));
  } else if (s.kind === 'lost') showError(t('tnc_lost'));
  else if (s.kind === 'busy') showError(t('tnc_port_busy')); // the close failed: something still holds the port
  // 'stalled' / 'resumed': the other side (N1MM) does not take the text, or takes it again; the status
  // bar and the tab say it (no banner on the waterfall), the page goes on decoding
  renderTnc();
}

/** The text that did not reach the port while it took nothing (`n` = the sum since the gap began; 0 = the gap is over). */
function onTncDropped(n) {
  if (n > 0) {
    app.tncDroppedShown = true;
    showWarning(() => t('tnc_dropped', n));
  } else if (app.tncDroppedShown) {
    app.tncDroppedShown = false;
    showWarning(null);
  }
}

function renderButtons() {
  const idle = app.state === 'idle';
  const run = $('run-btn');
  const running = app.state === 'running';
  const stops = running || app.sdrOpens !== null; // Stop gives the opening of a receiver up too
  run.disabled = (!idle && !stops) || app.loadFailed;
  run.dataset.running = String(stops);
  // after Stop in the middle of a file, Start goes on from the place (T57.1 D4)
  const startTip = fileWaits() ? t('start_file_tip', playbackTime(app.wavResume.frame / app.wavResume.rate)) : '';
  if (run.title !== startTip) run.title = startTip;
  if (app.focusRun && !run.disabled) {
    app.focusRun = false;
    run.focus();
  }
  const runLabel = t(stops ? 'stop' : 'start');
  if (run.textContent !== runLabel) run.textContent = runLabel;
  $('mark-btn').disabled = !running || !app.worker; // the mark needs a decoder that runs, as its keys do (T59.4)
  for (const id of ['device-select', 'refresh-btn', 'scp-file', 'input-channel', 'sdr-use', 'sdr-bridge']) {
    $(id).disabled = !idle;
  }
  // a file is opened when stopped, over a file that plays (the new file replaces the old one) and over a running capture (it stops)
  for (const id of ['open-wav-btn', 'wav-open-btn']) $(id).disabled = !(idle || running);
  $('wav-open-btn').title = t('open_wav_tip');
  // a file over a running capture stops the capture and plays (the program does the same)
  $('open-wav-btn').hidden = false;
  // the receiver can be changed in a live session too (a new session starts in the background)
  for (const id of ['decoder-select', 'mode-rtty-btn']) $(id).disabled = !(idle || (running && !app.swapping)) || $(id).dataset.iqLocked !== undefined; // an IQ file keeps the RTTY button inactive (syncModeLocks)
  if (app.swapping) run.disabled = true; // the receiver is being replaced: Stop waits for it (see stop())
  for (const id of ['device-select', 'refresh-btn', 'input-channel']) $(id).title = idle ? '' : t('device_locked_tip');
  // the input is read at the start: while it runs the controls are grey and the Audio tab says why
  $('input-locked-hint').hidden = idle;
  $('context-check').disabled = !(idle || (running && !app.swapping)) || $('decoder-select').value !== 'neural' || !!app.iqRun || rttySelected();
  $('rtty-context').disabled = !(idle || (running && !app.swapping)); // a session that starts has its files chosen already
  // the reason, on the box and on its words (RTTY has a switch of its own, in the Decoder tab)
  const contextOff = app.iqRun ? 'iq_run_no_context' : rttySelected() ? 'context_rtty' : '';
  $('context-check').title = contextOff && t(contextOff);
  $('context-label').title = t(contextOff || 'context_tip');
  $('context-label').classList.toggle('off', $('context-check').disabled);
  syncRolling();
  renderRecordButton();
  renderFileBar();
  renderMonitor(); // the note about a file without monitor sound follows the state (T56.5)
  if (app.tutorial) renderTutorial();
}

/**
 * Tells the running session the AFC choice when it differs from the one the session was started with. A switch made
 * while the page was starting (after the configuration was read) is sent when the state becomes running.
 */
function syncAfc() {
  if (!app.worker || app.state !== 'running' || app.rtty) return;
  const on = $('afc-check').checked;
  if (on === app.afcSent) return;
  app.afcSent = on;
  app.worker.postMessage({ type: 'afc', on });
}

/** The least time between two announcements of the text (T67.38p). */
const ANNOUNCE_EVERY_MS = 5000;
const announcing = { waiting: [], timer: null };

/**
 * T61.4: tells the screen reader a text that is finished (the text itself does not speak: it is redrawn at every correction). What comes sooner than
 * `ANNOUNCE_EVERY_MS` after the last announcement waits and is told together.
 */
function announceRow(text) {
  if (!text || app.ws === 'learn') return; // "Learn" hides what is not to be seen yet (the mask, the blind mode, the quiz): nothing of it is told
  announcing.waiting.push(text);
  if (announcing.timer === null) announceWaiting();
}

function announceWaiting() {
  announcing.timer = null;
  const region = $('transcript-announce');
  if (app.ws === 'learn') announcing.waiting = [];
  if (!region || announcing.waiting.length === 0) return;
  announcing.timer = setTimeout(announceWaiting, ANNOUNCE_EVERY_MS);
  const span = document.createElement('span');
  span.textContent = `${announcing.waiting.splice(0).join('. ')} `;
  region.append(span);
  while (region.children.length > 6) region.firstElementChild.remove();
}

/**
 * T67.46b: the list of callsigns ends on a whole row. The layout gives it a height (`style.css`, `.calls-card`: it gives way to the text and scrolls); what
 * would show a part of a row goes to the text. With less room than one row only the heading stays.
 */
function fitCalls() {
  const card = $('calls-card');
  const at = card.scrollTop; // a list that is taller for a moment would lose its place
  card.style.maxHeight = '';
  if (!card.open || card.scrollHeight <= card.clientHeight) return;
  const top = card.getBoundingClientRect().top - card.scrollTop; // where the content begins
  const foot = parseFloat(getComputedStyle(card).paddingBottom);
  let whole = card.querySelector('summary').getBoundingClientRect().bottom - top;
  for (const chip of $('calls-list').children) {
    const end = chip.getBoundingClientRect().bottom - top;
    if (end + foot <= card.clientHeight + 0.5) whole = Math.max(whole, end);
  }
  card.style.maxHeight = `${whole + foot}px`;
  card.scrollTop = at;
}

/** The line of the empty Radar card: waiting for a signal while a receiver runs, "not listening" while none does (T57.1, D7). */
function syncRadarNone() {
  const el = $('radar-none');
  const key = app.sdrOpens ? 'sdr_link_connecting' : app.state === 'idle' ? 'radar_idle' : 'stations_none';
  el.dataset.i18n = key;
  el.textContent = t(key);
  app.radarView?.render();
}

function setState(state) {
  app.state = state;
  if (state === 'starting') app.wf?.backLive(); // a stopped waterfall runs again with a new session (FUNC8.5)
  syncRadarNone();
  if (app.wf?.stopped) {
    app.wf.dirty = true; // the mark of a stopped picture says whether the decoder runs
    syncWfBack();
  }
  if (state === 'idle') app.transcript?.closeAll(); // the rows that were still open are finished: they are told
  // T59.2: a window of Ctrl+Shift+B left open to the end of the run is saved with what was typed (the worker still has its session)
  if (state === 'stopping') saveMarkDialog();
  if (state === 'running') app.lastCharT = null; // a new session counts the silence from its own start (T51.2)
  // the cards follow the session too: the swap note and the one-line form say what X can take back (CR38-4)
  if (app.sideCards) app.sideCards.render();
  if (state === 'running') {
    syncAfc();
    if (settingsKey(currentConfig(app.rate)) !== app.startedWith) sendModeChange(); // chosen while the session was starting: it was told the choice before
  }
  renderRig(); // the decoder hears at once that a live capture runs, or has ended (the spots)
  countRun(state);
  if (state === 'idle') {
    const waiting = app.idleWaiters;
    app.idleWaiters = [];
    for (const resolve of waiting) resolve();
  }
  if (state === 'idle') app.quizView?.setData(null); // no session is left to answer the question of the quiz (T49.12)
  if (state === 'idle') {
    // the cards of the stations and the Radar are the live picture: after Stop they would still claim "now" and "0 s ago" (T56.6, T57.6)
    app.stationsView?.setData(null);
    $('stations-none').hidden = false;
    app.lastRadar = null;
    app.radarView?.setData(null);
    app.queueView?.setData(null);
    app.sideCards?.syncMore?.(); // the steps and the previous exchanges fold while the Radar has stations (review T66.12)
  }
  if (state === 'idle' && app.tutorial) app.tutorial.ownCapture = false; // a later session is not the level check's
  renderButtons();
  renderStatus();
  renderIq(); // the panel of an open IQ file stands only while no source runs
  updateWfMarkers();
}

/** The usage counts follow the session (FUNC9): what kind of source and receiver, never which one. The level check of the tutorial is no use of the decoder. */
function countRun(state) {
  if (state === 'idle') usage.end();
  if (state !== 'running' || app.levelCheckStarts) return;
  const { decoder, mode } = currentConfig(app.rate);
  usage.begin({
    source: app.stream ? 'sound_card' : app.iqRun ? 'iq_file' : app.sdrRun ? 'sdr' : app.wavRun ? 'wav_file' : 'sound_card',
    decoder: app.iqRun && !app.stream ? 'neural' : decoder,
    mode: app.iqRun && !app.stream ? 'multi' : mode,
    area: app.ws,
    lang: app.lang,
    version: app.loaded?.version,
    model: app.loaded?.model,
  });
}

/** The switch of the usage counts; only the copy of the page that sends them shows it. */
function initUsage() {
  $('usage-field').hidden = !usage.available;
  $('usage-check').checked = usageWanted(store.get('usage', null));
  $('usage-check').addEventListener('change', () => store.set('usage', $('usage-check').checked ? '1' : '0'));
  // the choice made in another tab of the page counts here at once
  window.addEventListener('storage', (e) => {
    if (e.key === 'cw.usage' || e.key === null) $('usage-check').checked = usageWanted(store.get('usage', null));
  });
  window.addEventListener('pagehide', () => usage.end());
  usage.count('$pageview', { lang: app.lang });
}

// ---------- level meter (updated from requestAnimationFrame) ----------

/** How many of the four meter segments light for a peak in dBFS (as `segments_for` of the window). */
function litSegments(db) {
  return db <= -100 ? 0 : db < -40 ? 1 : db < -20 ? 2 : db < -6 ? 3 : 4;
}

/**
 * The bar has dropped the meter and an overload is shown: the word hangs under the right end of the speed read-out, as the program's
 * (RU5-10, RU6-10). The box of the level read-out is out of the flow then and its static place is the left edge of the bar, so the
 * word is moved by the distance between that edge and the speed read-out. No change to the layout of the bar (the bar vectors).
 */
function anchorClipWord(clipping) {
  const word = $('clip-indicator');
  const dropped = clipping && document.querySelector('.topbar.fit-no-meter');
  const speed = $('speed-readout').getBoundingClientRect();
  if (!dropped || speed.width === 0) {
    if (word.style.left) word.style.left = '';
    return;
  }
  const dx = Math.round(speed.right - $('signal-readout').getBoundingClientRect().left);
  const left = dx > 0 ? `${dx}px` : '';
  if (word.style.left !== left) word.style.left = left;
}

/** The key of the word of each level (T39.46). */
const LEVEL_WORD_KEY = { silent: 'level_silent', quiet: 'level_quiet', good: 'level_good', loud: 'level_loud' };

/**
 * Writes the text of an element, or its `hidden`, only when it is another one. The meter is drawn at every frame, and for the observer of the
 * bar (`watchBar`) the same value written again is a change too: the bar was fitted anew at every frame, on an idle page as well.
 */
function putText(el, text) {
  if (el.textContent !== text) el.textContent = text;
}
function putHidden(el, hidden) {
  if (el.hidden !== hidden) el.hidden = hidden;
}

/** The level in words now; a file may be silent for as long as it likes: no input is to blame (as `level_word_now` of the program). */
function levelWordNow() {
  if (sdrLinkLost()) return null; // the last level is old
  const word = levelWord(app.state === 'running', app.level, performance.now() < app.clipUntil, app.levelClock, performance.now() / 1000);
  return word === 'silent' && rxInputs().file ? null : word;
}

function renderMeter() {
  requestAnimationFrame(renderMeter); // first: an error in one frame must not end the meter and the waterfall for good (T67.51)
  const lost = sdrLinkLost() !== null; // (the last level of a receiver that brings nothing is old, as in `level_meter` of the program)
  if (app.soundStopped !== null || lost) app.level = -120; // no block comes that would say so
  const db = app.level;
  const lit = litSegments(db);
  const meter = $('level-meter');
  const segments = meter.children;
  for (let i = 0; i < segments.length; i++) {
    segments[i].className = i < lit ? (i === 3 ? 'hot' : 'on') : '';
  }
  const tutMeter = $('tut-meter');
  for (let i = 0; i < tutMeter.children.length; i++) tutMeter.children[i].className = i < lit ? (i === 3 ? 'hot' : 'on') : '';
  const clipping = !lost && performance.now() < app.clipUntil;
  // the level in words beside the meter (T39.46): the status bar and the compact bar
  const running = app.state === 'running';
  const nowS = performance.now() / 1000;
  app.levelClock.tick(nowS, running && !lost, db);
  const word = levelWordNow();
  // without any sound the sentence stands alone (`level_place_text` of the program)
  const wordText = word === 'silent' ? t('level_silent') : word ? t('level_status', t(LEVEL_WORD_KEY[word])) : '';
  const statusLevel = $('status-level');
  const footerWord = levelWordForFooter(rxState(rxInputs()), word);
  const footerText = footerWord ? wordText : '';
  if (statusLevel.textContent !== footerText) statusLevel.textContent = footerText;
  const levelClass = word === 'quiet' || word === 'silent' ? 'lv-quiet' : word === 'loud' ? 'lv-loud' : '';
  statusLevel.className = footerWord ? levelClass : '';
  statusLevel.toggleAttribute('data-first', footerWord === 'silent'); // right after the reception state: the end of the bar is cut in a narrow window
  const advice = footerWord === 'quiet' ? t('level_quiet_tip') : footerWord === 'loud' ? t('level_loud_tip') : '';
  if (statusLevel.title !== advice) statusLevel.title = advice;
  const cbLevel = compactElements().level;
  const cbText = word === 'silent' ? '' : wordText; // the place of the state in the compact bar says it already
  if (cbLevel.textContent !== cbText) cbLevel.textContent = cbText;
  cbLevel.hidden = !cbText;
  cbLevel.className = levelClass;
  meter.classList.toggle('clipping', clipping);
  meter.setAttribute('aria-valuenow', String(Math.round(db)));
  putText($('level-db'), db <= -100 ? '-- dBFS' : `${db.toFixed(0)} dBFS`);
  // the live value is in the tooltip too: a page too narrow for the number beside the meter has no other place for it (RU-17)
  const tip = `${t('meter_tip')} (${clipping ? t('overload') : $('level-db').textContent})`;
  if (meter.title !== tip) meter.title = tip;
  putHidden($('clip-indicator'), !clipping);
  anchorClipWord(clipping);
  putHidden($('level-db'), clipping);
  putText($('wpm-readout'), app.wpm === null || word === 'silent' ? t('no_wpm') : String(Math.round(app.wpm)));
  if (app.banner && Date.now() - app.banner.shownAt >= BANNER_MS) closeAlarmBanner();
  if (app.banner?.alert.second) putText($('alert-banner-line'), alarmLine(app.banner.alert)); // (how long ago it was)
  if (app.alarmMarks.size > 0 && Date.now() > Math.min(...app.alarmMarks.values())) updateWfMarkers();
  if (app.wf) app.wf.draw();
}

// ---------- the decoder worker ----------

function ensureWorker() {
  if (app.worker) return app.workerReady;
  const worker = new Worker(new URL('./decoder-worker.js', import.meta.url), { type: 'module' });
  app.worker = worker;
  worker.onmessage = (e) => onWorkerMessage(e.data);
  worker.onerror = (e) => {
    showError(t('err_worker', e.message || 'worker'));
    for (const list of app.waiters.values()) for (const w of list) w.reject(new Error(e.message || 'worker'));
    app.waiters.clear();
    app.wavRun?.rejectBlock?.(new Error(e.message || 'worker'));
    if (app.recording) saveRecording(false);
    worker.terminate();
    app.worker = null;
    app.workerReady = null;
    app.loaded = null;
    spotsState.nodeSent = undefined; // the next worker has no callsign yet (syncSpots sends it)
    spotsState.radioSent = 'null';
    if (app.state === 'running' && !app.wavRun) {
      void teardownAudio().finally(() => setState('idle'));
    }
  };
  app.workerReady = waitFor('loaded').then((m) => {
    app.loaded = m;
    setupWaterfall(m.geometry);
    renderStatus();
    return m;
  });
  app.workerReady.catch(() => {});
  const params = new URLSearchParams(location.search);
  const noSimd = params.has('nosimd');
  app.wf?.newClock();
  // `noplace`: the second opinion is made in the decoder worker, as in a browser that cannot start a worker in it (T67.27; tests and measurements)
  worker.postMessage({ type: 'init', base: './dist/', simd: !noSimd, place: !params.has('noplace') });
  worker.postMessage({ type: 'contrast', db: Number(store.get('contrast', '45')) });
  return app.workerReady;
}

/** Waits for the next message of `type`; waits for the same type are answered in the order they were made. */
function waitFor(type) {
  return new Promise((resolve, reject) => {
    const list = app.waiters.get(type) || [];
    list.push({ resolve, reject });
    app.waiters.set(type, list);
  });
}

/** Takes the oldest waiter of `type`, or null. */
function takeWaiter(type) {
  const list = app.waiters.get(type);
  const w = list ? list.shift() : null;
  if (list && list.length === 0) app.waiters.delete(type);
  return w || null;
}

function onWorkerMessage(m) {
  if (m.type === 'quiet') {
    app.cq?.onQuiet(m);
    return;
  }
  if (m.type === 'othertone') {
    if (app.otherAsk?.key === JSON.stringify(m.ask)) app.otherTone = m.hz; // else the tone was changed in the meantime
    renderElsewhere();
    return;
  }
  if (m.type === 'magnified') {
    app.magnify?.onMagnified(m);
    return;
  }
  if (m.type.startsWith('wide')) {
    if (app.wide) void app.wide.onMessage(m);
    return;
  }
  if (m.type === 'iqlistenaudio') {
    onListenAudio(m);
    return;
  }
  if (m.type.startsWith('iqrun')) {
    onIqRunMessage(m);
    return;
  }
  const w = takeWaiter(m.type);
  if (w) w.resolve(m);
  switch (m.type) {
    case 'film':
      app.replay?.add(filmOf(m));
      break;
    case 'events':
      onEvents(JSON.parse(m.json));
      break;
    case 'scprelease':
      if (m.seq !== app.scpSeq) break; // the answer to an older question (the book changed meanwhile)
      app.scpInfo = m;
      fillAboutTab();
      renderActiveCalls();
      break;
    case 'second':
      app.secondPlace = { on: m.on, why: m.why }; // whether a worker of its own makes the second opinion; read by the tests (T67.27)
      break;
    case 'tnc':
      if (app.onTnc) app.onTnc(m.bytes);
      break;
    case 'spots':
      spotsState.link?.push(JSON.parse(m.json));
      break;
    case 'learn': {
      const snap = JSON.parse(m.json);
      app.learnView?.setSnapshot(snap);
      app.stationsView?.setSelected(learnPickInForce() ?? (snap ? snap.channel : null));
      sendTone();
      break;
    }
    case 'quiz': {
      // the question about the callsign of the exchange that has just ended (T49.12); `null` takes it away
      const data = JSON.parse(m.json);
      if (data) app.lastQuiz = data; // read by the tests
      app.quizView?.setData(data);
      fitLearnBelow(); // the question takes room above the rows (T56.1)
      break;
    }
    case 'trace': {
      // speed and strength under the last row (T49.15); `null` takes it away
      const data = JSON.parse(m.json);
      app.lastTrace = data; // read by the tests
      app.traceView?.setData(data);
      fitLearnBelow();
      break;
    }
    case 'hand': {
      // the class of the hand of the operator under the last row (T49.17); `null` takes it away
      const data = JSON.parse(m.json);
      app.lastHand = data; // read by the tests
      app.handView?.setData(data);
      fitLearnBelow();
      break;
    }
    case 'stations': {
      const data = JSON.parse(m.json);
      app.stationsView?.setData(data);
      $('stations-none').hidden = data.rows.length > 0;
      break;
    }
    case 'radar': {
      // the list of the Contest Radar (M50): rows of the stations of the received slice, from the same code as the program's
      const data = namedByMark(JSON.parse(m.json));
      app.lastRadar = data; // the compact bar, the marks on the waterfall and the tests read it
      // not while a button of the card is held down; a list that waited and is not the newest any more (the session ended) is not drawn
      app.radarGate.run(() => { if (app.lastRadar === data) showRadar(data); });
      break;
    }
    case 'sapresult':
      // the answer to an action of the queue (T50.4): "listen" tunes the sound of the page, as a click on the waterfall; nothing goes to a radio
      if (m.result && m.result.outcome === 'listen' && Number.isFinite(m.result.freq_hz)) listenHere(m.result.freq_hz);
      if (m.id === app.sapReveal && m.result?.outcome === 'applied') app.radarView?.revealChosen(); // the list with the new choice comes next
      break;
    case 'keyruns':
      app.keyRuns.add(JSON.parse(m.json));
      break;
    case 'started':
      app.decoderFailed = null;
      // a new session counts its stream time and channel ids from 0 again: the stretches of the old one would pin the bar's right edge
      app.keyRuns.clear();
      // ... and so would the channel the learner picked on the card of the stations
      if (app.learnPick !== null) {
        app.learnPick = null;
        sendLearn();
      }
      app.stationsView?.setData(null);
      $('stations-none').hidden = false;
      app.lastRadar = null;
      app.radarView?.setData(null);
      app.queueView?.setData(null);
      app.sideCards?.syncMore?.(); // the steps and the previous exchanges fold while the Radar has stations (review T66.12)
      $('radar-none').hidden = false;
      syncRadarNone();
      syncOwnTempo();
      break;
    case 'learnword': {
      // the start of the newest word the sound has reached: the replay (or the loop) goes on from there (T49.4, T49.11)
      const loop = !!app.monitor?.wantLoop;
      if (app.monitor) app.monitor.wantLoop = false;
      if (m.start !== null) {
        const t0 = m.start + (app.monitor?.offsetS || 0);
        if (loop) startLoopCommand({ cmd: 'loopfrom', t: t0 });
        else {
          if (app.monitor) app.monitor.replayWord = true;
          monitorCommand({ cmd: 'replayfrom', t: t0 }, true);
        }
      }
      break;
    }
    case 'stopped':
      if (m.empty) app.emptyCards = JSON.parse(m.empty); // what a Clear shows from now until the next session
      break;
    case 'cards': {
      const cards = JSON.parse(m.json);
      if (app.sideCards) app.sideCards.update(cards);
      if (app.queueView?.stale()) app.radarGate.run(() => app.queueView.render());
      // the callsign at each tone of the horizontal waterfall (T39.2); kept, so that a new channel list gets its labels too
      app.lastCards = cards;
      app.channelCalls = channelCallLabels(cards);
      updateWfMarkers();
      break;
    }
    case 'catalogue':
      onCatalogue(JSON.parse(m.json));
      break;
    case 'spectrum':
      if (app.wf) app.wf.addDb(m.db, m.times, m.numbers, m.zoom);
      break;
    case 'zoomed':
      if (app.wf) app.wf.fine.made(m);
      break;
    case 'pasts':
      if (app.wf) app.wf.pasts(m);
      break;
    case 'tracks':
      app.tracks = m.hz; // the confirmed tracks seen in the spectrum (T39.67)
      break;
    case 'letters':
      if (app.wf) app.wf.setLetters(JSON.parse(m.json), m.number);
      break;
    case 'recordedAudio':
      if (app.recording) {
        app.recording.chunks.push(m.bytes);
        app.recording.bytes += m.bytes.byteLength;
        renderRecordButton();
      }
      break;
    case 'recordingEnded':
      if (app.recording) saveRecording(m.full);
      break;
    case 'clock':
      receiverIsBack(m.t, m.unix, m.late);
      break;
    case 'journalfull':
      warnJournalFull(m.size);
      break;
    case 'journal':
    case 'callchecked':
    case 'tuned': {
      const waiting = app.tuneWaiters.get(m.id);
      if (waiting) {
        app.tuneWaiters.delete(m.id);
        waiting(m.type === 'tuned' ? m.hz : m);
      }
      break;
    }
    case 'level': {
      const db = shownPeak(m.db, app.sdrRun); // the bridge holds the level of its receiver
      app.level = Math.max(app.level - 3, db); // peaks rise at once and fall slowly
      if (db > -1) app.clipUntil = performance.now() + 2000;
      app.stats = { dropped: m.dropped, streamTime: m.streamTime, busyMs: m.busyMs, audioS: m.audioS, calls: m.calls, maxCallMs: m.maxCallMs, elsewhere: m.elsewhere, leftOut: m.leftOut };
      tipSecond();
      app.transcript?.setNow(m.streamTime); // B2: a pause closes the newest transmission, which is then dimmed by its mean
      renderStatus();
      updateCompact();
      break;
    }
    case 'channels': {
      const list = JSON.parse(m.json);
      app.chList = list;
      sendTone();
      // the labels of the tones follow the channels too: the cards may have come before them (T39.36)
      app.channelCalls = channelCallLabels(app.lastCards ?? null);
      updateWfMarkers();
      for (const c of list) rememberChannel(c);
      renderChannelSelect();
      // the tempo is the one of the channel nearest the tuning (T23.12), not of the first channel of the list
      const tuned = readNumber('freq-input', 600);
      // no speed of its own: "--", not the speed of another station (T67.33f)
      const near = list.slice().sort((a, b) => Math.abs(a.freq_hz - tuned) - Math.abs(b.freq_hz - tuned))[0];
      app.wpm = near ? near.wpm : null;
      break;
    }
    case 'error': {
      if (m.where === 'model') {
        // the model did not load when the page started (T39.44): the state says so and Start stays off
        app.loadFailed = true;
        usage.count('load_failed', { lang: app.lang });
        renderButtons();
        renderStatus();
        showError(t('err_load', m.message), true);
        break;
      }
      if (m.where === 'iqrun') {
        // the job or the playback failed: the run ends with the reason
        if (app.iqRun) {
          app.iqRun.error = m.message;
          void stop();
        }
        break;
      }
      if (m.where === 'catalogue') {
        console.warn(t('catalogue_error', m.message)); // the manual exchange works without the catalogue
        break;
      }
      // an error that answers `init` or `start` rejects the promise the page waits for
      const key = ({ init: 'loaded', start: 'started', iqrunstart: 'started', context: 'contextLoaded', book: 'bookLoaded', stop: 'stopped', iqprobe: 'iqprobe' })[m.where];
      const waiting = key ? takeWaiter(key) : null;
      if (waiting) {
        waiting.reject(new Error(m.message));
      } else {
        if (m.where === 'audio' && app.wavRun) {
          app.wavRun.cancelled = true;
          app.wavRun.rejectBlock?.(new Error(m.message));
        }
        showError(t('err_worker', m.message));
      }
      break;
    }
    default:
      break;
  }
}

function onEvents(events) {
  setTimeout(updateCompact, 0);
  for (const e of events) {
    if (e.type === 'paragraph') app.transcript.startParagraph(e);
    else if (e.type === 'char') {
      if (e.text.trim() !== '') app.lastCharT = e.time_s;
      app.decoderFailed = null; // it writes
      app.transcript.addChar(e);
      app.magnify?.heard.push(e.time_s, app.transcript.freq.get(e.channel) ?? 0, e.text); // the main reading, for "Magic selection" (T50.7)
    }
    else if (e.type === 'opened') {
      rememberChannel(e);
      renderChannelSelect();
    }
    else if (e.type === 'closed') app.transcript.closeChannel(e.channel);
    else if (e.type === 'sender') app.transcript.setSender(e);
    else if (e.type === 'mycall') onMyCall(e);
    else if (e.type === 'words') (e.revised ? app.transcript.applyRevisedWords(e.words) : app.transcript.applyWords(e.words));
    else if (e.type === 'revision') app.transcript.applyRevision(e);
    else if (e.type === 'turn') app.transcript.turnAt(e.channel, e.t);
    else if (e.type === 'wordend') app.transcript.wordEnd(e.channel, e.t);
    else if (e.type === 'settled') app.transcript.settle(e.channel, e.t);
    else if (e.type === 'zone') {
      for (const w of e.warnings) app.transcript.addZoneMark({ channel: e.channel, t_end: e.t_end }, w);
    }
    else if (e.type === 'error') showError(t('err_worker', e.message));
    else if (e.type === 'decoder_stopped') {
      app.decoderFailed = e.message;
      showError(t('decoder_failed_note'));
      $('error-banner').title = e.message;
      renderStatus();
      updateCompact();
    }
  }
  app.transcript.keepEnd(); // a correction, a mark or a sender in an older row may have made it higher
  flushBeep();
}

// ---------- waterfall ----------

function rememberChannel({ channel, freq_hz, wpm }) {
  app.transcript.setFreq(channel, freq_hz);
  app.transcriptChannels.set(channel, { freq_hz, wpm });
}

function renderChannelSelect() {
  const select = $('channel-select');
  const multi = !rttySelected() && $('mode-select').value === 'multi';
  $('channel-field').hidden = !multi;
  $('per-channel-field').hidden = !multi; // the switch of the cards per channel stands with the controls of the many-signals mode (RU-17)
  if (!multi) {
    if (select.value) {
      select.value = '';
      app.transcript.filterChannel(null);
    }
    return;
  }
  const channels = Array.from(app.transcriptChannels, ([channel, { freq_hz, wpm }]) => {
    const hz = Math.round(freq_hz);
    // a radio frequency (an IQ file) as the rows have it
    if (hz >= 100000) return [String(channel), `${app.transcript.freqText(freq_hz)}${wpm != null ? ` · ${Math.round(wpm)} WPM` : ''}`];
    return [String(channel), wpm != null ? t('channel_label', hz, Math.round(wpm)) : `${hz} Hz`];
  });
  channels.sort((a, b) => Number(a[0]) - Number(b[0]));
  const options = [['', t('all_channels')], ...channels];
  if (options.length === select.options.length && options.every(([value, label], i) =>
    select.options[i].value === value && select.options[i].text === label)) return;
  const current = select.value;
  select.replaceChildren(...options.map(([value, label]) => new Option(label, value)));
  if (channels.some(([value]) => value === current)) select.value = current;
}

function themeColors() {
  const cs = getComputedStyle(document.documentElement);
  const v = (n) => cs.getPropertyValue(n).trim();
  const night = document.documentElement.dataset.theme === 'night';
  // the labels stand on a dark backing: white in every palette, amber at night (as `Theme::wf_label`)
  return { panel: v('--bg-panel'), dim: v('--text-dim'), error: v('--error'), alarm: v('--mycall-fg'), text: v('--text'), label: night ? '#e0a872' : '#ffffff', ink: v('--bg-window'), ok: v('--ok'), night, warn: v('--warn'), group_window: v('--group-window'), group_prepare: v('--group-prepare'), group_watch: v('--group-watch'), group_outside: v('--group-outside') };
}

/** Chooses the span of the picture by the select of the Appearance tab (the quick choice on the picture uses the same). */
function chooseWfSpan(value) {
  $('wf-span').value = value;
  $('wf-span').dispatchEvent(new Event('change'));
}

const PHONE = matchMedia('(max-width: 600px)');
PHONE.addEventListener('change', () => syncWfQuick());
window.addEventListener('resize', () => syncWfQuick());

/** Shows the view of the picture under it: the span that is pressed, how far − and + go, and the range of a zoomed view. */
function syncWfQuick() {
  // a zoomed view (FUNC8) is none of the three, under the picture and in the settings of the waterfall
  const zoom = app.wf?.zoom ?? null;
  const span = $('wf-span');
  const shown = zoom ? viewName(zoom) ?? '' : span.value;
  for (const b of document.querySelectorAll('#wf-quick button')) {
    b.setAttribute('aria-pressed', String(b.dataset.span === shown));
    b.toggleAttribute('data-chosen', b.dataset.span === span.value);
  }
  if ((zoom ? shown : undefined) !== span.dataset.shown) {
    if (zoom) span.dataset.shown = shown;
    else delete span.dataset.shown;
    syncSegmented();
    syncWfPanel();
  }
  if (!app.wf) return;
  const [lo, hi] = app.wf.shownView();
  const ends = [hi - lo >= BAND_HZ[1] - BAND_HZ[0] - 1e-6, hi - lo <= narrowestSpan(app.wf.tones) + 1e-6];
  const buttons = [$('wf-out'), $('wf-in')];
  const keys = t('sc_wf_zoom').split(/[+\s]/)[0];
  buttons.forEach((b, i) => (b.title = `${b.getAttribute('aria-label')} (${keys}+${i ? '↑' : '↓'})`));
  // a button that goes out at the limit keeps the focus: one press more must not do the opposite
  buttons.forEach((b, i) => b.setAttribute('aria-disabled', String(ends[i])));
  const range = [lo, hi, hi - lo].map((v) => String(Math.round(v)));
  const zoomed = viewName([lo, hi]) === null;
  const [seen, said] = [$('wf-seen'), t('wf_seen', ...range)];
  seen.parentElement.classList.toggle('zoomed', zoomed); // (a phone has room for − and + only while zoomed)
  seen.title = zoomed ? said : '';
  seen.textContent = zoomed && !PHONE.matches ? said : '';
  if (zoomed && (PHONE.matches || seen.scrollWidth > seen.clientWidth)) seen.textContent = `${range[0]}–${range[1]} Hz`;
  tellWfView([lo, hi], zoomed ? said : null);
}

/** Shows the buttons of the stopped picture (FUNC8.5) and tells a screen reader, once, that it stands and that it runs again. */
function syncWfBack() {
  if (!app.wf) return;
  const stopped = app.wf.stopped;
  const focused = document.activeElement;
  $('wf-pause').hidden = stopped;
  for (const id of ['wf-live', 'wf-older', 'wf-newer']) $(id).hidden = !stopped;
  // at the oldest column that can be made "Earlier" goes out; it keeps the focus, as − and +
  $('wf-older').setAttribute('aria-disabled', String(stopped && !app.wf.canGoBack()));
  // the two buttons say the step they make; the words stay for the tooltip and a screen reader
  if (stopped) {
    const secs = app.wf.stepS();
    for (const [id, sign, words] of [['wf-older', '\u2212', 'wf_back_older'], ['wf-newer', '+', 'wf_back_newer']]) {
      const label = `${sign}${secs} s`;
      const name = `${t(words)} (${label})`;
      if ($(id).textContent !== label) $(id).textContent = label;
      $(id).title = name;
      $(id).setAttribute('aria-label', name);
    }
    const mark = app.wf.pastPlate?.short ? app.wf.pastPlate.sentence : '';
    if ($('wf-back-mark').textContent !== mark) $('wf-back-mark').textContent = mark;
  }
  $('wf-panel').classList.toggle('stopped', stopped);
  document.querySelector('.wf-bar').classList.toggle('stopped', stopped);
  // the focus does not go away with its button
  if (stopped && focused === $('wf-pause')) $('wf-live').focus({ preventScroll: true });
  else if (!stopped && ['wf-live', 'wf-older', 'wf-newer'].some((id) => focused === $(id))) $('wf-pause').focus({ preventScroll: true });
  const words = !stopped ? 'wf_back_sr_live' : app.wf.running() ? 'wf_back_sr_stopped' : 'wf_back_sr_still';
  if (stopped !== wfTold.stopped || (stopped && words !== wfTold.words)) {
    wfTold.stopped = stopped;
    wfTold.words = words;
    $('wf-back-sr').textContent = t(words);
  }
}

/**
 * "Earlier" (`older` 1) or "Later" (-1): a step when it is pressed, and more while it is held (the pointer, or Space or Enter on the button): after
 * `REPEAT_AFTER_MS` and then every `REPEAT_MS`, never before the picture of the step before stands, until it is released, the pointer leaves it,
 * the oldest picture or the present is reached.
 */
function heldStep(button, older) {
  let timer = 0;
  const stop = () => {
    clearTimeout(timer);
    timer = 0;
  };
  const step = () => {
    if (!app.wf?.stopped || button.getAttribute('aria-disabled') === 'true') return false;
    app.wf.backStep(older);
    return true;
  };
  const again = () => {
    if (!app.wf?.pastWhole()) timer = setTimeout(again, 20);
    else if (step()) timer = setTimeout(again, REPEAT_MS);
  };
  const start = () => {
    stop();
    if (step()) timer = setTimeout(again, REPEAT_AFTER_MS);
  };
  button.addEventListener('pointerdown', (e) => {
    if (e.button === 0) start();
  });
  // (a finger keeps its events on the button that it began on: whether it has left is asked of its place)
  button.addEventListener('pointermove', (e) => {
    const r = button.getBoundingClientRect();
    if (e.clientX < r.left || e.clientX > r.right || e.clientY < r.top || e.clientY > r.bottom) stop();
  });
  for (const type of ['pointerup', 'pointercancel', 'pointerleave', 'blur']) button.addEventListener(type, stop);
  button.addEventListener('contextmenu', (e) => e.preventDefault()); // a long touch is a held button
  for (const type of ['keydown', 'keyup']) {
    button.addEventListener(type, (e) => {
      if (e.key !== 'Enter' && e.key !== ' ') return;
      e.preventDefault();
      e.stopPropagation();
      if (type === 'keyup') stop();
      else if (!e.repeat) start();
    });
  }
  // a click without a pointer or a key: a screen reader
  button.addEventListener('click', (e) => {
    if (e.detail === 0) step();
  });
}

/** How long the view has to rest before a screen reader hears it, ms: a gesture is many views. */
const WF_REST_MS = 700;
const wfTold = { view: '', timer: 0, stopped: false };

/** Tells a screen reader the range that is seen (`said`) when the view rests, and after the zoom the span that is back (`null`). */
function tellWfView(view, said) {
  const el = $('wf-seen-sr');
  const tell = () => {
    const text = said ?? (el.textContent === '' ? '' : document.querySelector(`#wf-quick [data-span="${viewName(view)}"]`)?.textContent ?? '');
    if (el.textContent !== text) el.textContent = text;
  };
  if (wfTold.view === String(view)) {
    // the same view in another language, or still on its way
    if (!wfTold.timer) tell();
    else wfTold.tell = tell;
    return;
  }
  wfTold.view = String(view);
  wfTold.tell = tell;
  clearTimeout(wfTold.timer);
  wfTold.timer = setTimeout(() => {
    wfTold.timer = 0;
    wfTold.tell();
  }, WF_REST_MS);
}

/** The class `horizontal` marks the horizontal view on the panel (the styles and the tests read it). */
function syncWfOrient() {
  $('wf-panel').classList.toggle('horizontal', $('wf-orient').value === 'horizontal');
}

function setupWaterfall(geometry) {
  if (app.wf || !geometry) return;
  setTuneRange(geometry);
  app.wf = new Waterfall($('waterfall'), geometry, themeColors);
  app.wf.rfLabel = rigAxisLabel; // the radio axis (M40): the label function decides on every draw, the key in renderRig marks it dirty
  initWide();
  renderBar();
  app.wf.onView = syncWfQuick;
  app.wf.onZoomAsk = (ask) => app.worker?.postMessage({ type: 'zoom', ...ask });
  app.wf.onPastAsk = (ask) => app.worker?.postMessage({ type: 'past', ...ask });
  app.wf.onBack = syncWfBack;
  app.wf.pastMarkText = (age) => t('wf_back_mark', age);
  app.wf.awayS = (at) => ageOf(at) - (app.stats.streamTime - at);
  app.wf.pastThenText = (hz) => t('wf_back_then', rigKhzText(hz));
  app.wf.pastStillText = () => t('wf_back_still');
  app.wf.running = () => app.state !== 'idle';
  app.wf.dialNow = dialNow;
  app.wf.zoomTone = () => {
    if (rttySelected()) return boundedNumber('rtty-center', 2210);
    return $('mode-select').value === 'multi' ? null : readNumber('freq-input', 600);
  };
  app.wf.setSpan($('wf-span').value);
  app.wf.tips = { view: () => `${t('wf_view_tip')}\n${t('wf_back_tip')}`, back: (hz) => t('wf_back_to', Math.round(hz)) };
  app.wf.outOfRange = () => t('wf_out_of_range');
  app.wf.lettersWanted = wfLettersWanted;
  app.wf.onLettersAsk = (ask, number) => app.worker?.postMessage({ type: 'letters', ask, number });
  // RTTY: the cursor shows the pair a click would set (display only), red when a tone would fall out of band
  app.wf.preview = (hz) => {
    if (!rttySelected()) return null;
    const cur = rttySettings();
    const space = cur.rtty_reverse ? hz - cur.rtty_shift_hz : hz + cur.rtty_shift_hz;
    const ok = rttyPairOk(rttyCenterForMark(hz, cur.rtty_shift_hz, cur.rtty_reverse), cur.rtty_shift_hz);
    return { tones: [hz, space], ok, label: ok ? `M ${hz} Hz` : `M ${hz} Hz - ${t('tone_out_of_band')}` };
  };
  app.wf.setBrightness(Number($('wf-brightness').value) / 100);
  app.wf.setLevels(store.get('wfauto', '1') === '1', Number($('contrast-range').value));
  app.wf.setOrientation(store.get('wforient', 'vertical') === 'horizontal');
  applyWfLook();
  app.wf.onClick = (frac) => {
    // RTTY: the click puts the mark tone there, as in MMTTY (no snapping, the program does the same)
    // on a stopped picture the tone of the click is the one that the station has now (FUNC8.5); on the live one it is the tone of the click itself
    const seen = geometry.hz_at_left + frac * geometry.hz_span;
    const hz = app.wf.toneNow(seen);
    if (hz === null) noteToneRefused();
    else if (rttySelected()) tuneRtty({ mark: Math.round(hz) });
    else if (app.wf.outsideRange(hz)) {
      // the dimmed part (outside 200-3500 Hz): the tuning stays and the status bar says so, as in the program
      noteToneRefused();
    } else {
      // a confirmed track within 30 Hz takes the click; a station out of reach is only mentioned, the click tunes where it was made (T39.67)
      const at = clickTarget(hz);
      if (at.kind === 'snapped') onWaterfallClick(at.hz);
      else tuneRequest({ kind: 'click', frac: hz === seen ? frac : (hz - geometry.hz_at_left) / geometry.hz_span }).then(onWaterfallClick);
    }
  };
  // a click on the label of a station of the queue chooses it (M66, T66.4); another label leaves the click to the tuning
  app.wf.onLabel = (channel) => {
    const q = app.lastRadar?.sap?.queue;
    if (!queueTag(q, channel)) return false;
    chooseByLabel(channel, q);
    return true;
  };
  app.wf.hoverStation = (hz) => {
    const at = clickTarget(hz);
    return at.kind === 'snapped' ? at.hz : null;
  };
  app.wf.hoverNote = (hz) => {
    if (rttySelected()) return '';
    const at = clickTarget(hz);
    if (at.kind === 'far') return t('wf_station_far', at.station);
    return at.kind === 'snapped' && Math.abs(at.hz - hz) >= 2.5 ? t('wf_snap_to', Math.round(hz), at.hz) : '';
  };
  app.wf.onWheel = (delta, shift) => {
    const step = tuneStep() * (shift ? 5 : 1);
    if (rttySelected()) {
      tuneRtty({ center: boundedNumber('rtty-center', 2210) + delta * step });
      return;
    }
    if ($('mode-select').value === 'multi') return;
    tuneRequest({ kind: 'wheel', freq: readNumber('freq-input', 600), delta, step }).then((hz) => setFreq(hz, true));
  };
  app.wf.onContext = (frac, x, y) => openWfMenu(app.wf.g.hz_at_left + frac * app.wf.g.hz_span, x, y);
  updateWfMarkers();
}

// ---------------------------------------------------------------------------------------------------------------------------
// The radio (M40, T40.11b): the frequency and the transmit state come from the bridge of the page's server (`/api/rig/*`,
// tools/web/rig-bridge.mjs); the page never opens a socket. The rules are the program's (web/rig.js, `plan_tune` of cw-app).
// ---------------------------------------------------------------------------------------------------------------------------

/** How long a refusal or a failure of tuning stays in the status bar, ms (the program's `RIG_NOTE_SHOWN`). */
const RIG_NOTE_MS = 6000;
/** The radio's frequency may differ from the asked one by this much after the read-back, Hz (as the program). */
const RIG_TOLERANCE_HZ = 1;

const rigState = { link: null, linkBase: null, pending: false, note: null, axisKey: '', txSent: false, dialAt: null };

function rigSource() {
  return $('rig-source').value;
}

function rigConvention() {
  // an SDR's reading is the signal at the listening tone, whatever the radio's display shows (the program's `rig_convention`)
  if (app.sdrRun) return { display: 'signal', pitchHz: LISTEN_TONE_HZ };
  return radioConvention();
}

/** What the linked radio's display shows and its pitch (the settings), also while an SDR receives. */
function radioConvention() {
  const pitch = Number($('rig-pitch').value);
  return { display: $('rig-display').value, pitchHz: pitch >= 200 && pitch <= 1500 ? pitch : DEFAULT_PITCH_HZ };
}

/** What the radio says now: `{state, ageS}` (the typed frequency is always fresh and has no mode or transmit state), or null. */
function rigReading() {
  if (app.sdrRun && Number.isFinite(app.sdrRun.dial)) {
    // the SDR's dial is the frequency of the window (the source "SDR", T44.13); the PTT is the linked radio's, when it is read live
    const radio = radioReading();
    const ptt = radio && !radio.typed && radio.ageS <= STALE_AFTER_S && typeof radio.state.ptt === 'boolean' ? radio.state.ptt : false;
    return { state: { freq_hz: app.sdrRun.dial + LISTEN_TONE_HZ, mode: 'CW', ptt }, ageS: 0 };
  }
  return radioReading();
}

/** The radio itself (typed or through the bridge), whatever an SDR does: `{state, ageS}` or null. */
function radioReading() {
  const source = rigSource();
  if (source === 'manual') {
    const khz = Number(String($('rig-manual').value).trim().replace(',', '.'));
    const hz = khz * 1000;
    return hz >= FREQ_MIN_HZ && hz <= FREQ_MAX_HZ ? { state: { freq_hz: hz, mode: 'CW', ptt: null }, ageS: 0, typed: true } : null;
  }
  return source === 'bridge' && rigState.link ? rigState.link.reading() : null;
}

/** What the radio says now, as one text (the tab and the bar): frequency and mode, "TX" while it transmits, or why there is none. */
function rigStatusText() {
  if (rigState.pending) return t('rig_tuning');
  if (rigState.note && Date.now() < rigState.note.until) return rigState.note.text;
  const r = rigReading();
  if (!r) return rigSource() === 'bridge' ? t(bridgeAddress('rig-bridge').bad ? 'bridge_bad_address' : 'rig_status_error') : '';
  const mode = app.sdrRun ? 'SDR' : ['CW', 'CW-R', 'USB', 'LSB'].includes(r.state.mode) ? r.state.mode : '';
  // of an SDR it is the signal that is decoded, as in its strip (the program too); the reading keeps the dial and the tone of 600 Hz
  // (with several signals the field of the tone is off and keeps an old value: the listening tone)
  const tone = !app.rtty && $('mode-select').value === 'multi' ? LISTEN_TONE_HZ : readNumber('freq-input', LISTEN_TONE_HZ);
  const hz = app.sdrRun ? app.sdrRun.dial + tone : r.state.freq_hz;
  let text = t('rig_status_qrg', rigKhzText(hz), mode).trim();
  if (rigSource() === 'bridge' && !app.sdrRun && r.ageS > 2) text = t('rig_status_stale', text);
  if (r.state.ptt === true) text += ` · ${t('rig_status_tx')}`;
  return text;
}

function rigNote(text) {
  rigState.note = { text, until: Date.now() + RIG_NOTE_MS };
  renderRig();
  setTimeout(renderRig, RIG_NOTE_MS + 50);
}

/** The label of an axis tick in radio kHz (`decimals`: of a zoomed view), or null (the audio label stays): while the QRG is old or a tuning waits, never an old RF axis. */
function rigAxisLabel(hz, decimals) {
  const label = (at) => {
    const f = audioToRf(at.state, hz, at.conv);
    return f === null ? null : decimals ? khzFixed(f, decimals) : rigKhzText(f);
  };
  // a stopped picture has the frequencies of its own time (FUNC8.5), whatever the radio does now
  if (app.wf?.past) {
    const then = $('rig-axis').checked || app.sdrRun ? app.wf.dialThen() : null;
    return then ? label(then) : null;
  }
  if ((!$('rig-axis').checked && !app.sdrRun) || rigState.pending) return null;
  const r = rigReading();
  if (!r || r.ageS > 2) return null;
  return label({ state: r.state, conv: rigConvention() });
}

/** The reading of the radio now as the log of the stopped waterfall takes it (FUNC8.5): undefined while a tuning from here waits. */
function dialNow() {
  if (rigState.pending) return undefined;
  const r = rigReading();
  return r && r.ageS <= 2 ? { state: { freq_hz: r.state.freq_hz, mode: r.state.mode }, conv: rigConvention() } : null;
}

/**
 * Tells the decoder whether the operator transmits (T40.9, the radio's PTT through the bridge): what is decoded then is the own signal
 * (no alarm, card or chip; the paragraph is labelled as the operator's). Only a change is sent; a lost bridge or a reading older than
 * 2 s is "not transmitting", so the gate can never stay shut.
 */
function syncTx() {
  const live = app.state === 'running' && !playsFile() && !app.iqRun;
  const on = rigSource() === 'bridge' && operatorTransmits(live, rigReading());
  if (on === rigState.txSent) return;
  rigState.txSent = on;
  app.worker?.postMessage({ type: 'tx', on });
}

/**
 * Hands every new reading of the radio to the decoder while its sound is the one heard: turned by hand, the dial moves the band under the tone, and
 * the channels and the callsigns move with it (T39.36; the rule and the program's `dial_step`: cw-rig `DialWatch`). Not while the radio is being
 * tuned from here. A lost link says nothing: the time of the next reading shows how long it was.
 */
function syncDial() {
  if (rigState.pending) return;
  const heard = app.state === 'running' && !playsFile() && !app.iqRun && !app.sdrRun && !app.rtty;
  const link = heard && rigSource() === 'bridge' && rigState.link?.state ? rigState.link : null;
  const at = link ? link.readAt : null;
  if (at === rigState.dialAt) return;
  rigState.dialAt = at;
  const radio = link ? radioJson(link.state, radioConvention(), { ptt: link.state.ptt }) : 'null';
  app.worker?.postMessage({ type: 'dial', radio, at: (at ?? 0) / 1000 });
}

/** Draws what the radio changed: the status texts and (when its inputs changed) the axis. */
function renderRig() {
  void sdrFollowStep();
  syncTx();
  syncDial();
  app.wf?.noteDial();
  app.cq?.step();
  syncSpots();
  const text = rigStatusText();
  if ($('rig-status').textContent !== text) $('rig-status').textContent = text;
  renderSpots();
  renderStatus();
  const r = rigReading();
  const key = `${$('rig-axis').checked}|${rigState.pending}|${r ? `${r.state.freq_hz}|${r.state.mode}|${r.ageS > 2}` : ''}|${rigConvention().display}|${rigConvention().pitchHz}`;
  if (key !== rigState.axisKey) {
    rigState.axisKey = key;
    if (app.wf) app.wf.dirty = true;
  }
}

/** The fields the source needs, and the link to the bridge (started for the source "bridge", stopped otherwise or when its address changed). */
function applyRig() {
  const source = rigSource();
  $('rig-bridge-field').hidden = source !== 'bridge' && !spotsEnabled();
  $('rig-manual-field').hidden = source !== 'manual';
  for (const id of ['rig-conv-field', 'rig-axis-field', 'rig-tune-field']) $(id).hidden = source === 'off';
  $('rig-tune').disabled = source !== 'bridge';
  $('sdr-follow-rig').disabled = source !== 'bridge'; // "Follow the radio" needs the radio through the bridge
  const addr = bridgeAddress('rig-bridge');
  const base = source === 'bridge' && !addr.bad ? addr.base : null;
  if (base !== rigState.linkBase) {
    rigState.link?.stop();
    rigState.link = null;
    rigState.linkBase = base;
    if (base !== null) {
      rigState.link = new RigLink(base);
      rigState.link.onChange = renderRig;
      rigState.link.start();
    }
  }
  applySpots(); // the spots use the same bridge address (and show it while the switch is on)
}

/**
 * "Tune radio here" (the operator's action: the menu of the waterfall): the rules of `planTune` decide, a refusal is a note and
 * nothing is sent. The radio is set through the bridge; on the read-back the page's tones move by the step and the decoder
 * takes the same step (`shift`), so that no channel is closed and the cards stay (the program does the same).
 */
async function tuneRadioHere(hz, asked) {
  if (app.sdrRun && !sdrFollows()) return tuneSdrHere(hz, asked);
  if (rigState.pending) return;
  // with an SDR in front of the radio the click is on the SDR's axis: the tone of the radio's axis that has the same signal
  const radio = radioReading();
  let audioHz = hz;
  if (app.sdrRun && radio) audioHz = radioToneOfRf(radio.state, app.sdrRun.dial + hz, radioConvention()) ?? hz;
  const plan = planTune({ enabled: $('rig-tune').checked, connected: rigSource() === 'bridge' && !!rigState.link, reading: radio, audioHz, conv: radioConvention() });
  if (!plan.ok) {
    rigNote(t({ off: 'rig_refuse_off', noradio: 'rig_refuse_source', stale: 'rig_refuse_stale', tx: 'rig_refuse_tx', ptt: 'rig_refuse_ptt', range: 'rig_refuse_range' }[plan.why]));
    return;
  }
  const before = radio.state.freq_hz;
  asked?.();
  rigState.pending = true;
  renderRig();
  try {
    const got = await rigState.link.tune(plan.targetHz);
    if (!(Math.abs(got - plan.targetHz) <= RIG_TOLERANCE_HZ)) throw new Error(`${rigKhzText(got)} kHz`);
    // the tones follow the radio by what it really did (the read-back), not by what was asked
    const delta = (plan.shiftAudioHz / (plan.targetHz - before)) * (got - before);
    if (rigState.link.state) {
      rigState.link.state = { ...rigState.link.state, freq_hz: got };
      rigState.link.readAt = rigState.link.now();
    }
    // with an SDR following the radio the dial's move does the shift (`sdrFollowStep`)
    if (!sdrFollows()) shiftTonesBy(delta);
  } catch (e) {
    rigState.pending = false;
    rigNote(t('rig_tune_failed', String(e.message ?? e)));
    return;
  }
  rigState.pending = false;
  renderRig();
}

/** Whether the SDR dial follows the radio (the SDR as a panadapter of the radio, T44.13): the box is on, an SDR receives and a radio is linked. */
function sdrFollows() {
  return $('sdr-follow-rig').checked && !!app.sdrRun && rigSource() === 'bridge' && !!rigState.link;
}

let sdrFollowBusy = false;
/** The signal frequency of the radio the dial last followed, and when a refused move may be tried again (ms). */
let sdrFollowLast = null;
let sdrFollowRetryAt = 0;

/**
 * The SDR dial goes after the radio (the program's `sdr_follow_step`): the signal the radio is on lands at the listening tone, and the tones
 * of the decoder move by the same step. Not while the radio transmits, a tuning from here waits, its reading is old or has no CW mode.
 */
async function sdrFollowStep() {
  if (!sdrFollows()) {
    sdrFollowLast = null;
    return;
  }
  if (sdrFollowBusy || rigState.pending || Date.now() < sdrFollowRetryAt) return;
  const radio = radioReading();
  if (!radio || radio.typed || radio.ageS > STALE_AFTER_S || radio.state.ptt === true) return;
  const signal = audioToRf(radio.state, radioConvention().pitchHz, radioConvention());
  if (signal === null) return;
  // the dial goes after the radio only when the radio moved: between two moves the operator's own dial stays
  if (sdrFollowLast !== null && Math.abs(sdrFollowLast - signal) < 1) return;
  const run = app.sdrRun;
  const target = signal - LISTEN_TONE_HZ;
  const step = target - run.dial;
  if (!(target >= 100000 && target <= 60000000)) return;
  if (Math.abs(step) < 1) {
    sdrFollowLast = signal;
    return;
  }
  sdrFollowBusy = true;
  try {
    const done = await setSdrDial(target);
    if (done) {
      sdrFollowLast = signal;
      if (app.sdrRun === run) shiftTonesBy(-step);
    } else if (done === null) sdrFollowLast = signal; // refused by the receiver: not again until the radio moves (as the program)
    else sdrFollowRetryAt = Date.now() + 3000; // a failed move is tried again later, not at every poll
  } finally {
    sdrFollowBusy = false;
  }
}

// ---------------------------------------------------------------------------------------------------------------------------
// Spots for the logger (M41, T41.7d): the decoder makes the spots, the page hands them to the bridge (`/api/spots`), which serves the logger.
// The rules are the program's: a callsign of the operator, a live capture, a fresh radio frequency; the node and the port are the bridge's.
// ---------------------------------------------------------------------------------------------------------------------------

const spotsState = { link: null, linkBase: null, nodeSent: undefined, radioSent: 'null', kind: '' };

/** The bridge of the program's own port when the page is served by it (the default of `cw-cli bridge --port`). */
const SPOTS_DEFAULT_BRIDGE = 'http://127.0.0.1:8765';

function spotsEnabled() {
  return $('spots-enable').checked;
}

/** Whether characters may give spots: a live capture of CW (a file runs faster than the clock; RTTY has no spots; the stations of the bridge's Demo are not on the air). */
function spotsLive() {
  return app.state === 'running' && !playsFile() && !app.iqRun && !app.rtty && !demoReceives();
}

/** Whether what is received is the Demo of the bridge: its stations are not on the air, so none of them is a spot. */
function demoReceives() {
  return Boolean(app.sdrRun) && sdrUi.link?.state?.name === 'Demo';
}

/**
 * What the spots do now: `{kind, text, short}`: `kind` is `off`, `nocall`, `nobridge`, `nospots` (a bridge without spots), `notlive`, `demo`, `noqrg` or
 * `running`; `text` is the sentence (the tab, the hover text of the bar), `short` the text of the bar (the same as the program's).
 */
function spotsView() {
  if (!spotsEnabled()) return { kind: 'off', text: '', short: '' };
  const wait = (kind, text, short = t('spots_bar_wait')) => ({ kind, text, short });
  if (!spotsNode(app.myCall)) return wait('nocall', t('spots_no_call', t('tab_mycall')));
  const link = spotsState.link;
  if (!link || !link.state) return wait('nobridge', t(bridgeAddress('rig-bridge').bad ? 'bridge_bad_address' : 'spots_no_bridge'));
  if (!link.ready()) return wait('nospots', t('spots_bridge_no_spots'));
  if (demoReceives()) return wait('demo', t('spots_demo'), t('spots_bar_demo'));
  if (!spotsLive()) return wait('notlive', t(app.sdrOpens ? 'spots_bar_wait' : 'spots_wait_live'));
  const r = rigReading();
  if (!r || r.ageS > STALE_AFTER_S) return wait('noqrg', t('spots_no_qrg'));
  return { kind: 'running', text: t('spots_bar', link.state.clients, link.state.sent), short: t('spots_bar_short', link.state.clients, link.state.sent) };
}

/** What the spots say now, as one sentence; empty while the switch is off. */
function spotsStatusText() {
  return spotsView().text;
}

/** Tells the decoder the callsign and the radio the spots are made from; only a change is sent. */
function syncSpots() {
  const node = spotsEnabled() ? spotsNode(app.myCall) : null;
  if (node !== spotsState.nodeSent) {
    spotsState.nodeSent = node;
    app.worker?.postMessage({ type: 'spots', node });
  }
  const radio = node && spotsLive() ? spotsRadio({ live: true, reading: rigReading(), conv: rigConvention(), tuning: rigState.pending }) : 'null';
  if (radio !== spotsState.radioSent) {
    spotsState.radioSent = radio;
    app.worker?.postMessage({ type: 'spotsradio', radio });
  }
}

/** A new decoder (a new worker or a new session) knows nothing yet: the callsign is sent again, the radio is none until the capture runs. */
function forgetSpotsSent() {
  spotsState.nodeSent = undefined;
  spotsState.radioSent = 'null';
  app.worker?.postMessage({ type: 'spotsradio', radio: 'null' });
}

/** The command that starts the bridge for this page: the callsign and the page's own address are filled in. */
function spotsCommand() {
  const node = spotsNode(app.myCall) ?? '<CALL>';
  const port = spotsState.link?.state?.port || 7300;
  const origin = location.origin && location.origin !== 'null' ? location.origin : '<PAGE-ADDRESS>';
  return `cw-cli bridge --spots-port ${port} --spots-node ${node} --allow-origin ${origin}`;
}

/** The dot of the small bar: shown while the switch is on, in the warning state while the spots wait; the sentence on hover. */
function renderSpotsDot(v) {
  const dot = compactElements().spots;
  dot.hidden = v.kind === 'off';
  dot.title = v.text;
  dot.dataset.state = v.kind === 'running' ? 'ok' : 'wait';
}

/** Draws the spots: the tab, the bar, the dot of the small bar and the announcement for a screen reader (only a change of the state is announced). */
function renderSpots() {
  const v = spotsView();
  const set = (id, text) => {
    if ($(id).textContent !== text) $(id).textContent = text;
  };
  set('spots-status', v.text);
  set('status-spots', v.short);
  $('status-spots').title = v.text;
  for (const id of ['spots-status', 'status-spots']) $(id).classList.toggle('warn-text', v.kind !== 'running' && v.kind !== 'off');
  const port = spotsState.link?.state?.port;
  set('spots-howto', port ? t('spots_howto', port) : '');
  set('spots-command', spotsCommand());
  set('spots-fill', t('spots_fill_address', SPOTS_DEFAULT_BRIDGE));
  renderSpotsDot(v);
  $('spots-mycall').hidden = v.kind !== 'nocall';
  $('spots-fill').hidden = !(spotsEnabled() && $('rig-bridge').value.trim() === '');
  if (v.kind !== spotsState.kind) {
    spotsState.kind = v.kind;
    set('spots-announce', v.text);
  }
}

/** The switch and the link to the bridge: started while the switch is on (the address is the Radio tab's), stopped otherwise or when the address changed. */
function applySpots() {
  const on = spotsEnabled();
  $('spots-details').hidden = !on;
  $('rig-bridge-field').hidden = rigSource() !== 'bridge' && !on;
  $('spots-category').classList.toggle('warn-text', on);
  const addr = bridgeAddress('rig-bridge');
  const base = on && !addr.bad ? addr.base : null;
  if (base !== spotsState.linkBase) {
    spotsState.link?.stop();
    spotsState.link = null;
    spotsState.linkBase = base;
    if (base !== null) {
      spotsState.link = new SpotsLink(base);
      spotsState.link.onChange = renderRig;
      spotsState.link.start();
    }
  }
  renderRig();
}

/** The radio moved: the tuned tone and the decoder's channels move by `delta` Hz (the decoder does not close any of them). */
function shiftTonesBy(delta) {
  if (!Number.isFinite(delta) || delta === 0) return;
  if (app.worker && app.state === 'running' && !app.rtty) app.worker.postMessage({ type: 'shift', delta });
  if ($('mode-select').value !== 'multi') {
    // the one-signal view: the tone field follows without a new mode message (the decoder moved its target with the step)
    const f = clampTone(readNumber('freq-input', 600) + delta);
    $('freq-input').value = String(f);
    store.set('freq', f);
  }
  updateWfMarkers();
}

function initRig() {
  $('rig-source').value = ['off', 'manual', 'bridge'].includes(store.get('rig_source', 'off')) ? store.get('rig_source', 'off') : 'off';
  $('rig-bridge').value = store.get('rig_bridge', '');
  $('rig-manual').value = store.get('rig_manual', '');
  $('rig-display').value = store.get('rig_display', 'signal') === 'carrier' ? 'carrier' : 'signal';
  loadField('rig-pitch', 'rig_pitch', DEFAULT_PITCH_HZ);
  $('rig-axis').checked = store.get('rig_axis', '0') === '1';
  $('rig-tune').checked = store.get('rig_tune', '0') === '1';
  const fields = { 'rig-source': 'rig_source', 'rig-bridge': 'rig_bridge', 'rig-manual': 'rig_manual', 'rig-display': 'rig_display', 'rig-pitch': 'rig_pitch' };
  for (const [id, key] of Object.entries(fields)) {
    $(id).addEventListener('change', () => {
      if (id === 'rig-pitch') settleField(id, Number(store.get(key, String(DEFAULT_PITCH_HZ))));
      if (id === 'rig-bridge') settleBridgeField(id, key);
      else store.set(key, $(id).value);
      applyRig();
    });
  }
  $('spots-enable').checked = store.get('spots_enabled', '0') === '1';
  $('spots-enable').addEventListener('change', () => {
    store.set('spots_enabled', $('spots-enable').checked ? '1' : '0');
    applyRig();
  });
  setInterval(syncTx, 500); // a bridge that stops answering must not leave the gate shut (the reading ages without a new one)
  setInterval(renderRig, 500); // ... and the decoder must hear that the radio frequency is no longer fresh (the spots)
  $('spots-mycall').addEventListener('click', () => showTab('mycall'));
  $('spots-fill').addEventListener('click', () => {
    $('rig-bridge').value = SPOTS_DEFAULT_BRIDGE;
    store.set('rig_bridge', SPOTS_DEFAULT_BRIDGE);
    applyRig();
  });
  $('spots-copy').addEventListener('click', async () => {
    try {
      await navigator.clipboard.writeText(spotsCommand());
      flashStatus(t('copied'));
    } catch {
      /* no clipboard (an insecure page): the command is on the screen to select */
    }
  });
  $('sdr-follow-rig').checked = store.get('sdr_follow_rig', '0') === '1';
  for (const [id, key] of [['rig-axis', 'rig_axis'], ['rig-tune', 'rig_tune'], ['sdr-follow-rig', 'sdr_follow_rig']]) {
    $(id).addEventListener('change', () => {
      store.set(key, $(id).checked ? '1' : '0');
      renderRig();
    });
  }
  applyRig();
}

/** The right-button menu of the waterfall (as on the desktop): listen here, copy the frequency. */
function openWfMenu(hz, x, y) {
  const menu = $('wf-menu');
  menu.dataset.hz = String(hz);
  // "Tune radio here": not in RTTY (the program has none there either); off until the setting allows a click to tune
  $('wf-menu-tune').textContent = t(app.sdrRun && !sdrFollows() ? 'menu_tune_sdr' : 'menu_tune_radio');
  $('wf-menu-tune').hidden = rttySelected() || (rigSource() === 'off' && !app.sdrRun);
  $('wf-menu-tune').disabled = !$('rig-tune').checked && !app.sdrRun;
  menu.hidden = false;
  menu.style.left = `${Math.max(4, Math.min(x, window.innerWidth - menu.offsetWidth - 4))}px`;
  menu.style.top = `${Math.max(4, Math.min(y, window.innerHeight - menu.offsetHeight - 4))}px`;
  $('wf-menu-listen').focus();
}

function closeWfMenu() {
  $('wf-menu').hidden = true;
}

/** "Listen here": the one-signal view at this frequency (RTTY: the mark tone goes there). */
export function listenHere(hz) {
  if (rttySelected()) {
    tuneRtty({ mark: Math.round(hz) });
    return;
  }
  const at = Math.round(hz / 5) * 5;
  if (at < tuneRange.min || at > tuneRange.max) {
    noteToneRefused();
    return;
  }
  onWaterfallClick(at);
}

/** Says in the status bar that a tone outside the tuning range was refused (typed, clicked in the dimmed part, or "Listen here" there) and which tuning stays. */
function noteToneRefused() {
  noteStatus(t('cw_tone_range', tuneRange.min, tuneRange.max, storedFreq()));
}

function initWfMenu() {
  $('wf-menu-listen').addEventListener('click', () => {
    const hz = app.wf.toneNow(Number($('wf-menu').dataset.hz));
    if (hz === null) noteToneRefused();
    else listenHere(hz);
    app.wf.backLive(); // a stopped picture runs again, as after a click
    closeWfMenu();
  });
  $('wf-menu-zoom').addEventListener('click', () => {
    app.wf?.setZoom(viewAround(Number($('wf-menu').dataset.hz), HERE_HZ));
    closeWfMenu();
  });
  $('wf-menu-tune').addEventListener('click', () => {
    const hz = Number($('wf-menu').dataset.hz);
    closeWfMenu();
    // the live picture is back when the radio or the dial is asked; a refusal of the rules leaves the stopped one
    tuneRadioHere(Math.round(app.wf.toneNow(hz) ?? hz), () => app.wf.backLive());
  });
  $('wf-menu-cq').addEventListener('click', () => {
    closeWfMenu();
    app.cq.toggle();
  });
  $('wf-menu-magnify').addEventListener('click', () => {
    closeWfMenu();
    app.magnify.toggle();
  });
  $('wf-menu-copy').addEventListener('click', async () => {
    const hz = Math.round(Number($('wf-menu').dataset.hz));
    closeWfMenu();
    if (await copyText(String(hz))) flashStatus(t('copied_call', String(hz)));
  });
  document.addEventListener('pointerdown', (e) => {
    if (!$('wf-menu').hidden && !$('wf-menu').contains(e.target)) closeWfMenu();
  });
  document.addEventListener('keydown', (e) => {
    if (e.key !== 'Escape' || $('wf-menu').hidden) return;
    e.preventDefault(); // used here: a stopped waterfall keeps standing
    closeWfMenu();
  });
}

/** What a click at `hz` means with the confirmed tracks and the capture range of the one-signal view (T39.67; the program's `click_target`). */
function clickTarget(hz) {
  const capture = $('mode-select').value === 'multi' ? Infinity : Math.min(500, Math.max(10, readNumber('capture-input', 100)));
  return resolveClick(hz, app.tracks, capture, tuneRange.min, tuneRange.max);
}

/** Asks the decoder for tuning arithmetic (the code the desktop window uses); resolves with Hz. */
function tuneRequest(msg) {
  return new Promise((resolve) => {
    const id = ++app.tuneSeq;
    app.tuneWaiters.set(id, resolve);
    app.worker.postMessage({ type: 'tune', id, ...msg });
  });
}

/** A click on the waterfall tunes; in the many-signals mode it switches to following that signal. */
function onWaterfallClick(hz) {
  const many = $('mode-select').value === 'multi';
  if (many) {
    $('mode-select').value = 'single';
    store.set('mode', 'single');
    updateModeFields();
    renderTnc();
  }
  app.wf?.keepFor(clampTone(hz));
  setFreq(hz);
  if (many) sendView(); // the cards per channel go with the mode, as when it is changed in its list
}

/** The range of the CW tone field, Hz (T39.61): the detector's range. These are the fallbacks; the limits come from the geometry of the decoder (`tune_min_hz`, `tune_max_hz`, the program's `TUNE_MIN_HZ` and `TUNE_MAX_HZ`) once it is loaded. */
export const TUNE_MIN_HZ = 200;
export const TUNE_MAX_HZ = 3500;
const tuneRange = { min: TUNE_MIN_HZ, max: TUNE_MAX_HZ };

/** Takes the limits of the CW tone from the geometry of the waterfall (the fallbacks stay when it has none). */
function setTuneRange(geometry) {
  const { tune_min_hz: min, tune_max_hz: max } = geometry || {};
  if (Number.isFinite(min) && Number.isFinite(max) && min < max) {
    tuneRange.min = min;
    tuneRange.max = max;
  }
}

/** A CW tone limited to the range of the field (a tuning saved earlier in 300-1500 Hz is inside it; not a number: 600 Hz, as the program's `sanitized`). */
export function clampTone(hz) {
  const n = Number.isFinite(hz) ? hz : 600;
  return Math.min(tuneRange.max, Math.max(tuneRange.min, n));
}

/** The tuning kept in the storage, as a text: cleaned as the program cleans a saved one (garbage gives 600, outside the range the nearest edge). */
function storedFreq() {
  const raw = store.get('freq', '600');
  return String(clampTone(raw.trim() === '' ? NaN : Number(raw)));
}

/** Sets the tuning frequency (field, storage, running session, waterfall); `step`: by a step of the arrow keys or of the wheel. */
function setFreq(hz, step = false) {
  clearNote();
  const f = clampTone(hz);
  const stepped = step ? f - readNumber('freq-input', 600) : 0;
  $('freq-input').value = String(f);
  store.set('freq', f);
  sendModeChange(stepped);
  updateWfMarkers();
}

/**
 * The callsign label of each channel (T39.2), as in the program: `CQ <call>` when the station runs, else the call of the one station heard. A `?` at the
 * end marks a call in doubt (T39.36): the station signed with it once, or it was heard at this tone before the operator tuned away. With a `?` elsewhere
 * the call is not known and gives no label. In the multi mode the labels come from the cards per channel (their switch is on), with one signal from what
 * was heard at its tone, never from the exchange card, which keeps the last QSO of any station.
 */
function channelCallLabels(cards) {
  const known = (x) => typeof x === 'string' && /^[^?]+\??$/.test(x);
  return new Map((cards?.channel_calls ?? []).filter((c) => known(c.call)).map((c) => [c.channel, c.call]));
}

// ---------- the look and the animation of the waterfall (T39.22) ----------
// The page keeps them per viewer, as the other display settings (store); the program keeps them in its settings file.

/** The look of the waterfall as stored: one of `LOOKS`; the default (`classic`) when the stored id is not one of them (T39.27). */
function wfLookId() {
  const id = store.get('wflook', 'classic');
  return LOOKS.some((l) => l.id === id) ? id : 'classic';
}

/** The fade of the old rows, percent (0 to 100). */
function wfFade() {
  return Math.min(100, Math.max(0, Number(store.get('wffade', '0')) || 0));
}

/** Whether the picture is horizontal (the direction setting, as `wf_orient` of the program). */
function wfHorizontal() {
  return store.get('wforient', 'vertical') === 'horizontal';
}

/** The key of the speed of the current direction (D-4): the horizontal one, or the vertical one of its own. */
function wfSpeedKey() {
  return wfHorizontal() ? 'wfspeed' : 'wfspeedv';
}

/**
 * The speed of the picture in the current direction, rows or columns a second (T38.16, D-4, T39.64): 1 to 31; the default is 8
 * columns for the horizontal view (FUNC6.3: the letters have room) and 16 rows for the vertical one. Each direction keeps its own value.
 */
function wfSpeed() {
  const fallback = wfHorizontal() ? SPEED_DEFAULT : SPEED_DEFAULT_V;
  const n = Math.round(Number(store.get(wfSpeedKey(), String(fallback))));
  return Number.isFinite(n) ? Math.min(SPEED_MAX, Math.max(SPEED_MIN, n)) : fallback;
}

/** The speed as the controls show it: its number and the unit (T38.16). */
function wfSpeedText(n = wfSpeed()) {
  return `${n} ${t('wf_speed_unit')}`;
}

/** Changes the speed by `step` (the keys + and -, T38.16): stored, applied at once, and written on the picture for a moment. */
function stepWfSpeed(step) {
  const n = Math.min(SPEED_MAX, Math.max(SPEED_MIN, wfSpeed() + step));
  store.set(wfSpeedKey(), String(n));
  syncWfLookControls();
  applyWfLook();
  if (app.wf) app.wf.showNote(wfSpeedText(n));
}

/** Whether the decoded letters stand on the picture (FUNC6.3, FUNC6.4; the setting, on from the start). */
function wfLettersOn() {
  return store.get('wfletters', '1') !== '0';
}

/**
 * The settings of the text that the letters on the waterfall follow, or null for no letters: in the Learn area they would give the answer away, and
 * RTTY has none. The chosen station and the DX station keep their words first where two stations are too close for both.
 */
function wfLettersWanted() {
  if (!wfLettersOn() || app.ws === 'learn' || rttySelected() || !app.transcript) return null;
  const { uncertainBelow, unreadableBelow } = app.transcript;
  const front = app.wf.markers.filter((m) => m.channel !== undefined && (m.chosen || m.dx)).map((m) => m.channel);
  return { uncertain_below: uncertainBelow, unreadable_below: unreadableBelow > 0 ? unreadableBelow : null, revised: true, front };
}

/** Gives the waterfall the look, the fade and the animation options of the settings. */
function applyWfLook() {
  if (!app.wf) return;
  app.wf.setLook(styleOf(wfLookId(), wfFade()));
  app.wf.setSpeed(wfSpeed());
  app.wf.setAnimation({
    smoothScroll: store.get('wfscroll', 'stepped') === 'smooth',
    smoothImage: store.get('wfimage', 'smooth') !== 'sharp',
    bloom: store.get('wfbloom', '0') === '1',
    edge: store.get('wfedge', '0') === '1',
    labels: wfLabelLevel() !== 'off',
  });
}

/** Shows the stored look and animation options in the controls of the Appearance tab. */
function syncWfLookControls() {
  $('wf-look').value = wfLookId();
  $('wf-fade').value = String(wfFade());
  $('fade-out').textContent = `${wfFade()} %`;
  $('wf-speed').value = String(wfSpeed());
  $('speed-out').textContent = wfSpeedText();
  for (const [group, key, fallback] of [['wf-scroll', 'wfscroll', 'stepped'], ['wf-image', 'wfimage', 'smooth']]) {
    const now = store.get(key, fallback);
    for (const b of document.querySelectorAll(`#${group} button`)) b.setAttribute('aria-pressed', String(b.dataset.v === now));
  }
  $('wf-bloom').checked = store.get('wfbloom', '0') === '1';
  $('wf-edge').checked = store.get('wfedge', '0') === '1';
  $('wf-labels').value = wfLabelLevel();
  $('wf-letters').checked = wfLettersOn();
}

/** A ready set of the animation options (the look is not changed; as `Preset::animation` of the program). */
function applyWfPreset(name) {
  const p = PRESETS[name];
  if (!p) return;
  store.set('wfscroll', p.smoothScroll ? 'smooth' : 'stepped');
  store.set('wfimage', p.smoothImage ? 'smooth' : 'sharp');
  store.set('wffade', String(p.fade));
  store.set('wfbloom', p.bloom ? '1' : '0');
  store.set('wfedge', p.edge ? '1' : '0');
  store.set('wflabels', p.labels ? '1' : '0');
  store.set('wflabel_level', ''); // a preset has its own say: the level follows the yes/no setting again
  syncWfLookControls();
  applyWfLook();
}

/** The controls of the look and the animation: each change is stored and applies at once. */
function setupWfLookControls() {
  $('wf-look').value = wfLookId();
  $('wf-look').addEventListener('change', () => {
    store.set('wflook', $('wf-look').value);
    applyWfLook();
  });
  $('wf-speed').addEventListener('input', () => {
    store.set(wfSpeedKey(), $('wf-speed').value);
    $('speed-out').textContent = wfSpeedText();
    applyWfLook();
  });
  $('wf-fade').addEventListener('input', () => {
    store.set('wffade', $('wf-fade').value);
    $('fade-out').textContent = `${wfFade()} %`;
    applyWfLook();
  });
  for (const group of ['wf-scroll', 'wf-image']) {
    const key = group === 'wf-scroll' ? 'wfscroll' : 'wfimage';
    for (const b of document.querySelectorAll(`#${group} button`)) {
      b.addEventListener('click', () => {
        store.set(key, b.dataset.v);
        syncWfLookControls();
        applyWfLook();
      });
    }
  }
  $('wf-labels').addEventListener('change', () => {
    store.set('wflabel_level', $('wf-labels').value);
    applyWfLook();
    updateWfMarkers();
  });
  for (const [id, key] of [['wf-bloom', 'wfbloom'], ['wf-edge', 'wfedge'], ['wf-letters', 'wfletters']]) {
    $(id).addEventListener('change', () => {
      store.set(key, $(id).checked ? '1' : '0');
      applyWfLook();
    });
  }
  for (const b of document.querySelectorAll('[data-wf-preset]')) b.addEventListener('click', () => applyWfPreset(b.dataset.wfPreset));
  syncWfLookControls();
}

// ---------- the settings panel of the waterfall (T39.23) ----------
// The panel shows copies of the waterfall's controls of the Appearance tab. A copy passes its change to the original control,
// which does the work and stores the setting; the copies are then set from the originals. So both places are bound to the
// same settings, and the panel is not modal: it has no backdrop, and the rest of the page stays usable.

/** The panel: its copies of the controls, the button of the picture that opens it, and the stored open state. */
function setupWfPanel() {
  const fields = [...document.querySelectorAll('#tab-text > .field')];
  const first = fields.findIndex((f) => f.querySelector('#contrast-range'));
  const last = fields.findIndex((f) => f.querySelector('#wf-labels'));
  if (first < 0 || last < first) return;
  const body = $('wf-settings-body');
  const pairs = []; // [original, copy] of every element of the copied fields, in the same order
  for (const f of fields.slice(first, last + 1)) {
    const copy = f.cloneNode(true);
    const origEls = [...f.querySelectorAll('*')];
    const copyEls = [...copy.querySelectorAll('*')];
    copyEls.forEach((el, i) => {
      if (el.id) el.id = `wfp-${el.id}`;
      if (el.htmlFor) el.htmlFor = `wfp-${el.htmlFor}`;
      pairs.push([origEls[i], el]);
    });
    body.appendChild(copy);
  }
  // a copied button group has no keyboard handling of its own: the arrows, Home and End work in the copy as in the original
  for (const g of body.querySelectorAll('.segmented')) roving(g);
  const original = new Map(pairs.map(([o, c]) => [c, o]));
  const panel = $('wf-settings');
  // a change in a copy is made on the original, which then runs its own handler
  const proxy = (e) => {
    const o = original.get(e.target);
    if (!o) return;
    if (o.type === 'checkbox') o.checked = e.target.checked;
    else if ('value' in o) o.value = e.target.value;
    o.dispatchEvent(new Event(e.type, { bubbles: true }));
  };
  panel.addEventListener('input', proxy);
  panel.addEventListener('change', proxy);
  panel.addEventListener('click', (e) => {
    const o = original.get(e.target);
    if (o && o.tagName === 'BUTTON') o.click();
  });
  // the copies follow the originals (a change anywhere, a preset, the span on the picture)
  const sync = () => {
    for (const [o, c] of pairs) {
      if (o.tagName === 'INPUT' && o.type === 'checkbox') c.checked = o.checked;
      else if (o.tagName === 'INPUT' || o.tagName === 'SELECT') {
        if (c.value !== o.value) c.value = o.value;
      } else if (o.tagName === 'OUTPUT') c.textContent = o.textContent;
      if (o.hasAttribute('aria-pressed')) c.setAttribute('aria-pressed', o.getAttribute('aria-pressed'));
      // the labels of a copied button group follow the language
      if (o.tagName === 'BUTTON' && c.textContent !== o.textContent) c.textContent = o.textContent;
      if (o.classList.contains('segmented') && o.hasAttribute('aria-label') && c.getAttribute('aria-label') !== o.getAttribute('aria-label')) c.setAttribute('aria-label', o.getAttribute('aria-label'));
    }
  };
  syncWfPanel = sync;
  for (const type of ['input', 'change', 'click', 'keydown']) document.addEventListener(type, () => setTimeout(sync, 0), true); // (keys: + and - change the speed)
  // the button of the audio waterfall's bar and the one of the wide-band view's bar (an open IQ file): the panel is the same
  const btns = [$('wf-panel-btn'), $('wide-wfpanel-btn')];
  const shownBtn = () => btns.find((b) => b.offsetParent !== null) || btns[0];
  // T39.28: the panel opens at the right edge of the window, under the button; its head drags it, and it stays on the screen.
  // The place is not remembered: each opening starts at the right edge again
  const EDGE = 4;
  const MIN_H = 160;
  const place = (x, y) => {
    const w = panel.offsetWidth;
    const left = Math.min(Math.max(EDGE, x), Math.max(EDGE, innerWidth - w - EDGE));
    // the panel ends above the status bar, which it must not cover
    const bottom = Math.min(innerHeight, $('status').getBoundingClientRect().top) - EDGE;
    const top = Math.min(Math.max(EDGE, y), Math.max(EDGE, bottom - MIN_H));
    panel.style.left = `${left}px`;
    panel.style.top = `${top}px`;
    panel.style.maxHeight = `${Math.max(MIN_H, bottom - top)}px`;
  };
  const dock = () => {
    const r = shownBtn().getBoundingClientRect();
    place(innerWidth - panel.offsetWidth - EDGE, r.bottom + EDGE);
  };
  const head = $('wf-settings-head');
  let drag = null; // the pointer that drags the panel, and where in the panel it holds it
  head.addEventListener('pointerdown', (e) => {
    if (e.button !== 0 || e.target.closest('button')) return;
    const r = panel.getBoundingClientRect();
    drag = { id: e.pointerId, dx: e.clientX - r.left, dy: e.clientY - r.top };
    head.setPointerCapture(e.pointerId);
    e.preventDefault();
  });
  head.addEventListener('pointermove', (e) => {
    if (drag && e.pointerId === drag.id) place(e.clientX - drag.dx, e.clientY - drag.dy);
  });
  const endDrag = (e) => {
    if (drag && e.pointerId === drag.id) drag = null;
  };
  head.addEventListener('pointerup', endDrag);
  head.addEventListener('pointercancel', endDrag);
  window.addEventListener('resize', () => {
    if (panel.hidden) return;
    const r = panel.getBoundingClientRect();
    place(r.left, r.top);
  });
  const setOpen = (open) => {
    panel.hidden = !open;
    for (const b of btns) b.setAttribute('aria-expanded', String(open));
    store.set('wfpanel', open ? '1' : '0');
    if (open) {
      dock();
      sync();
    }
  };
  for (const b of btns) b.addEventListener('click', () => setOpen(panel.hidden));
  $('wf-settings-close').addEventListener('click', () => {
    setOpen(false);
    shownBtn().focus();
  });
  // Esc closes it while the keyboard focus is in it (the panel does not take the focus when it opens)
  panel.addEventListener('keydown', (e) => {
    if (e.key !== 'Escape') return;
    e.preventDefault();
    setOpen(false);
    shownBtn().focus();
  });
  setOpen(store.get('wfpanel', '0') === '1');
  sync();
}

/** The markers of the waterfall: every open channel while running, else the tuning of the field. */
function updateWfMarkers() {
  if (!app.wf) return;
  if (rttySelected()) {
    // as the desktop window: the mark tone with its label (the one that is tuned) and a thin line at the space tone
    const { mark, space } = rttyTones();
    app.wf.setTones([mark, space]); // a narrow span widens so that the tones stay in view
    const { hz_at_left: left, hz_span: span } = app.wf.g;
    const inside = (hz) => hz >= left && hz <= left + span;
    // the labels stand on the outer side of the pair (NOR: the mark is the lower tone and its label goes left), so that the
    // other tone's line does not cross it; the letters M and S say which line is which without the colour
    const reverse = rttySettings().rtty_reverse;
    const markers = [{ hz: mark, label: `M ${Math.round(mark)} Hz`, alarm: false, side: reverse ? 'right' : 'left', rtty: true }];
    if (inside(space)) markers.push({ hz: space, label: 'S', plain: true, side: reverse ? 'left' : 'right', rtty: true });
    app.wf.setMarkers(markers.filter((m) => inside(m.hz)), null);
    app.wf.setPlaces([]);
    app.wf.setFlashHz(null);
    app.wf.setTuneHz(null);
    app.wf.setRangeDim(false);
    wfLabelsText([]);
    return;
  }
  app.wf.setTones(null);
  app.wf.setRangeDim(true);
  const mode = $('mode-select').value;
  const markers = [];
  const running = app.state === 'running' && app.chList.length > 0;
  const level = wfLabelLevel();
  app.wf.anim.labels = level !== 'off';
  if ($('wf-labels').value !== level) $('wf-labels').value = level;
  if (running) {
    for (const c of app.chList) {
      const label = c.wpm === null ? `${Math.round(c.freq_hz)} Hz` : t('channel_label', Math.round(c.freq_hz), Math.round(c.wpm));
      // `call`: the text of the horizontal view at the right edge (null when no callsign is known)
      // the Learn area names no callsign on the waterfall: it would give the answer away (T49.19, as the program)
      const call = app.ws === 'learn' ? null : app.channelCalls.get(c.channel) ?? null;
      const tag = queueTag(app.lastRadar?.sap?.queue, c.channel);
      // M66 (T66.4): the label by level (the mark, the callsign or the pitch with the speed, the seconds left; no points since T66.12b), the colour of the group
      const row = app.lastRadar?.rows?.find((r) => r.channel === c.channel);
      const sc = app.lastRadar?.sap?.scores?.find((r) => r.channel === c.channel);
      // the callsign of the Radar row first, as the program (`WfStation::call`): the label of the card (`CQ DL1ABC`) only where the Radar has none,
      // so that the role of the card is found by the bare callsign and stands once (`CQ DL1ABC`, `WOŁA S52AB`)
      const who = labelCall(row?.call ? (row.call.uncertain ? `${row.call.text}?` : row.call.text) : null, call);
      const scored = sc && !sc.outside;
      let text = level === 'off' ? null : who === null ? label : labelText(level, null, who, scored ? sc.window_left_s : null);
      // M66 (T66.6): the role of a station of the card (CQ or the caller) stands before its label; an unsure callsign or a `?` area has none
      const shownAreas = app.sideCards?.lastShown;
      const role = who && text ? roleOf(shownAreas?.run, shownAreas?.caller, who.replace(/\?$/, ''), who.endsWith('?')) : null;
      if (role) text = `${t(role === 'cq' ? 'role_cq' : 'role_caller')} ${text}`;
      // M66 (T66.7): the DX station of the DX card carries `DX`, and a heavy line in the colour of "ok" while it is free to call now; without labels
      // it has neither, but its letters go before those of others (FUNC6.3)
      const dxCall = app.ws === 'dx' ? dxCallInForce() : '';
      // the label of the card names the station that calls CQ as `CQ ZL7DX`: the bare callsign is compared
      const isDx = !!dxCall && !!who && who.replace(/^CQ /, '') === dxCall;
      if (isDx && text) text = `DX ${text}`;
      markers.push({ hz: c.freq_hz, label: text, short: `${Math.round(c.freq_hz)} Hz`, alarm: (app.alarmMarks.get(c.channel) || 0) > Date.now(), channel: c.channel, call, tag, chosen: Boolean(app.lastRadar) && app.radarView?.shown === c.channel, dx: isDx, dxFree: isDx && !!text && app.sideCards?.data?.dx?.free === true, group: sc ? (scored ? sc.group : 'outside') : null });
    }
  } else if (mode !== 'multi') {
    markers.push({ hz: readNumber('freq-input', 600), label: `${Math.round(readNumber('freq-input', 600))} Hz`, alarm: false });
  }
  let band = null;
  if (mode === 'single') {
    const f = readNumber('freq-input', 600);
    const cap = readNumber('capture-input', 100);
    band = { from: f - cap, to: f + cap };
  }
  app.wf.setMarkers(markers, band);
  // where the DX station found its last callers (FUNC3.4), counted from where it is heard now
  const at = app.ws === 'dx' && $('dx-listen-check').checked && callersCanBeRead() ? app.sideCards?.data?.dx?.listens_at : null;
  const dxHz = running ? app.chList[0].freq_hz : readNumber('freq-input', 600);
  app.wf.setPlaces((at?.places || []).map((o) => dxHz + o), Boolean(at) && ageOf(at.t) < LISTEN_STALE_S);
  wfLabelsText(markers);
  // the tuned station of the single mode flashes at its edge too, also before its channel opens (T38.18)
  app.wf.setFlashHz(mode === 'single' ? readNumber('freq-input', 600) : null);
  // the arrow of a tuning outside the picture stands in every mode with a tuning (single, fixed), as in the program
  const tuned = readNumber('freq-input', 600);
  // the station that is listened to: the open one nearest to the tuning, within the capture range (the program's `heard_channel`)
  const off = (c) => Math.abs(c.freq_hz - tuned);
  const near = running && mode !== 'multi' ? app.chList.filter((c) => off(c) <= readNumber('capture-input', 100)).sort((a, b) => off(a) - off(b))[0] : null;
  app.wf.setTuneHz(mode !== 'multi' ? tuned : null, near ? { channel: near.channel, hz: near.freq_hz } : null);
}

/**
 * The labels of the waterfall as text for a screen reader (T66.11): the canvas is a picture, so the same labels stand in a hidden list beside it, in
 * the order of the pitch. A station of the queue is a button (`aria-pressed` while it is chosen) that chooses it, as a click on its label does; it is
 * no tab stop (the queue and the Radar are), the reading cursor reaches it. The list changes only when a label changes.
 */
function wfLabelsText(markers) {
  const list = $('wf-labels-sr');
  const q = app.lastRadar?.sap?.queue;
  // only the labels the waterfall writes: none at the level "off", as the program's `wf_labels_for_reader` (review T66.12)
  const items = markers
    .filter((m) => m.channel !== undefined && m.label)
    .sort((a, b) => a.hz - b.hz)
    .map((m) => ({ channel: m.channel, text: m.label, queue: Boolean(m.tag), on: q?.selected === m.channel }));
  // the same stations in the same order: the items are updated in place, so a screen reader keeps its place while the seconds run (review T66.12)
  const shape = JSON.stringify(items.map((it) => [it.channel, it.queue]));
  if (list.dataset.shape === shape) {
    items.forEach((it, i) => {
      const el = it.queue ? list.children[i].firstElementChild : list.children[i];
      if (el.textContent !== it.text) el.textContent = it.text;
      if (it.queue && el.getAttribute('aria-pressed') !== String(it.on)) el.setAttribute('aria-pressed', String(it.on));
    });
    return;
  }
  list.dataset.shape = shape;
  list.replaceChildren(...items.map((it) => {
    const li = document.createElement('li');
    if (!it.queue) {
      li.textContent = it.text;
      return li;
    }
    const b = document.createElement('button');
    b.type = 'button';
    b.tabIndex = -1;
    b.textContent = it.text;
    b.setAttribute('aria-pressed', String(it.on));
    b.addEventListener('click', () => { const qq = app.lastRadar?.sap?.queue; if (qq) chooseByLabel(it.channel, qq); });
    li.append(b);
    return li;
  }));
}

// ---------- configuration ----------

function readNumber(id, fallback) {
  const input = $(id);
  if (input.type === 'text') {
    // a field written with the decimal mark of the language (`45,45`): a comma or a point is taken
    const text = String(input.value).trim().replace(',', '.');
    const n = Number(text);
    return text !== '' && Number.isFinite(n) ? n : fallback;
  }
  return Number.isFinite(input.valueAsNumber) ? input.valueAsNumber : fallback;
}

function boundedNumber(id, fallback) {
  const input = $(id);
  return Math.min(Number(input.getAttribute('max')), Math.max(Number(input.getAttribute('min')), readNumber(id, fallback)));
}

/** Writes the rate field in the decimal mark of the language (`45,45` in Polish and German, `45.45` in English), as the buttons next to it. */
function showRttyBaud() {
  const text = number(boundedNumber('rtty-baud', 45.45));
  if ($('rtty-baud').value !== text) $('rtty-baud').value = text;
}

function rttySelected() {
  return app.rtty;
}

function rttySettings() {
  return {
    freq_hz: boundedNumber('rtty-center', 2210),
    rtty_shift_hz: boundedNumber('rtty-shift', 170),
    rtty_baud: boundedNumber('rtty-baud', 45.45),
    rtty_reverse: $('rtty-reverse').checked,
    rtty_usos: $('rtty-usos').checked,
  };
}

function rttyTones() {
  const { freq_hz: center, rtty_shift_hz: shift, rtty_reverse: reverse } = rttySettings();
  const halfShift = (reverse ? -shift : shift) / 2;
  return { mark: center - halfShift, space: center + halfShift };
}

/** The step of the arrow keys and the wheel, Hz (1 to 50; Shift gives five steps). */
export function tuneStep() {
  return Math.round(boundedNumber('tune-step', 10));
}

/** The RTTY presets (the same as on the desktop); the free fields are in Advanced. */
export const RTTY_BAUD_PRESETS = [45.45, 50, 75];
export const RTTY_SHIFT_PRESETS = [85, 170, 200, 425, 850];

/** The texts of the preset buttons: the shifts in Hz and the rates in Bd, with the decimal mark of the language (as the program). */
function renderRateLabels() {
  for (const [id, presets, unit] of [['rtty-shift-preset', RTTY_SHIFT_PRESETS, 'Hz'], ['rtty-baud-preset', RTTY_BAUD_PRESETS, 'Bd']]) {
    const select = $(id);
    for (const option of select.options) {
      const p = Number(option.value);
      if (!Number.isFinite(p)) continue;
      const text = `${number(p)} ${unit}`;
      if (option.textContent !== text) option.textContent = text;
    }
  }
}

/** Shows the preset the typed shift and rate match, or "own". */
function syncRttyPresets() {
  for (const [select, input, presets] of [['rtty-shift-preset', 'rtty-shift', RTTY_SHIFT_PRESETS], ['rtty-baud-preset', 'rtty-baud', RTTY_BAUD_PRESETS]]) {
    const value = boundedNumber(input, presets[0]);
    const hit = presets.find((p) => Math.abs(p - value) < 0.005);
    $(select).value = hit === undefined ? 'own' : String(hit);
    $(select).querySelector('[value="own"]').hidden = hit !== undefined;
  }
}

/** The lowest and highest tone the receiver takes, Hz (`RTTY_TONE_MARGIN_HZ` from 0 and from 4000 Hz). */
export const RTTY_TONE_MIN_HZ = 100;
export const RTTY_TONE_MAX_HZ = 3900;

/** True when the centre and shift are in range and both tones lie within 100-3900 Hz (as `RttyConfig::tuning_ok`). */
export function rttyPairOk(center, shift) {
  const half = shift / 2;
  return Number.isFinite(center) && Number.isFinite(shift) && center >= 200 && center <= 3800 && shift >= 50 && shift <= 900
    && center - half >= RTTY_TONE_MIN_HZ && center + half <= RTTY_TONE_MAX_HZ;
}

/** The centre that is the least moved so that both tones lie within 100-3900 Hz and the centre within 200-3800 Hz, for every shift (as `RttyConfig::fit_center`). */
export function fitRttyCenterTo(center, shift) {
  const half = shift / 2;
  const lo = Math.max(200, RTTY_TONE_MIN_HZ + half);
  const hi = Math.min(3800, RTTY_TONE_MAX_HZ - half);
  return lo <= hi ? Math.min(Math.max(center, lo), hi) : center;
}

/** A stored pair that does not fit: the centre is fitted into 200-3800 Hz with both tones in band (as `RttyConfig::repaired`); shift and rate stay. */
export function repairedRttyCenter(center, shift) {
  const half = shift / 2;
  const lo = Math.max(200, RTTY_TONE_MIN_HZ + half);
  const hi = Math.min(3800, RTTY_TONE_MAX_HZ - half);
  return Math.min(Math.max(Number.isFinite(center) ? center : 2210, lo), hi);
}

/** The centre of the tone pair for a mark tone at `mark` (NOR: the mark is the lower tone, REV: the upper one). */
export function rttyCenterForMark(mark, shift, reverse) {
  return reverse ? mark - shift / 2 : mark + shift / 2;
}

/**
 * Every tuning change of the RTTY pair goes through here (a click in the waterfall, the wheel, the arrow keys, the mark
 * field of the bar and of the settings, the free shift field): `{ mark }`, `{ center }` or `{ shift }`. A change that
 * would put a tone outside 100-3900 Hz is rejected as a whole (nothing is changed or clamped) and the status line says
 * so. Returns whether it was taken. The program does the same (`CwApp::take_rtty`).
 */
export function tuneRtty({ mark, center, shift }) {
  const cur = rttySettings();
  const nextShift = shift ?? cur.rtty_shift_hz;
  // a new shift alone keeps the mark tone where it is and moves the space tone
  // (the field already holds the new shift, so the mark is read with the shift that is stored)
  const oldShift = Number(store.get('rtty-shift', '170'));
  const keptMark =
    mark === undefined && center === undefined && shift !== undefined ? (cur.rtty_reverse ? cur.freq_hz + oldShift / 2 : cur.freq_hz - oldShift / 2) : mark;
  const nextCenter = keptMark !== undefined ? rttyCenterForMark(keptMark, nextShift, cur.rtty_reverse) : (center ?? cur.freq_hz);
  if (!rttyPairOk(nextCenter, nextShift)) {
    noteStatus(t('tone_out_of_band'));
    renderDecoder(); // the fields show what is in force again, also the one that has the focus
    const { mark: kept } = rttyTones();
    $('rtty-mark').value = String(kept);
    $('freq-input').value = String(kept);
    return false;
  }
  $('rtty-center').value = nextCenter;
  $('rtty-shift').value = nextShift;
  store.set('rtty-center', nextCenter);
  store.set('rtty-shift', nextShift);
  renderDecoder();
  // a field that was emptied keeps the focus after Enter, so the line above leaves it alone: it says what is in force too (T67.51)
  if (mark !== undefined) for (const id of ['rtty-mark', 'freq-input']) if ($(id).value === '') $(id).value = String(rttyTones().mark);
  sendModeChange();
  return true;
}

/** A shift button: the mark tone stays where it is and the space tone moves; the centre is fitted
 * only when the pair would not fit, and a note says so when that moved the mark. */
function pickRttyShift(shift) {
  const mark = rttyTones().mark;
  const centre = rttyCenterForMark(mark, shift, rttySettings().rtty_reverse);
  const fitted = fitRttyCenterTo(centre, shift);
  $('rtty-center').value = fitted;
  $('rtty-shift').value = shift;
  store.set('rtty-center', fitted);
  store.set('rtty-shift', shift);
  renderDecoder();
  sendModeChange();
  if (Math.abs(fitted - centre) > 0.5) noteStatus(t('rtty_fit_note', Math.round(rttyTones().mark)));
}

/** The names of the span buttons under the picture: RTTY has no CW in them (T39.34), the same settings as the Appearance tab. */
function syncSpanQuick() {
  const names = rttySelected() ? ['wf_span_wide_any', 'wf_span_narrow_any'] : ['wf_span_wide', 'wf_span_cw'];
  for (const [b, key] of [[document.querySelector('#wf-quick [data-span="wide"]'), names[0]], [document.querySelector('#wf-quick [data-span="cw"]'), names[1]]]) {
    if (!b) continue;
    b.dataset.i18n = key;
    b.textContent = t(key);
  }
}

function renderDecoder() {
  const rtty = rttySelected();
  syncSpanQuick();
  fillContestList();
  // the Context tab stays (T67.19): the contest of the exchange card and the callsign file count in RTTY too, and what is for CW only is
  // greyed out there with the reason (as in the program)
  for (const id of ['cw-decoder-settings', 'afc-field', 'cw-tnc', 'speed-readout']) {
    $(id).hidden = rtty;
  }
  // the side panel and the callsign card stay, with the data of the RTTY text (as in the program)
  updateSideVisibility();
  $('rtty-settings').hidden = !rtty;
  $('tab-rtty-note').hidden = !(rtty && app.tab === 'n1mm');
  const { mark, space } = rttyTones();
  $('rtty-tones').textContent = t('rtty_tones', number(mark), number(space));
  renderRateLabels();
  if (document.activeElement !== $('rtty-mark')) $('rtty-mark').value = String(mark);
  syncRttyPresets();
  updateModeFields();
  updateWaterfallHeight();
  renderChannelSelect();
  renderEmptyText();
  renderButtons();
  renderBar();
  renderRule();
  renderStatus();
  renderDxListen(); // RTTY and the view of an IQ file decide whether the callers can be read; the markers too
  updateWfMarkers();
  updateCompact();
}

/** The folder icon of the file button (an inline drawing: no font has to hold a folder, as in the program, which draws it too). */
const FOLDER_ICON = '<svg class="folder-icon" viewBox="0 0 20 16" width="16" height="13" aria-hidden="true" focusable="false"><path d="M1.5 3.2v10.3h17V5.2H9L7.4 3.2z M1.5 7.2h17" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linejoin="round"/></svg>';

/**
 * What gives way when the bar does not fit in one row goes in one order, the program's (decisions 1 of review loop 7 and 2 of
 * review loop 8), at every width: the file button shrinks first (the whole name, then "WAV…", then a folder icon whose name is its title
 * and `aria-label`), then the level meter goes, then the word of the recording button (only the dot and the time stay), and last the
 * speed. The first state in which the bar is one row is taken. When none is, the bar has two rows and the first state in which the left
 * group is one row on its own is taken (the right group has its row, so it takes nothing from the first). The button is never dropped
 * from 760 px; under 760 px the style sheet hides it (the Audio tab has the button) and nothing here is applied, the bar of a phone
 * has its own rows. The fit runs again whenever something in the bar changes (`scheduleFit`), so a part that was dropped for a
 * transient growth comes back, and the widths of what changes with the signal (the level text, the overload word, the time, the
 * speed) are fixed by the style sheet, so the fit does not flip with the values.
 */
export function fitBarOptional() {
  const bar = $('topbar');
  const button = $('open-wav-btn');
  document.body.classList.toggle('level-narrow', window.innerWidth < BAR.levelTextMinPx);
  fitSettingsButton();
  fitCqButton();
  setLevelSlot();
  if (!bar || !button || button.hidden) return;
  const full = t('open_wav');
  const form = (kind) => {
    button.dataset.form = kind;
    if (kind === 'icon') button.innerHTML = FOLDER_ICON;
    else button.textContent = kind === 'short' ? 'WAV…' : full;
    // the tip says what the button opens (a WAV file or an IQ recording)
    // the whole label stands in the title of the short forms (the names of the bar's measurement and the tests read it from there)
    // the short forms keep the bare name in the title (the keyboard-focus bubble shows it in one line), the tip goes to the description
    button.title = kind === 'full' ? t('open_wav_tip') : full;
    if (kind === 'full') button.removeAttribute('aria-description');
    else button.setAttribute('aria-description', t('open_wav_tip'));
    if (kind === 'full') {
      button.removeAttribute('aria-label');
    } else {
      button.setAttribute('aria-label', full);
    }
  };
  // the word of the recording button stays in the accessibility tree whatever the bar shows (a hidden-by-clip span), so the button
  // needs no `aria-label` of its own: a copy of the word went stale when the button changed (L8-C3)
  const dot = (on) => bar.classList.toggle('fit-rec-dot', on);
  $('record-btn').removeAttribute('aria-label');
  const rowsOf = (group) => {
    const tops = [...group.children]
      .filter((el) => el.offsetParent !== null && el.getClientRects().length > 0 && !el.classList.contains('visually-hidden'))
      .map((el) => el.getBoundingClientRect().top);
    return tops.length === 0 ? 0 : Math.max(...tops) - Math.min(...tops);
  };
  const left = $('bar-main');
  const right = $('bar-end');
  const leftWraps = () => rowsOf(left) > 12;
  const tooMuch = () => {
    if (leftWraps()) return true;
    const a = left.getBoundingClientRect();
    const b = right.getBoundingClientRect();
    return b.height > 0 && b.top > a.top + 12;
  };
  // the order is the data file's (tools/ui/bar.json, generated into bar-plan.js); each step is applied on top of the earlier ones
  const doStep = {
    'file-full': () => form('full'),
    'file-short': () => form('short'),
    'file-icon': () => form('icon'),
    'no-meter': () => bar.classList.add('fit-no-meter'),
    'rec-dot': () => dot(true),
    'no-tempo': () => bar.classList.add('fit-no-tempo'),
  };
  const steps = BAR_STEPS.map((name) => doStep[name]);
  const reset = () => {
    bar.classList.remove('fit-no-meter', 'fit-no-tempo');
    dot(false);
  };
  const apply = (n) => {
    reset();
    for (let k = 0; k <= n; k++) steps[k]();
  };
  if (window.innerWidth < BAR.phoneBelowPx) {
    reset();
    form('full');
    return;
  }
  let alone = -1;
  for (let n = 0; n < steps.length; n++) {
    apply(n);
    if (!tooMuch()) return;
    if (alone < 0 && !leftWraps()) alone = n;
  }
  // two rows: the first row holds the left group alone, with as much of it as that row takes
  apply(alone < 0 ? steps.length - 1 : alone);
}

/** The button of "A place for CQ": its name, or `CQ` in a narrow window (the program does the same); none in the Learn area. */
function fitCqButton() {
  const b = $('cq-btn');
  if (!b) return;
  const text = window.innerWidth >= BAR.cqWordMinPx ? t('cq_title') : 'CQ';
  if (b.textContent !== text) b.textContent = text;
  b.setAttribute('aria-label', t('cq_title'));
  b.hidden = app.ws === 'learn' || window.innerWidth < BAR.cqButtonMinPx;
  $('wf-menu-cq').hidden = app.ws === 'learn';
}

let levelSlotKey = '';
/**
 * Measures the widest text beside the level meter (`-99 dBFS` or the word of an overload) and gives the box of both that width (L8-C1).
 * The level is measured also when the bar has no room for it now (`level-narrow`, `fit-no-meter`): the style sheet hides it then, and a
 * hidden text is 0 px wide, which would stay the width of the box when the window grows again.
 */
function setLevelSlot() {
  const readout = $('signal-readout');
  if (!readout) return;
  const key = `${app.lang}|${t('overload')}`;
  if (key === levelSlotKey) return;
  const probe = (cls, text) => {
    const el = document.createElement('span');
    el.className = cls;
    el.textContent = text;
    el.style.cssText = 'display:inline-block;position:absolute;visibility:hidden;white-space:nowrap;min-width:0;left:-9999px;top:0';
    readout.appendChild(el);
    const w = el.getBoundingClientRect().width;
    el.remove();
    return w;
  };
  const w = Math.ceil(Math.max(probe('level-db', '-99 dBFS'), probe('clip', t('overload'))));
  if (w > 0) {
    readout.style.setProperty('--level-text-w', `${w}px`);
    levelSlotKey = key;
  }
}

let fitQueued = false;
/** Fits the bar once in the next frame, whatever number of changes asked for it (the bar's content, its size, the language). */
export function scheduleFit() {
  if (fitQueued) return;
  fitQueued = true;
  requestAnimationFrame(() => {
    fitQueued = false;
    fitting(fitBarOptional);
  });
}

let barObserver = null;
/** Runs the fit with the observer of the bar off, so that the fit's own changes do not ask for another one. */
function fitting(fn) {
  if (barObserver) barObserver.disconnect();
  try {
    fn();
  } finally {
    if (barObserver) {
      barObserver.takeRecords();
      barObserver.observe($('topbar'), { childList: true, characterData: true, subtree: true, attributes: true, attributeFilter: ['hidden', 'disabled', 'data-form'] });
    }
  }
}

/** Watches the bar's content (the time of a recording, the word of the button, the overload word, the speed): the fit follows it (L8-C2, C4). */
export function watchBar() {
  if (typeof MutationObserver === 'undefined' || barObserver) return;
  barObserver = new MutationObserver(scheduleFit);
  barObserver.observe($('topbar'), { childList: true, characterData: true, subtree: true, attributes: true, attributeFilter: ['hidden', 'disabled', 'data-form'] });
}

/**
 * On a phone (up to 600 px) the Settings button is a gear: a long word on it (Czech "Nastavení") pushed the bar into a fourth row
 * and the waterfall down. The name is its label for the screen reader and its tooltip. The program's window is never so narrow, so
 * it has no such form.
 */
function fitSettingsButton() {
  const b = $('settings-btn');
  if (!b) return;
  const full = t('setup_title');
  const gear = window.innerWidth <= BAR.settingsGearMaxPx;
  const text = gear ? '⚙' : full;
  if (b.textContent !== text) b.textContent = text;
  if (gear) b.setAttribute('aria-label', full);
  else b.removeAttribute('aria-label');
}

/** Whether the chosen contest forbids decoders (Contest area, CW receiver; as the program's `decoder_forbidden`). */
function decoderForbidden() {
  return app.ws === 'contest' && !rttySelected() && app.catalogue.find((c) => c.id === app.contest)?.rule === 'forbidden';
}

/** In a contest the many-signals mode is the Assisted category: a small tag by the button says so (not where the rules forbid decoders). */
function syncAssistedTag() {
  $('assisted-tag').hidden = !(app.ws === 'contest' && !rttySelected() && $('mode-select').value === 'multi') || decoderForbidden();
}

/** The top bar: mode buttons, the frequency field (the tone-pair centre in RTTY), the callsign. */
function renderBar() {
  const rtty = rttySelected();
  syncOwnTempo();
  syncContestHint();
  scheduleFit();
  const multi = $('mode-select').value === 'multi';
  $('mode-one-btn').setAttribute('aria-pressed', String(!rtty && !multi));
  $('mode-many-btn').setAttribute('aria-pressed', String(!rtty && multi));
  $('mode-rtty-btn').setAttribute('aria-pressed', String(rtty));
  syncAssistedTag();
  const freq = $('freq-input');
  freq.min = rtty ? '100' : String(tuneRange.min);
  freq.max = rtty ? '3900' : String(tuneRange.max);
  // typing takes any whole number; the arrows keep the step of 10 Hz (the handler of the field)
  freq.step = rtty ? '1' : 'any';
  $('freq-label').textContent = rtty ? t('rtty_mark') : t('freq_label');
  $('freq-field').dataset.rtty = rtty ? '1' : '0';
  freq.disabled = !rtty && multi;
  if (document.activeElement !== freq) freq.value = rtty ? String(rttyTones().mark) : storedFreq();
  const call = $('bar-call');
  call.textContent = app.myCall;
  call.dataset.empty = t('call_none');
  call.dataset.listen = store.get('listen_only', '0');
  call.hidden = false; // the prompt of an empty callsign is orange in RTTY as well
}

/** Ctrl+M: one signal or every signal (from RTTY: one signal); it never passes through RTTY, as the program. */
export function toggleOneMany() {
  setChannelMode(!app.rtty && $('mode-select').value !== 'multi' ? 'many' : 'one');
}

/** Ctrl+Y: CW or RTTY (from RTTY: one signal). */
export function toggleRtty() {
  setChannelMode(app.rtty ? 'one' : 'rtty');
}

/** The receiver (CW decoder or RTTY) can be changed now: idle, or a live session (a new one starts in the background). */
function canSwitchReceiver() {
  return !app.swapping && (app.state === 'idle' || (app.state === 'running' && (app.wavRun !== null || app.node !== null)));
}

/** Chooses the channel mode: one signal, every signal, or the RTTY receiver (the bar buttons, Ctrl+M). */
function setChannelMode(kind) {
  const select = $('mode-select');
  if (kind === 'rtty') {
    if (app.rtty || !canSwitchReceiver()) return;
    clearNote();
    app.rtty = true;
    store.set('rtty', '1');
  } else {
    const wasRtty = app.rtty;
    if (wasRtty && !canSwitchReceiver()) return;
    clearNote();
    app.rtty = false;
    store.set('rtty', '0');
    const next = kind === 'many' ? 'multi' : (select.value === 'multi' ? oneOf(store.get('mode1', 'single'), ['fixed', 'single'], 'single') : select.value);
    if (select.value !== next) {
      select.value = next;
      select.dispatchEvent(new Event('change')); // the handler tells a running session
    } else if (wasRtty) {
      sendModeChange();
    }
    renderDecoder();
    return;
  }
  renderDecoder();
  sendModeChange();
}

/** The configuration of a new session: its clock anchor is now. */
function newSessionConfig(sampleRate) {
  app.anchorMs = Date.now();
  app.clockPoints = [];
  app.outageLine = null;
  app.fileSession = playsFile(); // the films of a played file have no date; the last one comes when the playback is over already
  app.sessionNo = (app.sessionNo ?? 0) + 1; // stream times and channel numbers start again: an alarm of an earlier session is another transmission
  app.transcript.beginSession();
  app.transcriptChannels.clear();
  app.iqText = null;
  app.magnify?.heard.clear(); // the times of the earlier session are not those of this one
  if (app.magnify?.open) app.magnify.close(); // ... nor are those of a selection (as the program)
  renderChannelSelect();
  const config = currentConfig(sampleRate);
  app.afcSent = config.afc; // what the session that is started now has (a change of the box later is sent by syncAfc)
  rigState.txSent = false; // a new session starts with an open gate; syncTx sends the PTT if it is on
  forgetSpotsSent(); // ... and with no spots until the callsign and the radio are told again
  app.sessionDecoder = config.decoder; // what a running session decodes with (sendModeChange compares)
  app.sessionContext = contextKey(config);
  app.startedWith = settingsKey(config);
  syncRolling(); // a channel of this session is dimmed whole until its first "settled" when it revises as it goes (T48.5)
  // the text of the other receiver stays; a line tells where one receiver's text ends and the other's begins
  const kind = config.decoder === 'rtty' ? 'RTTY' : 'CW';
  if (app.lastReceiver && app.lastReceiver !== kind && !app.transcript.isEmpty()) {
    const clock = new Date(app.anchorMs).toISOString().slice(11, 19);
    app.transcript.addMark({ t: app.transcript.lastTime(), clock, text: t('rx_divider', kind, clock), divider: true });
  }
  app.lastReceiver = kind;
  // a file played over a sound-card capture: a line says where it starts (as the receiver line above)
  if (app.fileDivider) {
    if (!app.transcript.isEmpty()) {
      const clock = new Date(app.anchorMs).toISOString().slice(11, 19);
      app.transcript.addMark({ t: app.transcript.lastTime(), clock, text: t('file_divider', app.fileDivider), divider: true });
    }
    app.fileDivider = null;
  }
  return config;
}

function currentConfig(sampleRate) {
  const decoder = app.rtty ? 'rtty' : $('decoder-select').value;
  if (decoder === 'rtty') {
    // the alarm, the callsign chips and the cards read the RTTY text as they read the CW text (no TNC)
    return { sample_rate: sampleRate, anchor_unix_s: (app.anchorMs || Date.now()) / 1000,
      my_call: app.myCall || null,
      ...viewConfig(),
      alert_near: $('alert-near').checked,
      alert_partial: $('alert-partial').checked,
      watch_calls: watchList(app.watchValid),
      watch_quiet: watchQuiet(app.watchValid),
      decoder, mode: 'fixed', afc: false, tnc: false, ...rttySettings(), context: rttyContextConfig() };
  }
  return {
    sample_rate: sampleRate,
    anchor_unix_s: (app.anchorMs || Date.now()) / 1000,
    my_call: app.myCall || null,
    ...viewConfig(),
    alert_near: $('alert-near').checked,
    alert_partial: $('alert-partial').checked,
    watch_calls: watchList(app.watchValid),
    watch_quiet: watchQuiet(app.watchValid),
    mode: $('mode-select').value,
    freq_hz: clampTone(readNumber('freq-input', 600)),
    capture_hz: Math.min(500, Math.max(10, readNumber('capture-input', 100))),
    max_channels: maxChannelsSetting(),
    afc: $('afc-check').checked,
    decoder,
    context: decoder === 'neural' ? contextConfig() : null,
    tnc: true,
  };
}

/** The exchange of the contest: the one of the chosen contest, else the manual choice. */
function exchangeFormat() {
  const entry = app.catalogue.find((c) => c.id === app.contest);
  return entry ? entry.exchange : $('exchange-select').value;
}

// ---------- Learn on Air (M49): the settings; the reveal logic is `cw_lang::reveal`, run in the worker ----------

/** The largest delay of each unit, as `cw_lang::reveal::RevealUnit::stored_max_lag` (the blind mode has no delay but keeps the one of the last unit). */
const LEARN_MAX_LAG = { words: 5, chars: 20, blind: 20 };

/** The settings of the Learn area: what the delay counts, the delay and whether the mask is on (a missing value is the default: 1 word, mask on). */
function learnSettings() {
  const stored = store.get('learn_unit', 'words');
  const unit = stored === 'chars' || stored === 'blind' ? stored : 'words';
  const lag = Number(store.get('learn_lag', '1'));
  return { unit, lag: Number.isInteger(lag) ? Math.min(LEARN_MAX_LAG[unit], Math.max(0, lag)) : 1, mask: store.get('learn_mask', '1') !== '0', keybar: store.get('learn_keybar', '1') !== '0', quiz: store.get('learn_quiz', '0') === '1', origin: store.get('learn_origin', '1') !== '0', originHint: store.get('learn_origin_hint', '0') === '1', repeats: store.get('learn_repeats', '1') !== '0', trace: store.get('learn_trace', '1') !== '0', hand: store.get('learn_hand', '1') !== '0', auto: store.get('learn_auto', '0') === '1' };
}

/** What the session is told (`WebSession.set_learn`): with the mask off the delay is 0, so nothing is hidden. */
function learnConfig() {
  const s = learnSettings();
  const lim = readLimits(store);
  return { on: app.ws === 'learn', unit: s.unit, lag: s.mask ? s.lag : 0, keys: s.keybar || s.auto, farns: farnsFactor(), quiz: s.quiz, origin: s.origin, origin_hint: s.originHint, repeats: s.repeats, trace: s.trace, hand: s.hand, unreadable_below: UNREADABLE_BELOW, max_wpm: lim.maxWpm, min_snr_db: lim.minSnr, channel: learnPickInForce() };
}

/** The channel picked on the card of the stations, in the mode with several channels only (as the program); else null. */
function learnPickInForce() {
  return $('mode-select').value === 'multi' || app.iqRun ? app.learnPick : null;
}

/** Tells the running session the settings of the Learn area. */
function sendLearn() {
  // also while stopped: the worker keeps the last settings for the next session
  if (app.worker) app.worker.postMessage({ type: 'learn', learn: learnConfig() });
}

/** `[` and `]`: the delay one step less or more, within the range of the unit. */
function learnStepLag(delta) {
  const s = learnSettings();
  if (s.unit === 'blind') return; // the blind mode has no delay to step
  store.set('learn_lag', String(Math.min(LEARN_MAX_LAG[s.unit], Math.max(0, s.lag + delta))));
  sendLearn();
  syncLearnControls();
}

/** The card of the stations shows the stored limits (the level that they are, if any). */
function syncStationsControls() {
  const lim = readLimits(store);
  const level = levelOf(lim);
  for (const b of $('stations-level').querySelectorAll('button')) b.setAttribute('aria-pressed', String(b.dataset.level === level));
  if (document.activeElement !== $('stations-max-wpm')) $('stations-max-wpm').value = fieldNumText(lim.maxWpm);
  if (document.activeElement !== $('stations-min-snr')) $('stations-min-snr').value = fieldNumText(lim.minSnr);
}

/**
 * In a short window the lines under the rows give way (T49.19, the program's `learn_ui::fit_below`): the trace first, then the line of the hand, so
 * that the rows keep `minRowsPx` (64 px in a window lower than 640 px, as the program) and nothing is cut off at the
 * bottom of the panel.
 */
function fitLearnBelow() {
  const hand = $('learn-hand');
  const trace = $('learn-trace');
  if (app.ws !== 'learn') return;
  const avail = $('learn-panel').getBoundingClientRect().bottom - $('learn-rows').getBoundingClientRect().top;
  const h = !hand.hidden ? 22 : 0; // the line (13 px text) and its margin
  const tr = !trace.hidden ? 48 : 0; // 44 px and its margin
  // the transport stands under the rows and never gives way (M66, T66.8b): its height is taken from the room first
  const transport = [...$('learn-monitor').querySelectorAll(':scope > .learn-bar, :scope > .learn-monitor-note')].reduce((a, e) => a + (e.hidden ? 0 : e.getBoundingClientRect().height), 0);
  const min = minRowsPx(window.innerHeight) + transport;
  const showTrace = tr > 0 && avail - h - tr >= min;
  const showHand = h > 0 && avail - h >= min;
  trace.classList.toggle('squeezed', tr > 0 && !showTrace);
  hand.classList.toggle('squeezed', h > 0 && !showHand);
  app.learnView?.stickToEnd(); // a line that went and another that came back: not every browser keeps the end of the text in its place by itself
}

/** Shows or hides a warning that stands with the transport under the rows: in a low window the trace gives its room to it at once, not with its next message. */
function showLearnNote(id, on) {
  if ($(id).hidden === !on) return;
  $(id).hidden = !on;
  fitLearnBelow();
}

/** The card of the stations is folded or open as stored (T49.22): the button, its tooltip and the state for assistive technology follow. */
function syncStationsFold() {
  const folded = store.get('learn_stations_collapsed', '1') === '1'; // folded by default (T56.7)
  const [mark, key] = foldMark(folded);
  const b = $('stations-fold');
  b.querySelector('.learn-panel-mark').textContent = mark;
  b.title = t(key);
  b.setAttribute('aria-expanded', String(!folded));
  $('learn-stations').classList.toggle('folded', folded);
}

/** A click on the folded card (the title, the bar with the followed station) opens it; the open card is folded only by its button (T56.7). */
function toggleStations() {
  store.set('learn_stations_collapsed', store.get('learn_stations_collapsed', '1') === '1' ? '0' : '1');
  syncStationsFold();
  fitLearnBelow();
}

/**
 * The panels "Hints" and "Sound" of the Learn area (T56.7; the program's `learn_ui::panel_button`): each is under a button of the first row, folded by
 * default, the choice is stored (`learn_aids_open`, `learn_sound_open`). The keys of the area do not depend on it: they are the page's, not the controls'.
 */
const LEARN_PANELS = [['aids', 'learn-aids-btn', 'learn-aids'], ['sound', 'learn-sound-btn', 'learn-sound']];

/** The labels (keys) that each panel holds; the tooltip of its button lists them (T56.7 review). */
const LEARN_PANEL_CONTENT = {
  aids: ['learn_keybar', 'learn_origin', 'learn_repeats', 'learn_trace', 'learn_hand', 'learn_quiz'],
  sound: ['learn_volume', 'learn_tone', 'learn_farns'],
};

/**
 * The side column of the Learn area (M66, the mockup "Nauka"): a window at least 1200 px wide and not low puts the controls, the hints,
 * the sound and the stations in cards on the right, each always open (the program's `learn_ui::learn_side`; the media query of the CSS is the same).
 */
function learnSide() {
  return window.matchMedia('(min-width: 1200px) and (min-height: 640px)').matches;
}

/** The order of the document follows the column (WCAG 2.4.3; `order` of the CSS moves no focus): in the side column the unit stands before the delay,
 *  as the program draws it; in the single column the delay comes first. The stations are the first card in both (UX review of M66, 2026-12-21). */
function placeLearnSide() {
  const side = learnSide();
  const unit = $('learn-unit');
  const lag = document.querySelector('#learn-ex > .learn-lag');
  if (side ? unit.nextElementSibling !== lag : lag.nextElementSibling !== unit) {
    if (side) lag.before(unit);
    else lag.after(unit);
  }
}

function syncLearnPanels() {
  placeLearnSide();
  // both panels open from a taller window do not fit beside the rows of a low one: the aids stay, the sound panel folds (the program's `show_learn` does the same)
  if (window.innerHeight < LEARN_LOW_H && store.get('learn_aids_open', '0') === '1' && store.get('learn_sound_open', '0') === '1') store.set('learn_sound_open', '0');
  for (const [name, btn, body] of LEARN_PANELS) {
    const open = store.get(`learn_${name}_open`, '0') === '1';
    const [mark, key] = panelMark(open);
    const b = $(btn);
    b.querySelector('.learn-panel-mark').textContent = mark;
    b.title = `${t(key)}\n${LEARN_PANEL_CONTENT[name].map((k) => t(k)).join(', ')}`;
    b.setAttribute('aria-expanded', String(open));
    $(body).hidden = !open && !learnSide();
  }
}

/** The area that has the Radar card and the queue: Contest only (the DX area has none since 2026-12-21; the program's `run::radar_area`). */
function radarArea() {
  return app.ws === 'contest';
}

/** The own speed is not asked for with the RTTY receiver and no CW row in the list (T50.10, P4). */
function syncOwnTempo() {
  const hide = !ownTempoApplies(app.lastRadar?.rows, rttySelected());
  if ($('sap-tempo-group').hidden !== hide) $('sap-tempo-group').hidden = hide;
}

/** The hint under the exchange card of RTTY while no contest is chosen (T50.10, P7; the program's `cards::rtty_contest_hint`). */
function syncContestHint() {
  $('exchange-contest-hint').hidden = !(app.ws === 'contest' && rttySelected() && app.contest === '');
}

/** The Radar card is folded or open as stored (M50): the button, its tooltip and the state for assistive technology follow. */
function syncRadarFold() {
  const folded = store.get('radar_collapsed', '0') === '1';
  const [mark, key] = radarFoldMark(folded);
  const b = $('radar-fold');
  b.textContent = mark;
  b.title = t(key);
  b.setAttribute('aria-label', t(key));
  b.setAttribute('aria-expanded', String(!folded));
  $('card-radar').classList.toggle('folded', folded);
}

/** The exchange card is folded to its heading or open as stored, as the Radar card. */
function syncExchangeFold() {
  const folded = store.get('exchange_collapsed', '0') === '1';
  const key = folded ? 'exchange_expand' : 'exchange_collapse';
  const b = $('exchange-fold');
  b.textContent = radarFoldMark(folded)[0];
  b.title = t(key);
  b.setAttribute('aria-label', t(key));
  b.setAttribute('aria-expanded', String(!folded));
  $('card-exchange').classList.toggle('folded', folded);
}

/** An action of the queue with the key of the moment it was pressed (`epoch`, `channel`); the worker does it or cancels it (T50.4). */
function sapAct(kind, channel, epoch) {
  if (!app.worker) return false;
  app.sapId += 1;
  // the station they choose may have its line out of the scrolled list of the Radar (a click on a pin: `RadarView.pick`)
  if (['next', 'back', 'skip', 'pin'].includes(kind)) app.sapReveal = app.sapId;
  app.worker.postMessage({ type: 'sapaction', id: app.sapId, action: { kind, epoch, channel } });
  return true;
}

/** A click on the label of a station of the queue: it is the choice, and the card shows it also when it was the choice before. */
function chooseByLabel(channel, q) {
  if (q.selected === channel) app.radarView?.showChoice();
  else if (sapAct('select', channel, q.epoch)) app.sapReveal = app.sapId;
}

/** The keys of the queue act only in the Contest area (T50.11), on a list that has proposals. */
function sapKey(kind) {
  // the panel of the place for CQ stands over the queue
  if (app.ws !== 'contest' || !app.worker || app.cq?.open) return false;
  // a window without the panel of the cards has no queue on the screen: the keys do nothing there (T57.4; `H` retuned with no trace)
  if ($('sap-queue').getClientRects().length === 0) return false;
  const q = app.lastRadar?.sap?.queue;
  if (!q) return false;
  return sapAct(kind, null, q.epoch);
}

/** The preferences of Smart S&P go to the worker (kept there for the next session too). */
function sendSap() {
  if (app.worker) app.worker.postMessage({ type: 'sap', sap: readSapProfile(store) });
}

/** The setting of the forecast of the end of a QSO goes to the worker (kept there for the next session too). */
function sendForecast() {
  if (app.worker) app.worker.postMessage({ type: 'forecast', on: readForecastOn(store) });
}

/** The controls of Smart S&P show the stored preferences. */
function syncSapControls() {
  const p = readSapProfile(store);
  for (const b of $('sap-level').querySelectorAll('button')) b.setAttribute('aria-pressed', String(SAP_LEVELS[b.dataset.level] === p.own_wpm));
  if (document.activeElement !== $('sap-wpm')) $('sap-wpm').value = String(p.own_wpm);
  $('sap-strategy').value = p.strategy;
  $('fc-on').checked = readForecastOn(store);
}

/** The level of the labels of the waterfall (M66, T66.4): `off`, `call` or `full`. */
function wfLabelLevel() {
  // the callsign by default in every area (T66.12b: "call + points" of the Contest area is gone with the points on the screen)
  return resolveLevel(store.get('wflabel_level', ''), store.get('wflabels', '1') === '1');
}

/** The low window, in which the list of the Radar scrolls on its own (T57.4; the same query as in style.css). */
const RADAR_LOW_QUERY = window.matchMedia('(min-width: 900px) and (max-height: 800px)');

/** The window in which the card of the next stations is low (FUNC2.9; the same query as in style.css, the program's `LOW_CARD_H`). */
const NEXT_LOW_QUERY = window.matchMedia('(max-height: 699px)');

/**
 * The list of the Radar with every RTTY station at its mark, as in the Mark field and in a spot (T67.38a; the program's `named_hz`): the rows of the
 * decoder have the middle of the two tones. Done once, before the list is kept, so that the cards and the compact bar say the same.
 */
function namedByMark(data) {
  const toMark = rttyTones().mark - rttySettings().freq_hz;
  return { ...data, rows: data.rows.map((r) => (r.mode === 'rtty' ? { ...r, freq_hz: r.freq_hz + toMark } : r)) };
}

/** Draws the newest list of the Radar: the card with its queue, what folds beside it, the marks on the waterfall and the compact bar. */
function showRadar(data) {
  app.radarView?.setData(data);
  // before the queue, whose drawing measures the panel: with the last station gone the panel has to have its length by then, or it loses its scroll position
  app.sideCards?.syncMore?.(); // the steps and the previous exchanges fold while the Radar has stations (review T66.12)
  $('radar-none').hidden = data.rows.length > 0;
  app.queueView?.setData(data);
  updateWfMarkers(); // the stations of the queue are marked on the waterfall
  syncOwnTempo();
  updateCompact(); // the compact bar names the next station of the queue (T50.10, P5)
}

/** Wires the Radar card (M50): the list, the button that folds it and the preferences of Smart S&P (T50.3). */
function initRadar() {
  // the card of the exchange too: the first station of a session opens the card of the next stations above it (T67.33a), under a held button it must not move
  app.radarGate = new PressGate([$('sap-queue'), $('radar-body'), $('card-exchange')]);
  app.radarView = new RadarView($('radar-list'), t, () => DECIMAL_COMMA.has(app.lang), $('radar-summary'), () => app.state !== 'idle', {
    pills: () => wfLabelLevel() !== 'off',
    windowHz: () => { const g = app.wf?.g; return g && g.hz_span > 0 ? [g.hz_at_left, g.hz_at_left + g.hz_span] : null; },
    opening: () => app.sdrOpens !== null,
    act: (kind, channel, epoch) => sapAct(kind, channel, epoch),
    onShown: () => updateWfMarkers(),
    mapLabel: () => t('radar_map_label'),
    // T57.4: in a low window the rows scroll on their own (style.css), so the keyboard can reach them: a tab stop only while that limit is on
    rowsScroll: () => RADAR_LOW_QUERY.matches,
  });
  RADAR_LOW_QUERY.addEventListener('change', () => app.radarView.render());
  $('radar-fold').addEventListener('click', () => {
    store.set('radar_collapsed', store.get('radar_collapsed', '0') === '1' ? '0' : '1');
    syncRadarFold();
    app.radarView.revealWaiting(); // what the queue chose while the card was folded
  });
  $('exchange-fold').addEventListener('click', () => {
    store.set('exchange_collapsed', store.get('exchange_collapsed', '0') === '1' ? '0' : '1');
    syncExchangeFold();
  });
  syncExchangeFold();
  app.queueView = new QueueView($('sap-queue'), t, (kind, channel, epoch) => sapAct(kind, channel, epoch), $('sap-lost'), {
    low: () => NEXT_LOW_QUERY.matches,
    card: (r) => listedStation(app.sideCards?.data?.exchange, r),
    comma: () => DECIMAL_COMMA.has(app.lang),
  });
  NEXT_LOW_QUERY.addEventListener('change', () => app.queueView.render());
  app.queueView.render();
  syncRadarFold();
  // the scoring settings are folded under one line, the state is kept (T50.10, P2)
  $('sap-settings').open = store.get('radar_settings_open', '0') === '1';
  $('sap-settings').addEventListener('toggle', () => store.set('radar_settings_open', $('sap-settings').open ? '1' : '0'));
  for (const b of $('sap-level').querySelectorAll('button')) {
    b.addEventListener('click', () => {
      store.set('sap_own_wpm', String(SAP_LEVELS[b.dataset.level]));
      sendSap();
      syncSapControls();
    });
  }
  // leaving the field (or Enter): a tempo out of the range is clamped and the field shows the one in force, the same is stored
  $('sap-wpm').addEventListener('change', () => {
    const v = settleField('sap-wpm', readSapProfile(store).own_wpm);
    store.set('sap_own_wpm', String(v));
    sendSap();
    syncSapControls();
  });
  $('sap-wpm').addEventListener('input', () => {
    const v = Number($('sap-wpm').value);
    if (!Number.isFinite(v) || v < SAP_WPM_RANGE[0] || v > SAP_WPM_RANGE[1]) return;
    store.set('sap_own_wpm', String(v));
    sendSap();
    syncSapControls();
  });
  $('sap-strategy').addEventListener('change', () => {
    const v = $('sap-strategy').value;
    if (!SAP_STRATEGIES.includes(v)) return;
    store.set('sap_strategy', v);
    sendSap();
  });
  $('fc-on').addEventListener('change', () => {
    store.set('radar_forecast', $('fc-on').checked ? '1' : '0');
    sendForecast();
  });
  syncSapControls();
}

/** Wires the card of the stations: the level buttons set both limits, the two fields correct them. */
function initStationsControls() {
  app.handView = new HandView($('learn-hand'), t);
  if (typeof ResizeObserver === 'function') new ResizeObserver(() => fitLearnBelow()).observe($('learn-panel'));
  app.traceView = new TraceView($('learn-trace'), t, (streamTime) => {
    // exactly from the clicked point of the trace, and the text follows the sound again (T49.15)
    monitorCommand({ cmd: 'seek', t: streamTime + (app.monitor?.offsetS || 0) }, true);
  });
  app.stationsView = new StationsView(
    $('stations-list'),
    t,
    (ch) => {
      app.learnPick = ch;
      app.stationsView.setSelected(ch);
      sendLearn();
    },
    () => DECIMAL_COMMA.has(app.lang),
    $('stations-summary'),
    $('stations-count'),
  );
  $('stations-fold').addEventListener('click', toggleStations);
  $('stations-summary').addEventListener('click', () => {
    if (store.get('learn_stations_collapsed', '1') === '1') toggleStations();
  });
  syncStationsFold();
  for (const [name, btn] of LEARN_PANELS) {
    $(btn).addEventListener('click', () => {
      const open = store.get(`learn_${name}_open`, '0') !== '1';
      store.set(`learn_${name}_open`, open ? '1' : '0');
      // a low window has room for one panel only: opening one folds the other (T56.7 review)
      if (open && window.innerHeight < LEARN_LOW_H) {
        for (const [other] of LEARN_PANELS) if (other !== name) store.set(`learn_${other}_open`, '0');
      }
      syncLearnPanels();
      fitLearnBelow();
      app.learnView?.stickToEnd();
    });
  }
  window.addEventListener('resize', () => {
    syncLearnPanels();
    fitLearnBelow();
  });
  syncLearnPanels();
  for (const b of $('stations-level').querySelectorAll('button')) {
    b.addEventListener('click', () => {
      store.set('learn_max_wpm', String(LEVELS[b.dataset.level]));
      store.set('learn_min_snr', String(S5_DB));
      $('stations-note').hidden = true;
      sendLearn();
      syncStationsControls();
    });
  }
  // a typed value in range is used at once; out of range or no number is settled when the field is left: the field then shows the value in force
  // and says so (T56.4, T56.6; the comma is a decimal mark)
  const stationField = (id, key, range, whole, read) => {
    $(id).addEventListener('input', () => {
      const n = parseNumberText($(id).value);
      if (n === null || n < range[0] || n > range[1]) return;
      store.set(key, String(whole ? Math.round(n) : n));
      sendLearn();
      syncStationsControls();
    });
    $(id).addEventListener('change', () => {
      const v = settleRangedField(id, 'stations-note', read(), whole);
      store.set(key, String(v));
      sendLearn();
      syncStationsControls();
    });
  };
  stationField('stations-max-wpm', 'learn_max_wpm', MAX_WPM_RANGE, true, () => readLimits(store).maxWpm);
  stationField('stations-min-snr', 'learn_min_snr', MIN_SNR_RANGE, false, () => readLimits(store).minSnr);
  syncStationsControls();
}

/** The controls of the Learn area show the stored settings (the slider range follows the unit). */
function syncLearnControls() {
  const s = learnSettings();
  const lag = $('learn-lag');
  const blind = s.unit === 'blind'; // no delay and no mask: the text is hidden until "Show all"
  lag.max = String(LEARN_MAX_LAG[s.unit]);
  lag.value = String(s.lag);
  $('learn-lag-out').textContent = blind ? '\u221e' : String(s.lag);
  lag.disabled = blind || !s.mask;
  for (const b of $('learn-unit').querySelectorAll('button')) b.setAttribute('aria-pressed', String(b.dataset.unit === s.unit));
  $('learn-mask').checked = s.mask;
  $('learn-mask').disabled = blind;
  $('learn-keybar-on').checked = s.keybar;
  $('learn-keybar').hidden = !s.keybar;
  $('learn-quiz-on').checked = s.quiz;
  $('learn-origin-on').checked = s.origin;
  $('learn-origin-hint').checked = s.originHint;
  $('learn-origin-hint').disabled = !s.origin || blind;
  $('learn-repeats-on').checked = s.repeats;
  $('learn-trace-on').checked = s.trace;
  $('learn-hand-on').checked = s.hand;
  $('learn-auto-on').checked = s.auto;
  renderMonitor(); // the note about the sound of a file depends on the mask (B8)
}

/** Wires the controls of the Learn area (once, from `init`). */
function initLearnControls() {
  $('learn-lag').addEventListener('input', () => {
    store.set('learn_lag', $('learn-lag').value);
    sendLearn();
    syncLearnControls();
  });
  for (const b of $('learn-unit').querySelectorAll('button')) {
    b.addEventListener('click', () => {
      store.set('learn_unit', b.dataset.unit);
      const s = learnSettings(); // the delay is clamped to the range of the new unit
      store.set('learn_lag', String(s.lag));
      sendLearn();
      syncLearnControls();
    });
  }
  $('learn-mask').addEventListener('change', () => {
    store.set('learn_mask', $('learn-mask').checked ? '1' : '0');
    sendLearn();
    syncLearnControls();
  });
  $('learn-keybar-on').addEventListener('change', () => {
    store.set('learn_keybar', $('learn-keybar-on').checked ? '1' : '0');
    sendLearn();
    syncLearnControls();
  });
  // the quiz after an exchange (T49.12): off until the learner switches it on
  $('learn-quiz-on').addEventListener('change', () => {
    store.set('learn_quiz', $('learn-quiz-on').checked ? '1' : '0');
    sendLearn();
    syncLearnControls();
  });
  // where the callsigns are from (T49.13): the line under a callsign and the optional hint of the country
  $('learn-origin-on').addEventListener('change', () => {
    store.set('learn_origin', $('learn-origin-on').checked ? '1' : '0');
    sendLearn();
    syncLearnControls();
  });
  $('learn-origin-hint').addEventListener('change', () => {
    store.set('learn_origin_hint', $('learn-origin-hint').checked ? '1' : '0');
    sendLearn();
    syncLearnControls();
  });
  // the repeats of an over (T49.14): counted, and hidden until "Show all"
  $('learn-repeats-on').addEventListener('change', () => {
    store.set('learn_repeats', $('learn-repeats-on').checked ? '1' : '0');
    sendLearn();
    syncLearnControls();
  });
  // the trace of speed and strength (T49.15)
  $('learn-trace-on').addEventListener('change', () => {
    store.set('learn_trace', $('learn-trace-on').checked ? '1' : '0');
    sendLearn();
    syncLearnControls();
  });
  // the class of the hand of the operator (T49.17)
  $('learn-hand-on').addEventListener('change', () => {
    store.set('learn_hand', $('learn-hand-on').checked ? '1' : '0');
    sendLearn();
    syncLearnControls();
  });
  $('learn-show-btn').addEventListener('click', () => learnShowAll());
  initMonitorControls();
  syncLearnControls();
}

/** `R` and the button: everything decoded so far is revealed. */
function learnShowAll() {
  // while a loop plays its text only stops being hidden and goes on at the pace of the sound (T49.11)
  const m = app.monitor;
  if (m && m.view?.looping && m.loopHidden) {
    m.loopHidden = false;
    renderMonitor();
    return;
  }
  // after Stop the worker keeps the revealed text of the last session for this (T49.19: the program can show it too)
  if (app.worker) app.worker.postMessage({ type: 'learnshow' });
  // the text lets go of the sound: everything is revealed now, until the next replay
  if (app.monitor) {
    app.monitor.follow = false;
    sendLearnTime();
  }
}

// ---------- the sound of the Learn area (M49, T49.4) ----------
// The input is also played with a small delay and kept for five minutes (monitor.js, in an AudioWorklet next to the capture node, which
// the decoder does not hear: it gets the live audio as before). Replay, pause and "Live" move the play position of the monitor; the text
// of the area follows the sound while it is not the live sound (`learnat`). Only a sound-card input is monitored on the page; the SDR of
// the bridge is not (the program does both; docs/web.md).

/** Makes the monitor node (not connected yet); null when this browser cannot (the capture then runs without it: the Learn area has the text only). */
async function makeMonitor(channel) {
  try {
    await app.ctx.audioWorklet.addModule('monitor-processor.js');
    if (canChooseListenDevice() && listenDeviceId()) await app.ctx.setSinkId(listenDeviceId()).catch(() => {});
    return new AudioWorkletNode(app.ctx, 'monitor-processor', {
      numberOfInputs: 1,
      numberOfOutputs: 1,
      outputChannelCount: [1],
      processorOptions: { channel, volume: monitorVolume(), on: monitorOn() },
    });
  } catch (err) {
    app.monitorError = String(err); // read by the tests
    return null;
  }
}

/** Connects the monitor to the input and to the output, in the same moment as the capture node. */
function attachMonitor(node) {
  if (!node) {
    app.monitor = null;
    renderMonitor();
    return;
  }
  node.port.onmessage = (e) => {
    if (e.data && e.data.clip && app.monitor?.node === node) app.magnify?.onClip(e.data.clip); // the sound of a selection (T50.7)
    if (!e.data || !e.data.view || app.monitor?.node !== node) return;
    app.monitor.view = e.data.view;
    app.monitor.viewAt = performance.now();
    renderMonitor();
    sendLearnTime();
  };
  app.source.connect(node);
  node.connect(app.ctx.destination);
  app.monitor = { node, view: null, follow: true, replaySecs: 10, replayWord: false, loopHidden: false, wantLoop: false, sentTime: undefined };
  // the slow replay is stretched by the decoder worker (the code of the program): the worklet talks to it over a port of its own
  if (app.worker) {
    const ch = new MessageChannel();
    node.port.postMessage({ stretchPort: ch.port1 }, [ch.port1]);
    app.worker.postMessage({ type: 'stretchport', port: ch.port2 }, [ch.port2]);
  }
  node.port.postMessage({ cmd: 'speed', speed: learnSpeed() });
  sendFarns();
  sendTone();
  renderMonitor();
}

/** Ends the monitor with the capture. */
function releaseMonitor() {
  const m = app.monitor;
  if (app.magnify?.open) app.magnify.close(); // the buffer goes: a selection has no sound to cut any more (as the program)
  app.monitor = null;
  if (m) {
    try {
      m.node.port.postMessage({ stop: true });
    } catch {
      /* the port is gone with the node */
    }
    m.node.disconnect();
  }
  renderMonitor();
  if (app.worker && app.state !== 'idle') app.worker.postMessage({ type: 'learnat', t: null });
}

/** The listening switch of the settings: off by default (with speakers the microphone would hear it). */
function monitorOn() {
  return store.get('learn_monitor', '0') === '1';
}

/** The volume of the monitor, 0 to 1. */
function monitorVolume() {
  const v = Number(store.get('learn_volume', '0.5'));
  return Number.isFinite(v) ? Math.min(1, Math.max(0, v)) : 0.5;
}

/** The own tone of the listening (T49.10): on by default, 600 Hz; off plays the station at the tone it sends. */
function toneSettings() {
  const hz = Number(store.get('learn_tone_hz', '600'));
  return { on: store.get('learn_tone_on', '1') !== '0', hz: Number.isFinite(hz) ? Math.min(1500, Math.max(200, Math.round(hz))) : 600 };
}

/** The tone of the station that is followed (the channel whose text the Learn area shows, else the only channel): null when there is none. */
function learnStationHz() {
  const list = app.chList || [];
  const ch = app.learnView && app.learnView.snap ? app.learnView.snap.channel : null;
  const own = ch === null || ch === undefined ? null : list.find((c) => c.channel === ch);
  const c = own ?? (list.length === 1 ? list[0] : null);
  return c && Number.isFinite(c.freq_hz) ? c.freq_hz : null;
}

/** Tells the monitor which tone the station sends and which tone to play (only when it changed, so a drift of the tuning does not flood the port). */
function sendTone() {
  const m = app.monitor;
  if (!m) return;
  const s = toneSettings();
  const station = learnStationHz();
  const key = `${s.on ? s.hz : ''}|${station === null ? '' : station.toFixed(1)}`;
  if (m.toneSent === key) return;
  m.toneSent = key;
  m.node.port.postMessage({ cmd: 'tone', station, target: s.on ? s.hz : null });
}

/** The speeds of a replay (T49.5). */
const LEARN_SPEEDS = [1, 0.75, 0.5, 0.35];

/** The speed chosen for a replay, one of LEARN_SPEEDS (kept; 1 when nothing was chosen). */
function learnSpeed() {
  const v = Number(store.get('learn_speed', '1'));
  return LEARN_SPEEDS.find((s) => Math.abs(s - v) < 0.01) ?? 1;
}

/** Chooses the speed of a replay; a replay that is playing goes on at it. */
function setLearnSpeed(v) {
  store.set('learn_speed', String(v));
  monitorCommand({ cmd: 'speed', speed: v });
  renderMonitor();
}

/** The Farnsworth factors of a replay (T49.20; 1 is off): the gaps between the characters and between the words are made longer. */
const LEARN_FARNS = [1, 1.5, 2, 3];

/** The factor chosen, one of LEARN_FARNS (kept; 1 when nothing was chosen). */
function learnFarns() {
  const v = Number(store.get('learn_farns', '1'));
  return LEARN_FARNS.find((s) => Math.abs(s - v) < 0.01) ?? 1;
}

/** The factor in force: only in the Learn area and not with the automatic pace (which has the speed of its own). */
function farnsFactor() {
  return app.ws === 'learn' && !learnSettings().auto ? learnFarns() : 1;
}

/** Chooses the factor; a replay that is playing goes on at it. */
function setLearnFarns(v) {
  store.set('learn_farns', String(v));
  sendLearn();
  sendFarns();
  renderMonitor();
}

/** Tells the monitor the factor when it changed (the decoder worker makes the plan from it: `learnConfig` has it too). */
function sendFarns() {
  const m = app.monitor;
  if (!m) return;
  const f = farnsFactor();
  if (m.farnsSent === f) return;
  m.farnsSent = f;
  m.node.port.postMessage({ cmd: 'farns', farns: f });
}

/** Sends a command to the monitor (`follow`: a replay or a pause makes the text follow the sound again). */
function monitorCommand(cmd, follow = false) {
  const m = app.monitor;
  if (!m) return;
  if (follow) m.follow = true;
  m.node.port.postMessage(cmd);
}

/** Tells the decoder which time of the stream the text shows: that of the sound while it is a replay or a pause, else the live text. */
function sendLearnTime() {
  const m = app.monitor;
  if (!m || !app.worker) return;
  const heard = m.view && m.view.heardS !== null ? m.view.heardS - (m.offsetS || 0) : null;
  const t = m.follow && heard !== null && heard >= 0 ? Math.round(heard * 10) / 10 : null;
  if (t === m.sentTime) return;
  m.sentTime = t;
  app.worker.postMessage({ type: 'learnat', t });
}

/** Draws the dots-and-dashes bar (T49.6): the sound that is heard (a replay or a pause), else the live stream a little behind it. Runs while the Learn area is shown. */
function renderKeyBar() {
  if (app.ws === 'learn' && learnSettings().keybar) {
    const canvas = $('learn-keybar');
    const m = app.monitor;
    const heard = m && m.view && m.view.heardS !== null ? m.view.heardS - (m.offsetS || 0) : null;
    const ch = app.learnView && app.learnView.snap ? app.learnView.snap.channel : null;
    // the live edge moves with the sound of the monitor (its state comes about every 0.1 s and is carried on by the clock for at most that long),
    // not with the level message of the worker, which made the bar jump (T49.19); the same time axis as the stream
    let now = app.stats.streamTime;
    if (m && m.view && Number.isFinite(m.view.headS) && app.state === 'running') {
      const since = Math.min(0.15, Math.max(0, (performance.now() - (m.viewAt || 0)) / 1000));
      now = Math.max(now, m.view.headS - (m.offsetS || 0) + since);
    }
    const runs = ch === null || ch === undefined ? [] : app.keyRuns.window(ch, app.keyRuns.rightEdge(ch, heard, now), KEYBAR_S);
    drawBar(canvas, runs, KEYBAR_S);
  }
  requestAnimationFrame(renderKeyBar);
}

/** Draws the buttons of the monitor: enabled with a live input, "Resume" while paused, "Live" when behind, "-12 s". */
function renderMonitor() {
  const m = app.monitor;
  const view = m && m.view;
  for (const b of document.querySelectorAll('#learn-monitor button, #learn-monitor input, #learn-sound button, #learn-sound input')) b.disabled = !m;
  // a WAV file has no monitor sound: the row stays grey and the page says why, since the mask hides text that cannot be heard (T56.5)
  const fileRun = app.state === 'running' && !!app.wavRun && !app.sdrRun && !app.iqRun;
  showLearnNote('learn-nosound-note', fileRun && $('learn-mask').checked);
  // the mask is not all that hides text: the aid "Repeats" does it without the mask too (T67.50a)
  const more = $('learn-repeats-on').checked ? ` ${t('learn_file_nosound_repeats', t('learn_repeats'), t('learn_show_all'))}` : '';
  if ($('learn-nosound-more').textContent !== more) {
    $('learn-nosound-more').textContent = more;
    $('learn-nosound-note').title = more.trim(); // a low window has no room for the sentence
    fitLearnBelow();
  }
  // the switch may be set before Start (it is read when the monitor starts); only a file has nothing to switch (T56.6)
  $('learn-monitor-on').disabled = fileRun;
  const behind = !!view && view.mode !== 'live';
  $('learn-live-btn').disabled = !m || !behind;
  $('learn-pause-btn').textContent = t(view && view.mode === 'paused' ? 'learn_resume' : 'learn_pause');
  $('learn-pause-btn').title = t('sc_learn_pause');
  $('learn-word-btn').title = t('sc_learn_word');
  $('learn-live-btn').title = t('sc_learn_live');
  $('learn-loop-btn').setAttribute('aria-pressed', String(!!view && !!view.looping));
  $('learn-loop-btn').classList.toggle('on', !!view && !!view.looping);
  app.learnView?.setHidden(!!m && !!view && !!view.looping && !!m.loopHidden);
  // a replay, a pause and a loop have a heard time: the question of the quiz waits for the live sound
  app.quizView?.setSuspended(!!view && view.heardS !== null && view.heardS !== undefined);
  // the tooltips name the keys too (T49.19): `,` repeats the last length, `S` steps the speed
  for (const b of document.querySelectorAll('.learn-replay')) b.title = `${t('learn_replay_tip', b.dataset.secs)}\n${t('sc_learn_replay')}`;
  const out = $('learn-behind');
  out.hidden = !behind || Math.round(view.lagS) < 1; // "−0 s" says nothing (T56.6)
  if (behind) {
    const secs = String(Math.round(view.lagS));
    out.textContent = `\u2212${secs} s`;
    out.title = t('learn_behind_tip', secs);
  }
  const auto = learnSettings().auto;
  for (const b of document.querySelectorAll('.learn-speed-btn')) {
    b.title = `${t('learn_speed_tip')}\n${t('sc_learn_speed')}`;
    // with the automatic pace the speed is the pace's: the buttons show it and cannot be pressed (T49.16)
    const shown = auto && view ? view.speed : learnSpeed();
    b.setAttribute('aria-pressed', String(Math.abs(Number(b.dataset.speed) - shown) < 0.01));
    if (auto) b.disabled = true;
  }
  sendFarns();
  for (const b of document.querySelectorAll('.learn-farns-btn')) {
    b.title = t('learn_farns_tip');
    b.setAttribute('aria-pressed', String(Math.abs(Number(b.dataset.farns) - learnFarns()) < 0.01));
    if (auto) b.disabled = true;
  }
  $('learn-auto-speed').hidden = !auto;
  $('learn-auto-speed').textContent = view ? `${Math.round(view.speed * 100)} %` : '';
  $('learn-monitor-on').checked = monitorOn();
  $('learn-tone-on').checked = toneSettings().on;
  if (document.activeElement !== $('learn-tone-hz')) $('learn-tone-hz').value = String(toneSettings().hz);
  $('learn-tone-hz').disabled = !m || !toneSettings().on;
  $('learn-volume').value = String(monitorVolume());
  // the warning about the feedback is on the screen while the monitor is on
  showLearnNote('learn-monitor-note', !!m && monitorOn());
  // a replay with the monitor off moves the text back and plays nothing: say so (T56.6)
  $('learn-quiet-note').hidden = !(m && behind && !monitorOn());
  // a slower speed is chosen but this browser has no time stretch (the worker did not give one): the replay plays at full speed, and says so (T49.19)
  $('learn-slow-off').hidden = !(view && view.slow === false && !auto && learnSpeed() < 0.999);
}

const pacer = new Pacer();
const pace = { channel: null, t: 0, on: false, next: 0 };

/**
 * The automatic pace (T49.16), every 50 ms: the speed of the followed station is read every 0.5 s of stream time and the monitor is asked for the
 * speed, a skip over a silence or the live sound as `web/autopace.js` plans (the program runs the same plan, `cw_lang::autopace`). Switching it off
 * gives the speed of the setting back.
 */
function autoPaceStep() {
  const m = app.monitor;
  const on = app.ws === 'learn' && learnSettings().auto && !!m && !!m.view;
  if (!on) {
    if (pace.on) {
      pace.on = false;
      pacer.clear();
      if (m) monitorCommand({ cmd: 'speed', speed: learnSpeed() });
      renderMonitor();
    }
    return;
  }
  pace.on = true;
  const ch = learnPickInForce() ?? (app.learnView && app.learnView.snap ? app.learnView.snap.channel : null);
  if (ch !== pace.channel) {
    pacer.clear();
    pace.channel = ch;
  }
  const now = app.stats.streamTime;
  // the stream time went back: a new session, whose channel numbers start again (the readings are of another station)
  if (now < pace.t) pacer.clear();
  if (now < pace.t || now - pace.t >= 0.5) {
    pace.t = now;
    const c = ch === null ? null : app.chList.find((x) => x.channel === ch);
    pacer.onReading(c && Number.isFinite(c.wpm) ? c.wpm : null);
  }
  if (performance.now() < pace.next) return;
  const v = m.view;
  const off = m.offsetS || 0;
  const heard = v.heardS !== null && v.heardS !== undefined ? v.heardS - off : null;
  const plan = pacer.plan({
    mode: v.looping ? 'looping' : v.mode,
    heard,
    head: v.headS - off,
    speed: v.speed,
    maxWpm: readLimits(store).maxWpm,
    gap: ch !== null && heard !== null ? app.keyRuns.gapAt(ch, heard) : null,
  });
  if (plan.speed !== null) monitorCommand({ cmd: 'speed', speed: plan.speed });
  if (plan.live) monitorCommand({ cmd: 'live' }, true);
  else if (plan.seek !== null) {
    m.replayWord = false;
    monitorCommand({ cmd: 'seek', t: plan.seek + off }, true);
  }
  if (plan.speed !== null || plan.live || plan.seek !== null) pace.next = performance.now() + 100;
}

/** Wires the controls of the monitor (once). */
function initMonitorControls() {
  $('learn-monitor-on').addEventListener('change', () => {
    store.set('learn_monitor', $('learn-monitor-on').checked ? '1' : '0');
    monitorCommand({ cmd: 'on', on: monitorOn() });
    renderMonitor();
  });
  $('learn-volume').addEventListener('input', () => {
    store.set('learn_volume', $('learn-volume').value);
    monitorCommand({ cmd: 'volume', volume: monitorVolume() });
  });
  $('learn-tone-on').addEventListener('change', () => {
    store.set('learn_tone_on', $('learn-tone-on').checked ? '1' : '0');
    sendTone();
    renderMonitor();
  });
  $('learn-tone-hz').addEventListener('input', () => {
    const v = parseNumberText($('learn-tone-hz').value);
    if (v === null || v < 200 || v > 1500) return; // a number being typed: "2000" passes "200" on its way, the end is settled on `change`
    store.set('learn_tone_hz', String(Math.round(v)));
    sendTone();
  });
  $('learn-tone-hz').addEventListener('change', () => {
    // out of range (200 to 1500 Hz) is clamped and shown, not kept as a typed value the tone does not have (T56.6)
    store.set('learn_tone_hz', String(settleRangedField('learn-tone-hz', 'learn-tone-note', toneSettings().hz, true)));
    sendTone();
    renderMonitor();
  });
  for (const b of document.querySelectorAll('.learn-replay')) b.addEventListener('click', () => learnReplay(Number(b.dataset.secs)));
  $('learn-word-btn').addEventListener('click', learnReplayWord);
  for (const b of document.querySelectorAll('.learn-speed-btn')) b.addEventListener('click', () => setLearnSpeed(Number(b.dataset.speed)));
  for (const b of document.querySelectorAll('.learn-farns-btn')) b.addEventListener('click', () => setLearnFarns(Number(b.dataset.farns)));
  // the automatic pace (T49.16): a switch; the plan itself runs on a timer
  $('learn-auto-on').addEventListener('change', () => {
    store.set('learn_auto', $('learn-auto-on').checked ? '1' : '0');
    sendLearn();
    renderMonitor();
  });
  setInterval(autoPaceStep, 50);
  $('learn-pause-btn').addEventListener('click', learnTogglePause);
  $('learn-live-btn').addEventListener('click', () => monitorCommand({ cmd: 'live' }));
  $('learn-loop-btn').addEventListener('click', learnToggleLoop);
  renderMonitor();
}

/** The last `secs` seconds again (the key `,` repeats the last length used). */
function learnReplay(secs) {
  if (!app.monitor) return;
  app.monitor.replaySecs = secs;
  app.monitor.replayWord = false;
  monitorCommand({ cmd: 'replay', seconds: secs }, true);
}

/** From the first letter of the newest word that the sound has reached (the live sound when it is live). */
function learnReplayWord() {
  const m = app.monitor;
  if (!m || !app.worker) return;
  const heard = m.view && m.view.heardS !== null ? Math.max(0, m.view.heardS - (m.offsetS || 0)) : null;
  app.worker.postMessage({ type: 'learnword', upto: heard });
}

/** Starts a loop with the command `cmd` and hides its text until `R`. */
function startLoopCommand(cmd) {
  if (!app.monitor) return;
  app.monitor.loopHidden = true;
  monitorCommand(cmd, true);
}

/** The loop button and the key `O`: loops the last fragment of a replay (the seconds, or from the last word), or ends the loop (to the live sound). */
function learnToggleLoop() {
  const m = app.monitor;
  if (!m) return;
  if (m.view && m.view.looping) {
    monitorCommand({ cmd: 'loopend' });
  } else if (m.replayWord) {
    // the start of the word comes from the decoder; the loop starts when it answers
    m.wantLoop = true;
    learnReplayWord();
  } else {
    startLoopCommand({ cmd: 'loop', seconds: m.replaySecs });
  }
}

function learnTogglePause() {
  monitorCommand({ cmd: 'pause' }, true);
}

/** The DX callsign of the field as the decoder gets it: `''` for a text that is no callsign, which would refuse the whole session (as the program). */
function dxCallInForce() {
  const call = $('dx-call-input').value.trim().toUpperCase();
  return validDxCall(call) ? call : '';
}

/** Says under the field of the DX callsign that its text is no callsign and is not used. */
function renderDxNote() {
  const call = $('dx-call-input').value.trim().toUpperCase();
  const bad = call !== '' && dxCallInForce() === '';
  $('dx-call-error').hidden = !bad;
  keepText($('dx-call-error'), bad ? () => t('note_bad_dx_call', call) : null);
  if (bad) $('dx-call-input').setAttribute('aria-invalid', 'true');
  else $('dx-call-input').removeAttribute('aria-invalid');
}

/** What the cards need: the work area, the exchange and the DX callsign. */
function viewConfig() {
  const dx = dxCallInForce();
  // the cards per channel: a switch (off by default) that works in the multi mode with CW only
  const perChannel = store.get('per_channel_cards', '1') === '1' && $('mode-select').value === 'multi' && !app.rtty;
  // their models are fed with CW in every mode: the label of the one signal reads the model of its channel
  const collect = !app.rtty;
  // the hidden card engine flag (T38.20 B2–B4): `?card=b` shows the automaton beside the old card; stays hidden (the automaton is frozen, PL2 decision of 2026-12-05)
  const cardFlag = new URLSearchParams(location.search).get('card') || '';
  return { workspace: app.ws, exchange: exchangeFormat(), dx_call: dx === '' ? null : dx, per_channel: perChannel, collect_channels: collect, card: cardFlag, dx_listen: store.get('dx_listen', '0') === '1' };
}

/** Whether the callers can be read now: one CW station, the neural decoder (the program's `pileup_possible`). */
function callersCanBeRead() {
  return $('mode-select').value !== 'multi' && !rttySelected() && $('decoder-select').value === 'neural';
}

/** The line under the switch of the callers: it is on in the DX area and cannot work (the program: `pileup_possible`). */
function renderDxListen() {
  const on = $('dx-listen-check').checked;
  $('dx-read-check').checked = on; // the same switch on the DX card (FUNC3.4)
  const works = callersCanBeRead();
  $('dx-listen-off').hidden = app.ws !== 'dx' || !on || works;
  $('dx-read-off').hidden = !on || works;
  if (app.sideCards) {
    if (app.ws !== 'dx' || !on || !works) app.sideCards.forgetMeasured(); // also after Stop, as the program
    app.sideCards.render();
  }
  updateWfMarkers();
}

/** Tells the running session what the cards show now (the data collected so far stays). */
function sendView() {
  if (app.sideCards) app.sideCards.setWorkspace(app.ws);
  renderRule();
  renderDxListen();
  if (app.worker && app.state === 'running') app.worker.postMessage({ type: 'view', view: viewConfig() });
  sendLearn();
  sendSap();
  sendForecast();
  sendWatch(); // the DX callsign of the card is watched too
  // with the context on, the profile of the area is the context of the session: a running one takes it at once
  void syncContext();
}

/** The profile of the work area, in the form `cw_lang::ContextProfile` has in serde. */
function profileFor() {
  if (app.ws === 'contest') return { Contest: { exchange: exchangeFormat() } };
  if (app.ws === 'dx') {
    const call = dxCallInForce();
    return { Dx: { dx_call: call === '' ? null : call } };
  }
  return 'General';
}

/** "Most signals at once" of the settings (as the program's `max_channels`). */
function maxChannelsSetting() {
  return Math.min(32, Math.max(1, Math.round(readNumber('maxch-input', 16))));
}

/** The context part of the configuration: null when "Context" is off. */
function contextConfig() {
  if (!$('context-check').checked || app.contextFailed) return null;
  const profile = profileFor();
  // "revise as it goes" (M48): the general profile only; the library refuses it with another one. With it the library takes the
  // configuration of `rolling_context` (T48.10, T48.13: the weights and the word bonus are the engine's constants, the page gives it the ragchew model
  // and the word lists); without the ragchew model (not read, or missing) the segments run with the model and weight of before.
  const rolling = rollingWanted() && profile === 'General';
  const config = { lm_weight: 0.1, call_bonus: 4.0, profile, rolling };
  if (rolling && !(app.rollingFiles && app.rollingFiles.lm === false)) config.rolling_preset = true;
  // the second opinion (T67.7): in every area; the library needs its character model (`models/lm-v1.json`), which the worker reports missing
  if (secondWanted() && app.secondFile !== false) config.second = true;
  // "wait longer, correct better" (T74.1b): on top of the two above; in the mode for many signals the library does not use it
  if (app.ws === 'ragchew' && config.rolling_preset && config.second && laterWanted()) config.later_sound = true;
  return config;
}

/**
 * The context of the RTTY receiver (T69.2): null when its switch is off. The exchange counts only when an RTTY contest is chosen
 * (`cw_engine::rtty_profile`); the weights are the library's.
 */
function rttyContextConfig() {
  if (!$('rtty-context').checked) return null;
  const entry = app.ws === 'contest' ? app.catalogue.find((c) => c.id === app.contest) : undefined;
  return { profile: entry?.mode === 'rtty' ? { Contest: { exchange: entry.exchange } } : 'General' };
}

/** What the decoding context of a session is: nothing, or its profile and whether it revises as it goes. */
function contextKey(config) {
  return config.context ? JSON.stringify([config.context.profile, config.context.rolling === true, config.context.rolling_preset === true, config.context.second === true, config.context.later_sound === true]) : '';
}

/**
 * The switch "Revise as it goes" (M48, T48.5; on by default since T48.10, kept in `context_rolling`, one value for all areas as in the program):
 * in force with the context active in the Ragchew area (the general profile); else it is greyed out and says why (as in the program).
 * An IQ file is decoded without context on this page, so it has no effect there.
 */
function rollingWanted() {
  return $('rolling-check').checked;
}

/**
 * The key of the text that says why the switch is not in force, or `null` when it is. The order they are told: an IQ file is decoded,
 * the receiver is RTTY (no other area and no switch would help), the area is a contest or DX one, the person switched the context off, the
 * context is on but cannot work (not the neural decoder).
 */
function rollingOffReason() {
  if (app.iqRun) return 'context_rolling_iq';
  if (rttySelected()) return 'context_rtty';
  if (app.ws !== 'ragchew') return 'context_rolling_general_only';
  if (!$('context-check').checked) return 'context_rolling_needs_context';
  if (app.contextFailed) return 'context_waiting';
  if ($('decoder-select').value !== 'neural') return 'context_rolling_inactive';
  return null;
}

/**
 * Whether the running session revises as it goes (what the engine was given): a session runs, the switch is on and in force. The
 * transcript dims a channel that has no "settled up to" time yet whole while this holds, and nothing when it does not, so a session
 * that ended or was interrupted never leaves text dimmed for good.
 */
function rollingInForce() {
  return app.state === 'running' && !app.iqRun && rollingOffReason() === null && rollingWanted() && app.sessionDecoder === 'neural';
}

/**
 * The texts that say which file of the "revise as it goes" configuration the page could not read (T48.10), once the context is loaded: without the
 * ragchew model the session revises with the standard one and no word bonus, without the word list it has no word bonus.
 */
function rollingMissing() {
  const files = app.rollingFiles;
  if (!files) return [];
  if (!files.lm) return [t('context_rolling_no_lm', 'models/lm-ragchew-open-v2.json')];
  if (!files.words) return [t('context_rolling_no_words', 'data/scowl-60.txt')];
  return [];
}

/** The note at the main switch: while the files are missing it stays on, with the same words as the two under it (B18). */
function syncContextNote() {
  const waits = app.contextFailed && $('context-check').checked && !$('context-check').disabled;
  $('context-note').textContent = waits ? t('context_waiting') : (app.contextNote?.() ?? '');
}

/**
 * Greys the switch out where it is not in force, with the reason under it and in its tip; while it is in force and on, a standing line
 * says what the dimming means. The reason is not shown while the session is swapped (it would blink), and the transcript is told.
 */
function syncRolling() {
  const reason = rollingOffReason();
  const disabled = reason !== null || $('context-check').disabled;
  $('rolling-check').disabled = disabled;
  const label = $('rolling-label');
  label.classList.toggle('off', disabled);
  label.title = reason !== null ? t(reason) : t('context_rolling_tip');
  // in RTTY one line under the switches says it for all of them (T67.33a; `syncSecond`)
  const note = reason !== null ? (app.swapping || reason === 'context_rtty' ? '' : t(reason)) : rollingWanted() ? [t('context_rolling_hint'), ...rollingMissing()].join('\n') : '';
  $('rolling-note').hidden = note === '';
  $('rolling-note').textContent = note;
  syncSecond();
  syncContextNote();
  if (app.transcript) app.transcript.setRollingActive(rollingInForce());
}

/** The switch "Second opinion" (T67.7; on by default, kept in `second_opinion`, one value for all areas as in the program). */
function secondWanted() {
  return $('second-check').checked;
}

/**
 * The key of the text that says why the switch is not in force, or `null` when it is. It works in every area, with and without "Revise as it
 * goes". The order: an IQ file is decoded (without context on this page), the receiver is RTTY or the classic decoder (switching the context on would
 * not help), the person switched the context off.
 */
function secondOffReason() {
  if (app.iqRun) return 'context_rolling_iq';
  if (rttySelected()) return 'context_rtty';
  if ($('decoder-select').value !== 'neural') return 'second_opinion_cw';
  if (!$('context-check').checked) return 'context_rolling_needs_context';
  if (app.contextFailed) return 'context_waiting';
  return null;
}

/**
 * Greys the switch out where it is not in force, with the reason under it and in its tip (as `syncRolling`); while it is in force and on, a standing
 * line says what waits for the second opinion and what does not, or that the character model of the second reader could not be read.
 */
function syncSecond() {
  const reason = secondOffReason();
  $('second-check').disabled = reason !== null || $('context-check').disabled;
  const label = $('second-label');
  label.classList.toggle('off', $('second-check').disabled);
  tipSecond();
  const inForce = () => (app.secondFile === false ? t('second_opinion_no_lm', 'models/lm-v1.json') : t('second_opinion_hint'));
  const note = reason !== null ? (app.swapping ? '' : t(reason)) : secondWanted() ? inForce() : '';
  $('second-note').hidden = note === '';
  $('second-note').textContent = note;
  syncLater();
  renderTnc(); // which reading N1MM gets
}

/** The switch "Wait longer, correct better" (T74.1b; off by default, kept in `later_sound`, one value for all areas as in the program). */
function laterWanted() {
  return $('later-check').checked;
}

/**
 * The key of the text that says why it is not in force, or `null` when it is: the reason of "Revise as it goes", every signal is decoded, or one of the
 * two switches that it needs is off (as in the program).
 */
function laterOffReason() {
  const reason = rollingOffReason();
  if (reason !== null) return reason;
  if ($('mode-select').value === 'multi') return 'later_sound_single';
  return rollingWanted() && secondWanted() ? null : 'later_sound_needs';
}

/** Whether the session has all that the switch needs (`contextConfig`), whatever it says itself. */
function laterCan() {
  const config = contextConfig();
  return app.ws === 'ragchew' && Boolean(config?.rolling_preset && config.second);
}

/** Greys the switch out where it is not in force, with the reason under it and in its tip; while it can work, the line under it says what it does, also while it is off: a phone has nothing to hover with. */
function syncLater() {
  const reason = laterOffReason();
  const disabled = reason !== null || $('context-check').disabled;
  $('later-check').disabled = disabled;
  const label = $('later-label');
  label.classList.toggle('off', disabled);
  label.title = t(reason ?? 'later_sound_tip');
  // in RTTY one line under the switches says it for all of them
  const note = reason !== null ? (app.swapping || reason === 'context_rtty' ? '' : t(reason)) : laterCan() ? t('later_sound_tip') : ''; // (a missing model has its line above)
  $('later-note').hidden = note === '';
  $('later-note').textContent = note;
}

/** The tip of the switch of the second opinion; one line more while this computer is too slow for it and corrections are left out (T67.45). */
function tipSecond() {
  const reason = secondOffReason();
  const behind = reason === null && app.stats?.leftOut > 0 ? `\n${t('second_opinion_behind')}` : '';
  const title = `${t(reason ?? 'second_opinion_tip')}${behind}`;
  const label = $('second-label');
  if (label.title !== title) label.title = title;
}

/**
 * A finger has no hover: a tap on an underlined letter or a sign of the transcript shows its tip (what the first reading had, T67.30) until the next
 * touch or a scroll. A letter is narrower than a finger, so the nearest one within half a finger counts.
 */
function initTouchTips(box) {
  let tip = null;
  const hide = () => {
    tip?.remove();
    tip = null;
  };
  document.addEventListener('pointerdown', hide, true);
  box.addEventListener('scroll', hide);
  box.addEventListener('pointerup', (e) => {
    if (e.pointerType === 'mouse' || !(e.target instanceof Element)) return;
    const away = (r) => Math.hypot(Math.max(r.left - e.clientX, 0, e.clientX - r.right), Math.max(r.top - e.clientY, 0, e.clientY - r.bottom));
    let best = null;
    for (const el of e.target.closest('.row')?.querySelectorAll('.txt .rev[title], .txt .gone[title]') ?? []) {
      const [d, r] = [away(el.getBoundingClientRect()), el.getBoundingClientRect()];
      if (d <= 16 && !(best?.d <= d)) best = { d, r, text: el.title };
    }
    if (!best) return;
    tip = Object.assign(document.createElement('div'), { className: 'learn-gloss touch-tip', textContent: best.text.replace(`\n${t('call_tip')}`, '') });
    tip.setAttribute('role', 'tooltip');
    document.body.append(tip);
    tip.style.left = `${Math.max(4, Math.min(best.r.left, window.innerWidth - tip.offsetWidth - 4))}px`;
    const under = best.r.bottom + 4;
    tip.style.top = `${under + tip.offsetHeight > window.innerHeight ? best.r.top - tip.offsetHeight - 4 : under}px`;
  });
}

/** The running session has another receiver (RTTY or CW, neural or classic) than the page wants now: that needs a new session. */
function sessionIsStale(config) {
  return config.decoder !== app.sessionDecoder;
}

/**
 * A running session takes the decoding context the page wants now (switch and profile of the work area) without
 * a new session: the text, the notes, the chips, the exchange and the journal stay (as in the program, where the
 * engine gets the context as a command). Waits for the language model when it has to be loaded first.
 * With `retry` the files the network did not give are asked for again, without a word; the session hears of it only when one came.
 */
async function syncContext(retry = false) {
  if (app.state !== 'running' || !app.rate || app.swapping || app.iqRun) return;
  const wanted = currentConfig(app.rate);
  if (wanted.decoder !== app.sessionDecoder || (!retry && contextKey(wanted) === app.sessionContext)) return;
  const missing = app.contextMissing;
  const seq = ++app.contextSeq;
  if (!retry) app.sessionContext = contextKey(wanted); // claimed: the same change is not sent twice
  await prepareContext(retry);
  // a newer change took over, or the session is another one now
  if (seq !== app.contextSeq || app.state !== 'running' || app.swapping) return;
  if (retry && app.contextMissing >= missing) return;
  const config = currentConfig(app.rate);
  app.sessionContext = contextKey(config);
  app.worker.postMessage({ type: 'setcontext', config });
  syncRolling(); // without "revise as it goes" the text looks as it did before the option
}

/**
 * The Context switch of a work area, as in the program: on by default, and each area keeps its own. The one
 * switch the page had before (`cw.context`) stays the choice of an area that has none of its own.
 */
function contextStored(ws) {
  const own = store.get(`context_${ws}`, null);
  return (own !== null ? own : store.get('context', '1')) === '1';
}

/** The work areas in the order of the switch and of the keys 1 to 4. */
const WORK_AREAS = ['ragchew', 'contest', 'dx', 'learn'];

function setWorkArea(ws) {
  app.ws = WORK_AREAS.includes(ws) ? ws : 'ragchew';
  // a loop of the Learn area (T49.11) has its controls only there: leaving the area ends it, as in the program
  if (app.ws !== 'learn' && app.monitor?.view?.looping) monitorCommand({ cmd: 'loopend' });
  document.body.dataset.ws = app.ws;
  if (app.ws === 'learn') app.cq?.close();
  fitCqButton();
  syncLearnControls();
  setTextSize(textSizeOf(app.ws));
  applySideWidth();
  $('context-check').checked = contextStored(app.ws);
  app.contextFailed = false; // another area may need another file: it is tried at once
  syncRolling();
  // the Radar runs in the Contest area only (2026-12-21): leaving it drops its list, so that no queue mark, points or group colour of the Contest
  // stays on the waterfall of another area (the program's `sync_radar` empties the same)
  if (!radarArea() && app.lastRadar) {
    app.lastRadar = null;
    app.radarView?.setData(null);
    app.queueView?.setData(null);
    app.sideCards?.syncMore?.(); // the steps and the previous exchanges fold while the Radar has stations (review T66.12)
    $('radar-none').hidden = false;
  }
  for (const b of document.querySelectorAll('button[data-ws]')) b.setAttribute('aria-pressed', String(b.dataset.ws === app.ws));
  syncExchangeField();
  $('contest-field').hidden = app.ws !== 'contest';
  $('area-field').hidden = app.ws === 'contest' || app.ws === 'dx'; // the general profile, as in the program
  $('decoded-text').classList.toggle('with-senders', app.ws === 'ragchew');
  renderBar();
  sendView();
  updateWfMarkers(); // the Learn area names no callsign on the waterfall (T49.19)
  if (app.transcript) renderAlertList(); // the card of the alarms is not in the Learn area
  updateWaterfallHeight();
  if (app.tutorial) renderTutorial(); // step 4 frames the paragraph of the work area on screen (T39.20)
}

/** The height of the waterfall panel in pixels: the one the person set for this area and direction, else the default. */
function updateWaterfallHeight() {
  const kept = keptWfHeight();
  document.documentElement.classList.toggle('wf-own', kept !== null);
  showWfHeight(kept ?? defaultWfHeight());
}

function defaultWfHeight() {
  if (rttySelected()) return 150;
  // the horizontal view of the Ragchew area is taller (T39.40, as the program's `horizontal_px_default`); the others keep theirs
  return $('wf-orient').value === 'horizontal'
    ? { ragchew: 170, contest: 150, dx: 190, learn: 170 }[app.ws]
    : { ragchew: 110, contest: 150, dx: 190, learn: 140 }[app.ws];
}

/**
 * RTTY without its context (T69.2) still gets the marks √ ≈ of its callsign chips from the callsign book alone (T52.4, as the program): the book is read
 * (the person's file or the bundled one), the language model and the country file are not. A book that is missing is no error.
 */
async function prepareBook() {
  try {
    const loaded = waitFor('bookLoaded');
    app.worker.postMessage({ type: 'book', scp: app.scpText || null });
    await loaded;
  } catch (err) {
    console.warn(err.message); // the chips go without marks
  }
  return null;
}

const CONTEXT_RETRY_MS = 10000; // the first try again; each next one waits twice as long
const CONTEXT_RETRY_MAX_MS = 300000;

/** Asks once more for the files of the context that the network did not give (T67.39); a session that starts asks by itself. */
function retryContext() {
  clearTimeout(app.contextRetry);
  app.contextRetry = null;
  if (app.contextMissing === 0) return;
  if (app.state === 'running' && !app.swapping && !app.iqRun && app.contextBusy === 0) void syncContext(true);
  else scheduleContextRetry();
}

function scheduleContextRetry() {
  clearTimeout(app.contextRetry);
  app.contextWait = Math.min(CONTEXT_RETRY_MAX_MS, app.contextWait * 2 || CONTEXT_RETRY_MS);
  app.contextRetry = app.contextMissing === 0 ? null : setTimeout(retryContext, app.contextWait);
  if (app.contextMissing === 0) app.contextWait = 0;
}

/** Loads the language model and the callsign data when the session needs context; `quiet`: a try again, which says nothing when it fails too. */
async function prepareContext(quiet = false) {
  app.contextBusy++;
  try {
    return await readContext(quiet);
  } finally {
    app.contextBusy--;
    scheduleContextRetry();
  }
}

async function readContext(quiet) {
  const rtty = rttySelected();
  if (rtty && app.rttyFailed) {
    app.rttyFailed = false;
    $('rtty-context').checked = store.get('rtty-context', '0') === '1';
  }
  app.contextMissing = 0; // nothing is asked for, or the answer says it
  if (rtty && !$('rtty-context').checked) return prepareBook();
  if (!rtty && ($('decoder-select').value !== 'neural' || !$('context-check').checked)) return null;
  if (!quiet) $('status-state').textContent = t('context_loading');
  try {
    const loaded = waitFor('contextLoaded');
    app.worker.postMessage({
      type: 'context',
      scp: app.scpText || null,
      rolling: !rtty && rollingWanted() && profileFor() === 'General',
      second: !rtty && secondWanted(),
    });
    const m = await loaded;
    app.contextMissing = m.lost;
    if (app.contextFailed || quiet) clearContextError();
    app.contextFailed = false;
    app.rollingFiles = m.rolling || null; // which files of the "revise as it goes" configuration were read (null: not asked for)
    app.secondFile = typeof m.second === 'boolean' ? m.second : null; // whether the character model of the second opinion was read (null: not asked for)
    syncRolling();
    if (!m.cached) {
      const book = m.book === 'file' ? 'book_file' : m.book === 'bundled' ? 'book_bundled' : 'book_none';
      app.contextNote = () => (rttySelected() ? '' : t('context_ready', m.ms, t(book))); // the context of CW does nothing there
    }
    return m;
  } catch (err) {
    // never kept as the choice of the person: the files are asked for again when the network is back and at the next start (T67.39)
    app.contextMissing = Infinity;
    if (rtty) {
      $('rtty-context').checked = false;
      app.rttyFailed = true;
    } else {
      app.contextFailed = true;
      syncRolling();
    }
    if (!quiet) {
      console.warn(err.message); // the name of the file and the reason of the browser are of no use to an operator (B17)
      app.contextError = t(rtty ? 'rtty_context_error' : 'context_error');
      showError(app.contextError);
    }
    return rtty ? prepareBook() : null; // the callsign chips keep their marks
  }
}

function updateModeFields() {
  const mode = $('mode-select').value;
  $('track-check').checked = mode === 'single';
  $('mode-field').hidden = mode === 'multi' || rttySelected();
  $('mode-multi-note').hidden = mode !== 'multi' || rttySelected();
  app.sideCards?.renderDxSign();
  $('decoded-text').classList.toggle('with-freq', mode === 'multi' && !rttySelected());
  $('decoded-text').classList.toggle('cw-lines', !rttySelected()); // the lines of a contest text (T67.45)
  syncLater(); // one station only
  app.transcript?.setHideNoise(rttySelected()); // the noise between RTTY overs is not drawn as lines of "?" (PC-4)
  syncDim();
  $('capture-field').hidden = mode !== 'single' || rttySelected();
  $('maxch-field').hidden = mode !== 'multi';
  renderBar();
  renderChannelSelect();
}

/** The settings of a session without its clock and its rate, to see whether something was chosen while it was starting. */
function settingsKey(config) {
  return JSON.stringify({ ...config, sample_rate: 0, anchor_unix_s: 0 });
}

/** Gives the running session the settings of now. `steppedHz`: how far steps of the keys or of the wheel moved the tuning: fine tuning, after which the
 * station keeps its label (T39.36). */
function sendModeChange(steppedHz = 0) {
  sendLearn(); // the pick on the card of the stations counts in the mode with several channels only
  if (app.state !== 'running' || !app.rate || app.iqRun) return; // the session of an IQ file has its own configuration
  const config = currentConfig(app.rate);
  // another receiver (RTTY or CW, neural or classic) needs another session: start it in the background
  if (sessionIsStale(config) && canSwitchReceiver()) {
    void swapSession();
    return;
  }
  // never dropped: while the receiver is replaced the worker holds the message for the new session
  app.afcSent = config.afc; // this config is the one that is posted
  app.worker.postMessage({ type: 'mode', config: { ...config, stepped_hz: steppedHz } });
  void syncContext();
}

/**
 * Switches the receiver of a running live session (W6): the old session ends and a new one starts
 * on the same audio stream; the audio of the few moments in between is not decoded, the text stays.
 */
async function swapSession() {
  if (!canSwitchReceiver() || app.state !== 'running') return false;
  if (app.wavRun) return true; // a file that plays swaps between two blocks (startWav)
  app.swapping = true;
  renderButtons();
  try {
    // only the capture node: the monitor of the Learn area keeps its input (T49.4), so the sound and its buffer go on through the swap
    if (app.node) app.source.disconnect(app.node);
    releaseNode();
    const stopped = waitFor('stopped');
    app.worker.postMessage({ type: 'stop', keepRecording: true });
    await stopped;
    await prepareContext();
    const { sourceEnd, workerEnd } = makeChannel();
    const started = waitFor('started');
    app.worker.postMessage({ type: 'start', config: newSessionConfig(app.rate), port: workerEnd }, [workerEnd]);
    await started.catch((e) => {
      throw Object.assign(new Error(t('err_start', e.message)), { custom: true });
    });
    app.node = captureNode();
    app.node.port.postMessage({ port: sourceEnd }, [sourceEnd]);
    app.source.connect(app.node);
    // the new session counts its time from here, the monitor goes on: the times of the text are the monitor's minus this (T49.4)
    if (app.monitor) {
      app.monitor.offsetS = app.monitor.view ? app.monitor.view.headS : 0;
      app.monitor.sentTime = undefined;
    }
    app.stats = { dropped: 0, streamTime: 0, busyMs: 0, audioS: 0, calls: 0, maxCallMs: 0 };
    app.swapping = false;
    renderDecoder();
    // Stop was pressed while the receiver was being replaced
    if (app.stopRequested) {
      app.stopRequested = false;
      await stop();
      return true;
    }
    // the choice may have changed again while the session was being replaced
    if (sessionIsStale(currentConfig(app.rate))) await swapSession();
    else void syncContext();
    return true;
  } catch (err) {
    app.swapping = false;
    app.stopRequested = false;
    await teardownAudio();
    // a session that was started before the failure must not stay in the worker; a recording that went on through
    // the swap ends and is saved (the worker answers the stop with recordingEnded), none is left to resume unasked
    await haltWorkerSession();
    if (app.recording) saveRecording(false);
    app.rate = 0;
    app.wpm = null;
    app.chList = [];
    updateWfMarkers();
    setState('idle');
    showError(err && err.custom ? err.message : describeStartError(err));
    return false;
  }
}

// ---------- devices ----------

async function refreshDevices() {
  const select = $('device-select');
  const keep = select.value || store.get('device', '');
  select.replaceChildren();
  const first = document.createElement('option');
  first.value = '';
  first.textContent = t('device_default');
  select.append(first);
  let n = 0;
  try {
    const devices = await navigator.mediaDevices.enumerateDevices();
    for (const d of devices) {
      if (d.kind !== 'audioinput' || d.deviceId === 'default') continue;
      n++;
      const o = document.createElement('option');
      o.value = d.deviceId;
      o.textContent = d.label || `${t('input_device')} ${n}`;
      select.append(o);
    }
  } catch {
    /* the list stays with the default entry */
  }
  if ([...select.options].some((o) => o.value === keep)) select.value = keep;
  // T39.44: with the default entry and no input device found, the Audio tab says what to connect
  $('input-hint').hidden = n > 0 || select.value !== '';
}

// ---------- start and stop ----------

function missingFeatures() {
  const missing = [];
  if (!app.wavFile && !sdrWanted()) {
    if (!window.isSecureContext) missing.push(t('err_secure'));
    if (!navigator.mediaDevices || !navigator.mediaDevices.getUserMedia) missing.push('getUserMedia');
    if (typeof AudioContext === 'undefined' || !('audioWorklet' in AudioContext.prototype)) missing.push('AudioWorklet');
  }
  if (typeof WebAssembly === 'undefined') missing.push('WebAssembly');
  if (typeof Worker === 'undefined') missing.push('Web Workers');
  return missing;
}

function describeStartError(err) {
  const name = err && err.name;
  if (name === 'NotAllowedError' || name === 'SecurityError') return t('err_denied');
  if (name === 'NotFoundError' || name === 'OverconstrainedError') {
    const sel = $('device-select');
    return t('err_no_device', sel.selectedOptions[0] ? sel.selectedOptions[0].textContent : '');
  }
  return t('err_start', (err && err.message) || String(err));
}

function checkTrackSettings(settings) {
  const on = [];
  if (settings.echoCancellation) on.push('warn_echo');
  if (settings.noiseSuppression) on.push('warn_noise');
  if (settings.autoGainControl) on.push('warn_agc');
  showWarning(on.length ? () => t('warn_processing', on.map((key) => t(key)).join(', ')) : null);
  // the number of channels is not a warning: the Audio tab says it next to the choice of the channel (T39.63)
  app.inputChannelCount = settings.channelCount || 0;
  renderChannelInfo();
}

/**
 * The note under the choice of the input channel (Audio tab): how many channels the device delivers and which one is
 * selected. Only for a device with more than one channel; the main window does not show it (T39.63).
 */
function renderChannelInfo() {
  const el = $('input-channel-info');
  const n = app.inputChannelCount || 0;
  el.hidden = n < 2;
  el.textContent = n < 2 ? '' : t('input_channels_info', n, $('input-channel').selectedOptions[0].textContent);
}

/** Connects a MessagePort between the audio source and the worker; returns the end for the source. */
function makeChannel() {
  const ch = new MessageChannel();
  return { sourceEnd: ch.port1, workerEnd: ch.port2 };
}

/**
 * The capture worklet node: it takes the channel of the input chosen on the Audio tab. The input
 * is never mixed down by the browser ('discrete', as many channels as the source has): the
 * worklet picks the channel, so "left" is the left channel and not (L+R)/2.
 */
function captureNode() {
  const channel = $('input-channel').value;
  return new AudioWorkletNode(app.ctx, 'capture-processor', {
    numberOfInputs: 1,
    numberOfOutputs: 0,
    channelCount: 2,
    channelCountMode: 'max',
    channelInterpretation: 'discrete',
    processorOptions: { blockSize: BLOCK, pool: POOL, channel },
  });
}

/** Ends the capture worklet node: its process() returns false (the browser frees it) and it is let go. */
function releaseNode() {
  const node = app.node;
  app.node = null;
  if (!node) return;
  try {
    node.port.postMessage({ stop: true });
  } catch {
    /* the port is gone with the node */
  }
  node.disconnect();
}

/** Stops whatever session the worker holds and waits for the answer (a failed start can leave one). */
async function haltWorkerSession() {
  if (!app.worker) return;
  const stopped = waitFor('stopped');
  app.worker.postMessage({ type: 'stop' });
  try {
    await stopped;
  } catch {
    /* the worker died: nothing is left to stop */
  }
}

/**
 * The browser stops the sound context without asking (a call or a lock of the screen on a phone, a sound device that went away): it is asked to go on
 * at once and whenever the page is looked at or touched again. Until it does, the level and the reception state say that no sound comes.
 */
function watchSound() {
  const { ctx } = app;
  if (!ctx) return;
  if (ctx.state === 'running') {
    app.soundStopped = null;
    return;
  }
  app.soundStopped ??= performance.now();
  if (ctx.state !== 'closed') ctx.resume().catch(() => {});
}

/** The sound card of the running capture went away (unplugged, or taken back): no sound can come any more, so the session ends and the page says why. */
async function inputGone(label) {
  await stop();
  await whenIdle();
  showError(t('err_no_device', label));
}

async function start() {
  if (app.state !== 'idle') return;
  clearError();
  showWarning(null);
  const missing = missingFeatures();
  if (missing.length) {
    showError(t('err_unsupported', missing.join(', ')));
    return;
  }
  if (app.wavFile) return startWav(app.wavFile);
  if (sdrWanted()) return startSdr();
  app.iqOffer = null; // a capture is not the file
  renderIqOffer();
  app.textKept = false; // a capture on its own starts on an empty text
  app.captureStopped = false;
  app.wavResume = null; // an ended file's bar goes with the first Start of the sound card
  $('file-progress').hidden = true;
  setState('starting');
  let active = false;
  try {
    const ready = ensureWorker();
    const channel = $('input-channel').value;
    const audio = { echoCancellation: false, noiseSuppression: false, autoGainControl: false, voiceIsolation: false, channelCount: { ideal: 2 } };
    const wanted = $('device-select').value;
    if (wanted) audio.deviceId = { exact: wanted };
    app.stream = await navigator.mediaDevices.getUserMedia({ audio });
    const track = app.stream.getAudioTracks()[0];
    checkTrackSettings(track.getSettings());
    app.inputLabel = track.label || t('device_default');
    store.set('device', wanted);
    refreshDevices();
    try {
      app.ctx = new AudioContext({ sampleRate: WANTED_RATE, latencyHint: 'interactive' });
    } catch {
      app.ctx = new AudioContext({ latencyHint: 'interactive' });
    }
    if (!ALLOWED_RATES.includes(app.ctx.sampleRate)) throw Object.assign(new Error(t('err_rate', app.ctx.sampleRate)), { custom: true });
    app.rate = app.ctx.sampleRate;
    await app.ctx.resume();
    await app.ctx.audioWorklet.addModule('capture-processor.js');
    await ready.catch((e) => {
      throw Object.assign(new Error(t('err_load', e.message)), { custom: true });
    });
    const monitorNode = await makeMonitor(channel); // loaded before the capture starts: both start in the same moment, so that their clocks agree
    await prepareContext();
    const { sourceEnd, workerEnd } = makeChannel();
    const started = waitFor('started');
    app.worker.postMessage({ type: 'start', config: newSessionConfig(app.ctx.sampleRate), port: workerEnd }, [workerEnd]);
    await started.catch((e) => {
      throw Object.assign(new Error(t('err_start', e.message)), { custom: true });
    });
    active = true;
    app.node = captureNode();
    app.node.port.postMessage({ port: sourceEnd }, [sourceEnd]);
    app.source = app.ctx.createMediaStreamSource(app.stream);
    app.source.connect(app.node);
    attachMonitor(monitorNode);
    app.stats = { dropped: 0, streamTime: 0, busyMs: 0, audioS: 0, calls: 0, maxCallMs: 0 };
    setState('running');
    app.ctx.onstatechange = watchSound;
    watchSound();
    if (track.readyState === 'ended') void inputGone(app.inputLabel);
    else track.onended = () => track === app.stream?.getAudioTracks()[0] && void inputGone(app.inputLabel);
  } catch (err) {
    await teardownAudio();
    if (active) await finishSession();
    else {
      app.rate = 0;
      setState('idle');
    }
    showError(err && err.custom ? err.message : describeStartError(err));
  }
}

function playbackTime(seconds) {
  const whole = Math.floor(seconds);
  return `${Math.floor(whole / 60)}:${String(whole % 60).padStart(2, '0')}`;
}

function renderWavProgress(frames, total, rate) {
  app.wavSeconds = frames / rate; // the time of the status bar while a file plays: the place in the file, whatever the receiver does
  $('file-progress').hidden = false;
  $('wav-progress').max = total;
  if (!app.wavScrub) $('wav-progress').value = frames;
  $('wav-progress').step = Math.max(1, Math.round(rate / 10)); // a drag moves by a tenth of a second
  $('wav-time').textContent = `${playbackTime(frames / rate)} / ${playbackTime(total / rate)}`;
  renderFileBar();
}

/** True when a file waits for Start (stopped half way, not at its end): Start goes on from its place. */
function fileWaits() {
  return app.state === 'idle' && !!app.wavResume && !app.wavResume.ended;
}

/** The place of the file as the bar shows it: of the run that plays, else of the file that was played last. */
function filePlace() {
  const run = app.wavRun;
  if (run && !app.sdrRun) return { frame: run.frame, total: run.total, rate: run.rate };
  const r = app.wavResume;
  return r ? { frame: r.frame, total: r.total, rate: r.rate } : null;
}

/**
 * The buttons of the file bar (T55.6): Pause or Resume and the 10 s jumps while a file plays, the jumps and the slider also while a
 * file that was stopped or has ended waits (a jump there moves the place Start goes on from). Nothing is changed while a session is
 * being started or stopped.
 */
function renderFileBar() {
  const run = app.wavRun && !app.sdrRun ? app.wavRun : null;
  const waiting = !run && app.wavResume && app.state === 'idle';
  const seekable = Boolean((run && app.state === 'running') || waiting);
  const label = t(run?.paused ? 'file_resume' : 'file_pause');
  if ($('wav-pause-btn').textContent !== label) $('wav-pause-btn').textContent = label;
  $('wav-pause-btn').disabled = !(run && app.state === 'running' && !app.swapping);
  $('wav-pause-btn').title = t('file_pause_tip');
  for (const id of ['wav-back-btn', 'wav-fwd-btn', 'wav-progress']) $(id).disabled = !seekable;
  // a file that waits can be put away (Start is the sound card again); while it plays, Stop comes first
  $('wav-close-btn').hidden = !waiting;
}

/** Moves the file to `frame` (a place in it): the playing session starts again there, a waiting file goes on from there at Start. */
function seekFile(frame) {
  const place = filePlace();
  if (!place) return;
  const to = Math.max(0, Math.min(place.total, Math.round(frame)));
  const run = app.wavRun && !app.sdrRun ? app.wavRun : null;
  if (run) {
    if (app.state !== 'running') return;
    run.seek = to;
    run.wake?.();
  } else if (app.wavResume && app.state === 'idle') {
    const r = app.wavResume;
    r.frame = to;
    r.ended = to >= r.total;
    app.wavFile = r.ended ? null : r.file; // a file put at its end is done: Start is the sound card
  } else {
    return;
  }
  app.wf?.backLive(); // a jump in the file is another place in time: the live picture comes back (FUNC8.5)
  renderWavProgress(to, place.total, place.rate);
  renderStatus();
  renderButtons(); // the tip of Start names the new place
}

/** The jump of the buttons and the arrow keys, seconds (the slider has them too). */
const FILE_JUMP_S = 10;

function jumpFile(seconds) {
  const place = filePlace();
  if (place) seekFile(place.frame + seconds * place.rate);
}

/** Pause or resume the file that plays. */
function togglePause() {
  const run = app.wavRun;
  if (!run || app.sdrRun || app.state !== 'running') return;
  run.paused = !run.paused;
  run.wake?.();
  renderFileBar();
  renderStatus();
}

/** Puts away the file that waits (stopped half way or ended): its bar goes, Start is the sound card again. */
function closeFile() {
  if (app.state !== 'idle') return;
  app.wavFile = null;
  app.wavResume = null;
  app.wavSeconds = null;
  $('file-progress').hidden = true;
  renderFileBar();
  renderButtons();
}

function renderRecordButton() {
  const rec = app.recording;
  const button = $('record-btn');
  button.hidden = app.wavFile !== null;
  button.disabled = app.state !== 'running' || !app.stream || app.swapping || Boolean(rec?.stopping);
  button.classList.toggle('recording', Boolean(rec));
  const label = t(rec ? 'save_recording' : 'record_audio');
  if ($('record-label').textContent !== label) $('record-label').textContent = label;
  const time = rec ? ` (${playbackTime(rec.bytes / 2 / rec.rate)})` : '';
  if ($('record-time').textContent !== time) $('record-time').textContent = time;
}

function toggleRecording() {
  if (app.state !== 'running' || !app.stream) return;
  if (app.recording) {
    app.recording.stopping = true;
    app.worker.postMessage({ type: 'record', enabled: false });
  } else {
    app.recording = { bytes: 0, chunks: [], rate: app.rate, stopping: false };
    app.worker.postMessage({ type: 'record', enabled: true });
  }
  renderRecordButton();
}

function saveRecording(full) {
  const { bytes, chunks, rate } = app.recording;
  app.recording = null;
  renderRecordButton();
  if (!bytes) return;
  const stamp = new Date().toISOString().slice(0, 19).replaceAll(':', '');
  downloadBlob(makeWav(chunks, bytes, rate), `receiver-${stamp}.wav`);
  if (full) showWarning(() => t('recording_limit'));
}

/** Opens the file that was chosen; the files chosen with it that are not opened (one file plays at a time) are said (T55.5). */
async function openChosen(chosen, files) {
  await openWavFile(chosen.file, chosen.xattr);
  const skipped = skippedFiles(files, chosen);
  if (skipped > 0) showWarning(() => t('files_extra', skipped));
}

/** The place of the file bar: the buttons, the slider (a drag or the arrow keys is a jump) and the way to put the file away. */
function initFileBar() {
  $('wav-pause-btn').addEventListener('click', togglePause);
  $('wav-back-btn').addEventListener('click', () => jumpFile(-FILE_JUMP_S));
  $('wav-fwd-btn').addEventListener('click', () => jumpFile(FILE_JUMP_S));
  $('wav-close-btn').addEventListener('click', closeFile);
  const slider = $('wav-progress');
  // while it is dragged the time says where the jump goes; the jump is made when it is let go
  slider.addEventListener('input', () => {
    const place = filePlace();
    if (!place) return;
    app.wavScrub = true;
    $('wav-time').textContent = `${playbackTime(Number(slider.value) / place.rate)} / ${playbackTime(place.total / place.rate)}`;
  });
  slider.addEventListener('change', () => {
    app.wavScrub = false;
    seekFile(Number(slider.value));
  });
  // the arrows of a slider of frames would move it by a frame: they jump by ten seconds (Home and End go to the ends)
  slider.addEventListener('keydown', (e) => {
    if (e.ctrlKey || e.altKey || e.metaKey) return;
    const place = filePlace();
    if (!place) return;
    const to = { ArrowLeft: place.frame - FILE_JUMP_S * place.rate, ArrowDown: place.frame - FILE_JUMP_S * place.rate, ArrowRight: place.frame + FILE_JUMP_S * place.rate, ArrowUp: place.frame + FILE_JUMP_S * place.rate, Home: 0, End: place.total }[e.key];
    if (to === undefined) return;
    e.preventDefault();
    seekFile(to);
  });
}

/**
 * Plays a file (the Open WAV buttons, a file dropped on the page). The file is read and checked first: a bad file leaves
 * what is running as it is and says why (as the program does). Then, when stopped, it plays at once; over a file that plays it
 * replaces that file (the old one ends first); over a running sound-card capture the capture stops and the file plays, the text,
 * the chips and the exchange stay, and a line in the transcript says where the file starts (the program does the same).
 */
export async function openWavFile(file, xattrFile = null, how = 'auto') {
  if (!file) return;
  // every attempt starts without the offer of the file before: it comes back only for the file that is opened now
  app.wf?.backLive(); // a file that is opened shows the live picture (FUNC8.5)
  app.iqOffer = null;
  renderIqOffer();
  // an IQ recording is not played: it opens in its own panel (T43.2); a file the IQ reader does not take goes on as audio.
  // `how` is what the person asked for: 'iq' ("Open as IQ": a two-channel file opens in the panel whatever its marks) or 'audio'
  // ("Open as audio": the left channel plays as sound; the file is not looked at, it is one the IQ reader took)
  const probe = how === 'audio' ? { kind: 'audio', iq_offer: true } : await probeIq(file, xattrFile, how === 'iq');
  if (probe.kind === 'iq') {
    await openIq(file, probe.info, xattrFile, how === 'iq');
    return;
  }
  if (probe.kind === 'refused') {
    showError(`${file.name}: ${refusalText(probe.refusal, t)}`);
    return;
  }
  if (probe.kind === 'header_too_long') {
    showError(t('iq_header_long', file.name));
    return;
  }
  let wav;
  try {
    wav = await openWav(file, $('input-channel').value);
    if (!ALLOWED_RATES.includes(wav.rate)) throw Object.assign(new Error(t('wav_rate', wav.rate)), { custom: true });
  } catch (err) {
    // the reason is the one the first bytes give (the same words as the program's), the reader's own text only in brackets
    showError(t('wav_failed', file.name, err.custom ? err.message : wavReason(probe.problem, err.message, t)));
    // a two-channel file that does not play as audio can still be opened as IQ (unless an IQ file is open: its panel is the way back)
    if (probe.iq_offer && !app.iq) {
      app.iqOffer = { file, xattr: xattrFile };
      renderIqOffer();
    }
    return;
  }
  closeIq(); // a file that plays replaces the IQ recording that was open
  await whenSettled(); // a file dropped while a session starts or ends waits for its turn: it is not lost
  // over a capture, or over a file that itself started over a capture (also when it has ended), the text stays and the cards
  // start fresh
  const keepText = (app.state === 'running' && !app.wavRun) || app.textKept;
  app.textKept = keepText;
  if (app.state === 'running' && !app.wavRun) app.captureStopped = true; // the file stops the capture; the status says so when the file ends
  // (again when another file, opened a moment before, has started meanwhile: the last one opened plays)
  for (let i = 0; i < 5 && app.state !== 'idle'; i++) {
    await stop();
    if (app.state === 'stopping' || app.swapping) await whenIdle();
    await whenSettled();
  }
  if (app.state !== 'idle') {
    showError(t('iq_busy', file.name)); // as for an IQ file: said instead of nothing
    return;
  }
  // a line in the text says where the file starts (the program has the same; it is written when the session begins)
  if (keepText) {
    app.fileDivider = file.name;
    app.sideCards.reset();
    updateWfMarkers(); // the triangles of the earlier session go with its card
  }
  app.wavFile = file;
  app.wavResume = null; // the file that was stopped half way is not waited for any more
  app.wavLoaded = { file, wav };
  // a two-channel file plays as its left channel and may be an IQ recording: the status bar offers "Open as IQ"
  app.iqOffer = probe.iq_offer ? { file, xattr: xattrFile } : null;
  renderIqOffer();
  // after "Open as audio" the keyboard goes on to Start (the button that was clicked is gone with the panel)
  app.focusRun = how === 'audio';
  await start();
}

// ---------- an open IQ recording (T43.2) ----------

/**
 * What the wasm says about the file by its header: `{kind: 'iq', info}`, `{kind: 'refused', refusal}`, `{kind: 'header_too_long'}`
 * or `{kind: 'audio'}`. Only the start of the file is read (`File.slice`), never the whole file; a `.xattr` dump is given as its
 * first bytes and the wasm decides whether it is used (the program's rule). Without the wasm (not loaded, a worker that failed, an
 * answer that is an error) the file is taken for audio and the WAV reader says what is wrong with it.
 */
async function probeIq(file, xattrFile, asIq = false) {
  try {
    await ensureWorker();
    const header = await file.slice(0, HEADER_PROBE_BYTES).arrayBuffer();
    const xattr = xattrFile ? await readXattrBytes(xattrFile) : null;
    const answer = waitFor('iqprobe');
    app.worker.postMessage({ type: 'iqprobe', header, size: file.size, name: file.name, xattr, asIq }, [header]);
    return JSON.parse((await answer).json);
  } catch {
    return { kind: 'audio' };
  }
}

/** Opens an IQ recording: a running source stops, the panel takes the place of the waterfall. */
async function openIq(file, info, xattrFile = null, focusCenter = false) {
  if (app.state === 'running') {
    await stop();
    await whenIdle();
  }
  if (app.state !== 'idle') {
    showError(t('iq_busy', file.name)); // the earlier source did not stop in time: say so instead of nothing
    return;
  }
  clearError();
  // an audio file that waited for Start is not the source any more
  app.wavFile = null;
  app.wavResume = null;
  // the frequency typed before the file went to audio and back is still there
  const typed = app.iqTyped && app.iqTyped.file === file && info.center_hz === null ? app.iqTyped.text : '';
  app.iqTyped = null;
  app.iq = { file, xattr: xattrFile, info, centerText: typed };
  app.iqOffer = null;
  renderIqOffer();
  // the data of the file start put away (they covered the picture); open when the file does not say its centre frequency, because the
  // field to type it is there (as the program)
  $('wide-info-btn').setAttribute('aria-expanded', info.center_hz === null ? 'true' : 'false');
  $('file-progress').hidden = true; // the progress of the file that played is not the panel's
  $('iq-center-input').value = typed;
  renderIq();
  renderStatus(); // the status bar names the file
  void startWide(app.iq);
  // after "Open as IQ" the field of the frequency is what is next (when the file does not say it)
  if (focusCenter && info.center_hz === null) $('iq-center-input').focus();
}

/** Shows or hides "Open as IQ" in the status bar. */
function renderIqOffer() {
  const was = !$('status-iq-offer').hidden;
  $('status-iq-offer').hidden = !app.iqOffer;
  // a screen reader is told once when the offer appears (the button is far from where the focus is)
  if (app.iqOffer && !was) noteStatus(t('iq_offer_note'));
}

/** "Open as IQ": the file that plays as audio opens in the IQ panel, whatever its marks. */
async function openOfferedAsIq() {
  const offer = app.iqOffer;
  if (!offer) return;
  await openWavFile(offer.file, offer.xattr, 'iq');
}

/** "Open as audio": the open IQ recording plays as sound, its left channel, as a plain WAV file does. */
async function openIqAsAudio() {
  const open = app.iq;
  if (!open) return;
  // what was typed for the frequency waits for the way back to IQ
  app.iqTyped = open.centerText.trim() ? { file: open.file, text: open.centerText } : null;
  await openWavFile(open.file, open.xattr, 'audio');
}

/** The wide-band view of the open IQ file (T43.3d): its canvas, the buttons of its bar and the way the worker is reached. */
function initWide() {
  if (app.wide) return;
  app.wide = new WidePanel($('wide-canvas'), {
    post: (m, transfer) => app.worker && app.worker.postMessage(m, transfer || []),
    t: (key, ...args) => t(key, ...args),
    loc: (text) => loc(text),
    colors: themeColors,
    style: () => styleOf(wfLookId(), wfFade()),
    range: () => Number($('contrast-range').value),
    auto: () => $('wf-auto').checked,
    horizontal: wfHorizontal,
    onSelect: onWideSelect,
    onPickTrack: pickListen,
    selectLocked: () => !!app.iqRun && !iqRunDone(app.iqRun),
    brightness: () => Number($('wf-brightness').value) / 100,
    bloom: () => store.get('wfbloom', '0') === '1',
    // the file is a piece of a large one: the canvas says so even when the data of the file are put away
    fragmentNote: () => (app.iq && app.iq.info.fragment ? `${t('iq_duration')}: ${t('iq_length_page', app.iq.info.duration_text, app.iq.info.fragment.duration_text)}` : ''),
    readout: (text) => {
      const el = $('wide-readout');
      if (el.textContent !== text) el.textContent = text;
    },
  });
  const w = app.wide;
  // the plane (mean or peaks): the buttons of the bar and the row of the settings of the waterfall are one choice
  for (const b of document.querySelectorAll('#wide-plane button, #wf-plane button')) {
    b.addEventListener('click', () => setWidePlane(Number(b.dataset.plane)));
  }
  const act = (id, a) => $(id).addEventListener('click', () => w.act(a));
  act('wide-zt-in', { kind: 'zoom_time', arg: 1 / 1.5 });
  act('wide-zt-out', { kind: 'zoom_time', arg: 1.5 });
  act('wide-zf-in', { kind: 'zoom_freq', arg: 1 / 1.5 });
  act('wide-zf-out', { kind: 'zoom_freq', arg: 1.5 });
  act('wide-whole', { kind: 'whole' });
  act('wide-to-cursor', { kind: 'to_cursor' });
  // following the marker (T43.8): on from the start; a move or a zoom of the view turns it off, "To cursor" on again
  $('wide-follow').checked = FOLLOW_AVAILABLE;
  $('wide-follow').disabled = !FOLLOW_AVAILABLE;
  $('wide-follow').addEventListener('change', () => {
    w.follow = FOLLOW_AVAILABLE && $('wide-follow').checked;
    if (w.follow) void w.act({ kind: 'to_cursor' });
  });
  $('iq-run-decode').addEventListener('click', () => void startIqRun());
  $('iq-run-stop').addEventListener('click', () => void stop());
  $('iq-run-play').addEventListener('click', toggleIqPlay);
  $('iq-run-from-cursor').addEventListener('click', playIqFromCursor);
  $('iq-run-band-clear').addEventListener('click', () => {
    if (app.wide) app.wide.setSelection(null);
    onWideSelect(null);
  });
  for (const id of ['iq-run-from', 'iq-run-to']) {
    $(id).addEventListener('input', () => {
      const times = readRunTimes();
      app.iqRunNote = null;
      // the rectangle in the picture follows what is typed (the band stays)
      if (times && app.wide && app.wide.sel) {
        const sel = { ...app.wide.sel };
        if (Number.isFinite(times.from)) sel.t0 = times.from;
        if (Number.isFinite(times.to)) sel.t1 = times.to;
        app.wide.setSelection(sel);
      }
      renderIqRun();
    });
    $(id).addEventListener('keydown', (e) => {
      if (e.key === 'Enter') void startIqRun();
    });
  }
  $('iq-listen-off').addEventListener('click', () => stopListen());
  $('iq-listen-mute').addEventListener('click', () => {
    const l = app.listen;
    if (!l) return;
    l.muted = !l.muted;
    if (l.gain) l.gain.gain.value = listenVolume();
    renderListen();
  });
  $('iq-listen-vol').addEventListener('input', () => {
    if (app.listen && app.listen.gain) app.listen.gain.gain.value = listenVolume();
    renderListen();
  });
  for (const id of ['iq-listen-pitch', 'iq-listen-width']) {
    $(id).addEventListener('change', () => {
      const l = app.listen;
      if (!l) return;
      const widthBefore = l.width;
      l.width = Math.min(1000, Math.max(200, Number($('iq-listen-width').value) || 400));
      const typed = Number($('iq-listen-pitch').value) || 600;
      const lowest = Math.max(300, l.width / 2 + 150);
      l.pitch = Math.min(1500, Math.max(lowest, typed));
      // a wider filter needs a higher tone: the tone is raised and the person is told, not silently (as the program)
      l.pitchRaised = l.width !== widthBefore && typed < lowest ? l.pitch : null;
      $('iq-listen-width').value = String(l.width);
      $('iq-listen-pitch').value = String(l.pitch);
      $('iq-listen-pitch').min = String(lowest);
      $('iq-listen-pitch').title = `${lowest}\u2013${1500} Hz`;
      if (l.active) retuneListen();
      renderListen();
    });
  }
  $('iq-run-speed').addEventListener('change', () => {
    const run = app.iqRun;
    if (run) {
      run.speed = Number($('iq-run-speed').value) || 1;
      postIqPlay(run.speed);
    }
  });
  $('wide-cancel').addEventListener('click', () => {
    w.cancelBuild();
    renderWideBar();
  });
  $('wide-info-btn').addEventListener('click', () => {
    const open = $('iq-panel').hidden;
    $('iq-panel').hidden = !open;
    syncPanelClasses();
    $('wide-info-btn').setAttribute('aria-expanded', open ? 'true' : 'false');
  });
  setInterval(renderWideBar, 250);
}

/** The plane of the wide-band view (0 mean, 1 peaks), shown on the bar and on the row of the settings of the waterfall. */
function setWidePlane(plane) {
  if (app.wide) app.wide.setPlane(plane);
  for (const b of document.querySelectorAll('#wide-plane button, #wf-plane button, #wfp-wf-plane button')) b.setAttribute('aria-pressed', String(Number(b.dataset.plane) === plane));
}

const IQ_LOCKED_SETTINGS = ['wf-span', 'wf-speed', 'wf-fade', 'wf-edge', 'wf-letters']; // the settings of the audio waterfall (the program's `wf_row_for_audio`; the glow is common)

/** What an open IQ file takes away: only the many-signals mode, and the settings of the audio waterfall are inactive with the reason, not hidden. */
function syncIqLocks(on) {
  for (const id of IQ_LOCKED_SETTINGS) {
    const el = $(id);
    if (!el) continue;
    if (on) {
      if (el.dataset.iqTitle === undefined) el.dataset.iqTitle = el.title;
      el.disabled = true;
      el.title = t('wide_na_iq');
    } else if (el.dataset.iqTitle !== undefined) {
      el.disabled = false;
      el.title = el.dataset.iqTitle;
      delete el.dataset.iqTitle;
    }
  }
  // the scrolling is a setting of the audio waterfall (a group of buttons), and so is the look of ridges (made for a few hundred rows,
  // not for the thousands of a file): inactive with the reason, as in the program
  for (const b of document.querySelectorAll('#wf-scroll button, #wfp-wf-scroll button')) {
    if (on) {
      if (b.dataset.iqTitle === undefined) b.dataset.iqTitle = b.title;
      b.disabled = true;
      b.title = t('wide_na_iq');
    } else if (b.dataset.iqTitle !== undefined) {
      b.disabled = false;
      b.title = b.dataset.iqTitle;
      delete b.dataset.iqTitle;
    }
  }
  for (const sel of document.querySelectorAll('#wf-look, #wfp-wf-look')) {
    const ridge = sel.querySelector('option[value="ridges"]');
    if (!ridge) continue;
    ridge.disabled = on;
    ridge.title = on ? t('wide_na_iq') : '';
  }
  // the choice of the plane belongs to the IQ view: inactive without a file, with the reason
  for (const el of document.querySelectorAll('#wf-plane button, #wfp-wf-plane button')) {
    el.disabled = !on;
    el.title = on ? '' : t('wide_only_iq');
  }
  // the label of the inactive group is dimmed with its buttons (the program does the same)
  for (const g of document.querySelectorAll('#wf-plane, #wfp-wf-plane')) g.previousElementSibling?.classList.toggle('dimmed', !on);
  const many = $('mode-many-btn');
  for (const b of [$('mode-one-btn'), $('mode-rtty-btn')]) {
    if (on) {
      b.disabled = true;
      b.dataset.iqLocked = '1';
      b.title = t('wide_mode_iq', many.textContent);
    } else if (b.dataset.iqLocked !== undefined) {
      b.disabled = false;
      b.title = '';
      delete b.dataset.iqLocked;
    }
  }
}

/**
 * An IQ file is read in the "All" view for real (the table, the cards, the footer), not only on the button: what was chosen before
 * (the view and the RTTY receiver) comes back when the file closes or a live source takes the window. Nothing is stored, and the area and
 * its profile are not touched (the program does the same, `iq_mode_sync`).
 */
function syncIqMode(on) {
  const select = $('mode-select');
  if (on && !app.modeBeforeIq) {
    app.modeBeforeIq = { mode: select.value, rtty: app.rtty };
    app.rtty = false;
    select.value = 'multi';
  } else if (!on && app.modeBeforeIq) {
    const before = app.modeBeforeIq;
    app.modeBeforeIq = null;
    app.rtty = before.rtty;
    select.value = before.mode;
  } else {
    return;
  }
  updateModeFields();
  renderDecoder();
  renderTnc();
}

/** Starts the index of the open IQ file in the worker: the file, or its first 256 MiB. */
async function startWide(open) {
  initWide();
  try {
    await ensureWorker();
    const bytes = await open.file.slice(0, WIDE_FRAGMENT_BYTES).arrayBuffer();
    const xattr = open.xattr ? (await readXattrBytes(open.xattr)).buffer : null;
    if (app.iq !== open) return; // closed meanwhile
    app.wide.open(bytes, open.file.name, xattr, iqCenterHz());
  } catch (err) {
    showError(t('wide_failed', String(err && err.message ? err.message : err)));
  }
}

/** The cancel button shows while the index is built; the checkbox of the follow mode mirrors the view. */
function renderWideBar() {
  const w = app.wide;
  if (!w) return;
  $('wide-cancel').hidden = w.state !== 'building';
  renderIqRun();
  $('wide-follow').checked = w.follow;
  // a file whose view cannot be made (a rate the index does not take): the data of the file fill the place, as in the program
  if (w.state === 'failed' && app.iq && app.state === 'idle' && $('iq-panel').hidden) {
    $('wide-info-btn').setAttribute('aria-expanded', 'true');
    $('iq-panel').hidden = false;
    syncPanelClasses();
  }
  // what the picture looks like (the look, the contrast, Auto, the brightness, the night, the direction, the glow): when it changed, the
  // canvas is painted again (the colours are made from the codes in the page), and the picture asked for again when the layout changed
  const horizontal = wfHorizontal();
  const look = [wfLookId(), $('contrast-range').value, $('wf-auto').checked, $('wf-brightness').value, themeColors().night, store.get('wfbloom', '0')].join('|');
  if (w.lookSig !== look || w.horizSig !== horizontal) {
    const layout = w.horizSig !== undefined && w.horizSig !== horizontal;
    w.lookSig = look;
    w.horizSig = horizontal;
    if (layout) w.requestView();
    else w.requestDraw();
  }
}

// ---------- the decoding of an IQ file (T43.5) ----------
// The worker scans the chosen stretch for tracks and decodes them (`WebIqJob`), then plays the text in the order of the file's time through a
// session of its own, as the program does (`iqrun.rs`): the same job, the same plan. Differences of the page: the file is the fragment of
// at most 256 MiB that the index holds (docs/web.md), and the job runs in the worker, in slices, with one thread.

const IQ_RUN_RATE = 48000; // the rate the session's configuration names: the session has no audio of its own, the rate is only a label

/** Seconds from "90", "1:30", "1:02:03" or "1:30,5" (a comma or a point); NaN for an empty text; null for a text that is not a time. */
function parseRunTime(text) {
  const raw = text.trim().replace(',', '.');
  if (raw === '') return Number.NaN;
  const parts = raw.split(':');
  if (parts.length > 3 || parts.some((x) => !/^\d+(\.\d+)?$/.test(x))) return null;
  return parts.reduce((acc, x) => acc * 60 + Number(x), 0);
}

/** `m:ss` or `h:mm:ss` of seconds (down to the second). */
function runTimeText(sec) {
  const s = Math.max(0, Math.round(sec));
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  const ss = String(s % 60).padStart(2, '0');
  return h > 0 ? `${h}:${String(m).padStart(2, '0')}:${ss}` : `${m}:${ss}`;
}

/** The stretch the fields name: `{from, to}` (NaN = unlimited) or null, with the fields marked when they are wrong. */
function readRunTimes() {
  const from = parseRunTime($('iq-run-from').value);
  const to = parseRunTime($('iq-run-to').value);
  const bad = from === null || to === null || (Number.isFinite(from) && Number.isFinite(to) && to <= from);
  $('iq-run-from').setAttribute('aria-invalid', String(from === null || bad));
  $('iq-run-to').setAttribute('aria-invalid', String(to === null || bad));
  return bad ? null : { from, to };
}

/** The choice made with Shift-drag in the picture: the fields get its stretch, the band is kept for the job. */
function onWideSelect(sel) {
  app.iqBand = sel ? { lo: sel.f0, hi: sel.f1 } : null;
  $('iq-run-from').value = sel ? runTimeText(sel.t0) : '';
  $('iq-run-to').value = sel ? runTimeText(Math.ceil(sel.t1)) : '';
  readRunTimes();
  renderIqRun();
}


/** Starts the decoding of the chosen stretch (the button "Decode selection"). */
async function startIqRun() {
  if (!app.iq || !app.wide || app.wide.state !== 'ready') return;
  // a run that is done can be followed by another one without Stop: the session of the first one ends here
  if (app.iqRun && iqRunDone(app.iqRun)) await stopIqRun();
  if (app.state !== 'idle') return;
  const times = readRunTimes();
  if (!times) {
    app.iqRunNote = () => t('iq_run_bad_time');
    renderIqRun();
    return;
  }
  clearError();
  showWarning(null);
  app.iqRunNote = null;
  app.inputChannelCount = 0;
  renderChannelInfo();
  setState('starting');
  const band = app.iqBand;
  // the playback starts with the button, as in the program
  const run = { state: null, pos: null, playing: false, speed: Number($('iq-run-speed').value) || 1, error: '' };
  app.iqRun = run;
  app.wide.setTracks([]);
  try {
    await ensureWorker();
    const base = newSessionConfig(IQ_RUN_RATE);
    // many-signals CW with the neural model, as the file view's mode says; no context in this edition (decision 7 of M43: the page
    // decodes an IQ file without it, the program as its setting says); the lines of the text carry the UTC of the file when it says it
    const start = app.iq.info.start_unix;
    const hasStart = typeof start === 'number' && Number.isFinite(start);
    app.anchorMs = hasStart ? start * 1000 : Date.now();
    app.clockPoints = [];
    const config = { ...base, decoder: 'neural', mode: 'multi', max_channels: maxChannelsSetting(), afc: false, tnc: false, per_channel: true, collect_channels: true, context: null, anchor_unix_s: hasStart ? start : null };
    app.wide.setSelection(app.wide.sel);
    app.iqText = { file: app.iq, hz: iqCenterHz() ?? 0 };
    const started = waitFor('started');
    app.worker.postMessage({
      type: 'iqrunstart',
      config,
      from: times.from,
      to: times.to,
      bandLo: band ? band.lo : Number.NaN,
      bandHi: band ? band.hi : Number.NaN,
      center: iqCenterHz() ?? Number.NaN,
      at: Number.isFinite(app.wide.cursor) && app.wide.cursor > (Number.isFinite(times.from) ? times.from : 0) ? app.wide.cursor : Number.NaN,
      playing: false,
    });
    await started;
    app.inputLabel = app.iq.info.name;
    app.rate = IQ_RUN_RATE;
    app.stats = { dropped: 0, streamTime: 0, busyMs: 0, audioS: 0, calls: 0, maxCallMs: 0 };
    setState('running');
    postIqPlay(run.speed);
  } catch (err) {
    showError(t('err_start', err.message));
    app.iqRun = null;
    app.rate = 0;
    setState('idle');
  }
}

/** The run has finished (all decoded, or failed): the playback can go on and another run can be started. */
function iqRunDone(run) {
  return !!run && (!!run.error || (!!run.state && (run.state.phase === 'done' || run.state.phase === 'failed')));
}

function postIqPlay(speed) {
  if (app.worker && app.iqRun) app.worker.postMessage({ type: 'iqrunplay', on: app.iqRun.playing, speed });
}

/** Ends the run: the worker stops the job and finishes the session; the picture and the text stay. */
async function stopIqRun() {
  const run = app.iqRun;
  if (!run) return;
  const phase = run.state ? run.state.phase : 'scan';
  const n = run.state ? run.state.decoding : 0;
  const decoded = run.state ? run.state.decoded ?? 0 : 0;
  const failed = Boolean(run.error) || phase === 'failed';
  const error = run.error || run.state?.error;
  // the note stays after the run and follows the language: what it says is that of now, its words are made when it is drawn
  app.iqRunNote = () => (failed ? t('iq_run_failed', error) : phase === 'done' ? t('iq_run_done', loc(String(n))) : t('iq_run_aborted', loc(String(decoded)), loc(String(n))));
  // stopped early: the fields and the frame say what was decoded (up to the time the events were final)
  if (!iqRunDone(run) && run.state && run.state.phase === 'decode' && Number.isFinite(run.state.frontier_s)) {
    const from = parseRunTime($('iq-run-from').value);
    const end = Math.ceil(run.state.frontier_s);
    if (end > (Number.isFinite(from) ? from : 0)) {
      $('iq-run-to').value = runTimeText(end);
      if (app.wide && app.wide.sel) app.wide.setSelection({ ...app.wide.sel, t1: Math.min(app.wide.sel.t1, end) });
    }
  }
  stopListen();
  run.stopping = true;
  const stopped = waitFor('stopped');
  app.worker.postMessage({ type: 'iqrunstop' });
  try {
    await stopped;
  } catch (err) {
    showError(t('err_worker', err.message));
  }
  app.iqRun = null;
  applyIqCenter(); // one that was typed while the run was ending
  app.rate = 0;
  app.wpm = null;
  app.chList = [];
  updateWfMarkers();
  app.level = -120;
  setState('idle');
}

/** The play button: pause, play, or play again from the start when the plan was played to its end. */
function toggleIqPlay() {
  const run = app.iqRun;
  if (!run || !run.pos || run.pos.start === null) return;
  if (run.pos.finished) app.worker.postMessage({ type: 'iqrunseek', t: run.pos.start });
  run.playing = run.pos.finished ? true : !run.playing;
  postIqPlay(run.speed);
  renderIqRun();
}

/** "From cursor": the playback goes to the marker of the picture and plays. */
function playIqFromCursor() {
  const run = app.iqRun;
  if (!run || !app.wide) return;
  app.worker.postMessage({ type: 'iqrunseek', t: app.wide.cursor });
  run.playing = true;
  postIqPlay(run.speed);
  renderIqRun();
}

/** The message of the worker about the run. */
function onIqRunMessage(m) {
  const run = app.iqRun;
  if (!run) return;
  if (m.type === 'iqrunstate') run.state = m.state;
  else if (m.type === 'iqruntracks') {
    if (app.wide) app.wide.setTracks(m.tracks);
    // the track that is listened to may have a radio frequency now (a centre frequency that was typed)
    const heard = app.listen && m.tracks.find((x) => x.id === app.listen.id);
    if (heard) {
      app.listen.hasRf = Number.isFinite(heard.rf_hz);
      app.listen.rf = app.listen.hasRf ? heard.rf_hz : heard.bb_hz;
      renderListen();
    }
  } else if (m.type === 'iqrunpos') {
    run.pos = m;
    run.playing = m.playing;
    if (app.wide) app.wide.playing = !!m.playing && !m.finished;
    if (m.t !== null && app.wide) app.wide.setPlayPos(m.t);
  } else if (m.type === 'iqrunreset') {
    app.transcript.clear();
    app.transcript.beginSession();
    // the playback gives the text from before the jump again: a Clear is not taken back any more
    app.clearUndo = null;
    renderClearNotice();
  }
  renderIqRun();
}

/** The row of the run under the picture: the fields, the buttons, the progress. */
function renderIqRun() {
  const run = app.iqRun;
  const done = iqRunDone(run);
  const ready = !!app.iq && !!app.wide && app.wide.state === 'ready';
  // while a run is on the fields are its stretch; once it is done (or after Stop) a new one can be chosen
  $('iq-run-decode').hidden = !!run && !done;
  $('iq-run-decode').disabled = !ready || (app.state !== 'idle' && !done) || app.iq.info.decode !== 'ok';
  $('iq-run-stop').hidden = !run || done;
  for (const id of ['iq-run-from', 'iq-run-to']) $(id).disabled = !!run && !done;
  const playable = !!run && !!run.pos && run.pos.start !== null;
  $('iq-run-play').disabled = !playable;
  $('iq-run-from-cursor').disabled = !playable;
  const playing = !!(run && run.playing && !(run.pos && run.pos.finished));
  const playLabel = `${playing ? '\u23f8' : '\u25b6'} ${t(playing ? 'iq_run_pause' : 'iq_run_play')}`;
  if ($('iq-run-play').textContent !== playLabel) $('iq-run-play').textContent = playLabel;
  // the band of the selection, with its way out (the fields hold the time)
  const band = app.iqBand;
  const center = iqCenterHz();
  $('iq-run-band').hidden = !band;
  if (band) {
    const text = center !== null ? t('iq_run_band_khz', loc(khzText(center + band.lo).replace(' kHz', '')), loc(khzText(center + band.hi).replace(' kHz', ''))) : t('iq_run_band_hz', loc(String(Math.round(band.lo))), loc(String(Math.round(band.hi))));
    if ($('iq-run-band-text').textContent !== text) $('iq-run-band-text').textContent = text;
  }
  let text = app.iqRunNote?.() ?? '';
  if (run) {
    const st = run.state;
    const pct = st && st.total > 0 ? Math.floor((100 * st.done) / st.total) : 0;
    if (run.error) text = t('iq_run_failed', run.error);
    else if (!st) text = t('iq_run_stats');
    else if (st.phase === 'failed') text = t('iq_run_failed', st.error);
    else if (st.phase === 'scan') text = t('iq_run_scan', loc(String(pct)));
    else if (st.phase === 'decode') text = t('iq_run_decoding', loc(String(pct)));
    else if (st.phase === 'done') text = t('iq_run_done', loc(String(st.decoding)));
    if (run.playing && run.pos && run.pos.t !== null && run.pos.until !== null && run.pos.t > run.pos.until + 0.05 && st && st.phase !== 'done') text += ` · ${t('iq_run_wait')}`;
  }
  const listenMsg = app.listenMsg?.();
  if (listenMsg) text = text ? `${text} · ${listenMsg}` : listenMsg;
  if (app.transcript) app.transcript.setLabelTip(run ? t('row_tip_iq') : '');
  const el = $('iq-run-status');
  if (el.textContent !== text) el.textContent = text;
}

// Listening to one track of the file (T43.8): the worker gives 8 kHz audio of the track in blocks, the page plays them with Web Audio, one
// after another, at 1x only, and tunes again after a jump or a pause (the program does the same, `cw-app/src/iqlisten.rs`).
const LISTEN_RATE = 8000;
const LISTEN_BLOCK = 4000;
const LISTEN_AHEAD_S = 0.5;
/** How close (s) to the end of what is decoded the playback has to be to count as waiting for the decoding (the program: `FRONTIER_EPS_S`). */
const LISTEN_FRONTIER_EPS_S = 0.25;

/** The playback stands at the end of what is decoded and waits for it: the bar stops there, so the sound must not go on and be tuned back every second. */
function listenAtFrontier() {
  const run = app.iqRun;
  const pos = run && run.pos;
  if (!pos || pos.t === null || pos.until === null || !Number.isFinite(pos.until)) return false;
  if (run.state && run.state.phase === 'done') return false;
  return pos.t >= pos.until - LISTEN_FRONTIER_EPS_S;
}

/** Whether the playback is at a state that has sound: playing, at 1x, not at its end and not waiting for the decoding. */
function listenWanted() {
  const run = app.iqRun;
  return !!run && run.playing && run.speed === 1 && !!run.pos && run.pos.t !== null && !run.pos.finished && !listenAtFrontier();
}

/** The output device chosen in the settings ('' = the system default). */
function listenDeviceId() {
  return store.get('listen_device', '');
}

/** Whether this browser can choose the output device of a Web Audio context (`AudioContext.setSinkId`). */
function canChooseListenDevice() {
  return typeof AudioContext !== 'undefined' && typeof AudioContext.prototype.setSinkId === 'function';
}

/** Puts the sound of the context on the output device of the setting; a device that is gone is a message (the list is shown by name). */
async function applyListenSink(l) {
  if (!l.ctx || !canChooseListenDevice()) return;
  const id = listenDeviceId();
  try {
    await l.ctx.setSinkId(id);
    if (l.error && l.error.kind === 'device') l.error = null;
  } catch (_) {
    const opt = $('listen-device') && [...$('listen-device').options].find((o) => o.value === id);
    l.error = { kind: 'device', name: opt ? opt.textContent : id };
    silenceListen();
    l.active = false;
  }
  renderListen();
}

/** A click on a track (or Esc, `null`): picks it; the same track again switches off. A click on a station when the playback is not running at
 * 1x starts it from the beginning of the station at 1x, so that the station is heard (as the program). */
function pickListen(tr) {
  if (!tr || !app.iqRun || (app.listen && app.listen.id === tr.id)) {
    stopListen();
    return;
  }
  app.listenMsg = null;
  if (!app.listen) {
    let ctx = null;
    let gain = null;
    let error = null;
    if (typeof AudioContext === 'undefined') error = { kind: 'no_output' };
    else {
      try {
        ctx = new AudioContext({ latencyHint: 'interactive' });
        gain = ctx.createGain();
        gain.gain.value = listenVolume();
        gain.connect(ctx.destination);
      } catch (_) {
        ctx = null;
        error = { kind: 'no_output' };
      }
    }
    app.listen = { ctx, gain, error, muted: false, sources: new Set(), id: null, bb: 0, rf: 0, pitch: Number($('iq-listen-pitch').value) || 600, width: Number($('iq-listen-width').value) || 400, active: false, pending: false, gen: 0, t0: 0, total: 0, nextAt: 0, underruns: 0, tuneAt: 0, firstMs: null, timer: 0 };
    app.listen.timer = setInterval(pumpListen, 100);
    if (ctx) {
      // the device of the setting; a device that goes away while it plays is a message too
      void applyListenSink(app.listen);
      const l0 = app.listen;
      if (typeof ctx.addEventListener === 'function') {
        ctx.addEventListener('error', () => {
          if (app.listen !== l0) return;
          l0.error = { kind: 'device', name: deviceName(listenDeviceId()) };
          silenceListen();
          l0.active = false;
          renderListen();
        });
      }
    }
  }
  const l = app.listen;
  if (l.ctx) {
    // the click is the gesture the browser wants; a refused start of the sound is said, and the next click tries again
    l.ctx.resume().then(
      () => {
        if (l.error && l.error.kind === 'gesture') {
          l.error = null;
          renderListen();
        }
      },
      () => {
        l.error = { kind: 'gesture' };
        renderListen();
      }
    );
  }
  l.id = tr.id;
  l.bb = tr.bb_hz;
  l.rf = Number.isFinite(tr.rf_hz) ? tr.rf_hz : tr.bb_hz;
  l.hasRf = Number.isFinite(tr.rf_hz);
  l.active = false; // the pump tunes at the next tick when there is sound to make
  silenceListen();
  l.firstMs = null;
  if (app.wide) app.wide.setListen(tr.id);
  // a station is heard from its beginning at 1x: the playback is brought there unless it already runs at 1x
  const run = app.iqRun;
  if (run && run.pos && run.pos.start !== null && !(run.playing && run.speed === 1 && !run.pos.finished)) {
    run.speed = 1;
    $('iq-run-speed').value = '1';
    run.playing = true;
    app.worker.postMessage({ type: 'iqrunseek', t: tr.t_first });
    if (app.wide) app.wide.setPlayPos(tr.t_first);
    postIqPlay(1);
    renderIqRun();
  }
  renderListen();
}

/** The name of an output device of the list in the settings. */
function deviceName(id) {
  const opt = $('listen-device') && [...$('listen-device').options].find((o) => o.value === id);
  return opt ? opt.textContent : id || t('device_default');
}

/** The volume of the sound: the slider, or 0 while it is muted. */
function listenVolume() {
  const l = app.listen;
  return l && l.muted ? 0 : Number($('iq-listen-vol').value);
}

function silenceListen() {
  const l = app.listen;
  if (!l) return;
  for (const s of l.sources) {
    try {
      s.onended = null;
      s.stop();
    } catch (_) {
      // already stopped
    }
  }
  l.sources.clear();
  l.gen += 1;
  l.pending = false;
  l.nextAt = 0;
}

/** A new listener in the worker at the time of the playback. */
function retuneListen() {
  const l = app.listen;
  const run = app.iqRun;
  if (!l || !l.ctx || !run || !run.pos || run.pos.t === null) return;
  silenceListen();
  l.active = true;
  l.t0 = run.pos.t;
  l.total = 0;
  l.tuneAt = performance.now();
  l.firstMs = null;
  app.worker.postMessage({ type: 'iqlisten', bb: l.bb, t: l.t0, pitch: l.pitch, width: l.width });
}

/** Every 100 ms: keeps about half a second of sound queued, or none when there is no sound to make. */
function pumpListen() {
  const l = app.listen;
  if (!l) return;
  if (!app.iqRun) {
    stopListen();
    return;
  }
  if (!l.ctx || (l.error && (l.error.kind === 'device' || l.error.kind === 'no_output'))) {
    renderListen();
    return;
  }
  const wanted = listenWanted();
  if (!wanted) {
    if (l.active) {
      silenceListen();
      l.active = false;
    }
    renderListen();
    return;
  }
  if (!l.active) retuneListen();
  else {
    const queued = Math.max(0, l.nextAt - l.ctx.currentTime);
    const heard = l.t0 + l.total / LISTEN_RATE - queued;
    if (Math.abs(heard - app.iqRun.pos.t) > 1) retuneListen();
  }
  if (l.active && !l.pending && l.nextAt - l.ctx.currentTime < LISTEN_AHEAD_S) {
    l.pending = true;
    app.worker.postMessage({ type: 'iqlistenread', n: LISTEN_BLOCK, gen: l.gen });
  }
  renderListen();
}

/** A block of audio from the worker. */
function onListenAudio(m) {
  const l = app.listen;
  if (!l || !l.ctx || m.gen !== l.gen || !l.active) return;
  l.pending = false;
  const n = m.samples.length;
  if (n === 0) return;
  const buf = l.ctx.createBuffer(1, n, LISTEN_RATE);
  buf.copyToChannel(m.samples, 0);
  const src = l.ctx.createBufferSource();
  src.buffer = buf;
  src.connect(l.gain);
  const now = l.ctx.currentTime;
  if (l.nextAt > 0 && l.nextAt < now - 0.01) l.underruns += 1;
  const at = Math.max(l.nextAt, now + 0.03);
  src.onended = () => l.sources.delete(src);
  l.sources.add(src);
  src.start(at);
  l.nextAt = at + n / LISTEN_RATE;
  l.total += n;
  if (l.firstMs === null) l.firstMs = performance.now() - l.tuneAt;
}

/** Ends the listening. */
function stopListen() {
  const l = app.listen;
  if (!l) return;
  clearInterval(l.timer);
  silenceListen();
  app.listen = null;
  if (l.ctx) void l.ctx.close();
  if (app.worker) app.worker.postMessage({ type: 'iqlistenstop' });
  if (app.wide) app.wide.setListen(null);
  renderListen();
}

/** The text of what is wrong with the sound (empty while it is fine). */
function listenErrorText(l) {
  const e = l.error;
  if (!e) return '';
  if (e.kind === 'gesture') return t('iq_listen_gesture');
  if (e.kind === 'device') return t('iq_listen_err_device', e.name || t('device_default'));
  return t('iq_listen_err_no_output');
}

/** The group of the listening in the bar of the run. */
function renderListen() {
  const l = app.listen;
  $('iq-listen').hidden = !l;
  // the rows of the text that are of the track that is listened to are marked (as the row of the table of the program)
  const marked = l && l.hasRf ? l.rf : null;
  if (app.transcript && app.markedFreq !== marked) {
    app.markedFreq = marked;
    app.transcript.setListenedFreq(marked);
  }
  if (!l) return;
  // a file without a centre frequency has offsets from the centre of the band, not radio frequencies
  const text = t(l.hasRf ? 'iq_listen_label' : 'iq_listen_offset', loc((l.rf / 1000).toFixed(3).replace('-', '−')));
  if ($('iq-listen-label').textContent !== text) $('iq-listen-label').textContent = text;
  const tip = `${t('iq_listen_tip')}\n${t('iq_listen_underruns', String(l.underruns))}`;
  if ($('iq-listen-label').title !== tip) $('iq-listen-label').title = tip;
  const run = app.iqRun;
  let note = '';
  if (run && run.playing && run.speed !== 1) note = t('iq_listen_paused');
  else if (run && !run.playing && run.pos && !run.pos.finished) note = t('iq_listen_pause_note');
  else if (listenAtFrontier() && run.playing) note = t('iq_run_wait');
  if (l.pitchRaised) note = note ? `${note} · ${t('iq_listen_pitch_raised', String(l.pitchRaised))}` : t('iq_listen_pitch_raised', String(l.pitchRaised));
  if (l.underruns > 0) note = note ? `${note} · ${t('iq_listen_underruns', String(l.underruns))}` : t('iq_listen_underruns', String(l.underruns));
  if ($('iq-listen-note').textContent !== note) $('iq-listen-note').textContent = note;
  const err = listenErrorText(l);
  if ($('iq-listen-error').textContent !== err) $('iq-listen-error').textContent = err;
  $('iq-listen-error').hidden = err === '';
  const mute = t(l.muted ? 'iq_listen_unmute' : 'iq_listen_mute');
  if ($('iq-listen-mute').textContent !== mute) $('iq-listen-mute').textContent = mute;
  $('iq-listen-mute').setAttribute('aria-pressed', l.muted ? 'true' : 'false');
  // the volume says its value to a screen reader
  const pct = Math.round(Number($('iq-listen-vol').value) * 100);
  const vt = `${t('iq_listen_volume')} ${pct} %`;
  if ($('iq-listen-vol').getAttribute('aria-valuetext') !== vt) {
    $('iq-listen-vol').setAttribute('aria-valuetext', vt);
    $('iq-listen-vol').title = vt;
  }
}

/** The list of the output devices in the settings (the browsers that cannot choose one get a note instead). */
async function refreshListenDevices() {
  const select = $('listen-device');
  const can = canChooseListenDevice();
  $('listen-device-field').hidden = !can;
  $('listen-device-none').hidden = can;
  if (!can) return;
  const keep = select.value || listenDeviceId();
  select.replaceChildren();
  const first = document.createElement('option');
  first.value = '';
  first.textContent = t('device_default');
  select.append(first);
  let n = 0;
  try {
    const devices = await navigator.mediaDevices.enumerateDevices();
    for (const d of devices) {
      if (d.kind !== 'audiooutput' || d.deviceId === 'default' || d.deviceId === '') continue;
      n++;
      const o = document.createElement('option');
      o.value = d.deviceId;
      o.textContent = d.label || `${t('listen_device_label')} ${n}`;
      select.append(o);
    }
  } catch {
    /* the list stays with the default entry */
  }
  if ([...select.options].some((o) => o.value === keep)) select.value = keep;
}

/** Closes the IQ recording; the waterfall is back. */
function closeIq() {
  if (!app.iq) return;
  if (app.iqRun) void stop(); // the run over the file ends with it
  app.iqBand = null;
  app.iqRunNote = null;
  $('iq-run-from').value = '';
  $('iq-run-to').value = '';
  if (app.wide) app.wide.close();
  app.iq = null;
  renderIq();
  renderStatus();
}

/** What the compact bar says of an open IQ file: `IQ 7028 kHz` when the centre frequency is known (the file's or the typed one), else a short form of the name. */
function iqCompactLabel() {
  const hz = iqCenterHz();
  return hz !== null ? `IQ ${loc(khzText(hz))}` : `IQ ${shortName(app.iq.info.name)}`;
}

/** The centre frequency to use, Hz: the file's, or the typed one when it is valid, else null. */
function iqCenterHz() {
  if (!app.iq) return null;
  return app.iq.info.center_hz ?? parseCenterKhz(app.iq.centerText);
}

/** How long the typed centre frequency has to stand before the text takes it (ms): the digits on the way to it are not places on the band. */
const IQ_CENTER_SETTLE_MS = 400;

/** The rows of the text take the typed centre frequency, as the axis did at once: the run plays its plan again with it; after Stop there is no plan, and the
 * frequencies are moved. */
function applyIqCenter() {
  clearTimeout(app.iqCenterTimer);
  const hz = iqCenterHz() ?? 0;
  const text = app.iqText;
  if (!app.iq || !text || text.file !== app.iq || text.hz === hz || app.iqRun?.stopping) return;
  const delta = hz - text.hz;
  text.hz = hz;
  // (a run that failed is gone in the worker: its rows are moved as after Stop)
  if (app.iqRun && !app.iqRun.error) {
    app.worker.postMessage({ type: 'iqruncenter', hz: hz || Number.NaN });
    return;
  }
  for (const [channel, was] of [...app.transcript.freq]) app.transcript.setFreq(channel, was + delta);
  for (const c of app.transcriptChannels.values()) c.freq_hz += delta;
  renderChannelSelect();
}

/** The frequency of a channel (the program's `freq_cell`): Hz as a whole number for an audio tone, kHz with the hertz for a radio frequency; `unit`: with it. */
function freqOf(hz, unit = false) {
  const radio = hz >= 100000;
  return `${radio ? loc((hz / 1000).toFixed(3)) : Math.round(hz)}${unit ? (radio ? ' kHz' : ' Hz') : ''}`;
}

/** A text of the wasm (`1.2 GiB`) with the decimal mark of the language. */
function loc(text) {
  return DECIMAL_COMMA.has(app.lang) ? text.replace(/\./g, ',') : text;
}

const SOURCE_KEY = { attributes: 'iq_src_xattr', file_name: 'iq_src_name', header: 'iq_src_header' };

/** `text (used: file name)`: where a value came from, when the file says. */
function withSource(text, source) {
  return source ? `${loc(text)} (${t('iq_used', t(SOURCE_KEY[source]))})` : loc(text);
}

/** The lines under the field of the centre frequency: [text, class]. The same as the program's `center_lines`. */
function iqCenterLines(open) {
  const r = parseCenterInput(open.centerText);
  if (r.state === 'empty') return [[t('iq_center_help'), 'iq-dim']];
  if (r.state === 'not_number') return [[t('iq_center_not_number'), 'iq-bad']];
  if (r.state === 'out_of_range') return [[t('iq_center_bad'), 'iq-bad']];
  if (r.state === 'needs_unit') return [[t('iq_center_hint_hz', `${r.hz} Hz`, loc(centerText(r.hz))), 'iq-warn']];
  const lines = [[loc(centerLineFor(r.hz, open.info.sample_rate, r.hint)), '']];
  if (r.hint === 'maybe_mhz') lines.push([t('iq_center_hint_mhz', loc(khzText(r.hz))), 'iq-warn']);
  if (r.hint === 'above30_mhz') lines.push([t('iq_center_hint_high', loc(khzText(r.hz))), 'iq-warn']);
  return lines;
}

/** The body says which of the two panels of an IQ file is shown: the heights of the picture and the text follow it (style.css). */
function syncPanelClasses() {
  for (const name of ['wide', 'iq']) document.body.classList.toggle(`${name}-open`, !$(`${name}-panel`).hidden);
}

/**
 * Draws the panel of the IQ recording (or hides it and shows the waterfall). The same rows, in the same order, as the program's.
 * The panel stands while no source runs: a capture started over an open recording keeps what was typed and the panel is back when
 * the capture stops; a file opened (or closed) takes it away.
 */
function renderIq() {
  updateCompact(); // the compact bar names an open IQ file too
  const open = app.iq;
  const shown = !!open && (app.state === 'idle' || !!app.iqRun);
  // the index stays while a source runs over the file (the zoom and the view with it); it goes with the file
  if (!open && app.wide) app.wide.close();
  syncIqLocks(shown);
  syncIqMode(shown);
  const wasHidden = $('wide-panel').hidden;
  $('wide-panel').hidden = !shown;
  if (shown && wasHidden && app.wide) app.wide.requestView(); // the picture of the view is asked for again
  $('iq-panel').hidden = !shown || $('wide-info-btn').getAttribute('aria-expanded') === 'false';
  $('iq-panel').classList.toggle('under-wide', shown);
  syncPanelClasses();
  $('wf-panel').hidden = shown;
  renderIqRun();
  if (!shown) return;
  const { info } = open;
  $('iq-name').textContent = info.name;
  $('iq-size').textContent = loc(info.size_text);
  // the page works on a piece of a large file only (the program reads all of it)
  $('iq-duration').textContent = info.fragment ? t('iq_length_page', info.duration_text, info.fragment.duration_text) : info.duration_text;
  $('iq-rate').textContent = loc(info.rate_text);
  $('iq-format').textContent = info.format_text;
  const known = info.center_text !== null;
  $('iq-center').hidden = !known;
  $('iq-center').textContent = known ? withSource(`${info.center_text} ${info.band_text}`, info.center_source) : '';
  // the audio readers can read the file and it is not an IQ recording beyond doubt: it can be played as sound instead
  $('iq-open-audio').hidden = !info.audio_offer;
  $('iq-center-field').hidden = known;
  // the unit beside the field is dimmed when the entry has its own (`7 MHz`)
  $('iq-center-field').classList.toggle('has-unit', centerHasUnit(open.centerText));
  const lines = known ? [] : iqCenterLines(open);
  const bad = lines.some(([, cls]) => cls === 'iq-bad');
  $('iq-center-input').setAttribute('aria-invalid', bad ? 'true' : 'false');
  $('iq-center-lines').replaceChildren(...lines.map(([text, cls]) => Object.assign(document.createElement('div'), { textContent: text, className: cls })));
  $('iq-start').textContent = info.start_text ? withSource(info.start_text, info.start_source) : t('iq_unknown');
  const decode = $('iq-decode');
  // the row says that the decoding of IQ recordings is not there yet (the sentence under the table can be out of sight on a small screen)
  // (a rate that cannot be decoded says only that: "coming soon" after "not possible" would contradict it)
  decode.textContent = info.decode === 'ok' ? t('iq_decode_ok') : info.decode === 'too_low' ? t('iq_decode_low', loc(info.rate_text)) : t('iq_decode_no');
  decode.className = info.decode === 'ok' ? '' : 'iq-warn';
  $('iq-why').textContent = iqWhyText(info);
  const notes = info.notes.length > 0;
  $('iq-notes-label').hidden = !notes;
  $('iq-notes').hidden = !notes;
  $('iq-notes').replaceChildren(...info.notes.map((n) => Object.assign(document.createElement('div'), { textContent: noteText(n, t, loc) })));
}

/** The line that says why the file is shown as an IQ recording (the program's `why_text`); empty when the wasm did not say. */
export function iqWhyText(info) {
  switch (info.why) {
    case 'bits24': return t('iq_why_bits');
    case 'rate': {
      const line = t('iq_why_rate', loc(info.rate_text));
      return info.audio_offer ? `${line} ${t('iq_why_audio')}` : line;
    }
    case 'marks': return t('iq_why_marks');
    case 'chosen': return t('iq_why_chosen');
    default: return '';
  }
}

/** Resolves when the state is idle (at once when it is), or after 20 s. */
function whenIdle() {
  if (app.state === 'idle') return Promise.resolve();
  return new Promise((resolve) => {
    const timer = setTimeout(resolve, 20000);
    app.idleWaiters.push(() => {
      clearTimeout(timer);
      resolve();
    });
  });
}

/** Waits while a session starts or ends (at most 30 s): then the page is idle or receives. */
async function whenSettled() {
  for (let i = 0; i < 600 && (app.state === 'starting' || app.state === 'stopping'); i++) await new Promise((resolve) => setTimeout(resolve, 50));
}

async function startWav(file) {
  app.inputChannelCount = 0; // a file has no device channels
  renderChannelInfo();
  setState('starting');
  let wav;
  try {
    // the file was read and checked by `openWavFile` already
    const loaded = app.wavLoaded?.file === file ? app.wavLoaded.wav : null;
    app.wavLoaded = null;
    wav = loaded ?? (await openWav(file, $('input-channel').value));
    if (!ALLOWED_RATES.includes(wav.rate)) throw Object.assign(new Error(t('wav_rate', wav.rate)), { custom: true });
  } catch (err) {
    showError(t('wav_failed', file.name, err.custom ? err.message : wavReason(null, err.message, t)));
    app.wavFile = null;
    app.wavResume = null;
    app.fileDivider = null; // no session began: the line would be stale at the next start (L5-14)
    setState('idle');
    return;
  }

  // a file that was stopped half way goes on from there (T62.2); one that ended, or a new one, from its start
  const resume = app.wavResume?.file === file && !app.wavResume.ended ? app.wavResume : null;
  const from = resume ? Math.min(resume.frame, wav.frames - 1) : 0;
  const run = { cancelled: false, port: null, rejectBlock: null, paused: false, seek: null, wake: null, frame: from, total: wav.frames, rate: wav.rate };
  app.wavRun = run;
  app.wavResume = null;
  let active = false;
  let failed = false;
  try {
    await ensureWorker();
    await prepareContext();
    const { sourceEnd, workerEnd } = makeChannel();
    run.port = sourceEnd;
    const started = waitFor('started');
    app.worker.postMessage({ type: 'start', config: newSessionConfig(wav.rate), port: workerEnd }, [workerEnd]);
    await started;
    active = true;
    app.inputLabel = file.name;
    app.rate = wav.rate;
    app.stats = { dropped: 0, streamTime: 0, busyMs: 0, audioS: 0, calls: 0, maxCallMs: 0 };
    renderWavProgress(from, wav.frames, wav.rate);
    setState('running');

    // Play silently at real-time speed. Keep one outstanding block so slow devices can
    // take longer without buffering the entire file or losing audio.
    // a block of the same length of time at any rate: at 8 kHz a block of BLOCK frames would be 256 ms, and the edge flash would stay lit
    const fileBlock = Math.max(1, Math.round((wav.rate * BLOCK) / CAPTURE_RATE));
    for (let frame = from; frame < wav.frames && !run.cancelled;) {
      // a jump (T55.6): the session ends where it is and a new one starts at the place asked for (the text stays)
      if (run.seek !== null) {
        frame = Math.min(wav.frames, run.seek);
        run.seek = null;
        run.frame = frame;
        if (frame >= wav.frames) break;
        await swapWavSession(run, wav.rate);
        renderWavProgress(frame, wav.frames, wav.rate);
        if (app.stopRequested) {
          app.stopRequested = false;
          setState('stopping');
          run.cancelled = true;
          break;
        }
        continue;
      }
      // a pause (T55.6): nothing is sent and no time runs until it is resumed, jumped or stopped
      if (run.paused) {
        renderStatus();
        await new Promise((resolve) => {
          run.wake = resolve;
        });
        run.wake = null;
        continue;
      }
      // the receiver was changed while the file plays: a new session goes on from this very frame (no audio is lost)
      if (sessionIsStale(currentConfig(wav.rate))) {
        await swapWavSession(run, wav.rate);
        if (app.stopRequested) {
          app.stopRequested = false;
          setState('stopping');
          run.cancelled = true;
          break;
        }
      }
      const count = Math.min(fileBlock, wav.frames - frame);
      const block = new Float32Array(HEADER + count);
      block[1] = frame / fileBlock;
      await wav.fill(frame, block.subarray(HEADER));
      if (run.cancelled) break;
      const port = run.port;
      await Promise.all([
        new Promise((resolve, reject) => {
          run.rejectBlock = reject;
          port.onmessage = () => {
            run.rejectBlock = null;
            resolve();
          };
          port.postMessage(block.buffer, [block.buffer]);
        }),
        new Promise((resolve) => setTimeout(resolve, count / wav.rate * 1000)),
      ]);
      frame += count;
      // a jump that came while the block was sent counts at the next turn (the place is the jump's)
      if (run.seek === null) run.frame = frame;
      renderWavProgress(run.seek === null ? frame : run.seek, wav.frames, wav.rate);
    }
  } catch (err) {
    failed = true;
    showError(t(active ? 'err_worker' : 'err_start', err.message));
  } finally {
    run.port?.close();
    app.fileDivider = null; // written when the session began; if it never did, it must not wait for the next one
    app.wavRun = null;
    // Stop half way keeps the file: the bar stays and Start goes on from the place (T62.2); at the end, or after a failure, the next
    // Start is the sound card again (the bar of an ended file stays, a jump back in it makes it Start's file again)
    const ended = !failed && run.frame >= wav.frames;
    app.wavResume = failed ? null : { file, frame: run.frame, total: wav.frames, rate: wav.rate, ended };
    app.wavFile = failed || ended ? null : file;
    if (failed) $('file-progress').hidden = true;
    if (active && app.worker) {
      setState('stopping');
      await finishSession(ended);
    } else {
      app.rate = 0;
      setState('idle');
    }
  }
}

/** Whether a file plays (an SDR run shares the `wavRun` slot but is a live capture). */
function playsFile() {
  return app.wavRun !== null && app.sdrRun === null;
}

// ---------------------------------------------------------------------------------------------------------------------------
// The SDR of the bridge (M44, T44.12): `cw-cli bridge --sdr` serves the audio of the receiver at the dial (web/sdr.js); the page decodes it like a
// capture (one signal at the dial: the mode "Receiver" of the program), draws the RF axis from the dial and sets the dial on a click.
// ---------------------------------------------------------------------------------------------------------------------------

const sdrUi = { link: null, linkBase: null, lostWatch: new LostWatch(), lossy: false };

function sdrWanted() {
  return $('sdr-use').checked;
}

/** Whether the language writes the decimal mark as a comma. */
function commaLang() {
  return decimalText(1.5, 1).includes(',');
}

/** The name of the receiver of the bridge as the page shows it: the Demo in the language of now (`shown_name` of the program), the others as they are. */
function sdrShownName() {
  const name = sdrUi.link?.state?.name ?? '';
  return name === 'Demo' ? t('sdr_demo') : name;
}

/** The name with the word SDR before it, once: a bridge that does not know the name of its receiver calls it SDR. */
function sdrTitle() {
  return `SDR ${sdrShownName()}`.replace(/^SDR SDR$/, 'SDR');
}

/** What a bridge says whose helper sees no receiver (`NO_DEVICE` of cw-sdr): a Start tries again. */
const SDR_NO_DEVICE = 'helper: no device';

/** What ended the receiver: a helper that does not work or answer in the language of the page, with what helps (`failure_text` of the program). */
function sdrFaultText(error) {
  const fault = 'helper: ';
  if (error === SDR_NO_DEVICE) return t('sdr_not_seen', 'SDR');
  return error.startsWith(fault) ? t('sdr_helper_failed', error.slice(fault.length)) : error;
}

/** The words for the states of the link. */
const SDR_LINK_KEY = { connecting: 'sdr_link_connecting', running: 'sdr_link_running', 'not-responding': 'sdr_link_stuck', reconnecting: 'sdr_link_reconnecting', ended: 'sdr_link_ended' };

/**
 * The words for a receiver that brings nothing: it is being opened, does not respond or is opened again after a loss; null while it runs and
 * without one (`link_lost` of the program). The bars say it in place of the reception. The Demo is there at once.
 */
function sdrLinkLost() {
  if (app.sdrOpens) return SDR_LINK_KEY.connecting;
  const s = app.sdrRun ? sdrUi.link?.state : null;
  const lost = s && (s.link === 'not-responding' || s.link === 'reconnecting' || (s.link === 'connecting' && s.name !== 'Demo'));
  return lost ? SDR_LINK_KEY[s.link] : null;
}

/** Why the receiver of the bridge was never opened, in the words of the banner; null when it was or still may be. */
function sdrNotOpened(s) {
  if (!s || s.link === 'running' || s.audio_end > 0 || typeof s.error !== 'string' || !s.error) return null;
  return s.error.startsWith('helper: ') ? sdrFaultText(s.error) : t('sdr_not_opened', sdrShownName(), s.error);
}

/** Whether the bridge has a receiver that did not open: nothing more comes of it without a new try. (One that was received and is lost comes back by itself.) */
function sdrGone(s) {
  return s.link !== 'running' && s.link !== 'not-responding' && (s.link === 'ended' || !(s.audio_end > 0)) && typeof s.error === 'string' && s.error !== '';
}

/** Shows or takes away that the receiver is being opened. */
function setSdrOpens(opens) {
  app.sdrOpens = opens;
  syncRadarNone();
  renderButtons();
  renderStatus();
  renderEmptyText();
}

/** The text of the SDR in the Audio tab: the receiver, the rate, the link, an overload and the frames lost, or why there is no SDR. */
function sdrStatusText() {
  const link = sdrUi.link;
  if (bridgeAddress('sdr-bridge').bad) return t('bridge_bad_address');
  if (!link || !link.state) return link && link.error === 'HTTP 404' ? t('sdr_page_no_sdr') : t('sdr_page_no_bridge');
  const s = link.state;
  const never = s.ended && s.error !== SDR_NO_DEVICE ? null : sdrNotOpened(s);
  if (never) return never; // it was not lost: it has never been there
  const name = SDR_LINK_KEY[s.link] ?? SDR_LINK_KEY.connecting;
  let text = t('sdr_status', sdrShownName(), decimalText(s.rate / 1000, 0), t(name)).replace('SDR SDR', 'SDR');
  if (s.lost_frames > 0) {
    text += ` · ${lostText(s.lost_frames, s.rate, commaLang(), t)}`;
    if (sdrUi.lossy) text += ` · ${t('sdr_lossy')}`;
  }
  if (s.overload) text += ` · ${t('sdr_overload_tip')}`;
  if (s.ended && typeof s.error === 'string' && s.error) text += ` · ${sdrFaultText(s.error)}`;
  return text;
}

const sdrOverload = () => t('sdr_overload_tip');

/** Draws what the SDR changed: the status, the overload banner (while it is received), the dial field (unless it is being typed in). */
function renderSdr() {
  $('sdr-details').hidden = !sdrWanted();
  const origin = location.origin && location.origin !== 'null' ? location.origin : '<PAGE-ADDRESS>';
  $('sdr-command').textContent = `cw-cli bridge --sdr --allow-origin ${origin}`;
  renderSdrStrip();
  const state = sdrUi.link?.state;
  sdrUi.lossy = state ? sdrUi.lostWatch.look(state.holes ?? 0, state.audio_end / SDR_RATE) : false;
  const text = sdrWanted() ? sdrStatusText() : '';
  if ($('sdr-status').textContent !== text) $('sdr-status').textContent = text;
  $('sdr-status').title = sdrWanted() && state?.lost_frames > 0 ? t('sdr_lost_tip', state.lost_frames) : '';
  if (app.sdrRun && sdrUi.link?.state?.overload) showWarning(sdrOverload);
  else if (keptTexts.get($('warning-banner')) === sdrOverload) showWarning(null); // (another warning stays)
  renderSdrGain();
  if (sdrUi.link?.state && document.activeElement !== $('sdr-dial') && !app.sdrRun) {
    if ($('sdr-dial').value === '') $('sdr-dial').value = dialText(sdrUi.link.state.dial_hz, commaLang());
  }
}

/** The gain and the AGC of the receiver as the bridge reports them (the controls follow the bridge, they do not keep a state of their own). */
function renderSdrGain(force = false) {
  const st = sdrUi.link?.state;
  const active = document.activeElement;
  const g = st?.gain_db;
  if (force || (active !== $('sdr-gain') && active !== $('sdr-gain-on'))) {
    $('sdr-gain-on').checked = typeof g === 'number';
    if (typeof g === 'number') $('sdr-gain').value = String(Math.round(g));
  }
  $('sdr-gain').disabled = !$('sdr-gain-on').checked;
  $('sdr-gain-out').textContent = $('sdr-gain-on').checked ? `${$('sdr-gain').value} dB` : t('sdr_gain_keep');
  if (force || active !== $('sdr-agc')) $('sdr-agc').checked = st?.agc === true;
  for (const id of ['sdr-gain-on', 'sdr-gain', 'sdr-agc']) $(id).disabled = !st;
  $('sdr-gain').disabled = !st || !$('sdr-gain-on').checked;
}

/** A gain or AGC choice goes to the bridge (one key per request); a refusal is said, and the controls then show what the receiver has. */
async function setSdrReceiver(fields) {
  try {
    await sdrUi.link.set(fields);
    sdrRefused(null);
  } catch (e) {
    sdrRefused(e);
  }
  // a slider that has moved on since keeps its place: its own answer comes
  if (fields.gain_db === undefined || Number($('sdr-gain').value) === fields.gain_db) renderSdrGain(true);
}

/** Says why the SDR could not be set (`null`: it was), at the end of the strip and in the tab, until the next change that works. `hz`: the frequency
 *  asked for (a driver names the centre of the stream, which is another one). */
function sdrRefused(e, hz = null) {
  const why = e && String(e.message ?? e);
  const text = e ? t('sdr_page_failed', hz === null ? why : `${dialText(hz, commaLang())} kHz: ${why}`) : '';
  $('sdr-strip-refused').textContent = text;
  $('sdr-refused').textContent = text;
}

const SDR_BANDS = [['160', 1830000], ['80', 3530000], ['40', 7030000], ['30', 10120000], ['20', 14030000], ['17', 18080000], ['15', 21030000], ['12', 24900000], ['10', 28030000]];

/** The strip under the bar while the SDR is received (the program's strip): the dial, 1 kHz steps, the bands, the RF of the tone, the overload. */
function renderSdrStrip() {
  const strip = $('sdr-strip');
  const run = app.sdrRun;
  strip.hidden = !run;
  if (!run) return;
  const nameEl = $('sdr-strip-name');
  nameEl.textContent = sdrTitle();
  nameEl.classList.toggle('warn-text', (sdrUi.link?.state?.link ?? 'connecting') !== 'running'); // a warning colour only while the link is not running (the program's `status_colour`); the name of the Demo says what it is
  if (document.activeElement !== $('sdr-strip-dial')) $('sdr-strip-dial').value = dialText(run.dial, commaLang());
  const tone = $('mode-select').value === 'multi' ? null : readNumber('freq-input', 600);
  $('sdr-strip-rf').textContent = tone === null ? '' : t('sdr_rf', String(Math.round(tone)), dialText(run.dial + tone, commaLang()));
  $('sdr-strip-over').textContent = sdrUi.link?.state?.overload ? t('sdr_overload_tip') : '';
  const s = sdrUi.link?.state;
  const lost = s && s.lost_frames > 0;
  $('sdr-strip-lost').textContent = lost ? lostText(s.lost_frames, s.rate, commaLang(), t) : '';
  $('sdr-strip-lost').title = lost ? t('sdr_lost_tip', s.lost_frames) : '';
  // written only when it changes, so that a screen reader hears it once
  const lossy = lost && sdrUi.lossy ? t('sdr_lossy') : '';
  if ($('sdr-strip-lossy').textContent !== lossy) $('sdr-strip-lossy').textContent = lossy;
}

/** The dial moves by `d` Hz from the last one asked for (a key that repeats, or two clicks, go on from it, not from the dial the bridge has not moved yet). */
function stepSdrDial(d) {
  const run = app.sdrRun;
  if (!run) return;
  const target = (run.want ?? run.dial) + d;
  run.want = target;
  void commitSdrDial(dialText(target, false)).finally(() => {
    if (run.want === target) run.want = null;
  });
}

/** What a typed dial does (the tab's field and the strip's): a refusal is said in the status line, a frequency goes to the bridge. */
async function commitSdrDial(text) {
  const hz = parseDial(text);
  if (hz === null) {
    // the refusal stands next to the field (as the program's note) until the next edit; the field gets the dial back
    $('sdr-strip-note').textContent = t('sdr_dial_bad');
    flashStatus(t('sdr_dial_bad'), 3000);
    if (app.sdrRun) $('sdr-strip-dial').value = dialText(app.sdrRun.dial, commaLang());
    renderSdrStrip();
    return;
  }
  $('sdr-strip-note').textContent = '';
  $('sdr-dial').value = dialText(hz, commaLang());
  $('sdr-strip-dial').value = dialText(hz, commaLang());
  if (app.sdrRun) {
    await setSdrDial(hz);
    renderSdrStrip();
  }
}

/** The dial of the SDR changed (the operator, a click, the bridge): the label of the input, the RF axis, the field. */
function sdrDialChanged() {
  const run = app.sdrRun;
  if (!run) return;
  // the short name of the Demo, without the words in brackets: the status bar cuts a long label, and the frequency stands at its end
  app.inputLabel = `${sdrTitle().replace(/\s*[(（].*$/, '')} ${dialText(run.dial, false)} kHz`.replace(/\s+/g, ' ');
  if (document.activeElement !== $('sdr-dial')) $('sdr-dial').value = dialText(run.dial, commaLang());
  if (app.wf) app.wf.dirty = true;
  renderSdrStrip();
  renderRig();
  renderStatus();
}

/** Starts or stops the link to the bridge as the switch and the address say (the link shows the state while the switch is on). */
function applySdr() {
  const addr = bridgeAddress('sdr-bridge');
  const base = sdrWanted() && !addr.bad ? addr.base : null;
  if (base !== sdrUi.linkBase && !app.sdrRun) {
    sdrUi.link?.stop();
    sdrUi.link = null;
    sdrUi.linkBase = base;
    if (base !== null) {
      sdrUi.link = new SdrLink(base);
      sdrUi.link.onChange = renderSdr;
      sdrUi.link.start();
    }
  }
  renderSdr();
}

function initSdr() {
  $('sdr-use').checked = store.get('sdr_use', '0') === '1';
  $('sdr-bridge').value = store.get('sdr_bridge', '');
  $('sdr-use').addEventListener('change', () => {
    store.set('sdr_use', $('sdr-use').checked ? '1' : '0');
    applySdr();
    renderButtons();
  });
  $('sdr-bridge').addEventListener('change', () => {
    settleBridgeField('sdr-bridge', 'sdr_bridge');
    applySdr();
  });
  $('sdr-gain-on').addEventListener('change', () => {
    renderSdrGain();
    // switching it on sends the value on the slider; off leaves the receiver as it is ("as the receiver has it")
    if ($('sdr-gain-on').checked && sdrUi.link) void setSdrReceiver({ gain_db: Number($('sdr-gain').value) });
  });
  $('sdr-gain').addEventListener('input', () => renderSdrGain());
  $('sdr-gain').addEventListener('change', () => sdrUi.link && void setSdrReceiver({ gain_db: Number($('sdr-gain').value) }));
  $('sdr-agc').addEventListener('change', () => sdrUi.link && void setSdrReceiver({ agc: $('sdr-agc').checked }));
  $('sdr-dial').addEventListener('change', () => commitSdrDial($('sdr-dial').value));
  $('sdr-strip-dial').addEventListener('change', () => commitSdrDial($('sdr-strip-dial').value));
  $('sdr-strip-dial').addEventListener('input', () => ($('sdr-strip-note').textContent = ''));
  // Enter takes the frequency and gives the keys back (PgUp/PgDn tune only when no field has the focus)
  for (const id of ['sdr-strip-dial', 'sdr-dial']) {
    $(id).addEventListener('keydown', (e) => {
      if (e.key === 'Enter') e.target.blur();
    });
  }
  const step = (d) => stepSdrDial(d);
  $('sdr-minus').addEventListener('click', () => step(-1000));
  $('sdr-plus').addEventListener('click', () => step(1000));
  for (const [band, hz] of SDR_BANDS) {
    const b = document.createElement('button');
    b.type = 'button';
    b.className = 'bar-btn';
    b.textContent = band;
    b.addEventListener('click', () => app.sdrRun && commitSdrDial(dialText(hz, false)));
    $('sdr-bands').append(b);
  }
  $('sdr-copy').addEventListener('click', async () => {
    try {
      await navigator.clipboard.writeText($('sdr-command').textContent);
      flashStatus(t('copied'));
    } catch {
      /* no clipboard: the command is on the screen to select */
    }
  });
  applySdr();
}

/** Sets the dial of the receiver (the page's tones are moved by the caller when it is a click). Resolves true when the receiver did it, null when it
 * refused (asking again would not help), false when the bridge could not be asked or got no answer. */
async function setSdrDial(hz) {
  const run = app.sdrRun;
  try {
    await run.link.set({ dial_hz: hz }); // (the link sends one setting at a time, in the order asked)
    if (app.sdrRun !== run) return false; // stopped while the receiver was answering
    // chunks fetched before the bridge moved are still on the old axis: they must not set the dial back (the loop waits for the new one)
    app.sdrRun.expect = { hz, until: Date.now() + 3000 };
    sdrRefused(null);
    app.sdrRun.dial = hz; // at once: the next click or step is relative to what was just asked, not to the chunk that has not come yet
    sdrDialChanged();
    return true;
  } catch (e) {
    if (app.sdrRun !== run) return false;
    sdrRefused(e, hz);
    // the fields show again the dial that is received
    sdrDialChanged();
    return e.refused ? null : false;
  }
}

/** "Tune radio here" with an SDR: the dial moves so that the signal under the click lands on the listening tone; the decoder's tones follow. */
async function tuneSdrHere(audioHz, asked) {
  const run = app.sdrRun;
  const target = dialForClick(run.dial, audioHz);
  if (!(target >= 100000 && target <= 60000000)) {
    rigNote(t('rig_refuse_range'));
    return;
  }
  asked?.();
  const step = target - run.dial; // the signal at audioHz is at the listening tone (600 Hz) afterwards: the tones move by -(audioHz - tone)
  if (!(await setSdrDial(target))) return;
  run.dial = target;
  sdrDialChanged();
  shiftTonesBy(-step);
}

/**
 * Starts the worker that brings the sound of the bridge to the decoder. It gives the run `attach` (the port of a new session) and `detach` (before a
 * session is replaced: resolves when the last block came back). The result's `next()` waits for the next turn of the worker (undefined after Stop).
 */
function startSdrPump(run, base, since) {
  const worker = new Worker(new URL('./sdr-worker.js', import.meta.url), { type: 'module' });
  const turns = [];
  let wake = null;
  let detached = null;
  let failed = null;
  const fail = (err) => {
    failed = err;
    wake?.();
    detached?.reject(err);
  };
  worker.onmessage = ({ data: m }) => {
    if (m.type === 'detached') {
      detached?.resolve();
    } else {
      turns.push(m);
      wake?.();
    }
  };
  worker.onerror = (e) => fail(new Error(e.message || 'sdr-worker'));
  worker.postMessage({ type: 'start', base, since });
  run.pump = worker;
  run.rejectBlock = fail; // the decoder died: its block never comes back
  run.wake = () => wake?.(); // Stop does not wait for the next turn
  run.attach = (port) => worker.postMessage({ type: 'port', port }, [port]);
  run.detach = () => new Promise((resolve, reject) => {
    if (failed) throw failed;
    detached = { resolve, reject };
    worker.postMessage({ type: 'port', port: null });
  });
  return {
    async next() {
      while (!turns.length && !failed && !run.cancelled) await new Promise((r) => (wake = r));
      if (failed) throw failed;
      return turns.shift();
    },
  };
}

/** Receives the SDR of the bridge: a worker polls the audio and hands it to the decoder in blocks, as a file does but at the speed of the clock. */
async function startSdr() {
  app.inputChannelCount = 0;
  renderChannelInfo();
  setState('starting');
  if (bridgeAddress('sdr-bridge').bad) {
    showError(t('bridge_bad_address'));
    app.fileDivider = null;
    setState('idle');
    return;
  }
  if (!sdrUi.link) {
    sdrUi.linkBase = bridgeAddress('sdr-bridge').base;
    sdrUi.link = new SdrLink(sdrUi.linkBase);
    sdrUi.link.onChange = renderSdr;
  }
  const link = sdrUi.link;
  let state;
  try {
    state = await link.readState();
    const typed = $('sdr-dial').value.trim() === '' ? state.dial_hz : parseDial($('sdr-dial').value);
    if (typed === null) throw Object.assign(new Error(t('sdr_dial_bad')), { custom: true });
    sdrRefused(null);
    // one that did not open gets one new try, because a person asks for it now (T44.41)
    if (sdrGone(state) && await link.open()) state = await link.readState();
    // the bridge is opening its receiver, which takes seconds: no session begins before it is there (the text of the last one stays)
    while (state.link === 'connecting' && state.audio_end === 0 && !state.error && state.name !== 'Demo' && !app.sdrOpens?.cancelled) {
      if (!app.sdrOpens) setSdrOpens({ cancelled: false });
      await new Promise((r) => setTimeout(r, 250));
      state = await link.readState();
    }
    const why = sdrNotOpened(state);
    if (why && !app.sdrOpens?.cancelled) throw Object.assign(new Error(why), { custom: true });
    if (app.sdrOpens?.cancelled) {
      setSdrOpens(null);
      app.fileDivider = null;
      setState('idle');
      return;
    }
    if (app.sdrOpens) setSdrOpens(null);
    // (only now: a receiver that is being opened cannot be tuned)
    if (Math.abs(typed - state.dial_hz) >= 1) {
      await link.set({ dial_hz: typed }).catch((e) => {
        if (!e.refused) throw e;
        sdrRefused(e, typed); // the receiver is there and keeps its frequency: that one is received
      });
      state = await link.readState();
    }
  } catch (err) {
    if (app.sdrOpens) setSdrOpens(null);
    showError(err.custom ? err.message : t(err.message === 'HTTP 404' ? 'sdr_page_no_sdr' : 'sdr_page_no_bridge'));
    app.fileDivider = null;
    setState('idle');
    return;
  }
  link.stop();
  link.start();
  const run = { cancelled: false, port: null, rejectBlock: null, link, dial: state.dial_hz };
  app.wavRun = run;
  app.sdrRun = run;
  app.wavSeconds = null;
  let active = false;
  try {
    await ensureWorker();
    await prepareContext();
    const { sourceEnd, workerEnd } = makeChannel();
    const started = waitFor('started');
    app.worker.postMessage({ type: 'start', config: newSessionConfig(SDR_RATE), port: workerEnd }, [workerEnd]);
    await started;
    active = true;
    app.rate = SDR_RATE;
    app.stats = { dropped: 0, streamTime: 0, busyMs: 0, audioS: 0, calls: 0, maxCallMs: 0 };
    setState('running');
    sdrDialChanged();

    // the sound goes from the bridge to the decoder in a worker of its own (sdr-pump.js): the timers of this page stand nearly still when it is not seen
    const pump = startSdrPump(run, link.base, state.audio_end);
    run.attach(sourceEnd);
    while (!run.cancelled) {
      if (sessionIsStale(currentConfig(SDR_RATE))) {
        await swapWavSession(run, SDR_RATE);
        if (app.stopRequested) {
          app.stopRequested = false;
          setState('stopping');
          run.cancelled = true;
          break;
        }
      }
      const turn = await pump.next();
      if (run.cancelled) break;
      if (turn.failures >= 10) throw Object.assign(new Error(t('sdr_page_no_bridge')), { custom: true }); // a fault of the SDR, not of the decoder
      if (link.state?.ended) throw Object.assign(new Error(link.state.error ? sdrFaultText(link.state.error) : t('sdr_page_no_bridge')), { custom: true });
      // the bridge was started again: it is on its own frequency, so it is asked for the one that was listened to; when it refuses, the strip says
      // so and shows the one that is received
      if (turn.again) {
        run.expect = { hz: run.dial, until: Date.now() + 10000 };
        setSdrDial(run.dial).then((ok) => {
          if (!ok) run.expect = null;
        });
      }
      if (turn.samples > 0) {
        if (run.expect && (Math.abs(turn.dial - run.expect.hz) < 0.5 || Date.now() > run.expect.until)) run.expect = null;
        if (turn.dial !== null && !run.expect && Math.abs(turn.dial - run.dial) >= 0.5) {
          run.dial = turn.dial;
          sdrDialChanged();
        }
      }
    }
  } catch (err) {
    showError(err.custom ? err.message : t(active ? 'err_worker' : 'err_start', err.message));
  } finally {
    run.pump?.terminate(); // its port goes with it
    link.stop();
    app.fileDivider = null;
    app.wavRun = null;
    app.sdrRun = null;
    sdrUi.linkBase = null; // the link was stopped: applySdr starts a fresh one
    sdrUi.link = null;
    if (active && app.worker) {
      setState('stopping');
      await finishSession();
    } else {
      app.rate = 0;
      setState('idle');
    }
    applySdr();
    renderRig();
  }
}

/** Replaces the session of a playing file by one with the receiver now chosen; the file goes on from the same frame. */
async function swapWavSession(run, rate) {
  app.swapping = true;
  renderButtons();
  try {
    await run.detach?.(); // the SDR: its sound waits in the worker until the new session is there
    if (!run.detach) run.rejectBlock = null;
    const stopped = waitFor('stopped');
    app.worker.postMessage({ type: 'stop', keepRecording: true });
    await stopped;
    run.port?.close();
    run.port = null;
    await prepareContext();
    const { sourceEnd, workerEnd } = makeChannel();
    const started = waitFor('started');
    app.worker.postMessage({ type: 'start', config: newSessionConfig(rate), port: workerEnd }, [workerEnd]);
    await started;
    if (run.attach) run.attach(sourceEnd);
    else run.port = sourceEnd;
    app.stats = { dropped: 0, streamTime: 0, busyMs: 0, audioS: 0, calls: 0, maxCallMs: 0 };
  } finally {
    app.swapping = false;
    renderDecoder();
  }
}

async function teardownAudio() {
  releaseMonitor();
  if (app.source) app.source.disconnect();
  releaseNode();
  app.source = null;
  if (app.stream) {
    for (const tr of app.stream.getTracks()) {
      tr.onended = null;
      tr.stop();
    }
  }
  app.stream = null;
  if (app.ctx) {
    app.ctx.onstatechange = null;
    try {
      await app.ctx.close();
    } catch {
      /* already closed */
    }
  }
  app.ctx = null;
  app.soundStopped = null;
}

async function stop() {
  if (app.state !== 'running') return;
  if (app.swapping) {
    // the receiver is being replaced: the swap ends first, then it stops (swapSession)
    app.stopRequested = true;
    return;
  }
  setState('stopping');
  if (app.iqRun) {
    await stopIqRun();
    return;
  }
  if (app.wavRun) {
    app.wavRun.cancelled = true;
    app.wavRun.wake?.(); // a paused file ends too
    return;
  }
  await teardownAudio();
  await finishSession();
}

/** Ends the session; `played`: a file came to its end, so its last word was not cut. */
async function finishSession(played = false) {
  app.rate = 0;
  if (app.worker) {
    const stopped = waitFor('stopped');
    app.worker.postMessage({ type: 'stop', played });
    try {
      await stopped;
    } catch (err) {
      showError(t('err_worker', err.message));
    }
  }
  app.wpm = null;
  app.chList = [];
  updateWfMarkers();
  app.level = -120;
  if (app.wf) app.wf.clearNow(); // no edge flash stays lit after the session (CR38-6)
  setState('idle');
}

// ---------- test hook: audio from memory instead of the microphone ----------

/**
 * Decodes `samples` (Float32Array at `rate` Hz) through the same worker and block format as the
 * microphone path, as fast as the worker takes them. Used by the browser tests and the
 * performance measurement; nothing is sent anywhere. Returns timing and the worker's statistics.
 * `options.config` overrides fields of the configuration, `options.context` turns on decoding
 * with context (loads the language model first). The second opinion is made in the decoder worker, so that the text does not depend on the speed of the
 * computer; `options.elsewhere` has its own worker make it, as on the air (T67.27): then give `options.pace`, how many times faster than on the air the
 * blocks come at most, `options.answerMs` shortens the time that worker has for an answer, and with
 * `options.early` the sound does not wait until that worker is ready (T67.43). `options.foreignAgainMs` shortens the
 * time after which the model of the foreign conversations is asked for again (T74.5).
 */
async function feedPcm(samples, rate = 48000, options = {}) {
  if (app.state !== 'idle') throw new Error('the decoder is busy');
  clearError();
  setState('starting');
  try {
    return await feedPcmRun(samples, rate, options);
  } catch (err) {
    app.rate = 0;
    setState('idle');
    throw err;
  }
}

/** Waits until the worker of the second opinion is there, or is known not to come. */
async function placeKnown() {
  while (!app.secondPlace) await new Promise((resolve) => setTimeout(resolve, 20));
}

async function feedPcmRun(samples, rate, options) {
  const ready = ensureWorker();
  await ready;
  if (options.context) $('context-check').checked = true;
  const loadedContext = await prepareContext();
  const contextMs = loadedContext ? loadedContext.ms : null;
  const config = { ...newSessionConfig(rate), ...(options.config || {}) };
  const { sourceEnd, workerEnd } = makeChannel();
  const started = waitFor('started');
  const tStart = performance.now();
  app.secondPlace = null;
  app.worker.postMessage({ type: 'start', config, port: workerEnd, place: options.elsewhere === true, answerMs: options.answerMs, foreignAgainMs: options.foreignAgainMs }, [workerEnd]);
  await started;
  if (options.elsewhere && !options.early) await placeKnown();
  const startMs = performance.now() - tStart;
  app.stats = { dropped: 0, streamTime: 0, busyMs: 0, audioS: 0, calls: 0, maxCallMs: 0 };
  app.inputLabel = 'test';
  app.rate = rate;
  setState('running');
  const blocks = Math.ceil(samples.length / BLOCK);
  const free = [];
  let inflight = 0;
  let next = 0;
  const t0 = performance.now();
  const due = (n) => (options.pace ? t0 + (n * BLOCK * 1000) / rate / options.pace : 0);
  await new Promise((resolve) => {
    let timer = 0;
    const pump = () => {
      while (inflight < POOL && next < blocks) {
        const early = due(next) - performance.now();
        if (early > 0) {
          clearTimeout(timer);
          timer = setTimeout(pump, early);
          return;
        }
        const buffer = free.pop() || new ArrayBuffer((HEADER + BLOCK) * 4);
        const view = new Float32Array(buffer);
        view[0] = 0;
        view[1] = next;
        const part = samples.subarray(next * BLOCK, (next + 1) * BLOCK);
        view.set(part, HEADER);
        if (part.length < BLOCK) view.fill(0, HEADER + part.length);
        sourceEnd.postMessage(buffer, [buffer]);
        inflight++;
        next++;
      }
      if (next >= blocks && inflight === 0) resolve();
    };
    sourceEnd.onmessage = (e) => {
      inflight--;
      free.push(e.data);
      pump();
    };
    pump();
  });
  const wallMs = performance.now() - t0;
  setState('stopping');
  const stopped = waitFor('stopped');
  app.worker.postMessage({ type: 'stop', played: true });
  await stopped;
  sourceEnd.close();
  app.rate = 0;
  setState('idle');
  return { wallMs, startMs, audioS: samples.length / rate, contextMs, stats: { ...app.stats }, loaded: app.loaded };
}
window.__cwTest = { cq: () => app.cq, config: () => currentConfig(8000), unloadWouldLose, magnify: () => app.magnify, listenWanted: () => listenWanted(), listenAtFrontier: () => listenAtFrontier(), probeIq: (file, xattr) => probeIq(file, xattr), waiterCount: (type) => (app.waiters.get(type) || []).length, workerMessage: (m) => onWorkerMessage(m), openFile: (file, xattr, how) => openWavFile(file, xattr, how), offer: () => app.iqOffer && { name: app.iqOffer.file.name }, iq: () => app.iq && { name: app.iq.info.name, centerHz: iqCenterHz() }, closeIq, feedPcm, shortcutIds: () => Object.keys(SHORTCUT_HANDLERS), shortcutTable: () => SHORTCUTS.map((x) => x.id), watchList: () => watchList(app.watchValid), start: () => start(), stop: () => stop(), closeFile: () => closeFile(), toggleRecording: () => toggleRecording(), exitCompact: () => exitCompact(), compact: () => ({ mode: compact.mode, inMain: compactElements().bar.ownerDocument === document, speedText: compactElements().wpm.textContent, stateText: compactElements().state.textContent, unitHidden: compactElements().unit.hidden, nextHidden: compactElements().next.hidden, nextText: compactElements().next.textContent }), inject: (events) => onEvents(events), cardsJson: (json) => onWorkerMessage({ type: 'cards', json }), channelsJson: (json) => onWorkerMessage({ type: 'channels', json }), channelLabels: () => Object.fromEntries(app.channelCalls), alerts: () => app.alerts, beeps: () => app.beeps, waterfallInfo: () => app.wf && { rows: app.wf.rowsAdded, geometry: app.wf.g }, axisLabels: () => app.wf.ticks().map((x) => x.label), rigStatus: () => rigStatusText(), spotsSent: () => ({ node: spotsState.nodeSent, radio: spotsState.radioSent }), spotsStatus: () => spotsStatusText(), spotsDot: () => { const d = compactElements().spots; return { hidden: d.hidden, state: d.dataset.state, title: d.title }; }, txSent: () => rigState.txSent, tuneRadio: (hz) => tuneRadioHere(hz), text: () => app.transcript.plainText({ clock: false }), diffText };

// ---------- contests and their rules (T15.21) ----------

/** Asks the decoder for the contest catalogue and fills the choice. */
async function loadCatalogue() {
  try {
    await ensureWorker();
    app.worker.postMessage({ type: 'catalogue' }); // the answer comes as a `catalogue` message
  } catch (err) {
    // no catalogue: the manual exchange works as before
    console.warn(t('catalogue_error', err.message));
  }
}

/** The manual exchange is chosen only when no contest of the catalogue is (as in the program: the contest names its exchange). */
function syncExchangeField() {
  $('exchange-field').hidden = app.ws !== 'contest' || app.contest !== '';
}

/** The contests the list shows for the receiver that is on (T52.8; the program's `contest_list`): the entries of its mode (an entry without a mode is CW), and the chosen one whatever its mode. */
function contestListed(entry, rtty, chosen) {
  return (entry.mode === 'rtty') === rtty || (chosen !== '' && entry.id === chosen);
}

/** The name of a contest on the list: `[CW]` or `[RTTY]` after it when the entry is of the other mode than the receiver that is on (the program's `contest_label`). */
function contestLabel(entry, rtty) {
  const mark = entry.mode === 'rtty' ? 'RTTY' : 'CW';
  // a name that already says its mode in brackets (`… (CW)`) gets no second mark
  return (entry.mode === 'rtty') === rtty || entry.name.includes(`(${mark})`) ? entry.name : `${entry.name} [${mark}]`;
}

/** Fills the choice of the contest for the receiver that is on; the chosen contest is never lost by a switch of the receiver. */
function fillContestList() {
  const sel = $('contest-select');
  const rtty = rttySelected();
  const key = `${rtty ? 'rtty' : 'cw'}|${app.contest}|${app.catalogue.length}`;
  if (sel.dataset.listKey === key) return;
  sel.dataset.listKey = key;
  for (const o of [...sel.options]) if (o.value) o.remove();
  // by name, as in the program
  const byName = (c) => c.name.toLowerCase();
  const listed = app.catalogue.filter((c) => contestListed(c, rtty, app.contest)).sort((a, b) => (byName(a) < byName(b) ? -1 : byName(a) > byName(b) ? 1 : 0));
  for (const c of listed) {
    const o = document.createElement('option');
    o.value = c.id;
    o.textContent = contestLabel(c, rtty);
    sel.append(o);
  }
  sel.value = app.contest;
}

function onCatalogue(json) {
  app.catalogue = Array.isArray(json) ? json : [];
  app.contest = app.catalogue.some((c) => c.id === store.get('contest', '')) ? store.get('contest', '') : '';
  $('contest-select').dataset.listKey = '';
  fillContestList();
  syncExchangeField();
  syncContestHint();
  sendView();
}

/** The line about the rules under the choice of the contest (Settings, Context, as in the program): the kind of rule, its date, the warning for the many-signals mode. */
function renderRule() {
  const entry = app.catalogue.find((c) => c.id === app.contest);
  const block = $('contest-rule');
  block.hidden = !entry || app.ws !== 'contest';
  if (!entry) return renderRuleStatus();
  // a rule about CW decoders is not shown as a rule of RTTY (L7-U6); some RTTY contests have one of their own (T67.19)
  if (rttySelected() && (entry.mode !== 'rtty' || entry.rule === 'unknown')) {
    block.className = 'rule-block unknown';
    $('rule-name').textContent = entry.name;
    $('rule-text').textContent = t('rule_rtty');
    $('rule-source').hidden = true;
    $('rule-stamp').textContent = '';
    $('rule-multi').hidden = true;
    return renderRuleStatus();
  }
  block.className = `rule-block ${entry.rule}`;
  $('rule-name').textContent = entry.name;
  // the kind of rule in the language of the operator (the catalogue holds no prose); an old entry keeps its own sentence
  $('rule-text').textContent = entry.kind ? t(`rule_${entry.kind}`) : entry.rule === 'unknown' || !entry.note ? t('rule_unknown') : entry.note;
  $('rule-source').hidden = !entry.rule_source;
  $('rule-source').textContent = entry.rule_source ? t('rule_source', entry.rule_source) : '';
  $('rule-stamp').textContent = entry.checked ? t('rule_stamp', entry.checked) : t('rule_stamp_no_date');
  // the contest allows a one-signal decoder, but the many-signals mode is a multi-channel decoder by its rules
  const warn = entry.rule === 'single_ok' && $('mode-select').value === 'multi';
  $('rule-multi').hidden = !warn;
  $('rule-multi').textContent = warn ? t('rule_multi_warn') : '';
  renderRuleStatus();
}

/** The warning of the contest rules in the status bar (as the program's `rule_warning`): the contest allows a one-signal decoder, the many-signals mode is on; or the contest forbids decoders. */
function renderRuleStatus() {
  const entry = app.catalogue.find((c) => c.id === app.contest);
  const warn = Boolean(entry) && app.ws === 'contest' && !rttySelected() && entry.rule === 'single_ok' && $('mode-select').value === 'multi';
  const forbidden = decoderForbidden();
  const text = forbidden ? t('rule_forbidden_status') : warn ? t('rule_multi_warn') : '';
  $('status-rule').classList.toggle('forbidden', forbidden);
  syncAssistedTag();
  if ($('status-rule').textContent !== text) $('status-rule').textContent = text;
}

// ---------- the "my callsign" alarm ----------

const BANNER_MS = 10000; // as BANNER_S of cw_lang::alert
/** An exact alarm of the final text and one of the first reading for a similar callsign are one call within this time, seconds (`SECOND_NEAR_S` of cw_lang::alert). */
const SECOND_NEAR_S = 8;
const MARK_MS = 10000;
const KIND_RANK = { partial: 0, near: 1, exact: 2 };
const KIND_SIGN = { exact: '●', near: '◐', partial: '○' };

/** Ranks an alarm: the one for the own callsign is always above one for a watched callsign, then the kind (as cw_lang::alert). */
function alertRank(alert) {
  return (alert.watched ? 0 : 3) + KIND_RANK[alert.kind];
}
// the beeps of cw_app::alert::pattern_for: Exact = two tones, the others one; tone 90 ms, gap 40 ms
const BEEP_TONES = { exact: [1318, 1760], near: [1318], partial: [1318] };

function utcClock(streamT) {
  return utcAt(streamT).slice(11, 19);
}

/** The second `streamT` of the session as an ISO time in UTC; an outage of the receiver before it counts (T44.41). */
function utcAt(streamT) {
  return new Date(unixAt(app.anchorMs / 1000, app.clockPoints, streamT) * 1000).toISOString();
}

/**
 * How long the receiver of the bridge has been away now, seconds, while the hours of the session do not know it yet. After Stop the ages stand as
 * they were seen last, until the next source runs (as `CwApp::outage_step` of the program).
 */
function awayNow() {
  if (app.sdrRun) {
    const lost = sdrLinkLost() !== null || Boolean(sdrUi.link?.error);
    app.away = app.outage.look(lost, app.stats.streamTime, performance.now() / 1000, app.clockPoints);
  } else {
    app.outage = new Outage();
    if (app.state === 'running') app.away = 0;
  }
  return app.away;
}

/** How old the second `at` of the session is by the clock: every age of the page (`CwApp::ages` of the program). Without an outage `streamTime - at`. */
function ageOf(at) {
  const now = app.stats.streamTime;
  return now - at + awayBetween(app.anchorMs / 1000, app.clockPoints, at, now) + awayNow();
}

/** While the receiver is away no sound comes, so nothing else asks for the ages again: the lists of the worker, the triangles, the alarm. */
function outageStep() {
  const away = awayNow();
  app.wf?.tellAge();
  if (away === app.awayTold) return;
  app.awayTold = away;
  if (app.state === 'running') app.worker?.postMessage({ type: 'away', s: away });
  updateWfMarkers();
}

/**
 * The receiver of the bridge came back after an outage: the hours follow it from the second `at` on, and a line tells where the text of before ends.
 * No text before it, no line; when nothing was read since the outage before, its line gives way to this one (as the program).
 */
function receiverIsBack(at, unix, late = 0) {
  app.clockPoints.push({ t: at, unix });
  if (app.transcript.isEmpty()) return;
  // the hour was told for the middle of the silence, `late` s before `at` when that sound had been fetched already; the receiver was back at its end
  const clock = new Date((unix - late + 1.5) * 1000).toISOString().slice(11, 19);
  if (app.outageLine) app.transcript.dropIdleDivider(app.outageLine);
  app.outageLine = { t: at, clock, text: t('rx_divider', sdrShownName(), clock), divider: true };
  app.transcript.addMark(app.outageLine);
}

function kindLabel(kind, watched) {
  return watched ? t(`alert_watch_${kind}`, watched) : t(`alert_${kind}`);
}

/** The title of an alarm; one for a callsign that only the second opinion has says so (T67.16). */
function alarmTitle(a) {
  const title = kindLabel(a.kind, a.watched);
  return a.second ? `${title} (${t('rev_second')})` : title;
}

/** When the alarm on the screen was sent: the clock, or how long ago for one of the second opinion, which comes seconds later (T67.16; the program's `alert_when`). */
function alarmWhen(a) {
  return a.second ? ageText(Math.max(0, ageOf(a.t_end)), t) : a.clock;
}

/** The line of the banner: what was heard, when and where. */
function alarmLine(a) {
  return t('alert_line', a.heard, alarmWhen(a), Math.round(a.freq_hz));
}

/** Brings the place of an alarm in the text into view. */
function goToAlarm(a) {
  $('channel-select').value = '';
  app.transcript.filterChannel(null);
  app.transcript.scrollToTime(a.channel, a.t_end);
}

/** Splits what was typed (commas, semicolons, spaces) into upper-case callsigns, at most 40 of at most 20 characters, without repeats. */
export function parseWatch(text) {
  const out = [];
  for (const raw of String(text).split(/[\s,;]+/)) {
    const c = raw.toUpperCase();
    if (c !== '' && c.length <= 20 && !out.includes(c)) out.push(c);
    if (out.length === 40) break;
  }
  return out;
}

/** The watched callsigns that count: the typed list and, while the DX area is on, the DX callsign of its card. */
function watchList(valid) {
  const dx = app.ws === 'dx' ? dxCallInForce() : '';
  const list = [...valid];
  if (dx !== '' && !list.includes(dx)) list.push(dx);
  return list;
}

/** The watched callsign that alarms once and stays quiet while it is heard: the DX callsign of the card, unless the typed list has it too (PD-3). */
function watchQuiet(valid) {
  const dx = app.ws === 'dx' ? dxCallInForce() : '';
  return dx !== '' && !valid.includes(dx) ? [dx] : [];
}

/** Checks the typed watch list with the rule of the alarm and tells the running session. */
async function applyWatch() {
  const typed = parseWatch($('watch-input').value);
  store.set('watch', typed.join(', '));
  const seq = ++app.watchSeq;
  const valid = [];
  const bad = [];
  for (const call of typed) {
    const id = ++app.tuneSeq;
    const answer = await new Promise((resolve) => {
      app.tuneWaiters.set(id, resolve);
      ensureWorker();
      app.worker.postMessage({ type: 'checkcall', id, call });
    });
    if (answer.ok) valid.push(answer.call);
    else bad.push(call);
  }
  if (seq !== app.watchSeq) return; // an older check must not undo a newer one
  app.watchValid = valid;
  $('watch-error').hidden = bad.length === 0;
  keepText($('watch-error'), bad.length ? () => t('watch_invalid', bad.join(', ')) : null);
  renderAlertList();
  sendWatch();
}

function sendWatch() {
  if (app.worker && app.state === 'running') app.worker.postMessage({ type: 'watch', calls: watchList(app.watchValid), quiet: watchQuiet(app.watchValid) });
}

function onMyCall(e) {
  // the time of the callsign itself, not of the paragraph it is in, which can be minutes long (T67.46a)
  const alert = { ...e, clock: utcClock(e.t_start ?? e.t_end), session: app.sessionNo ?? 0 };
  app.transcript.addHighlight({ channel: e.channel, t_start: e.t_start, t_end: e.t_end, kind: e.quiet ? 'near' : e.kind });
  // a second hit of the same kind in one transmission is marked in the text and is not a second row, banner or beep (L8-d6); one of the first reading comes
  // as it would without a second opinion and takes the row of one of the final text (T67.16); an exact one of that has the row of the similar callsign that
  // the first reading had there, whichever came first: it is one call. As in `AlertCenter::register`
  const ofCall = (a) => a.session === alert.session && a.channel === e.channel && (a.watched ?? null) === (e.watched ?? null);
  const same = (a) => ofCall(a) && a.t_para === e.t_para && a.kind === e.kind;
  if ([...app.alerts, ...app.alertsReplaced].some((a) => same(a) && (e.second || !a.second))) return;
  const corrects = (x, y) => x.second && x.kind === 'exact' && y.kind !== 'exact' && y.t_start - x.t_end <= SECOND_NEAR_S && x.t_start - y.t_end <= SECOND_NEAR_S;
  const corrected = (a) => ofCall(a) && corrects(alert, a);
  const rows = app.alerts.filter((a) => !same(a) && !corrected(a));
  const hasRow = !rows.some((a) => ofCall(a) && corrects(a, alert));
  app.alertsReplaced = [...app.alertsReplaced, ...app.alerts.filter(corrected), ...(hasRow ? [] : [alert])].slice(-20);
  app.alerts = [...(hasRow ? [alert] : []), ...rows].slice(0, 20);
  // a new alarm replaces the banner only when there is none or it is of the same or a stronger kind
  const now = Date.now();
  const old = app.banner;
  if (!old || now - old.shownAt >= BANNER_MS || alertRank(e) >= alertRank(old.alert)) {
    app.banner = { alert, shownAt: now };
    renderBanner();
    if (e.kind === 'exact') {
      $('alert-banner').classList.remove('flash');
      void $('alert-banner').offsetWidth;
      $('alert-banner').classList.add('flash');
    }
  }
  app.alarmMarks.set(e.channel, now + MARK_MS);
  updateWfMarkers();
  renderAlertList();
  if (document.hidden || !document.hasFocus()) markTitle(true);
  // one beep for the events of a batch: the alarm for the own callsign first, then the stronger kind
  if ($('alert-sound').checked && (!app.pendingBeep || alertRank(e) >= alertRank(app.pendingBeep))) app.pendingBeep = e;
}

/** Plays the beep chosen by onMyCall for the batch of events that was just handled. */
function flushBeep() {
  const e = app.pendingBeep;
  app.pendingBeep = null;
  if (e) beep(e.kind);
}

/** A film as the worker sent it, with what the page knows about the contact: the callsigns, the band and the date. */
function filmOf(m) {
  const { script, cuts, me } = JSON.parse(m.json);
  const clock = utcClock(script.answer_s);
  // the clock of a played file is that of the playback: when the sound was made is not known
  const day = app.fileSession ? '' : utcAt(script.answer_s).slice(0, 16).replace('T', ' ');
  const field = app.ws === 'dx' ? dxCallInForce() : '';
  const r = app.fileSession ? null : rigReading();
  return { session: app.sessionNo ?? 0, script, cuts, sound: m.sound, me: me || app.myCall, dx: script.dx ?? field, band: r ? bandName(r.state.freq_hz) : '', when: day && `${day} UTC`, clock };
}

/** Asks the worker for the film of the contact that is going on; null when there is none. */
async function filmNow() {
  if (app.state !== 'running' || !app.worker) return null;
  const answer = waitFor('filmnow');
  app.worker.postMessage({ type: 'filmnow' });
  const m = await answer.catch(() => null);
  return m?.json ? filmOf(m) : null;
}

/** The buttons of the cards are there when there is something to show. */
function renderReplayButtons() {
  const any = (app.replay?.films.length ?? 0) > 0;
  $('alerts-replay-btn').hidden = !any;
  $('dx-replay-btn').hidden = !any;
}

function initReplay() {
  app.replay = new ReplayUi({
    $,
    t,
    lang: () => app.lang,
    texts: async (lang) => { await loadLanguage(lang); return STRINGS[lang]; },
    myCall: () => app.myCall,
    download: downloadBlob,
    ask: filmNow,
    opened: () => { if ($('replay-dialog').hidden) dialogReturnFocus = document.activeElement; },
    // not the button of the reception: Enter there would stop it
    closed: () => restoreDialogFocus($('decoded-text')),
    changed: renderReplayButtons,
  });
  app.replay.bind();
  $('alert-replay-btn').addEventListener('click', () => {
    const a = app.banner?.alert;
    if (a) void app.replay.openFor({ session: a.session, t: a.t_end });
  });
  for (const id of ['alerts-replay-btn', 'dx-replay-btn']) $(id).addEventListener('click', () => void app.replay.openFor());
}

function closeAlarmBanner() {
  app.banner = null;
  renderBanner();
}

function renderBanner() {
  const b = app.banner;
  const el = $('alert-banner');
  el.hidden = !b;
  if (b) {
    const a = b.alert;
    // a film needs the whole own callsign (or one with a letter wrong) in CW, and is made of the first reading
    $('alert-replay-btn').hidden = Boolean(a.watched || a.second) || a.kind === 'partial' || app.sessionDecoder === 'rtty';
    // one of the second opinion has no film: its place in the text
    $('alert-show-btn').hidden = !a.second;
    $('alert-banner-title').textContent = alarmTitle(a);
    // a line that says how long ago it was changes every second: a screen reader reads its title only
    if (a.second) $('alert-banner-line').setAttribute('aria-live', 'off');
    else $('alert-banner-line').removeAttribute('aria-live');
    $('alert-banner-line').textContent = alarmLine(a);
  }
  syncBannerPicture();
}

/** The banner lies over the top of the waterfall: the vertical picture begins under it, so that it hides none of the newest rows (FUNC6.4; the program's
 *  banner is an area over the waterfall too). Measured after its text is set and again when it wraps. */
function syncBannerPicture() {
  const el = $('alert-banner');
  app.wf?.setCovered(el.hidden ? 0 : el.offsetHeight);
}

function renderAlertList() {
  const list = $('alert-list');
  // armed (own callsign or a watch list) the card says "brak" until the first alarm, as the chips do; unarmed and empty it takes no room.
  // The Learn area has no card of the alarms (decision of 2026-12-21: it only takes room; the program shows none there): the banner stays
  $('alerts-panel').hidden = app.ws === 'learn' || (app.alerts.length === 0 && !app.myCall && app.watchValid.length === 0);
  updateSideVisibility();
  list.dataset.empty = t('none'); // "brak", as the chips and the worked list say it
  list.replaceChildren(
    ...app.alerts.map((a) => {
      const li = document.createElement('li');
      li.className = a.kind;
      // one line, as the program's list: the kind as a sign, the sentence of the banner (its quotation marks are the language's), the kind in
      // words in the tooltip (L8-d5), at the end whose reading it is (T67.16)
      li.title = `${alarmTitle(a).replace('⚑ ', '')}\n${t('alert_hist_tip')}`;
      li.textContent = `${KIND_SIGN[a.kind]} ${t('alert_line', a.heard, a.clock, Math.round(a.freq_hz))}${a.second ? ` · ${t('rev_second')}` : ''}`;
      li.addEventListener('click', () => goToAlarm(a));
      return li;
    }),
  );
}

/** The browser tab says an alarm came while the page was out of sight, until the page is back. */
function markTitle(on) {
  app.titleMarked = on;
  document.title = (on ? t('mycall_title_mark') : '') + t('app_title');
}

/** Plays the beep of an alarm kind with Web Audio (only after the user turned the sound on). */
function beep(kind) {
  const volume = Number($('alert-volume').value);
  const tones = BEEP_TONES[kind] || BEEP_TONES.near;
  app.beeps.push({ kind, tones, volume });
  const ctx = app.ctx || app.alertCtx;
  if (!ctx || ctx.state !== 'running') return;
  let at = ctx.currentTime + 0.02;
  for (const hz of tones) {
    const osc = ctx.createOscillator();
    const gain = ctx.createGain();
    osc.frequency.value = hz;
    gain.gain.setValueAtTime(0, at);
    gain.gain.linearRampToValueAtTime(volume, at + 0.008);
    gain.gain.setValueAtTime(volume, at + 0.082);
    gain.gain.linearRampToValueAtTime(0, at + 0.09);
    osc.connect(gain).connect(ctx.destination);
    osc.start(at);
    osc.stop(at + 0.09);
    at += 0.09 + 0.04;
  }
}

/** Creates the audio context of the beep inside a click (browsers allow sound only after one). */
function enableAlertAudio() {
  if (app.alertCtx || typeof AudioContext === 'undefined') return;
  try {
    app.alertCtx = new AudioContext({ latencyHint: 'interactive' });
    app.alertCtx.resume();
  } catch {
    app.alertCtx = null;
  }
}

/** Checks the callsign field with the rule of the alarm (in the decoder) and tells the session. */
async function applyMyCall() {
  const raw = $('my-call-input').value.trim();
  const seq = ++app.myCallSeq; // a slower answer for an older text must not undo a newer one
  const err = $('my-call-error');
  if (raw === '') {
    app.myCall = '';
    err.hidden = true;
    $('my-call-input').removeAttribute('aria-invalid');
  } else {
    try {
      await ensureWorker();
    } catch {
      return; // the decoder did not load: the error is shown elsewhere
    }
    const id = ++app.tuneSeq;
    const answer = await new Promise((resolve) => {
      app.tuneWaiters.set(id, resolve);
      app.worker.postMessage({ type: 'checkcall', id, call: raw });
    });
    if (seq !== app.myCallSeq) return;
    app.myCall = answer.ok ? answer.call : '';
    // the field gets the checked spelling only if it still holds the text that was checked: text typed while the check was on its way
    // stays (its own change event follows and is checked in turn)
    if (answer.ok && $('my-call-input').value.trim() === raw) $('my-call-input').value = answer.call;
    err.hidden = answer.ok;
    err.textContent = answer.ok ? '' : t('my_call_invalid');
    if (answer.ok) $('my-call-input').removeAttribute('aria-invalid');
    else $('my-call-input').setAttribute('aria-invalid', 'true');
  }
  store.set('mycall', app.myCall);
  renderRig(); // the spots follow the callsign (their status and the node)
  renderBar();
  if (app.sideCards) app.sideCards.renderCallHint(); // the hint beside the exchange card is for an empty callsign
  renderAlertList(); // the card of the alarms appears when the alarm is armed
  if (app.worker && app.state === 'running') {
    app.worker.postMessage({ type: 'alert', call: app.myCall, near: $('alert-near').checked, partial: $('alert-partial').checked });
  }
}

// ---------- the bar (Ctrl+.) ----------

const compact = { mode: 'off', win: null, el: null };

function compactElements() {
  if (!compact.el) {
    compact.el = {
      bar: $('compact-bar'), state: $('cb-state'), wpm: $('cb-wpm'), unit: $('cb-unit'), meter: $('cb-meter'), level: $('cb-level'),
      alert: $('cb-alert'), next: $('cb-next'), spots: $('cb-spots'), kbd: $('cb-kbd'), text: $('cb-text'),
    };
  }
  return compact.el;
}

/** The last `n` characters of a string of characters (the end of the current paragraph). */
export function tailOf(chars, n) {
  let cut = Math.max(0, chars.length - n);
  // never in the middle of a word ("SP9XYZ" shown as "9XYZ" reads as another callsign): start after the white space
  const blank = (c) => /\s/.test(c.shown);
  while (cut > 0 && cut < chars.length && !blank(chars[cut]) && !blank(chars[cut - 1])) cut++;
  // one run wider than the bar (RYRYRY…, a long noise run): no cut avoids a word, so the plain end with a "…" in front, not an
  // empty bar (the program does the same, L5-7)
  if (chars.length > 0 && cut >= chars.length) {
    const keep = Math.max(1, n - 1);
    return [{ ...chars[chars.length - keep], shown: '…' }, ...chars.slice(-keep)];
  }
  return chars.slice(cut);
}

/** Draws the bar: speed, level, the alarm, and the end of the newest paragraph with a text (kinds and alarms keep their look). */
function updateCompact() {
  if (compact.mode === 'off') return;
  const el = compactElements();
  const doc = el.bar.ownerDocument;
  // RTTY has no words per minute: the bar says rate, shift, polarity and mark tone, as the status bar does
  // the state place (T39.43): the tempo while the decoder runs; else stopped, or no input when the level has been silent for five seconds
  const running = app.state === 'running';
  const noInput = running && app.level <= -100 && performance.now() / 1000 - app.levelClock.aboveSilentS > 5;
  const lost = sdrLinkLost();
  let stateText = lost ? t(lost) : !running ? t('bar_stopped') : app.decoderFailed ? t('state_decoder_failed') : noInput ? t('bar_no_input') : '';
  // an IQ recording that is open: the bar says so with the start of its name (the panel has no room in this window)
  if (!running && app.iq && app.state === 'idle') stateText = iqCompactLabel();
  // one row (below 96 px): the state without the shortcut after the dot, as the program's bar says it
  if (stateText && doc.defaultView.matchMedia('(max-height: 95px)').matches) stateText = stateText.split(' · ')[0];
  if (el.state.textContent !== stateText) el.state.textContent = stateText;
  el.state.hidden = !stateText;
  el.wpm.hidden = !!stateText;
  el.wpm.textContent = rttySelected() ? rttyStatusText() : app.wpm === null || levelWordNow() === 'silent' ? t('no_wpm') : String(Math.round(app.wpm));
  el.unit.hidden = !!stateText || rttySelected();
  // the keyboard is with this window: its frame and label (T39.43)
  const focused = doc.hasFocus();
  el.bar.classList.toggle('kbd-focus', focused);
  el.kbd.hidden = !focused;
  const lit = litSegments(app.level);
  [...el.meter.children].forEach((seg, i) => (seg.className = i < lit ? (i === 3 ? 'hot' : 'on') : ''));
  const b = app.banner;
  el.alert.hidden = !b;
  if (b) el.alert.textContent = `${alarmTitle(b.alert)}  ${b.alert.heard}${b.alert.second ? `  ${alarmWhen(b.alert)}` : ''}`;
  // the next station of the queue (T50.10, P5): in the Contest and DX areas, as a line of the bar; the keys of the queue stay with the main window
  // the longest one the bar has room for (FUNC2.9; the program's `bar_next_ui`)
  const lines = radarArea() ? nextLines(app.lastRadar, t) : [];
  el.next.hidden = !lines.length;
  el.next.classList.toggle('free', nextIsFree(app.lastRadar));
  if (!lines.length) {
    el.next.textContent = '';
    compact.nextKey = null; // the same line again is written again
  }
  // what stands beside it takes room too (the word of the level, the alarm, the label of the keyboard)
  const beside = [...(el.next.parentElement?.children || [])].map((c) => (c === el.next ? '' : c.offsetWidth));
  const key = `${lines.join('\n')}|${el.next.parentElement?.clientWidth}|${beside}`;
  if (lines.length && compact.nextKey !== key) {
    compact.nextKey = key;
    for (const l of lines) {
      el.next.textContent = l;
      if (el.next.scrollWidth <= el.next.clientWidth) break;
    }
  }
  // the spots (M41): a dot while the switch is on, in the colour of the state, the sentence on hover (as the program's small bar)
  renderSpotsDot(spotsView());
  // a paragraph that a second opinion emptied has nothing to show here: the newest one with a text (T67.7; `newest_text` of the program)
  const row = app.transcript.rows.findLast((r) => r.emptied !== true);
  const width = el.text.clientWidth || 600;
  // characters of the monospace font that fit: the size of the text is the one of the bar's height (T39.43)
  const size = parseFloat(getComputedStyle(el.text).fontSize) || 30;
  const fit = Math.max(8, Math.floor(width / (size * 0.6)));
  el.text.replaceChildren(
    ...(row ? tailOf(row.chars, fit) : []).map((c) => {
      const s = doc.createElement('span');
      s.textContent = c.shown;
      s.className = c.span.className;
      return s;
    }),
  );
}

async function enterCompact() {
  app.wf?.backLive(); // the small bar has no waterfall to stand still (FUNC8.5)
  const el = compactElements();
  el.bar.hidden = false;
  if ('documentPictureInPicture' in window && window.documentPictureInPicture) {
    try {
      // needs a user gesture (the button or Ctrl+K is one); the window never outlives this page
      const win = await window.documentPictureInPicture.requestWindow({ width: 900, height: 110 });
      for (const sheet of document.styleSheets) {
        if (sheet.href) {
          const link = win.document.createElement('link');
          link.rel = 'stylesheet';
          link.href = sheet.href;
          win.document.head.append(link);
        }
      }
      win.document.documentElement.lang = document.documentElement.lang; // the fonts of Japanese, Chinese and Korean go by it
      win.document.documentElement.dataset.theme = document.documentElement.dataset.theme || 'dark';
      win.document.documentElement.dataset.safe = document.documentElement.dataset.safe || '0';
      win.document.documentElement.style.cssText = document.documentElement.style.cssText;
      win.document.body.classList.add('compact');
      win.document.body.append(el.bar);
      win.addEventListener('pagehide', () => exitCompact(true));
      win.document.addEventListener('keydown', onKeydown);
      compact.win = win;
      compact.mode = 'pip';
      updateCompact();
      return;
    } catch {
      /* refused or not allowed: the page folds in place */
    }
  }
  document.body.classList.add('compact');
  compact.mode = 'inline';
  updateCompact();
}

function exitCompact(fromWindow = false) {
  if (compact.mode === 'off') return;
  const el = compactElements();
  if (compact.mode === 'pip' && compact.win) {
    document.body.append(el.bar); // back in the page, before the window goes away
    if (!fromWindow) compact.win.close();
  }
  document.body.classList.remove('compact');
  el.bar.hidden = true;
  compact.mode = 'off';
  compact.win = null;
}

function toggleCompact() {
  if (compact.mode === 'off') enterCompact();
  else exitCompact();
}

// ---------- marks and shortcuts ----------

/** The stream times of the marks of the running session (the Learn area shows the rows they cover, T59.5). */
function learnMarkTimes() {
  const tr = app.transcript;
  return tr ? tr.marks.filter((m) => !m.divider && m.session === tr.session).map((m) => m.t) : [];
}

/**
 * "Copy all" and "Download .txt" are off while there is no text, with the reason as their tooltip and description (T59.5); the page calls
 * this whenever the text gains or loses its first or last line, and after a change of the language.
 */
function syncTextButtons() {
  const tr = app.transcript;
  if (!tr) return;
  const empty = !tr.hasText();
  for (const [id, tipKey] of [['copy-btn', 'copy_all_tip'], ['download-btn', null]]) {
    const b = $(id);
    b.disabled = empty;
    b.title = empty ? t('no_text_yet') : tipKey ? t(tipKey) : '';
    if (empty) b.setAttribute('aria-description', t('no_text_yet'));
    else b.removeAttribute('aria-description');
  }
}

/**
 * Whether leaving the page (F5, closing the tab) would lose something (T59.3): a decoder that runs, or text on the screen. The session
 * journal is not saved by the page, so the text and the journal are gone with the page.
 */
function unloadWouldLose() {
  return ['starting', 'running', 'stopping'].includes(app.state) || Boolean(app.transcript?.hasText());
}

/** The browser asks before the page is left while `unloadWouldLose` (T59.3). A test browser (WebDriver) is not asked: it reloads pages on purpose. */
function initUnloadGuard() {
  window.addEventListener('beforeunload', (e) => {
    if (navigator.webdriver || !unloadWouldLose()) return;
    e.preventDefault();
    e.returnValue = ''; // the text of the question is the browser's own
  });
}

/**
 * The button "Mark" (T59.4), for a hand without the keys: a tap is Ctrl+B (the last 15 s), a long press (or the right button) opens the
 * window of Ctrl+Shift+B to type what was really sent. A long press must not be followed by the mark of the click that ends it.
 */
function initMarkButton() {
  const b = $('mark-btn');
  const LONG_PRESS_MS = 500;
  let timer = null;
  let long = false;
  const cancel = () => {
    clearTimeout(timer);
    timer = null;
  };
  b.addEventListener('pointerdown', (e) => {
    if (e.button !== 0) return;
    long = false;
    cancel();
    timer = setTimeout(() => {
      timer = null;
      long = true;
      openMarkDialog();
    }, LONG_PRESS_MS);
  });
  for (const type of ['pointerup', 'pointerleave', 'pointercancel']) b.addEventListener(type, cancel);
  b.addEventListener('click', (e) => {
    // a click of the keyboard (Enter, Space: `detail` 0) is always a mark: a long press whose release did not reach the button (the window
    // covered it) must not swallow it
    if (long && e.detail !== 0) {
      long = false;
      return; // the press that opened the window
    }
    long = false;
    markBad('');
  });
  // the menu of a long press on a touch screen, and the right button of a mouse, open the window as well; a window that is open (the timer
  // of the same press opened it) is not opened again, which would drop what is typed
  b.addEventListener('contextmenu', (e) => {
    e.preventDefault();
    cancel();
    long = true; // a click that may end this press is not a mark
    if ($('mark-dialog').hidden) openMarkDialog();
  });
}

/**
 * Ctrl+B: the last 15 s were decoded wrongly. The mark goes to the text, the copy, and the session journal. `at` is the stream time
 * the mark is put at (T59.2: Ctrl+Shift+B passes the time the window was opened, so that the 15 s cover what the typed text is
 * about); without it, now. A run that is being stopped still takes the mark (a window left open to the end of a file, T59.2).
 */
function markBad(text = '', at = null) {
  if (!['running', 'stopping'].includes(app.state) || !app.worker) return;
  const t0 = Number.isFinite(at) ? at : app.stats.streamTime;
  const clock = utcClock(t0);
  app.transcript.addMark({ t: t0, clock, mergeable: text === '' }); // repeated marks within seconds are one line with a count (T59.5); the journal below has each
  app.worker.postMessage({ type: 'mark', kind: 'bad', text, t: t0 });
  app.learnView?.render(); // a row of the Learn area that the mark covers shows it (T59.5)
  flashStatus(t('marked'));
}

/** The stream time at which the window of Ctrl+Shift+B was opened (T59.2); null while it is closed. */
let markOpenedAt = null;

/** Ctrl+Shift+B: the same as Ctrl+B, and the real text is typed in a small window. */
function openMarkDialog() {
  if (app.state !== 'running' || !app.worker) return;
  if ($('mark-dialog').hidden) {
    dialogReturnFocus = document.activeElement;
    markOpenedAt = app.stats.streamTime;
  }
  $('mark-input').value = '';
  $('mark-dialog').hidden = false;
  $('mark-input').focus();
}

/** Closes the window of Ctrl+Shift+B without a mark (Esc, the cross, a click on the backdrop): the typed text is dropped. */
function closeMarkDialog() {
  $('mark-dialog').hidden = true;
  markOpenedAt = null;
  restoreDialogFocus($('run-btn'));
}

/**
 * Saves the window of Ctrl+Shift+B (Enter, "Save", or the end of the run while it is open): the mark is put at the time the
 * window was opened and the typed text goes to the session journal (not to the copy or the .txt).
 */
function saveMarkDialog() {
  if ($('mark-dialog').hidden) return;
  const text = $('mark-input').value.trim();
  const at = markOpenedAt;
  closeMarkDialog();
  markBad(text, at);
}

function initMarkDialog() {
  $('mark-close').addEventListener('click', closeMarkDialog);
  $('mark-dialog').addEventListener('click', (e) => {
    if (e.target === $('mark-dialog')) closeMarkDialog();
  });
  $('mark-form').addEventListener('submit', (e) => {
    e.preventDefault();
    saveMarkDialog();
  });
}

/** What each shortcut of web/shortcuts.js does; `typing` is true while the focused control uses the arrow keys itself. Returns false when it did nothing. */
const SHORTCUT_HANDLERS = {
  wideKeys: () => false, // listed only; the keys are handled by `wideKeyHandled`
  // Space pauses or resumes the audio file that plays (T57.1, D3). A key that a focused control uses itself passes: the buttons the keyboard went to (the one that
  // was clicked with the mouse does not count: `app.pointerFocus`), the lists, the sliders. The IQ file has its own Space (`wideKeyHandled`, before the table).
  filePause: (e) => {
    const el = e.target;
    const own = el instanceof HTMLElement && (['SELECT', 'SUMMARY', 'A'].includes(el.tagName) || (el.tagName === 'INPUT' && !['file'].includes(el.type)) || (el.tagName === 'BUTTON' && el !== app.pointerFocus) || el.getAttribute('role') === 'listbox');
    if (own || !app.wavRun || app.sdrRun || app.iqRun || app.state !== 'running') return false;
    togglePause();
    return true;
  },
  start: () => toggleRun(),
  about: () => {
    // Ctrl+F1 opens the Settings on their About tab; again closes them (T39.7, as the program)
    if (!$('settings-dialog').hidden && app.tab === 'about') closeSettings();
    else openSettings('about');
  },
  clear: () => clearTranscript(),
  settings: () => {
    if ($('settings-dialog').hidden) openSettings();
    else closeSettings();
  },
  area: (e) => {
    setWorkArea(WORK_AREAS[Number(e.key) - 1]);
    store.set('ws', app.ws);
  },
  bar: () => toggleCompact(),
  // "Magic selection" (T50.7): opens, or closes; with no live sound the panel says so
  magnify: () => {
    app.magnify.toggle();
    return true;
  },
  // the keys of the Learn area (M49); in the other areas they pass
  learnLag: (e, typing) => {
    if (typing || app.ws !== 'learn') return false;
    learnStepLag(e.key === '[' ? -1 : 1);
    return true;
  },
  learnShow: (e, typing) => {
    if (typing || app.ws !== 'learn') return false;
    learnShowAll();
    return true;
  },
  // the sound of the Learn area (T49.4); without a monitor (no sound-card input running) the keys pass
  learnReplay: (e, typing) => {
    if (typing || app.ws !== 'learn' || !app.monitor) return false;
    learnReplay(app.monitor.replaySecs);
    return true;
  },
  learnWord: (e, typing) => {
    if (typing || app.ws !== 'learn' || !app.monitor) return false;
    learnReplayWord();
    return true;
  },
  learnPause: (e, typing) => {
    if (typing || app.ws !== 'learn' || !app.monitor) return false;
    learnTogglePause();
    return true;
  },
  learnLive: (e, typing) => {
    if (typing || app.ws !== 'learn' || !app.monitor) return false;
    monitorCommand({ cmd: 'live' });
    return true;
  },
  learnLoop: (e, typing) => {
    if (typing || app.ws !== 'learn' || !app.monitor) return false;
    learnToggleLoop();
    return true;
  },
  // 1 to 4 answer the question of the quiz while one is open (T49.12); without one the keys pass
  // the queue "Next Best Station" of the Contest area (T50.4); elsewhere, or with no list, the keys pass
  sapNext: (e, typing) => !typing && sapKey('next'),
  sapPin: (e, typing) => !typing && sapKey('pin'),
  sapSkip: (e, typing) => !typing && sapKey('skip'),
  sapListen: (e, typing) => !typing && sapKey('listen'),
  sapBack: (e, typing) => !typing && sapKey('back'),
  learnQuiz: (e, typing) => {
    if (typing || app.ws !== 'learn' || !app.quizView?.open()) return false;
    app.worker?.postMessage({ type: 'quizanswer', i: Number(e.key) - 1 });
    return true;
  },
  learnSpeed: (e, typing) => {
    if (typing || app.ws !== 'learn' || !app.monitor) return false;
    const i = LEARN_SPEEDS.indexOf(learnSpeed());
    setLearnSpeed(LEARN_SPEEDS[(i + 1) % LEARN_SPEEDS.length]);
    return true;
  },
  // an open IQ file has the many-signals view only: the keys of the modes do nothing there (as in the program)
  mode: () => (wideShown() ? false : toggleOneMany()),
  rtty: () => (wideShown() ? false : toggleRtty()),
  mark: () => markBad(''),
  markText: () => openMarkDialog(),
  cqPlace: () => {
    if (app.ws === 'learn' || !app.cq || compact.mode !== 'off') return false;
    app.cq.toggle();
    return true;
  },
  replay: (e, typing) => {
    if (typing || !app.replay) return false;
    void app.replay.openFor();
    return true;
  },
  copyNewest: () => copyNewestCall(),
  // X swaps the roles of the exchange on the card (T38.19): the card must be on the screen and the settings closed; the picked card
  // of the cards per channel is the one that changes
  swap: () => {
    // the exchange is on the screen as the card or as its one-line form (D-2); the swap is on only with a current exchange (UX38-10)
    const card = $('card-exchange');
    const line = $('exchange-line');
    const onScreen = (card && card.offsetParent !== null) || (line && line.offsetParent !== null);
    if (app.ws !== 'contest' || !onScreen || !app.worker || app.state !== 'running' || !app.sideCards || !app.sideCards.swapOn()) return false;
    app.worker.postMessage({ type: 'swaproles', channel: app.sideCards ? app.sideCards.channel : null });
    return true;
  },
  tune: (e, typing) => tuneByKey(e, typing, 1),
  tuneBig: (e, typing) => tuneByKey(e, typing, 5),
  // the dial of a received SDR by 1 kHz (10 kHz with Shift); not while a field is edited, and the key passes when no SDR is received
  sdrDial: (e, typing) => {
    if (typing || !app.sdrRun || wideShown()) return false;
    stepSdrDial((e.key === 'PageUp' ? 1 : -1) * (e.shiftKey ? 10 : 1) * 1000);
    return true;
  },
  end: (e, typing) => {
    if (typing) return false;
    backToBottom();
    return true;
  },
  // + and - change the speed of the horizontal picture while the waterfall is on the screen (T38.16); elsewhere they pass
  wfSpeed: (e) => {
    const wf = $('waterfall');
    if (!app.wf || !wf || wf.offsetParent === null) return false;
    stepWfSpeed(e.key === '-' ? -1 : 1);
    return true;
  },
  // the zoomed view (FUNC8), while the waterfall is on the screen; in a text field Ctrl with the arrows goes by words
  wfZoom: (e, typing) => wfViewKey(typing, () => app.wf.zoomStep(e.key === 'ArrowUp' ? 1 : -1)),
  wfMove: (e, typing) => wfViewKey(typing, () => app.wf.moveStep(e.key === 'ArrowRight' ? 1 : -1)),
  wfBack: (e, typing) => wfViewKey(typing, () => app.wf.setZoom(null)),
  wfStop: (e, typing) => wfViewKey(typing, () => e.repeat || app.wf.backToggle()), // one press is one change
  wfStep: (e, typing) => wfViewKey(typing || !wfKeysFree(e.target), () => stepByKey(e)),
  textSize: (e) => setTextSize(e.key === '0' ? (TEXT_SIZE_DEFAULT[app.ws] ?? TEXT_SIZE_DEFAULT.ragchew) : app.textSize + (e.key === '-' || e.key === '_' ? -2 : 2)),
};

/** Whether `Shift` with an arrow is free where the keyboard is: nowhere in particular, on the picture or on the buttons that stop and move it. */
function wfKeysFree(target) {
  if (document.getSelection()?.isCollapsed === false) return false; // the keys extend the selected text
  return target === document.body || target === $('waterfall') || target?.closest?.('.wf-back') != null;
}

let wfKeyNext = 0; // when a held Shift with an arrow may move the picture again

/** `Shift+↑`: a step earlier (the live picture stops first); `Shift+↓`: a step later. Held, they go on as the held buttons do. */
function stepByKey(e) {
  const by = e.key === 'ArrowUp' ? 1 : -1;
  const now = performance.now();
  if (e.repeat && (now < wfKeyNext || !app.wf.pastWhole())) return;
  wfKeyNext = now + (e.repeat ? REPEAT_MS : REPEAT_AFTER_MS);
  if (!app.wf.stopped) {
    if (by < 0) return;
    app.wf.backStop();
  }
  app.wf.backStep(by);
}

/** A key of the zoomed view of the waterfall: passes while a field is edited or the picture is not on the screen. */
function wfViewKey(typing, act) {
  if (typing || !app.wf || $('waterfall').offsetParent === null) return false;
  act();
  return true;
}

/** The arrows tune the frequency (the centre of the tone pair in RTTY), by the step of the settings; not while a field is edited or in the many-signals mode. */
function tuneByKey(e, typing, steps) {
  if (typing || (!rttySelected() && $('mode-select').value === 'multi')) return false;
  const step = tuneStep() * steps * (e.key === 'ArrowLeft' ? -1 : 1);
  if (rttySelected()) tuneRtty({ center: boundedNumber('rtty-center', 2210) + step });
  else setFreq(readNumber('freq-input', 600) + step, true);
  return true;
}

/** The wide-band view of an open IQ file is on the screen. */
function wideShown() {
  return !$('wide-panel').hidden;
}

/** A key of the wide-band view (the plan's table 4.3); true when it was one. */
function wideKeyHandled(e) {
  const w = app.wide;
  if (!w || w.state === 'closed' || w.state === 'failed') return false;
  // Space plays and pauses the decoded text (not where it is a button's or a field's own key)
  if (e.key === ' ' && !(e.ctrlKey || e.metaKey || e.altKey || e.shiftKey)) {
    const tag = e.target && e.target.tagName;
    if (!app.iqRun || ['INPUT', 'SELECT', 'TEXTAREA', 'BUTTON', 'SUMMARY'].includes(tag)) return false;
    e.preventDefault();
    toggleIqPlay();
    return true;
  }
  const mine = e.key === 'Escape' ? w.state === 'building' || w.listenId !== null : !!keyActOf(e);
  if (!mine) return false;
  e.preventDefault();
  void w.key(e);
  return true;
}

function keyActOf(e) {
  return WIDE_KEY_NAMES.has(e.key) && !(e.ctrlKey || e.metaKey || e.altKey);
}

const WIDE_KEY_NAMES = new Set(['ArrowUp', 'ArrowDown', 'ArrowLeft', 'ArrowRight', 'PageUp', 'PageDown', '+', '=', '-', '_', '[', ']', '{', '}', '0', 'Home', 'End']);
/** The keys that a list, a slider or a group of buttons uses itself when it has the focus: the view does not take them then. */
const WIDE_NAV_KEYS = new Set(['ArrowUp', 'ArrowDown', 'ArrowLeft', 'ArrowRight', 'PageUp', 'PageDown', 'Home', 'End']);

/** The keyboard shortcuts of the page (the table and the list are in shortcuts.js). */
function onKeydown(e) {
  const target = e.target;
  if (e.key === 'Tab') app.pointerFocus = null; // the keyboard moves the focus: the button it reaches is its own

  if (e.key === 'Escape' && !$('tutorial-dialog').hidden) {
    e.preventDefault();
    closeTutorial();
    return;
  }
  if (e.key === 'Escape' && app.replay?.open) {
    e.preventDefault();
    app.replay.close();
    return;
  }
  if (e.key === 'Escape' && !$('mark-dialog').hidden) {
    e.preventDefault();
    closeMarkDialog();
    return;
  }
  // Esc puts the error banner away, as in the program (S-7), when no dialog is open
  if (e.key === 'Escape' && !$('error-banner').hidden) {
    e.preventDefault();
    clearError();
    return;
  }
  if (e.key === 'Escape' && !$('settings-dialog').hidden) {
    e.preventDefault();
    // Esc puts away what is being typed (as in the program): the field gets back the value it had when it took the focus, so that the blur
    // that follows has nothing to save (L8-C13)
    if (target instanceof HTMLInputElement && target.closest('#settings-dialog') && target.dataset.escBefore !== undefined) target.value = target.dataset.escBefore;
    closeSettings();
    return;
  }
  // T61.1: while a modal window is open the keys of the page behind it do nothing (arrows, Alt+digit, Ctrl+M, Ctrl+Backspace, X, + -,
  // the keys of the panels and of the open IQ file ...); only Esc (above), the keys of the window itself and Tab (kept in the window
  // by `keepTabInOpenDialog`) work. The Settings also keep Ctrl+, and Ctrl+F1, which close or switch them.
  const modal = openModal();
  if (modal && !(modal.id === 'settings-dialog' && ['settings', 'about'].includes(shortcutOf(e)?.id))) return;
  // Esc puts the banner of an alarm away, as its button says
  if (e.key === 'Escape' && app.banner && !isTextField(target)) {
    e.preventDefault();
    closeAlarmBanner();
    return;
  }
  // Esc closes the question of the quiz of the Learn area (T49.12)
  if (e.key === 'Escape' && app.ws === 'learn' && app.quizView?.visible() && !isTextField(target)) {
    e.preventDefault();
    app.worker?.postMessage({ type: 'quizdismiss' });
    return;
  }
  // Esc ends the loop of the Learn area (T49.11)
  if (e.key === 'Escape' && app.ws === 'learn' && app.monitor?.view?.looping && !isTextField(target)) {
    e.preventDefault();
    monitorCommand({ cmd: 'loopend' });
    return;
  }
  // the open panel of "Magic selection" (T50.7) takes the arrows, Enter, Space, S and Esc (a focused button keeps Enter and Space)
  if (app.magnify?.open && !isTextField(target) && !(target instanceof HTMLButtonElement && (e.key === 'Enter' || e.key === ' ')) && app.magnify.key(e)) {
    e.preventDefault();
    return;
  }
  // Esc closes the panel "A place for CQ" (FUNC4.3)
  if (e.key === 'Escape' && app.cq?.open && !isTextField(target)) {
    e.preventDefault();
    app.cq.close();
    return;
  }
  // Esc ends the listening to a track (T43.8), also while the run goes on
  if (e.key === 'Escape' && app.listen && !isTextField(target)) {
    e.preventDefault();
    stopListen();
    return;
  }
  // Esc brings a stopped waterfall back to live (FUNC8.5), the last of all its uses: nothing above took it, no menu or panel used it
  if (e.key === 'Escape' && !e.defaultPrevented && app.wf?.stopped && $('waterfall').offsetParent !== null && !isTextField(target) && $('wf-menu').hidden) {
    e.preventDefault();
    app.wf.backLive();
    return;
  }
  // an open IQ file: the keys of the wide-band view (before the table: the arrows and + - would tune, End would go to the end)
  if (app.wide && app.iq && app.state === 'idle' && !isTextField(target) && !(target instanceof HTMLButtonElement && e.key === 'Enter')) {
    if (void 0 !== e.key && !(WIDE_NAV_KEYS.has(e.key) && ownsArrows(target)) && wideKeyHandled(e)) return;
  }
  const shortcut = shortcutOf(e);
  if (!shortcut) return;
  // nothing fires while a text field has the focus (as in the program): Ctrl+Backspace deletes a word there
  if (isTextField(target)) return;
  if (SHORTCUT_HANDLERS[shortcut.id](e, ownsArrows(target, e.ctrlKey || e.metaKey)) !== false) {
    e.preventDefault();
    app.shortcutLog.push(shortcut.id); // read by the tests: which shortcuts did something
  }
}

/** The modal windows, the one on top first (the window of Ctrl+Shift+B, the tutorial, the Settings). */
const MODAL_DIALOG_IDS = ['replay-dialog', 'mark-dialog', 'tutorial-dialog', 'settings-dialog'];

/** The open modal window (an element), or null when none is open: the one rule that the shortcuts, Tab and the focus follow (T61.1). */
function openModal() {
  return MODAL_DIALOG_IDS.map((id) => $(id)).find((d) => d && !d.hidden) ?? null;
}

/** Puts the focus back where a window was opened from; when that is gone or hidden, on `fallback` (never on the body, T61.2). */
function restoreDialogFocus(fallback) {
  const back = dialogReturnFocus instanceof HTMLElement && dialogReturnFocus !== document.body && dialogReturnFocus.isConnected && dialogReturnFocus.getClientRects().length > 0 ? dialogReturnFocus : fallback;
  dialogReturnFocus = null;
  back?.focus();
}

/** A field where typing goes: a text or number input, a text area, an editable element. */
function isTextField(el) {
  if (!(el instanceof HTMLElement)) return false;
  if (el.isContentEditable || el.tagName === 'TEXTAREA') return true;
  return el.tagName === 'INPUT' && !['checkbox', 'radio', 'range', 'button', 'submit', 'reset', 'file', 'color'].includes(el.type);
}

/** The focused control uses the arrow keys itself (a list, a slider, a text field): they do not tune then. A group of buttons takes them only without Ctrl (`ctrl`). */
function ownsArrows(el, ctrl = false) {
  return isTextField(el) || (el instanceof HTMLElement && ['side-split', 'wf-split'].includes(el.id)) || (el instanceof HTMLElement && (el.tagName === 'SELECT' || (el.tagName === 'BUTTON' && !ctrl && el.closest('.segmented') !== null) || (el.tagName === 'INPUT' && ['range', 'radio'].includes(el.type))));
}

// ---------- text actions ----------

/** Copies text to the clipboard; a refusal falls back to the old way. Returns whether it worked. */
async function copyText(text) {
  try {
    await navigator.clipboard.writeText(text);
    return true;
  } catch {
    try {
      const area = document.createElement('textarea');
      area.value = text;
      document.body.append(area);
      area.select();
      const ok = document.execCommand('copy');
      area.remove();
      return ok;
    } catch {
      return false;
    }
  }
}

/**
 * A click on a callsign in the text copies it and says so in the status bar for 1.5 s, also that it is the `first` reading when the second opinion has not
 * judged it yet (T67.16), and what the card itself has `read` where the callsign is one of the list (T67.20).
 */
async function copyCall(call, first = false, read = null) {
  if (await copyText(call)) {
    const note = read ? t('copied_from_list', read) : first ? t('first_reading') : '';
    flashStatus(t('copied_call', note ? `${call} (${note})` : call));
  }
}

/**
 * Ctrl+Shift+C (T39.45): the newest callsign to the clipboard, as a click on a chip does; in a contest the station of the exchange
 * card first. The key is the window's even with nothing to copy yet (it does not reach the browser then either).
 */
function copyNewestCall() {
  const data = app.sideCards && app.sideCards.data;
  if (!data) {
    flashStatus(t('copied_none'));
    return true;
  }
  const caller = app.ws === 'contest' && data.exchange ? app.sideCards.chosenAreas(data.exchange).caller : null;
  const call = newestCallable(data.calls || [], caller ? caller.call : null, app.myCall);
  // the list has only what the second opinion has judged (T67.16)
  const onCard = call === caller?.call;
  if (call) copyCall(call, onCard && Boolean(caller.unjudged?.includes('call')), onCard ? caller.read : null);
  else flashStatus(t('copied_none'));
  return true;
}

async function copyAll() {
  const textAll = app.transcript.plainText();
  if (!textAll) return;
  try {
    await navigator.clipboard.writeText(textAll);
  } catch {
    const area = document.createElement('textarea');
    area.value = textAll;
    document.body.append(area);
    area.select();
    document.execCommand('copy');
    area.remove();
  }
  flashStatus(t('copied'));
}

/** The journal stopped growing: at its limit, or before it when the browser gave no more memory, so the text says the size that it has. */
function warnJournalFull(size) {
  const mb = String(Math.round(size / 1048576));
  showWarning(() => t('journal_full', mb));
}

/** Downloads the session journal (event log, JSON Lines, SPEC §12.5) of the running or the last session. */
async function downloadJournal() {
  let answer;
  try {
    await ensureWorker();
    const id = ++app.tuneSeq;
    answer = await new Promise((resolve) => {
      app.tuneWaiters.set(id, resolve);
      app.worker.postMessage({ type: 'journal', id });
    });
  } catch {
    return;
  }
  if (!answer.parts) {
    flashStatus(t('journal_none'));
    return;
  }
  const d = new Date();
  const p = (n) => String(n).padStart(2, '0');
  const name = `${d.getUTCFullYear()}${p(d.getUTCMonth() + 1)}${p(d.getUTCDate())}-${p(d.getUTCHours())}${p(d.getUTCMinutes())}${p(d.getUTCSeconds())}.events.jsonl`;
  downloadBlob(new Blob(answer.parts, { type: 'application/x-ndjson' }), name);
  if (answer.full) warnJournalFull(answer.size);
}

function download() {
  const textAll = app.transcript.plainText();
  if (!textAll) return;
  const d = new Date();
  const p = (n) => String(n).padStart(2, '0');
  // UTC, as the times inside the file and the name of the session journal (T59.5)
  const name = `cw-decoded-${d.getUTCFullYear()}${p(d.getUTCMonth() + 1)}${p(d.getUTCDate())}-${p(d.getUTCHours())}${p(d.getUTCMinutes())}${p(d.getUTCSeconds())}.txt`;
  downloadBlob(new Blob([`${textAll}\n`], { type: 'text/plain;charset=utf-8' }), name);
}

function downloadBlob(blob, name) {
  const url = URL.createObjectURL(blob);
  const a = document.createElement('a');
  a.href = url;
  a.download = name;
  document.body.append(a);
  a.click();
  a.remove();
  setTimeout(() => URL.revokeObjectURL(url), 1000);
}

// ---------- the settings dialog ----------

const TABS = ['audio', 'decoder', 'context', 'text', 'mycall', 'session', 'n1mm', 'rig', 'about'];
let dialogReturnFocus = null;

/** Start or stop, as the button of the bar and Ctrl+Enter do. */
function toggleRun() {
  if (app.state === 'idle') start();
  else if (app.state === 'running') stop();
  else if (app.sdrOpens) app.sdrOpens.cancelled = true;
}

// T51.6: the scroll position of each tab of the settings (one scrolling body serves all tabs): a tab left and entered again is where it was left
const tabScroll = new Map();

function showTab(name) {
  const body = document.querySelector('#settings-dialog .dialog-body');
  if (body && app.tab && !$('settings-dialog').hidden) tabScroll.set(app.tab, body.scrollTop);
  app.tab = TABS.includes(name) ? name : 'audio';
  for (const b of document.querySelectorAll('#settings-tabs [data-tab]')) b.setAttribute('aria-selected', String(b.dataset.tab === app.tab));
  for (const tab of TABS) $(`tab-${tab}`).hidden = tab !== app.tab;
  if (app.tab === 'about') {
    fillAboutTab();
    requestScpRelease();
  }
  if (app.tab === 'context' && app.loaded) requestScpRelease(); // the line about the callsigns of ordinary traffic
  $('tab-rtty-note').hidden = !(rttySelected() && app.tab === 'n1mm');
  if (body) body.scrollTop = tabScroll.get(app.tab) || 0;
  store.set('tab', app.tab);
}

/** Opens the settings on a tab (the last one by default). */
function openSettings(tab) {
  if ($('settings-dialog').hidden) dialogReturnFocus = document.activeElement;
  showTab(tab || app.tab || 'audio');
  $('settings-dialog').hidden = false;
  // (the body of a hidden dialog cannot scroll: the position of the tab is put back now that it is shown)
  const body = document.querySelector('#settings-dialog .dialog-body');
  if (body) body.scrollTop = tabScroll.get(app.tab) || 0;
  document.querySelector('#settings-tabs [aria-selected="true"]')?.focus();
}

// the value a field of the Settings had when it took the focus (what Esc puts back)
document.addEventListener('focusin', (e) => {
  if (e.target instanceof HTMLInputElement && e.target.closest('#settings-dialog')) e.target.dataset.escBefore = e.target.value;
});

function closeSettings() {
  const body = document.querySelector('#settings-dialog .dialog-body');
  if (body && !$('settings-dialog').hidden) tabScroll.set(app.tab, body.scrollTop);
  $('settings-dialog').hidden = true;
  // the element that opened it may be gone (the hint beside the card hides when the callsign is set): the callsign of the bar takes the focus then
  restoreDialogFocus($('bar-call'));
}

/** Constant of the page: the Buy Me a Coffee address; empty for now, and the button stays hidden while it is empty. */
export const BUY_ME_A_COFFEE_URL = '';

/** The file of the callsigns of ordinary traffic (`dist/data/`). */
const ACTIVE_CALLS_FILE = 'active-calls.txt';

/** True when the Buy Me a Coffee button is shown: only for a non-empty address. */
export function coffeeVisible(url) {
  return String(url).trim() !== '';
}

/** A link of the About tab, in a new tab without an opener. */
function aboutLink(label, href) {
  const a = document.createElement('a');
  a.href = href;
  a.target = '_blank';
  a.rel = 'noopener';
  a.textContent = label;
  return a;
}

/** A line of the About tab with a link in it. The link stays the same element when the text around it changes, so that it keeps the focus. */
function fillAboutLine(line, before, label, href, after) {
  if (!line.firstElementChild) line.replaceChildren('', aboutLink(label, href), '');
  const link = line.firstElementChild;
  link.previousSibling.data = before;
  link.nextSibling.data = after;
}

/** The line under the callsign file in the settings (T67.68): the callsigns of ordinary traffic beside the book, or that their file cannot be used. */
function renderActiveCalls() {
  const note = $('active-calls-note');
  const list = app.scpInfo?.active;
  note.hidden = !list;
  note.classList.toggle('warn-line', Boolean(list?.bad));
  if (!list) note.textContent = '';
  else if (list.bad) note.textContent = t('active_calls_bad', ACTIVE_CALLS_FILE);
  else note.textContent = t(list.many ? 'active_calls' : 'active_calls_one', list.calls, list.days ? list.days.join(' – ') : ACTIVE_CALLS_FILE);
}

/** Asks the worker which callsign book the decoding would use and its release (answered by `scprelease`). */
function requestScpRelease() {
  app.scpSeq += 1;
  app.worker?.postMessage({ type: 'scprelease', seq: app.scpSeq, scp: app.scpText || null });
}

/**
 * Fills the About tab (T39.7): the name line with the version, the coffee button while its address is set; the callsign
 * database and its release, the acknowledgements (T-R10). The texts follow the language, the book the last answer of the worker.
 */
function fillAboutTab() {
  const version = app.loaded?.version;
  $('about-name').textContent = version ? t('about_line', version) : 'Modern CW Decoder';
  const coffee = $('about-coffee');
  $('repo-link').href = $('about-repo-link').href; // the link of the status bar (T39.68): the address stands once in the page, and the export makes it the public one
  coffee.hidden = !coffeeVisible(BUY_ME_A_COFFEE_URL);
  if (!coffee.hidden) coffee.href = BUY_ME_A_COFFEE_URL;
  const info = app.scpInfo || { loaded: false, release: null };
  const line = scpLine(t, info.release, info.loaded);
  fillAboutLine($('about-scp'), '', SCP_NAME, SCP_URL, line.slice(SCP_NAME.length));
  const [before, after] = splitAtLink(t('about_rbn'));
  fillAboutLine($('about-data'), before, RBN_DOMAIN, RBN_URL, after);
}

// ---------- the width of the side panel (T39.4) ----------

/** The side panel's width range in pixels (the program's 200-520 points) and its first width (300). */
const SIDE_MIN = 200;
const SIDE_MAX = 520;
const SIDE_DEFAULT = 300;
let sideDragging = false;

function clampSide(v) {
  return Number.isFinite(v) ? Math.min(SIDE_MAX, Math.max(SIDE_MIN, v)) : SIDE_DEFAULT;
}

/** The width the side panel has now, in pixels. */
function currentSideWidth() {
  return $('side').getBoundingClientRect().width;
}

/** Sets the panel's width (through the CSS variable `--side-w`) and tells the splitter its value. Returns the width used. */
function showSideWidth(px) {
  const v = clampSide(px);
  document.documentElement.style.setProperty('--side-w', `${v}px`);
  $('side-split').setAttribute('aria-valuenow', String(Math.round(v)));
  return v;
}

/** The width kept for the active work area (each area has its own, as the program does); the first width when none is kept. */
function applySideWidth() {
  showSideWidth(Number(store.get(`side.w.${app.ws}`, String(SIDE_DEFAULT))));
}

function keepSideWidth() {
  store.set(`side.w.${app.ws}`, String(Math.round(currentSideWidth())));
}

function initSideSplit() {
  const split = $('side-split');
  split.addEventListener('pointerdown', (e) => {
    if (e.button !== 0) return;
    sideDragging = true;
    split.setPointerCapture(e.pointerId);
    e.preventDefault();
  });
  // the panel is on the right of the splitter: its width is the distance from the splitter to the right edge
  split.addEventListener('pointermove', (e) => {
    if (sideDragging) showSideWidth($('side').getBoundingClientRect().right - e.clientX);
  });
  const endDrag = () => {
    if (!sideDragging) return;
    sideDragging = false;
    keepSideWidth(); // saved when the drag ends, not on every move of it
  };
  split.addEventListener('pointerup', endDrag);
  split.addEventListener('pointercancel', endDrag);
  split.addEventListener('keydown', (e) => {
    if (e.key !== 'ArrowLeft' && e.key !== 'ArrowRight') return;
    e.preventDefault();
    const step = (e.shiftKey ? 50 : 10) * (e.key === 'ArrowLeft' ? 1 : -1);
    showSideWidth(currentSideWidth() + step);
    keepSideWidth();
  });
}

// ---------- the height of the waterfall (T67.26) ----------

/** The range of the panel in pixels, picture + axis + bar (the program's 60-400 points), and the bar's part of it. */
const WF_MIN = 60;
const WF_MAX = 400;
const WF_BAR = 26;
/** The low windows in which the picture leaves two rows to the text (the same query and height as in style.css, T67.38p). */
const WF_ROOM_QUERY = window.matchMedia('(min-width: 761px) and (min-height: 521px) and (max-height: 640px)');

/** Each work area and each direction of the picture has a height of its own, as in the program (`waterfall_px`, `waterfall_px_h`). */
function wfHeightKey() {
  return `wf.h.${app.ws}.${$('wf-orient').value}`;
}

/** The height the person set for what is on the screen, or null. */
function keptWfHeight() {
  const v = Number(store.get(wfHeightKey(), ''));
  return v > 0 ? Math.min(WF_MAX, Math.max(WF_MIN, v)) : null;
}

/** The height the panel has now, in pixels. */
function currentWfHeight() {
  return $('waterfall').getBoundingClientRect().height + WF_BAR;
}

/** Sets the height of the panel (the canvas, picture and axis, through the CSS variable `--wf-h`) and tells it to the edge. */
function showWfHeight(px) {
  document.documentElement.style.setProperty('--wf-h', `${px - WF_BAR}px`);
  $('wf-split').setAttribute('aria-valuenow', String(Math.round(px)));
}

/** The person sets the height: within the range, and at most half of the window, less in a low one (the style holds it there too, so the edge stays under the pointer). */
function setWfHeight(px) {
  document.documentElement.classList.add('wf-own');
  const room = WF_ROOM_QUERY.matches ? innerHeight - 350 : innerHeight / 2;
  showWfHeight(Math.max(WF_MIN, Math.min(px, WF_MAX, innerHeight / 2 + WF_BAR, room + WF_BAR)));
}

function keepWfHeight() {
  store.set(wfHeightKey(), String(Math.round(currentWfHeight())));
}

function initWfSplit() {
  const split = $('wf-split');
  let drag = null; // where the drag began and the height of the panel then
  split.addEventListener('pointerdown', (e) => {
    if (e.button !== 0) return;
    drag = { y: e.clientY, height: currentWfHeight(), moved: false };
    split.setPointerCapture(e.pointerId);
    e.preventDefault();
  });
  split.addEventListener('pointermove', (e) => {
    if (!drag || (!drag.moved && e.clientY === drag.y)) return;
    drag.moved = true;
    setWfHeight(drag.height + e.clientY - drag.y);
  });
  const endDrag = () => {
    if (drag?.moved) keepWfHeight(); // when the drag ends, not on every move of it; a mere click sets nothing
    drag = null;
  };
  split.addEventListener('pointerup', endDrag);
  split.addEventListener('pointercancel', endDrag);
  split.addEventListener('keydown', (e) => {
    if (e.key !== 'ArrowUp' && e.key !== 'ArrowDown') return;
    e.preventDefault();
    setWfHeight(currentWfHeight() + (e.shiftKey ? 50 : 10) * (e.key === 'ArrowDown' ? 1 : -1));
    keepWfHeight();
  });
}

// ---------- the first-run tutorial (the program's T24.7: three steps) ----------

const TUTORIAL_STEPS = 8;

/** Opens the tutorial at step 1 (the first visit, or "Pokaż samouczek ponownie" in About). */
function openTutorial() {
  const opener = $('tutorial-dialog').hidden ? document.activeElement : null;
  app.tutorial = { step: 1, ownCapture: false, wasEmpty: false }; // ownCapture: the running capture was started by the level check of the tutorial
  $('tut-call').value = app.myCall;
  if (!$('settings-dialog').hidden) closeSettings();
  if ($('tutorial-dialog').hidden) dialogReturnFocus = opener; // after closeSettings, which uses and clears it
  $('tutorial-dialog').hidden = false;
  renderTutorial();
  // the focus goes into the tutorial (it is a modal dialog: Tab stays in it, T39.14)
  $('tut-call').focus();
}

/** Ends the tutorial: what was entered stays, and it does not come back by itself. */
function closeTutorial() {
  if (app.tutorial === null) return;
  const { ownCapture, wasEmpty } = app.tutorial;
  app.tutorial = null;
  $('wf-panel-btn').classList.remove('tut-hl');
  $('mode-rtty-btn').classList.remove('tut-hl'); // step 7 marks the RTTY button (S-8): no mark may stay after the tutorial closes
  store.set('setup', '1');
  if (ownCapture && app.state === 'running' && app.stream) void endLevelCheck(wasEmpty); // the level check listens until the end of its step
  $('tutorial-dialog').hidden = true;
  restoreDialogFocus($('run-btn')); // the first visit has no opener: the Start button, not the body (T61.2)
}

/**
 * Splits a work area paragraph of the tutorial (T39.20) into its lead-in, the first sentence that says what the area is
 * for, and the rest: the same split as the program's `tutorial::lead_in`.
 */
function splitLeadIn(text) {
  const i = text.search(/[.。]/);
  if (i < 0) return ['', text];
  return [text.slice(0, i + 1), text.slice(i + 1).trimStart()];
}

/** Draws the lead-ins of the work areas in bold and marks the paragraph of the work area on screen (T39.20). */
function renderTutorialAreas() {
  for (const [id, ws] of [['tut-area-ragchew', 'ragchew'], ['tut-area-contest', 'contest'], ['tut-area-dx', 'dx']]) {
    const p = $(id);
    const [lead, rest] = splitLeadIn(p.textContent);
    const strong = document.createElement('strong');
    strong.textContent = lead;
    p.replaceChildren(...(lead ? [strong, ' '] : []), rest);
    p.classList.toggle('tut-area-on', app.ws === ws);
    // a short window scrolls the body: the paragraph on screen is brought into view
    if (app.ws === ws) p.scrollIntoView({ block: 'nearest' });
  }
}

function renderTutorial() {
  const step = app.tutorial ? app.tutorial.step : 1;
  $('tut-title').textContent = t('tut_title', step, TUTORIAL_STEPS);
  for (let i = 1; i <= TUTORIAL_STEPS; i++) $(`tut-step-${i}`).hidden = i !== step;
  if (step === 4) renderTutorialAreas();
  // step 6 marks the button "Wygląd" of the waterfall, over the backdrop (T39.26, as the program)
  $('wf-panel-btn').classList.toggle('tut-hl', step === 6);
  // step 7 marks the button "RTTY" on the bar (S-8, as the program's ring)
  $('mode-rtty-btn').classList.toggle('tut-hl', step === 7);
  $('tut-back').hidden = step === 1;
  $('tut-next').textContent = t(step < TUTORIAL_STEPS ? 'tut_next' : 'tut_done');
  const rtty = rttySelected();
  $('tut-one').setAttribute('aria-pressed', String(!rtty && $('mode-select').value !== 'multi'));
  $('tut-many').setAttribute('aria-pressed', String(!rtty && $('mode-select').value === 'multi'));
  const checking = tutorialChecking();
  $('tut-check').textContent = t(checking ? 'tut_check_stop' : 'tut_check');
  $('tut-check').disabled = !(app.state === 'idle' || checking);
  if (step === 2) {
    const copy = $('tut-device');
    copy.replaceChildren(...[...$('device-select').options].map((o) => new Option(o.textContent, o.value)));
    copy.value = $('device-select').value;
  }
}

/** The capture that runs was started by the level check of the tutorial (a session the operator started goes on). */
function tutorialChecking() {
  return Boolean(app.tutorial?.ownCapture) && app.state === 'running' && Boolean(app.stream);
}

/** Stops the capture of the level check, only that one. */
async function stopLevelCheck() {
  if (!tutorialChecking()) return;
  app.tutorial.ownCapture = false;
  await endLevelCheck(app.tutorial.wasEmpty);
}

/**
 * Ends the capture of the level check. What it decoded goes too (T67.38a), and only that: `wasEmpty` says that nothing was in the place of the
 * text before it. There is nothing to take back, so no "Undo".
 */
async function endLevelCheck(wasEmpty) {
  await stop();
  if (!wasEmpty || app.state !== 'idle') return;
  clearTranscript();
  app.clearUndo = null;
  renderClearNotice();
}

/** "Dalej" / "Gotowe": commits the step (an invalid callsign keeps the step), then goes on. */
async function tutorialNext() {
  const tutorial = app.tutorial;
  const step = tutorial.step;
  if (step === 1 && $('tut-call').value.trim() !== '') {
    $('my-call-input').value = $('tut-call').value;
    await applyMyCall();
    const bad = !$('my-call-error').hidden;
    $('tut-call-error').hidden = !bad;
    if (bad) return;
  }
  if (step === 2) await stopLevelCheck();
  if (app.tutorial !== tutorial) return; // skipped while the callsign was checked or the level check was stopping (T67.51)
  if (step < TUTORIAL_STEPS) {
    tutorial.step = step + 1;
    renderTutorial();
  } else closeTutorial();
}

function initTutorial() {
  $('tut-next').addEventListener('click', () => void tutorialNext());
  $('tut-back').addEventListener('click', () => {
    if (app.tutorial.step === 2) void stopLevelCheck();
    app.tutorial.step = Math.max(1, app.tutorial.step - 1);
    renderTutorial();
  });
  $('tut-skip').addEventListener('click', closeTutorial);
  $('tut-device').addEventListener('change', () => {
    $('device-select').value = $('tut-device').value;
    $('device-select').dispatchEvent(new Event('change'));
  });
  $('tut-check').addEventListener('click', async () => {
    $('tut-check-error').hidden = true;
    if (tutorialChecking()) await stopLevelCheck();
    else if (app.state === 'idle') {
      app.wavFile = null; // the level check listens to the sound card
      app.wavResume = null;
      const wasEmpty = app.transcript.isEmpty();
      app.levelCheckStarts = true; // not a use of the decoder: the usage counts leave it out
      try {
        await start();
      } finally {
        app.levelCheckStarts = false;
      }
      if (app.tutorial && app.state === 'running' && app.stream) Object.assign(app.tutorial, { ownCapture: true, wasEmpty });
      const error = $('error-banner');
      if (!error.hidden) {
        $('tut-check-error').textContent = error.firstChild ? error.firstChild.textContent : ''; // the message, without the banner's buttons
        $('tut-check-error').hidden = false;
      }
    }
    renderTutorial();
  });
  for (const [id, kind] of [['tut-one', 'one'], ['tut-many', 'many']]) {
    $(id).addEventListener('click', () => {
      setChannelMode(kind);
      renderTutorial();
    });
  }
  $('tutorial-btn').addEventListener('click', openTutorial);
  $('tutorial-dialog').addEventListener('keydown', (e) => {
    if (e.key === 'Escape') {
      e.preventDefault();
      closeTutorial();
    }
  });
  // the first visit: the tutorial opens by itself, once
  if (store.get('setup', '') !== '1') openTutorial();
}

/**
 * U16: a scrolling body fades at its foot (the class `fade-below`) while there is more below, so that a cut last row reads as
 * "continues"; at the end of the content the class is gone and the last row is whole. The program fades the same way.
 */
function watchScrollFade(el) {
  if (!el) return;
  const update = () => el.classList.toggle('fade-below', el.scrollHeight - el.scrollTop - el.clientHeight > 1);
  el.addEventListener('scroll', update, { passive: true });
  new ResizeObserver(update).observe(el);
  new MutationObserver(update).observe(el, { childList: true, subtree: true, characterData: true, attributes: true, attributeFilter: ['hidden', 'open', 'style'] });
  update();
}

function initSettingsDialog() {
  watchScrollFade(document.querySelector('#settings-dialog .dialog-body'));
  watchScrollFade($('wf-settings-body'));
  watchScrollFade($('side'));
  watchScrollFade($('iq-panel'));
  initTutorial();
  initMarkDialog();
  const saved = store.get('tab', 'audio');
  showTab(TABS.includes(saved) ? saved : 'audio');
  $('settings-btn').addEventListener('click', () => ($('settings-dialog').hidden ? openSettings() : closeSettings()));
  $('settings-close').addEventListener('click', closeSettings);
  $('bar-call').addEventListener('click', () => openSettings('mycall'));
  // the hint beside the exchange card: a click or Enter on it goes to the field of the own callsign
  $('exchange-call-hint').addEventListener('click', () => {
    openSettings('mycall');
    $('my-call-input').focus();
  });
  for (const b of document.querySelectorAll('#settings-tabs [data-tab]')) b.addEventListener('click', () => showTab(b.dataset.tab));
  // a click on the dark backdrop closes it, as a click outside the window of the desktop program leaves it
  $('settings-dialog').addEventListener('click', (e) => {
    if (e.target === $('settings-dialog')) closeSettings();
  });
  keepTabInOpenDialog();
}

/**
 * Keeps Tab inside an open dialog (the Settings, the tutorial and the window of Ctrl+Shift+B, T39.14, T61.2; the closed-up headers `summary` are stops too; the desktop's modal windows do the same): Tab goes
 * round its controls, and when the focus is outside it (or nowhere, after a step changed) Tab takes it to the first or last
 * control. Capture phase, so that no control of the page behind the dialog is reached.
 */
function keepTabInOpenDialog() {
  document.addEventListener(
    'keydown',
    (e) => {
      if (e.key !== 'Tab') return;
      const dialog = openModal();
      if (!dialog) return;
      const focusable = [...dialog.querySelectorAll('button, input, select, textarea, a[href], summary')].filter((el) => {
        if (el.offsetParent === null || el.disabled) return false;
        // what lies in a collapsed `details` is no stop of Tab (only its own header is): else the "last" control would be one Tab cannot reach
        const closed = el.closest('details:not([open])');
        return !closed || (el.tagName === 'SUMMARY' && el.parentElement === closed);
      });
      if (focusable.length === 0) return;
      const [first, last] = [focusable[0], focusable.at(-1)];
      if (!dialog.contains(document.activeElement)) {
        e.preventDefault();
        (e.shiftKey ? last : first).focus();
      } else if (e.shiftKey && document.activeElement === first) {
        e.preventDefault();
        last.focus();
      } else if (!e.shiftKey && document.activeElement === last) {
        e.preventDefault();
        first.focus();
      }
    },
    true,
  );
}

// ---------- wiring ----------

// ---------- scrolling and text size ----------

// the size of the text is kept per work area, 12 to 48 points as the program's `text_size_pt`; 24 in Ragchew, 20 in Contest and DX (T23.12)
const TEXT_SIZE = { min: 12, max: 48 };
const TEXT_SIZE_DEFAULT = { ragchew: 24, contest: 20, dx: 20, learn: 24 };

/** The size of the text of a work area: the one the operator set there, else the default of the area. */
function textSizeOf(ws) {
  const v = Number(store.get(`textsize_${ws}`, ''));
  return v >= TEXT_SIZE.min && v <= TEXT_SIZE.max ? v : (TEXT_SIZE_DEFAULT[ws] ?? TEXT_SIZE_DEFAULT.ragchew);
}

function setTextSize(px) {
  app.textSize = Math.min(TEXT_SIZE.max, Math.max(TEXT_SIZE.min, Math.round(px)));
  $('text-size').value = app.textSize;
  renderRangeValues();
  document.documentElement.style.setProperty('--text-size', `${app.textSize}px`);
  store.set(`textsize_${app.ws}`, app.textSize);
}

function renderNewButton() {
  const b = $('new-btn');
  b.hidden = app.newCount === 0;
  b.textContent = t('new_paragraphs', app.newCount);
}

/** How long "Undo" is offered after Clear, ms (the program has the same). */
const CLEAR_UNDO_MS = 10000;

/** Clears the text, the chips and the cards; "Cleared · Undo" is offered for ten seconds. */
function clearTranscript() {
  // a Clear of an empty text takes nothing away: it must not replace the snapshot of the Clear before it (T51.1), nor move its ten seconds
  if (app.transcript.isEmpty() && app.clearUndo && Date.now() <= app.clearUndo.until) return;
  const [cards, learn] = [app.sideCards?.taken() ?? null, app.learnView?.snap ?? null];
  app.clearUndo = { taken: app.transcript.clear(), cards, learn, until: Date.now() + CLEAR_UNDO_MS };
  if (app.wf) app.wf.clearNow(); // the edge flash follows the decoder row again from the next one (CR38-6)
  app.textKept = false;
  app.captureStopped = false; // the text of the stopped capture is gone: nothing is left to say about it
  if (app.worker) app.worker.postMessage({ type: 'clearcards' });
  if (app.worker) app.worker.postMessage({ type: 'learn', learn: { ...learnConfig(), clear: true } });
  app.keyRuns.clear();
  app.learnView?.setSnapshot(null);
  if (app.state === 'idle') showStoppedCards(null); // no session is left in the worker that would send empty ones (T67.38a)
  app.newCount = 0;
  renderNewButton();
  renderClearNotice();
  clearTimeout(app.clearUndoTimer);
  app.clearUndoTimer = setTimeout(renderClearNotice, CLEAR_UNDO_MS + 50);
}

/** Shows the cards of a session that is over: those that a Clear took away (`taken` of the cards), or empty ones (`null`). */
function showStoppedCards(taken) {
  if (!app.sideCards) return;
  const empty = app.emptyCards ?? {};
  const now = taken ?? { data: empty[app.ws] ?? null, channel: null, drawn: { ...empty } };
  app.lastCards = now.data;
  app.channelCalls = channelCallLabels(now.data);
  app.sideCards.showStopped(now);
  updateWfMarkers();
}

/** Takes back the last Clear (the text, the chips and the cards). */
function undoClear() {
  const u = app.clearUndo;
  app.clearUndo = null;
  renderClearNotice();
  if (!u || Date.now() > u.until) return;
  app.transcript.restore(u.taken);
  if (app.worker) app.worker.postMessage({ type: 'undoclear' });
  if (app.state === 'idle') {
    showStoppedCards(u.cards);
    app.learnView?.setSnapshot(u.learn);
  }
}

function renderClearNotice() {
  if (app.clearUndo && Date.now() > app.clearUndo.until) app.clearUndo = null;
  $('clear-notice').hidden = !app.clearUndo;
}

function backToBottom() {
  app.transcript.scrollToEnd();
  if (app.ws === 'learn') app.learnView?.scrollToEnd(); // the Learn area has its own field of rows (T61.3)
  app.newCount = 0;
  renderNewButton();
}

/** The marking of doubtful characters: a preset (off, soft, strong) or the thresholds typed in the advanced section. */
function applyMarking() {
  // the fields hold what `commitThreshold` accepted (0 to 1, shown with the decimal mark of the language): what is read here is what they show
  const num = (id, fallback) => parseThreshold($(id).dataset.value ?? '').value ?? fallback;
  const unc = num('unc-input', 0.6);
  const unr = num('unr-input', 0.3);
  app.transcript.setThresholds({ uncertain: unc, unreadable: unr, altMin: num('altmin-input', 0.25), altMax: num('altmax-input', 0.9) });
  if (app.wf) app.wf.dirty = true; // the letters on the traces follow the text (FUNC6.3), also while nothing is received
  const name = markingName(unc, unr);
  $('marking-select').value = name;
  $('marking-select').querySelector('[value="custom"]').hidden = name !== 'custom';
}

/** The default length of the text history, characters per channel (the same as the program, `DEFAULT_HISTORY_CHARS`). */
export const DEFAULT_HISTORY_CHARS = 4000;

/** The settings of the text history and the callsign list (Advanced of the Wygląd tab). */
function initViewLimits() {
  // `persist` is false for the start: only a value the person typed is stored, so a stored value is always a choice
  // (before 2026-11-30 the start stored the default 0, which cannot be told from a chosen 0: such a value stays)
  const apply = (persist = true) => {
    const bounded = (id, fallback) => Math.min(Number($(id).max), Math.max(Number($(id).min), Math.round(readNumber(id, fallback))));
    $('history-input').value = String(bounded('history-input', DEFAULT_HISTORY_CHARS));
    $('chips-input').value = String(bounded('chips-input', 12));
    $('fade-input').value = String(bounded('fade-input', 300));
    if (persist) {
      store.set('history', $('history-input').value);
      store.set('chips', $('chips-input').value);
      store.set('fade', $('fade-input').value);
    }
    app.transcript.setHistory(Number($('history-input').value));
    if (app.sideCards) app.sideCards.render();
  };
  // one-time migration: the old page stored the default 0 at every start, so a stored 0 of a
  // visitor who has not been here since is not a choice; it becomes 4000 once. Afterwards only a typed value is stored,
  // so a 0 typed later stays.
  if (store.get('history-migrated', '0') !== '1') {
    if (store.get('history', '') === '0') store.set('history', String(DEFAULT_HISTORY_CHARS));
    store.set('history-migrated', '1');
  }
  $('history-input').value = store.get('history', String(DEFAULT_HISTORY_CHARS));
  $('chips-input').value = store.get('chips', '12');
  $('fade-input').value = store.get('fade', '300');
  for (const id of ['history-input', 'chips-input', 'fade-input']) $(id).addEventListener('change', () => apply());
  apply(false);
}

/**
 * B2: the dimming of closed transmissions of a low mean confidence (the switch of the settings, on by default, kept in `dim`).
 * It applies to the neural CW decoder in the single-signal mode only: the classic decoder and RTTY have another scale of confidence,
 * and the "All" mode shows channels, not transmissions; there the switch is greyed out (the whole line, as in the program) and the
 * reason stands under it as a line of text. Only the look changes; the text, the copy, the file and the alarms are whole.
 */
function dimApplicable() {
  return !rttySelected() && $('decoder-select').value === 'neural' && $('mode-select').value !== 'multi';
}

function syncDim() {
  if (!app.transcript) return;
  const applicable = dimApplicable();
  const multiOnly = !applicable && !rttySelected() && $('decoder-select').value === 'neural';
  $('dim-check').disabled = !applicable;
  $('dim-check').closest('label').classList.toggle('off', !applicable);
  const note = t(applicable ? 'dim_hint' : multiOnly ? 'dim_multi_tip' : 'dim_inactive_tip');
  $('dim-note').textContent = note;
  $('dim-check').closest('label').title = applicable ? t('dim_tip') : note;
  app.transcript.onChannelClick = (channel) => {
    const hz = app.transcript.freq.get(channel);
    if (!app.iqRun || !app.wide || hz === undefined) return;
    const tr = app.wide.tracks.find((x) => Number.isFinite(x.rf_hz) && Math.abs(x.rf_hz - hz) < 0.5);
    if (tr) pickListen(tr);
    else {
      // a row that is no track of the run (a file without a centre frequency has no radio frequencies): said, not silent
      app.listenMsg = () => t('iq_listen_no_rf');
      renderIqRun();
    }
  };
  app.transcript.setLabelTip(app.iqRun ? t('row_tip_iq') : '');
  app.transcript.dimTip = (mean) => t('dim_row_tip', dimMeanText(mean, DECIMAL_COMMA.has(app.lang) ? ',' : '.'));
  app.transcript.setDim($('dim-check').checked, applicable);
}

function initDim() {
  $('dim-check').checked = store.get('dim', '1') === '1';
  $('dim-check').addEventListener('change', () => {
    store.set('dim', $('dim-check').checked ? '1' : '0');
    syncDim();
  });
  $('decoder-select').addEventListener('change', syncDim);
  syncDim();
}

/**
 * The threshold as the field shows it (T57.1, D6; the program's `threshold_drag`): two decimals and the decimal mark of the language, so `0,60` in Polish as the hint says.
 * The stored text (`data-value`) keeps a point; either mark is taken when typed.
 */
function thresholdText(v) {
  const text = (Math.round(v * 1000) / 1000).toFixed(2);
  return DECIMAL_COMMA.has(app.lang) ? text.replace('.', ',') : text;
}

/** The threshold fields again from the values they hold (the language changed: the decimal mark follows it). */
function refreshThresholds() {
  for (const id of ['unc-input', 'unr-input', 'altmin-input', 'altmax-input']) {
    const v = parseThreshold($(id).dataset.value ?? '').value;
    if (v !== null && document.activeElement !== $(id)) $(id).value = thresholdText(v);
  }
}

/** Puts an accepted threshold into the field (shown) and its `data-value` (read by `applyMarking`). */
function showThreshold(id, v) {
  const x = Math.round(v * 1000) / 1000;
  $(id).dataset.value = String(x);
  $(id).value = thresholdText(x);
}

/**
 * What was typed in a threshold field (the rule of `parseThreshold`, the program's too): 0 to 1 is taken, 1 to 100 is percent, anything else is
 * refused and the previous value stays; the field shows the value in force and a note under the fields says what happened. Returns the value.
 */
function commitThreshold(id, key, fallback) {
  const typed = $(id).value.trim();
  const r = parseThreshold(typed);
  const previous = parseThreshold($(id).dataset.value ?? '').value ?? fallback;
  const value = r.value ?? previous;
  showThreshold(id, value);
  store.set(key, $(id).dataset.value);
  const hint = $('marking-hint');
  if (r.kind === 'percent') hint.textContent = t('thr_percent', typed, $(id).value);
  else if (r.kind === 'refused') hint.textContent = t('thr_refused', typed, $(id).value);
  else hint.textContent = t('thr_hint');
  return value;
}

function initMarking() {
  const saved = store.get('marking', 'strong');
  const preset = MARKING[saved];
  const fields = [['unc', 'unc-input', 0.6], ['unr', 'unr-input', 0.3], ['altmin', 'altmin-input', 0.25], ['altmax', 'altmax-input', 0.9]];
  const [u, r] = preset ?? fields.slice(0, 2).map(([key, , d]) => parseThreshold(store.get(key, String(d))).value ?? d);
  showThreshold('unc-input', u);
  showThreshold('unr-input', r);
  for (const [key, id, d] of fields.slice(2)) showThreshold(id, parseThreshold(store.get(key, String(d))).value ?? d);
  $('marking-select').value = saved in MARKING ? saved : 'custom';
  applyMarking();
  $('marking-select').addEventListener('change', () => {
    const p = MARKING[$('marking-select').value];
    if (!p) return; // "own thresholds" is only shown, not chosen
    showThreshold('unc-input', p[0]);
    showThreshold('unr-input', p[1]);
    $('marking-hint').textContent = t('thr_hint');
    store.set('marking', $('marking-select').value);
    applyMarking();
  });
  for (const [key, id, d] of fields) {
    $(id).addEventListener('change', () => {
      commitThreshold(id, key, d);
      for (const [k, other] of fields.map(([k2, id2]) => [k2, id2])) store.set(k, $(other).dataset.value);
      // typing the thresholds of a preset selects it; any others are "own thresholds"
      applyMarking();
      store.set('marking', $('marking-select').value);
    });
  }
}

/**
 * `cw.setup` is '1' once the first-run tutorial was closed and '0' from the first visit until then. The old page
 * never wrote it: a visitor with other stored settings (not the language and the theme, which the first visit
 * may write) and no `cw.setup` is a returning one, and the tutorial is not for them.
 */
function migrateStored() {
  try {
    if (localStorage.getItem('cw.setup') !== null) return;
    const used = Object.keys(localStorage).some((k) => k.startsWith('cw.') && k !== 'cw.lang' && k !== 'cw.theme');
    store.set('setup', used ? '1' : '0');
  } catch {
    /* no storage: every visit is a first one */
  }
}

/**
 * The language of the page before the first frame: the stored choice (an old `pl` or `en` loads as it was), else the first
 * language of the browser's list that the page has, else English; its texts are loaded (Polish and English are in strings.js).
 */
async function prepareLanguage() {
  let stored = null;
  try {
    stored = localStorage.getItem('cw.lang');
  } catch {
    /* no storage: the browser decides */
  }
  const wanted = LANGUAGES.some((l) => l.code === stored) ? stored : languageFor(navigator.languages?.length ? navigator.languages : [navigator.language]);
  app.lang = await loadLanguage(wanted);
}

/** The list of languages: every language in its own language (a list, not a group of buttons). */
function fillLanguageList() {
  const select = $('lang-select');
  select.replaceChildren(
    ...LANGUAGES.map((l) => {
      const option = new Option(l.name, l.code);
      option.lang = l.code === 'zh' ? 'zh-Hans' : l.code;
      return option;
    }),
  );
}

function init() {
  storageFailed = !storageWorks();
  renderStorageNote();
  initSegmented(); // the choice lists the program shows as groups of buttons (before any value is set)
  migrateStored();
  app.transcript = new Transcript($('decoded-text'));
  app.transcript.onContent = syncTextButtons;
  app.transcript.onForget = (channels) => {
    for (const channel of channels) app.transcriptChannels.delete(channel);
    renderChannelSelect();
  };
  app.transcript.onRowDone = announceRow;
  app.learnView = new LearnView($('learn-rows'), t);
  app.learnView.marksOf = learnMarkTimes;
  syncTextButtons();
  // M66 (T66.8c): the question lies over the field of the rows; the field gets room under the newest row as high as the question, and follows
  if (typeof ResizeObserver === 'function') {
    new ResizeObserver(() => {
      const q = $('learn-quiz');
      $('learn-rows-wrap').style.setProperty('--quiz-h', q.hidden ? '0px' : `${Math.ceil(q.getBoundingClientRect().height)}px`);
      app.learnView?.stickToEnd();
    }).observe($('learn-quiz'));
  }
  app.quizView = new QuizView($('learn-quiz'), t, (i) => app.worker?.postMessage({ type: 'quizanswer', i }), () => app.worker?.postMessage({ type: 'quizdismiss' }));
  initLearnControls();
  initStationsControls();
  initRadar();
  requestAnimationFrame(renderKeyBar);
  // the frequency of a row: kHz with three decimals over an IQ file (a radio frequency), Hz of an audio tone otherwise (as the program)
  app.transcript.freqText = (hz) => freqOf(hz, true);
  app.newCount = 0;
  // new paragraphs are counted only while the view is away from the bottom
  app.transcript.onParagraph = (stuck) => {
    if (!stuck) {
      app.newCount++;
      renderNewButton();
    }
  };
  $('decoded-text').addEventListener('scroll', () => {
    if (app.newCount > 0 && app.transcript.atBottom()) {
      app.newCount = 0;
      renderNewButton();
    }
  });
  $('new-btn').addEventListener('click', backToBottom);
  setTextSize(textSizeOf(app.ws));
  $('text-size').addEventListener('input', (e) => setTextSize(Number(e.target.value)));
  $('text-time').checked = store.get('texttime', '1') === '1';
  const showTime = () => {
    const check = $('text-time').checked;
    store.set('texttime', check ? '1' : '0');
    $('decoded-text').classList.toggle('no-timestamps', !check);
  };
  $('text-time').addEventListener('change', showTime);
  showTime();
  $('channel-select').addEventListener('change', (e) => {
    app.transcript.filterChannel(e.target.value === '' ? null : Number(e.target.value));
    backToBottom();
  });
  applyTheme(store.get('theme', 'dark'));
  applySafeColors(store.get('safe', '0') === '1');
  $('safe-colors').addEventListener('change', () => {
    store.set('safe', $('safe-colors').checked ? '1' : '0');
    applySafeColors($('safe-colors').checked);
  });
  fillLanguageList();
  applyLanguage(app.lang);
  const decoder = store.get('decoder', 'neural');
  $('decoder-select').value = ['neural', 'classic'].includes(decoder) ? decoder : 'neural';
  app.rtty = decoder === 'rtty' || store.get('rtty', '0') === '1';
  for (const [id, fallback] of [['rtty-center', 2210], ['rtty-shift', 170], ['rtty-baud', 45.45]]) {
    const input = $(id);
    input.value = store.get(id, fallback);
    input.value = boundedNumber(id, fallback);
  }
  showRttyBaud();
  // a stored pair that does not fit (an old page, another shift): the centre is fitted, shift and rate stay
  const repaired = repairedRttyCenter(boundedNumber('rtty-center', 2210), boundedNumber('rtty-shift', 170));
  $('rtty-center').value = repaired;
  store.set('rtty-center', repaired);
  $('rtty-baud').addEventListener('change', () => {
    const baud = boundedNumber('rtty-baud', 45.45);
    store.set('rtty-baud', String(baud));
    showRttyBaud();
    renderDecoder();
    sendModeChange();
  });
  // the free shift field: a shift that would put a tone out of band is rejected, not fitted
  $('rtty-shift').addEventListener('change', () => {
    const value = boundedNumber('rtty-shift', 170);
    if (!tuneRtty({ shift: value })) $('rtty-shift').value = store.get('rtty-shift', '170');
  });
  // the mark field of the settings: the pair follows the mark
  $('rtty-mark').addEventListener('change', () => tuneRtty({ mark: readNumber('rtty-mark', rttyTones().mark) }));
  $('rtty-reverse').checked = store.get('rtty-reverse', '0') === '1';
  $('rtty-reverse').addEventListener('change', () => {
    store.set('rtty-reverse', $('rtty-reverse').checked ? '1' : '0');
    renderDecoder();
    sendModeChange();
  });
  for (const [select, input] of [['rtty-shift-preset', 'rtty-shift'], ['rtty-baud-preset', 'rtty-baud']]) {
    $(select).addEventListener('change', () => {
      if ($(select).value === 'own') return;
      if (input === 'rtty-shift') {
        pickRttyShift(Number($(select).value));
        return;
      }
      $(input).value = $(select).value;
      $(input).dispatchEvent(new Event('change'));
    });
  }
  syncRttyPresets();
  $('rtty-usos').checked = store.get('rtty-usos', '1') === '1';
  $('rtty-usos').addEventListener('change', () => {
    store.set('rtty-usos', $('rtty-usos').checked ? '1' : '0');
    renderDecoder();
    sendModeChange();
  });
  $('rtty-context').checked = store.get('rtty-context', '0') === '1'; // off until the checkpoint M69-1
  $('rtty-context').addEventListener('change', () => {
    store.set('rtty-context', $('rtty-context').checked ? '1' : '0');
    app.rttyFailed = false;
    void syncContext();
  });
  $('decoder-select').addEventListener('change', () => {
    store.set('decoder', $('decoder-select').value);
    renderDecoder();
    sendModeChange();
  });
  $('mode-select').value = storedChoice('mode-select', 'mode', 'single'); // an unknown stored value is the default, as in the program; follows the signal, as the program does
  $('freq-input').value = storedFreq();
  loadField('capture-input', 'capture', 100);
  loadField('maxch-input', 'maxch', 16);
  $('input-channel').value = ['left', 'right', 'mix'].includes(store.get('inch', 'left')) ? store.get('inch', 'left') : 'left';
  $('input-channel').addEventListener('change', () => {
    store.set('inch', $('input-channel').value);
    renderChannelInfo();
  });
  $('device-select').addEventListener('change', () => {
    app.inputChannelCount = 0; // another device: its channels are not known until it starts
    renderChannelInfo();
  });
  $('tune-step').value = store.get('tunestep', '10');
  $('tune-step').addEventListener('change', () => {
    $('tune-step').value = String(tuneStep());
    store.set('tunestep', $('tune-step').value);
    renderShortcuts(); // the list and the label of the waterfall name the step
  });
  renderShortcuts();
  $('afc-check').checked = store.get('afc', '1') === '1';
  // the QSO notes card is off by default, as in the program
  $('qso-notes-check').checked = store.get('qso_notes', '1') === '1'; // on in Ragchew unless the visitor switched it off
  $('qso-notes-check').addEventListener('change', () => {
    store.set('qso_notes', $('qso-notes-check').checked ? '1' : '0');
    app.sideCards.setShowNotes($('qso-notes-check').checked);
  });
  // the cards per channel are off by default, as in the program
  // a listener without a callsign is not asked for one (PL-7)
  $('listen-only-check').checked = store.get('listen_only', '0') === '1';
  $('listen-only-check').addEventListener('change', () => {
    store.set('listen_only', $('listen-only-check').checked ? '1' : '0');
    renderBar();
    app.sideCards.renderCallHint();
  });
  $('per-channel-check').checked = store.get('per_channel_cards', '1') === '1';
  $('per-channel-quick').checked = $('per-channel-check').checked;
  // the switch is in the settings and next to the controls of the many-signals mode: one state, two places
  for (const [from, to] of [['per-channel-check', 'per-channel-quick'], ['per-channel-quick', 'per-channel-check']]) {
    $(from).addEventListener('change', () => {
      $(to).checked = $(from).checked;
      store.set('per_channel_cards', $(from).checked ? '1' : '0');
      sendView();
    });
  }
  // the callers of the DX station (FUNC3.3): off by default, as in the program
  $('dx-listen-check').checked = store.get('dx_listen', '0') === '1';
  for (const id of ['dx-listen-check', 'dx-read-check']) {
    $(id).addEventListener('change', () => {
      $('dx-listen-check').checked = $(id).checked;
      store.set('dx_listen', $(id).checked ? '1' : '0');
      sendView();
    });
  }
  $('mode-select').addEventListener('change', sendView);
  $('decoder-select').addEventListener('change', renderDxListen);
  setWorkArea(store.get('ws', 'ragchew'));
  $('exchange-select').value = storedChoice('exchange-select', 'exchange', 'RstAny'); // "dowolna" as in the program; a stored choice stays
  $('dx-call-input').value = store.get('dxcall', '');
  renderDxNote();
  updateModeFields();

  for (const b of document.querySelectorAll('button[data-ws]')) {
    b.addEventListener('click', () => {
      setWorkArea(b.dataset.ws);
      store.set('ws', app.ws);
    });
  }
  $('context-check').addEventListener('change', () => {
    store.set(`context_${app.ws}`, $('context-check').checked ? '1' : '0');
    app.contextFailed = false; // switched on again by hand: tried at once
    syncRolling();
    sendModeChange(); // a running session takes the context (or its absence) at once
  });
  $('rolling-check').checked = store.get('context_rolling', '1') === '1';
  $('rolling-check').addEventListener('change', () => {
    store.set('context_rolling', $('rolling-check').checked ? '1' : '0');
    syncRolling();
    sendModeChange(); // as a change of the profile: a running session gets the new context, `contextKey` holds the switch
  });
  $('second-check').checked = store.get('second_opinion', '1') === '1';
  $('second-check').addEventListener('change', () => {
    store.set('second_opinion', $('second-check').checked ? '1' : '0');
    syncSecond();
    sendModeChange(); // a running session gets the new context, `contextKey` holds the switch
  });
  $('later-check').checked = store.get('later_sound', '0') === '1';
  $('later-check').addEventListener('change', () => {
    store.set('later_sound', $('later-check').checked ? '1' : '0');
    syncLater();
    sendModeChange(); // a running session gets the new context, `contextKey` holds the switch
  });
  $('exchange-select').addEventListener('change', () => store.set('exchange', $('exchange-select').value));
  $('dx-call-input').addEventListener('input', () => app.sideCards?.renderDxSign());
  $('dx-call-input').addEventListener('change', () => {
    $('dx-call-input').value = $('dx-call-input').value.trim().toUpperCase();
    store.set('dxcall', $('dx-call-input').value);
    renderDxNote();
    sendView();
    // the suggestion of the same callsign goes at once (review T66.12): a stopped stream sends no new view of the card
    if (app.sideCards?.data?.dx) { app.sideCards.renderDx(app.sideCards.data.dx); app.sideCards.renderDxLine(); }
  });
  $('scp-file').addEventListener('change', async (e) => {
    const file = e.target.files && e.target.files[0];
    if (!file) {
      app.scpText = '';
      app.scpName = '';
      requestScpRelease();
      return;
    }
    app.scpText = await file.text(); // read here, never uploaded
    app.scpName = file.name;
    app.contextNote = () => t('scp_loaded', file.name);
    renderStatus();
    requestScpRelease();
  });

  let langSeq = 0;
  $('lang-select').addEventListener('change', async (e) => {
    // the texts of the language come first (a file of its own), then the page is drawn with them; a later choice that comes first wins (L8-C10)
    const seq = ++langSeq;
    const code = await loadLanguage(e.target.value);
    if (seq !== langSeq) return;
    store.set('lang', code);
    applyLanguage(code);
    refreshDevices();
  });
  $('theme-select').addEventListener('change', (e) => {
    store.set('theme', e.target.value);
    applyTheme(e.target.value);
  });
  $('mode-select').addEventListener('change', () => {
    clearNote();
    store.set('mode', $('mode-select').value);
    if ($('mode-select').value !== 'multi') store.set('mode1', $('mode-select').value);
    updateModeFields();
    renderTnc();
    sendModeChange();
    updateWfMarkers();
  });
  $('freq-input').addEventListener('change', () => {
    if (rttySelected()) {
      // the field is the mark tone in RTTY
      tuneRtty({ mark: readNumber('freq-input', rttyTones().mark) });
      return;
    }
    // an empty or non-numeric field is a refused value too (the old tuning stays, no retune to 600 Hz)
    const raw = $('freq-input').value.trim();
    const typed = raw === '' ? NaN : $('freq-input').valueAsNumber;
    if (!(Math.round(typed) >= tuneRange.min && Math.round(typed) <= tuneRange.max)) {
      // a tone typed outside the range is not taken: the old tuning stays and the status bar says why (as in the program)
      noteToneRefused();
      $('freq-input').value = storedFreq();
      return;
    }
    // whole Hz (600.5 and 1e3 give 601 and 1000), as the arrows and the clicks
    clearNote();
    $('freq-input').value = String(Math.round(typed));
    store.set('freq', $('freq-input').value);
    sendModeChange();
    updateWfMarkers();
  });
  // Esc puts the typing away and keeps the tuning (as in the program); the arrows step by 10 Hz and stop at the edges of the range
  $('freq-input').addEventListener('keydown', (e) => {
    if (rttySelected() || e.ctrlKey || e.altKey || e.metaKey) return;
    if (e.key === 'Escape') {
      $('freq-input').value = storedFreq();
      return;
    }
    if (e.key !== 'ArrowUp' && e.key !== 'ArrowDown') return;
    e.preventDefault();
    const now = Number.isFinite($('freq-input').valueAsNumber) ? $('freq-input').valueAsNumber : Number(storedFreq());
    $('freq-input').value = String(now);
    setFreq(Math.round(now + (e.key === 'ArrowUp' ? 10 : -10)), true);
  });
  for (const [id, key, fallback] of [['capture-input', 'capture', 100], ['maxch-input', 'maxch', 16]]) {
    $(id).addEventListener('change', () => {
      store.set(key, settleField(id, Number(store.get(key, String(fallback)))));
      sendModeChange();
      updateWfMarkers();
    });
  }
  app.sideCards = new SideCards(document.body, {
    t: (...a) => t(...a),
    lang: () => app.lang,
    now: () => app.stats.streamTime,
    age: ageOf,
    away: () => Boolean(app.sdrRun) && app.awayTold > 0,
    clock: () => new Date().toISOString().slice(11, 19),
    myCall: () => app.myCall,
    decimal: (n) => decimalText(n, 1),
    freq: freqOf,
    callersRead: () => $('dx-listen-check').checked && callersCanBeRead(),
    readsCw: () => !rttySelected(),
    running: () => app.state === 'running',
    listenOnly: () => store.get('listen_only', '0') === '1',
    callsDrawn: fitCalls,
    chipsMax: () => Number($('chips-input').value) || 12,
    fadeEnd: () => Number($('fade-input').value) || 300,
    copy: copyCall,
    radar: () => app.lastRadar,
    shownChanged: () => updateWfMarkers(),
    forecastOn: () => readForecastOn(store),
    selectable: (ch) => !!queueTag(app.lastRadar?.sap?.queue, ch),
    select: (ch) => sapAct('select', ch, app.lastRadar?.sap?.queue?.epoch),
    send: (m) => app.worker && app.worker.postMessage(m),
    setDxCall: (call) => {
      $('dx-call-input').value = call;
      $('dx-call-input').dispatchEvent(new Event('change'));
    },
  });
  app.transcript.onFilter = (channel) => app.sideCards.narrow(channel); // the exchange is that of the channel whose text is shown
  app.sideCards.showNotes = $('qso-notes-check').checked;
  app.sideCards.setWorkspace(app.ws);
  app.sideCards.relabel();
  $('contest-select').addEventListener('change', () => {
    app.contest = $('contest-select').value;
    store.set('contest', app.contest);
    fillContestList();
    syncExchangeField();
    syncContestHint();
    sendView();
  });
  $('exchange-select').addEventListener('change', sendView);
  $('mode-select').addEventListener('change', renderRule);
  $('track-check').addEventListener('change', () => {
    $('mode-select').value = $('track-check').checked ? 'single' : 'fixed';
    $('mode-select').dispatchEvent(new Event('change'));
  });
  loadCatalogue();
  $('my-call-input').value = store.get('mycall', '');
  $('alert-near').checked = store.get('alert_near', '1') === '1';
  $('alert-partial').checked = store.get('alert_partial', '1') === '1';
  $('alert-sound').checked = store.get('alert_sound', '0') === '1';
  $('alert-volume').value = store.get('alert_volume', '0.3');
  $('my-call-input').addEventListener('change', applyMyCall);
  $('watch-input').value = store.get('watch', '');
  $('watch-input').addEventListener('change', applyWatch);
  if ($('watch-input').value !== '') applyWatch();
  for (const [id, key] of [['alert-near', 'alert_near'], ['alert-partial', 'alert_partial']]) {
    $(id).addEventListener('change', () => {
      store.set(key, $(id).checked ? '1' : '0');
      applyMyCall();
    });
  }
  $('alert-sound').addEventListener('change', () => {
    store.set('alert_sound', $('alert-sound').checked ? '1' : '0');
    if ($('alert-sound').checked) enableAlertAudio();
  });
  $('alert-volume').addEventListener('input', () => store.set('alert_volume', $('alert-volume').value));
  $('alert-test-btn').addEventListener('click', () => {
    enableAlertAudio();
    beep('exact');
  });
  // the banner wraps to two lines in a narrow window or a long language: the picture under it follows its height
  new ResizeObserver(syncBannerPicture).observe($('alert-banner'));
  $('alert-dismiss-btn').addEventListener('click', closeAlarmBanner);
  $('alert-show-btn').addEventListener('click', () => app.banner && goToAlarm(app.banner.alert));
  const back = () => {
    if (app.titleMarked && !document.hidden) markTitle(false);
  };
  document.addEventListener('visibilitychange', back);
  window.addEventListener('focus', back);
  if (app.myCall === '' && $('my-call-input').value) applyMyCall();
  renderAlertList();
  $('alt-select').value = storedChoice('alt-select', 'alt', 'inline');
  app.transcript.setAltMode($('alt-select').value);
  $('alt-select').addEventListener('change', () => {
    store.set('alt', $('alt-select').value);
    app.transcript.setAltMode($('alt-select').value);
  });
  initMarking();
  initDim();
  initViewLimits();
  $('wf-span').value = ['full', 'wide', 'cw'].includes(store.get('wfspan', 'full')) ? store.get('wfspan', 'full') : 'full';
  $('wf-span').addEventListener('change', () => {
    store.set('wfspan', $('wf-span').value);
    if (app.wf) {
      app.wf.setSpan($('wf-span').value);
      updateWfMarkers();
    }
    syncWfQuick();
  });
  // the quick choice on the picture (T39.12) is the same setting; a change of the span there goes through the select
  for (const b of document.querySelectorAll('#wf-quick button')) b.addEventListener('click', () => chooseWfSpan(b.dataset.span));
  $('wf-pause').addEventListener('click', () => app.wf?.backStop());
  heldStep($('wf-older'), 1);
  heldStep($('wf-newer'), -1);
  $('wf-live').addEventListener('click', () => app.wf?.backLive());
  // a key held on the pause button or on "Live" (or still held when the focus comes here from "Later") changes nothing more: one press is one change
  for (const id of ['wf-pause', 'wf-live']) {
    $(id).addEventListener('keydown', (e) => {
      if (e.repeat && (e.key === 'Enter' || e.key === ' ')) e.preventDefault();
    });
  }
  for (const [id, closer] of [['wf-out', -1], ['wf-in', 1]]) $(id).addEventListener('click', (e) => e.currentTarget.getAttribute('aria-disabled') !== 'true' && app.wf?.zoomStep(closer));
  syncWfQuick();
  // the direction of the picture: vertical (time down, the default) or horizontal (time to the right; T39.2); display only
  $('wf-orient').value = store.get('wforient', 'vertical') === 'horizontal' ? 'horizontal' : 'vertical';
  $('wf-orient').addEventListener('change', () => {
    store.set('wforient', $('wf-orient').value);
    // the horizontal view starts on the wide CW span: the whole band is too wide to read a station there (T39.12, as the program)
    if ($('wf-orient').value === 'horizontal' && $('wf-span').value === 'full') chooseWfSpan('wide');
    syncWfOrient();
    updateWaterfallHeight();
    // the speed of the new direction (D-4): its own setting is shown and applied at once
    syncWfLookControls();
    if (app.wf) {
      app.wf.setOrientation($('wf-orient').value === 'horizontal');
      applyWfLook();
      updateWfMarkers();
    }
  });
  syncWfOrient();
  for (const id of ['text-size', 'contrast-range', 'wf-brightness', 'alert-volume']) $(id).addEventListener('input', renderRangeValues);
  $('contrast-range').value = store.get('contrast', '45');
  $('contrast-range').addEventListener('input', () => {
    store.set('contrast', $('contrast-range').value);
    if (app.worker) app.worker.postMessage({ type: 'contrast', db: Number($('contrast-range').value) });
    if (app.wf) app.wf.setLevels($('wf-auto').checked, Number($('contrast-range').value));
  });
  // the automatic level of the picture (Auto, on by default): the contrast is then an offset; display only
  $('wf-auto').checked = store.get('wfauto', '1') === '1';
  $('wf-auto').addEventListener('change', () => {
    store.set('wfauto', $('wf-auto').checked ? '1' : '0');
    if (app.wf) app.wf.setLevels($('wf-auto').checked, Number($('contrast-range').value));
  });
  // the brightness of the waterfall picture (the night); display only
  $('wf-brightness').value = store.get('wfdim', '100');
  $('wf-brightness').addEventListener('input', () => {
    store.set('wfdim', $('wf-brightness').value);
    if (app.wf) app.wf.setBrightness(Number($('wf-brightness').value) / 100);
  });
  setupWfLookControls();
  setupWfPanel(); // after every setting it copies has its value
  // a phone: the cards are above the text and can be folded away
  // a phone starts with the cards folded (the text comes first); a choice the visitor made is kept
  // the same when an open page becomes that narrow, beside a logger (T67.38p); a wide page shows them whatever the choice for a narrow one is
  const narrow = window.matchMedia('(max-width: 760px)');
  const foldSide = () => {
    const fold = store.get('sidecollapsed', narrow.matches ? '1' : '0') === '1';
    $('side').dataset.collapsed = fold ? '1' : '0';
    document.body.classList.toggle('side-folded', fold);
    $('side-toggle').setAttribute('aria-expanded', String(!fold));
  };
  foldSide();
  narrow.addEventListener('change', foldSide);
  $('side-toggle').addEventListener('click', () => {
    const fold = $('side').dataset.collapsed !== '1';
    $('side').dataset.collapsed = fold ? '1' : '0';
    document.body.classList.toggle('side-folded', fold);
    store.set('sidecollapsed', fold ? '1' : '0');
    $('side-toggle').setAttribute('aria-expanded', String(!fold));
  });
  $('afc-check').addEventListener('change', () => {
    store.set('afc', $('afc-check').checked ? '1' : '0');
    // live: the running session takes it at once, no channel is closed (the program does the same)
    syncAfc();
    renderStatus();
  });
  $('run-btn').addEventListener('click', toggleRun);
  for (const b of document.querySelectorAll('[data-channel-mode]')) {
    b.addEventListener('click', () => setChannelMode(b.dataset.channelMode));
  }
  initSettingsDialog();
  initSideSplit();
  initWfSplit();
  initWfMenu();
  initRig();
  initSdr();
  window.addEventListener('resize', scheduleFit);
  $('calls-card').addEventListener('toggle', fitCalls);
  // whatever takes room from the text or gives it back (the window, the waterfall, the lines above) may give the list another height
  if (typeof ResizeObserver !== 'undefined') new ResizeObserver(() => requestAnimationFrame(fitCalls)).observe(document.querySelector('.transcript-wrap'));
  if (typeof ResizeObserver !== 'undefined') {
    // the bar and each of its parts: a font that comes late or a theme with other letters changes their widths and nothing in their content
    const sizes = new ResizeObserver(scheduleFit);
    for (const el of [$('topbar'), ...$('bar-main').children, ...$('bar-end').children]) sizes.observe(el);
  }
  watchBar();
  // "Open WAV...": the button of the bar and the one of the Audio tab choose a file and play it at once; a file
  // dropped on the page does the same (the browser has no dialog of its own, so the file chooser is the browser's)
  for (const id of ['open-wav-btn', 'wav-open-btn']) $(id).addEventListener('click', () => $('open-wav-input').click());
  $('open-wav-input').addEventListener('change', () => {
    // a recording may be chosen together with its `.xattr` dump (the page cannot look for a neighbouring file)
    const files = [...$('open-wav-input').files];
    const chosen = splitChosen(files);
    $('open-wav-input').value = '';
    if (chosen) void openChosen(chosen, files);
    else if (files.length > 0) showError(t('iq_only_dump', onlyDumpName(files)));
  });
  $('iq-close').addEventListener('click', closeIq);
  initFileBar();
  $('iq-open-audio').addEventListener('click', () => void openIqAsAudio());
  $('iq-open-as-iq').addEventListener('click', () => void openOfferedAsIq());
  $('iq-center-input').addEventListener('input', () => {
    if (!app.iq) return;
    app.iq.centerText = $('iq-center-input').value;
    if (app.wide) app.wide.setCenter(iqCenterHz());
    clearTimeout(app.iqCenterTimer);
    app.iqCenterTimer = setTimeout(applyIqCenter, IQ_CENTER_SETTLE_MS);
    renderIq();
  });
  // Enter confirms: what was typed becomes the number of kHz it was read as (`7,048 MHz` -> `7048`) and the field is left
  $('iq-center-input').addEventListener('keydown', (e) => {
    if (e.key !== 'Enter' || !app.iq) return;
    applyIqCenter();
    const plain = confirmCenterText(app.iq.centerText);
    if (plain !== null) {
      app.iq.centerText = loc(plain); // the decimal mark of the language (`14025,3`); both marks are read back
      $('iq-center-input').value = app.iq.centerText;
    } else if (parseCenterKhz(app.iq.centerText) === null) return;
    renderIq();
    $('iq-center-input').blur();
  });
  document.addEventListener('dragover', (e) => {
    if (e.dataTransfer?.types?.includes('Files')) e.preventDefault();
  });
  document.addEventListener('drop', (e) => {
    const files = [...(e.dataTransfer?.files || [])];
    if (files.length === 0) return; // text or a link dropped: not ours
    // the browser would open a file it is given in the tab (and the page with it): every drop of files is ours
    e.preventDefault();
    const chosen = splitChosen(files);
    if (chosen) void openChosen(chosen, files);
    else showError(t('iq_only_dump', onlyDumpName(files)));
  });
  $('record-btn').addEventListener('click', toggleRecording);
  $('refresh-btn').addEventListener('click', refreshDevices);
  // the output of the listening to a track of an IQ file (T43.8): its own setting, not the alarms' and not the input's
  $('listen-device-refresh').addEventListener('click', () => void refreshListenDevices());
  $('listen-device').addEventListener('change', () => {
    store.set('listen_device', $('listen-device').value);
    if (app.listen) void applyListenSink(app.listen);
  });
  void refreshListenDevices();
  app.tnc = new TncPort({
    serial: navigator.serial,
    onState: onTncState,
    onDropped: onTncDropped,
    onChange: renderTnc,
  });
  app.onTnc = (bytes) => app.tnc.enqueue(bytes);
  // requestPort() must run inside the click handler: connect() asks first and awaits afterwards
  $('tnc-connect-btn').addEventListener('click', () => {
    clearError();
    keepText($('tnc-forget-result'), null);
    app.tncUserClosed = false;
    app.tnc.connect();
  });
  $('tnc-disconnect-btn').addEventListener('click', () => {
    app.tncUserClosed = true;
    app.tnc.disconnect();
  });
  $('tnc-test-btn').addEventListener('click', () => app.tnc.test());
  $('tnc-forget-btn').addEventListener('click', async () => {
    if (app.tnc.connecting) return; // the chosen port would be forgotten
    const n = await app.tnc.forgetPorts();
    keepText($('tnc-forget-result'), () => (n > 0 ? t('tnc_forget_done', n) : t('tnc_forget_none')));
  });
  $('clear-btn').addEventListener('click', clearTranscript);
  $('undo-clear-btn').addEventListener('click', undoClear);
  $('decoded-text').addEventListener('click', (e) => {
    const el = e.target instanceof Element ? e.target.closest('[data-call]') : null;
    // what the eye sees is copied: the letters of the word around the one clicked (the told text may be another one after a refused revision)
    const shown = el ? app.transcript.shownWord(el) : null;
    if (shown) copyCall(shown);
  });
  initTouchTips($('decoded-text'));
  $('copy-btn').addEventListener('click', copyAll);
  $('download-btn').addEventListener('click', download);
  initMarkButton();
  initUnloadGuard();
  $('journal-btn').addEventListener('click', downloadJournal);

  app.cq = new CqPanel({
    $,
    t,
    decimal: (n, k) => decimalText(n, k),
    worker: () => app.worker,
    live: () => app.state === 'running' && !playsFile() && !app.iqRun,
    reading: () => {
      const r = rigReading();
      return r && r.ageS <= 2 ? r : null;
    },
    tone: () => (rttySelected() ? Number($('rtty-center')?.value) || rigConvention().pitchHz : rigReading() ? rigConvention().pitchHz : Number(storedFreq())),
    khz: (hz) => rigKhzText(hz),
    rtty: () => rttySelected(),
  });
  setInterval(() => app.cq.step(), 500);
  setInterval(outageStep, 500);
  app.magnify = new MagnifyUi({
    $,
    t,
    wf: () => app.wf,
    monitor: () => app.monitor,
    worker: () => app.worker,
    config: (centre) => ({ ...currentConfig(8000), mode: 'fixed', freq_hz: centre, context: null, tnc: false, anchor_unix_s: 0 }),
    tone: () => toneSettings(),
    audioCtx: () => app.ctx,
    tuningHz: () => Number(storedFreq()),
    monitorCommand: (c) => monitorCommand(c),
    monitorOn: () => monitorOn(),
  });
  initReplay();
  document.addEventListener('keydown', onKeydown);
  for (const type of ['visibilitychange', 'pointerdown', 'keydown']) document.addEventListener(type, watchSound); // (a phone may want a touch before the sound goes on)
  // which button the mouse focused (T57.1, D3): its Space belongs to the file, not to the button; a button the keyboard went to keeps its Space
  document.addEventListener('pointerdown', (e) => (app.pointerFocus = e.target instanceof Element ? e.target.closest('button') : null), true);
  document.addEventListener('focusin', (e) => {
    if (e.target !== app.pointerFocus) app.pointerFocus = null;
  });
  $('compact-btn').addEventListener('click', toggleCompact);
  $('cb-back').addEventListener('click', () => exitCompact());
  renderShortcuts();
  renderRangeValues();
  if (navigator.mediaDevices && navigator.mediaDevices.addEventListener) {
    navigator.mediaDevices.addEventListener('devicechange', refreshDevices);
    navigator.mediaDevices.addEventListener('devicechange', () => void refreshListenDevices());
  }

  if (typeof WebAssembly !== 'undefined' && typeof Worker !== 'undefined') {
    ensureWorker().catch((err) => {
      app.loadFailed = true;
      renderButtons();
      renderStatus();
      showError(t('err_load', err.message));
    });
  }
  refreshDevices();
  renderDecoder();
  requestAnimationFrame(renderMeter);
}

// ---------- offline use (service worker) and installation ----------

function showUpdate(worker) {
  $('update-banner').hidden = false;
  $('update-btn').onclick = () => {
    // another tab asked for it already: the files are the new ones, and the browser will tell of no change any more
    if (worker.state !== 'installed') {
      location.reload();
      return;
    }
    // the new worker takes over, then the page reloads with the new files
    navigator.serviceWorker.addEventListener('controllerchange', () => location.reload(), { once: true });
    worker.postMessage('skipWaiting');
  };
}

const OFFLINE_ASK_MS = 30000; // something is not stored yet: asked again after this

/** Asks the service worker whether everything for the work offline is stored (it fetches what is missing); only then the page says so (T67.39). */
async function askOffline() {
  if (!app.registration || app.offlineReady) return;
  const { active } = await navigator.serviceWorker.ready;
  const { port1, port2 } = new MessageChannel();
  port1.onmessage = (e) => {
    port1.close();
    clearTimeout(app.offlineAsk);
    if (e.data === true) app.offlineReady = true; // (an earlier question may be answered later: what is stored stays stored)
    else if (!app.offlineReady) app.offlineAsk = setTimeout(askOffline, OFFLINE_ASK_MS);
    renderStatus();
  };
  active.postMessage('offline', [port2]);
}

async function registerServiceWorker() {
  if (!('serviceWorker' in navigator) || new URLSearchParams(location.search).has('nosw')) return;
  try {
    const reg = await navigator.serviceWorker.register('sw.js');
    app.registration = reg;
    const watch = (worker) => {
      worker.addEventListener('statechange', () => {
        if (worker.state !== 'installed') return;
        if (navigator.serviceWorker.controller) showUpdate(worker);
        else void askOffline();
      });
    };
    reg.addEventListener('updatefound', () => reg.installing && watch(reg.installing));
    if (reg.waiting && navigator.serviceWorker.controller) showUpdate(reg.waiting);
    if (reg.active && !reg.waiting) void askOffline();
  } catch {
    /* no service worker (blocked, or the build has no dist/build-id.js): the page works online */
  }
}

// the files of the context that a decoding without the network did not get are asked for again (T67.39)
window.addEventListener('online', () => {
  app.contextWait = 0;
  retryContext();
  void askOffline();
});

let installEvent = null;
window.addEventListener('beforeinstallprompt', (e) => {
  e.preventDefault();
  installEvent = e;
  $('install-btn').hidden = false;
});
window.addEventListener('appinstalled', () => {
  installEvent = null;
  $('install-btn').hidden = true;
});

await prepareLanguage();
init();
initUsage();
$('install-btn').addEventListener('click', async () => {
  if (!installEvent) return;
  installEvent.prompt();
  await installEvent.userChoice;
  installEvent = null;
  $('install-btn').hidden = true;
});
registerServiceWorker();
