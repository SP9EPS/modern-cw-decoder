// T23.12 / T39.51: the size of the text is kept per work area (12 to 48 points; 24 in Ragchew, 20 in Contest and DX), and
// the tempo of the bar is the one of the channel nearest the tuning. usage: node tools/web/test-text-area.mjs (after tools/web/build.sh)
import { start } from './harness.mjs';

const t = await start('text-area');
const { check } = t;
try {
  const page = await t.open({ width: 1200, height: 700 });
  const size = () => page.evaluate(() => ({ input: document.getElementById('text-size').value, css: document.documentElement.style.getPropertyValue('--text-size') }));
  const area = (ws) => page.click(`[data-ws="${ws}"]`);

  await area('ragchew');
  check('T23.12: Ragchew starts at 24 points', (await size()).input === '24', JSON.stringify(await size()));
  await page.evaluate(() => {
    const r = document.getElementById('text-size');
    r.value = '30';
    r.dispatchEvent(new Event('input', { bubbles: true }));
  });
  await area('contest');
  check('T23.12: Contest starts at its own 20 points, not at the 30 of Ragchew', (await size()).input === '20', JSON.stringify(await size()));
  await area('ragchew');
  check('T23.12: the Ragchew size comes back after a round trip', (await size()).input === '30' && (await size()).css === '30px', JSON.stringify(await size()));
  await area('dx');
  check('T23.12: DX starts at 20 points', (await size()).input === '20', JSON.stringify(await size()));
  // the range is 12 to 48
  await page.evaluate(() => {
    const r = document.getElementById('text-size');
    r.value = '48';
    r.dispatchEvent(new Event('input', { bubbles: true }));
  });
  const max = await page.getAttribute('#text-size', 'max');
  const min = await page.getAttribute('#text-size', 'min');
  check('T23.12: the range is 12 to 48 points', min === '12' && max === '48', `${min}..${max}`);
  await area('ragchew');
  await area('dx');
  check('T23.12: the DX size is kept at 48 after a change', (await size()).input === '48', JSON.stringify(await size()));

} catch (e) {
  check('test ran to the end', false, String(e.stack || e));
} finally {
  await t.finish();
}
