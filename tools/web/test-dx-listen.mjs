// FUNC3.3: the callers of the DX station are read next to it (the setting `#dx-listen-check`; `cw_engine::pileup` and `cw_lang::dxlisten` in
// the decoder; the program: `Setting::DxListen`). Off by default, in the DX area only, and the text of the DX station does not change.
// usage: node tools/web/test-dx-listen.mjs (after tools/web/build.sh)
import { start } from './harness.mjs';
import { choose, setMode, withSettings } from './ui.mjs';

const t = await start('dx-listen');
const { check } = t;
try {
  const page = await t.open({ width: 1200, height: 700, lang: 'en', storage: { ws: 'dx', dxcall: 'ZL7DX' } });
  // the DX card and the text of a session
  const run = async (listen) => {
    await page.evaluate(() => { window.__cw.lastCards = null; });
    await page.feed('dxup', { config: { mode: 'fixed', freq_hz: 600, workspace: 'dx', dx_call: 'ZL7DX', dx_listen: listen } });
    const got = await page.evaluate(() => ({ dx: window.__cw.lastCards && window.__cw.lastCards.dx, text: window.__cwTest.text() }));
    await page.evaluate(() => document.getElementById('clear-btn').click());
    return got;
  };
  const off = await run(false);
  const on = await run(true);
  check('the DX card has a list of answered stations in both runs', off.dx && on.dx && off.dx.worked.length > 0 && on.dx.worked.length === off.dx.worked.length, JSON.stringify(off.dx));
  check('off: the card has no place where the station listens', !('listens_at' in off.dx));
  check('on: the card has it, unknown where no caller is heard', on.dx.listens_at && on.dx.listens_at.offset_hz === null && on.dx.listens_at.recent > 0, JSON.stringify(on.dx.listens_at));
  check('the text of the DX station is the same', off.text === on.text && off.text.length > 20);

  // the setting: off by default, stored, and sent to a running session at once
  await page.evaluate(() => {
    window.__sentViews = [];
    const w = window.__cw.worker;
    const post = w.postMessage.bind(w);
    w.postMessage = (m, ...r) => { if (m.type === 'view') window.__sentViews.push(m.view); return post(m, ...r); };
    window.__cw.state = 'running';
  });
  const last = () => page.evaluate(() => window.__sentViews.at(-1).dx_listen);
  await withSettings(page, 'decoder', async () => {
    check('the switch is off by default', !(await page.isChecked('#dx-listen-check')));
    await page.check('#dx-listen-check');
    check('switched on: stored and sent', (await last()) === true && (await page.evaluate(() => localStorage.getItem('cw.dx_listen'))) === '1');
    check('it can work: no line under it', await page.isHidden('#dx-listen-off'));
    await setMode(page, 'multi');
    check('many signals: the line says that it does not work now', await page.isVisible('#dx-listen-off'));
    await setMode(page, 'fixed');
    await choose(page, '#decoder-select', 'classic');
    check('the classic decoder: the same line', await page.isVisible('#dx-listen-off'));
    await choose(page, '#decoder-select', 'neural');
    check('... and it goes', await page.isHidden('#dx-listen-off'));
    await page.uncheck('#dx-listen-check');
    check('switched off: stored and sent', (await last()) === false && (await page.evaluate(() => localStorage.getItem('cw.dx_listen'))) === '0');
  });
} catch (e) {
  check('test ran to the end', false, String(e.stack || e));
}
await t.finish();
