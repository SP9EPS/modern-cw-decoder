// T39.44: a model that does not load (404 on the model files): the state says "Loading failed" (Błąd wczytywania),
// Start is off and the error is in the banner. usage: node tools/web/test-load-error.mjs (after build.sh)
import { start } from './harness.mjs';

const t = await start('load-error');
const { check } = t;
try {
  const ctx = await t.browser.newContext({ viewport: { width: 1200, height: 700 }, deviceScaleFactor: 1 });
  await ctx.addInitScript(() => {
    try {
      localStorage.setItem('cw.setup', '1');
      localStorage.setItem('cw.lang', 'pl');
      localStorage.setItem('cw.theme', 'dark');
      localStorage.setItem('cw.context', '0');
    } catch {}
  });
  const page = await ctx.newPage();
  const errors = [];
  page.on('pageerror', (e) => errors.push(e.message));
  await page.route('**/dist/models/**', (route) => route.fulfill({ status: 404, body: 'not found' }));
  await page.route('**/models/**', (route) => route.fulfill({ status: 404, body: 'not found' }));
  await page.goto(`${t.server.url}?nosw=1`);
  await page.waitForFunction(() => document.getElementById('status-state')?.textContent === 'Błąd wczytywania', null, { timeout: 30000 }).catch(() => {});
  const state = await page.evaluate(() => document.getElementById('status-state')?.textContent);
  check('a model that does not load shows "Błąd wczytywania" in the status', state === 'Błąd wczytywania', JSON.stringify(state));
  const run = await page.evaluate(() => document.getElementById('run-btn').disabled);
  check('Start is off after a failed load', run === true, String(run));
  const banner = await page.evaluate(() => {
    const el = document.getElementById('error-banner');
    return { hidden: el.hidden, text: el.textContent };
  });
  check('the error is in the banner', banner.hidden === false && banner.text.length > 0, JSON.stringify(banner).slice(0, 120));
  // S-7: the banner has the action "Spróbuj ponownie" (the page loads again), and Esc puts the banner away
  const retry = await page.evaluate(() => { const b = document.querySelector('#error-banner button'); return b ? b.textContent : null; });
  check('the banner of a model that does not load has the action "Spróbuj ponownie"', retry === 'Spróbuj ponownie', String(retry));
  await page.keyboard.press('Escape');
  const after = await page.evaluate(() => document.getElementById('error-banner').hidden);
  check('Esc puts the error banner away', after === true, String(after));
  check('no uncaught page error', errors.length === 0, JSON.stringify(errors.slice(0, 2)));
  await ctx.close();
} catch (err) {
  check('the test ran to the end', false, String(err && err.message));
} finally {
  await t.finish();
}
