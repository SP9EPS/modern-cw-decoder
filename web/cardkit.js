// M66 (T66.2): the parts the new cards are built of: a card header that folds, a field tile, a chip, a segment, a row with the bar of a group, and the frames of
// a fact and of a supposition. Plain DOM factories; the styles are the `.ck-*` rules of style.css and the sizes are `--touch` (44 px). Nothing in the page uses them
// before T66.3; the twin in the program is crates/cw-app/src/card_kit.rs (the same parts, the same sizes).

/** The shape that goes with the colour of a group (the program: `cw_lang::sap::Group::glyph`); the colour is never the only carrier. */
export const GROUP_GLYPH = { window: '●', prepare: '◐', watch: '○', outside: '–' };

function el(tag, cls, text) {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  if (text !== undefined) e.textContent = text;
  return e;
}

/** A card header that folds its body: `{head, body}`; the head is a button with `aria-expanded`, the body follows it. `onToggle(open)` is called after a change. */
export function cardHeader(title, { open = true, onToggle } = {}) {
  const head = el('button', 'ck-head', title);
  head.type = 'button';
  const body = el('div', 'ck-body');
  const set = (v) => { head.setAttribute('aria-expanded', String(v)); };
  set(open);
  head.addEventListener('click', () => {
    const v = head.getAttribute('aria-expanded') !== 'true';
    set(v);
    if (onToggle) onToggle(v);
  });
  return { head, body };
}

/** A tile of a field: a small label over a value; a button when `onClick` is given (a click copies or selects). */
export function fieldTile(label, value, onClick) {
  const t = el(onClick ? 'button' : 'div', 'ck-tile');
  if (onClick) { t.type = 'button'; t.addEventListener('click', onClick); }
  t.append(el('span', 'ck-label', label), el('span', 'ck-value', value));
  return t;
}

/** A chip, a toggle button (`aria-pressed`). */
export function chip(text, { pressed = false, onClick } = {}) {
  const b = el('button', 'ck-chip', text);
  b.type = 'button';
  b.setAttribute('aria-pressed', String(pressed));
  if (onClick) b.addEventListener('click', onClick);
  return b;
}

/** A segment: one button per item, the chosen one `aria-pressed`; `onPick(value)` after a click on another one. */
export function segment(items, current, onPick) {
  const g = el('div', 'ck-seg');
  g.setAttribute('role', 'group');
  for (const [value, label] of items) {
    const b = el('button', '', label);
    b.type = 'button';
    b.setAttribute('aria-pressed', String(value === current));
    b.addEventListener('click', () => {
      for (const x of g.children) x.setAttribute('aria-pressed', String(x === b));
      if (onPick) onPick(value);
    });
    g.append(b);
  }
  return g;
}

/** A row with the bar of a group (`window`, `prepare`, `watch`, or `outside`): the shape, the word and the content; the colour is on the bar and on the shape. */
export function groupRow(group, word, content) {
  const r = el('div', 'ck-row');
  r.dataset.group = group;
  r.append(el('span', 'ck-mark', `${GROUP_GLYPH[group] || GROUP_GLYPH.outside} ${word}`), content);
  return r;
}

/** The frame of what the words say (a fact: a solid frame) or of a conclusion (a supposition: a dashed frame and italics). */
export function evidenceFrame(supposition, content) {
  const f = el('div', supposition ? 'ck-suppose' : 'ck-fact');
  f.append(content);
  return f;
}
