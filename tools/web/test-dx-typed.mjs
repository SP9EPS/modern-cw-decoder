// T67.51: a text in the field of the DX callsign that is no callsign (`7030`) used to refuse every Start, in every area, also after a reload. It is not used now,
// as in the program, and the card says so. usage: node tools/web/test-dx-typed.mjs (after build.sh)
import { start } from './harness.mjs';
import { validDxCall } from '../../web/settings.js';

const t = await start('dx-typed');
const { check } = t;
// the rule of `cw_lang::profile::valid_call`
for (const [call, ok] of [['3Y0J', true], ['SP9XYZ/P', true], ['K1A', true], ['', false], ['7030', false], ['K1', false], ['ABC', false], ['/K1ABC', false], ['K1ABC/', false], ['14025,3', false], ['K1ABCDEFGHIJKLM', false]]) check(`"${call}" ${ok ? 'can' : 'cannot'} be a DX callsign`, validDxCall(call) === ok);

const page = await t.open({ storage: { ws: 'dx' }, lang: 'en', defaults: true });
const type = async (text) => {
  await page.fill('#dx-call-input', text);
  await page.press('#dx-call-input', 'Tab');
};
const sent = () => page.evaluate(() => ({ dx: window.__cwTest.config().dx_call, profile: window.__cwTest.config().context?.profile, watch: window.__cwTest.watchList() }));
const starts = async (name) => {
  const text = await page.feed('cq', { context: true }).then(() => page.evaluate(() => window.__cwTest.text()), (e) => `refused: ${e.message}`);
  check(name, text.includes('SP9ABC'), text.slice(0, 200));
};
await type('7030');
check('the card says that the text is not used', (await page.textContent('#dx-call-error')) === '"7030" does not look like a callsign; DX profile without a callsign' && (await page.getAttribute('#dx-call-input', 'aria-invalid')) === 'true');
const got = await sent();
check('the decoder does not get it, neither in the profile nor as a watched callsign', got.dx === null && got.profile?.Dx.dx_call === null && got.watch.length === 0, JSON.stringify(got));
await starts('a session starts with it in the DX area');
await page.reload();
await page.waitForFunction(() => window.__cw && window.__cw.loaded, null, { timeout: 30000 });
check('after a reload the text and the note are there', (await page.inputValue('#dx-call-input')) === '7030' && (await page.isVisible('#dx-call-error')));
await page.click('#ws-ragchew-btn');
await starts('a session starts with it in another area');
await page.click('#ws-dx-btn');
await type('3y0j');
check('a callsign is used and the note goes', (await page.isHidden('#dx-call-error')) && (await sent()).dx === '3Y0J' && (await page.getAttribute('#dx-call-input', 'aria-invalid')) === null);
check('no page errors', page.errors.length === 0, page.errors.join(' | '));
// the tone field of RTTY, emptied and left with Enter, stayed empty while the decoder kept the old tone
const tones = await t.open({ lang: 'en' });
await tones.click('#mode-rtty-btn');
const mark = await tones.inputValue('#freq-input');
await tones.fill('#freq-input', '');
await tones.press('#freq-input', 'Enter');
await tones.evaluate(() => document.activeElement.blur());
check('the emptied tone field of RTTY shows the mark in force again', mark !== '' && (await tones.inputValue('#freq-input')) === mark, await tones.inputValue('#freq-input'));
await t.finish();
