// T18.6: the side cards (chips, notes of the QSO, exchange of the contest, the DX station), the
// contest catalogue with the line about the rules, sender labels in Ragchew.
// usage: node tools/web/test-cards.mjs (after tools/web/build.sh)
import { start } from './harness.mjs';
import { setMode, withSettings, openSettings, closeSettings, showNotes } from './ui.mjs';

const t = await start('cards');
const { check } = t;
const CLIPBOARD = () => {
  window.__clip = [];
  Object.defineProperty(navigator, 'clipboard', { configurable: true, value: { writeText: async (x) => void window.__clip.push(x) } });
};
const ws = (page, area) => page.click(`[data-ws="${area}"]`);
try {
  // ---- Ragchew: notes of the QSO, chips with countries, sender labels ----
  const page = await t.open({ width: 1200, height: 700, init: CLIPBOARD });
  await setMode(page, 'fixed');
  await withSettings(page, 'mycall', async () => {
    await page.fill('#my-call-input', 'G3XYZ');
    await page.dispatchEvent('#my-call-input', 'change');
  });
  await page.waitForFunction(() => window.__cw.myCall === 'G3XYZ');
  // M1: the QSO notes card is on by default in Ragchew (as in the program); a stored choice of "off" is kept
  check('M1: Ragchew has the notes card by default', (await page.isVisible('#card-notes')) && (await page.isVisible('#side')));
  const kept = await t.open({ width: 1200, height: 700, init: () => { try { localStorage.setItem('cw.qso_notes', '0'); } catch {} } });
  check('M1: a visitor who switched the notes off keeps them off', (await kept.isHidden('#card-notes')) && (await kept.isHidden('#side')));
  await showNotes(kept);
  check('M1: and the switch in the Appearance tab shows them', (await kept.isVisible('#card-notes')) && (await kept.isVisible('#side')));
  await showNotes(page);
  check('M1: the notes card is only in the Ragchew area', await (async () => { await page.click('[data-ws="contest"]'); const hidden = await page.isHidden('#card-notes'); await page.click('[data-ws="ragchew"]'); return hidden; })());
  await page.feed('ragchew', { config: { mode: 'fixed', freq_hz: 600 } });
  check('Ragchew shows the notes card only', (await page.isVisible('#card-notes')) && (await page.isHidden('#card-exchange')) && (await page.isHidden('#card-dx')));
  // T61.4: the transcript is silent for the screen reader line by line; finished rows come once through the polite region
  const a11y = await page.evaluate(() => ({ live: document.getElementById('decoded-text').getAttribute('aria-live'), label: document.getElementById('decoded-text').getAttribute('aria-label'), rows: document.getElementById('learn-rows').getAttribute('aria-label'), announce: document.getElementById('transcript-announce').textContent, shown: document.getElementById('decoded-text').textContent.length }));
  check('T61.4: the transcript has a name and is not live; the announce region carries the finished rows once', a11y.live === 'off' && !!a11y.label && !!a11y.rows && a11y.announce.length > 0 && a11y.announce.length <= a11y.shown + 40, JSON.stringify(a11y));
  const noteBtn = await page.$$eval('.note-input', (els) => els.map((e) => e.getAttribute('aria-label')));
  check('T61.4: the notes inputs keep their names', noteBtn.every((x) => x), JSON.stringify(noteBtn));
  const notes = await page.$$eval('.note-input', (els) => Object.fromEntries(els.map((e) => [e.dataset.note, e.value])));
  check('the notes hold call, name, QTH and RST', notes.their_call === 'DL1ABC' && notes.name === 'HANS' && notes.qth === 'BERLIN' && notes.rst_for_me === '579', JSON.stringify(notes));
  const chips = await page.$$eval('#calls-list .chip', (els) => els.map((e) => ({ text: e.textContent, title: e.title })));
  check('the chips have the callsigns with the number of receptions and the prefix', chips.some((c) => /DL1ABC ×\d · DL/.test(c.text)) && chips.some((c) => /G3XYZ ×\d · G/.test(c.text)), JSON.stringify(chips));
  check('the country of a chip comes from cty.dat', chips.some((c) => c.title.includes('Germany')), JSON.stringify(chips.map((c) => c.title)));
  const senders = await page.$$eval('#decoded-text .row .sender', (els) => els.map((e) => e.textContent));
  check('rows carry the sender labels, a word that is no prefix for the own callsign', senders.includes('DL1ABC') && senders.includes('moje'), JSON.stringify(senders));
  check('the label column is shown in Ragchew', await page.evaluate(() => getComputedStyle(document.querySelector('#decoded-text .row .sender')).display !== 'none'));
  // sort
  const firstNewest = await page.textContent('#calls-list .chip-call >> nth=0');
  await page.click('#calls-sort');
  check('the sort button switches to "najpewniejsze"', (await page.textContent('#calls-sort')) === 'najpewniejsze', await page.textContent('#calls-sort'));
  console.log('INFO first chip newest/surest:', firstNewest, await page.textContent('#calls-list .chip-call >> nth=0'));
  // edit, copy, new QSO
  await page.click('#notes-copy');
  const copied = await page.evaluate(() => window.__clip.at(-1));
  check('"Kopiuj notatkę" copies the line with call, name, QTH and RST', /^\d\d:\d\d:\d\d DL1ABC HANS BERLIN 579$/.test(copied), JSON.stringify(copied));
  await page.click('.note-label >> nth=0');
  check('a click on a label copies the value', (await page.evaluate(() => window.__clip.at(-1))) === 'DL1ABC');
  check('"Nowe QSO" is a button of the card', await page.isVisible('#notes-new'));
  // a note typed after Stop: there is no session to take it, the card keeps it when it is drawn again
  const rig = '.note-input[data-note="rig"]';
  await page.fill(rig, 'ICOM 7300');
  await page.click('[data-ws="contest"]');
  await page.click('[data-ws="ragchew"]');
  const typed = [await page.inputValue(rig)];
  await page.setLang('en');
  typed.push(await page.inputValue(rig));
  await page.setLang('pl');
  check('a note typed after Stop stays when the area or the language changes', (await page.evaluate(() => window.__cw.state)) === 'idle' && typed.every((x) => x === 'ICOM 7300'), JSON.stringify(typed));
  // V10: a sender that was announced and then turned out to be one of two stations loses its label (an empty label event)
  const lab = await page.evaluate(() => {
    const tr = window.__cw.transcript;
    tr.startParagraph({ channel: 9, t_start: 500, clock: '12:00:00' });
    tr.setSender({ channel: 9, t_start: 500, label: 'DL1XYZ', mine: false }, 'moje');
    const before = document.querySelector('#decoded-text .row:last-child .sender').textContent;
    tr.setSender({ channel: 9, t_start: 500, label: '', mine: false }, 'moje');
    return [before, document.querySelector('#decoded-text .row:last-child .sender').textContent];
  });
  check('V10: an empty sender event takes the label back', lab[0] === 'DL1XYZ' && lab[1] === '', JSON.stringify(lab));
  // W4: with the RTTY receiver the cards hold the data of the RTTY text; the notes of "no cards in RTTY" are gone
  await page.click('#mode-rtty-btn');
  check('W4: RTTY: no note says the page has no cards', (await page.$('#side-rtty-note')) === null && (await page.$('#calls-rtty-note')) === null);
  await page.click('#mode-one-btn');
  check('V2: back in CW the chips and the notes are back', (await page.$$('#calls-list .chip')).length >= 2 && (await page.isVisible('#card-notes')) && (await page.$$eval('.note-input', (els) => els.some((e) => e.value === 'HANS'))));
  await page.click('#clear-btn');
  await page.feed('ragchew', { config: { mode: 'fixed', freq_hz: 600 } });
  await page.click('#alert-dismiss-btn');
  await page.waitForTimeout(200);
  await page.shot('t186-ragchew.png');
  check('no page errors (ragchew)', page.errors.length === 0, page.errors.join(' | '));
  await page.context().close(); await kept.context().close();

  // ---- Contest: the catalogue, the rules line, the exchange card ----
  const c = await t.open({ width: 1200, height: 700, init: CLIPBOARD });
  // the catalogue comes from the decoder a moment after the page is loaded
  await c.waitForFunction(() => window.__cw.catalogue.length > 0, null, { timeout: 15000 });
  await setMode(c, 'fixed');
  await ws(c, 'contest');
  const options = await c.$$eval('#contest-select option', (os) => os.map((o) => o.value));
  check('the catalogue lists the contests (also the ones with list files)', options.includes('cqww-cw') && options.includes('arrl-dx-cw') && options.length > 5, JSON.stringify(options));
  // T52.8: the list follows the receiver: CW contests with the CW receiver, RTTY contests with the RTTY one
  check('T52.8: the CW receiver lists no RTTY contest', !options.some((o) => o.endsWith('-rtty') || o === 'arrl-rtty-ru'), JSON.stringify(options));
  await c.click('#mode-rtty-btn');
  const rttyOptions = await c.$$eval('#contest-select option', (os) => os.map((o) => o.value));
  check('T52.8: the RTTY receiver lists the RTTY contests and no CW one', rttyOptions.includes('cqww-rtty') && rttyOptions.includes('arrl-rtty-ru') && rttyOptions.includes('cqwpx-rtty') && !rttyOptions.includes('cqww-cw') && rttyOptions.includes(''), JSON.stringify(rttyOptions));
  await c.click('#mode-one-btn');
  check('T52.8: and back with the CW receiver', (await c.$$eval('#contest-select option', (os) => os.map((o) => o.value))).join() === options.join());
  await openSettings(c, 'context');
  await c.selectOption('#contest-select', 'cqww-cw');
  const rule = await c.evaluate(() => ({ cls: document.getElementById('contest-rule').className, name: document.getElementById('rule-name').textContent, text: document.getElementById('rule-text').textContent, stamp: document.getElementById('rule-stamp').textContent, visible: !document.getElementById('contest-rule').hidden }));
  check('the rules line: assisted, its sentence and the date of the check', rule.visible && rule.cls.includes('assisted') && rule.text.includes('Assisted') && /^Stan na 2026-11-21/.test(rule.stamp), JSON.stringify(rule));
  const src = await c.textContent('#rule-source');
  check('U6: the line under the rule says where it was read (normal size, as in the program)', src.startsWith('Regulamin: https://cqww.com/rules/') && (await c.evaluate(() => parseFloat(getComputedStyle(document.getElementById('rule-source')).fontSize))) >= 12, src);
  check('the manual exchange is not offered while a contest is chosen (as in the program; L6-P4)', await c.isHidden('#exchange-field'));
  await c.selectOption('#contest-select', 'agcw-qrp');
  const forbidden = await c.evaluate(() => { const el = document.getElementById('rule-text'); return { cls: document.getElementById('contest-rule').className, text: el.textContent, color: getComputedStyle(el).color, plain: getComputedStyle(document.getElementById('rule-name')).color }; });
  check('a contest that forbids decoders says so, in the colour of an error', forbidden.cls.includes('forbidden') && forbidden.text.includes('zabrania') && forbidden.color !== forbidden.plain, JSON.stringify(forbidden));
  await closeSettings(c);
  await setMode(c, 'multi');
  check('and the status bar says it in every mode, without the Assisted tag', (await c.isVisible('#status-rule')) && (await c.textContent('#status-rule')) === 'Regulamin zabrania dekoderów' && (await c.isHidden('#assisted-tag')));
  await setMode(c, 'fixed');
  check('also with one signal', (await c.textContent('#status-rule')) === 'Regulamin zabrania dekoderów');
  const names = await c.$$eval('#contest-select option', (os) => os.slice(1).map((o) => o.textContent.toLowerCase()));
  check('the contests are listed by name', names.every((n, i) => i === 0 || names[i - 1] <= n), names.slice(0, 5).join('; '));
  await withSettings(c, 'context', () => c.selectOption('#contest-select', 'arrl-dx-cw'));
  check('arrl-dx-cw (single_ok): no warning with one signal', await c.isHidden('#rule-multi'));
  // T52.8: a contest chosen before the switch of the receiver stays chosen and listed, marked with its mode; nothing is lost
  // (T50.9: a name that already says `(CW)` gets no second mark; a name without it does)
  await withSettings(c, 'context', () => c.selectOption('#contest-select', 'iaru-hf'));
  await c.click('#mode-rtty-btn');
  const markedContest = await c.evaluate(() => document.getElementById('contest-select').selectedOptions[0]?.textContent);
  check('T50.9: a contest whose name has no mode in it is marked [CW] with the RTTY receiver', /\[CW\]$/.test(markedContest), markedContest);
  await c.click('#mode-one-btn');
  await withSettings(c, 'context', () => c.selectOption('#contest-select', 'arrl-dx-cw'));
  await c.click('#mode-rtty-btn');
  const keptContest = await c.evaluate(() => { const s = document.getElementById('contest-select'); return { value: s.value, text: s.selectedOptions[0]?.textContent }; });
  check('T52.8: the chosen CW contest stays chosen with the RTTY receiver; its name already ends in (CW), so no second mark (T50.9)', keptContest.value === 'arrl-dx-cw' && /\(CW\)$/.test(keptContest.text), JSON.stringify(keptContest));
  await c.click('#mode-one-btn');
  const back = await c.evaluate(() => { const s = document.getElementById('contest-select'); return { value: s.value, text: s.selectedOptions[0]?.textContent }; });
  check('T52.8: back with the CW receiver the mark is gone', back.value === 'arrl-dx-cw' && !/\[/.test(back.text), JSON.stringify(back));
  await setMode(c, 'multi');
  check('single_ok + many signals shows the warning (in the status bar, as the program does, and in the rules block of the Context tab)', (await c.isVisible('#status-rule')) && (await c.textContent('#status-rule')).includes('wielokanałowy') && (await c.evaluate(() => document.getElementById('rule-multi').textContent)).includes('wielokanałowy'), await c.textContent('#status-rule'));
  await setMode(c, 'fixed');
  await withSettings(c, 'context', () => c.selectOption('#contest-select', 'cqww-cw'));
  await c.click('#clear-btn');
  await c.feed('contest', { config: { mode: 'fixed', freq_hz: 600 } });
  check('Contest shows the exchange card only', (await c.isVisible('#card-exchange')) && (await c.isHidden('#card-notes')) && (await c.isHidden('#card-dx')));
  const ex = await c.$$eval('#exchange-fields .xarea.run .big', (els) => els.map((e) => e.textContent));
  const caps = await c.$$eval('#exchange-fields .xarea.run .cap', (els) => els.map((e) => e.textContent));
  // decision 2026-11-30: S&P (no own callsign here, the CQ station is DL1ABC): the card is the CQ station's, the answers are in the list
  check('the card has call, report and the zone field; it is pinned to the CQ station (DL1ABC), the callers answer in the list (L6)', ex.join() === 'DL1ABC,5NN,15' && caps.join() === 'ZNAK,RST,STREFA', `${ex} / ${caps}`);
  // T61.4: the buttons say what they hold, not only the number
  const bigLabels = await c.$$eval('#exchange-fields .xarea.run .big', (els) => els.map((e) => e.getAttribute('aria-label')));
  check('T61.4: an exchange button is named "caption: value"', bigLabels.join() === 'ZNAK: DL1ABC,RST: 5NN,STREFA: 15', JSON.stringify(bigLabels));
  // M66 (T66.6): the steps of the QSO, the line of the supposed end (there, empty or not), the state of a field as a shape, the bar of "Poprzednie"
  const m66 = await c.evaluate(() => ({
    steps: [...document.querySelectorAll('#exchange-fields .xstep')].map((e) => `${e.classList.contains('on') ? 'on' : 'off'}:${e.textContent}`),
    end: !!document.querySelector('#exchange-fields .xend'),
    marks: [...document.querySelectorAll('#exchange-fields .xarea.run .cap')].map((e) => e.dataset.mark),
    states: [...document.querySelectorAll('#exchange-fields .xarea.run .cap')].map((e) => e.title),
    prev: [...document.querySelectorAll('#exchange-previous .prev-state')].map((e) => e.className),
  }));
  check('M66: the steps row has CQ and the call as facts and the line of the end is there', m66.steps.length === 3 && m66.steps[0].startsWith('on:') && m66.end, JSON.stringify(m66));
  check('M66: every field of the run area has a shape for its state and a tooltip with the word', m66.marks.length === 3 && m66.marks.every((x) => x) && m66.states.every((x) => x), JSON.stringify(m66));
  check('R4-A3: two fixed areas with their captions: the run station and the caller', (await c.$$eval('#exchange-fields .area-cap', (els) => els.map((e) => e.textContent))).join() === 'Stacja prowadząca (CQ),Wywołujący (QSO)');
  check('... a sender that is known has no addressee line', (await c.$$('#exchange-fields .xarea.run .addressee')).length === 0);
  // the field heard four times (the scene gives one hearing per exchange now: the count is set here)
  await c.evaluate(() => {
    window.__cw.sideCards.data.exchange.times = 4;
    window.__cw.sideCards.data.exchange.run.times = 4;
    window.__cw.sideCards.render();
  });
  check('M8: the count is one wording under the whole exchange, not under the field', /^słyszane \d+×$/.test(await c.textContent('#exchange-fields .xarea.run .exchange-seen')) && (await c.$$('#exchange-fields .times')).length === 0, await c.textContent('#exchange-fields .xarea.run .exchange-seen'));
  // T52.9: an exchange with two fields (CQ WW RTTY: zone, then state or province) has a fourth column; any other has three
  const twoFields = await c.evaluate(() => {
    const x = window.__cw.sideCards.data.exchange;
    const area = (sel) => [...document.querySelectorAll(`#exchange-fields .xarea.${sel} .xf`)].map((f) => [f.querySelector('.cap').textContent, f.querySelector('.big').textContent, [...f.querySelectorAll('.altval')].map((a) => a.textContent)]);
    const before = area('run').length;
    x.two_fields = true;
    x.run.field2 = 'CA';
    x.run.alts2 = ['ON'];
    window.__cw.sideCards.render();
    const during = area('run');
    const row = document.querySelector('#exchange-fields .xarea.run .xrow');
    const overflow = row.scrollWidth - row.clientWidth;
    const words = document.querySelector('#exchange-line') ? document.querySelector('#exchange-line').textContent : '';
    delete x.two_fields;
    delete x.run.field2;
    delete x.run.alts2;
    window.__cw.sideCards.render();
    return { before, during, after: area('run').length, words, overflow };
  });
  check('T52.9: a two-field exchange has a fourth column with its caption, value and other readings; the first three stay', twoFields.before === 3 && twoFields.during.length === 4 && twoFields.during[2][0] === 'STREFA' && twoFields.during[3][0] === 'STAN/PROW.' && twoFields.during[3][1] === 'CA' && twoFields.during[3][2].length === 1 && twoFields.during[3][2][0].includes('ON') && twoFields.after === 3 && twoFields.overflow <= 1, JSON.stringify(twoFields));
  await c.setViewportSize({ width: 820, height: 700 });
  check('M8/RU-10: the one-line form has both areas, the run station first, a bar between them, the sender with a colon', /^DL1ABC: 5NN 15 · słyszane \d+× \| S52AB: 5NN 15(?: · słyszane \d+×)?$/.test(await c.textContent('#exchange-line')), await c.textContent('#exchange-line'));
  await c.setViewportSize({ width: 1200, height: 700 });
  // U4: a second value heard for the field is labelled
  await c.evaluate(() => {
    window.__cw.sideCards.data.exchange.run.alts = ['14'];
    window.__cw.sideCards.render();
  });
  check('U4: the other value of the field says what it is ("albo: 14")', (await c.textContent('#exchange-fields .xarea.run .altval')) === 'albo: 14', await c.textContent('#exchange-fields .altval'));
  // V3 / V7: the sender the text names is the call of the card and is said in the note; a zone that does not fit says
  // which callsign it was checked against
  await c.evaluate(() => {
    const x = window.__cw.sideCards.data.exchange;
    x.run.alts = [];
    x.run.call = 'SP9ABC';
    x.run.zone_ok = false;
    x.run.zone_note = { zone: 15, call: 'DL1ABC', allowed: [14] };
    window.__cw.sideCards.render();
  });
  check('V7: the warning says which callsign the zone was checked against (tooltip and a line under the value)', (await c.getAttribute('.xarea.run .warn-mark', 'title')) === 'strefa 15 nie pasuje do DL1ABC (strefy kraju: 14)' && (await c.textContent('.xarea.run .zone-note')) === '15 ≠ DL1ABC (strefy: 14)', `${await c.getAttribute('.xarea.run .warn-mark', 'title')} / ${await c.textContent('.xarea.run .zone-note')}`);
  // T23.6 / T39.49: a chip never shows more than two unknown characters, and the call field is a dash for such a callsign
  const tooUnknown = await c.$$eval('.chip-call', (els) => els.map((e) => e.textContent).filter((s) => (s.match(/\?/g) || []).length > 2 || 3 * (s.match(/\?/g) || []).length > s.length));
  check('T23.6: no chip of the weak scene is more than half unknown', tooUnknown.length === 0, JSON.stringify(tooUnknown));
  // R4-A3: a zone that does not fit on weak evidence: no warning mark, a quiet note `DL1ABC: strefa CQ 14?`
  await c.evaluate(() => {
    window.__cw.sideCards.data.exchange.run.zone_ok = null;
    window.__cw.sideCards.render();
  });
  check('R4-A3: weak evidence: no warning mark and a quiet note with the callsign and the zones of its country', (await c.locator('.xarea.run .warn-mark').count()) === 0 && (await c.textContent('.xarea.run .zone-note')) === 'DL1ABC: strefa CQ 14?' && (await c.getAttribute('.xarea.run .zone-note', 'class')).includes('passive'), await c.textContent('.xarea.run .zone-note'));
  await c.evaluate(() => {
    const x = window.__cw.sideCards.data.exchange;
    x.sender = false;
    x.call = 'S52AB';
    x.zone_ok = null;
    x.zone_note = null;
    x.run.zone_note = null;
    x.caller.call = '?';
    x.caller.to = 'S52AB';
    window.__cw.sideCards.render();
  });
  // L5-B1, decision 2026-11-30: an unknown sender is "?" and the callsign heard is the addressee, small, in the card and in the line
  check('an unknown sender: the big text is "?" and the callsign heard is the addressee, small: "do S52AB"', (await c.textContent('#exchange-fields .xarea.caller .big >> nth=0')) === '?' && (await c.textContent('#exchange-fields .xarea.caller .addressee')) === 'do S52AB');
  await c.setViewportSize({ width: 820, height: 700 });
  check('L5-B1: the one-line form says the same: "?: 5NN 15 · do S52AB" (after the run station, RU-10)', /^SP9ABC: 5NN 15(?: · słyszane \d+×)? \| \?: 5NN 15 · do S52AB/.test(await c.textContent('#exchange-line')), await c.textContent('#exchange-line'));
  await c.setViewportSize({ width: 1200, height: 700 });
  await c.click('#exchange-fields .big >> nth=1');
  check('a click on a field copies it', (await c.evaluate(() => window.__clip.at(-1))) === '5NN');
  await c.waitForTimeout(200);
  await c.shot('t186-contest.png');
  // U5: between 761 and 899 px the side panel is left out (as the program's below 900) and the exchange is one line
  check('U5: no exchange line while the side panel is there (1200 px)', await c.isHidden('#exchange-line'));
  await c.setViewportSize({ width: 800, height: 700 });
  await c.waitForTimeout(150);
  const line = await c.textContent('#exchange-line');
  check('U5: at 800 px the card is out and the exchange is one line', (await c.isHidden('#card-exchange')) && (await c.isVisible('#exchange-line')) && /5NN 15 · do S52AB|S52AB 5NN 15/.test(line), line);
  await c.setViewportSize({ width: 390, height: 844 });
  await c.waitForTimeout(150);
  // T67.38p: an open page that becomes narrow folds its cards; the switch opens them
  check('T67.38p: a page that becomes narrow folds the cards', (await c.isHidden('#card-exchange')) && (await c.getAttribute('#side-toggle', 'aria-expanded')) === 'false');
  await c.click('#side-toggle');
  check('U5: on a phone the cards stay below the text and the line is not needed', (await c.isVisible('#card-exchange')) && (await c.isHidden('#exchange-line')));
  await c.setViewportSize({ width: 1200, height: 700 });
  check('no page errors (contest)', c.errors.length === 0, c.errors.join(' | '));
  // T57.3: in SP DX `R` is a province and also the confirmation of the answer (`R 5NN 15 TU`): it is not the field of the run station's exchange
  await withSettings(c, 'context', () => c.selectOption('#contest-select', 'spdx'));
  await c.click('#clear-btn');
  await c.feed('contest', { config: { mode: 'fixed', freq_hz: 600 } });
  const spdxFields = await c.evaluate(() => {
    const x = window.__cw.sideCards.data.exchange;
    const all = [x.run, x.caller, ...(x.previous || [])].filter(Boolean);
    return all.map((a) => [a.call || a.sender || null, a.field ?? a.exchange?.field ?? null, (a.alts || a.exchange?.alts || [])]);
  });
  check('T57.3: SP DX, the confirmation R of the answer is no field and no alternative of any exchange on the card', !JSON.stringify(spdxFields).includes('"R"') && JSON.stringify(spdxFields).length > 20, JSON.stringify(spdxFields));
  await c.context().close();

  // ---- DX: the rhythm of the DX station ----
  const d = await t.open({ width: 1200, height: 700, init: CLIPBOARD });
  await setMode(d, 'fixed');
  await withSettings(d, 'mycall', async () => {
    await d.fill('#my-call-input', 'SP9XYZ');
    await d.dispatchEvent('#my-call-input', 'change');
  });
  await d.waitForFunction(() => window.__cw.myCall === 'SP9XYZ');
  await ws(d, 'dx');
  check('DX shows the DX card with the callsign field', (await d.isVisible('#card-dx')) && (await d.isVisible('#dx-call-input')) && (await d.isHidden('#card-notes')));
  await d.fill('#dx-call-input', 'zl7dx');
  await d.dispatchEvent('#dx-call-input', 'change');
  await d.feed('dx', { config: { mode: 'fixed', freq_hz: 600 } });
  check('the DX callsign is kept in upper case', (await d.inputValue('#dx-call-input')) === 'ZL7DX');
  const listens = await d.textContent('#dx-listens');
  // cw-v1-s-v5 reads "UP 2 ZL7DX" of this scene whole (cw-v1-s-v4 glued the "2" to the callsign and
  // the card read "UP", decision of 2026-11-22; expectation back to "UP 2" in T21.15;
  // cw-v1-s-v6 reads it whole as well, T21.28)
  // T23.7: the caption SŁUCHA stands over the value, the station at 36 px and its age beside it (without brackets since FUNC3.4, as the program)
  const listenCap = await d.$eval('#dx-listen-cap', (e) => e.firstChild?.textContent ?? ''); // the caption without its ⓘ
  check('T23.7: "SŁUCHA" is the caption and "UP 2 age" the value', listenCap === 'SŁUCHA' && /^UP 2 \d+ (s|min) temu$/.test(listens), `${listenCap} | ${listens}`);
  // (found and read in one step: the value is drawn again each second, and an element taken out of the page has no style)
  check('T23.7: the station is at 36 px', (await d.evaluate(() => getComputedStyle(document.querySelector('#dx-listens .dx-val')).fontSize)) === '36px');
  check('M2: the rate is stations per hour (a whole number) or a dash', /^Tempo: (\d+|—) QSO\/h$/.test(await d.textContent('#dx-rate')), await d.textContent('#dx-rate'));
  // T39.54: the caption row under the title holds the DX station's report ("RST 5NN") or is hidden; the program's rule
  const rstHidden = await d.isHidden('#dx-rst');
  const rstText = await d.textContent('#dx-rst');
  check('T39.54: the report row is hidden without a report, else "RST <report>" under the title', rstHidden ? rstText === '' : /^RST \S+$/.test(rstText), `${rstHidden} | ${rstText}`);
  // V6: in a narrow window the DX card is one line above the text
  await d.setViewportSize({ width: 820, height: 700 });
  check('V6: below 900 px the side panel is gone and the DX line is there', (await d.isHidden('#side')) && (await d.isVisible('#dx-line')));
  const dxLine = await d.textContent('#dx-line-text');
  check('V6: the line has the callsign, where it listens and the rate', /^ZL7DX( · .+ \(\d+ s temu\))? · (\d+|—)\/h$/.test(dxLine), dxLine);
  await d.setViewportSize({ width: 1200, height: 700 });
  check('V6: and in a wide window the line is hidden and the card is shown', (await d.isHidden('#dx-line')) || !(await d.evaluate(() => getComputedStyle(document.getElementById('dx-line')).display !== 'none')));
  const worked = await d.$$eval('#dx-worked li', (els) => els.map((e) => ({ text: e.textContent, mine: e.classList.contains('mine') })));
  const workedStyle = await d.evaluate(() => {
    const li = document.querySelector('#dx-worked li');
    return li ? { overflow: getComputedStyle(li).textOverflow, nowrap: getComputedStyle(li).whiteSpace, title: li.title, fits: li.scrollWidth <= li.clientWidth + 1 || getComputedStyle(li).textOverflow === 'ellipsis' } : null;
  });
  check('I12: the worked list cuts a long country with an ellipsis and has the whole line in the tooltip', workedStyle && workedStyle.overflow === 'ellipsis' && workedStyle.nowrap === 'nowrap' && workedStyle.title.includes('\n'), JSON.stringify(workedStyle));
  check('the answered stations have a country, the own callsign is marked', worked.some((w) => /JA1ABC\s+Japan/.test(w.text)) && worked.some((w) => w.mine && w.text.includes('SP9XYZ')), JSON.stringify(worked));
  // R-J.2: `TU5` with an unsure `5` reads `TU?` (no known digit): not a chip; real callsigns stay
  const dxChips = await d.$$eval('#calls-list .chip-call', (els) => els.map((e) => e.textContent.trim()));
  console.log('INFO DX chips:', JSON.stringify(dxChips));
  check('the DX scene has no "TU?" chip and no chip without a known digit', !dxChips.some((c) => /^TU\?/.test(c) || !/[0-9]/.test(c)), JSON.stringify(dxChips));
  check('the SP9XYZ and ZL7DX chips remain', dxChips.some((c) => c.startsWith('SP9XYZ')) && dxChips.some((c) => c.startsWith('ZL7DX')), JSON.stringify(dxChips));
  // M66 (T66.7): the limits of the card are in the tooltip of ⓘ beside the caption, the rate
  // (and the report) are tiles, a worked station is a framed chip
  const m667 = await d.evaluate(() => ({
    limits: document.getElementById('dx-limits').getBoundingClientRect().height === 0 && (document.querySelector('#dx-listen-cap .dx-info')?.title || '').length > 20 && document.querySelector('#dx-listen-cap .dx-info').getBoundingClientRect().width > 0,
    tile: getComputedStyle(document.getElementById('dx-rate')).borderTopWidth,
    chip: getComputedStyle(document.querySelector('#dx-worked li')).borderTopWidth,
  }));
  check('M66: the limits are in the tooltip of ⓘ, the rate is a tile and a worked station a framed chip', m667.limits && m667.tile === '1px' && m667.chip === '1px', JSON.stringify(m667));
  // R-J.3: the scrolling list shows whole rows: its height is a multiple of the row height, at least
  // four rows are visible, and the bottom edge of the last visible row is inside the box (1 px slack)
  const rows = await d.evaluate(() => {
    const ul = document.getElementById('dx-worked');
    while (ul.children.length < 7) ul.appendChild(ul.children[0].cloneNode(true));
    const box = ul.getBoundingClientRect();
    const lis = [...ul.children].map((li) => li.getBoundingClientRect());
    const visible = lis.filter((r) => r.top >= box.top - 0.5 && r.top < box.bottom - 0.5);
    return { box: box.height, row: lis[0].height, visible: visible.length, over: Math.max(...visible.map((r) => r.bottom - box.bottom)) };
  });
  check('the DX list shows at least 4 whole rows, its height is a multiple of the row height', rows.visible >= 4 && Math.abs(rows.box / rows.row - Math.round(rows.box / rows.row)) < 0.01 && rows.over <= 1, JSON.stringify(rows));
  // the suggestion: without a DX callsign the card proposes the station that is heard most
  await d.fill('#dx-call-input', '');
  await d.dispatchEvent('#dx-call-input', 'change');
  await d.feed('dx', { config: { mode: 'fixed', freq_hz: 600 } });
  const suggest = await d.evaluate(() => ({ shown: !document.getElementById('dx-suggest-btn').hidden, text: document.getElementById('dx-suggest-btn').textContent }));
  console.log('INFO suggestion:', JSON.stringify(suggest));
  if (suggest.shown) {
    await d.click('#dx-suggest-btn');
    check('"Ustaw" puts the suggested callsign into the field', /^[A-Z0-9/]{3,}$/.test(await d.inputValue('#dx-call-input')), await d.inputValue('#dx-call-input'));
  } else {
    check('the suggestion is shown without a DX callsign', false, JSON.stringify(suggest));
  }
  await d.fill('#dx-call-input', 'ZL7DX');
  await d.dispatchEvent('#dx-call-input', 'change');
  await d.click('#clear-btn');
  await d.feed('dx', { config: { mode: 'fixed', freq_hz: 600 } });
  await d.click('#alert-dismiss-btn');
  await d.waitForTimeout(200);
  await d.shot('t186-dx.png');
  check('no page errors (dx)', d.errors.length === 0, d.errors.join(' | '));
} catch (e) {
  check('test ran to the end', false, String(e.stack || e));
}
await t.finish();
