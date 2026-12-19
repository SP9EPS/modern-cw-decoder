// T38.11: S&P as SP9XYZ. The CQ station's callsign is not read (`CQ TEST` alone), then the station that ran sends `SP9XYZ 5NN 14` to
// the operator. The run row shows `?` with the operator as the addressee (`do SP9XYZ`, no arrow: T38.12), the report and the field; the caller row
// stays empty. The scene `scene-snp-nocall-tu-8k.wav` adds the operator's own `TU 5NN 15` in the same over: it is no alternative of the
// field (`14`, no `albo`) and changes nothing on the card. The scene `scene-snp-nocall-8k.wav` (no `TU`) gives the same card.
// usage: node tools/web/test-run-addressee.mjs (after tools/web/build.sh)
import { start } from './harness.mjs';

const t = await start('run-addressee');
const { check } = t;
const area = (page, which) =>
  page.evaluate((w) => {
    const x = document.querySelector(`#exchange-fields .xarea.${w}`);
    if (!x) return null;
    return {
      big: [...x.querySelectorAll('.big')].map((e) => e.textContent),
      addressee: x.querySelector('.addressee') ? x.querySelector('.addressee').textContent : null,
      alts: [...x.querySelectorAll('.altval')].map((e) => e.textContent),
      text: x.textContent,
    };
  }, which);

async function scene(clip, label) {
  const page = await t.open({ width: 1200, height: 700, lang: 'pl' });
  await page.evaluate(() => {
    localStorage.setItem('cw.ws', 'contest');
    localStorage.setItem('cw.mycall', 'SP9XYZ');
  });
  await page.reload();
  await page.waitForFunction(() => window.__cw && window.__cw.loaded, null, { timeout: 30000 });
  await page.feed(clip, { config: { mode: 'fixed', freq_hz: 600 } });
  const run = await area(page, 'run');
  check(`T38.11 ${label}: the run row is \`?\` with the report and the field 14 of the exchange`, run !== null && run.big.join() === '?,5NN,14', JSON.stringify(run));
  check(`T38.11 ${label}: the run row names the operator as the addressee (\`do SP9XYZ\`, no arrow: T38.12)`, run !== null && run.addressee === 'do SP9XYZ', JSON.stringify(run));
  check(`T38.11 ${label}: no alternative and no \`albo\` in the run row`, run !== null && run.alts.length === 0 && !run.text.includes('albo'), JSON.stringify(run));
  const caller = await area(page, 'caller');
  check(`T38.11 ${label}: the caller row is empty (no \`? do\` in it)`, caller !== null && caller.big.join() === '–,–,–' && caller.addressee === null, JSON.stringify(caller));
  check(`no page errors (${label})`, page.errors.length === 0, page.errors.join(' | '));
}

try {
  await scene('snpnocalltu', 'with the operator TU over');
  await scene('snpnocall', 'without it');
} catch (e) {
  check('test ran to the end', false, String(e.stack || e));
}
await t.finish();
