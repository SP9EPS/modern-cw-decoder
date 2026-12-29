// FUNC9: the anonymous usage counts (web/usage.js). The rules without a browser: what an event may carry, who sends, the ranges of the time. Then the page itself:
// served as the public address (the requests are answered here, nothing leaves the computer) it sends the visit, the start and the end of a decoding and nothing after
// the switch is off; served from localhost it sends nothing and does not show the switch.
// usage: node tools/web/test-usage.mjs (after tools/web/build.sh)
import { start } from './harness.mjs';
import { Usage, usageAvailable, usageWanted, usageEvent, minutesRange, USAGE_HOST, USAGE_KEY, USAGE_URL } from '../../web/usage.js';

const t = await start('usage counts', { fakeAudio: true });
const { check } = t;
const SHOTS = process.env.WEB_SHOTS_DIR; // a picture of the switch, only when a folder is given

// ---------- the rules ----------
const at = (url) => usageAvailable(new URL(url));
check('only the public address sends', at(`https://${USAGE_HOST}/modern-cw-decoder/`) && !at('http://localhost:8080/') && !at('http://127.0.0.1:8799/') && !at('https://someone.github.io/modern-cw-decoder/') && !at(`http://${USAGE_HOST}/`));
check('on without a choice, off when the browser asks not to be tracked', usageWanted(null, {}) && !usageWanted(null, { doNotTrack: '1' }) && !usageWanted(null, { globalPrivacyControl: true }));
check('the choice in Settings goes first', usageWanted('1', { doNotTrack: '1' }) && !usageWanted('0', {}));
check('the ranges of the time', [0, 59, 60, 299, 300, 900, 3600, 10800].map(minutesRange).join() === '<1,<1,1-5,1-5,5-15,15-60,60-180,180+');
const event = usageEvent('decode_start', { source: 'wav_file', file: 'SP9ABC.wav', text: 'CQ', model: undefined }, 'x');
check('a property that is not on the list is dropped', event.properties.source === 'wav_file' && !JSON.stringify(event).includes('SP9ABC') && !('text' in event.properties) && !('model' in event.properties));
check('no profile, no place, no address', event.properties.$process_person_profile === false && event.properties.$geoip_disable === true && event.properties.$ip === null && event.api_key === USAGE_KEY);
{
  const sent = [];
  let clock = 0;
  let on = true;
  const usage = new Usage({ available: true, wanted: () => on, send: (e) => sent.push(e), now: () => clock });
  usage.end();
  usage.begin({ source: 'sdr' });
  clock = 6 * 60e3;
  usage.end();
  usage.end();
  check('a start has one end, with its range', sent.map((e) => e.event).join() === 'decode_start,decode_end' && sent[1].properties.minutes === '5-15' && sent[1].properties.source === 'sdr');
  check('the events of one page have one id', sent[0].distinct_id === sent[1].distinct_id && /^[0-9a-f-]{36}$/.test(sent[0].distinct_id));
  usage.count('other', {});
  on = false;
  usage.count('$pageview', { lang: 'pl' });
  usage.begin({ source: 'sdr' });
  on = true;
  usage.end();
  check('an unknown event, and any event with the switch off, is not sent; a start that was not counted has no end', sent.length === 2);
}

{
  const usage = new Usage({ available: true, wanted: () => true, send: () => { throw new Error('no'); } });
  usage.begin({ source: 'sdr' });
  usage.end();
  check('a count that fails does not throw', true);
}

// ---------- the page at the public address ----------
/** A page that the browser takes for the published one, with the files of the test server; the events are caught. */
async function openPublic({ nav, block = false } = {}) {
  const events = [];
  const foreign = [];
  const ctx = await t.browser.newContext({ serviceWorkers: 'block', permissions: ['microphone'] });
  if (nav) await ctx.addInitScript(nav);
  await ctx.addInitScript(() => { localStorage.setItem('cw.setup', '1'); localStorage.setItem('cw.lang', 'pl'); });
  await ctx.route('**/*', async (route) => {
    const request = route.request();
    const url = new URL(request.url());
    if (url.href === USAGE_URL) {
      events.push({ ...JSON.parse(Buffer.from(request.postData(), 'base64').toString()), headers: await request.allHeaders() });
      return block ? route.abort('blockedbyclient') : route.fulfill({ status: 200, body: '{"status":1}', headers: { 'access-control-allow-origin': '*' } });
    }
    if (url.hostname !== USAGE_HOST) {
      foreign.push(url.href);
      return route.abort();
    }
    const base = t.server.url.replace(/\/$/, '');
    return route.fulfill({ response: await route.fetch({ url: base + url.pathname.replace('/modern-cw-decoder', '') + url.search }) });
  });
  const page = await ctx.newPage();
  const errors = [];
  page.on('pageerror', (e) => errors.push(e.message));
  await page.goto(`https://${USAGE_HOST}/modern-cw-decoder/?nosw=1`);
  await page.waitForFunction(() => window.__cw?.loaded, null, { timeout: 60000 });
  return { page, ctx, events, foreign, errors };
}
/** Closes a page of `openPublic`; a file that is still on its way (the wasm of the second worker) is let go. */
const close = async (ctx) => { await ctx.unrouteAll({ behavior: 'ignoreErrors' }); await ctx.close(); };
const until = async (ok) => { for (let i = 0; i < 100 && !ok(); i++) await new Promise((r) => setTimeout(r, 50)); };
const names = (events) => events.map((e) => e.event).join();
const run = async (page, want) => {
  await page.evaluate(() => document.getElementById('run-btn').click());
  await page.waitForFunction((s) => window.__cw.state === s, want, { timeout: 60000 });
};

{
  const { page, ctx, events, foreign, errors } = await openPublic();
  await until(() => events.length >= 1);
  check('the visit is counted once, with the language', names(events) === '$pageview' && events[0].properties.lang === 'pl', names(events));
  check('no cookie and no address of the page goes with it', !events[0].headers.cookie && !events[0].headers.referer, JSON.stringify(events[0].headers));
  await page.click('#settings-btn');
  await page.click('#tab-btn-session');
  check('the switch is shown and on', (await page.isVisible('#usage-check')) && (await page.isChecked('#usage-check')));
  await page.waitForTimeout(400);
  if (SHOTS) await page.screenshot({ path: `${SHOTS}/usage-switch.png` });
  await page.click('#settings-close');
  await run(page, 'running');
  await run(page, 'idle');
  await until(() => events.length >= 3);
  const [, began, ended] = events;
  check('the start and the end of a decoding are counted', names(events) === '$pageview,decode_start,decode_end', names(events));
  check('... with the source, the decoder, the mode, the version and the model', began?.properties.source === 'sound_card' && began.properties.decoder === 'neural' && began.properties.mode && began.properties.version && /^cw-v1/.test(began.properties.model), JSON.stringify(began?.properties));
  check('... and the range of the time', ended?.properties.minutes === '<1' && ended.properties.source === 'sound_card', JSON.stringify(ended?.properties));
  await run(page, 'running');
  await until(() => events.length >= 4);
  await page.evaluate(() => window.dispatchEvent(new Event('pagehide')));
  await until(() => events.length >= 5);
  check('a page that closes while it decodes counts the end', names(events.slice(3)) === 'decode_start,decode_end', names(events));
  await run(page, 'idle');
  await page.evaluate(async () => {
    document.getElementById('tutorial-btn')?.click();
  });
  if (await page.isVisible('#tut-next')) {
    await page.click('#tut-next');
    await page.click('#tut-check');
    await page.click('#tut-back'); // before the sound card has started
    await page.waitForFunction(() => !window.__cw.levelCheckStarts && window.__cw.state !== 'starting', null, { timeout: 60000 });
    await page.click('#tut-skip');
    if (await page.evaluate(() => window.__cw.state === 'running')) await run(page, 'idle');
    await page.waitForFunction(() => window.__cw.state === 'idle');
    check('the level check of the tutorial is not counted, also when its step was left', events.length === 5, names(events));
  } else check('the tutorial opens', false);
  const other = await ctx.newPage();
  await other.goto(page.url());
  await other.waitForFunction(() => window.__cw?.loaded, null, { timeout: 60000 });
  await until(() => events.length >= 6);
  await other.evaluate(() => document.getElementById('usage-check').click());
  await page.waitForFunction(() => !document.getElementById('usage-check').checked, null, { timeout: 5000 });
  check('the switch in one tab acts in the others', names(events.slice(5)) === '$pageview', names(events));
  await other.close();

  await run(page, 'running');
  await run(page, 'idle');
  await page.reload();
  await page.waitForFunction(() => window.__cw?.loaded, null, { timeout: 60000 });
  await page.waitForTimeout(300);
  check('switched off: nothing more is sent, also after a reload', events.length === 6 && !(await page.isChecked('#usage-check')), names(events));
  check('nothing else is asked for from another address, and nothing is stored but the choice', foreign.length === 0 && (await ctx.cookies()).length === 0 && !(await page.evaluate((id) => JSON.stringify(localStorage).includes(id), events[0].distinct_id)), foreign.join(' '));
  check('no error in the page', errors.length === 0, errors.join(' | '));
  await close(ctx);
}
{
  const { page, ctx, events } = await openPublic({ nav: () => Object.defineProperty(Navigator.prototype, 'globalPrivacyControl', { get: () => true, configurable: true }) });
  await page.waitForTimeout(300);
  check('a browser that asks not to be tracked is not counted, and the switch says so', events.length === 0 && !(await page.isChecked('#usage-check')));
  await close(ctx);
}
{
  const { page, ctx, events, errors } = await openPublic({ block: true });
  await until(() => events.length >= 1);
  await run(page, 'running');
  await run(page, 'idle');
  check('an ad blocker changes nothing in the page', errors.length === 0 && (await page.isHidden('#error-banner')), errors.join(' | '));
  await close(ctx);
}
{
  const page = await t.open({ permissions: ['microphone'] });
  const foreign = [];
  page.on('request', (r) => { if (!r.url().startsWith(t.server.url)) foreign.push(r.url()); });
  await page.reload();
  await page.waitForFunction(() => window.__cw?.loaded, null, { timeout: 60000 });
  await run(page, 'running');
  await run(page, 'idle');
  await page.click('#settings-btn');
  await page.click('#tab-btn-session');
  check('a local copy sends nothing and shows no switch', foreign.filter((u) => u.startsWith('http')).length === 0 && (await page.isHidden('#usage-field')), foreign.join(' '));
}
await t.finish();
