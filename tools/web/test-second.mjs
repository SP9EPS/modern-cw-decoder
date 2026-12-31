// T67.7: the "Second opinion" on the page: the switch (on by default, kept in `cw.second_opinion`, greyed out with the reason under it, in every area), the
// character model that is read for it (`models/lm-v1.json`, also when the context has the ragchew model), a session with a badly heard transmission (the
// text of the second decoder takes the place of the network's, the changed characters tell in their tip which words stood there), an empty text (a
// small word "noise" with the text in its tip takes its place, inside a line a faint sign; nothing is copied) and a confirmed one (every character certain, no underline, no tip).
// What is underlined and told is checked on the vectors of the program in tools/web/test-diff.mjs.
// usage: node tools/web/test-second.mjs (after tools/web/build.sh)
import { start } from './harness.mjs';
import { openSettings, closeSettings } from './ui.mjs';

const t = await start('second');
const { check } = t;

// what the page tells the worker: the messages 'context' and 'start' (their configuration)
const spy = () => {
  window.__sent = [];
  const post = Worker.prototype.postMessage;
  Worker.prototype.postMessage = function (m, ...rest) {
    if (m && (m.type === 'context' || m.type === 'start')) window.__sent.push(JSON.parse(JSON.stringify({ type: m.type, second: m.second, context: m.config ? m.config.context : undefined })));
    return post.call(this, m, ...rest);
  };
};

const TIP = 'A second decoder reads the text again from the sound when the first one was not sure, and puts in its own reading; with "Revise as it goes" it also rereads all text from straight keys and bugs. Changed letters and digits are underlined; a moved space has no mark. Where nobody was sending, the small word "noise" is left. Behind a CW filter of the receiver narrower than about 150 Hz the first reading stays. CW only. Needs more processor time.';
const HINT = 'A second decoder reads uncertain text again from the sound and corrects it a few seconds later. A callsign outside the database may turn into a similar one that is in it: hover over it or tap it to see the first reading. The callsign list, notes and spots wait for that correction; cards and the alarm do not. N1MM gets only the first reading. On a slow computer, switch it off.';
const CW_ONLY = 'CW only, with the neural decoder (Decoder tab)';

try {
  const page = await t.open({ width: 1200, height: 700, lang: 'en', init: spy });
  const stored = () => page.evaluate(() => localStorage.getItem('cw.second_opinion'));
  const note = () => page.textContent('#second-note');

  // the switch: on by default, after "Revise as it goes"
  await openSettings(page, 'context');
  check('on by default (no saved value)', (await page.isChecked('#second-check')) === true && (await stored()) === null);
  check('the switch stands after "Revise as it goes" and its note', await page.evaluate(() => !!(document.getElementById('rolling-field').compareDocumentPosition(document.getElementById('second-field')) & Node.DOCUMENT_POSITION_FOLLOWING)));
  check('the name of the switch', (await page.textContent('#second-label')).trim() === 'Second opinion', await page.textContent('#second-label'));
  check('greyed out while the context is off, with the reason under it', (await page.isDisabled('#second-check')) && (await note()) === 'switch the context on first' && (await page.isVisible('#second-note')), await note());
  check('... and in its tip', (await page.getAttribute('#second-label', 'title')) === 'switch the context on first');
  await page.check('#context-check');
  check('usable with the context on', await page.isEnabled('#second-check'));
  check('... still on, and nothing is saved before a click', (await page.isChecked('#second-check')) === true && (await stored()) === null);
  check('... the tip is the text of the option', (await page.getAttribute('#second-label', 'title')) === TIP, await page.getAttribute('#second-label', 'title'));
  check('... the standing line under it says what waits for it and what keeps the first reading', (await page.isVisible('#second-note')) && (await note()) === HINT, await note());
  await page.uncheck('#second-check');
  check('switched off: kept as 0, no line under it', (await stored()) === '0' && (await page.isHidden('#second-note')));
  await page.check('#second-check');
  check('switched on: kept as 1', (await stored()) === '1');
  // "Wait longer, correct better" (T74.1b): off by default, under the second opinion, one station in a conversation only
  const laterNote = () => page.textContent('#later-note');
  const laterOff = async (why) => (await page.isDisabled('#later-check')) && (await laterNote()) === why && (await page.isVisible('#later-note')) && (await page.getAttribute('#later-label', 'title')) === why;
  const laterStored = () => page.evaluate(() => localStorage.getItem('cw.later_sound'));
  check('"Wait longer" is off by default, usable, and the line under it says what it does (T67.50: a phone has no tip)', !(await page.isChecked('#later-check')) && (await page.isEnabled('#later-check')) && (await laterStored()) === null && (await page.isVisible('#later-note')) && /^In a conversation with one station/.test(await laterNote()));
  check('... it stands right after the second opinion', await page.evaluate(() => document.getElementById('second-field').nextElementSibling.id === 'later-field'));
  check('... and has its name', (await page.textContent('#later-label')).trim() === 'Wait longer, correct better');
  await page.check('#later-check');
  check('... switched on: kept as 1, the line under it is its tip', (await laterStored()) === '1' && (await laterNote()) === (await page.getAttribute('#later-label', 'title')) && /^In a conversation with one station/.test(await laterNote()), await laterNote());
  const NEEDS = 'switch on "Revise as it goes" and "Second opinion" first';
  for (const id of ['second-check', 'rolling-check']) {
    await page.uncheck(`#${id}`);
    check(`... greyed out without ${id}, with the reason`, await laterOff(NEEDS), await laterNote());
    await page.check(`#${id}`);
  }
  const click = (id) => page.evaluate((i) => document.getElementById(i).click(), id);
  await click('mode-many-btn');
  check('... greyed out while every signal is decoded', await laterOff('works only with "One" chosen on the bar'), await laterNote());
  await click('mode-one-btn');
  await click('ws-dx-btn');
  await openSettings(page, 'context');
  if (!(await page.isChecked('#context-check'))) await page.check('#context-check');
  check('... greyed out outside Ragchew', await laterOff('works in the Ragchew area only; off in Contest and DX'), await laterNote());
  await click('ws-learn-btn');
  await openSettings(page, 'context');
  if (!(await page.isChecked('#context-check'))) await page.check('#context-check');
  check('... and in Learn', await laterOff('works in the Ragchew area only; off in Contest and DX'), await laterNote());
  await click('ws-ragchew-btn');
  await openSettings(page, 'context');
  check('... and its choice stayed', (await page.isEnabled('#later-check')) && (await page.isChecked('#later-check')));
  // the N1MM tab says which reading N1MM gets, while the switch is in force (in a browser that has the serial ports)
  const serial = async (word) => {
    await openSettings(page, 'n1mm');
    const [help, first] = [await page.isVisible('#tnc-help'), await page.isVisible('#tnc-second')];
    const text = await page.textContent('#tnc-second');
    await openSettings(page, 'context');
    return word === undefined ? { help, first, text } : first === (word && help);
  };
  const n1mm = await serial();
  check('the N1MM tab says that N1MM gets the first reading', n1mm.first === n1mm.help && n1mm.text === 'N1MM gets the first reading; the second opinion corrects the text only here.', JSON.stringify(n1mm));
  await page.uncheck('#second-check');
  check('... not with the switch off', await serial(false));
  await page.check('#second-check');
  check('... and again with it on', await serial(true));
  // the classic decoder and RTTY have no second opinion: that is told whether the context is on or not (switching it on would not help)
  const choose = (id, value) => page.evaluate(([i, v]) => { const s = document.getElementById(i); s.value = v; s.dispatchEvent(new Event('change')); }, [id, value]);
  await choose('decoder-select', 'classic');
  check('greyed out with the classic decoder: CW with the neural decoder only', (await page.isDisabled('#second-check')) && (await note()) === CW_ONLY, await note());
  check('... the N1MM tab says nothing of it then', await serial(false));
  const context = (on) => page.evaluate((v) => { const c = document.getElementById('context-check'); c.checked = v; c.dispatchEvent(new Event('change')); }, on);
  await context(false);
  check('... also while the context is off', (await note()) === CW_ONLY, await note());
  await context(true);
  await choose('decoder-select', 'neural');
  check('usable again with the neural decoder', await page.isEnabled('#second-check'));
  await page.evaluate(() => document.getElementById('mode-rtty-btn').click());
  check('greyed out in RTTY with the one sentence for all the switches (T67.33a)', (await page.isDisabled('#second-check')) && (await note()) === 'These switches are for CW only. RTTY has a switch of its own in the Decoder tab.', await note());
  await page.evaluate(() => document.getElementById('mode-one-btn').click());
  check('usable again in CW', await page.isEnabled('#second-check'));
  // an IQ file is decoded without context on this page: the reason of that
  await page.evaluate(() => { window.__cw.iqRun = {}; const c = document.getElementById('context-check'); c.dispatchEvent(new Event('change')); });
  check('greyed out while an IQ file is decoded, with the reason of "Revise as it goes"', (await page.isDisabled('#second-check')) && (await note()) === 'not used while decoding an IQ file', await note());
  await page.evaluate(() => { window.__cw.iqRun = null; document.getElementById('context-check').dispatchEvent(new Event('change')); });
  check('usable again', await page.isEnabled('#second-check'));
  await closeSettings(page);

  // in every area, with and without "Revise as it goes"
  for (const area of ['contest', 'dx', 'learn', 'ragchew']) {
    await page.click(`#ws-${area}-btn`);
    await openSettings(page, 'context');
    // (each area keeps its own switch of the context)
    if (!(await page.isChecked('#context-check'))) await page.check('#context-check');
    const on = await page.isEnabled('#second-check');
    const rolling = await page.isDisabled('#rolling-check');
    check(`${area}: the switch is usable${area === 'ragchew' ? '' : ' ("Revise as it goes" is greyed out there)'}`, on && (area === 'ragchew' ? !rolling : rolling), `${on} ${rolling}`);
    await closeSettings(page);
  }

  // a session with a badly heard transmission: the weak scene. The page asks for the character model and gives the library `second: true`
  await page.evaluate(() => window.__cwTest.feedPcm.length); // (the hook exists)
  await openSettings(page, 'context');
  await page.check('#context-check');
  await closeSettings(page);
  const run = async (clip) => {
    await page.evaluate(() => { window.__sent = []; window.__cw.transcript.clear(); });
    return page.feed(clip, { context: true });
  };
  const withSecond = await run('weak');
  const sent = await page.evaluate(() => window.__sent);
  const ask = sent.find((m) => m.type === 'context');
  const began = sent.find((m) => m.type === 'start');
  check('the page asked for the character model of the second opinion', ask && ask.second === true, JSON.stringify(sent));
  check('the session was given `second: true` with the context', began && began.context && began.context.second === true, JSON.stringify(began));
  const tips = await page.evaluate(() => [...document.querySelectorAll('#decoded-text .txt span.rev')].map((s) => s.title));
  const named = tips.filter((x) => /^second opinion\nraw: \S/.test(x));
  check('some characters of the weak scene were changed by the second opinion, with its name and what the network had read in their tip', named.length > 0, `${tips.length} changed, ${named.length} named, first: ${JSON.stringify(tips[0])}`);
  check('... no error and the page is idle again', (await page.isHidden('#error-banner')) && (await page.evaluate(() => window.__cw.state)) === 'idle');
  console.log(`INFO weak scene ${withSecond.audioS.toFixed(1)} s of sound: busy ${withSecond.stats.busyMs.toFixed(0)} ms, longest call ${withSecond.stats.maxCallMs.toFixed(0)} ms, ${tips.length} changed characters`);

  check('... and `later_sound: true`, as the switch says (T74.1b)', began.context.rolling_preset === true && began.context.later_sound === true, JSON.stringify(began));
  await openSettings(page, 'context');
  await page.uncheck('#later-check');
  await closeSettings(page);
  await run('weak');
  const beganPlain = (await page.evaluate(() => window.__sent)).find((m) => m.type === 'start');
  check('... not with it off', beganPlain.context.second === true && beganPlain.context.later_sound === undefined, JSON.stringify(beganPlain));

  // the switch off: the library is not asked, the text has no second opinion
  await openSettings(page, 'context');
  await page.uncheck('#second-check');
  await closeSettings(page);
  await run('weak');
  const sentOff = await page.evaluate(() => window.__sent);
  const beganOff = sentOff.find((m) => m.type === 'start');
  check('switched off: not asked for, not in the configuration', sentOff.find((m) => m.type === 'context').second === false && beganOff.context && beganOff.context.second === undefined, JSON.stringify(sentOff));
  const tipsOff = await page.evaluate(() => [...document.querySelectorAll('#decoded-text .txt span.rev')].map((s) => s.title));
  check('... and no tip names it', tipsOff.every((x) => !x.startsWith('second opinion')) && tipsOff.length < tips.length, `${tipsOff.length} changed`);
  await openSettings(page, 'context');
  await page.check('#second-check');
  await closeSettings(page);

  // what a revision of the second opinion does to the text (events as the worker sends them)
  await page.evaluate(() => { window.__cw.transcript.clear(); window.__cw.transcript.beginSession(); });
  // (a helper in the page: a function cannot be handed over from here)
  await page.evaluate(() => { window.__ch = (channel, time, text, conf = 0.4) => ({ type: 'char', channel, time_s: time, text, conf, alt: null, alt_prob: 0 }); });
  const rows = () => page.evaluate(() => [...document.querySelectorAll('#decoded-text .row')].map((r) => ({ text: r.querySelector('.txt').textContent, shown: getComputedStyle(r).display !== 'none' })));
  const state = () => page.evaluate(() => [...document.querySelectorAll('#decoded-text .row .txt > span')].map((s) => `${s.textContent}${s.classList.contains('u') ? '~' : ''}${s.classList.contains('rev') ? '^' : ''}`).join(''));
  await page.evaluate(() => {
    const c = window.__ch;
    const events = [{ type: 'paragraph', channel: 5, t_start: 10, clock: '12:00:00' }];
    'CQ DE SP9ABL'.split('').forEach((x, i) => events.push(c(5, 10 + i * 0.5, x)));
    events.push({ type: 'paragraph', channel: 6, t_start: 30, clock: '12:00:20' });
    'QRL'.split('').forEach((x, i) => events.push(c(6, 30 + i * 0.5, x)));
    window.__cwTest.inject(events);
  });
  check('the text of the network: low confidence marked grey', (await state()) === 'C~Q~ ~D~E~ ~S~P~9~A~B~L~Q~R~L~', await state());
  // confirmed: the second opinion read the same: every character certain, no underline, no tip
  await page.evaluate(() => window.__cwTest.inject([{ type: 'revision', channel: 5, t_start: 10, t_end: 15.5, raw: 'CQ DE SP9ABL', ctx: 'CQ DE SP9ABL', alternatives: [], second: true }]));
  check('a confirmed text: every character certain (no grey), none underlined', (await state()) === 'CQ DE SP9ABLQ~R~L~', await state());
  check('... and no tip anywhere', (await page.evaluate(() => [...document.querySelectorAll('#decoded-text .txt span')].filter((s) => s.title && s.classList.contains('rev')).length)) === 0);
  // an ordinary revision of the context leaves what it did not change grey
  await page.evaluate(() => window.__cwTest.inject([{ type: 'paragraph', channel: 7, t_start: 50, clock: '12:00:40' }, ...'AB'.split('').map((x, i) => ({ type: 'char', channel: 7, time_s: 50 + i, text: x, conf: 0.4, alt: null, alt_prob: 0 })), { type: 'revision', channel: 7, t_start: 50, t_end: 51, raw: 'AB', ctx: 'AC', alternatives: [] }]));
  check('a revision of the context: the unchanged character keeps its doubt, the changed one is underlined', (await state()).endsWith('A~C^'), await state());
  // changed: the first line of the tip names the second opinion
  await page.evaluate(() => window.__cwTest.inject([{ type: 'revision', channel: 6, t_start: 30, t_end: 31, raw: 'QRL', ctx: 'QRM', alternatives: [], second: true }]));
  check('a changed text: certain, the changed character underlined', (await state()).includes('QRM^') && !(await state()).includes('Q~R~'), await state());
  const tip = await page.evaluate(() => document.querySelector('#decoded-text .txt span.rev[title^="second opinion"]')?.title);
  check('... with its tip: the name of the second opinion, then the whole word that was there', tip === 'second opinion\nraw: QRL', JSON.stringify(tip));
  // the language of the tip follows the language of the page
  await page.setLang('pl');
  const tipPl = await page.evaluate(() => document.querySelector('#decoded-text .txt span.rev[title^="druga opinia"]')?.title);
  check('the tip follows the language of the page', tipPl === 'druga opinia\nsurowo: QRL', JSON.stringify(tipPl));
  await page.setLang('en');

  // nobody sent it: the sign takes the place of the text, and nothing of it is copied or saved
  const signs = () => page.evaluate(() => [...document.querySelectorAll('#decoded-text .gone')].filter((s) => s.offsetParent !== null).map((s) => ({ text: s.textContent, tip: s.title, label: s.getAttribute('aria-label') })));
  const before = await page.evaluate(() => window.__cw.transcript.plainText());
  check('before: three paragraphs in the copy', before.split('\n').length === 3, before);
  await page.evaluate(() => window.__cwTest.inject([{ type: 'revision', channel: 6, t_start: 30, t_end: 31, raw: 'QRM', ctx: '', alternatives: [], second: true }]));
  const after = await rows();
  check('an empty text: its paragraph shows nothing but the word "noise"', after.length === 3 && after.every((r) => r.shown) && after[1].text === 'noise', JSON.stringify(after));
  const look = () => page.evaluate(() => [...document.querySelectorAll('#decoded-text .row')].map((r) => ({ quiet: r.classList.contains('quiet'), height: r.getBoundingClientRect().height, size: getComputedStyle(r.querySelector('.txt')).fontSize, time: getComputedStyle(r.querySelector('.time')).fontSize })));
  const sizes = await look();
  check('... as small as the time, in a lower row; the others as they were', JSON.stringify(sizes.map((r) => r.quiet)) === '[false,true,false]' && sizes[1].size === sizes[1].time && sizes[1].height < 0.8 * sizes[0].height && sizes[2].height === sizes[0].height, JSON.stringify(sizes));
  const gone = await signs();
  check('... the tip says that nobody was sending and what the network had read', gone.length === 1 && gone[0].tip === 'second opinion: nobody was sending\nraw: QRM', JSON.stringify(gone));
  check('... for a screen reader too', gone[0].label === 'second opinion: nobody was sending, raw: QRM', gone[0].label);
  await page.setLang('pl');
  check('... in the language of the page', (await signs())[0].tip === 'druga opinia: nikt nie nadawał\nsurowo: QRM' && (await signs())[0].text === 'szum', JSON.stringify(await signs()));
  await page.setLang('en');
  const selected = await page.evaluate(() => { const s = window.getSelection(); s.selectAllChildren(document.getElementById('decoded-text')); const x = s.toString(); s.removeAllRanges(); return x; });
  check('... the word is not selected with the text', selected.includes('SP9ABL') && !selected.includes('noise'), JSON.stringify(selected));
  const copied = await page.evaluate(() => window.__cw.transcript.plainText());
  check('... and the copy has no line for it (no time stamp over nothing)', copied.split('\n').length === 2 && !copied.includes('12:00:20'), copied);
  check('... the other paragraphs are as they were', copied.includes('CQ DE SP9ABL') && copied.includes('AC'), copied);
  check('... the text buttons still see text to copy', await page.evaluate(() => window.__cw.transcript.hasText()));
  // a later character of that channel stands after the sign, and the paragraph is copied again (a text read in parts)
  await page.evaluate(() => window.__cwTest.inject([window.__ch(6, 40, 'K', 0.9)]));
  const back = await rows();
  check('a character that comes later stands after the sign, in a row as any other', back[1].text === '…K' && !(await look())[1].quiet, JSON.stringify(back));
  const again = await page.evaluate(() => window.__cw.transcript.plainText());
  check('... and the copy has the paragraph again, without the sign', again.split('\n').length === 3 && /12:00:20 +K$/m.test(again), again);
  // a transmission read in parts, of which the second opinion left only the space between two of them; and a part that begins with a space
  await page.evaluate(() => { window.__cw.transcript.clear(); window.__cw.transcript.beginSession(); });
  await page.evaluate(() => {
    const c = window.__ch;
    const part = (t_start, t_end, raw, ctx) => ({ type: 'revision', channel: 9, t_start, t_end, raw, ctx, alternatives: [], second: true });
    window.__cwTest.inject([{ type: 'paragraph', channel: 9, t_start: 1, clock: '12:09:00' }, c(9, 1, 'E'), c(9, 1.5, ' '), c(9, 2, 'I'), c(9, 2.5, 'T'), part(2, 2.5, 'IT', ' '), part(1, 1.5, 'E ', '')]);
  });
  const only = await rows();
  check('two gone texts with only a space between them are one sign, not copied', only.length === 1 && only[0].shown && only[0].text.trim() === 'noise ×2' && (await page.evaluate(() => window.__cw.transcript.plainText())) === '', JSON.stringify(only));
  check('... which tells both, the earlier one first', (await signs())[0].tip === 'second opinion: nobody was sending\nraw: E\nraw: IT', JSON.stringify(await signs()));
  await page.evaluate(() => {
    const c = window.__ch;
    window.__cwTest.inject([{ type: 'paragraph', channel: 10, t_start: 5, clock: '12:09:04' }, c(10, 5, 'A'), c(10, 5.5, 'B'), { type: 'revision', channel: 10, t_start: 5, t_end: 5.5, raw: 'AB', ctx: ' AC', alternatives: [], second: true }]);
  });
  const spaced = await rows();
  check('a revised paragraph does not begin with a space', spaced.length === 2 && spaced[1].shown && spaced[1].text === 'AC', JSON.stringify(spaced));
  // inside a paragraph the sign stands where the text was, also after a later revision of what stands before it; a word that was only divided has no mark, and
  // the letter beside a gone one is underlined
  await page.evaluate(() => { window.__cw.transcript.clear(); window.__cw.transcript.beginSession(); });
  await page.evaluate(() => {
    const c = window.__ch;
    const part = (t_start, t_end, raw, ctx, second = true) => ({ type: 'revision', channel: 11, t_start, t_end, raw, ctx, alternatives: [], second });
    const text = [...'CQDE EE SP9ABC E K'].map((x, i) => c(11, 1 + i, x, 0.9));
    window.__cwTest.inject([{ type: 'paragraph', channel: 11, t_start: 1, clock: '12:11:00' }, ...text, part(6, 7, 'EE', ''), part(1, 4, 'CQDE', 'CQ DE'), part(9, 16, 'SP9ABC E', 'SP9ABC')]);
  });
  check('the sign stands where the text was; no mark where a word was only divided, one on the letter beside a gone one', (await state()) === 'CQ DE … SP9ABC^ K', await state());
  const beside = await page.evaluate(() => [...document.querySelectorAll('#decoded-text .txt span.rev')].map((s) => s.title));
  check('... and that letter tells the words that were there', beside.length === 1 && beside[0] === 'second opinion\nraw: SP9ABC E', JSON.stringify(beside));
  check('... none of it in the copy, and one space in its place (B19)', /12:11:00 +CQ DE SP9ABC K$/.test(await page.evaluate(() => window.__cw.transcript.plainText())), await page.evaluate(() => window.__cw.transcript.plainText()));
  await page.evaluate(() => window.__cwTest.inject([{ type: 'revision', channel: 11, t_start: 1, t_end: 5, raw: 'CQ DE ', ctx: 'CQ DX ', alternatives: [] }]));
  check('a later revision of the text before it leaves it in its place', (await state()) === 'CQ DX^ … SP9ABC^ K', await state());
  // the network wrote a noise between two transmissions, without a space: what stood on both sides of it are two words
  await page.evaluate(() => { window.__cw.transcript.clear(); window.__cw.transcript.beginSession(); });
  await page.evaluate(() => {
    const text = [...'SP9ABCEK'].map((x, i) => window.__ch(12, 1 + i * 0.5, x, 0.9));
    window.__cwTest.inject([{ type: 'paragraph', channel: 12, t_start: 1, clock: '12:12:00' }, ...text, { type: 'revision', channel: 12, t_start: 4, t_end: 4, raw: 'E', ctx: '', alternatives: [], second: true }]);
  });
  check('a text that is gone leaves two words', (await state()) === 'SP9ABC… K', await state());
  check('... in the copy too', /12:12:00 +SP9ABC K$/.test(await page.evaluate(() => window.__cw.transcript.plainText())), await page.evaluate(() => window.__cw.transcript.plainText()));
  const word = await page.evaluate(() => { const tr = window.__cw.transcript; return tr.shownWord(tr.rows[0].chars[0].span); });
  check('... and for a click', word === 'SP9ABC', word);
  // one space of room on each side of the sign, also where the text has none ("K8…" would look like a callsign whose rest is missing)
  const room = () => page.evaluate(() => {
    const el = document.querySelector('#decoded-text .txt .gone');
    const letters = [...el.parentElement.children].filter((c) => c !== el && c.textContent !== ' ').map((c) => c.getBoundingClientRect());
    const at = el.getBoundingClientRect();
    const [before, after] = [letters.filter((r) => r.right <= at.left + 0.5), letters.filter((r) => r.left >= at.right - 0.5)];
    const sides = [before.length ? at.left - before.at(-1).right : null, after.length ? after[0].left - at.right : null];
    return sides.map((px) => (px === null ? null : Math.round((px / letters[0].width) * 10) / 10));
  });
  check('the sign has the room of one space on each side', JSON.stringify(await room()) === '[1,1]', JSON.stringify(await room()));
  // as the engine sends it: the space before a text belongs to it and stays
  await page.evaluate(() => { window.__cw.transcript.clear(); window.__cw.transcript.beginSession(); });
  await page.evaluate(() => {
    const text = [...'K8 5 DL1'].map((x, i) => window.__ch(12, 1 + i * 0.5, x, 0.9));
    window.__cwTest.inject([{ type: 'paragraph', channel: 12, t_start: 1, clock: '12:12:00' }, ...text, { type: 'revision', channel: 12, t_start: 2, t_end: 2.5, raw: ' 5', ctx: ' ', alternatives: [], second: true }]);
  });
  check('... also when the text that is gone had a space of its own', (await state()) === 'K8 … DL1' && JSON.stringify(await room()) === '[1,1]', JSON.stringify([await state(), await room()]));
  // at the start of a row there is nothing on its left
  await page.evaluate(() => window.__cwTest.inject([{ type: 'revision', channel: 12, t_start: 1, t_end: 1.5, raw: 'K8', ctx: '', alternatives: [], second: true }]));
  check('... and at the start of a row only on its right', JSON.stringify(await room()) === '[null,1]', JSON.stringify([await state(), await room()]));
  // each of several texts that are gone one after another leaves its space: one is drawn on each side of their sign
  await page.evaluate(() => { window.__cw.transcript.clear(); window.__cw.transcript.beginSession(); });
  await page.evaluate(() => {
    const text = [...'K8 5 E T DL1'].map((x, i) => window.__ch(12, 1 + i * 0.5, x, 0.9));
    const gone = [2, 3, 4].map((t, i) => ({ type: 'revision', channel: 12, t_start: t, t_end: t + 0.5, raw: ` ${'5ET'[i]}`, ctx: ' ', alternatives: [], second: true }));
    window.__cwTest.inject([{ type: 'paragraph', channel: 12, t_start: 1, clock: '12:12:00' }, ...text, ...gone]);
  });
  const three = await page.evaluate(() => [document.querySelectorAll('#decoded-text .txt .gone').length, window.getSelection().selectAllChildren(document.querySelector('#decoded-text .txt')) ?? window.getSelection().toString()]);
  check('... also for several of them, which have one sign', JSON.stringify(await room()) === '[1,1]' && three[0] === 1 && three[1] === 'K8  DL1', JSON.stringify([await room(), three]));

  // a doubtful transmission has its sign while a letter of it is left; one that nobody sent has none (nobody was sending: there is nothing to doubt)
  await page.evaluate(() => {
    const tr = window.__cw.transcript;
    tr.clear();
    tr.beginSession();
    const part = (t_start, raw, ctx, second) => ({ type: 'revision', channel: 13, t_start, t_end: t_start, raw, ctx, alternatives: [], second });
    window.__cwTest.inject([{ type: 'paragraph', channel: 13, t_start: 1, clock: '12:13:00' }, window.__ch(13, 1, 'E', 0.1), window.__ch(13, 2, 'E', 0.3), part(1, 'E', '', false)]);
    tr.setNow(20);
  });
  const dimmed = () => page.evaluate(() => [...document.querySelectorAll('#decoded-text .row')].map((r) => r.classList.contains('dim') && !r.querySelector('.dim-mark').hidden));
  check('a doubtful transmission has its sign', JSON.stringify(await dimmed()) === '[true]', JSON.stringify(await dimmed()));
  await page.evaluate(() => window.__cwTest.inject([{ type: 'revision', channel: 13, t_start: 2, t_end: 2, raw: 'E', ctx: '', alternatives: [], second: true }]));
  check('... not when nobody was sending', JSON.stringify(await dimmed()) === '[false]' && (await rows())[0].text === 'noise', JSON.stringify([await dimmed(), await rows()]));
  // a word where the network had read nothing, and a callsign with a wrong letter: its tip is on all its letters and says that a click copies it
  await page.evaluate(() => {
    const tr = window.__cw.transcript;
    tr.clear();
    tr.beginSession();
    const raw = 'DE SP9ABL K';
    window.__cwTest.inject([{ type: 'paragraph', channel: 14, t_start: 1, clock: '12:14:00' }, ...[...raw].map((x, i) => window.__ch(14, 1 + i, x)), { type: 'revision', channel: 14, t_start: 1, t_end: 11, raw, ctx: 'DE SP9ABC UR K', alternatives: [], second: true }]);
    window.__cwTest.inject([{ type: 'words', revised: true, words: [{ channel: 14, t_start: 4, t_end: 9, text: 'SP9ABC', kind: 'call', at: 3, n: 6 }] }]);
  });
  const told = () => page.evaluate(() => [...document.querySelectorAll('#decoded-text .txt > span')].map((s) => s.title));
  const all = (lines, tip) => lines.filter((x) => x === tip).length === 6 && lines.slice(3, 9).every((x) => x === tip);
  check('a changed callsign: the tip is on all its letters, with what a click does, and on no other', all(await told(), 'second opinion\nraw: SP9ABL\nclick: copy'), JSON.stringify(await told()));
  check('a word added where nothing stood: "nothing"', (await told()).filter((x) => x === 'second opinion\nraw: nothing').length === 2, JSON.stringify(await told()));
  await page.setLang('pl');
  const toldPl = await told();
  check('... both follow the language of the page', toldPl.filter((x) => x === 'druga opinia\nsurowo: nic').length === 2 && all(toldPl, 'druga opinia\nsurowo: SP9ABL\nklik: kopiuj'), JSON.stringify(toldPl));
  await page.setLang('en');

  // emptied paragraphs of a channel one after another are one row; a text or another channel between them starts a new one
  await page.evaluate(() => { window.__cw.transcript.clear(); window.__cw.transcript.beginSession(); });
  const minutes = (list) => page.evaluate((l) => {
    const events = [];
    for (const [channel, minute, x] of l) {
      const t0 = minute * 60;
      const clock = `12:${String(minute).padStart(2, '0')}:00`;
      events.push({ type: 'paragraph', channel, t_start: t0, clock }, window.__ch(channel, t0, 'E'), window.__ch(channel, t0 + 1, x === '' ? 'T' : x));
      if (x === '') events.push({ type: 'revision', channel, t_start: t0, t_end: t0 + 1, raw: 'ET', ctx: '', alternatives: [], second: true });
    }
    window.__cwTest.inject(events);
  }, list);
  const seen = async () => (await rows()).filter((r) => r.shown).map((r) => r.text);
  await minutes([[1, 1, ''], [1, 2, ''], [1, 3, ''], [1, 4, 'K'], [1, 5, ''], [2, 6, ''], [1, 7, '']]);
  check('emptied paragraphs in a row are one row with their number', JSON.stringify(await seen()) === JSON.stringify(['noise ×3', 'EK', 'noise', 'noise', 'noise']), JSON.stringify(await rows()));
  check('... whose tip has a line for each', (await signs())[0].tip === 'second opinion: nobody was sending\nraw: ET\nraw: ET\nraw: ET', JSON.stringify((await signs())[0]));
  await minutes([8, 9, 10, 11, 12, 13].map((m) => [1, m, '']));
  const long = (await signs()).at(-1);
  check('... of the newest six when there are more', long.text === 'noise ×7' && long.tip.split('\n').length === 8 && long.tip.split('\n')[1] === '…', JSON.stringify(long));
  await minutes([[1, 14, '']]);
  check('... and the number goes on while the tip stays the same', (await signs()).at(-1).text === 'noise ×8', JSON.stringify((await signs()).at(-1)));
  // a letter that comes to one of them ends the row there
  await page.evaluate(() => window.__cwTest.inject([window.__ch(1, 14 * 60 + 2, 'R', 0.9)]));
  check('a letter that comes to the last of them makes it a paragraph of its own', JSON.stringify((await seen()).slice(-2)) === JSON.stringify(['noise ×7', '…R']), JSON.stringify(await seen()));
  check('... with a sign of its own text only', (await signs()).at(-1).tip === 'second opinion: nobody was sending\nraw: ET', JSON.stringify((await signs()).at(-1)));
  // one after another on the screen: when another channel is hidden, and after "Undo"
  await page.evaluate(() => { window.__cw.transcript.clear(); window.__cw.transcript.beginSession(); });
  await minutes([[1, 1, ''], [2, 2, 'K'], [1, 3, '']]);
  await page.evaluate(() => window.__cw.transcript.filterChannel(1));
  check('one channel chosen: its emptied paragraphs are one row', JSON.stringify(await seen()) === JSON.stringify(['noise ×2']), JSON.stringify(await seen()));
  check('... a click on the alarm of the second one finds that row', await page.evaluate(() => window.__cw.transcript.scrollToTime(1, 3 * 60)));
  await page.evaluate(() => window.__cw.transcript.filterChannel(null));
  check('... and all of them again: two rows with the other channel between them', JSON.stringify(await seen()) === JSON.stringify(['noise', 'EK', 'noise']), JSON.stringify(await seen()));
  await page.evaluate(() => { window.__cw.transcript.clear(); window.__cw.transcript.beginSession(); });
  await minutes([[1, 1, '']]);
  await page.evaluate(() => { window.__taken = window.__cw.transcript.clear(); });
  await minutes([[1, 2, '']]);
  await page.evaluate(() => window.__cw.transcript.restore(window.__taken));
  check('... one row after "Undo"', JSON.stringify(await seen()) === JSON.stringify(['noise ×2']), JSON.stringify(await seen()));
  // a night of noise on a quiet frequency: the row that stands for all of them stays on the screen, however many they are
  await page.evaluate(() => { const tr = window.__cw.transcript; tr.clear(); tr.beginSession(); tr.setHistory(0); tr.joinEmptied = () => {}; });
  await minutes([...Array(2990)].map((_, i) => [1, i + 1, ''])); // (joined only then: to join them one by one takes long)
  await page.evaluate(() => { delete window.__cw.transcript.joinEmptied; });
  await minutes([...Array(20)].map((_, i) => [1, i + 2991, '']));
  check('three thousand of them are one row', JSON.stringify(await seen()) === JSON.stringify(['noise ×3010']), JSON.stringify((await seen()).slice(0, 3)));

  // the small bar: the newest paragraph with a text, not the empty line of one that the second opinion emptied, and no sign
  await page.evaluate(() => {
    Object.defineProperty(window, 'documentPictureInPicture', { configurable: true, value: undefined });
    window.__cw.transcript.clear();
    window.__cw.transcript.beginSession();
  });
  const bar = () => page.evaluate(() => document.getElementById('cb-text').textContent);
  await minutes([[1, 1, 'K'], [2, 2, 'R'], [2, 3, 'A']]);
  await page.keyboard.press('Control+.');
  await page.waitForFunction(() => window.__cwTest.compact().mode === 'inline');
  await page.waitForFunction(() => document.getElementById('cb-text').textContent === 'EA', null, { timeout: 5000 }).catch(() => {});
  check('the bar shows the newest paragraph', (await bar()) === 'EA', await bar());
  await page.evaluate(() => window.__cwTest.inject([[2, 'ER'], [3, 'EA']].map(([m, raw]) => ({ type: 'revision', channel: 2, t_start: m * 60, t_end: m * 60 + 1, raw, ctx: '', alternatives: [], second: true }))));
  await page.waitForFunction(() => document.getElementById('cb-text').textContent === 'EK', null, { timeout: 5000 }).catch(() => {});
  check('... and the one before it when the second opinion emptied that one', (await bar()) === 'EK', await bar());
  await page.keyboard.press('Control+.');
  await page.waitForFunction(() => window.__cwTest.compact().mode === 'off');

  // nothing but empty paragraphs: nothing to copy
  await page.evaluate(() => { window.__cw.transcript.clear(); window.__cw.transcript.beginSession(); });
  await page.evaluate(() => window.__cwTest.inject([{ type: 'paragraph', channel: 8, t_start: 1, clock: '12:10:00' }, window.__ch(8, 1, 'E'), { type: 'revision', channel: 8, t_start: 1, t_end: 1, raw: 'E', ctx: '', alternatives: [], second: true }]));
  check('only an emptied paragraph: nothing to copy, an empty text', (await page.evaluate(() => window.__cw.transcript.plainText())) === '' && !(await page.evaluate(() => window.__cw.transcript.hasText())));

  check('no errors on the page', page.errors.length === 0, page.errors.join(' | '));

  // the character model is missing: the context works, the second opinion says so and is not asked for
  const lost = await t.open({ width: 1200, height: 700, lang: 'en', init: spy, storage: { second_opinion: '1' } });
  await lost.route('**/models/lm-v1.json', (route) => route.fulfill({ status: 404, body: 'no' }));
  await openSettings(lost, 'context');
  await lost.check('#context-check');
  await closeSettings(lost);
  await lost.evaluate(() => window.__cwTest.feedPcm(new Float32Array(48000), 48000, { context: true }).then(() => 0));
  await openSettings(lost, 'context');
  const lostNote = await lost.textContent('#second-note');
  check('the file is missing: a weak line with its place, the context itself works', lostNote === 'models/lm-v1.json not found: no second opinion.' && (await lost.isEnabled('#second-check')) && (await lost.isHidden('#error-banner')), lostNote);
  const lostSent = await lost.evaluate(() => window.__sent);
  const lostStart = lostSent.find((m) => m.type === 'start');
  check('... the session is started without `second`', lostStart && lostStart.context && lostStart.context.second === undefined, JSON.stringify(lostStart));
  check('... the page has no error', lost.errors.length === 0, lost.errors.join(' | '));
  await closeSettings(lost);

  // T67.84: a correction whose raw text reaches over a pause after which a row begins. The engine tells it in parts, one for each row, as these; whole, it was
  // refused (the raw text stands in two rows), and the network's reading stayed for good.
  const overRows = (divided, late) => page.evaluate(([divided, late]) => {
    const tr = window.__cw.transcript;
    tr.clear();
    tr.beginSession();
    const c = window.__ch;
    const paragraph = (t_start, clock) => ({ type: 'paragraph', channel: 15, t_start, clock });
    const part = (t_start, t_end, raw, ctx) => ({ type: 'revision', channel: 15, t_start, t_end, raw, ctx, alternatives: [], second: true });
    const rest = [c(15, 5.4, 'X'), c(15, 5.6, 'Y'), c(15, 5.8, 'Z')];
    window.__cwTest.inject([paragraph(1, '12:15:00'), c(15, 1, 'K'), c(15, 1.2, ' '), paragraph(4.6, '12:15:04'), c(15, 4.6, 'O'), c(15, 4.8, 'K'), c(15, 5, '2'), ...(late ? [] : rest)]);
    window.__cwTest.inject(divided ? [part(1, 1, 'K', 'K'), part(4.6, 5, 'OK2', '0K2')] : [part(1, 5, 'K OK2', 'K 0K2')]);
    if (late) window.__cwTest.inject(rest);
  }, [divided, late]);
  const texts = async () => (await rows()).map((r) => r.text.trim());
  for (const late of [false, true]) {
    await overRows(true, late);
    check(`a correction over two rows, in parts: each row has its own${late ? ', also when the callsign goes on after it' : ''}`, JSON.stringify(await texts()) === '["K","0K2XYZ"]', JSON.stringify(await texts()));
    check('... the corrected letter of the second row is underlined', (await state()).includes('0^'), await state());
  }
  await overRows(false, false);
  check('... told whole it was refused: the text of the network stayed', JSON.stringify(await texts()) === '["K","OK2XYZ"]', JSON.stringify(await texts()));
  // a word that goes over the border leaves the earlier row without a letter: its part takes the letter away without a sign
  await page.evaluate(() => {
    const tr = window.__cw.transcript;
    tr.clear();
    tr.beginSession();
    const c = window.__ch;
    const paragraph = (t_start, clock) => ({ type: 'paragraph', channel: 16, t_start, clock });
    const part = (t_start, t_end, raw, ctx, second) => ({ type: 'revision', channel: 16, t_start, t_end, raw, ctx, alternatives: [], second });
    window.__cwTest.inject([paragraph(1, '12:16:00'), c(16, 1, 'O'), paragraph(4.6, '12:16:04'), c(16, 4.6, 'K'), c(16, 4.8, '2'), c(16, 5, 'X'), part(1, 1, 'O', '', false), part(4.6, 5, 'K2X', 'OK2X', true)]);
  });
  const left = await rows();
  check('a row that a moved word leaves empty: no letter and no sign', JSON.stringify(left.map((r) => r.text)) === '["","OK2X"]' && (await signs()).length === 0, JSON.stringify([left, await signs()]));
  const lines = (await page.evaluate(() => window.__cw.transcript.plainText())).split('\n');
  check('... and the copy has no line for it', lines.length === 1 && lines[0].endsWith('OK2X'), JSON.stringify(lines));
  if (process.env.WEB_SHOTS_DIR) await page.locator('#decoded-text').screenshot({ path: `${process.env.WEB_SHOTS_DIR}/t6784-empty-row.png` });
} catch (e) {
  console.log('FAIL exception', e && e.stack ? e.stack : e);
  process.exitCode = 1;
}
await t.finish();
