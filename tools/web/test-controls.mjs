// The choice lists that the desktop program shows as groups of buttons are groups of buttons on the page too
//: decoder, input channel, RTTY shift and rate, waterfall range, marking,
// alternatives, theme (the language is a list of sixteen). usage: node tools/web/test-controls.mjs
import { start } from './harness.mjs';
import { openSettings, closeSettings, openAdvanced, choose } from './ui.mjs';

const t = await start('controls');
const { check } = t;
const IDS = ['decoder-select', 'input-channel', 'rtty-shift-preset', 'rtty-baud-preset', 'wf-span', 'wf-orient', 'rig-source', 'marking-select', 'alt-select', 'theme-select'];

/** The state of a group: the pressed button's value and how many buttons it has. */
const state = (page, id) => page.evaluate((sel) => {
  const g = document.getElementById(`${sel}-seg`);
  const pressed = [...g.querySelectorAll('button')].filter((b) => b.getAttribute('aria-pressed') === 'true' && !b.hidden).map((b) => b.dataset.value);
  return { pressed, count: [...g.querySelectorAll('button')].filter((b) => !b.hidden).length, role: g.getAttribute('role'), label: g.getAttribute('aria-label'), tag: g.tagName, kinds: [...g.children].map((b) => b.tagName + b.type) };
}, id);

try {
  const page = await t.open({ width: 1200, height: 700 });
  const all = await page.evaluate((ids) => ids.map((id) => ({ id, selectHidden: document.getElementById(id).hidden, group: !!document.getElementById(`${id}-seg`) })), IDS);
  check('every list of the program\'s button groups has a group of buttons and no visible select', all.every((x) => x.selectHidden && x.group), JSON.stringify(all));

  // decoder (Decoder tab): the group is a group of real buttons with the chosen one pressed
  await openSettings(page, 'decoder');
  let s = await state(page, 'decoder-select');
  check('decoder: two buttons, the neural one pressed, a group with the name of the list', s.count === 2 && s.pressed.join() === 'neural' && s.role === 'group' && s.label === 'Dekoder' && s.kinds.every((k) => k === 'BUTTONbutton'), JSON.stringify(s));
  await choose(page, '#decoder-select', 'classic');
  s = await state(page, 'decoder-select');
  check('decoder: a click chooses, the select and the storage follow', s.pressed.join() === 'classic' && (await page.inputValue('#decoder-select')) === 'classic' && (await page.evaluate(() => localStorage.getItem('cw.decoder'))) === 'classic');
  await page.evaluate(() => { document.getElementById('decoder-select').value = 'neural'; });
  s = await state(page, 'decoder-select');
  check('decoder: a value set by the page moves the pressed button', s.pressed.join() === 'neural');

  // the keyboard (U3): one Tab stop per group (the chosen button), the arrows choose inside the group, Space and Enter press
  const stops = await page.evaluate(() => [...document.querySelectorAll('.segmented')].map((g) => ({ id: g.id, stops: [...g.querySelectorAll('button')].filter((b) => !b.hidden && !b.disabled && b.tabIndex === 0).length, buttons: [...g.querySelectorAll('button')].filter((b) => !b.hidden && !b.disabled).length })));  // a group whose buttons are all inactive (the plane of an IQ file, without a file) has no Tab stop
  check('keyboard: every group has exactly one Tab stop', stops.length >= 10 && stops.every((g) => g.stops === (g.buttons > 0 ? 1 : 0)), JSON.stringify(stops.filter((g) => g.stops !== (g.buttons > 0 ? 1 : 0))) + ' of ' + stops.length);
  await page.focus('#decoder-select-seg [data-value="neural"]');
  await page.keyboard.press('Tab');
  check('keyboard: Tab leaves the group (it does not visit the other button)', (await page.evaluate(() => document.activeElement.closest('#decoder-select-seg'))) === null);
  await page.focus('#decoder-select-seg [data-value="neural"]');
  const freq0 = await page.inputValue('#freq-input');
  await page.keyboard.press('ArrowRight');
  check('keyboard: ArrowRight chooses the next button and moves the focus to it', (await page.inputValue('#decoder-select')) === 'classic' && (await page.evaluate(() => document.activeElement.dataset.value)) === 'classic' && (await state(page, 'decoder-select')).pressed.join() === 'classic');
  check('keyboard: ... and does not tune the frequency', (await page.inputValue('#freq-input')) === freq0);
  check('keyboard: the Tab stop follows the choice', (await page.evaluate(() => document.querySelector('#decoder-select-seg [data-value="classic"]').tabIndex)) === 0 && (await page.evaluate(() => document.querySelector('#decoder-select-seg [data-value="neural"]').tabIndex)) === -1);
  await page.keyboard.press('ArrowRight');
  check('keyboard: it wraps round to the first button', (await page.inputValue('#decoder-select')) === 'neural');
  await page.keyboard.press('ArrowLeft');
  check('keyboard: ArrowLeft goes back', (await page.inputValue('#decoder-select')) === 'classic');
  await page.keyboard.press('Home');
  check('keyboard: Home chooses the first button, End the last', (await page.inputValue('#decoder-select')) === 'neural' && (await (async () => { await page.keyboard.press('End'); return page.inputValue('#decoder-select'); })()) === 'classic');
  await page.focus('#decoder-select-seg [data-value="neural"]');
  await page.keyboard.press('Enter');
  check('keyboard: Enter chooses too', (await page.inputValue('#decoder-select')) === 'neural');
  await page.focus('#decoder-select-seg [data-value="classic"]');
  await page.keyboard.press('Space');
  check('keyboard: Space chooses', (await page.inputValue('#decoder-select')) === 'classic');
  await choose(page, '#decoder-select', 'neural');
  // the groups of the bar: the same
  await closeSettings(page);
  await page.focus('#mode-one-btn');
  await page.keyboard.press('ArrowRight');
  check('keyboard: in the bar ArrowRight goes from One to All', (await page.getAttribute('#mode-many-btn', 'aria-pressed')) === 'true' && (await page.evaluate(() => document.activeElement.id)) === 'mode-many-btn');
  await page.keyboard.press('ArrowLeft');
  check('keyboard: ... and back; the frequency is not touched', (await page.getAttribute('#mode-one-btn', 'aria-pressed')) === 'true' && (await page.inputValue('#freq-input')) === freq0);
  // T39.61: the CW tone field takes 200-3500 Hz; a typed value outside is refused with a note and the old tuning stays
  const typeTone = async (v) => { await page.fill('#freq-input', v); await page.dispatchEvent('#freq-input', 'change'); };
  await typeTone('3400');
  check('tone: 3400 Hz is taken (the range is 200-3500 Hz)', (await page.inputValue('#freq-input')) === '3400' && (await page.getAttribute('#freq-input', 'max')) === '3500' && (await page.getAttribute('#freq-input', 'min')) === '200');
  await typeTone('5000');
  check('tone: 5000 Hz is refused, the old tuning stays and the status note names the range', (await page.inputValue('#freq-input')) === '3400' && (await page.textContent('#status-note')).includes('200–3500') && (await page.textContent('#status-note')).includes('zostaje 3400 Hz'), await page.textContent('#status-note'));
  check('tone: the note is read out (a polite live region)', (await page.getAttribute('#status-note', 'aria-live')) === 'polite');
  check('tone: the field takes any whole number when typed (step any), the arrows step by 10', (await page.getAttribute('#freq-input', 'step')) === 'any');
  await typeTone('1500');
  check('tone: the note of a refused tone goes when the next tuning is taken', (await page.textContent('#status-note')) === '' && (await page.inputValue('#freq-input')) === '1500', await page.textContent('#status-note'));
  await typeTone('3400');
  await typeTone('150');
  check('tone: 150 Hz is refused too', (await page.inputValue('#freq-input')) === '3400');
  await typeTone('');
  check('tone: an empty field is a refused value (the old tuning stays, no retune to 600 Hz)', (await page.inputValue('#freq-input')) === '3400' && (await page.evaluate(() => localStorage.getItem('cw.freq'))) === '3400');
  await typeTone('600.5');
  check('tone: a typed 600.5 is rounded to whole Hz (601)', (await page.inputValue('#freq-input')) === '601', await page.inputValue('#freq-input'));
  await typeTone('1e3');
  check('tone: a typed 1e3 is 1000', (await page.inputValue('#freq-input')) === '1000', await page.inputValue('#freq-input'));
  await typeTone('1234');
  check('tone: 1234 Hz (not a multiple of 10) is taken as typed', (await page.inputValue('#freq-input')) === '1234');
  await page.fill('#freq-input', '4000');
  await page.keyboard.press('Escape');
  check('tone: Esc puts the typing away and keeps the tuning', (await page.inputValue('#freq-input')) === '1234');
  await page.focus('#freq-input');
  await page.keyboard.press('ArrowUp');
  check('tone: the arrow in the field steps by 10 Hz', (await page.inputValue('#freq-input')) === '1244', await page.inputValue('#freq-input'));
  await typeTone('3500');
  await page.focus('#freq-input');
  await page.keyboard.press('ArrowUp');
  check('tone: the arrow stops at the edge (3500 Hz stays 3500 Hz)', (await page.inputValue('#freq-input')) === '3500', await page.inputValue('#freq-input'));
  await typeTone('5000');
  await page.evaluate(() => document.getElementById('mode-rtty-btn').click());
  await page.waitForTimeout(200);
  check('tone: the note of a refused tone goes with the change of the receiver', (await page.textContent('#status-note')) === '', await page.textContent('#status-note'));
  await page.evaluate(() => document.getElementById('mode-one-btn').click());
  await page.waitForTimeout(200);
  await typeTone('1500');
  await page.evaluate(() => document.activeElement?.blur());
  await page.keyboard.press('ArrowRight');
  check('tone: the arrow goes past the old 1500 Hz limit', Number(await page.inputValue('#freq-input')) > 1500, await page.inputValue('#freq-input'));
  await typeTone(freq0);
  // a tuning saved with garbage or outside the range is cleaned as the program cleans its saved one
  for (const [saved, want] of [['abc', '600'], ['', '600'], ['9000', '3500'], ['50', '200'], ['1800', '1800']]) {
    const p2 = await t.open({ width: 1200, height: 700, init: `localStorage.setItem('cw.freq', ${JSON.stringify(saved)}); localStorage.setItem('cw.setup', '1');` });
    check(`tone: a saved tuning "${saved}" shows as ${want}`, (await p2.inputValue('#freq-input')) === want, await p2.inputValue('#freq-input'));
    await p2.context().close();
  }
  // the dimmed part of the picture and the note of a tuning beyond the narrow view
  const geo = await page.evaluate(() => window.__cwTest.waterfallInfo()?.geometry);
  check('geometry carries the limits of the tone', geo && geo.tune_min_hz === 200 && geo.tune_max_hz === 3500, JSON.stringify(geo && [geo.tune_min_hz, geo.tune_max_hz]));
  const barStops = await page.evaluate(() => ['ws-group', 'channel-mode'].map((id) => [...document.getElementById(id).querySelectorAll('button')].filter((b) => b.tabIndex === 0).length));
  check('keyboard: the groups of the bar have one Tab stop each', barStops.join() === '1,1', barStops.join());
  await openSettings(page, 'decoder');

  // RTTY presets: five shifts, three rates; "own value" is no button and leaves nothing pressed
  await page.evaluate(() => document.getElementById('mode-rtty-btn').click());
  await openSettings(page, 'decoder');
  s = await state(page, 'rtty-shift-preset');
  check('RTTY shift: five buttons 85 170 200 425 850, 170 pressed', s.count === 5 && s.pressed.join() === '170', JSON.stringify(s));
  await choose(page, '#rtty-shift-preset', '425');
  check('RTTY shift: a click sets the field', (await page.inputValue('#rtty-shift')) === '425' && (await state(page, 'rtty-shift-preset')).pressed.join() === '425');
  await choose(page, '#rtty-shift-preset', '170');
  await openAdvanced(page, 'rtty');
  await page.fill('#rtty-baud', '46');
  await page.dispatchEvent('#rtty-baud', 'change');
  s = await state(page, 'rtty-baud-preset');
  check('RTTY rate: a typed value that is no preset leaves no button pressed', s.count === 3 && s.pressed.length === 0, JSON.stringify(s));
  await choose(page, '#rtty-baud-preset', '45.45');
  check('RTTY rate: a preset button sets it again', (await page.inputValue('#rtty-baud')) === '45,45' && (await state(page, 'rtty-baud-preset')).pressed.join() === '45.45');
  await page.evaluate(() => document.getElementById('mode-one-btn').click());

  // marking: the "own thresholds" button shows only while the thresholds are typed by hand and chooses nothing
  await closeSettings(page);
  await openSettings(page, 'text');
  s = await state(page, 'marking-select');
  check('marking: three presets, "clear" pressed, no own-thresholds button', s.count === 3 && s.pressed.join() === 'strong', JSON.stringify(s));
  await openAdvanced(page, 'text');
  await page.fill('#unc-input', '0.52');
  await page.dispatchEvent('#unc-input', 'change');
  s = await state(page, 'marking-select');
  check('marking: typed thresholds show the own-thresholds button, pressed', s.count === 4 && s.pressed.join() === 'custom', JSON.stringify(s));
  await choose(page, '#marking-select', 'custom');
  check('marking: that button chooses nothing', (await state(page, 'marking-select')).pressed.join() === 'custom');
  await choose(page, '#marking-select', 'strong');
  check('marking: a preset replaces the typed thresholds', (await state(page, 'marking-select')).pressed.join() === 'strong' && (await state(page, 'marking-select')).count === 3);

  // theme and language: the page follows, the labels of the groups follow the language
  await choose(page, '#theme-select', 'night');
  check('theme: five buttons, the click sets the theme', (await state(page, 'theme-select')).count === 5 && (await page.evaluate(() => document.documentElement.dataset.theme)) === 'night');
  await choose(page, '#lang-select', 'en');
  const en = await page.evaluate(() => ({ label: document.getElementById('theme-select-seg').getAttribute('aria-label'), night: document.querySelector('#theme-select-seg [data-value="night"]').textContent, lang: document.documentElement.lang }));
  check('language: the group names and the button texts are in English', en.lang === 'en' && /theme/i.test(en.label) && /night/i.test(en.night), JSON.stringify(en));
  await choose(page, '#lang-select', 'pl');
  await choose(page, '#theme-select', 'dark');

  // a lock on the select (the input choice while a capture runs) locks the buttons
  await page.evaluate(() => { document.getElementById('input-channel').disabled = true; });
  await page.waitForFunction(() => [...document.querySelectorAll('#input-channel-seg button')].every((b) => b.disabled));
  await page.evaluate(() => { document.getElementById('input-channel').disabled = false; });
  await page.waitForFunction(() => [...document.querySelectorAll('#input-channel-seg button')].every((b) => !b.disabled));
  check('a disabled select disables its buttons, and enabled again frees them', true);
  await closeSettings(page);
  check('no page errors', page.errors.length === 0, page.errors.join('|'));
  await page.context().close();

  // a phone: the groups wrap, nothing scrolls sideways
  const phone = await t.open({ width: 360, height: 740 });
  for (const tab of ['audio', 'decoder', 'text']) {
    await openSettings(phone, tab);
    const w = await phone.evaluate(() => ({ doc: document.documentElement.scrollWidth, win: window.innerWidth, dialog: Math.max(...[...document.querySelectorAll('#settings-dialog [role=group]')].map((g) => g.getBoundingClientRect().right)) }));
    check(`phone, ${tab} tab: no horizontal scroll and the groups stay inside the screen`, w.doc <= w.win && w.dialog <= w.win + 1, JSON.stringify(w));
    await closeSettings(phone);
  }
  check('phone: no page errors', phone.errors.length === 0, phone.errors.join('|'));
} catch (e) {
  check('test ran to the end', false, String(e.stack || e));
}
await t.finish();
