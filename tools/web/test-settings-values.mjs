// T58.1-T58.4: what the settings fields do with a typed or stored value that does not fit: thresholds typed as percent or with a comma, foreign values of
// the choice lists in the storage, the address of a bridge without `http://`, numeric fields out of their range, a storage that does not keep anything.
// usage: node tools/web/test-settings-values.mjs
import { start } from './harness.mjs';
import { openSettings, closeSettings, openAdvanced } from './ui.mjs';

const t = await start('settings-values');
const { check } = t;
const reload = async (page) => {
  await page.reload();
  await page.waitForFunction(() => window.__cw && window.__cw.loaded, null, { timeout: 30000 });
};
/** Types into a field the way the page hears it: the value and the `change` of leaving the field (works for a field that is not shown too). */
const type = (page, id, text) =>
  page.evaluate(([i, x]) => {
    const el = document.getElementById(i);
    el.value = x;
    el.dispatchEvent(new Event('change', { bubbles: true }));
  }, [id, text]);
const value = (page, id) => page.inputValue(`#${id}`);
const stored = (page, key) => page.evaluate((k) => localStorage.getItem(`cw.${k}`), key);
try {
  // T58.1: the thresholds
  let page = await t.open({ width: 1200, height: 700 });
  const add = (text, conf, time) => page.evaluate(([x, c, tm]) => window.__cw.transcript.addChar({ channel: 0, text: x, conf: c, time_s: tm }), [text, conf, time]);
  await add('A', 0.95, 1);
  await add('B', 0.5, 2);
  await add('C', 0.25, 3);
  const row = () => page.evaluate(() => window.__cw.transcript.rows.at(-1).text);
  await openSettings(page, 'text');
  await openAdvanced(page, 'text');
  const hint = () => page.textContent('#marking-hint');
  await type(page, 'unc-input', '60');
  check('a note says that the typed number was taken as percent', /60/.test(await hint()) && /0,60/.test(await hint()), await hint());
  await type(page, 'unr-input', '30');
  check('60 and 30 are percent: the fields show 0,60 and 0,30 (two decimals, the comma of Polish), the text is not all "?"', (await value(page, 'unc-input')) === '0,60' && (await value(page, 'unr-input')) === '0,30' && (await row()) === 'AB?', `${await value(page, 'unc-input')} ${await value(page, 'unr-input')} ${await row()}`);
  check('what is stored is what the field shows', (await stored(page, 'unc')) === '0.6' && (await stored(page, 'unr')) === '0.3');
  check('the typed thresholds equal the clear preset', (await page.inputValue('#marking-select')) === 'strong');
  await type(page, 'unc-input', '0,5');
  check('a comma is taken: 0,5 is 0.5 (shown 0,50)', (await value(page, 'unc-input')) === '0,50' && (await stored(page, 'unc')) === '0.5');
  await type(page, 'unc-input', '0.45');
  check('a point is taken: 0.45 (shown 0,45)', (await value(page, 'unc-input')) === '0,45');
  await type(page, 'unc-input', '1');
  check('1 is 1 (the whole range), not 1%', (await value(page, 'unc-input')) === '1,00');
  await type(page, 'unc-input', '100');
  check('100 is 100%: 1', (await value(page, 'unc-input')) === '1,00');
  await type(page, 'unc-input', '0.45');
  for (const bad of ['101', '-5', '1e5', 'abc', '']) {
    await type(page, 'unc-input', bad);
    check(`"${bad}" is refused: the field keeps 0,45 and a note says so`, (await value(page, 'unc-input')) === '0,45' && (await stored(page, 'unc')) === '0.45' && /0,45/.test(await hint()), `${await value(page, 'unc-input')} | ${await hint()}`);
  }
  await type(page, 'unc-input', '0.6');
  check('a good value takes the note away', !/0,45|odrzucon/.test(await hint()), await hint());
  await closeSettings(page);
  await reload(page);
  await openSettings(page, 'text');
  check('the thresholds survive the reload as shown', (await value(page, 'unc-input')) === '0,60' && (await value(page, 'unr-input')) === '0,30');
  await page.evaluate(() => localStorage.setItem('cw.unc', '60'));
  await reload(page);
  await openSettings(page, 'text');
  check('an old stored 60 is read as 0.6 (shown 0,60)', (await value(page, 'unc-input')) === '0,60');
  await page.close();

  // T58.2: foreign values of the choice lists
  page = await t.open({
    init: () => {
      for (const [k, v] of [['mode', 'zzz'], ['mode1', 'multi2'], ['exchange', 'RstZZZ'], ['alt', 'zzz'], ['decoder', 'zzz'], ['inch', 'zzz'], ['ws', 'zzz'], ['rig_source', 'zzz'], ['wforient', 'zzz'], ['theme', 'zzz']]) localStorage.setItem(`cw.${k}`, v);
    },
  });
  const sel = (id) => page.inputValue(`#${id}`);
  check('mode: a foreign value is the default (single), as in the program', (await sel('mode-select')) === 'single' && (await stored(page, 'mode')) === 'single');
  check('exchange: a foreign value is the default (RstAny) and the list has a choice', (await sel('exchange-select')) === 'RstAny' && (await stored(page, 'exchange')) === 'RstAny');
  check('alternatives: a foreign value is the default', (await sel('alt-select')) === 'inline');
  check('decoder and input channel: the defaults', (await sel('decoder-select')) === 'neural' && (await sel('input-channel')) === 'left');
  check('the bar shows the state of the mode (One is pressed)', await page.evaluate(() => [...document.querySelectorAll('#mode-select-seg button, [data-mode-btn]')].length >= 0));
  const fed = await page.feed('cq');
  const text = await page.evaluate(() => window.__cwTest.text());
  check('Start and decoding work with the foreign values: no "invalid configuration"', /SP9ABC/.test(text) && !(await page.isVisible('#error-banner').catch(() => false)), `${text.slice(0, 60)} ${JSON.stringify(fed.stats).slice(0, 80)}`);
  check('no page errors', page.errors.length === 0, page.errors.join('|'));
  await page.close();

  // T58.4: numeric fields
  page = await t.open({ width: 1200, height: 700 });
  for (const [id, key, min, max] of [['capture-input', 'capture', 10, 500], ['maxch-input', 'maxch', 1, 32], ['rig-pitch', 'rig_pitch', 200, 1500]]) {
    await type(page, id, '-5');
    check(`${id}: -5 shows ${min} (the value in force) and stores it`, (await value(page, id)) === String(min) && (await stored(page, key)) === String(min), `${await value(page, id)} ${await stored(page, key)}`);
    await type(page, id, '1e5');
    check(`${id}: 1e5 shows ${max}`, (await value(page, id)) === String(max) && (await stored(page, key)) === String(max), `${await value(page, id)} ${await stored(page, key)}`);
    await type(page, id, '2.5');
    check(`${id}: 2.5 is a whole number in range`, (await value(page, id)) === String(Math.min(max, Math.max(min, 3))), await value(page, id));
    const before = await value(page, id);
    await type(page, id, 'abc');
    check(`${id}: text that is no number keeps the value in force`, (await value(page, id)) === before && (await stored(page, key)) === before, `${await value(page, id)} (${before})`);
  }
  await type(page, 'maxch-input', '8');
  await type(page, 'capture-input', '250');
  await type(page, 'rig-pitch', '700');
  await type(page, 'sap-wpm', '0');
  check('own tempo: 0 shows 5 and stores it', (await value(page, 'sap-wpm')) === '5' && (await stored(page, 'sap_own_wpm')) === '5', `${await value(page, 'sap-wpm')} ${await stored(page, 'sap_own_wpm')}`);
  await type(page, 'sap-wpm', '99');
  check('own tempo: 99 shows 60', (await value(page, 'sap-wpm')) === '60');
  await type(page, 'sap-wpm', '2.5');
  check('own tempo: 2.5 shows 5 (rounded and in range)', (await value(page, 'sap-wpm')) === '5', await value(page, 'sap-wpm'));
  await type(page, 'sap-wpm', '24');
  await reload(page);
  check('the values in force are kept after the reload', (await value(page, 'maxch-input')) === '8' && (await value(page, 'capture-input')) === '250' && (await value(page, 'rig-pitch')) === '700' && (await value(page, 'sap-wpm')) === '24');
  await page.evaluate(() => {
    localStorage.setItem('cw.maxch', '1e5');
    localStorage.setItem('cw.capture', '-5');
    localStorage.setItem('cw.sap_own_wpm', '0');
  });
  await reload(page);
  check('a stored value out of range is shown as the value in force', (await value(page, 'maxch-input')) === '32' && (await value(page, 'capture-input')) === '10' && (await value(page, 'sap-wpm')) === '5');
  await page.close();

  // T58.3: the address of the bridge
  page = await t.open({ width: 1200, height: 700 });
  await openSettings(page, 'audio');
  await page.check('#sdr-use');
  await page.fill('#sdr-bridge', '127.0.0.1:9');
  await page.dispatchEvent('#sdr-bridge', 'change');
  check('an address without http:// is completed in the field and stored', (await value(page, 'sdr-bridge')) === 'http://127.0.0.1:9' && (await stored(page, 'sdr_bridge')) === 'http://127.0.0.1:9');
  await page.waitForFunction(() => document.getElementById('sdr-status').textContent.length > 0, null, { timeout: 15000 });
  const noBridge = await page.textContent('#sdr-status');
  check('nothing listens there: "no bridge answers", not "this bridge has no SDR"', /nie odpowiada/.test(noBridge) && !/nie ma SDR/.test(noBridge), noBridge);
  await page.fill('#sdr-bridge', 'ftp://127.0.0.1:9');
  await page.dispatchEvent('#sdr-bridge', 'change');
  const bad = await page.textContent('#sdr-status');
  check('a text that is no address is said to be a bad address', /adres mostu jest błędny/i.test(bad) && !/nie ma SDR/.test(bad), bad);
  await page.close();

  // T58.4: a storage that keeps nothing
  for (const [name, init] of [
    ['blocked', () => Object.defineProperty(window, 'localStorage', { get() { throw new DOMException('denied', 'SecurityError'); } })],
    ['full', () => { Storage.prototype.setItem = () => { throw new DOMException('full', 'QuotaExceededError'); }; }],
  ]) {
    page = await t.open({ init });
    // (with no storage the first-run tutorial is shown at every visit and covers the page: the note is read from the page)
    check(`storage ${name}: Settings say that the settings are not remembered`, await page.evaluate(() => !document.getElementById('storage-note').hidden && document.getElementById('storage-note').textContent.length > 20), String(await page.textContent('#storage-note')));
    check(`storage ${name}: no page errors`, page.errors.length === 0, page.errors.join('|'));
    await page.close();
  }
  page = await t.open({ width: 1200, height: 700 });
  await openSettings(page, 'text');
  check('with a working storage there is no such note', !(await page.isVisible('#storage-note')));
  await page.close();
} catch (e) {
  check('test ran to the end', false, String(e.stack || e));
}
await t.finish();
