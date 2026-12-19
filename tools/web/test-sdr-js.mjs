// T44.12: web/sdr.js, the dial typed, the audio body and the link against stand-ins. usage: node tools/web/test-sdr-js.mjs
import { parseDial, dialText, dialForClick, parseAudio, SdrLink, MAX_BODY_BYTES } from '../../web/sdr.js';

let failed = 0;
const check = (name, ok, detail = '') => {
  console.log(`${ok ? 'PASS' : 'FAIL'} ${name}${ok || !detail ? '' : ' | ' + detail}`);
  if (!ok) failed += 1;
};

check('kHz without a unit', parseDial('7030') === 7030000 && parseDial('7030,5') === 7030500 && parseDial(' 7030.5 ') === 7030500);
check('with a unit', parseDial('7.04 MHz') === 7040000 && parseDial('7040 kHz') === 7040000 && parseDial('7040000 Hz') === 7040000 && parseDial('7.04mhz') === 7040000);
check('a decimal number below 100 is MHz (the way it is written)', parseDial('7.030') === 7030000 && parseDial('14,025') === 14025000);
check('refused: text, out of range, empty', ['abc', '', '50', '70000', '7 03', '7030 GHz'].every((x) => parseDial(x) === null), JSON.stringify(['abc', '', '50', '70000'].map(parseDial)));
check('the field text', dialText(7030500) === '7030.500' && dialText(7030500, true) === '7030,500');
check('a click sets dial + tone - 600', dialForClick(7030000, 1200) === 7030600 && dialForClick(7030000, 600) === 7030000);

const body = (start, dial, samples) => {
  const b = new ArrayBuffer(16 + 2 * samples.length);
  const v = new DataView(b);
  v.setBigUint64(0, BigInt(start), true);
  v.setFloat64(8, dial, true);
  samples.forEach((s, i) => v.setInt16(16 + 2 * i, s, true));
  return b;
};
const a = parseAudio(body(1234, 7030000, [0, 16384, -32768]));
check('the audio body: start, dial and samples', a && a.start === 1234 && a.dial === 7030000 && a.samples.length === 3 && Math.abs(a.samples[1] - 0.5) < 1e-6 && a.samples[2] === -1);
check('NaN dial is "no axis"', parseAudio(body(0, NaN, [1])).dial === null);
check('a short, odd or huge body is refused', parseAudio(new ArrayBuffer(8)) === null && parseAudio(new ArrayBuffer(17)) === null && parseAudio(new ArrayBuffer(MAX_BODY_BYTES + 2)) === null);

const reply = (j, ok = true, status = 200) => ({ ok, status, json: async () => j, arrayBuffer: async () => body(5, 7030000, [1, 2]) });
const good = { name: 'Demo', rate: 96000, link: 'running', dial_hz: 7030000, audio_end: 10, lost_frames: 0 };
const log = [];
const fetchFn = async (url, opt = {}) => {
  log.push([url, opt.method ?? 'GET', opt.headers?.['X-CW-Sdr']]);
  if (url.endsWith('/api/sdr/state')) return reply(good);
  if (url.includes('/api/sdr/audio')) return reply({});
  if (url.endsWith('/api/sdr/key')) return reply({ key: 'K1' });
  if (url.endsWith('/api/sdr/set')) return reply({ ok: true });
  return reply({}, false, 404);
};
const link = new SdrLink('http://x/', { fetchFn });
check('the state is read and kept', (await link.readState()).name === 'Demo' && link.state.rate === 96000);
const au = await link.audio(5);
check('the audio is asked with since', au.start === 5 && log.at(-1)[0] === 'http://x/api/sdr/audio?since=5');
await link.set({ dial_hz: 7040000 });
check('a setting takes a key and sends it in X-CW-Sdr', log.at(-2)[0].endsWith('/api/sdr/key') && log.at(-1)[1] === 'POST' && log.at(-1)[2] === 'K1');
const bad = new SdrLink('', { fetchFn: async () => reply({ ...good, rate: '96000' }) });
check('a state with a string for a number is refused', await bad.readState().then(() => false, () => true));
const none = new SdrLink('', { fetchFn: async () => reply({}, false, 404) });
check('a bridge without SDR gives HTTP 404', await none.readState().then(() => '', (e) => e.message) === 'HTTP 404');
console.log(failed === 0 ? 'ALL PASS (sdr-js)' : `${failed} FAILED (sdr-js)`);
process.exit(failed === 0 ? 0 : 1);
