// T39.63: the number of channels of the input device is not a warning of the main window; the Audio tab says it next to the
// choice of the channel, with the channel that is selected. The warnings of the browser's processing stay in the main window.
// usage: node tools/web/test-channel-info.mjs   (needs `tools/web/build.sh` first and Playwright for Node)
import { start } from './harness.mjs';
import { openSettings, closeSettings, choose } from './ui.mjs';

const t = await start('channel-info', { fakeAudio: true });
const { check } = t;

try {
  for (const [lang, count, processing] of [['pl', 2, false], ['en', 2, true], ['pl', 1, false]]) {
    // the track reports the channels (and the processing) the test wants; the page reads them with getSettings()
    const page = await t.open({
      lang,
      init: {
        content: `const real = MediaStreamTrack.prototype.getSettings;
          MediaStreamTrack.prototype.getSettings = function () { return { ...real.call(this), channelCount: ${count}, echoCancellation: ${processing} }; };`,
      },
    });
    const what = `${lang}, ${count} ch${processing ? ', echo on' : ''}`;
    await page.click('#run-btn');
    await page.waitForFunction(() => window.__cw.state === 'running', null, { timeout: 15000 });
    const warn = await page.evaluate(() => ({ hidden: document.getElementById('warning-banner').hidden, text: document.getElementById('warning-banner').textContent }));
    check(`${what}: the main window does not mention the channels`, !/kana|channel/i.test(warn.text) && !/miks|mixed/i.test(warn.text), JSON.stringify(warn));
    check(`${what}: the processing warning stays in the main window`, processing ? !warn.hidden && warn.text.length > 0 : warn.hidden, JSON.stringify(warn));
    // the channel is chosen while the decoder is stopped; the note stays after the stop (the device is the same)
    await page.click('#run-btn');
    await page.waitForFunction(() => window.__cw.state === 'idle', null, { timeout: 15000 });
    await openSettings(page, 'audio');
    const info = await page.evaluate(() => ({ hidden: document.getElementById('input-channel-info').hidden, text: document.getElementById('input-channel-info').textContent }));
    if (count > 1) {
      const left = lang === 'pl' ? 'lewy' : 'left';
      check(`${what}: the Audio tab says the channels and the selected channel`, !info.hidden && info.text.includes(String(count)) && info.text.includes(left), JSON.stringify(info));
      check(`${what}: the text does not say the channels are mixed`, !/miks|mixed/i.test(info.text), info.text);
      await choose(page, '#input-channel', 'right');
      const right = lang === 'pl' ? 'prawy' : 'right';
      const after = await page.textContent('#input-channel-info');
      check(`${what}: the note follows the chosen channel`, after.includes(right) && !after.includes(left), after);
    } else {
      check(`${what}: a one-channel device has no note`, info.hidden && info.text === '', JSON.stringify(info));
    }
    await closeSettings(page);
    await page.context().close();
  }
} catch (e) {
  console.log('FAIL exception', e && e.stack ? e.stack : e);
  process.exitCode = 1;
} finally {
  await t.finish();
}
