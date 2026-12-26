// T39.50 (T23.14): a long reading. At most 3000 rows in the document, the oldest 200 taken out at a time while the view
// is at the bottom, the text of all rows kept in the transcript (copy and download). Also the frame time of appending
// rows with and without the cap, on the page with a long transcript (numbers are printed, not checked).
// usage: node tools/web/test-long-read.mjs (after tools/web/build.sh)
import { start } from './harness.mjs';

const t = await start('long-read');
const { check } = t;
const ROWS = 3200;
try {
  const page = await t.open({ width: 1200, height: 700 });
  // append ROWS rows with a character each, staying at the bottom as the decoder does
  const run = (n, capped) => page.evaluate(
    ({ n, capped }) => {
      const tr = window.__cw.transcript;
      if (!capped) tr.trimDom = () => {};
      const t0 = performance.now();
      for (let i = 0; i < n; i++) {
        const row = tr.newRow(0, i, '12:00:00');
        row.chars.push({ raw: 'E', shown: 'E', conf: 1, time: i, span: Object.assign(document.createElement('span'), { textContent: 'E' }) });
        row.body.append(row.chars[row.chars.length - 1].span);
        row.text += 'E';
        tr.scrollToEnd();
      }
      return (performance.now() - t0) / n;
    },
    { n, capped },
  );
  const msPerRow = await run(ROWS, true);
  const inDom = await page.evaluate(() => window.__cw.transcript.container.querySelectorAll(':scope > .row').length);
  const kept = await page.evaluate(() => window.__cw.transcript.rows.length);
  check('T23.14: at most 3000 rows are in the document after 3200 rows', inDom <= 3000 && inDom >= 2800, `in the document ${inDom}`);
  check('T23.14: the transcript keeps all 3200 rows (the copy and the download have them)', kept === ROWS, `rows ${kept}`);
  const first = await page.evaluate(() => window.__cw.transcript.rows[0].text);
  check('T23.14: the oldest row keeps its text', first === 'E', JSON.stringify(first));
  console.log(`INFO appending with the cap: ${msPerRow.toFixed(3)} ms per row (3200 rows, view at the bottom)`);

  const page2 = await t.open({ width: 1200, height: 700 });
  const uncapped = await page2.evaluate(
    ({ n }) => {
      const tr = window.__cw.transcript;
      tr.trimDom = () => {};
      const t0 = performance.now();
      for (let i = 0; i < n; i++) {
        const row = tr.newRow(0, i, '12:00:00');
        row.text += 'E';
        tr.scrollToEnd();
      }
      return (performance.now() - t0) / n;
    },
    { n: ROWS },
  );
  console.log(`INFO appending without the cap (before): ${uncapped.toFixed(3)} ms per row (3200 rows, view at the bottom)`);
} catch (e) {
  check('test ran to the end', false, String(e.stack || e));
} finally {
  await t.finish();
}
