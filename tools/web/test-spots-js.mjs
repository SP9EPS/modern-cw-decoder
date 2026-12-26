// T41.7d: web/spots.js, the rules of the page's spots and the link to the bridge against a fake bridge (no browser).
import { SpotsLink, spotsNode, spotsRadio, MAX_BATCH, MAX_QUEUE, MAX_AGE_MS, FLUSH_MS } from '../../web/spots.js';

const results = [];
const check = (name, ok, detail = '') => {
  results.push(ok);
  console.log(`${ok ? 'PASS' : 'FAIL'} ${name}${ok || !detail ? '' : ' | ' + detail}`);
};
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const conv = { display: 'signal', pitchHz: 600 };
const fresh = { state: { freq_hz: 7010000, mode: 'CW', ptt: false }, ageS: 0.3 };

// the node
check('a callsign is a node', spotsNode(' sp0xxx ') === 'SP0XXX' && spotsNode('DL/SP9ABC') === 'DL/SP9ABC');
check('nonsense is no node', spotsNode('') === null && spotsNode('AB') === null && spotsNode('ABCDEF') === null && spotsNode('123456') === null && spotsNode('SP 9ABC') === null && spotsNode(null) === null);

// the radio the decoder is told about
check('a fresh reading of a live capture gives the radio', JSON.parse(spotsRadio({ live: true, reading: fresh, conv })).freq_hz === 7010000);
check('mode, display and pitch are passed', JSON.stringify(JSON.parse(spotsRadio({ live: true, reading: { ...fresh, state: { ...fresh.state, mode: 'CW-R' } }, conv: { display: 'carrier', pitchHz: 700 } }))) === JSON.stringify({ freq_hz: 7010000, mode: 'cwr', display: 'carrier', pitch_hz: 700 }));
check('a mode without a rule is "other"', JSON.parse(spotsRadio({ live: true, reading: { ...fresh, state: { ...fresh.state, mode: 'FM' } }, conv })).mode === 'other');
check('no live capture: no radio', spotsRadio({ live: false, reading: fresh, conv }) === 'null');
check('a stale reading: no radio', spotsRadio({ live: true, reading: { ...fresh, ageS: 2.5 }, conv }) === 'null');
check('no reading: no radio', spotsRadio({ live: true, reading: null, conv }) === 'null');
check('the radio being tuned: no radio', spotsRadio({ live: true, reading: fresh, conv, tuning: true }) === 'null');

// the link against a fake bridge
function fake({ enabled = true, failState = false } = {}) {
  const log = { posts: [], keys: 0, state: 0 };
  const f = {
    log,
    mode: { status: 200 },
    fetchFn: async (url, opts = {}) => {
      const path = new URL(url, 'http://x').pathname;
      const reply = (status, json) => ({ ok: status < 300, status, json: async () => json });
      if (path === '/api/spots/state') {
        log.state++;
        return failState ? reply(502, {}) : reply(200, { enabled, port: 7300, clients: 1, sent: log.posts.flat().length, dropped: 0 });
      }
      if (path === '/api/spots/key') {
        log.keys++;
        return reply(200, { key: `k${log.keys}` });
      }
      if (path === '/api/spots') {
        if (f.mode.status !== 200) return reply(f.mode.status, { error: 'x' });
        log.posts.push(JSON.parse(opts.body).spots);
        log.lastKey = opts.headers['X-CW-Spots'];
        return reply(200, { accepted: JSON.parse(opts.body).spots.length, dropped: 0 });
      }
      return reply(404, {});
    },
  };
  return f;
}
const spot = (n) => ({ call: `SP9AB${n % 10}`, freq_hz: 7010100 + n, cq: true });

{
  const b = fake();
  const link = new SpotsLink('', { fetchFn: b.fetchFn });
  link.start();
  await sleep(50);
  check('the link reads the state of the bridge', link.ready() && link.state.port === 7300 && link.state.clients === 1);
  link.push([spot(1), spot(2)]);
  await link.flush();
  check('waiting spots are posted with the key', b.log.posts.length === 1 && b.log.posts[0].length === 2 && b.log.lastKey === 'k1');
  link.push([spot(3)]);
  await link.flush();
  check('the key is used again', b.log.keys === 1 && b.log.posts.length === 2);
  link.push(Array.from({ length: 20 }, (_, i) => spot(i)));
  await link.flush();
  check('a post takes at most 8 spots', b.log.posts[2].length === MAX_BATCH && link.queue.length === 12, `${b.log.posts[2].length} ${link.queue.length}`);
  link.queue = [];
  link.push(Array.from({ length: 200 }, (_, i) => spot(i)));
  check('the queue is bounded, the oldest go', link.queue.length === MAX_QUEUE && link.queue.at(-1).spot.freq_hz === 7010100 + 199);
  link.queue = [];
  b.mode.status = 400;
  link.push([spot(1)]);
  await link.flush();
  check('a batch the bridge refuses for its content is dropped', link.queue.length === 0);
  b.mode.status = 502;
  link.push([spot(2)]);
  await link.flush();
  check('a lost bridge keeps the batch for the next try', link.queue.length === 1);
  b.mode.status = 403;
  await link.flush();
  check('an old key is forgotten (a new one is asked for)', link.key === null && link.queue.length === 1);
  b.mode.status = 200;
  await link.flush();
  check('and the batch goes out with the new key', link.queue.length === 0 && b.log.lastKey === `k${b.log.keys}` && b.log.keys === 2);
  // FUNC7.12: nobody calls `flush`, and no interval runs (a hidden tab has it once a minute): a spot sets its own timer
  {
    const realInterval = globalThis.setInterval;
    let intervals = 0;
    globalThis.setInterval = (...a) => (intervals += 1, realInterval(...a));
    const b1 = fake();
    const alone = new SpotsLink('', { fetchFn: b1.fetchFn });
    alone.start();
    await sleep(50);
    alone.push([spot(1)]);
    await sleep(100);
    check('a spot goes out by itself, at once', b1.log.posts.length === 1 && intervals === 0, `${b1.log.posts.length} ${intervals}`);
    alone.push(Array.from({ length: MAX_BATCH + 2 }, (_, i) => spot(i)));
    await sleep(FLUSH_MS / 2);
    check('the next post waits its second', b1.log.posts.length === 1, String(b1.log.posts.length));
    await sleep(FLUSH_MS * 2);
    check('and what did not fit into it follows', b1.log.posts.length === 3 && b1.log.posts[1].length === MAX_BATCH && b1.log.posts[2].length === 2 && alone.queue.length === 0, JSON.stringify(b1.log.posts.map((x) => x.length)));
    b1.mode.status = 502;
    alone.push([spot(5)]);
    await sleep(FLUSH_MS + 100);
    b1.mode.status = 200;
    await sleep(FLUSH_MS + 100);
    check('a post that failed is tried again', b1.log.posts.length === 4 && alone.queue.length === 0, String(b1.log.posts.length));
    alone.push([spot(6)]);
    alone.stop();
    await sleep(FLUSH_MS + 100);
    check('nothing goes out after a stop', b1.log.posts.length === 4);
    globalThis.setInterval = realInterval;
  }
  // a spot that waited too long (the bridge was away) is not posted late: the bridge would stamp it as new
  let clock = 0;
  const b2 = fake();
  const aged = new SpotsLink('', { fetchFn: b2.fetchFn, now: () => clock });
  aged.start();
  await sleep(50);
  aged.push([spot(1)]);
  clock += MAX_AGE_MS + 1;
  aged.push([spot(2)]);
  await aged.flush();
  check('an old spot is dropped, a new one goes out', b2.log.posts.length === 1 && b2.log.posts[0].length === 1 && b2.log.posts[0][0].freq_hz === 7010102);
  // the queue is cut in front while a post is on its way: what was not sent stays
  const slow = fake();
  let release;
  const gate = new Promise((r) => (release = r));
  const inner = slow.fetchFn;
  slow.fetchFn = async (u, o) => (new URL(u, 'http://x').pathname === '/api/spots' ? (await gate, inner(u, o)) : inner(u, o));
  const racer = new SpotsLink('', { fetchFn: slow.fetchFn });
  racer.start();
  await sleep(50);
  racer.push(Array.from({ length: MAX_QUEUE }, (_, i) => spot(i)));
  const flushing = racer.flush();
  await sleep(20);
  racer.push(Array.from({ length: 10 }, (_, i) => spot(100 + i)));
  release();
  await flushing;
  check('the spots that came while a post was on its way are not lost, and the cut ones are not sent twice', racer.queue.length === MAX_QUEUE && racer.queue.some((q) => q.spot.freq_hz === 7010100 + 17) && racer.queue.at(-1).spot.freq_hz === 7010100 + 109, `${racer.queue.length}`);
  racer.stop();
  aged.stop();
  link.stop();
  link.push([spot(1)]);
  check('a stopped link takes nothing', link.queue.length === 0);
}
{
  const off = new SpotsLink('', { fetchFn: fake({ enabled: false }).fetchFn });
  off.start();
  await sleep(50);
  check('a bridge started without spots is not ready, nothing is posted', !off.ready());
  const b = fake({ enabled: false });
  const l2 = new SpotsLink('', { fetchFn: b.fetchFn });
  l2.start();
  await sleep(50);
  l2.push([spot(1)]);
  await l2.flush();
  check('no post while the bridge has no spots, and nothing is kept for later', b.log.posts.length === 0 && l2.queue.length === 0);
  l2.stop();
  off.stop();
  const down = new SpotsLink('', { fetchFn: fake({ failState: true }).fetchFn });
  down.start();
  await sleep(50);
  check('no answer: not ready, an error is kept', !down.ready() && down.error !== null);
  down.stop();
}
{
  const urls = [];
  const link = new SpotsLink('http://localhost:7301/', { fetchFn: async (u) => (urls.push(u), { ok: true, status: 200, json: async () => ({ enabled: true, port: 7300, clients: 0, sent: 0, dropped: 0 }) }) });
  link.start();
  await sleep(30);
  link.stop();
  check('the address is the one of the page, without a closing slash', urls[0] === 'http://localhost:7301/api/spots/state', urls[0]);
}
console.log(results.every(Boolean) ? `ALL PASS (${results.length})` : 'SOME FAILED');
process.exit(results.every(Boolean) ? 0 : 1);
