// T13.11: diffText (web/transcript.js), the character diff behind the marking of revised text; T67.7: secondMarks, what is underlined in the text of a second
// opinion and what its tip tells, against the vectors that the program is tested with too (testdata/ui/second-marks.json).
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import path from 'node:path';
import { pathToFileURL, fileURLToPath } from 'node:url';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
const { diffText, secondMarks, signsOf } = await import(pathToFileURL(path.join(root, 'web/transcript.js')).href);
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
test('the letters left alone are those of the program (the same example as in cw_lang::revised)', () => {
  assert.deepEqual(diffText('RIAAUP', 'AA2A UP'), [{ text: '', was: 'RI' }, { text: 'AA', was: null }, { text: '2A ', was: '' }, { text: 'UP', was: null }]);
});
test('a prosign is one character', () => {
  assert.deepEqual(signsOf('TU <SK>A <'), ['T', 'U', ' ', '<SK>', 'A', ' ', '<']);
  assert.deepEqual(signsOf(''), []);
  assert.deepEqual(diffText('TU <SK>', 'TU <KN>'), [{ text: 'TU ', was: null }, { text: '<KN>', was: '<SK>' }]);
  assert.deepEqual(diffText('K<AS>', '<AS>'), [{ text: '', was: 'K' }, { text: '<AS>', was: null }]);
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
const { cases } = JSON.parse(readFileSync(path.join(root, 'testdata/ui/second-marks.json'), 'utf8'));
for (const c of cases) test(`second opinion: ${c.name}`, () => assert.deepEqual(secondMarks(c.raw, c.ctx), c.marks));
console.log(failures === 0 ? 'ALL PASS' : `${failures} FAILED`);
process.exit(failures === 0 ? 0 : 1);
