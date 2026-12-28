// Where the picture of a contest text begins a new line (T67.45): the twin of `cw_lang::lines::line_starts`, which says what the rule is. Both follow the
// vectors testdata/ui/line-vectors.json (tools/web/test-lines.mjs).

const SAME_S = 1e-6;
const ADDED_S = 2e-5; // a letter that a revision added at its beginning stands so little before the next one

/** The first of the `turns`, which are in the order of time, after the time `t`. */
function nextTurn(turns, t) {
  let [from, to] = [0, turns.length];
  while (from < to) {
    const mid = (from + to) >> 1;
    if (turns[mid] > t) to = mid;
    else from = mid + 1;
  }
  return turns[from];
}

/** The indexes of the characters (`[time, text]`, '' for a sign that is no character) at which a new line begins; `open`: the last word is still being sent. */
export function lineStarts(chars, turns, open) {
  const out = [];
  let before = null;
  let space = -Infinity;
  let i = 0;
  while (i < chars.length) {
    if (chars[i][1].trim() === '') {
      if (chars[i][1] !== '') space = chars[i][0];
      i++;
      continue;
    }
    const from = i;
    let [word, end, heard] = ['', i, null];
    for (; i < chars.length && chars[i][1] !== ' '; i++) {
      if (chars[i][1] === '') continue;
      word += chars[i][1];
      if (heard === null && chars[i][0] > space + SAME_S) heard = chars[i][0]; // (a letter that a revision added has the time of the space before it)
      end = i;
    }
    const finished = i < chars.length || !open;
    if (before) {
      const opens = (w) => finished && word === w && before.word !== w;
      if (opens('CQ') || opens('TU') || nextTurn(turns, before.t + SAME_S) <= (heard ?? chars[from][0]) + ADDED_S) out.push(from);
    }
    before = { word, t: chars[end][0] };
  }
  return out;
}

/**
 * The indexes of the spaces between a report and its number (`5NN 014`, `599 TT7`), which a phone keeps on one line (T67.50): `chars` is `[text, kind]` with the kind of
 * the word that the character is of, when it is known. The number has a digit or its cut form from the first letter on, so it does not go down when its end is read.
 */
export function reportSpaces(chars) {
  const out = [];
  let report = false; // the word before is one
  let i = 0;
  while (i < chars.length) {
    if (chars[i][0] === ' ') {
      i++;
      continue;
    }
    const from = i;
    let word = '';
    for (; i < chars.length && chars[i][0] !== ' '; i++) word += chars[i][0];
    const kind = chars[from][1];
    if (report && kind !== 'report' && (kind === 'number' || /^(?=.*\d)[\dTANO]+$/.test(word))) out.push(from - 1);
    report = kind === 'report';
  }
  return out;
}
