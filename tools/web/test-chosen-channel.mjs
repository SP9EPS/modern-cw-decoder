// T67.50c: on a phone the line of the exchange is that of the channel whose text was chosen (c3), and a station of the queue has its mark before its
// role on the waterfall, as in the program (c4). All callsigns are invented.
// usage: node tools/web/test-chosen-channel.mjs (after tools/web/build.sh)
import { start } from './harness.mjs';

const t = await start('chosen-channel', { fakeAudio: true });
const { check } = t;
const area = (call, field) => ({ call, to: null, report: field ? '5NN' : null, field, field_display: field, times: 1, alts: [], zone_ok: null, zone_note: null });
const channel = (id, hz, run, caller) => ({ channel: id, was: [], hz, t_last: id, closed_for: null, row: { run: run.call, caller: caller.call, warn: false, run_warn: false, caller_warn: false }, run, caller, previous: [], swapped: false, swappable: true });
const first = channel(1, 600, area('DL1ABC', '14'), area('S52AB', '15'));
const second = channel(2, 900, area('OK1ABC', '16'), area('SP9ABC', '17'));
const cards = (channels, follow) => JSON.stringify({ workspace: 'contest', calls: [], channel_calls: [], dx: null, notes: null, exchange: { caption: 'zone', ...second.caller, sender: true, run: second.run, caller: second.caller, swapped: false, swappable: true, previous: [], follow, channels } });

try {
  for (const [width, height] of [[390, 844], [360, 640]]) {
    const page = await t.open({ width, height, lang: 'pl', init: () => { localStorage.setItem('cw.ws', 'contest'); } });
    await page.waitForFunction(() => window.__cw && window.__cw.loaded, null, { timeout: 30000 });
    await page.click('#mode-many-btn');
    await page.evaluate(() => window.__cwTest.inject([1, 2, 3].map((channel) => ({ type: 'opened', channel, freq_hz: 300 + 300 * channel, time_s: 0 }))));
    const say = (channels, follow = 2) => page.evaluate((j) => window.__cwTest.cardsJson(j), cards(channels, follow));
    const line = () => page.evaluate(() => { const e = document.getElementById('exchange-line'); return e.hidden || !e.offsetParent ? '' : e.textContent; });
    const what = `${width}x${height}`;
    await say([first, second]);
    check(`${what}: with no choice the line is of the station that spoke last`, /^900: OK1ABC/.test(await line()), await line());
    await page.selectOption('#channel-select', '1');
    check(`${what}: the chosen channel has its own exchange at once`, /^600: DL1ABC/.test(await line()) && !/OK1ABC|SP9ABC/.test(await line()), await line());
    await say([first, second]);
    check(`${what}: ... and keeps it when another station speaks`, /^600: DL1ABC/.test(await line()), await line());
    await page.selectOption('#channel-select', '2');
    check(`${what}: the other one too`, /^900: OK1ABC/.test(await line()) && !/DL1ABC|S52AB/.test(await line()), await line());
    await page.selectOption('#channel-select', '3');
    check(`${what}: a channel without an exchange does not show that of another station`, (await line()) === '', await line());
    await page.selectOption('#channel-select', '1');
    await say([second]);
    check(`${what}: neither does one whose card is gone`, (await line()) === '', await line());
    await say([first, second]);
    check(`${what}: which has its exchange again when the card is back`, /^600: DL1ABC/.test(await line()), await line());
    await say([]);
    check(`${what}: without the cards per channel the exchange is of all stations: not under the text of one`, (await line()) === '', await line());
    await page.selectOption('#channel-select', '');
    check(`${what}: ... and it is there again under the text of all`, /OK1ABC/.test(await line()), await line());
    await say([first, second]);
    check(`${what}: all channels again: the last speaker`, /^900: OK1ABC/.test(await line()), await line());
    check(`${what}: no page errors`, page.errors.length === 0, page.errors.join(' | '));
    if (width === 390) {
      const drawn = await page.evaluate(() => {
        const { wf } = window.__cw;
        const proto = CanvasRenderingContext2D.prototype;
        const { fillText } = proto;
        const got = [];
        wf.anim.labels = true;
        wf.setMarkers([{ hz: 600, label: 'CQ DL1ABC', short: '600 Hz', channel: 1, call: 'CQ DL1ABC', tag: '1' }], null);
        proto.fillText = function (s, ...a) { got.push(s); return fillText.call(this, s, ...a); };
        try { wf.draw(); } finally { proto.fillText = fillText; }
        return got;
      });
      check('the mark of the queue stands before the role', drawn.includes('[1] CQ DL1ABC'), JSON.stringify(drawn));
    }
    await page.context().close();
  }
} catch (e) {
  check('the test ran to the end', false, String(e.stack || e));
}
await t.finish();
