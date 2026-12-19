// T39.39: the label strip of the horizontal view has a fixed width while the labels are on (as `label_strip_width` of the
// program, crates/cw-app/src/waterfall_ui.rs): the picture keeps its width when a label appears or goes. No browser needed.
// usage: node tools/web/test-label-strip.mjs
import { labelStripWidth, placeTopLabels } from '../../web/waterfall.js';

let failed = 0;
const check = (name, ok, detail = '') => {
  if (ok) console.log(`PASS ${name}`);
  else {
    failed++;
    console.log(`FAIL ${name} ${detail}`);
  }
};

const GAP = 5;
const CHAR_W = 90;
check('labels on: the strip is the width of the characters plus the gaps', labelStripWidth(true, CHAR_W, 800, GAP) === CHAR_W + 2 * GAP);
check('labels off: no strip', labelStripWidth(false, CHAR_W, 800, GAP) === 0);
check('a narrow picture: the strip keeps to 40%', Math.abs(labelStripWidth(true, 300, 400, GAP) - 160) < 1e-9);

// S-1 (T39.60): the labels of the vertical view along the top edge (the program's `place_top_labels`, the same intervals)
const plan = placeTopLabels(
  [
    { full: [0, 60], short: [0, 40] },
    { full: [50, 110], short: [64, 94] },
    { full: [100, 160], short: [100, 130] },
    { full: [90, 150], short: [90, 120] },
  ],
  4,
);
check('top labels: a label takes its full text, else its short form, else it is left out', plan.join() === 'full,short,full,hidden', plan.join());
check('top labels: labels far apart are all in full', placeTopLabels([{ full: [0, 60], short: null }, { full: [200, 260], short: null }], 4).join() === 'full,full');

if (failed) {
  console.log(`FAILED ${failed}`);
  process.exit(1);
}
console.log('ALL PASS (label-strip)');
