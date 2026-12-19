// The About tab's pure lines (web/about.js, T-R10) with the program's texts: the release of a loaded book, the note when no
// book is loaded, the acknowledgements split at their link, and the same wording in every language of the page.
// No browser needed. usage: node tools/web/test-about-lines.mjs
import { STRINGS, LANGUAGES, text } from '../../web/strings.js';
import { scpLine, splitAtLink, SCP_NAME, SCP_URL, RBN_URL } from '../../web/about.js';

let failed = 0;
function check(name, ok, detail = '') {
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${name}${ok || !detail ? '' : `: ${detail}`}`);
  if (!ok) failed += 1;
}

const en = (k, ...a) => text('en', k, ...a);
const pl = (k, ...a) => text('pl', k, ...a);
check('a loaded book with a release: the release follows the domain', scpLine(en, '2026.12.04', true) === 'Super Check Partial (supercheckpartial.com), release 2026.12.04', scpLine(en, '2026.12.04', true));
check('the Polish line says "wydanie"', scpLine(pl, '2026.12.04', true) === 'Super Check Partial (supercheckpartial.com), wydanie 2026.12.04', scpLine(pl, '2026.12.04', true));
check('a loaded book without a release line: the domain only', scpLine(en, null, true) === 'Super Check Partial (supercheckpartial.com)');
check('no book: the note "not loaded", and the release is not used', scpLine(en, '2026.12.04', false) === 'Super Check Partial (supercheckpartial.com), not loaded', scpLine(en, '2026.12.04', false));
check('no book, Polish: "nie wczytano"', scpLine(pl, null, false) === 'Super Check Partial (supercheckpartial.com), nie wczytano');
check('the acknowledgements split at the link', JSON.stringify(splitAtLink('Reverse Beacon Network data ({}) was used.')) === JSON.stringify(['Reverse Beacon Network data (', ') was used.']));
check('a text without the link place is all before it', JSON.stringify(splitAtLink('no link')) === JSON.stringify(['no link', '']));
check('the addresses are the ones of the review', SCP_NAME === 'Super Check Partial' && SCP_URL === 'https://supercheckpartial.com' && RBN_URL === 'https://www.reversebeacon.net');

// every language of the page has the place of the release and of the link, and the release line keeps the value
const tables = { ...STRINGS };
for (const { code } of LANGUAGES) if (!tables[code]) tables[code] = (await import(`../../web/lang/${code}.js`)).default;
let bad = [];
for (const code of Object.keys(tables)) {
  const tr = (k, ...a) => text(code, k, ...a);
  const ok = (tables[code].about_rbn.match(/\{\}/g) ?? []).length === 1
    && (tables[code].about_scp_release.match(/\{\}/g) ?? []).length === 1
    && scpLine(tr, '2026.12.04', true).endsWith('2026.12.04')
    && scpLine(tr, null, false).startsWith(`${SCP_NAME} (supercheckpartial.com)`);
  if (!ok) bad.push(code);
}
check(`every language of the page: one link place, the release at the end (${Object.keys(tables).length} languages)`, bad.length === 0, bad.join());

if (failed) {
  console.log(`${failed} failed`);
  process.exitCode = 1;
} else {
  console.log('all ok');
}
