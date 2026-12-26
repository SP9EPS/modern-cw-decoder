// The text of the Learn area (M49, T49.3): the snapshot the decoder's worker sends (`WebSession.take_learn`, the reveal logic of
// `cw_lang::reveal`, the same code the program runs) drawn as one row per transmission: the raw text of the decoder.
// Letters the learner has not had time to copy are dots; the revealed ones have the usual marks of uncertainty (grey, italic, `?`).
// The mask is a look of the screen: the transcript (copy, file, TNC) keeps the full text and no hidden letter is in this document.
import { UNCERTAIN_BELOW, UNREADABLE_BELOW } from './transcript.js';

/** What a hidden letter is drawn as (the program's `learn_ui::MASK`). */
export const MASK = '•';

/**
 * The explanation of `term` in the glossary text of a language (lines `TERM|text`, `cw_lang::glossary::describe`), or null.
 */
export function glossaryText(table, term) {
  for (const line of String(table).split('\n')) {
    const i = line.indexOf('|');
    if (i > 0 && line.slice(0, i).trim() === term) return line.slice(i + 1).trim() || null;
  }
  return null;
}

/**
 * The runs of one row: `[{text, cls, term?}]` with the class `m` for dots, `q` for a `?`, `u` for a doubtful letter; spaces stay spaces. `terms` are the
 * words with an explanation (`[{from, to, term}]`, item indices; the session names only revealed words): a run of such a word has `term`, a word that has a
 * letter drawn as `?` has none. Pure, so a test can check it without a document.
 */
export function rowRuns(items, uncertainBelow = UNCERTAIN_BELOW, unreadableBelow = UNREADABLE_BELOW, terms = []) {
  const runs = [];
  const termAt = new Map();
  for (const tm of terms || []) {
    const drawnAsQ = items.slice(tm.from, tm.to).some((it) => it.revealed && it.text !== ' ' && unreadableBelow > 0 && it.confidence < unreadableBelow);
    if (!drawnAsQ) for (let k = tm.from; k < tm.to; k++) termAt.set(k, tm);
  }
  let lastTerm = null;
  for (const [idx, it] of items.entries()) {
    const tm = termAt.get(idx) || null;
    let text = it.text;
    let cls = '';
    if (!it.revealed) {
      if (text !== ' ') {
        text = MASK;
        cls = 'm';
      }
    } else if (text !== ' ') {
      if (unreadableBelow > 0 && it.confidence < unreadableBelow) {
        text = '?';
        cls = 'q';
      } else if (it.confidence < uncertainBelow) {
        cls = 'u';
      }
    }
    const last = runs[runs.length - 1];
    if (last && last.cls === cls && tm === lastTerm) last.text += text;
    else runs.push(tm ? { text, cls, term: tm.term } : { text, cls });
    lastTerm = tm;
  }
  return runs;
}

/**
 * The line under a callsign (T49.13, the program's `learn_ui::origin_text`): `SP9ABC: Poland · CQ zone 15 · prefix SP9 + suffix ABC`, or for the hint
 * (`o.hint`: the letters are still hidden, the country only) `Country: Poland`. `o` is an origin of the session's snapshot.
 */
export function originText(o, t) {
  if (o.hint) return t('learn_origin_hint_line', o.country);
  return t('learn_origin_line', o.call, o.country, String(o.cq_zone), o.prefix, o.suffix);
}

/** A `bad` mark covers this many seconds before it (`cw_engine::eventlog::MARK_BAD_SPAN_S`). */
export const MARK_BAD_SPAN_S = 15;

/**
 * Which rows a mark covers (T59.5; the program's `learn_ui::rows_marked`): a row lasts from its first letter to the first letter of the next
 * one (the last one to the end of the time), a mark covers the 15 s before it. `starts` are the `t_start` of the rows, `marks` stream times.
 */
export function rowsMarked(starts, marks) {
  return starts.map((t0, i) => {
    const end = i + 1 < starts.length ? starts[i + 1] : Infinity;
    return marks.some((m) => end >= m - MARK_BAD_SPAN_S && t0 <= m);
  });
}

/** The rows of the area in `root` (`#learn-rows`); `t` translates a key of strings.js. */
export class LearnView {
  constructor(root, t) {
    this.root = root;
    this.t = t;
    this.snap = null;
    this.tip = null; // the explanation that is shown (an element), see `showGloss`
    this.tipKey = null; // the key (`data-gl`) of the word whose explanation is shown
    this.marksOf = () => []; // the stream times of the operator's marks of the session (the page sets it; T59.5)
    this.hidden = false; // the text of a loop is hidden (T49.11): the area says so instead of the rows
    this.uncertainBelow = UNCERTAIN_BELOW;
    this.unreadableBelow = UNREADABLE_BELOW;
    // T56.1: the field follows the newest row while the learner has not scrolled up; a change of the height of the field (a line under it
    // appears, a panel opens, the window changes) keeps it at the end instead of leaving the newest row under the lower edge
    this.following = true;
    this.at = 0; // where the last scroll left the field
    root.addEventListener('scroll', () => {
      // only a move up is the learner's: a line that comes under the field takes its height before the event of our own scroll to the end is here
      const top = root.scrollTop;
      if (root.scrollHeight - top - root.clientHeight < 8) this.following = true;
      else if (top < this.at - 1) this.following = false;
      else if (top <= this.at) return; // a slow move up, a pixel at a time: the steps add up
      this.at = top;
    });
    if (typeof ResizeObserver !== 'undefined') new ResizeObserver(() => this.stickToEnd()).observe(root);
  }

  /** `End` (T61.3): scrolls the field to the newest row and follows it again (the key used to scroll the transcript, which is hidden here). */
  scrollToEnd() {
    this.following = true;
    this.stickToEnd();
  }

  /** Scrolls to the newest row unless the learner scrolled up (T56.1). */
  stickToEnd() {
    if (!this.following) return;
    this.root.scrollTop = this.root.scrollHeight;
    this.at = this.root.scrollTop;
  }

  /** The newest snapshot of the decoder (`{channel, rows}`) or null to forget it. */
  setSnapshot(snap) {
    this.snap = snap;
    this.render();
  }

  /** Hides the rows (the text of a loop, until "Show all") or shows them again. */
  setHidden(on) {
    if (this.hidden === on) return;
    this.hidden = on;
    this.render();
  }

  /** A word with an explanation (T49.7): the pointer or the keyboard focus shows it; a screen reader reads it as the label of the word. */
  makeTerm(span, term, gloss) {
    span.classList.add('gl');
    span.tabIndex = 0;
    span.setAttribute('aria-label', `${span.textContent}: ${gloss}`);
    span.dataset.tip = `${term}: ${gloss}`;
    const show = () => this.showGloss(span, span.dataset.tip);
    span.addEventListener('mouseenter', show);
    span.addEventListener('focus', show);
    span.addEventListener('mouseleave', () => this.hideGloss());
    span.addEventListener('blur', () => this.hideGloss());
    span.addEventListener('keydown', (e) => {
      if (e.key === 'Escape') this.hideGloss();
    });
  }

  /** Shows the explanation under `anchor`. */
  showGloss(anchor, text) {
    this.hideGloss();
    this.tipKey = anchor.dataset.gl || null; // the word keeps its explanation when the rows are drawn again (T49.19)
    const tip = document.createElement('div');
    tip.className = 'learn-gloss';
    tip.setAttribute('role', 'tooltip');
    tip.textContent = text;
    document.body.append(tip);
    const r = anchor.getBoundingClientRect();
    const w = tip.offsetWidth;
    tip.style.left = `${Math.max(4, Math.min(r.left, window.innerWidth - w - 4))}px`;
    tip.style.top = `${Math.min(r.bottom + 4, window.innerHeight - tip.offsetHeight - 4)}px`;
    this.tip = tip;
  }

  hideGloss() {
    if (this.tip) this.tip.remove();
    this.tip = null;
    this.tipKey = null;
  }

  /** Draws the snapshot again (a new language, new marks). */
  render() {
    const root = this.root;
    // the word whose explanation is shown, or that has the keyboard focus: the same word gets it back after the drawing (T49.19; before, a new
    // letter anywhere in the rows took the explanation away while the learner read it)
    const active = document.activeElement;
    const focusKey = active && root.contains(active) && active.dataset && active.dataset.gl ? active.dataset.gl : null;
    const tipKey = this.tipKey;
    this.hideGloss();
    const top = root.scrollTop;
    root.replaceChildren();
    root.dataset.placeholder = this.t('text_empty');
    if (this.snap && this.hidden && this.snap.rows.length > 0) {
      const note = document.createElement('div');
      note.className = 'learn-row learn-hidden';
      note.textContent = this.t('learn_loop_hidden');
      root.append(note);
    } else if (this.snap) {
      const marked = rowsMarked(this.snap.rows.map((r) => r.t_start), this.marksOf());
      for (const [index, row] of this.snap.rows.entries()) {
        const el = document.createElement('div');
        el.className = 'learn-row';
        const txt = document.createElement('span');
        txt.className = 'learn-txt';
        let nth = 0;
        for (const run of rowRuns(row.raw, this.uncertainBelow, this.unreadableBelow, row.terms)) {
          const span = document.createElement('span');
          span.textContent = run.text;
          if (run.cls) span.className = run.cls;
          const gloss = run.term ? glossaryText(this.t('glossary'), run.term) : null;
          if (gloss) {
            // the word is known again after a drawing by its row (the time of its first letter), its place among the words and itself
            span.dataset.gl = `${row.t_start}:${nth++}:${run.term}`;
            this.makeTerm(span, run.term, gloss);
          }
          txt.append(span);
        }
        el.append(txt);
        if (marked[index]) {
          const line = document.createElement('div');
          line.className = 'learn-mark';
          line.textContent = `\u270e ${this.t('mark_margin_tip')}`;
          el.append(line);
        }
        if (row.repeat >= 2) {
          const line = document.createElement('div');
          line.className = 'learn-repeat';
          line.textContent = this.t(row.held ? 'learn_repeat_held_line' : 'learn_repeat_line', String(row.repeat));
          el.append(line);
        }
        for (const o of row.origins || []) {
          const line = document.createElement('div');
          line.className = 'learn-origin';
          line.textContent = originText(o, this.t);
          el.append(line);
        }
        root.append(el);
      }
    }
    if (this.following) this.stickToEnd();
    else root.scrollTop = top; // the learner scrolled up: the drawing keeps the place
    const again = (key) => (key ? [...root.querySelectorAll('[data-gl]')].find((s) => s.dataset.gl === key) : null);
    const focused = again(focusKey);
    if (focused) focused.focus({ preventScroll: true });
    else {
      const hovered = again(tipKey);
      if (hovered && hovered.matches(':hover')) this.showGloss(hovered, hovered.dataset.tip);
    }
  }
}

/**
 * The quiz after an exchange (T49.12): the question about the callsign the station sent, as a small panel over the rows. The question comes from
 * the session (`WebSession.take_quiz`, `cw_lang::quiz`, the program runs the same code): `{options:[...], answer:null|i, correct:null|i}`; `correct`
 * is there only after the answer. A choice is a button (the keys 1 to 4 do the same); after the answer the verdict is in words (not only in a colour)
 * with the chosen and the right callsign. Nothing is stored. `onAnswer(i)` and `onClose()` are the page's calls to the session.
 */
export class QuizView {
  constructor(root, t, onAnswer, onClose) {
    this.root = root;
    this.t = t;
    this.onAnswer = onAnswer;
    this.onClose = onClose;
    this.data = null;
    this.suspended = false; // the sound is not the live one (a replay, a pause, a loop): the question waits, as in the program
    root.querySelector('#learn-quiz-close').addEventListener('click', () => this.onClose());
  }

  /** The question the session sent (`null`: none). */
  setData(data) {
    this.data = data && Array.isArray(data.options) ? data : null;
    this.render();
  }

  /** Hides the panel while the sound is a replay, a pause or a loop (the question stays and comes back with the live sound). */
  setSuspended(on) {
    if (this.suspended === on) return;
    this.suspended = on;
    this.render();
  }

  /** Whether a question is on the screen. */
  visible() {
    return !!this.data && !this.suspended;
  }

  /** Whether the question is still open for an answer (the keys 1 to 4 are taken only then). */
  open() {
    return this.visible() && this.data.answer === null;
  }

  /** Draws the question, the verdict and the right callsign. */
  render() {
    const root = this.root;
    root.hidden = !this.visible();
    const box = root.querySelector('#learn-quiz-options');
    box.replaceChildren();
    const result = root.querySelector('#learn-quiz-result');
    result.textContent = '';
    if (!this.data) return;
    const d = this.data;
    const answered = d.answer !== null && d.answer !== undefined;
    d.options.forEach((call, i) => {
      const b = document.createElement('button');
      b.type = 'button';
      b.className = 'learn-quiz-opt';
      b.dataset.index = String(i);
      const key = document.createElement('kbd');
      key.textContent = String(i + 1);
      const text = document.createElement('span');
      text.textContent = call;
      b.append(key, ' ', text);
      b.disabled = answered;
      b.setAttribute('aria-pressed', String(answered && (d.answer === i || d.correct === i)));
      if (answered && d.correct === i) b.classList.add('right');
      if (answered && d.answer === i && d.correct !== i) b.classList.add('chosen'); // the wrong choice is marked too (T56.3)
      b.addEventListener('click', () => this.onAnswer(i));
      box.append(b);
    });
    if (answered && d.correct !== null && d.correct !== undefined) {
      // the verdict names the chosen and the right callsign (T56.3)
      result.textContent = d.answer === d.correct ? this.t('quiz_right') : `${this.t('quiz_chosen', d.options[d.answer])} ${this.t('quiz_wrong', d.options[d.correct])}`;
    }
  }
}

/** A window lower than this (CSS px of the window; the program: points) drops the title of the first row, so that the buttons of the panels fit it (T51.9; the measurement is in `docs/QUESTIONS.md`, 2026-12-15). */
export const LEARN_LOW_H = 720;

/**
 * The least height of the field of the rows, CSS px (the program's `learn_ui::MIN_ROWS_H`, `MIN_ROWS_H_LOW` and `LOW_H`): 120, and 64 in a window lower
 * than 640 px (T56.1 with a question of the quiz; T57.1 D2 always, so that the status bar is not covered with a playing file; the CSS `@media (max-height: 639.98px)` of `.learn-rows`).
 */
export function minRowsPx(windowH) {
  return windowH < 640 ? 64 : 120;
}

/** The mark of the button of a panel of the Learn area and the key of its tooltip: `▸` while the panel is folded (a click opens it), `▾` while it is open (`learn_ui::panel_mark`). */
export function panelMark(open) {
  return open ? ['▾', 'learn_panel_hide'] : ['▸', 'learn_panel_show'];
}
