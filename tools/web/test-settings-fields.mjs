// T58: web/settings.js, the rules of the settings fields (no browser): the threshold typed as a share or percent (the program's `parse_threshold` takes the same
// texts), the numeric field clamped to its range, the address of a bridge, the stored choice and the storage that does not work.
// usage: node tools/web/test-settings-fields.mjs
import { parseNumberText, parseThreshold, settleNumber, normalizeBridgeBase, oneOf, storageWorks } from '../../web/settings.js';

let failed = 0;
const check = (name, ok, detail = '') => {
  console.log(`${ok ? 'PASS' : 'FAIL'} ${name}${ok || !detail ? '' : ' | ' + detail}`);
  if (!ok) failed++;
};
const near = (a, b) => typeof a === 'number' && Math.abs(a - b) < 1e-9;

// the thresholds: the same texts as the Rust test `threshold_typed_as_share_or_percent`
for (const [text, want, kind] of [['60', 0.6, 'percent'], ['30', 0.3, 'percent'], ['0,5', 0.5, 'ok'], ['0.5', 0.5, 'ok'], ['1', 1, 'ok'], ['100', 1, 'percent'], [' 0,25 ', 0.25, 'ok'], ['0', 0, 'ok']]) {
  const r = parseThreshold(text);
  check(`threshold "${text}" is ${want} (${kind})`, near(r.value, want) && r.kind === kind, JSON.stringify(r));
}
for (const text of ['101', '-5', '1e5', 'abc', '', ' ', 'NaN', 'Infinity', '0,5,5', '1/2']) {
  const r = parseThreshold(text);
  check(`threshold "${text}" is refused`, r.value === null && r.kind === 'refused', JSON.stringify(r));
}
check('a number text takes a comma and a point, not units', parseNumberText('45,45') === 45.45 && parseNumberText('45.45') === 45.45 && parseNumberText('45 Hz') === null && parseNumberText(null) === null);

// the numeric fields: the value in force
const range = { min: 1, max: 32, whole: true, fallback: 4 };
for (const [text, want] of [['5', 5], ['-5', 1], ['1e5', 32], ['2.5', 3], ['0', 1], ['abc', 4], ['', 4], ['33', 32], [' 7 ', 7]]) {
  const r = settleNumber(text, range);
  check(`a field of 1-32 typed "${text}" holds ${want}`, r.value === want, JSON.stringify(r));
}
check('a text that is already the value is not "changed"', settleNumber('5', range).changed === false && settleNumber('-5', range).changed === true);

// the bridge address
for (const [text, base, bad] of [
  ['', '', false],
  ['  ', '', false],
  ['127.0.0.1:8799', 'http://127.0.0.1:8799', false],
  ['localhost:8799', 'http://localhost:8799', false],
  ['http://127.0.0.1:8799/', 'http://127.0.0.1:8799', false],
  [' http://127.0.0.1:8799 ', 'http://127.0.0.1:8799', false],
  ['https://bridge.example:8443', 'https://bridge.example:8443', false],
  ['ftp://127.0.0.1:8799', null, true],
  ['http://', null, true],
  ['127.0.0.1 8799', null, true],
]) {
  const r = normalizeBridgeBase(text);
  check(`bridge address "${text}" is ${bad ? 'bad' : `"${base}"`}`, r.bad === bad && (bad || r.base === base), JSON.stringify(r));
}

// the stored choice and the storage
check('a stored choice that is on the list stays, another is the default', oneOf('multi', ['fixed', 'single', 'multi'], 'single') === 'multi' && oneOf('zzz', ['fixed', 'single', 'multi'], 'single') === 'single');
const mem = () => {
  const m = new Map();
  return { setItem: (k, v) => m.set(k, v), removeItem: (k) => m.delete(k), size: () => m.size };
};
const ok = mem();
check('a working storage is found working and is left clean', storageWorks(ok) === true && ok.size() === 0);
check('a storage that throws on write is not working', storageWorks({ setItem() { throw new Error('QuotaExceededError'); }, removeItem() {} }) === false);
check('a storage that cannot be reached is not working', storageWorks(undefined) === false);

console.log(failed ? `FAILED ${failed}` : 'ALL PASS (settings fields)');
process.exit(failed ? 1 : 0);
