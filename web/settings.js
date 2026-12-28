// The rules of the settings fields that the page shares with the program (T58): a typed value is either taken as the field then shows it, or refused
// with a note and the previous value stays; the field never keeps a value the decoder does not use. Pure functions, no DOM (tools/web/test-settings-fields.mjs).

/** The number in a typed text (a comma or a point as the decimal mark, no units, no `Infinity`), or null for an empty or non-numeric text. */
export function parseNumberText(text) {
  const s = String(text ?? '').trim().replace(',', '.');
  if (s === '' || !/^[+-]?(\d+\.?\d*|\.\d+)(e[+-]?\d+)?$/i.test(s)) return null;
  const n = Number(s);
  return Number.isFinite(n) ? n : null;
}

/**
 * A confidence threshold as typed: 0 to 1 is taken as it is (`0.5`, `0,5`), above 1 up to 100 is percent (`60` is 0.60, the tutorial says "60%"),
 * anything else (an empty or non-numeric text, a negative number, above 100) is refused. Returns `{value, kind}` with `kind` `'ok'`, `'percent'`
 * or `'refused'` (then `value` is null).
 */
export function parseThreshold(text) {
  const n = parseNumberText(text);
  if (n === null || n < 0 || n > 100) return { value: null, kind: 'refused' };
  if (n <= 1) return { value: n, kind: 'ok' };
  return { value: n / 100, kind: 'percent' };
}

/**
 * The value a numeric field has after the typing: the text clamped to `[min, max]` (rounded when `whole`); a text that is no number gives `fallback`.
 * `changed` is true when the text differs from the value (the field must be written back).
 */
export function settleNumber(text, { min, max, whole = true, fallback }) {
  const n = parseNumberText(text);
  if (n === null) return { value: fallback, changed: true };
  const v = Math.min(max, Math.max(min, whole ? Math.round(n) : n));
  return { value: v, changed: String(v) !== String(text).trim() };
}

/**
 * The address of a bridge as the page uses it: `''` for an empty field (the server the page came from), otherwise `http://` is added when there is no
 * scheme (`127.0.0.1:8799`, `localhost:8799`), spaces around and a closing slash are dropped. Returns `{base, bad}`: `bad` is true for a text that
 * is no address (a space inside, a scheme that is not http or https, no host).
 */
export function normalizeBridgeBase(text) {
  const raw = String(text ?? '').trim();
  if (raw === '') return { base: '', bad: false };
  const scheme = /^([a-z][a-z0-9+.-]*):\/\//i.exec(raw);
  const full = scheme ? raw : `http://${raw}`;
  if (scheme && !/^https?$/i.test(scheme[1])) return { base: raw, bad: true };
  let url;
  try {
    url = new URL(full);
  } catch {
    return { base: raw, bad: true };
  }
  if (/\s/.test(raw) || url.hostname === '') return { base: raw, bad: true };
  return { base: `${url.protocol}//${url.host}${url.pathname === '/' ? '' : url.pathname.replace(/\/$/, '')}`, bad: false };
}

/** The value of an enum-like setting from the storage: the stored text when it is one of `allowed`, otherwise `fallback`. */
export function oneOf(value, allowed, fallback) {
  return allowed.includes(value) ? value : fallback;
}

/** True when the storage keeps a value (a blocked storage or a full one does not): writes and removes a test key. */
export function storageWorks(storage) {
  try {
    storage ??= globalThis.localStorage; // reading it may throw (blocked site data)
    storage.setItem('cw.probe', '1');
    storage.removeItem('cw.probe');
    return true;
  } catch {
    return false;
  }
}

/** Whether a typed DX callsign can be one, the rule of the profile (`cw_lang::profile::valid_call`): 3 to 14 letters, digits and `/`, with a letter and a digit, no `/` at an end. */
export function validDxCall(call) {
  return /^[A-Z0-9][A-Z0-9/]{1,12}[A-Z0-9]$/.test(call) && /[A-Z]/.test(call) && /[0-9]/.test(call);
}
