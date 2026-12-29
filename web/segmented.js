// Button groups for the page's choice lists: wherever the desktop program has a group
// of buttons (decoder, input channel, RTTY shift and rate, waterfall range and direction, radio frequency source, marking, alternatives, theme, language)
// the page shows a group of buttons too. The <select> stays in the document, hidden, as the one place that holds
// the value, so the rest of the page reads and sets it as before (`select.value = ...` updates the buttons);
// the buttons are real buttons: Tab goes to each, Space and Enter choose, `aria-pressed` says which one is chosen.

/** Options that are no button of the group: the "own value" entry of a preset list says only that no preset fits. */
const NO_BUTTON = new Set(['own']);
/** Options whose button shows the state but chooses nothing (the thresholds typed by hand). */
const STATE_ONLY = new Set(['custom']);

/** The `sync` of every group (the language changes the labels, which no select observes). */
const syncs = [];

const valueOfSelect = Object.getOwnPropertyDescriptor(HTMLSelectElement.prototype, 'value');

/**
 * Replaces the visible face of `select` with a group of buttons placed after it.
 * @returns the group element (`#<id>-seg`)
 */
export function segmentedFor(select) {
  const group = document.createElement('span');
  group.className = 'segmented seg';
  group.id = `${select.id}-seg`;
  group.setAttribute('role', 'group');
  select.hidden = true;
  select.setAttribute('aria-hidden', 'true');
  select.after(group);
  const buttons = new Map();

  const label = () => {
    const l = document.querySelector(`label[for="${select.id}"]`) ?? select.closest('.field')?.querySelector('label');
    return l ? l.textContent.replace(/\s+/g, ' ').trim() : select.getAttribute('aria-label') ?? '';
  };

  const choose = (option) => {
    // (a list that shows another state than its value takes its own value too: that is the way back to it)
    if (select.disabled || STATE_ONLY.has(option.value) || (select.value === option.value && select.dataset.shown === undefined)) return;
    valueOfSelect.set.call(select, option.value);
    sync();
    select.dispatchEvent(new Event('change', { bubbles: true }));
  };

  function sync() {
    const options = [...select.options].filter((o) => !NO_BUTTON.has(o.value));
    if (buttons.size !== options.length || options.some((o) => !buttons.has(o))) {
      group.replaceChildren();
      buttons.clear();
      for (const option of options) {
        const b = document.createElement('button');
        b.type = 'button';
        b.dataset.value = option.value;
        b.addEventListener('click', () => choose(option));
        buttons.set(option, b);
        group.append(b);
      }
    }
    // `data-shown` says which button is pressed while that is not the value: none of them for ''
    const current = select.dataset.shown ?? valueOfSelect.get.call(select);
    for (const [option, b] of buttons) {
      if (b.textContent !== option.textContent) b.textContent = option.textContent;
      b.hidden = option.hidden;
      b.disabled = select.disabled;
      b.setAttribute('aria-pressed', String(option.value === current));
    }
    group.setAttribute('aria-label', label());
    group.title = select.title;
  }

  // `select.value = x` sets no attribute, so the property itself reports the change
  Object.defineProperty(select, 'value', {
    configurable: true,
    get() {
      return valueOfSelect.get.call(this);
    },
    set(v) {
      valueOfSelect.set.call(this, v);
      sync();
    },
  });
  // the language changes the texts, a list hides or shows an option, a lock disables the select
  new MutationObserver(sync).observe(select, { subtree: true, childList: true, characterData: true, attributes: true, attributeFilter: ['disabled', 'hidden', 'title', 'data-shown'] });
  syncs.push(sync);
  sync();
  return group;
}

/**
 * One Tab stop per group of buttons (the one that is chosen), and the arrow keys move the choice inside the group: the
 * keys ←/→ and ↑/↓ go to the next or the previous button and choose it, Home and End to the first and the last (the pattern
 * of a radio group). The program does the same. The arrows do not reach the shortcuts that tune the frequency.
 * Works on any element with `.segmented` that holds buttons that carry `aria-pressed`: the groups made by `segmentedFor` and the
 * ones of the bar.
 */
export function roving(group) {
  // by their attributes: the group may sit in a closed dialog, where nothing has a size
  const usable = () => [...group.querySelectorAll('button')].filter((b) => !b.hidden && !b.disabled);
  const mark = () => {
    const all = [...group.querySelectorAll('button')];
    const stops = usable();
    const chosen = stops.find((b) => b.getAttribute('aria-pressed') === 'true') ?? stops[0] ?? null;
    for (const b of all) {
      const want = b === chosen ? '0' : '-1';
      if (b.getAttribute('tabindex') !== want) b.setAttribute('tabindex', want);
    }
  };
  // after a click of the mouse the focus leaves the group (the browser gives it to the button, the program does not), so that
  // the arrow keys tune again; the arrows choose inside a group only when it was entered with Tab. A key press that clicks
  // (Space, Enter) has `detail` 0 and keeps the focus. Inside an open window the focus stays: there is no focus trap, and a blur would send Tab
  // back to the top bar behind it.
  group.addEventListener('click', (e) => {
    const b = e.target instanceof Element ? e.target.closest('button') : null;
    if (b && group.contains(b) && e.detail > 0 && !b.closest('[role="dialog"]')) b.blur(); // not inside a window: there Tab goes on from the button (L5-14)
  });
  group.addEventListener('keydown', (e) => {
    const b = e.target instanceof Element ? e.target.closest('button') : null;
    if (!b || !group.contains(b) || e.ctrlKey || e.altKey || e.metaKey) return;
    // Esc gives the focus back so that the arrows tune (an open window takes the key first: it closes)
    if (e.key === 'Escape' && !b.closest('[role="dialog"]')) {
      b.blur();
      e.stopPropagation();
      return;
    }
    const keys = ['ArrowRight', 'ArrowDown', 'ArrowLeft', 'ArrowUp', 'Home', 'End'];
    if (!keys.includes(e.key)) return;
    const stops = usable();
    const at = stops.indexOf(b);
    if (at < 0 || stops.length < 2) {
      e.preventDefault();
      e.stopPropagation();
      return;
    }
    let to = at;
    if (e.key === 'ArrowRight' || e.key === 'ArrowDown') to = (at + 1) % stops.length;
    else if (e.key === 'ArrowLeft' || e.key === 'ArrowUp') to = (at - 1 + stops.length) % stops.length;
    else if (e.key === 'Home') to = 0;
    else to = stops.length - 1;
    e.preventDefault();
    e.stopPropagation();
    stops[to].focus();
    if (stops[to].getAttribute('aria-pressed') !== 'true') stops[to].click();
    mark();
  });
  new MutationObserver(mark).observe(group, { subtree: true, childList: true, attributes: true, attributeFilter: ['aria-pressed', 'hidden', 'disabled'] });
  syncs.push(mark);
  mark();
}

/** Reads every select again: the labels of the groups follow the language. */
export function syncSegmented() {
  for (const sync of syncs) sync();
}

/** The choice lists the desktop program shows as groups of buttons. */
export const SEGMENTED_SELECTS = ['decoder-select', 'input-channel', 'rtty-shift-preset', 'rtty-baud-preset', 'wf-span', 'wf-orient', 'rig-source', 'marking-select', 'alt-select', 'theme-select'];

/** Makes the button groups; call once, before the page reads or sets the values. */
export function initSegmented() {
  for (const id of SEGMENTED_SELECTS) {
    const select = document.getElementById(id);
    if (select) segmentedFor(select);
  }
  // every group of buttons, those made above and those of the bar
  for (const group of document.querySelectorAll('.segmented')) roving(group);
}
