// T67.45: where the picture of a contest text begins a new line (web/lines.js, the twin of cw_lang::lines), by the vectors that both read.
// usage: node tools/web/test-lines.mjs
import fs from 'node:fs';
import { lineStarts } from '../../web/lines.js';

let failed = 0;
for (const c of JSON.parse(fs.readFileSync(new URL('../../testdata/ui/line-vectors.json', import.meta.url), 'utf8')).cases) {
  const got = JSON.stringify(lineStarts(c.chars, c.turns, c.open));
  const ok = got === JSON.stringify(c.starts);
  console.log(`${ok ? 'PASS' : 'FAIL'} ${c.what}${ok ? '' : ` ${got}`}`);
  if (!ok) failed++;
}
console.log(failed ? `${failed} FAILED (lines)` : 'ALL PASS (lines)');
process.exit(failed ? 1 : 0);
