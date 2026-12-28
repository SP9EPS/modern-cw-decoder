// A change of the language leaves nothing of the earlier one on the page (the program draws every text in the language of now): a page that was opened
// in Polish, decoded a clip and is then set to another language has the same texts as a page opened in that language, in the parts that are hidden too
// (the Settings), with the tooltips and the labels for a screen reader, and its visible elements stand at the same places. It is looked at both ways:
// the page opened in the other language is set to Polish. Every area is in another language. The tests that go through all languages on one page
// (page.setLang of the harness: test-m66-langs, test-phone, test-multi-cards, test-loop7) rest on this.
// usage: node tools/web/test-lang-switch.mjs (after tools/web/build.sh)
import { start } from './harness.mjs';
import { STRINGS, text as say } from '../../web/strings.js';
import german from '../../web/lang/de.js';

const t = await start('lang-switch');
const { check } = t;

// the switches of an area are on: more of its texts are on the page
const SCENES = [
  { area: 'contest', lang: 'de', storage: { context: '1', contest: 'cqww-cw', mycall: 'SP9XYZ', watch: 'S52AB' } },
  { area: 'dx', lang: 'ja', storage: { dxcall: 'ZL7DX' } },
  { area: 'learn', lang: 'ru', storage: { learn_quiz: '1', learn_auto: '1', learn_monitor: '1', learn_origin_hint: '1' } },
  { area: 'ragchew', lang: 'fr', storage: { mycall: 'DL1ABC' } },
];

/** The rows that a clip does not give, on a channel of `hz`: the own transmission with a callsign and a zone warning, a revision, a mark. */
const moreRows = (hz) => {
  const ev = (type, o) => ({ type, channel: 7, ...o });
  const row = (t0, text) => [ev('paragraph', { t_start: t0, clock: '12:00:10' }), ...[...text].map((c, i) => ev('char', { time_s: t0 + i * 0.1, text: c, conf: 1, alt: null, alt_prob: 0 }))];
  window.__cwTest.inject([ev('opened', { freq_hz: hz, time_s: 0 }), ...row(900, 'S52AB 5NN 15'), ev('sender', { t_start: 900, label: 'S52AB', mine: true })]);
  window.__cwTest.inject([ev('words', { words: [{ channel: 7, t_start: 900, t_end: 900.45, kind: 'call', text: 'S52AB' }] })]);
  window.__cwTest.inject([ev('zone', { t_end: 901.2, warnings: [{ call: 'DL1ABC', zone: 15, allowed: [14] }] }), ...row(910, 'CQ TEST QRZ')]);
  window.__cwTest.inject([ev('revision', { t_start: 910, t_end: 911.05, raw: 'CQ TEST QRZ', ctx: 'CQ TEST QRX', alternatives: [] })]);
  window.__cw.transcript.addMark({ t: 915, clock: '12:00:30' });
};

/** A page of the scene in the language `lang`, with a clip decoded and with more rows. */
async function ready({ area, storage }, lang) {
  const page = await t.open({ width: 1366, height: 768, lang, storage: { ws: area, ...storage } });
  // the banner of an alarm goes after ten seconds: here each one stays to be looked at, however long a loaded computer takes for the clip
  await page.evaluate(() => {
    let banner = window.__cw.banner;
    Object.defineProperty(window.__cw, 'banner', { get: () => banner, set: (b) => { banner = b && { ...b, shownAt: Infinity }; } });
  });
  // the hidden region of the screen reader has decoded text alone, put together by the clock (at most every 5 s): it is not a text of the page
  await page.evaluate(() => { window.__cw.transcript.onRowDone = null; });
  await page.feed(area === 'learn' ? 'contest' : area, { config: { mode: 'fixed', freq_hz: 600 } });
  await page.evaluate(moreRows, 600);
  await page.evaluate(() => {
    window.__cw.learnView.render(); // (as the page does after a mark: a row of the Learn area that it covers says so)
    document.querySelector('#settings-tabs [data-tab="about"]').click(); // the texts of this tab are made when it is opened
    window.__cw.sideCards.render(); // the chip of a station that is no longer in the queue goes with the next drawing of the card
  });
  await page.waitForTimeout(300);
  return page;
}

/** A recording of two channels (I and Q) at 96 kHz with one carrier; its name does not tell the centre frequency. */
function iqWav(seconds) {
  const [rate, bytes] = [96000, 8];
  const wav = Buffer.alloc(44 + rate * seconds * bytes);
  wav.write('RIFF', 0);
  wav.writeUInt32LE(wav.length - 8, 4);
  wav.write('WAVEfmt ', 8);
  wav.writeUInt32LE(16, 16);
  wav.writeUInt16LE(3, 20); // 32-bit float
  wav.writeUInt16LE(2, 22);
  wav.writeUInt32LE(rate, 24);
  wav.writeUInt32LE(rate * bytes, 28);
  wav.writeUInt16LE(bytes, 32);
  wav.writeUInt16LE(32, 34);
  wav.write('data', 36);
  wav.writeUInt32LE(rate * seconds * bytes, 40);
  for (let i = 0; i < rate * seconds; i++) {
    const phase = (2 * Math.PI * 10000 * i) / rate;
    wav.writeFloatLE(0.1 * Math.cos(phase), 44 + i * bytes);
    wav.writeFloatLE(0.1 * Math.sin(phase), 48 + i * bytes);
  }
  return wav;
}

/** Every element of the page with its texts (numbers as 0: the times and the levels are those of the moment) and, when it is seen, its box. */
const read = (page) =>
  page.evaluate(() =>
    [...document.body.querySelectorAll('*')]
      .filter((e) => !['SCRIPT', 'STYLE'].includes(e.tagName))
      .map((e) => {
        const own = [...e.childNodes].filter((n) => n.nodeType === Node.TEXT_NODE).map((n) => n.textContent.trim()).filter(Boolean).join(' ');
        const all = [own, e.title, ...['aria-label', 'placeholder', 'aria-valuetext', 'aria-description', 'data-empty', 'data-role'].map((a) => e.getAttribute(a) || '')];
        const b = e.getBoundingClientRect();
        const id = e.closest('[id]')?.id;
        return {
          name: `${id ? `#${id} ` : ''}${e.tagName.toLowerCase()}${typeof e.className === 'string' && e.className ? `.${e.className.trim().split(/\s+/)[0]}` : ''}`,
          text: all.join(' ¦ ').replace(/\d+/g, '0'),
          raw: own,
          box: b.width && b.height && e.checkVisibility({ visibilityProperty: true }) ? [b.left, b.top, b.width, b.height] : null,
        };
      }),
  );

/** The texts of `a` that `b` does not have as many times, as lines for the report. */
function only(a, b) {
  const left = new Map();
  for (const x of b) left.set(`${x.name}: ${x.text}`, (left.get(`${x.name}: ${x.text}`) || 0) + 1);
  return a.map((x) => `${x.name}: ${x.text}`).filter((k) => {
    const n = left.get(k) || 0;
    left.set(k, n - 1);
    return n <= 0;
  }).map((k) => k.replace(/( ¦ )+/g, ' ¦ ').replace(/ ¦ $/, ''));
}

/** The visible elements that do not stand where they stand on the other page (by more than a pixel); the banner of an alarm has the time of the alarm in its line. */
const moved = (a, b) => a.flatMap((x, i) => {
  const y = b[i];
  if ((!x.box && !y?.box) || x.name.startsWith('#alert-banner') || x.name.startsWith('#alert-dismiss')) return [];
  if (x.name === y?.name && x.box && y.box && x.box.every((v, k) => Math.abs(v - y.box[k]) <= 1)) return [];
  return x.raw === y?.raw ? [`${x.name} ${x.box?.map(Math.round)} / ${y?.box?.map(Math.round)}`] : []; // (another number in the text: another width)
});

try {
  await t.each(SCENES, async (scene, check) => {
    const [a, b] = [await ready(scene, 'pl'), await ready(scene, scene.lang)];
    const opened = { pl: await read(a), [scene.lang]: await read(b) };
    await a.setLang(scene.lang);
    await b.setLang('pl');
    await a.waitForTimeout(700); // the texts of the radio and of the spots are drawn twice a second
    const switched = { [scene.lang]: await read(a), pl: await read(b) };
    for (const [from, to] of [['pl', scene.lang], [scene.lang, 'pl']]) {
      const [stale, missing] = [only(switched[to], opened[to]), only(opened[to], switched[to])];
      check(`${scene.area}: ${from} -> ${to}: every text of the page is as on a page opened in the language (${opened[to].length} elements)`, stale.length === 0 && missing.length === 0 && opened[to].length > 1000,
        `after the change: ${stale.slice(0, 8).join(' | ')} -- opened: ${missing.slice(0, 8).join(' | ')}`);
      const off = moved(switched[to], opened[to]);
      check(`${scene.area}: ${from} -> ${to}: ... and every visible element stands where it stands there`, off.length === 0, off.slice(0, 8).join(' | '));
    }
    if (scene.area === 'contest') {
      // the labels of the stations on the waterfall are drawn on its canvas: the role of a station of the exchange card stands before its callsign
      const call = await a.evaluate(() => {
        window.__cw.state = 'running';
        window.__cwTest.channelsJson(JSON.stringify([{ channel: 9, freq_hz: 700, wpm: 24, closed: false }]));
        const { call } = window.__cw.sideCards.lastShown.caller;
        window.__cw.channelCalls.set(9, call); // the station that answers in the clip, on a channel that the Radar has no row for
        document.getElementById('wf-labels').dispatchEvent(new Event('change')); // the labels are made again
        return call;
      });
      const labels = () => a.evaluate(() => window.__cw.wf.markers.map((m) => m.label).join());
      const before = await labels();
      await a.setLang('pl');
      const after = await labels();
      check('contest: de -> pl: the role in the label of a station on the waterfall follows', !!call && before === `${german.role_caller} ${call}` && after === `${STRINGS.pl.role_caller} ${call}`, `${before} -> ${after}`);
    }
    check(`${scene.area}: the two languages differ (the comparison has something to compare)`, only(opened.pl, opened[scene.lang]).length > 200);
    check(`${scene.area}: no page errors`, a.errors.length === 0 && b.errors.length === 0, [...a.errors, ...b.errors].join(' | '));
    await a.context().close();
    await b.context().close();
  });

  // what the scenes do not have: the text that Clear took away, the card of an area that is not seen, a warning that stays, the buttons of an error, the
  // notes of the fields, the magic selection, the window of the compact bar
  const p = await t.open({ width: 1366, height: 768, lang: 'pl', storage: { mycall: 'SP9XYZ', ws: 'contest' } });
  await p.evaluate(moreRows, 7028350); // (over an IQ file a row has its radio frequency, with the decimal mark of the language)
  await p.evaluate(() => {
    // (a stand-in for the Picture-in-Picture window, made from a frame: the same document API)
    Object.defineProperty(window, 'documentPictureInPicture', { configurable: true, value: {
      requestWindow: async () => document.body.appendChild(Object.assign(document.createElement('iframe'), { id: 'pip' })).contentWindow,
    } });
    const area = (call) => ({ call, to: null, report: '5NN', field: '15', field_display: '15', times: 1, alts: [], zone_ok: null, zone_note: null });
    window.__cw.sideCards.update({ workspace: 'contest', calls: [], dx: null, notes: null, exchange: { caption: 'zone', ...area('S52AB'), sender: true, run: area('DL1ABC'), caller: area('S52AB'), previous: [] } });
    document.getElementById('ws-dx-btn').click();
    window.__cwTest.workerMessage({ type: 'journalfull', size: 60 * 1048576 });
    window.__cwTest.inject([{ type: 'error', message: 'X1' }]);
    window.__cwTest.magnify().toggle();
    document.getElementById('sdr-dial').value = '7028,350';
    const forget = document.getElementById('tnc-forget-btn');
    forget.disabled = false;
    forget.click();
    for (const [id, value] of [['stations-max-wpm', '999'], ['watch-input', '12']]) {
      document.getElementById(id).value = value;
      document.getElementById(id).dispatchEvent(new Event('change', { bubbles: true }));
    }
  });
  await p.waitForFunction(() => document.getElementById('watch-error').textContent && document.getElementById('tnc-forget-result').textContent, null, { timeout: 15000 });
  await p.evaluate(() => document.getElementById('compact-btn').click());
  await p.waitForFunction(() => window.__cwTest.compact().mode === 'pip');
  const seen = () => p.evaluate(() => {
    const small = document.getElementById('pip').contentDocument;
    const row = document.querySelector('#decoded-text .row .sender.mine')?.closest('.row');
    const text = (id) => document.getElementById(id).textContent;
    return {
      frequency: row?.querySelector('.chan').textContent,
      me: row?.querySelector('.sender').textContent,
      call: row?.querySelector('[data-call]')?.title,
      zone: row?.querySelector('.zone-mark')?.title,
      revised: document.querySelector('#decoded-text .rev[title]')?.title,
      mark: document.querySelector('#decoded-text .mark-line')?.textContent,
      card: document.querySelector('#exchange-fields .area-cap').textContent,
      warning: text('warning-banner'),
      close: document.querySelector('#error-banner .banner-close').textContent,
      field: text('stations-note'),
      watch: text('watch-error'),
      ports: text('tnc-forget-result'),
      selection: text('mg-sel'),
      dial: document.getElementById('sdr-dial').value,
      keyboard: small.getElementById('cb-kbd').textContent,
      back: small.getElementById('cb-back').title,
      lang: small.documentElement.lang,
    };
  });
  const wanted = (lang) => ({
    frequency: lang === 'pl' ? '7028,350 kHz' : '7028.350 kHz', me: say(lang, 'sender_me'), call: say(lang, 'call_tip'), zone: say(lang, 'zone_mismatch', 15, 'DL1ABC', 14),
    revised: `${say(lang, 'revised_fragment')}: Z`, mark: say(lang, 'mark_line', '12:00:30'), card: say(lang, 'area_run'), warning: say(lang, 'journal_full', '60'), close: say(lang, 'close_error_btn'),
    field: say(lang, 'field_note', 5, 60, 60), watch: say(lang, 'watch_invalid', '12'), ports: say(lang, 'tnc_forget_none'), selection: say(lang, 'mg_no_monitor_page'), dial: lang === 'pl' ? '7028,350' : '7028.350',
    keyboard: say(lang, 'bar_keyboard'), back: say(lang, 'compact_back_tip'), lang,
  });
  const wrong = (got, lang) => Object.entries(wanted(lang)).filter(([k, v]) => got[k] !== v).map(([k, v]) => `${k}: "${got[k]}", not "${v}"`);
  const before = wrong(await seen(), 'pl');
  await p.evaluate(() => document.getElementById('clear-btn').click());
  await p.setLang('en');
  await p.evaluate(() => document.getElementById('undo-clear-btn').click());
  const after = wrong(await seen(), 'en');
  check('pl -> en: a text that comes back with "Undo", the card of a hidden area, a warning, the buttons and notes, the small window', before.length === 0 && after.length === 0, `pl: ${before.join(' | ')} -- en: ${after.join(' | ')}`);
  check('... and no page errors', p.errors.length === 0, p.errors.join(' | '));
  await p.context().close();

  // a window with no room for the level text: a change of the language there measures the place of that text all the same, so it is right when the window grows
  const slot = (page) => page.evaluate(() => {
    const readout = document.getElementById('signal-readout');
    const text = document.getElementById('level-db');
    const was = text.textContent;
    text.textContent = '-99 dBFS';
    const needs = Math.round(text.getBoundingClientRect().width); // (the box is at least as wide as its place)
    text.textContent = was;
    return { place: readout.style.getPropertyValue('--level-text-w'), needs: `${needs}px` };
  });
  const wide = await t.open({ width: 1366, height: 768, lang: 'ja' });
  const small = await t.open({ width: 1000, height: 768, lang: 'pl' });
  const hidden = await small.evaluate(() => getComputedStyle(document.getElementById('level-db')).display);
  await small.setLang('ja');
  await small.setViewportSize({ width: 1366, height: 768 });
  await small.waitForFunction(() => getComputedStyle(document.getElementById('level-db')).display !== 'none');
  await small.waitForTimeout(300); // (the bar is fitted in the next frame)
  const [there, here] = [await slot(wide), await slot(small)];
  check('pl -> ja in a window without the level text: its place is as wide as on a page opened in ja, and the text fits in it',
    hidden === 'none' && there.place === there.needs && here.place === there.place && here.needs === there.needs, `${hidden}, opened ${JSON.stringify(there)}, changed ${JSON.stringify(here)}`);
  await wide.context().close();
  await small.context().close();

  // the picture of an IQ file says on its canvas that the centre frequency is not known: it is painted again, also when nothing plays and no pointer moves
  const iq = await t.open({
    width: 1366, height: 768, lang: 'pl',
    init: () => {
      window.__drawn = [];
      const { fillText } = CanvasRenderingContext2D.prototype;
      CanvasRenderingContext2D.prototype.fillText = function (s, ...a) {
        if (this.canvas.id === 'wide-canvas') window.__drawn.push(s);
        return fillText.call(this, s, ...a);
      };
    },
  });
  await iq.setInputFiles('#open-wav-input', { name: 'iq.wav', mimeType: 'audio/wav', buffer: iqWav(2) });
  await iq.waitForFunction(() => window.__cw.wide?.state === 'ready' && window.__drawn.length > 0, null, { timeout: 60000 });
  await iq.waitForFunction(() => new Promise((r) => { const n = window.__drawn.length; setTimeout(() => r(window.__drawn.length === n), 500); }), null, { timeout: 30000 }); // (the finer picture is done)
  const inPolish = await iq.evaluate(() => window.__drawn.splice(0));
  await iq.setLang('en');
  const inEnglish = await iq.evaluate(() => window.__drawn);
  check('pl -> en: the note in the picture of an IQ file without a centre frequency', inPolish.includes(STRINGS.pl.wide_center_unknown) && inEnglish.includes(STRINGS.en.wide_center_unknown) && !inEnglish.includes(STRINGS.pl.wide_center_unknown),
    `${inPolish.slice(-3).join(' | ')} -> ${inEnglish.slice(-3).join(' | ') || 'not painted again'}`);
  await iq.context().close();
} catch (e) {
  t.check('the test ran to the end', false, String(e.stack || e));
}
await t.finish();
