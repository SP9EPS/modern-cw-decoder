// The fixes of the seventh review loop on the page: what the bar drops, in the program's order, so that the speed
// is in the bar at 1000 px in every language; the prompt of an empty callsign in orange, in RTTY too; the hint beside the exchange card
// opens the field of the callsign; the caption of the card pinned to the CQ station; the sign of a wrong zone in the one-line form, in the
// list and at night; the times of the alarm list; the folder icon; the field of the frequency; the rule of the contest in RTTY.
// usage: node tools/web/test-loop7.mjs (after tools/web/build.sh)
// LOOP7_SHARD=i/N (1-based) runs only the i-th of N slices of the three loops over the languages (the long part of this test); the checks that do not
// depend on a language run in every slice. Without the variable (or with 1/1) the test is whole, as before. tools/web/test-all.sh --jobs N uses the slices.
import { start } from './harness.mjs';
import { openSettings, closeSettings } from './ui.mjs';

const [SHARD_I, SHARD_N] = (process.env.LOOP7_SHARD || '1/1').split('/').map(Number);
if (!(SHARD_N >= 1 && SHARD_I >= 1 && SHARD_I <= SHARD_N)) throw new Error(`bad LOOP7_SHARD ${process.env.LOOP7_SHARD}`);
/** The members of `list` that belong to this slice (every N-th, starting at the I-th); the whole list without LOOP7_SHARD. */
const slice = (list) => list.filter((_, k) => k % SHARD_N === SHARD_I - 1);
const t = await start('loop7', { fakeAudio: true });
const { check } = t;
const CODES = ['pl', 'en', 'de', 'es', 'fr', 'it', 'pt-BR', 'pt', 'ru', 'uk', 'cs', 'nl', 'sv', 'ja', 'zh', 'ko'];
try {
  // decision 1: the bar at 1000 px in every language, with and without a callsign, CW and RTTY
  const bad = [];
  const forms = {};
  for (const code of slice(CODES)) {
    for (const call of ['', 'SP9XYZ', 'SP9XYZ/QRP']) {
      for (const rtty of [false, true]) {
        const p = await t.open({ width: 1000, height: 700, lang: code });
        await p.evaluate(([c, r]) => { if (c) localStorage.setItem('cw.mycall', c); else localStorage.removeItem('cw.mycall'); localStorage.setItem('cw.rtty', r ? '1' : '0'); }, [call, rtty]);
        await p.reload();
        await p.waitForFunction(() => window.__cw && window.__cw.loaded, null, { timeout: 30000 });
        await p.waitForTimeout(150);
        const r = await p.evaluate(() => {
          const shown = (sel) => {
            const el = document.querySelector(sel);
            return !!el && el.getClientRects().length > 0 && getComputedStyle(el).display !== 'none' && getComputedStyle(el).visibility !== 'hidden';
          };
          const bar = document.getElementById('topbar');
          const b = document.getElementById('open-wav-btn');
          return {
            speed: shown('#speed-readout'),
            meter: shown('#level-meter'),
            file: shown('#open-wav-btn'),
            form: b.dataset.form,
            dot: bar.classList.contains('fit-rec-dot'),
            rows: bar.offsetHeight,
            scroll: document.documentElement.scrollWidth - innerWidth,
            callShown: shown('#bar-call'),
          };
        });
        const tag = `${code}/${call || '-'}/${rtty ? 'rtty' : 'cw'}`;
        if (!rtty && !r.speed) bad.push(`${tag}:no-speed`);
        if (r.meter && !r.speed && !rtty) bad.push(`${tag}:meter-without-speed`);
        if (!r.file) bad.push(`${tag}:no-file-button`);
        if (r.scroll > 0) bad.push(`${tag}:scrolls`);
        if (r.rows > 60) bad.push(`${tag}:two-rows(${r.rows})`);
        if (!r.callShown) bad.push(`${tag}:no-callsign-or-prompt`);
        if (!rtty && call === 'SP9XYZ') forms[code] = `${r.form}${r.meter ? '+meter' : ''}${r.dot ? '+dot' : ''}`;
        await p.context().close();
      }
    }
  }
  check('L7-8: at 1000 px every language has the speed (CW), the file button, one row, no scrolling, the callsign or its prompt, with and without a callsign, in CW and RTTY', bad.length === 0, bad.join(' '));
  console.log('INFO the bar at 1000 px with a callsign:', JSON.stringify(forms));

  // the order in which the parts give way, the program's: file button, meter, the word of the recording button, the speed
  const order = [];
  for (const code of slice(['it', 'ru', 'uk', 'pt', 'de'])) {
    for (const w of [1400, 1300, 1200, 1100, 1000, 900, 800, 760]) {
      const p = await t.open({ width: w, height: 700, lang: code });
      await p.evaluate(() => localStorage.setItem('cw.mycall', 'UR5ABC/QRP'));
      await p.reload();
      await p.waitForFunction(() => window.__cw && window.__cw.loaded, null, { timeout: 30000 });
      await p.waitForTimeout(100);
      const s = await p.evaluate(() => {
        const bar = document.getElementById('topbar');
        const vis = (sel) => { const e = document.querySelector(sel); return !!e && getComputedStyle(e).display !== 'none'; };
        return { form: document.getElementById('open-wav-btn').dataset.form, meter: vis('#level-meter'), dot: bar.classList.contains('fit-rec-dot'), tempo: vis('#speed-readout') };
      });
      // a part that goes before the one that goes later: no speed without the dot, no dot without the meter gone, no meter gone with a longer file button
      // (under 960 px the style sheet leaves the speed out, as the program does, whatever the bar holds)
      if (w >= 960 && !s.tempo && !(s.dot && !s.meter && s.form === 'icon')) order.push(`${code}@${w}:${JSON.stringify(s)}`);
      if (s.dot && !(!s.meter && s.form === 'icon')) order.push(`${code}@${w}:dot-too-early:${JSON.stringify(s)}`);
      if (!s.meter && s.form !== 'icon' && w >= 1000) order.push(`${code}@${w}:meter-gone-before-the-icon:${JSON.stringify(s)}`);
      await p.context().close();
    }
  }
  check('L7-8: the parts give way in one order (file button, meter, recording word, speed)', order.length === 0, order.join(' '));

  // the page keeps the meter from 1000 px as the program does, and drops the dot-form on a phone width (the cascade is not applied below 760)
  const phone = await t.open({ width: 375, height: 700, lang: 'ru' });
  check('L7-8: on a phone the recording button keeps its word and nothing of the cascade is applied', await phone.evaluate(() => !document.getElementById('topbar').classList.contains('fit-rec-dot') && !document.getElementById('topbar').classList.contains('fit-no-tempo')));

  // L7-P1 / decision 3: the prompt of an empty callsign is the colour of the warning, and it is there in RTTY too
  const prompt = async (rtty) => {
    const p = await t.open({ width: 1200, height: 700, lang: 'en' });
    await p.evaluate((r) => { localStorage.removeItem('cw.mycall'); localStorage.setItem('cw.rtty', r ? '1' : '0'); }, rtty);
    await p.reload();
    await p.waitForFunction(() => window.__cw && window.__cw.loaded, null, { timeout: 30000 });
    return p.evaluate(() => {
      const el = document.getElementById('bar-call');
      const probe = document.createElement('span');
      probe.style.color = 'var(--warn)';
      document.body.append(probe);
      const warn = getComputedStyle(probe).color;
      probe.remove();
      return { shown: el.getClientRects().length > 0, color: getComputedStyle(el, '::before').color, warn, content: getComputedStyle(el, '::before').content };
    });
  };
  for (const rtty of [false, true]) {
    const r = await prompt(rtty);
    check(`the empty callsign shows the prompt in the colour of the warning (${rtty ? 'RTTY' : 'CW'})`, r.shown && r.color === r.warn && r.content.length > 2, JSON.stringify(r));
  }

  // L7-U6: the field of the frequency has one width, 64 px, and the focus shifts nothing; Hz and the speed are apart in Japanese
  const fq = await t.open({ width: 1100, height: 700, lang: 'ja' });
  const geo = () => fq.evaluate(() => {
    const r = (id) => document.getElementById(id).getBoundingClientRect();
    return { w: r('freq-input').width, speedX: r('wpm-readout').left, hzRight: document.querySelector('#freq-field .unit').getBoundingClientRect().right, speedLeft: document.getElementById('speed-readout').getBoundingClientRect().left };
  });
  const g0 = await geo();
  await fq.focus('#freq-input');
  const g1 = await geo();
  check('L7-U6: the field of the frequency is about 64 px wide and the focus changes nothing', Math.abs(g0.w - 64) <= 4 && Math.abs(g0.speedX - g1.speedX) < 1 && Math.abs(g0.w - g1.w) < 1, JSON.stringify([g0, g1]));
  check('L7-U6: "Hz" and the speed are apart in Japanese (not "Hz30 WPM")', g0.speedLeft - g0.hzRight >= 6, JSON.stringify(g0));

  // L7-P2 / L7-U3: the folder icon has the size of the program's, a line before it, and its name for the keyboard
  const fi = await t.open({ width: 1000, height: 700, lang: 'ru' });
  await fi.evaluate(() => localStorage.setItem('cw.mycall', 'UR5ABC/QRP'));
  await fi.reload();
  await fi.waitForFunction(() => window.__cw && window.__cw.loaded, null, { timeout: 30000 });
  await fi.waitForTimeout(150);
  const icon = await fi.evaluate(() => {
    const b = document.getElementById('open-wav-btn');
    const svg = b.querySelector('svg');
    const sep = document.getElementById('open-wav-sep');
    return { form: b.dataset.form, w: svg?.getBoundingClientRect().width, h: svg?.getBoundingClientRect().height, bw: b.getBoundingClientRect().width, sep: sep && sep.getClientRects().length > 0, title: b.title };
  });
  check('L7-P2: the icon is 16 x 13 in a button 28 px wide or more, with a line before it', icon.form === 'icon' && Math.abs(icon.w - 16) < 1 && Math.abs(icon.h - 13) < 1 && icon.bw >= 27.5 && icon.sep, JSON.stringify(icon));
  await fi.focus('#run-btn');
  await fi.evaluate(() => document.getElementById('open-wav-btn').focus({ focusVisible: true }));
  await fi.keyboard.press('Shift+Tab');
  await fi.keyboard.press('Tab');
  const tip = await fi.evaluate(() => ({ focused: document.activeElement.id, content: getComputedStyle(document.getElementById('open-wav-btn'), '::after').content, title: document.getElementById('open-wav-btn').title }));
  check('L7-U3: the name of the icon is shown when the keyboard focuses it', tip.focused === 'open-wav-btn' && tip.content.includes(tip.title) && tip.title.length > 3, JSON.stringify(tip));

  // decision 2: the hint beside the card is dimmed and opens the field of the callsign; Enter does the same
  const hp = await t.open({ width: 1200, height: 700, lang: 'en' });
  await hp.evaluate(() => { localStorage.setItem('cw.ws', 'contest'); localStorage.removeItem('cw.mycall'); });
  await hp.reload();
  await hp.waitForFunction(() => window.__cw && window.__cw.loaded, null, { timeout: 30000 });
  await hp.feed('contest', { config: { mode: 'fixed', freq_hz: 600 } });
  const hintInfo = await hp.evaluate(() => {
    const h = document.getElementById('exchange-call-hint');
    const dim = document.createElement('span');
    dim.style.color = 'var(--text-dim)';
    document.body.append(dim);
    const dimColor = getComputedStyle(dim).color;
    dim.remove();
    return { tag: h.tagName, color: getComputedStyle(h).color, dim: dimColor, shown: h.getClientRects().length > 0 };
  });
  check('the hint is a button in the dimmed colour', hintInfo.tag === 'BUTTON' && hintInfo.shown && hintInfo.color === hintInfo.dim, JSON.stringify(hintInfo));
  await hp.click('#exchange-call-hint');
  check('... a click opens the settings with the focus in the field of the callsign', await hp.evaluate(() => !document.getElementById('settings-dialog').hidden && document.activeElement.id === 'my-call-input'));
  await closeSettings(hp);
  await hp.focus('#exchange-call-hint');
  await hp.keyboard.press('Enter');
  check('... and so does Enter on the focused hint', await hp.evaluate(() => !document.getElementById('settings-dialog').hidden && document.activeElement.id === 'my-call-input'));
  await closeSettings(hp);

  // L7-B2: the caption of the card pinned to the CQ station says so, in every language; a run keeps "last heard"
  const capBad = [];
  const { STRINGS } = await import('../../web/strings.js');
  for (const code of slice(CODES)) {
    const table = code === 'pl' || code === 'en' ? STRINGS[code] : (await import(`../../web/lang/${code}.js`)).default;
    const p = await t.open({ width: 1200, height: 700, lang: code });
    await p.evaluate(() => { localStorage.setItem('cw.ws', 'contest'); localStorage.setItem('cw.mycall', 'SP9XYZ'); });
    await p.reload();
    await p.waitForFunction(() => window.__cw && window.__cw.loaded, null, { timeout: 30000 });
    await p.feed('contest', { config: { mode: 'fixed', freq_hz: 600 } });
    const got = (await p.$$eval('#exchange-fields .area-cap', (els) => els.map((e) => e.textContent))).join('|') + '|' + (await p.textContent('#exchange-fields .xarea.run .big >> nth=0'));
    const want = `${table.area_run}|${table.area_caller}|DL1ABC`;
    if (got !== want) capBad.push(`${code}:${got}|${want}`);
    await p.context().close();
  }
  check('R4-A3 (was L7-B2): the card has the two fixed areas with their captions and the run station DL1ABC, in all 16 languages', capBad.length === 0, capBad.join(' '));
  const run = await t.open({ width: 1200, height: 700, lang: 'en' });
  await run.evaluate(() => { localStorage.setItem('cw.ws', 'contest'); localStorage.setItem('cw.mycall', 'DL1ABC'); });
  await run.reload();
  await run.waitForFunction(() => window.__cw && window.__cw.loaded, null, { timeout: 30000 });
  await run.feed('contest', { config: { mode: 'fixed', freq_hz: 600 } });
  check('R4-A3: a run (the own callsign is the CQ station): the caller area is the station worked, not the operator', (await run.textContent('#exchange-fields .xarea.caller .big >> nth=0')) === 'S52AB', await run.textContent('#exchange-fields .xarea.caller .big >> nth=0'));

  // L7-B1: the sign of a wrong zone is in the one-line form and in the list; L7-P3: and it has a hue of its own at night
  const zw = await t.open({ width: 820, height: 700, lang: 'en', theme: 'night' });
  await zw.evaluate(() => { localStorage.setItem('cw.ws', 'contest'); localStorage.removeItem('cw.mycall'); });
  await zw.reload();
  await zw.waitForFunction(() => window.__cw && window.__cw.loaded, null, { timeout: 30000 });
  await zw.feed('contest', { config: { mode: 'fixed', freq_hz: 600 } });
  await zw.evaluate(() => {
    const x = window.__cw.sideCards.data.exchange;
    x.zone_ok = false;
    x.zone_note = { zone: 15, call: 'DL1ABC', allowed: [14] };
    x.run.zone_ok = false;
    x.run.zone_note = { zone: 15, call: 'DL1ABC', allowed: [14] };
    x.previous[0].warn = true;
    window.__cw.sideCards.render();
  });
  const line = await zw.evaluate(() => {
    const l = document.getElementById('exchange-line');
    const mark = l.querySelector('.zone-sign');
    const cs = getComputedStyle(l);
    return { text: l.textContent, mark: !!mark, title: mark?.title, markColor: mark && getComputedStyle(mark).color, textColor: cs.color };
  });
  check('L7-B1: the one-line form has the sign of the wrong zone with its explanation', line.mark && /15 ⚠/.test(line.text) && /15.*DL1ABC.*14/.test(line.title ?? ''), JSON.stringify(line));
  check('L7-P3: at night the sign has a colour of its own, not the one of the text', line.markColor && line.markColor !== line.textColor && line.markColor === 'rgb(255, 107, 74)', JSON.stringify(line));
  await zw.setViewportSize({ width: 1200, height: 700 });
  const lst = await zw.$$eval('#exchange-previous li', (els) => els.map((e) => e.textContent));
  check('L7-B1: a line of the list with a wrong zone has the sign', lst.some((l) => /⚠/.test(l)) && lst.some((l) => !/⚠/.test(l)), lst.join(' | '));
  const big = await zw.evaluate(() => { const b = document.querySelector('#exchange-fields button.big.warn'); const m = document.querySelector('.warn-mark'); return { underline: b && getComputedStyle(b).textDecorationLine, mark: m && getComputedStyle(m).fontSize, color: b && getComputedStyle(b).color }; });
  check('L7-P3: at night the wrong value is underlined and the sign is large', big.underline === 'underline' && parseFloat(big.mark) >= 20 && big.color === 'rgb(255, 107, 74)', JSON.stringify(big));

  // L7-B4: the time of an alarm is the time the text shows for its transmission (the start), not the end of the match
  const al = await t.open({ width: 1200, height: 700, lang: 'en' });
  const alarm = await al.evaluate(() => {
    window.__cwTest.inject([{ type: 'opened', channel: 0, freq_hz: 600, time_s: 0 }, { type: 'mycall', kind: 'exact', channel: 0, t_start: 14, t_end: 15, t_para: 10, heard: 'SP9XYZ', freq_hz: 600 }]);
    const a = window.__cwTest.alerts()[0];
    return { clock: a.clock, expect: new Date(window.__cw.anchorMs + 10 * 1000).toISOString().slice(11, 19), endClock: new Date(window.__cw.anchorMs + 15 * 1000).toISOString().slice(11, 19) };
  });
  check('L7-B4: the clock of an alarm is that of the start of its transmission', alarm.clock === alarm.expect && alarm.clock !== alarm.endClock, JSON.stringify(alarm));

  // L7-U6: the rule of the contest is about CW decoders: with RTTY it says so and warns of nothing
  const rr = await t.open({ width: 1200, height: 700, lang: 'en' });
  await rr.click('#ws-contest-btn');
  await openSettings(rr, 'context');
  await rr.selectOption('#contest-select', 'cqww-cw');
  const cwText = await rr.textContent('#rule-text');
  await closeSettings(rr);
  await rr.click('#mode-rtty-btn');
  const rt = await rr.evaluate(() => ({ text: document.getElementById('rule-text').textContent, shown: document.getElementById('contest-rule').getClientRects().length > 0, status: document.getElementById('status-rule').textContent }));
  check('L7-U6: with RTTY the rule block of the contest is not shown as a rule, and what it holds says the rules were checked for CW decoders only', !rt.shown && rt.text === (await import('../../web/strings.js')).STRINGS.en.rule_rtty && cwText !== rt.text && rt.status === '', JSON.stringify(rt));
} catch (e) {
  check('test ran to the end', false, String(e.stack || e));
}
await t.finish();
