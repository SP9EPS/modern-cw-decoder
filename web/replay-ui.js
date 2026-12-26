// "Replay of the DX" on the page (FUNC5.4): the window with the film of a contact, the list of the last ones, the two callsigns that may be put
// right, and the file. What is in a film comes from the decoder worker (`cw_lang::replay`), film.js draws it and film-save.js records it. The page
// gets what this file needs from `d` (see app.js), so it has no globals of the page. Nothing here goes to the network.
import { drawFilm, FILM_FPS, FILM_H, FILM_TEXTS, FILM_W, filmSound, openFilm } from './film.js';
import { filmFormat, recordFilm } from './film-save.js';

/** The films kept in memory; the oldest goes. */
export const FILMS_MAX = 10;
/** The rate of the sound of a film (`cw_web::replay::RATE`). */
export const FILM_RATE = 8000;

/** Whether a film (`{session, script}`) holds the stream time `t` of the session `session`. */
export function holds(film, session, t) {
  const p = film.script.pieces;
  return film.session === session && t >= p[0][0] - 1 && t <= p[p.length - 1][1] + 1;
}

/** A callsign as typed: capitals, digits and strokes, at most 14. */
export function cleanCall(text) {
  return String(text).toUpperCase().replace(/[^A-Z0-9/]/g, '').slice(0, 14);
}

/** The name of the file: `cw-SP9QSO-VK0QRV-20261223-1742.mp4`; a film without a date has none in its name. */
export function fileName(me, dx, when, ext) {
  const part = (s) => s.replace(/[^A-Za-z0-9]+/g, '-').replace(/^-|-$/g, '');
  const date = when ? when.replace(/ UTC$/, '').replace(/[-:]/g, '').replace(' ', '-') : '';
  return `${['cw', part(me), part(dx || 'DX'), date].filter(Boolean).join('-')}.${ext}`;
}

export class ReplayUi {
  /**
   * @param d `{ $, t, lang, texts, myCall, download, ask, opened, closed, changed }`: the element getter, the translator, the language of the page,
   * `texts(lang)` the strings of a language, the operator's callsign, `download(blob, name)`, `ask()` the film of the contact going on (a promise of a film
   * or null), what the page does when the window opens and closes and when the list of films changes.
   * The page of a single film (film-page.js) gives `alone: true` (the window cannot be closed) and `font()`, the bytes of the font of the film or null.
   */
  constructor(d) {
    this.d = d;
    this.films = []; // the newest first
    this.film = null; // the one in the window
    this.live = null; // the film so far of a contact that is going on, while the window is open
    this.wanted = null; // {alarm} while the window has no film: one that comes is shown
    this.opened = null; // it as `openFilm` made it
    this.playing = null; // {source, ctx, from, handle}
    this.recording = null; // the AbortController of the recording
    this.saved = null; // {file} of the last recording of this film as it is
    this.note = null; // the text under the buttons, a function so that it follows the language
    this.turn = 0; // counts what the window was asked for: an answer that comes late is dropped
    this.next = 1;
  }

  get open() {
    return !this.d.$('replay-dialog').hidden;
  }

  bind() {
    const { $ } = this.d;
    $('replay-close').addEventListener('click', () => this.close());
    $('replay-dialog').addEventListener('click', (e) => {
      // not while a film is recorded: a click beside the window would throw it away
      if (e.target === $('replay-dialog') && !this.recording) this.close();
    });
    $('replay-list').addEventListener('change', () => {
      const film = this.rows().find((f) => String(f.id) === $('replay-list').value);
      if (film) void this.show(film);
    });
    for (const id of ['replay-me', 'replay-dx']) {
      $(id).addEventListener('input', () => {
        const el = $(id);
        const at = el.selectionStart;
        const clean = cleanCall(el.value);
        if (clean !== el.value) {
          el.value = clean;
          el.setSelectionRange(at, at);
        }
        if (!this.film) return;
        this.film[id === 'replay-me' ? 'me' : 'dx'] = clean;
        void this.prepare();
      });
    }
    $('replay-english').addEventListener('change', () => void this.prepare());
    $('replay-play').addEventListener('click', () => (this.playing ? this.endPlay() : void this.play()));
    $('replay-save').addEventListener('click', () => (this.recording ? this.recording.abort() : void this.save()));
    $('replay-share').addEventListener('click', () => {
      // the system asks where to; putting its window away is no error
      if (this.saved) navigator.share({ files: [this.saved.file] }).catch(() => {});
    });
  }

  /** A film of a contact that is over. `film`: `{session, script, cuts, dx, sound, me, band, when, clock}`. */
  add(film) {
    film.id = this.next++;
    this.films.unshift(film);
    this.films.length = Math.min(this.films.length, FILMS_MAX);
    // the contact in the window has ended: the whole film takes the place of the one so far, with the callsigns as they were put right
    const now = this.film;
    if (this.open && now?.live && holds(film, now.session, now.script.answer_s)) {
      now.whole = film;
      if (!this.playing && !this.recording) this.takeWhole();
    } else if (this.open && !now && this.wanted && (!this.wanted.alarm || holds(film, this.wanted.alarm.session, this.wanted.alarm.t))) {
      void this.show(film);
    }
    if (this.live && holds(film, this.live.session, this.live.script.answer_s)) this.live = null;
    this.render();
    this.d.changed();
  }

  /** Shows the whole film of the contact that ended while its film so far was in the window. */
  takeWhole() {
    const now = this.film;
    if (!now?.whole) return;
    if (now.me !== now.asked.me) now.whole.me = now.me;
    if (now.dx !== now.asked.dx) now.whole.dx = now.dx;
    void this.show(now.whole);
  }

  /** Opens the window: with the film of an alarm (`{session, t}`), without one with the newest film. */
  async openFor(alarm = null) {
    const turn = ++this.turn;
    this.d.opened();
    this.d.$('replay-dialog').hidden = false;
    this.film = null;
    this.live = null;
    this.wanted = { alarm };
    this.opened = null;
    this.note = null;
    this.render();
    this.d.$('replay-close').focus();
    const kept = () => (alarm ? this.films.find((f) => holds(f, alarm.session, alarm.t)) : this.films[0]);
    let film = kept();
    if (!film) {
      const now = await this.d.ask();
      if (turn !== this.turn || !this.open) return;
      film = kept() ?? (now && (!alarm || holds(now, alarm.session, alarm.t)) ? Object.assign(now, { live: true, id: 0, asked: { me: now.me, dx: now.dx } }) : undefined);
    }
    if (film) {
      if (film.live) this.live = film;
      await this.show(film);
      if (this.film === film) this.d.$('replay-play').focus();
    } else {
      this.note = () => this.d.t('replay_none');
      this.render();
    }
  }

  close() {
    if (!this.open || this.d.alone) return;
    this.turn++;
    this.stop();
    this.recording?.abort();
    this.d.$('replay-dialog').hidden = true;
    this.film = null;
    this.live = null;
    this.opened = null;
    this.saved = null;
    this.d.closed();
  }

  async show(film) {
    if (this.recording) return;
    this.stop();
    this.film = film;
    this.note = null;
    this.d.$('replay-me').value = film.me;
    this.d.$('replay-dx').value = film.dx;
    await this.prepare();
  }

  /** Makes the film of the window anew: another one, another callsign or another language. */
  async prepare() {
    const film = this.film;
    if (!film || this.recording) return;
    this.stop();
    this.saved = null;
    this.note = null;
    const turn = ++this.turn;
    const lang = this.d.$('replay-english').checked ? 'en' : this.d.lang();
    const all = await this.d.texts(lang);
    const texts = Object.fromEntries(FILM_TEXTS.map((k) => [k, all[k]]));
    await filmFont(lang, texts, this.d.font);
    if (turn !== this.turn || this.film !== film) return;
    const data = { v: 1, me: film.me || this.d.myCall(), dx: film.dx, band: film.band, wpm: film.script.wpm, when: film.when, cuts: film.cuts, script: film.script };
    const canvas = (w, h) => Object.assign(document.createElement('canvas'), { width: w, height: h });
    // the picture of the sound is the slow part and the same for every language and callsign
    this.opened = openFilm(data, film.sound, FILM_RATE, texts, canvas, film.picture);
    film.picture = this.opened.picture;
    this.draw(this.poster());
    this.render();
  }

  /** The moment the still picture shows: the callsign has just been read. */
  poster() {
    return Math.min(this.opened.call.t1 + 0.9, this.opened.end - 0.05);
  }

  draw(t) {
    const canvas = this.d.$('replay-canvas');
    drawFilm(canvas.getContext('2d', { alpha: false }), this.opened, t);
  }

  async play() {
    if (!this.opened || this.playing || this.recording) return;
    const film = this.opened;
    const ctx = new AudioContext();
    const mine = { ctx, handle: 0 };
    this.playing = mine;
    this.render();
    await ctx.resume();
    if (this.playing !== mine) return;
    const sound = filmSound(this.film.sound, FILM_RATE, film.data.cuts);
    const buffer = ctx.createBuffer(1, Math.max(1, sound.length), FILM_RATE);
    buffer.copyToChannel(sound, 0);
    const source = ctx.createBufferSource();
    source.buffer = buffer;
    source.connect(ctx.destination);
    const from = ctx.currentTime + 0.1;
    source.start(from);
    // the sound is heard a little after its time on the clock
    const late = ctx.outputLatency || ctx.baseLatency || 0;
    const frame = () => {
      if (this.playing !== mine) return;
      const t = ctx.currentTime - from - late;
      if (t >= film.duration) {
        this.endPlay();
        return;
      }
      this.draw(Math.max(0, t));
      this.progress(t / film.duration);
      mine.handle = requestAnimationFrame(frame);
    };
    frame();
  }

  /** The preview came to its end or was stopped by the operator. */
  endPlay() {
    this.stop();
    this.takeWhole();
  }

  stop() {
    const p = this.playing;
    if (!p) return;
    this.playing = null;
    cancelAnimationFrame(p.handle);
    void p.ctx.close().catch(() => {});
    if (this.opened) this.draw(this.poster());
    this.progress(0);
    this.render();
  }

  progress(x) {
    this.d.$('replay-progress').value = Math.min(1, Math.max(0, x));
  }

  async save() {
    if (!this.opened || this.recording) return;
    this.stop();
    const film = this.opened;
    const { me, dx, when } = film.data;
    const stop = new AbortController();
    this.recording = stop;
    this.saved = null;
    const total = Math.ceil(film.duration);
    let second = -1;
    const progress = (t) => {
      this.progress(t / film.duration);
      if (Math.floor(t) === second) return;
      second = Math.floor(t);
      const done = second;
      this.note = () => this.d.t('replay_recording', done, total);
      this.renderNote();
    };
    progress(0);
    this.render();
    try {
      const r = await recordFilm({ canvas: this.d.$('replay-canvas'), draw: (t) => this.draw(t), samples: filmSound(this.film.sound, FILM_RATE, film.data.cuts), rate: FILM_RATE, duration: film.duration, fps: FILM_FPS, progress, signal: stop.signal });
      if (this.opened !== film) return; // the window was closed in the last moment
      const name = fileName(me, dx, when, r.ext);
      this.d.download(r.blob, name);
      this.saved = { file: new File([r.blob], name, { type: r.blob.type }) };
      this.note = () => this.d.t('replay_saved', name);
    } catch (e) {
      if (this.opened !== film) return;
      const key = { AbortError: 'replay_cancelled', Hidden: 'replay_hidden', NoFormat: 'replay_no_format' }[e.name];
      this.note = () => (key ? this.d.t(key) : this.d.t('replay_error', e.message || e.name));
    } finally {
      if (this.recording === stop) this.recording = null;
    }
    this.progress(0);
    this.draw(this.poster());
    this.render();
  }

  /** What is to know of the film before it is saved. */
  hints() {
    const { t } = this.d;
    const out = [];
    if (this.film?.live && !this.film.whole) out.push(t('replay_live'));
    if (this.film?.partial) out.push(t('replay_partial'));
    if (this.opened && filmFormat()) out.push(t('replay_takes', Math.ceil(this.opened.duration)));
    return out;
  }

  /** The films of the list: that of the contact going on first, also while another one is in the window. */
  rows() {
    const live = this.live ?? (this.film?.live ? this.film : null);
    return live ? [live, ...this.films] : this.films;
  }

  renderNote() {
    const el = this.d.$('replay-note');
    const text = this.note ? this.note() : this.hints().join(' ');
    if (el.textContent !== text) el.textContent = text;
  }

  /** The page has another language: the film's texts too. */
  languageChanged() {
    if (this.open) {
      void this.prepare();
      this.render();
    }
  }

  /** The state of the controls. */
  render() {
    const { $, t } = this.d;
    if (!this.open) return;
    const ready = this.opened !== null;
    const busy = this.recording !== null;
    const format = filmFormat();
    $('replay-canvas').hidden = !ready;
    $('replay-play').textContent = t(this.playing ? 'replay_stop' : 'replay_play');
    $('replay-play').disabled = !ready || busy;
    $('replay-save').textContent = t(busy ? 'replay_cancel' : 'replay_save');
    $('replay-save').disabled = !ready || !format;
    for (const id of ['replay-me', 'replay-dx', 'replay-english', 'replay-list']) $(id).disabled = busy || (id !== 'replay-list' && !ready);
    $('replay-english-field').hidden = this.d.lang() === 'en';
    $('replay-webm').hidden = !(format === null || format.ext === 'webm');
    $('replay-webm').textContent = t(format === null ? 'replay_no_format' : 'replay_webm');
    let share = false;
    try {
      share = this.saved !== null && Boolean(navigator.canShare?.({ files: [this.saved.file] }));
    } catch {
      share = false;
    }
    $('replay-share').hidden = !share;
    const list = $('replay-list');
    const rows = this.rows();
    $('replay-list-field').hidden = rows.length < 2 && !(rows.length === 1 && !this.film);
    const options = rows.map((f) => [String(f.id), `${f.clock}  ${f.dx || 'DX'}${f.live ? ` (${t('replay_going_on')})` : ''}`]);
    if (!this.film) options.unshift(['', '–']);
    if (options.length !== list.options.length || options.some(([v, x], i) => list.options[i].value !== v || list.options[i].text !== x)) list.replaceChildren(...options.map(([v, x]) => new Option(x, v)));
    list.value = this.film ? String(this.film.id) : '';
    this.renderNote();
  }
}

/** Loads the font of the texts of a film for a language whose letters a computer may not have. */
async function filmFont(lang, texts, bytes) {
  if (!['ja', 'zh', 'ko'].includes(lang)) return;
  if (filmFont.lang !== lang) {
    const source = bytes ? bytes() : `url("fonts/NotoSansCJK-${lang}.woff2")`;
    if (!source) return;
    const face = new FontFace('Cw film', source);
    try {
      await face.load();
    } catch {
      return; // the computer's own font, when it has one
    }
    if (filmFont.face) document.fonts.delete(filmFont.face);
    document.fonts.add(face);
    filmFont.face = face;
    filmFont.lang = lang;
  }
  await document.fonts.load('76px "Cw film"', Object.values(texts).join(''));
}
