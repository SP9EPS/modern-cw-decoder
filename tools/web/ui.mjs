// Helpers of the browser tests for the settings dialog of the page: the controls of the settings
// live on the tabs of a dialog that is closed by default, so a test opens the tab, acts, closes it.

/** Opens the settings dialog on a tab (audio, decoder, context, text, mycall, session, n1mm). */
export async function openSettings(page, tab) {
  if (!(await page.isVisible('#settings-dialog'))) await page.click('#settings-btn');
  await page.click(`#tab-btn-${tab}`);
  await page.waitForSelector(`#tab-${tab}`, { state: 'visible' });
}

/** Closes the settings dialog. */
export async function closeSettings(page) {
  if (await page.isVisible('#settings-dialog')) await page.click('#settings-close');
  await page.waitForSelector('#settings-dialog', { state: 'hidden' });
}

/** Opens a tab, runs `fn`, closes the dialog again; returns what `fn` returns. */
export async function withSettings(page, tab, fn) {
  await openSettings(page, tab);
  try {
    return await fn();
  } finally {
    await closeSettings(page);
  }
}

/** Opens the collapsed "Zaawansowane" section of a tab (`audio`, `decoder`, `context`, `text`). */
export function openAdvanced(page, tab) {
  return page.evaluate((id) => {
    document.getElementById(`adv-${id}`).open = true;
  }, tab);
}

/**
 * Sets the mode (`fixed`, `single`, `multi`): the hidden state of the page that the bar (One/Many) and the
 * switch "Śledź sygnał" of the Decoder tab (fixed/single) change.
 */
export function setMode(page, value) {
  return page.evaluate((v) => {
    const select = document.getElementById('mode-select');
    select.value = v;
    select.dispatchEvent(new Event('change'));
  }, value);
}

/** Sets the QSO notes card of the Ragchew area (it is on by default, as in the program). */
export async function showNotes(page, on = true) {
  await openSettings(page, 'text');
  await page.setChecked('#qso-notes-check', on);
  await closeSettings(page);
}

/** Chooses a value of a choice list that the page shows as a group of buttons (`#<select id>-seg`). */
export async function choose(page, selector, value) {
  if (selector === '#lang-select') {
    // the list of languages is a drop-down list (fifteen languages); the texts of the language are loaded first
    await page.selectOption(selector, value);
    await page.waitForFunction((v) => window.__cw.lang === v, value, { timeout: 10000 });
    return;
  }
  await page.click(`${selector}-seg [data-value="${value}"]`);
}
