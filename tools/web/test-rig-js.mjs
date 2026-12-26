// T40.11b: web/rig.js, the conversion and the rules of tuning (the numbers of the Rust tests of cw-rig and cw-app), and the link against a
// fake bridge (no browser).
import { audioToRf, radioToneOfRf, tuneTarget, planTune, RigLink, khzText, operatorTransmits, STALE_AFTER_S } from '../../web/rig.js';

const results = [];
const check = (name, ok, detail = '') => {
  results.push(ok);
  console.log(`${ok ? 'PASS' : 'FAIL'} ${name}${ok || !detail ? '' : ' | ' + detail}`);
};
const near = (a, b) => Math.abs(a - b) < 1e-6;
const sig = { display: 'signal', pitchHz: 600 };
const car = { display: 'carrier', pitchHz: 600 };
const st = (mode, ptt = false) => ({ freq_hz: 7030000, mode, ptt });

// conversion (SPEC: f = qrg + s (a - d))
check('CW, signal display: 800 Hz is 200 Hz above the pitch', near(audioToRf(st('CW'), 800, sig), 7030200));
check('CW-R, signal display: the other way round', near(audioToRf(st('CW-R'), 800, sig), 7029800));
check('USB, carrier display: the tone is the offset', near(audioToRf(st('USB'), 1500, car), 7031500));
check('LSB, carrier display: below the dial', near(audioToRf(st('LSB'), 1500, car), 7028500));
check('a mode without a rule gives null', audioToRf(st('FM'), 800, sig) === null);
check('tune target: the clicked signal lands on the pitch (CW)', near(tuneTarget(st('CW'), 800, sig), 7030200));
check('radio tone of an RF: CW, 100 Hz above the displayed signal is heard at pitch + 100', near(radioToneOfRf(st('CW'), 7030100, sig), 700));
check('radio tone of an RF: CW-R, the tone falls as the frequency rises', near(radioToneOfRf(st('CW-R'), 7030100, sig), 500));
check('radio tone of an RF: it maps back to the same frequency', [st('CW'), st('CW-R')].every((s) => near(audioToRf(s, radioToneOfRf(s, 7030250, sig), sig), 7030250)));
check('tune target: carrier display in CW moves the dial by the offset above the pitch', near(tuneTarget(st('CW'), 800, car), 7030200));
check('khzText has a tenth', khzText(7030123) === '7030.1');

// the rules, in order
const fresh = (mode, ptt) => ({ state: st(mode, ptt), ageS: 0.2 });
const plan = (o) => planTune({ enabled: true, connected: true, reading: fresh('CW', false), audioHz: 800, conv: sig, ...o });
check('rule: setting off', plan({ enabled: false }).why === 'off');
check('rule: no radio', plan({ connected: false }).why === 'noradio');
check('rule: no reading', plan({ reading: null }).why === 'stale');
check('rule: a stale reading', plan({ reading: { state: st('CW'), ageS: STALE_AFTER_S + 1 } }).why === 'stale');
check('rule: transmitting', plan({ reading: fresh('CW', true) }).why === 'tx');
check('rule: PTT unknown', plan({ reading: fresh('CW', null) }).why === 'ptt');
check('rule: a mode without a rule is out of range', plan({ reading: fresh('FM', false) }).why === 'range');
const ok = plan({});
check('plan CW: set 200 Hz up, every tone 200 Hz down', ok.ok && near(ok.targetHz, 7030200) && near(ok.shiftAudioHz, -200), JSON.stringify(ok));
const okr = plan({ reading: fresh('CW-R', false) });
check('plan CW-R: set 200 Hz down, every tone 200 Hz down', okr.ok && near(okr.targetHz, 7029800) && near(okr.shiftAudioHz, -200), JSON.stringify(okr));

// the transmit gate (T40.9; the numbers of the program's test)
const tx = (ptt, ageS = 0.2) => ({ state: st('CW', ptt), ageS });
check('transmits: a fresh PTT on in a live capture', operatorTransmits(true, tx(true)));
check('not in a file', !operatorTransmits(false, tx(true)));
check('not on a stale reading', !operatorTransmits(true, tx(true, 5)));
check('not on a typed frequency', !operatorTransmits(true, tx(true, 0), true));
check('not when PTT is off or unknown, or without a radio', !operatorTransmits(true, tx(false)) && !operatorTransmits(true, tx(null)) && !operatorTransmits(true, null));

// the link against a fake bridge
let freq = 7030123;
const calls = [];
const bridge = async (url, opts = {}) => {
  calls.push(`${opts.method ?? 'GET'} ${url}`);
  const json = (code, o) => ({ ok: code < 300, status: code, json: async () => o });
  if (url.endsWith('/api/rig/state')) return json(200, { freq_hz: freq, mode: 'CW', ptt: false });
  if (url.endsWith('/api/rig/key')) return json(200, { key: 'k1' });
  if (url.endsWith('/api/rig/tune')) {
    if (opts.headers['X-CW-Rig'] !== 'k1') return json(403, { error: 'key' });
    freq = JSON.parse(opts.body).freq_hz;
    return json(200, { freq_hz: freq });
  }
  return json(404, {});
};
let t = 0;
const link = new RigLink('http://127.0.0.1:8765/', { fetchFn: bridge, now: () => t });
let changed = 0;
link.onChange = () => changed++;
link.start();
await new Promise((r) => setTimeout(r, 50));
link.stop();
check('link: reads the state from the bridge at its address', link.state?.freq_hz === 7030123 && calls[0] === 'GET http://127.0.0.1:8765/api/rig/state' && changed >= 1, calls[0]);
t = 3000;
check('link: a reading ages with the clock', link.reading().ageS > STALE_AFTER_S);
const got = await link.tune(7030200);
check('link: tune takes a key, posts with it and returns the read-back', got === 7030200 && freq === 7030200 && calls.includes('GET http://127.0.0.1:8765/api/rig/key'));
// the answer of the bridge that was asked before the radio was tuned comes after it
let answer;
const slow = new RigLink('', { fetchFn: (u) => (u.endsWith('/state') ? new Promise((r) => { answer = (hz) => r({ ok: true, json: async () => ({ freq_hz: hz, mode: 'CW', ptt: false }) }); }) : Promise.resolve({ ok: true, json: async () => ({ key: 'x', freq_hz: 7030200 }) })) });
slow.start();
await slow.tune(7030200);
answer(7030123);
await new Promise((r) => setTimeout(r, 0));
const stale = slow.reading();
await new Promise((r) => setTimeout(r, 300));
answer(7030200);
await new Promise((r) => setTimeout(r, 0));
slow.stop();
check('link: an answer from before the tuning is no reading', stale === null && slow.reading()?.state.freq_hz === 7030200, JSON.stringify(stale));
const bad = new RigLink('', { fetchFn: async () => ({ ok: true, status: 200, json: async () => ({ freq_hz: 5, mode: 'CW', ptt: false }) }) });
bad.start();
await new Promise((r) => setTimeout(r, 30));
bad.stop();
check('link: a frequency out of range is an error, never a reading', bad.state === null && bad.errors >= 1);
const down = new RigLink('', { fetchFn: async () => { throw new Error('down'); } });
down.start();
await new Promise((r) => setTimeout(r, 30));
down.stop();
check('link: a bridge that is not there is an error count and no reading', down.state === null && down.errors >= 1 && down.error === 'down');
const refuse = new RigLink('', { fetchFn: async (u) => (u.endsWith('/key') ? { ok: true, json: async () => ({ key: 'x' }) } : { ok: false, status: 403, json: async () => ({ error: 'transmitting' }) }) });
let why = null;
try {
  await refuse.tune(7030200);
} catch (e) {
  why = e.message;
}
check('link: a refusal of the bridge is the reason as text', why === 'transmitting', String(why));

const failed = results.filter((x) => !x).length;
console.log(failed ? `FAILED (${failed} of ${results.length})` : `ALL PASS (${results.length})`);
process.exit(failed ? 1 : 0);
