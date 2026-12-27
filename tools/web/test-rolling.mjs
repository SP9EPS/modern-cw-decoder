// T48.5, T48.10: "revise as it goes" on the page: the switch (on by default since T48.10, greyed out without the context and outside the Ragchew area,
// kept in `cw.context_rolling`), the three reasons under it, the dimming of the text that may still change (`settled` event) from the
// first character on while the option is in force, the thin line before the first dimmed word, the word that is dimmed whole, and a
// revision that keeps it.
// usage: node tools/web/test-rolling.mjs (after tools/web/build.sh)
import { start } from './harness.mjs';
import { openSettings, closeSettings, withSettings } from './ui.mjs';

const t = await start('rolling');
const { check } = t;
/** Whether the session with this key (`contextKey` of the page: profile, rolling, preset, second opinion) asked for the preset of "Revise as it goes". */
const preset = (key) => JSON.parse(key)[2] === true;
try {
  const page = await t.open({ width: 1200, height: 700, lang: 'en' });

  // the switch: off by default; greyed out while the context is off, with the reason
  await openSettings(page, 'context');
  check('on by default (no saved value)', (await page.isChecked('#rolling-check')) === true && (await page.evaluate(() => localStorage.getItem('cw.context_rolling'))) === null);
  check('greyed out while the context is off', await page.isDisabled('#rolling-check'));
  check('... with the reason under it: switch the context on first', (await page.textContent('#rolling-note')) === 'switch the context on first', await page.textContent('#rolling-note'));
  await page.check('#context-check');
  check('usable with the context on in the Ragchew area', await page.isEnabled('#rolling-check'));
  check('... and the standing line while the switch is on (the files are read only when a session starts)', (await page.textContent('#rolling-note')) === 'The dimmed end of the text may still change.');
  await page.uncheck('#rolling-check');
  check('... saved off: no line, the setting is kept as 0', (await page.isHidden('#rolling-note')) && (await page.evaluate(() => localStorage.getItem('cw.context_rolling'))) === '0');
  const tip = await page.getAttribute('#rolling-label', 'title');
  check('the tip is the text of the option', tip === 'Context corrects the text while the station is still sending, up to 12 s back, instead of after the over. Ragchew area only. Text that may still change is dimmed.', tip);
  await page.check('#rolling-check');
  check('kept as a setting', (await page.evaluate(() => localStorage.getItem('cw.context_rolling'))) === '1');
  check('a standing line says what the dimming means while it is on', (await page.textContent('#rolling-note')) === 'The dimmed end of the text may still change.' && (await page.isVisible('#rolling-note')), await page.textContent('#rolling-note'));
  check('the name of the switch is as before', (await page.textContent('#rolling-label')).trim() === 'Revise as it goes', await page.textContent('#rolling-label'));
  // the context is on but cannot work (not the neural decoder): its own reason
  await page.evaluate(() => { const s = document.getElementById('decoder-select'); s.value = 'classic'; s.dispatchEvent(new Event('change')); });
  check('greyed out with the classic decoder', await page.isDisabled('#rolling-check'));
  check('... with the reason: works only while the context is active', (await page.textContent('#rolling-note')) === 'works only while the context is active (see above)', await page.textContent('#rolling-note'));
  await page.evaluate(() => { const s = document.getElementById('decoder-select'); s.value = 'neural'; s.dispatchEvent(new Event('change')); });
  check('usable again with the neural decoder', await page.isEnabled('#rolling-check'));
  await closeSettings(page);
  // a contest or DX area: greyed out, with the reason (the choice itself stays)
  await page.click('#ws-contest-btn');
  await openSettings(page, 'context');
  check('greyed out in the Contest area', await page.isDisabled('#rolling-check'));
  check('... with the reason: the Ragchew area only', (await page.textContent('#rolling-note')) === 'works in the Ragchew area only; off in Contest and DX', await page.textContent('#rolling-note'));
  check('... the choice stays', await page.isChecked('#rolling-check'));
  await closeSettings(page);
  await page.click('#ws-dx-btn');
  await openSettings(page, 'context');
  check('greyed out in the DX area', await page.isDisabled('#rolling-check'));
  await closeSettings(page);
  await page.click('#ws-ragchew-btn');
  await openSettings(page, 'context');
  check('usable again in the Ragchew area', await page.isEnabled('#rolling-check'));
  await closeSettings(page);

  // the text that may still change
  const state = () =>
    page.evaluate(() => [...document.querySelectorAll('#decoded-text .row .txt > span:not(.zone-mark):not(.alt-sup)')].map((s) => `${s.textContent}${s.classList.contains('unsettled') ? '~' : ''}`).join(''));
  await page.evaluate(() => {
    const ch = (time, text) => ({ type: 'char', channel: 5, time_s: time, text, conf: 0.99, alt: null, alt_prob: 0 });
    const events = [{ type: 'paragraph', channel: 5, t_start: 10, clock: '12:00:00' }];
    'CQ DE SP9ABC'.split('').forEach((c, i) => events.push(ch(10 + i * 0.5, c)));
    window.__cwTest.inject(events);
  });
  check('without any settled event nothing is dimmed (today\'s look)', (await state()) === 'CQ DE SP9ABC', await state());
  // settled up to 12.2: C(10) Q(10.5) space(11) D(11.5) E(12) are settled, the rest is not
  await page.evaluate(() => window.__cwTest.inject([{ type: 'settled', channel: 5, t: 12.2, late: 0 }]));
  check('the characters later than the time are dimmed', (await state()) === 'CQ DE ~S~P~9~A~B~C~', await state());
  // the colour is the dimmed one of the palette, the settled text has the ordinary one
  const colours = () =>
    page.evaluate(() => {
      const spans = [...document.querySelectorAll('#decoded-text .row .txt > span')];
      return { settled: getComputedStyle(spans[0]).color, unsettled: getComputedStyle(spans[spans.length - 1]).color, italic: getComputedStyle(spans[spans.length - 1]).fontStyle, dimmed: getComputedStyle(document.documentElement).getPropertyValue('--text-dimmed').trim() };
    });
  const c1 = await colours();
  check('dimmed, not in the colour of the settled text, and without italics', c1.settled !== c1.unsettled && c1.italic === 'normal', JSON.stringify(c1));
  // a revision of the stretch that is partly unsettled: the text is replaced in place, the unsettled characters stay dimmed
  await page.evaluate(() => window.__cwTest.inject([{ type: 'revision', channel: 5, t_start: 12.5, t_end: 15.5, raw: ' SP9ABC', ctx: ' SP9ABD' }]));
  check('a revision keeps the dimming of what is not settled yet', (await state()) === 'CQ DE ~S~P~9~A~B~D~', await state());
  check('... and the changed character is underlined (the class `rev`)', (await page.locator('#decoded-text .txt span.rev').count()) === 1);
  // a character that arrives later is dimmed, the settled time never goes back
  await page.evaluate(() => {
    window.__cwTest.inject([{ type: 'char', channel: 5, time_s: 16, text: ' ', conf: 0.99, alt: null, alt_prob: 0 }, { type: 'char', channel: 5, time_s: 16.5, text: 'K', conf: 0.99, alt: null, alt_prob: 0 }]);
    window.__cwTest.inject([{ type: 'settled', channel: 5, t: 1, late: 0 }]);
  });
  check('a later character is dimmed; an older settled time changes nothing', (await state()) === 'CQ DE ~S~P~9~A~B~D~ ~K~', await state());
  // more of it settles: those characters take the ordinary look back; the time falls inside the word SP9ABD (after its "9"): the word
  // is dimmed from its start, as a half-dimmed word reads as two words
  await page.evaluate(() => window.__cwTest.inject([{ type: 'settled', channel: 5, t: 14, late: 0 }]));
  check('a settled time inside a word dims the word from its start', (await state()) === 'CQ DE S~P~9~A~B~D~ ~K~', await state());
  // the time falls on the end of a word: nothing is pulled back
  await page.evaluate(() => window.__cwTest.inject([{ type: 'settled', channel: 5, t: 15.7, late: 0 }]));
  check('a settled time between words pulls nothing back', (await state()) === 'CQ DE SP9ABD ~K~', await state());
  await page.evaluate(() => window.__cwTest.inject([{ type: 'settled', channel: 5, t: 99, late: 0 }]));
  check('all settled: nothing is dimmed', !(await state()).includes('~'), await state());
  // another channel has its own time (the option is not in force here: a channel with no time is not dimmed)
  await page.evaluate(() => {
    const ch = (time, text) => ({ type: 'char', channel: 6, time_s: time, text, conf: 0.99, alt: null, alt_prob: 0 });
    window.__cwTest.inject([{ type: 'paragraph', channel: 6, t_start: 20, clock: '12:00:20' }, ch(20, 'A'), ch(21, 'B')]);
  });
  check('a channel that has no settled time is not dimmed while the option is not in force', (await page.locator('#decoded-text .row').last().locator('.unsettled').count()) === 0);
  // the option off (or another profile): every time is forgotten, the look is today's
  await page.evaluate(() => window.__cwTest.inject([{ type: 'settled', channel: 6, t: 20.5, late: 0 }]));
  // B (21) is later than 20.5: the word AB is dimmed from its start
  check('the other channel is dimmed after 20.5 (the word from its start)', (await page.locator('#decoded-text .row').last().locator('.unsettled').count()) === 2);
  await page.evaluate(() => window.__cw.transcript.clearSettled());
  check('clearing gives the ordinary look back', (await page.locator('#decoded-text .unsettled').count()) === 0);
  // a new session: the text of the ended one is final, nothing of it stays dimmed
  await page.evaluate(() => window.__cwTest.inject([{ type: 'settled', channel: 6, t: 20.5, late: 0 }]));
  check('dimmed again before the new session', (await page.locator('#decoded-text .unsettled').count()) === 2);
  await page.evaluate(() => window.__cw.transcript.beginSession());
  check('a new session leaves nothing of the ended one dimmed', (await page.locator('#decoded-text .unsettled').count()) === 0);

  // the option in force (a session that revises as it goes): a channel with no settled time yet is dimmed whole, up to its first settled
  await page.evaluate(() => { window.__cw.transcript.clear(); window.__cw.transcript.beginSession(); });
  await page.evaluate(() => window.__cw.transcript.setRollingActive(true));
  await page.evaluate(() => {
    const ch = (time, text) => ({ type: 'char', channel: 9, time_s: time, text, conf: 0.99, alt: null, alt_prob: 0 });
    const events = [{ type: 'paragraph', channel: 9, t_start: 2, clock: '12:01:00' }];
    'CQ DE SP9ABC K'.split('').forEach((c, i) => events.push(ch(2 + i * 0.5, c)));
    window.__cwTest.inject(events);
  });
  check('in force and no settled yet: the whole channel is dimmed', (await state()) === 'C~Q~ ~D~E~ ~S~P~9~A~B~C~ ~K~', await state());
  const lines = () => page.locator('#decoded-text .unsettled-start').count();
  check('the line stands before the first dimmed character', (await lines()) === 1 && (await page.locator('#decoded-text .unsettled-start').textContent()) === 'C');
  // the first settled: up to 3.2 (C Q and the space are settled, the word DE is later)
  await page.evaluate(() => window.__cwTest.inject([{ type: 'settled', channel: 9, t: 3.2, late: 0 }]));
  check('after the first settled the earlier text is ordinary and the line moves', (await state()) === 'CQ D~E~ ~S~P~9~A~B~C~ ~K~', await state());
  check('one line only, on the first dimmed word', (await lines()) === 1);
  const first = await page.evaluate(() => document.querySelector('#decoded-text .unsettled-start').textContent);
  check('... and it is on a letter of the word DE, not on a space', first === 'D', first);
  // the line is drawn (a shadow) and moves no text: the position of a later character is the same without it
  const geom = await page.evaluate(() => {
    const el = document.querySelector('#decoded-text .unsettled-start');
    const k = [...document.querySelectorAll('#decoded-text .row .txt > span')].pop();
    const before = [el.getBoundingClientRect().left, k.getBoundingClientRect().left];
    const shadow = getComputedStyle(el).boxShadow;
    el.classList.remove('unsettled-start');
    const after = [el.getBoundingClientRect().left, k.getBoundingClientRect().left];
    el.classList.add('unsettled-start');
    return { shadow, before, after, colour: getComputedStyle(document.documentElement).getPropertyValue('--text-dim').trim() };
  });
  check('the line is a thin inset shadow of the caption colour', geom.shadow !== 'none' && /inset/.test(geom.shadow) && /1px/.test(geom.shadow), JSON.stringify(geom));
  check('... that moves no text', geom.before[0] === geom.after[0] && geom.before[1] === geom.after[1], JSON.stringify(geom));
  check('the line is no text: the copied text is the raw one', (await page.evaluate(() => window.__cwTest.text())).includes('CQ DE SP9ABC K'));
  // everything settles: no dimmed text, no line
  await page.evaluate(() => window.__cwTest.inject([{ type: 'settled', channel: 9, t: 99, late: 0 }]));
  check('all settled: no dimmed text and no line', !(await state()).includes('~') && (await lines()) === 0, await state());
  // a later character in a channel in force is dimmed at once (it is later than the settled time)
  await page.evaluate(() => window.__cwTest.inject([{ type: 'char', channel: 9, time_s: 100, text: 'R', conf: 0.99, alt: null, alt_prob: 0 }]));
  check('a later character is dimmed and carries the line', (await state()).endsWith('R~') && (await lines()) === 1, await state());
  // the option stops being in force (switched off, another area, the session ended or was interrupted): nothing stays dimmed
  await page.evaluate(() => window.__cw.transcript.setRollingActive(false));
  check('not in force any more: nothing dimmed, no line', !(await state()).includes('~') && (await lines()) === 0, await state());
  // switched on in the middle of a session: the text that is here keeps its look, what comes next is dimmed
  await page.evaluate(() => window.__cw.transcript.setRollingActive(true));
  await page.evaluate(() => window.__cwTest.inject([{ type: 'char', channel: 9, time_s: 101, text: ' ', conf: 0.99, alt: null, alt_prob: 0 }, { type: 'char', channel: 9, time_s: 101.5, text: 'K', conf: 0.99, alt: null, alt_prob: 0 }]));
  check('switched on in the middle: the earlier text is ordinary', (await state()).endsWith('R ~K~') && !(await state()).startsWith('C~'), await state());
  // a pause: the dimming is not pulled back across it into the earlier transmission
  await page.evaluate(() => window.__cw.transcript.setRollingActive(false));
  await page.evaluate(() => window.__cw.transcript.setRollingActive(true));
  await page.evaluate(() => {
    window.__cwTest.inject([{ type: 'paragraph', channel: 9, t_start: 150, clock: '12:03:00' }, { type: 'char', channel: 9, time_s: 150, text: 'A', conf: 0.99, alt: null, alt_prob: 0 }, { type: 'char', channel: 9, time_s: 150.5, text: 'B', conf: 0.99, alt: null, alt_prob: 0 }]);
    window.__cwTest.inject([{ type: 'settled', channel: 9, t: 150.2, late: 0 }]);
  });
  const rows = await page.evaluate(() => [...document.querySelectorAll('#decoded-text .row')].slice(-2).map((r) => [...r.querySelectorAll('.txt > span')].map((s) => `${s.textContent}${s.classList.contains('unsettled') ? '~' : ''}`).join('')));
  check('the dimming does not cross into the transmission before', !rows[0].includes('~') && rows[1] === 'A~B~', JSON.stringify(rows));
  await page.evaluate(() => window.__cw.transcript.setRollingActive(false));

  // the switch in the page: the session is in force only with a running session; the transcript follows the switch and the area
  const inForce = () => page.evaluate(() => window.__cw.transcript.rollingActive);
  check('no session: the option is not in force', (await inForce()) === false);

  // a real session (the page's own path with the context): in force while it runs, nothing dimmed after it ended
  // a saved off stays off, a saved on is on
  const saved = await t.open({ width: 1200, height: 700, lang: 'en', init: () => localStorage.setItem('cw.context_rolling', '0') });
  check('a saved off stays off', (await saved.isChecked('#rolling-check')) === false);
  await saved.context().close();
  // (the sessions below are without the second opinion, which is on by default: what they check is the work of this switch alone)
  // the "revise as it goes" configuration (T48.10, T48.13): the ragchew model and the word lists are read, the library is asked for the preset
  const live = await t.open({ width: 1200, height: 700, lang: 'en', storage: { context_rolling: '1', second_opinion: '0' } });
  await live.evaluate(() => {
    const tr = window.__cw.transcript;
    window.__calls = [];
    window.__settles = 0;
    const set = tr.setRollingActive.bind(tr);
    tr.setRollingActive = (on) => {
      window.__calls.push(on);
      return set(on);
    };
    const settle = tr.settle.bind(tr);
    tr.settle = (c, at) => {
      settle(c, at);
      window.__settles++;
    };
  });
  check('the page keeps the switch from the setting', await live.isChecked('#rolling-check'));
  const fed = await live.feed('ragchew', { context: true, config: { mode: 'fixed', freq_hz: 600 } });
  const calls = await live.evaluate(() => window.__calls);
  check('the option was in force while the session ran and not after it', calls.includes(true) && calls[calls.length - 1] === false, JSON.stringify(calls));
  check('the session ended: nothing is dimmed and no line stands', (await live.locator('#decoded-text .unsettled, #decoded-text .unsettled-start').count()) === 0 && (await live.evaluate(() => window.__cw.transcript.rollingActive)) === false);
  const files = await live.evaluate(() => ({ files: window.__cw.rollingFiles, key: window.__cw.sessionContext }));
  check('the ragchew model and the word list were read and the session asked for the preset', files.files && files.files.lm === true && files.files.words === true && preset(files.key), JSON.stringify(files));
  await live.evaluate(() => document.getElementById('rolling-check').dispatchEvent(new Event('change')));
  check('no line about missing files when all are there', !(await live.textContent('#rolling-note')).includes('not found'), await live.textContent('#rolling-note'));
  check('the engine settled the text during the session (settled events reached the page)', (await live.evaluate(() => window.__settles)) > 0 && fed.audioS > 0, String(await live.evaluate(() => window.__settles)));
  check('no page errors in the session', live.errors.length === 0, live.errors.join(' | '));
  await live.context().close();
  // without the ragchew model: the segments with the standard model, no preset, and the screen says which file is missing
  const nomodel = await t.open({ width: 1200, height: 700, lang: 'en', storage: { context_rolling: '1', second_opinion: '0' } });
  await nomodel.route('**/models/lm-ragchew-open-v2.json', (route) => route.fulfill({ status: 404, body: 'no' }));
  await nomodel.evaluate(() => { window.__settles = 0; const tr = window.__cw.transcript; const settle = tr.settle.bind(tr); tr.settle = (c, at) => { settle(c, at); window.__settles++; }; });
  const fedNo = await nomodel.feed('ragchew', { context: true, config: { mode: 'fixed', freq_hz: 600 } });
  const no = await nomodel.evaluate(() => ({ files: window.__cw.rollingFiles, key: window.__cw.sessionContext, note: document.getElementById('rolling-note').textContent, settles: window.__settles }));
  check('no ragchew model: the page says so and does not ask for the preset', no.files && no.files.lm === false && JSON.parse(no.key)[1] === true && !preset(no.key) && no.note.includes('\nmodels/lm-ragchew-open-v2.json not found') && no.note.includes('standard language model'), JSON.stringify(no));
  check('... the segments still run (settled events)', no.settles > 0 && fedNo.audioS > 0, JSON.stringify(no));
  check('no page errors without the ragchew model', nomodel.errors.length === 0, nomodel.errors.join(' | '));
  await nomodel.context().close();
  const noWords = await t.open({ width: 1200, height: 700, lang: 'en', storage: { context_rolling: '1', second_opinion: '0' } });
  await noWords.route('**/data/scowl-60.txt', (route) => route.fulfill({ status: 404, body: 'no' }));
  await noWords.feed('ragchew', { context: true, config: { mode: 'fixed', freq_hz: 600 } });
  const nw = await noWords.evaluate(() => ({ files: window.__cw.rollingFiles, key: window.__cw.sessionContext, note: document.getElementById('rolling-note').textContent }));
  check('no word list: the preset stays, the page says there is no word bonus', nw.files && nw.files.lm === true && nw.files.words === false && preset(nw.key) && nw.note.includes('\ndata/scowl-60.txt not found') && nw.note.includes('without the word bonus'), JSON.stringify(nw));
  check('no page errors without the word list', noWords.errors.length === 0, noWords.errors.join(' | '));
  check('no page errors', page.errors.length === 0, page.errors.join(' | '));
} catch (e) {
  check('test ran to the end', false, String(e.stack || e));
}
await t.finish();
