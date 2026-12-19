// The bar's conformance vectors are what the page measures and chooses now: a quick subset (English, Polish, Russian, German; all widths
// and states) is recorded again and compared with the accepted variant files of this platform (bar-vectors.mjs ACCEPTED_FILES): the
// the reference machine (testdata/ui/bar-vectors.json), the cloud sandbox (bar-vectors-cloud.json, its fonts) or, on Windows, only
// bar-vectors-windows.json. The recording must match ONE file completely; rows are never taken from different files.
// The Rust side is `cargo test -p cw-app bar_plan_matches_the_pages_vectors`. Regenerate with `node tools/web/bar-vectors.mjs --write`
// (or BAR_VECTORS_FILE=<file> for a new variant).
// usage: node tools/web/test-bar-vectors.mjs (after tools/web/build.sh); BAR_VECTORS_ALL=1 checks all languages
import fs from 'node:fs';
import path from 'node:path';
import { record, ACCEPTED_FILES, CODES } from './bar-vectors.mjs';
import { root } from './harness.mjs';

const codes = process.env.BAR_VECTORS_ALL ? CODES : ['en', 'pl', 'ru', 'de'];
const now = await record({ codes });
const keys = Object.keys(now);

// the rows of one accepted file that differ from the recording (a key missing from the file counts as a difference)
const compare = (committed) => {
  const bad = [];
  for (const k of keys) {
    const c = committed[k];
    if (!c) bad.push(`${k}: not in the file`);
    else if (JSON.stringify(c) !== JSON.stringify(now[k])) bad.push(`${k}: ${JSON.stringify(c.plan)} ${JSON.stringify(now[k].plan)}`);
  }
  return bad;
};

const files = ACCEPTED_FILES.filter((f) => fs.existsSync(path.join(root, f)));
const results = files.map((f) => {
  const committed = JSON.parse(fs.readFileSync(path.join(root, f), 'utf8')).rows;
  return { file: f, bad: compare(committed) };
});
console.log(`${keys.length} cases compared; accepted files on this platform: ${files.length ? files.join(', ') : '(none)'}`);

const matched = results.find((r) => r.bad.length === 0);
if (matched) {
  console.log(`MATCHED ${matched.file}`);
  console.log('ALL PASS (bar-vectors)');
  process.exit(0);
}

// no file matches completely: show the closest one (the fewest differing rows) and how to record a variant
const closest = results.reduce((a, b) => (b.bad.length < a.bad.length ? b : a), results[0] ?? { file: '(none)', bad: keys.map((k) => `${k}: not in any file`) });
console.log(`closest file: ${closest.file} (${closest.bad.length} of ${keys.length} rows differ)`);
for (const b of closest.bad.slice(0, 20)) console.log('FAIL', b);
console.log(`FAILED (bar-vectors): the recording matches none of ${ACCEPTED_FILES.join(', ')}.`);
console.log('If this environment has its own fonts, record a new variant:');
console.log('  BAR_VECTORS_FILE=testdata/ui/<name>.json node tools/web/bar-vectors.mjs --write');
console.log('  and add <name>.json to ACCEPTED_FILES in tools/web/bar-vectors.mjs.');
console.log('Otherwise run node tools/web/bar-vectors.mjs --write on the machine whose fonts are right, and commit the file.');
process.exit(1);
