// T13.11: diffText (web/transcript.js), the character diff behind the marking of revised text.
import assert from 'node:assert/strict';
import path from 'node:path';
import { pathToFileURL, fileURLToPath } from 'node:url';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
const { diffText } = await import(pathToFileURL(path.join(root, 'web/transcript.js')).href);
let failures = 0;
const test = (name, fn) => {
  try {
    fn();
    console.log(`PASS ${name}`);
  } catch (e) {
    failures++;
    console.log(`FAIL ${name}: ${e.message}`);
  }
};
const ctxText = (parts) => parts.map((p) => p.text).join('');

test('identical texts give one unchanged part', () => {
  assert.deepEqual(diffText('SP9ABC', 'SP9ABC'), [{ text: 'SP9ABC', was: null }]);
  assert.deepEqual(diffText('', ''), []);
});
test('one changed character', () => {
  assert.deepEqual(diffText('SP9ABC', 'SP9A8C'), [{ text: 'SP9A', was: null }, { text: '8', was: 'B' }, { text: 'C', was: null }]);
});
test('an inserted character', () => {
  const parts = diffText('CQ DE SP9AC', 'CQ DE SP9ABC');
  assert.equal(ctxText(parts), 'CQ DE SP9ABC');
  assert.deepEqual(parts.filter((p) => p.was !== null), [{ text: 'B', was: '' }]);
});
test('a deleted character is reported', () => {
  const parts = diffText('CQX DE', 'CQ DE');
  assert.equal(ctxText(parts), 'CQ DE');
  assert.deepEqual(parts.filter((p) => p.was !== null), [{ text: '', was: 'X' }]);
});
test('whatever the texts, the context text is rebuilt exactly', () => {
  const pairs = [['', 'ABC'], ['ABC', ''], ['CQ CQ DE SP9ABC K', 'CQ CQ DE SP9A8C K'], ['TEST', 'TSET'], ['AAAA', 'AA'], ['5NN 14', '5NN 15 14']];
  for (const [a, b] of pairs) {
    const parts = diffText(a, b);
    assert.equal(ctxText(parts), b, `${a} -> ${b}`);
    // the unchanged parts and the "was" parts together give back the raw text
    const rawBack = parts.map((p) => (p.was === null ? p.text : p.was)).join('');
    assert.equal(rawBack, a, `${a} -> ${b}: raw`);
  }
});
console.log(failures === 0 ? 'ALL PASS' : `${failures} FAILED`);
process.exit(failures === 0 ? 0 : 1);
