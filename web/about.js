// The About tab of the page (T-R10): the two lines about the data the program uses. The wording is the program's
// (crates/cw-app/src/about.rs): the same texts from the language table, the same split of the acknowledgements at its link.

/** The callsign database as the program and the page name it (a proper name, not translated). */
export const SCP_NAME = 'Super Check Partial';
/** The address of the callsign database. */
export const SCP_URL = 'https://supercheckpartial.com';
/** The domain of the callsign database, written after its name. */
export const SCP_DOMAIN = 'supercheckpartial.com';
/** The domain of the Reverse Beacon Network, whose data was used: the link of the acknowledgements. */
export const RBN_DOMAIN = 'reversebeacon.net';
/** The address of the Reverse Beacon Network. */
export const RBN_URL = 'https://www.reversebeacon.net';

/**
 * The line of the callsign database: its name, its domain, then the release of the loaded book, or the note that no
 * book is loaded (`release` counts only when `loaded`). `tr(key, ...args)` is the text lookup of the language.
 */
export function scpLine(tr, release, loaded) {
  let line = `${SCP_NAME} (${SCP_DOMAIN})`;
  if (!loaded) line += tr('about_scp_missing');
  else if (release) line += tr('about_scp_release', release);
  return line;
}

/** The acknowledgements text split at its `{}` (the link): the part before the link and the part after it. */
export function splitAtLink(template) {
  const i = template.indexOf('{}');
  return i < 0 ? [template, ''] : [template.slice(0, i), template.slice(i + 2)];
}
