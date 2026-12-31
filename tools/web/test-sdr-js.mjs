// T44.12: web/sdr.js, the dial typed, the audio body and the link against stand-ins. usage: node tools/web/test-sdr-js.mjs
import { parseDial, dialText, dialForClick, parseAudio, parseClock, parseHoles, unixAt, awayBetween, Outage, SdrLink, SdrQueue, MAX_BODY_BYTES, lostText, LostWatch } from '../../web/sdr.js';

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
const setLink = (j, status) => new SdrLink('', { fetchFn: async (url) => (url.endsWith('/key') ? reply({ key: 'K' }) : url.endsWith('/set') ? reply(j, status === 200, status) : reply({ ...good, gain_db: 30, agc: true })) });
const took = setLink({ ok: true, gain_db: 20, agc: false }, 200);
await took.readState();
await took.set({ gain_db: 55 });
check('after a change the state has the gain and the AGC in force', took.state.gain_db === 20 && took.state.agc === false);
const refusing = setLink({ error: 'out of range' }, 409);
await refusing.readState();
const no = await refusing.set({ gain_db: 55 }).then(() => null, (e) => e);
check('a refusal of the receiver rejects with its reason and the state stays', no?.message === 'out of range' && no.refused === true && refusing.state.gain_db === 30);
const late = await setLink({ error: 'no answer' }, 504).set({ gain_db: 55 }).then(() => null, (e) => e);
check('no answer is a failure but not a refusal', late?.message === 'no answer' && late.refused === false);
// the settings go one after the other, in the order asked, whatever the first request takes; a refusal reaches its caller and does not stop the rest
const arrived = [];
let inFlight = 0;
let most = 0;
const slow = new SdrLink('', {
  fetchFn: async (url, opt = {}) => {
    if (url.endsWith('/api/sdr/key')) return reply({ key: 'K' });
    inFlight += 1;
    most = Math.max(most, inFlight);
    const f = JSON.parse(opt.body);
    await new Promise((r) => setTimeout(r, f.gain_db === 30 ? 60 : 1));
    inFlight -= 1;
    arrived.push(f);
    return f.dial_hz === 1 ? reply({ error: 'no' }, false, 400) : reply({ ok: true });
  },
});
const ends = await Promise.allSettled([{ gain_db: 30 }, { dial_hz: 1 }, { gain_db: 42 }, { agc: true }].map((f) => slow.set(f)));
check('the settings arrive one at a time in the order asked', most === 1 && JSON.stringify(arrived) === '[{"gain_db":30},{"dial_hz":1},{"gain_db":42},{"agc":true}]', JSON.stringify([most, arrived]));
check('a refusal is said to its caller alone', ends.map((e) => e.status).join() === 'fulfilled,rejected,fulfilled,fulfilled' && ends[1].reason.message === 'no', JSON.stringify(ends));
// the bridge answers a setting after up to 6 s (it waits for the receiver): the refusal is heard, not given up as the other requests are after 2 s
const tardy = new SdrLink('', {
  fetchFn: (url, opt = {}) => (url.endsWith('/api/sdr/key') ? Promise.resolve(reply({ key: 'K' })) : new Promise((ok, no) => {
    opt.signal?.addEventListener('abort', () => no(opt.signal.reason));
    setTimeout(() => ok(reply({ error: 'out of range' }, false, 409)), 6000);
  })),
});
const heard = await tardy.set({ dial_hz: 1 }).then(() => null, (e) => e);
check('a refusal that takes the bridge 6 s is heard with its reason', heard?.message === 'out of range' && heard.refused === true, String(heard));
const bad = new SdrLink('', { fetchFn: async () => reply({ ...good, rate: '96000' }) });
check('a state with a string for a number is refused', await bad.readState().then(() => false, () => true));
const none = new SdrLink('', { fetchFn: async () => reply({}, false, 404) });
check('a bridge without SDR gives HTTP 404', await none.readState().then(() => '', (e) => e.message) === 'HTTP 404');
// FUNC7.10: the queue between the bridge and the decoder
const part = (start, n, v = 0) => ({ start, samples: new Float32Array(n).fill(v) });
const q = new SdrQueue(100, 50);
q.take(part(100, 20, 1));
q.take(part(120, 20, 2));
const out = new Float32Array(30);
check('the blocks come in order, across the answers', q.fill(out) && out[19] === 1 && out[20] === 2 && q.waiting === 10 && q.since === 140 && q.lost === 0);
check('too little waiting gives nothing', !q.fill(out) && q.waiting === 10);
q.take(part(150, 20));
check('what the bridge no longer had is counted in samples', q.lost === 10 && q.since === 170);
q.take(part(170, 40));
check('and so is what the full queue drops, the oldest first', q.waiting <= 50 && q.lost === 10 + 30 && q.waiting === 40, JSON.stringify([q.waiting, q.lost]));
const lost = q.lost;
q.take({ start: 8, samples: new Float32Array(0) });
check('a bridge started again is followed from its own count', q.since === 8 && q.lost === lost);
q.take(part(8, 10));
check('and its audio goes on', q.since === 18 && q.lost === lost);

// T44.41: the hours after an outage of the receiver
check('the header of the hour is read', JSON.stringify(parseClock('24000 1795867240.5')) === '{"sample":24000,"unix":1795867240.5}');
check('and nothing else is', [null, undefined, '', '1', '1 2 3', '-1 5', 'a b', '1 NaN'].every((x) => parseClock(x) === null));
const pts = [{ t: 10, unix: 1050 }, { t: 20, unix: 1100 }];
check('an hour before the outage stays, one after it follows the receiver', [5, 10, 12, 25].map((x) => unixAt(1000, pts, x)).join() === '1005,1050,1052,1105');
check('no outage between two moments: nothing is missing', awayBetween(1000, pts, 1, 9) === 0 && awayBetween(1000, pts, 10, 12) === 0 && awayBetween(1000, [], 1, 9) === 0);
check('and one or two between them', awayBetween(1000, pts, 5, 12) === 40 && awayBetween(1000, pts, 5, 25) === 80 && awayBetween(1000, pts, 12, 25) === 40);
const o = new Outage();
const looks = [[false, 4.5, 5], [true, 4.5, 6], [true, 4.5, 40.5], [false, 5, 44.6], [false, 7.5, 44.8], [false, 8, 45.3]].map(([lost, at, wall]) => o.look(lost, at, wall, wall > 44.7 ? [{ t: 6, unix: 5043 }] : []));
check('while it is away the clock of the computer counts, until the hours know it', looks.map((x) => x.toFixed(1)).join() === '0.0,1.0,35.5,39.1,0.0,0.0', looks.join());
check('the header of the holes is read', JSON.stringify(parseHoles('12000:3.000 20000:0.100')) === '[{"sample":12000,"filled":3},{"sample":20000,"filled":0.1}]', JSON.stringify(parseHoles('12000:3.000 20000:0.100')));
check('and nothing else is', [null, undefined, '', '5', 'a:b', '-1:2', '1:x'].every((x) => parseHoles(x).length === 0));
const h = new SdrQueue(1000, 48000);
const block = new Float32Array(2048);
const clocked = (start, n, sample, unix) => ({ ...part(start, n), clock: { sample, unix } });
h.take(clocked(1000, 4000, 900, 50));
check('an outage before the start is in the clock of the session already', h.takePoints(4000).length === 0);
h.take(clocked(5000, 4000, 6000, 500));
h.take(clocked(9000, 4000, 6000, 500));
check('the hour waits for its sample', h.takePoints(2048).length === 0 && h.fill(block) && h.takePoints(2048).length === 0 && h.fill(block));
check('and is told once, with its place in the block', JSON.stringify(h.takePoints(2048)) === JSON.stringify([{ offset: 5000 - 4096, unix: 500 }]) && h.fill(block) && h.takePoints(99999).length === 0);
const w = new SdrQueue(0, 48000);
w.take(clocked(0, 40000, 100, 700));
w.take(part(40000, 16000));
w.take(part(56000, 8000));
check('sound that was lost here takes its time from the hour', JSON.stringify(w.takePoints(2048)) === JSON.stringify([{ offset: 0, unix: 700 + (40000 - 100) / 8000 }]), JSON.stringify(w.points));
const m = new SdrQueue(0, 48000);
m.take(part(0, 40000));
m.take(clocked(40000, 4000, 24000, 900));
check('an hour that comes after its sample was fetched says how far its place was moved', JSON.stringify(m.points) === JSON.stringify([{ at: 40000, unix: 902, late: 2 }]), JSON.stringify(m.points));
check('and also after its sound was given up', JSON.stringify(m.takePoints(99999)) === JSON.stringify([{ offset: 40000, unix: 902, late: 2 }]));
const n = new SdrQueue(80000, 48000);
n.take(part(80000, 2048), 1000);
n.take(part(0, 800), 2000);
const [again, ...more] = n.takePoints(99999);
check('a bridge that was started again: a silence, and the hour is now', n.waiting === 2048 + 24000 + 800 && more.length === 0 && Math.abs(again.unix + (n.waiting - again.offset) / 8000 - 2000) < 1e-6, JSON.stringify(again));
{
  // the sound dies away into that silence and comes back out of it (`SOFT_EDGE` of cw_sdr)
  const tone = (start, n, from) => ({ start, samples: Float32Array.from({ length: n }, (_, i) => 0.3 * Math.cos(0.5 * (from + i))) });
  const e = new SdrQueue(80000, 48000);
  e.take(tone(80000, 30, 0));
  e.take(tone(80030, 2018, 30));
  e.take(tone(0, 60, 0), 2000);
  e.take(tone(60, 740, 60));
  const all = new Float32Array(2048 + 24000 + 800);
  e.fill(all);
  const step = (a, b) => all.subarray(a, b).reduce((m, x, i, v) => (i === 0 ? 0 : Math.max(m, Math.abs(x - v[i - 1]))), 0);
  const own = step(100, 1900);
  check('no step at the two edges of the silence', step(1900, 26200) <= 1.02 * own && all.subarray(2048 + 80, 2048 + 24000).every((x) => x === 0) && step(26200, 26848) > 0.9 * own, `${own} ${step(1900, 26200)}`);
}

// T44.45: lost sound in seconds, and the holes that make callsigns go missing
{
  const t = (k, v) => `${k} ${v}`;
  const said = [1, 501120, 96000 * 10, 96000 * 119, 96000 * 180].map((f) => lostText(f, 96000, false, t));
  check('lost sound in seconds and minutes', JSON.stringify(said) === JSON.stringify(['sdr_lost 0.1', 'sdr_lost 5.2', 'sdr_lost 10', 'sdr_lost 119', 'sdr_lost_min 3']), JSON.stringify(said));
  check('with the decimal comma', lostText(501120, 96000, true, t) === 'sdr_lost 5,2');
  const w = new LostWatch();
  const one = [w.look(3, 10.1), w.look(40, 10.6), w.look(41, 20), w.look(42, 30), w.look(43, 40)];
  check('one stall and three holes are not many', one.every((x) => x === false), JSON.stringify(one));
  check('the fifth says so until a minute after the last one', w.look(44, 50) && w.look(44, 109.9) && !w.look(44, 110));
  const far = new LostWatch();
  check('holes far apart do not', Array.from({ length: 11 }, (_, i) => far.look(i + 1, 16 * (i + 1))).every((x) => !x));
}

console.log(failed === 0 ? 'ALL PASS (sdr-js)' : `${failed} FAILED (sdr-js)`);
process.exit(failed === 0 ? 0 : 1);
