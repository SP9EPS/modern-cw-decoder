// The page that the program writes for a film (FUNC5.5): one HTML file with the window of "Replay of the DX" (replay-ui.js) and one film in it.
// tools/web/film-file.mjs puts this file, film.js, film-save.js and replay-ui.js into the template of the program. It opens from the disk, asks
// the network for nothing, and takes the film (the callsigns and the letters come from the air) as data only.
import { ReplayUi } from './replay-ui.js';

const $ = (id) => document.getElementById(id);
const { film, texts } = Object.fromEntries(['film', 'texts'].map((id) => [id, JSON.parse($(id).textContent)]));
const bytes = (base64) => Uint8Array.from(atob(base64), (c) => c.charCodeAt(0));
const lang = Object.hasOwn(texts, film.lang) ? film.lang : 'en';

const t = (key, ...args) => args.reduce((s, a) => s.replace('{}', () => String(a)), texts[lang][key] ?? key);
document.documentElement.lang = lang;
document.title = `${film.me} – ${film.dx || 'DX'} · ${t('replay_title')}`;
document.querySelectorAll('[data-i18n]').forEach((el) => { el.textContent = t(el.dataset.i18n); });
document.querySelectorAll('[data-i18n-aria]').forEach((el) => el.setAttribute('aria-label', t(el.dataset.i18nAria)));

const ui = new ReplayUi({
  $,
  t,
  alone: true,
  lang: () => lang,
  texts: async (l) => texts[l],
  font: () => (film.font ? bytes(film.font).buffer : null),
  myCall: () => film.me,
  download: (blob, name) => {
    const url = URL.createObjectURL(blob);
    Object.assign(document.createElement('a'), { href: url, download: name }).click();
    setTimeout(() => URL.revokeObjectURL(url), 60000);
  },
});
ui.bind();
const sound = bytes(film.sound);
await ui.show({ ...film, sound: new Int16Array(sound.buffer), session: 0, id: 1, clock: '' }); // `partial`: the contact was still going on
window.filmPage = ui; // read by the tests
