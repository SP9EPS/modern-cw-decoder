// T67.51: the browser stops the sound of a running session (a call on a phone, a sound device that went away). The page stood at "receiving, level: good" with a
// picture that did not move. It asks the browser to go on, says that no sound comes while it does not, and ends the session with the reason when the sound card was
// unplugged. usage: node tools/web/test-sound-stops.mjs (after build.sh)
import { start } from './harness.mjs';

const t = await start('sound-stops', { fakeAudio: true });
const { check } = t;
const page = await t.open({ lang: 'en', permissions: ['microphone'] });
const until = (fn, arg, ms = 15000) => page.waitForFunction(fn, arg, { timeout: ms }).then(() => true, () => false);
const time = () => page.evaluate(() => window.__cw.stats.streamTime);
const goesOn = async () => until((from) => window.__cw.stats.streamTime > from + 0.5, await time());
await page.click('#run-btn');
await until(() => window.__cw.stats.streamTime > 0.5);

await page.evaluate(() => window.__cw.ctx.suspend());
check('a sound context that was stopped goes on by itself', (await goesOn()) && (await page.evaluate(() => window.__cw.soundStopped)) === null);

// a browser that refuses to go on until the page is touched
await page.evaluate(() => {
  const { ctx } = window.__cw;
  window.__resume = ctx.resume.bind(ctx);
  ctx.resume = () => Promise.reject(new Error('not now'));
  return ctx.suspend();
});
check('while it does not, the status bar says that no sound comes', await until(() => document.getElementById('status-level').textContent === 'no sound, check the input'));
check('and that it waits', await until(() => document.getElementById('status-rx').dataset.state === 'waiting'), await page.textContent('#status-rx'));
await page.evaluate(() => { window.__cw.ctx.resume = window.__resume; });
await page.mouse.click(600, 500);
check('a touch of the page brings the sound back', await goesOn());
await page.evaluate(() => {
  window.__cw.ctx.resume = () => Promise.reject(new Error('not now'));
  return window.__cw.ctx.suspend();
});
await until(() => window.__cw.soundStopped !== null);
await page.evaluate(() => { window.__cw.ctx.resume = window.__resume; });
await page.keyboard.press('Shift');
check('and so does a key', await goesOn());
check('and the words go', await until(() => document.getElementById('status-level').textContent !== 'no sound, check the input'));

// `stop()` of a track tells nobody, so the event of the browser is made here
const unplug = () => page.evaluate(() => {
  const track = window.__cw.stream.getAudioTracks()[0];
  track.stop();
  track.dispatchEvent(new Event('ended'));
});
await unplug();
const ended = () => until(() => window.__cw.state === 'idle' && !document.getElementById('error-banner').hidden);
check('an unplugged sound card ends the session and the page says why', (await ended()) && /The input device ".+" was not found/.test(await page.textContent('#error-banner')), await page.textContent('#error-banner'));
await page.click('#run-btn');
check('Start listens again', (await until(() => window.__cw.state === 'running' && window.__cw.stats.streamTime > 0.5)) && (await page.isHidden('#error-banner')));
await page.click('#run-btn');
await until(() => window.__cw.state === 'idle');
await page.waitForTimeout(300);
check('Stop is no loss of the sound card', await page.isHidden('#error-banner'));
check('no page errors', page.errors.length === 0, page.errors.join(' | '));
await t.finish();
