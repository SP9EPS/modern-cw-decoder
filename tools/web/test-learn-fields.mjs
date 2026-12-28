// T56.4, T56.6: the numeric fields of the Learn area ("Max speed", "Min strength", "Own tone") take a comma or a point, show the value that is in force,
// clamp what is out of range and say so, and refuse what is no number with a visible note (nothing is stored silently). usage: node tools/web/test-learn-fields.mjs
import fs from 'node:fs';
import { start } from './harness.mjs';

const t = await start('learn-fields', { fakeAudio: true });
const { check } = t;
const stored = (page, k) => page.evaluate((key) => localStorage.getItem(`cw.${key}`), k);

try {
  for (const lang of ['pl', 'en']) {
    const page = await t.open({ width: 1200, height: 800, lang });
    await page.click('#ws-learn-btn');
    const point = lang === 'en' ? '.' : ',';
    // "11,7" is 11.7 dB, not 117 and not 40 (T56.4)
    await page.fill('#stations-min-snr', '11,7');
    await page.press('#stations-min-snr', 'Tab');
    check(`${lang}: 11,7 is taken as 11.7 dB`, (await stored(page, 'learn_min_snr')) === '11.7' && (await page.inputValue('#stations-min-snr')) === `11${point}7`, await page.inputValue('#stations-min-snr'));
    check(`${lang}: a good value has no note`, !(await page.isVisible('#stations-note')));
    await page.fill('#stations-min-snr', '12.5');
    await page.press('#stations-min-snr', 'Tab');
    check(`${lang}: a point works too`, (await stored(page, 'learn_min_snr')) === '12.5' && (await page.inputValue('#stations-min-snr')) === `12${point}5`);
    // a text that is no number: the previous value stays, the note says so
    await page.fill('#stations-min-snr', 'abc');
    await page.press('#stations-min-snr', 'Tab');
    check(`${lang}: no number keeps the value and says so`, (await stored(page, 'learn_min_snr')) === '12.5' && (await page.inputValue('#stations-min-snr')) === `12${point}5` && (await page.isVisible('#stations-note')), await page.textContent('#stations-note'));
    // out of range is clamped and shown (T56.6)
    await page.fill('#stations-max-wpm', '99');
    await page.press('#stations-max-wpm', 'Tab');
    check(`${lang}: 99 WPM is 60 in the field and in the store`, (await page.inputValue('#stations-max-wpm')) === '60' && (await stored(page, 'learn_max_wpm')) === '60' && (await page.isVisible('#stations-note')));
    await page.fill('#stations-max-wpm', '1');
    await page.press('#stations-max-wpm', 'Tab');
    check(`${lang}: 1 WPM is 5`, (await page.inputValue('#stations-max-wpm')) === '5' && (await stored(page, 'learn_max_wpm')) === '5');
    await page.fill('#stations-max-wpm', '12');
    await page.press('#stations-max-wpm', 'Tab');
    check(`${lang}: a good speed clears the note`, !(await page.isVisible('#stations-note')) && (await stored(page, 'learn_max_wpm')) === '12');
    // the own tone: 2000 passes 200 on its way, the end is settled on leaving the field (T56.6)
    // the field is disabled without a capture (no monitor to tune), so the typing is replayed on the element
    const type = (v) =>
      page.evaluate((x) => {
        const el = document.getElementById('learn-tone-hz');
        el.value = x;
        el.dispatchEvent(new Event('input', { bubbles: true }));
        el.dispatchEvent(new Event('change', { bubbles: true }));
      }, v);
    await type('2000');
    check(`${lang}: 2000 Hz is 1500, not 200`, (await page.inputValue('#learn-tone-hz')) === '1500' && (await stored(page, 'learn_tone_hz')) === '1500' && !(await page.$eval('#learn-tone-note', (e) => e.hidden)), `${await page.inputValue('#learn-tone-hz')} ${await stored(page, 'learn_tone_hz')}`);
    await type('700');
    check(`${lang}: 700 Hz is kept without a note`, (await stored(page, 'learn_tone_hz')) === '700' && (await page.$eval('#learn-tone-note', (e) => e.hidden)));
    // T56.5: before Start the switch is free, a WAV file has no monitor sound and the page says so
    check(`${lang}: the switch of the monitor is free before Start`, !(await page.isDisabled('#learn-monitor-on')) && (await page.$eval('#learn-nosound-note', (e) => e.hidden)));
    await page.setInputFiles('#open-wav-input', { name: 'scene.wav', mimeType: 'audio/wav', buffer: fs.readFileSync('testdata/web/scene-ragchew-8k.wav') });
    await page.waitForFunction(() => !document.getElementById('learn-nosound-note').hidden, null, { timeout: 15000 });
    check(`${lang}: a WAV file says it has no monitor sound`, (await page.textContent('#learn-nosound-note')).length > 30 && (await page.isDisabled('#learn-monitor-on')), await page.textContent('#learn-nosound-note'));
    // T67.50a: "Repeats" hides text without the mask too, and the note says so while that aid is on
    const more = () => page.textContent('#learn-nosound-more');
    const name = (await page.textContent('[data-i18n="learn_repeats"]')).trim();
    const withAid = await more();
    const aid = (on) => page.$eval('#learn-repeats-on', (e, v) => { if (e.checked !== v) e.click(); }, on);
    await aid(false);
    const withoutAid = await more();
    await aid(true);
    check(`${lang}: the note names the aid that hides repeats, only while it is on`, withAid.includes(name) && withAid.length > 30 && withoutAid === '' && (await more()) === withAid, JSON.stringify([withAid, withoutAid]));
    const more1 = () => page.$eval('#learn-nosound-more', (e) => e.getBoundingClientRect().width > 20);
    const size = page.viewportSize();
    await page.setViewportSize({ width: 1024, height: 768 });
    const high = await more1();
    await page.setViewportSize({ width: 1024, height: 600 });
    check(`${lang}: a low window has it in the tooltip, a usual one in sight`, high && !(await more1()) && (await page.getAttribute('#learn-nosound-note', 'title')) === withAid.trim());
    await page.setViewportSize(size);
    // B8 (T67.46c): the reason is that the mask hides text that cannot be heard, so without the mask there is no warning
    await page.uncheck('#learn-mask');
    const without = await page.waitForFunction(() => document.getElementById('learn-nosound-note').hidden, null, { timeout: 5000 }).then(() => true, () => false);
    check(`${lang}: ... and not while the mask is off`, without && (await page.isDisabled('#learn-monitor-on')));
    await page.check('#learn-mask');
    check(`${lang}: ... with the mask it says so again`, await page.waitForFunction(() => !document.getElementById('learn-nosound-note').hidden, null, { timeout: 5000 }).then(() => true, () => false));
    check(`${lang}: no page errors`, (page.errors || []).length === 0, JSON.stringify(page.errors));
    await page.close?.();
  }
} catch (e) {
  check('test ran to the end', false, String(e.stack || e));
}
await t.finish();
