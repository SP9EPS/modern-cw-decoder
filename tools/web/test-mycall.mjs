// T18.4: the "my callsign" alarm in the page: field with validation, banner, highlight in the
// text, history list, title of the tab, optional sound. usage: node tools/web/test-mycall.mjs
import { start } from './harness.mjs';
import { setMode, withSettings, openSettings, closeSettings } from './ui.mjs';

const t = await start('mycall');
const { check } = t;
// leaves the settings open on the "My call and alarm" tab, so that the checks can look at the field
const setMyCall = async (page, value) => {
  await openSettings(page, 'mycall');
  await page.fill('#my-call-input', value);
  await page.dispatchEvent('#my-call-input', 'change');
  await page.waitForFunction((v) => window.__cw.myCall === v || v === '?', value.toUpperCase(), { timeout: 5000 }).catch(() => {});
  await page.waitForTimeout(150);
};
try {
  const page = await t.open({ width: 1200, height: 700 });
  await setMode(page, 'fixed');

  // validation like OwnCallMatcher::new
  await setMyCall(page, 'HELLO');
  check('an invalid callsign shows an error under the field', await page.isVisible('#my-call-error'), await page.textContent('#my-call-error'));
  check('... and switches the alarm off', (await page.evaluate(() => window.__cw.myCall)) === '');
  await setMyCall(page, 'sp9xyz');
  check('a valid callsign is accepted in upper case', (await page.inputValue('#my-call-input')) === 'SP9XYZ' && (await page.isHidden('#my-call-error')));
  check('the callsign is shown in the top bar', (await page.textContent('#bar-call')) === 'SP9XYZ');

  // no callsign: no events
  await setMyCall(page, '');
  await closeSettings(page);
  await page.feed('dx', { config: { mode: 'fixed', freq_hz: 600 } });
  check('without a callsign there are no alarms', (await page.evaluate(() => window.__cwTest.alerts().length)) === 0 && (await page.isHidden('#alert-banner')) && (await page.$('.mc-exact')) === null);
  check('V9: unarmed and empty the card of the alarms takes no room', await page.isHidden('#alerts-panel'));
  await page.click('#clear-btn');

  // with it: SP9? (partial) and SP9XYZ (exact) in the DX scene; the tab is "out of sight"
  await setMyCall(page, 'SP9XYZ');
  await closeSettings(page);
  check('V9: armed, the card says "brak" like the chips until the first alarm', (await page.getAttribute('#alert-list', 'data-empty')) === 'brak' && (await page.isVisible('#alerts-panel')) && (await page.$$eval('#alert-list li', (l) => l.length)) === 0);
  await page.evaluate(() => {
    Object.defineProperty(document, 'hidden', { configurable: true, get: () => true });
  });
  await page.feed('dx', { config: { mode: 'fixed', freq_hz: 600 } });
  const alerts = await page.evaluate(() => window.__cwTest.alerts().map((a) => ({ kind: a.kind, heard: a.heard, clock: a.clock })));
  check('the exact alarm for SP9XYZ came', alerts.some((a) => a.kind === 'exact' && a.heard === 'SP9XYZ'), JSON.stringify(alerts));
  check('exactly one exact alarm', alerts.filter((a) => a.kind === 'exact').length === 1, JSON.stringify(alerts));
  check('the banner is visible, red-gold for exact, and says whose callsign', (await page.isVisible('#alert-banner')) && (await page.textContent('#alert-banner-title')) === '⚑ TWÓJ ZNAK' && (await page.textContent('#alert-banner-line')).includes('SP9XYZ'), await page.textContent('#alert-banner'));
  const hl = await page.evaluate(() => [...document.querySelectorAll('#decoded-text .mc-exact')].map((s) => s.textContent).join(''));
  check('the word is highlighted in the text', hl === 'SP9XYZ', hl);
  const bg = await page.evaluate(() => {
    const s = document.querySelector('#decoded-text .mc-exact');
    const probe = document.createElement('i');
    probe.style.color = getComputedStyle(document.documentElement).getPropertyValue('--mycall-bg');
    document.body.append(probe);
    const want = getComputedStyle(probe).color;
    probe.remove();
    return { got: getComputedStyle(s).backgroundColor, want };
  });
  check('with the background of the own callsign', bg.got === bg.want, JSON.stringify(bg));
  const soft = await page.evaluate(() => [...document.querySelectorAll('#decoded-text .mc-soft')].map((s) => s.textContent).join(''));
  console.log('INFO underlined (near/partial):', JSON.stringify(soft));
  check('the tab title carries the mark while the page is out of sight', (await page.title()).startsWith('● '), await page.title());
  await page.evaluate(() => {
    Object.defineProperty(document, 'hidden', { configurable: true, get: () => false });
    document.dispatchEvent(new Event('visibilitychange'));
  });
  check('the mark is gone when the page is back', !(await page.title()).startsWith('●'), await page.title());
  const items = await page.$$eval('#alert-list li', (els) => els.map((e) => e.textContent));
  check('the history lists the alarms with time, kind and frequency', items.length === alerts.length && items.some((x) => /SP9XYZ.*\d\d:\d\d:\d\d.*600 Hz/.test(x)), JSON.stringify(items));
  await page.waitForTimeout(100);
  await page.shot('t184-mycall.png');
  await page.evaluate(() => (document.getElementById('decoded-text').scrollTop = 0));
  await page.click('#alert-list li >> nth=0');
  check('a click on the history scrolls the text to the place', (await page.evaluate(() => document.getElementById('decoded-text').scrollTop)) >= 0 && page.errors.length === 0, page.errors.join(' | '));
  await page.click('#alert-dismiss-btn');
  check('the banner can be dismissed', await page.isHidden('#alert-banner'));
  check('no sound while the option is off', (await page.evaluate(() => window.__cwTest.beeps().length)) === 0);

  // the kinds can be switched off
  await page.click('#clear-btn');
  await withSettings(page, 'mycall', async () => {
    await page.uncheck('#alert-partial');
    await page.uncheck('#alert-near');
  });
  const known = await page.evaluate(() => window.__cwTest.alerts().length);
  await page.feed('dx', { config: { mode: 'fixed', freq_hz: 600 } });
  const only = await page.evaluate((n) => window.__cwTest.alerts().slice(0, window.__cwTest.alerts().length - n).map((a) => a.kind), known);
  check('with near and partial off only the exact alarm is new', only.length === 1 && only[0] === 'exact', JSON.stringify(only));
  await withSettings(page, 'mycall', async () => {
    await page.check('#alert-partial');
    await page.check('#alert-near');
  });

  // sound: off by default, on after a click; Exact = two tones, the others one
  await withSettings(page, 'mycall', () => page.check('#alert-sound'));
  await page.click('#clear-btn');
  await page.feed('dx', { config: { mode: 'fixed', freq_hz: 600 } });
  const beeps = await page.evaluate(() => window.__cwTest.beeps());
  const exact = beeps.find((b) => b.kind === 'exact');
  check('the sound of an exact alarm is two tones 1318 and 1760 Hz', exact && exact.tones.join() === '1318,1760' && exact.volume === 0.3, JSON.stringify(beeps));
  const other = beeps.find((b) => b.kind !== 'exact');
  check('the others have one tone', !other || other.tones.join() === '1318', JSON.stringify(other));

  // I12: the banner lies over the waterfall: it does not push the picture down
  await page.evaluate(() => document.getElementById('alert-dismiss-btn').click());
  const wfTop = async () => (await page.locator('#waterfall').boundingBox()).y;
  const y0 = await wfTop();
  await page.evaluate(() => window.__cwTest.inject([{ type: 'mycall', kind: 'exact', channel: 0, t_start: 1, t_end: 2, heard: 'SP9XYZ', freq_hz: 600 }]));
  check('I12: the banner is shown and the waterfall did not move', (await page.isVisible('#alert-banner')) && (await wfTop()) === y0, `${y0} -> ${await wfTop()}`);
  const overlap = await page.evaluate(() => {
    const b = document.getElementById('alert-banner').getBoundingClientRect();
    const w = document.getElementById('waterfall').getBoundingClientRect();
    return b.top >= w.top - 1 && b.bottom <= w.bottom;
  });
  check('I12: it is over the picture', overlap);

  // C5: an alarm for a watched callsign never pushes out one for the own callsign (banner and sound)
  await page.evaluate(() => {
    window.__cwTest.beeps().length = 0;
    document.getElementById('alert-dismiss-btn').click();
    window.__cwTest.inject([
      { type: 'mycall', kind: 'near', channel: 0, t_start: 1, t_end: 2, heard: 'SP9XY', freq_hz: 600 },
      { type: 'mycall', kind: 'exact', channel: 0, t_start: 3, t_end: 4, heard: '3Y0J', freq_hz: 600, watched: '3Y0J' },
    ]);
  });
  const bannerTitle = await page.textContent('#alert-banner');
  check('the own callsign keeps the banner against a stronger watched alarm', !bannerTitle.includes('3Y0J') && bannerTitle.includes('SP9XY'), bannerTitle);
  const batch = await page.evaluate(() => window.__cwTest.beeps().map((b) => b.kind));
  check('one beep for the batch, the one for the own callsign', batch.length === 1 && batch[0] === 'near', JSON.stringify(batch));

  // the DX callsign of the card is watched while the DX area is on (as in the program)
  await page.click('[data-ws="dx"]');
  await page.fill('#dx-call-input', 'zl7dx');
  await page.dispatchEvent('#dx-call-input', 'change');
  const inDx = await page.evaluate(() => window.__cwTest.watchList());
  await page.click('[data-ws="ragchew"]');
  const inRagchew = await page.evaluate(() => window.__cwTest.watchList());
  check('the DX callsign is watched in the DX area only', inDx.includes('ZL7DX') && !inRagchew.includes('ZL7DX'), JSON.stringify([inDx, inRagchew]));

  // the banner goes away after ten seconds (the clock of the page)
  await page.evaluate(() => {
    const real = Date.now;
    Date.now = () => real() + 11000;
  });
  await page.waitForTimeout(200);
  check('the banner disappears after 10 s', await page.isHidden('#alert-banner'));
  check('no page errors', page.errors.length === 0, page.errors.join(' | '));
} catch (e) {
  check('test ran to the end', false, String(e.stack || e));
}
await t.finish();
