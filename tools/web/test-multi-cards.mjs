// The cards per channel: a switch that is OFF by default and changes nothing while off; on, in
// the multi mode, a list of the channels (frequency, run station, caller) and the card of the selected channel, reachable with the
// keyboard, in all 16 languages. The cards themselves come from `cw_lang::qso::QsoBank` (Rust tests and scenario rows); this is the page.
// usage: node tools/web/test-multi-cards.mjs (after tools/web/build.sh)
import { start } from './harness.mjs';
import { openSettings, closeSettings } from './ui.mjs';

const t = await start('multi-cards', { fakeAudio: true });
const { check } = t;
const CODES = ['pl', 'en', 'de', 'es', 'fr', 'it', 'pt-BR', 'pt', 'ru', 'uk', 'cs', 'nl', 'sv', 'ja', 'zh', 'ko'];
const area = (call, report, field, to = null) => ({ call, to, report, field, field_display: field, times: 1, alts: [], zone_ok: null, zone_note: null });
const data = (channels) => ({
  workspace: 'contest',
  calls: [],
  exchange: {
    caption: 'zone', call: 'DL1ABC', report: '5NN', field: '14', field_display: '14', times: 1, alts: [], zone_ok: null, zone_note: null, sender: true,
    run: area('DL1ABC', '5NN', '14'), caller: area('OK1ABC', '5NN', '15'), ...(channels ? { channels, follow: 1 } : {}), previous: [],
  },
  dx: null, notes: null,
});
const card = (channel, hz, t_last, run, caller, extra = {}) => ({
  channel, was: [], hz, t_last, closed_for: null, previous: [],
  row: { run: `${run.call} ${run.field}`, caller: `${caller.call} ${caller.field}`, warn: run.zone_ok === false || caller.zone_ok === false },
  run, caller, ...extra,
});
const channels = [
  card(0, 600, 14, area('DL1ABC', '5NN', '14'), area('OK1ABC', '5NN', '15')),
  card(1, 900, 20, area('K3LR', '5NN', '05'), area('SP9ABC', '5NN', '15')),
];
try {
  const page = await t.open({ width: 1200, height: 700, lang: 'en' });
  await page.evaluate(() => { localStorage.setItem('cw.ws', 'contest'); });
  await page.reload();
  await page.waitForFunction(() => window.__cw && window.__cw.loaded, null, { timeout: 30000 });
  await page.feed('contest', { config: { mode: 'fixed', freq_hz: 600 } });

  // on by default (T39.13); a choice made by the visitor is stored and stays
  await openSettings(page, 'text');
  check('the switch for the cards per channel is on by default (T39.13)', (await page.isChecked('#per-channel-check')) === true);
  await page.uncheck('#per-channel-check');
  await closeSettings(page);
  check('... and a choice (off) is stored', (await page.evaluate(() => localStorage.getItem('cw.per_channel_cards'))) === '0');
  await page.evaluate(() => localStorage.setItem('cw.per_channel_cards', '0'));

  // off (no `channels` in the data): no list, the one card of all channels as before
  await page.evaluate((d) => { window.__cw.sideCards.update(d); }, data(null));
  check('switch off: no list of channel cards', await page.isHidden('#exchange-channels'));
  check('switch off: the two areas show the run station and the caller of the one card', (await page.$$eval('#exchange-fields .xarea .big', (els) => els.map((e) => e.textContent))).join() === 'DL1ABC,5NN,14,OK1ABC,5NN,15');

  // on: the list, in the order given (the order of frequency), the channel that spoke last selected, its card below
  await page.evaluate((d) => { window.__cw.sideCards.update(d); }, data(channels));
  const lines = await page.$$eval('#exchange-channels button.chan', (els) => els.map((e) => ({ text: e.textContent, sel: e.getAttribute('aria-selected') })));
  check('switch on: one line per channel with its frequency, run station and caller', lines.length === 2 && lines[0].text === '600 DL1ABC 14 | OK1ABC 15' && lines[1].text === '900 K3LR 05 | SP9ABC 15', JSON.stringify(lines));
  check('... the channel that spoke last is selected and its card is shown', lines[1].sel === 'true' && lines[0].sel === 'false' && (await page.$$eval('#exchange-fields .xarea .big', (els) => els.map((e) => e.textContent))).join() === 'K3LR,5NN,05,SP9ABC,5NN,15');
  // the keyboard: Tab reaches the lines, Enter selects
  await page.focus('#exchange-channels button.chan >> nth=0');
  await page.keyboard.press('Enter');
  check('keyboard: Enter on a line selects that channel and shows its card', (await page.$$eval('#exchange-fields .xarea .big', (els) => els.map((e) => e.textContent))).join() === 'DL1ABC,5NN,14,OK1ABC,5NN,15' && (await page.getAttribute('#exchange-channels button.chan >> nth=0', 'aria-selected')) === 'true');
  // RU-8: the list is one Tab stop and the arrows move through it (selection follows the arrow)
  await page.keyboard.press('ArrowDown');
  check('keyboard: ArrowDown moves to the next line and selects it', (await page.evaluate(() => document.activeElement?.textContent)).startsWith('900') && (await page.getAttribute('#exchange-channels button.chan >> nth=1', 'aria-selected')) === 'true');
  await page.keyboard.press('Tab');
  check('keyboard: the list is one Tab stop (Tab leaves it)', await page.evaluate(() => !document.activeElement?.classList.contains('chan')));
  // a small laptop screen: the list and both areas fit in the panel without horizontal scrolling
  await page.setViewportSize({ width: 1024, height: 600 });
  const fit = await page.evaluate(() => { const s = document.getElementById('side'); return { sw: s.scrollWidth, cw: s.clientWidth }; });
  check('small screen (1024x600): no horizontal scroll in the side panel', fit.sw <= fit.cw + 1, JSON.stringify(fit));
  await page.setViewportSize({ width: 1200, height: 700 });

  // the view sent to the decoder has the switch only in the multi mode
  const cfg = await page.evaluate(() => {
    localStorage.setItem('cw.per_channel_cards', '1');
    const mode = document.getElementById('mode-select');
    const out = {};
    mode.value = 'single';
    out.single = window.__cw.viewConfig ? window.__cw.viewConfig().per_channel : null;
    mode.value = 'multi';
    out.multi = window.__cw.viewConfig ? window.__cw.viewConfig().per_channel : null;
    return out;
  });
  check('the view config has per_channel only in the multi mode', cfg.single === false && cfg.multi === true, JSON.stringify(cfg));

  // the texts in all 16 languages
  const { STRINGS } = await import('../../web/strings.js');
  const bad = [];
  for (const code of CODES) {
    const table = code === 'pl' || code === 'en' ? STRINGS[code] : (await import(`../../web/lang/${code}.js`)).default;
    const p = await t.open({ width: 1200, height: 700, lang: code });
    await p.evaluate(() => { localStorage.setItem('cw.ws', 'contest'); });
    await p.reload();
    await p.waitForFunction(() => window.__cw && window.__cw.loaded, null, { timeout: 30000 });
    await p.feed('contest', { config: { mode: 'fixed', freq_hz: 600 } });
    await p.evaluate((d) => { window.__cw.sideCards.update(d); }, data(channels));
    const head = await p.textContent('#exchange-channels h3');
    const label = await p.evaluate(() => document.querySelector('label[data-i18n-title="per_channel_cards_tip"] span').textContent);
    if (head !== table.card_channels || label !== table.per_channel_cards || !table.per_channel_cards_tip) bad.push(`${code}:${head}|${label}`);
    await p.context().close();
  }
  check('the heading, the switch and its tooltip are translated in all 16 languages', bad.length === 0, bad.join(' '));
} catch (e) {
  check('test ran to the end', false, String(e.stack || e));
}
await t.finish();
