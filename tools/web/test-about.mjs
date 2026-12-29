// The About tab of the Settings: content, links, Ctrl+F1, Esc, the empty Buy Me a Coffee stub. usage: node tools/web/test-about.mjs
import fs from 'node:fs';
import path from 'node:path';
import { start } from './harness.mjs';
import { openSettings, closeSettings } from './ui.mjs';
import { tempDir } from './tmp.mjs';

const t = await start('about');
const { check } = t;
try {
  const page = await t.open({ width: 1200, height: 700 });
  check('the Settings are closed at first', !(await page.isVisible('#settings-dialog')));
  check('there is no separate About window', (await page.$('#about-dialog')) === null && (await page.$('#about-btn')) === null);
  await openSettings(page, 'about');
  check('the About tab is one of the Settings tabs and opens them', await page.isVisible('#tab-about'));
  const links = await page.$$eval('#tab-about a[href]', (as) => as.filter((a) => !a.hidden).map((a) => [a.getAttribute('href'), a.target, a.rel]));
  const hrefs = links.map((l) => l[0]);
  check('author link to QRZ', hrefs.includes('https://www.qrz.com/db/SP9EPS'), JSON.stringify(hrefs));
  check('mailto link', hrefs.includes('mailto:sp9eps@interia.pl'));
  check('licence link to the LICENSE file', hrefs.some((h) => h.endsWith('/blob/main/LICENSE')));
  check('repository link', hrefs.includes('https://github.com/SP9EPS/modern-cw-decoder'));
  check('web links open in a new tab without opener', links.filter((l) => l[0].startsWith('https:')).every((l) => l[1] === '_blank' && l[2].includes('noopener')));
  check('links to the two description pages, in a new tab without opener', ['morse-code-decoder/', 'dekoder-cw/'].every((h) => links.some((l) => l[0] === h && l[1] === '_blank' && l[2].includes('noopener'))), JSON.stringify(links));
  check('the Buy Me a Coffee button is hidden while the address is empty', !(await page.isVisible('#about-coffee')));
  const name = await page.textContent('#about-name');
  check('the name line shows the program', name.includes('Modern CW Decoder'), name);
  // T-R10: the callsign database (its release from the book the page carries, bundled at build) and the acknowledgements
  const scpLink = await page.$eval('#about-scp a', (a) => [a.getAttribute('href'), a.textContent, a.target, a.rel].join('|'));
  check('callsign database: the link to supercheckpartial.com with its name, in a new tab', scpLink === 'https://supercheckpartial.com|Super Check Partial|_blank|noopener', scpLink);
  const scpLine = await page.textContent('#about-scp');
  check('callsign database: the line gives the release of the bundled book', /^Super Check Partial \(supercheckpartial\.com\), wydanie \d{4}\.\d{2}\.\d{2}$/.test(scpLine), scpLine);
  const rbnLink = await page.$eval('#about-data a', (a) => [a.getAttribute('href'), a.textContent, a.target, a.rel].join('|'));
  check('acknowledgements: the link to reversebeacon.net, in a new tab', rbnLink === 'https://www.reversebeacon.net|reversebeacon.net|_blank|noopener', rbnLink);
  const rbnText = await page.textContent('#about-data');
  check('acknowledgements: the Polish sentence with the link', rbnText === 'Przy tworzeniu dekodera użyto danych Reverse Beacon Network (reversebeacon.net). Z jej spotów z okresu 15 października – 25 listopada 2026 powstała lista znaków ze zwykłego ruchu.', rbnText);
  check('the labels of the two rows', (await page.textContent('#tab-about dt[data-i18n="about_scp_label"]')) === 'Baza znaków' && (await page.textContent('#tab-about dt[data-i18n="about_data_label"]')) === 'Podziękowania');
  // a book chosen by the user: its release is the one in its header; without the line the domain alone, and no note (the book is loaded)
  const dir = tempDir('cw-about-');
  const withRelease = path.join(dir, 'with-release.scp');
  const withoutRelease = path.join(dir, 'without-release.scp');
  fs.writeFileSync(withRelease, '!!Order,1,1\r\n#\r\n# Super Check Partial\r\n# Release 2026.12.04\r\nSP9ABC\r\n');
  fs.writeFileSync(withoutRelease, '# fixture\nSP1QXA\n');
  const waitLine = (want) => page.waitForFunction((w) => document.querySelector('#about-scp')?.textContent === w, want, { timeout: 15000 }).then(() => true, () => false);
  // the answer of the worker about the book comes while somebody stands on the link of that line: only the text around it changes
  const isOnLink = () => page.evaluate(() => document.activeElement === document.querySelector('#about-scp a'));
  await page.focus('#about-scp a');
  await page.setInputFiles('#scp-file', withRelease);
  check('a chosen book: its release is shown', await waitLine('Super Check Partial (supercheckpartial.com), wydanie 2026.12.04'), await page.textContent('#about-scp'));
  check('the link keeps the focus when its line gets a new text', await isOnLink());
  await page.setInputFiles('#scp-file', withoutRelease);
  check('a chosen book without a release line: the domain only', await waitLine('Super Check Partial (supercheckpartial.com)'), await page.textContent('#about-scp'));
  check('the button "Pokaż samouczek ponownie" is in the About tab', (await page.isVisible('#tab-about #tutorial-btn')) && (await page.textContent('#tutorial-btn')) === 'Pokaż samouczek ponownie');
  const link = await page.evaluate(() => { const a = document.querySelector('#tab-about a[href]'); return [getComputedStyle(a).color, getComputedStyle(document.documentElement).getPropertyValue('--call').trim()]; });
  check('I8: links are the colour of callsigns, not the browser purple', link[0] === `rgb(${[1, 3, 5].map((i) => parseInt(link[1].slice(i, i + 2), 16)).join(', ')})`, JSON.stringify(link));
  await page.keyboard.press('Escape');
  check('Esc closes the Settings', !(await page.isVisible('#settings-dialog')));
  await page.keyboard.press('Control+F1');
  check('Ctrl+F1 opens the Settings on the About tab', (await page.isVisible('#settings-dialog')) && (await page.isVisible('#tab-about')));
  await page.keyboard.press('Control+F1');
  check('Ctrl+F1 closes them', !(await page.isVisible('#settings-dialog')));
  await closeSettings(page);
  check('no version line in a tab', (await page.$$eval('.tab-panel .about-line, .tab-panel .version', (e) => e.length)) === 0);
  check('no page errors', page.errors.length === 0, page.errors.join('|'));
} catch (e) {
  console.log('FAIL exception', e);
  process.exitCode = 1;
}
await t.finish();
