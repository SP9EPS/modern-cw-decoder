// T38.17: the callsign chips keep their places, the freeze under the pointer queues the changes, a silent chip goes
// after its time (the same rules as the program's `crates/cw-app/src/chipslots.rs`). Pure logic, no browser.
// usage: node tools/web/test-chipslots.mjs
import { ChipSlots, FreezeHold, FREEZE_HOLD_MS, compareChips } from '../../web/chipslots.js';

let fails = 0;
const check = (name, ok) => {
  if (ok) console.log(`PASS ${name}`);
  else {
    fails++;
    console.log(`FAIL ${name}`);
  }
};
const chip = (id, call, count, t_last, min_conf = 0.9) => ({ id, call, count, t_last, min_conf, exact: true, partial: false, alts: [] });
const names = (s) => s.list().map((c) => c.call);

// ---- places ----
{
  const s = new ChipSlots();
  s.update([chip(2, 'BBB2B', 1, 20), chip(1, 'AAA1A', 1, 10)], 20, 300, 12);
  check('T38.17: the first chips take their places in the order they come', names(s).join() === 'BBB2B,AAA1A');
  s.update([chip(3, 'CCC3C', 1, 30), chip(2, 'BBB2B', 5, 20), chip(1, 'AAA1A', 1, 10)], 30, 300, 12);
  check('T38.17: a new chip comes at the end', names(s).join() === 'BBB2B,AAA1A,CCC3C');
  check('T38.17: a count that changes changes the chip, not its place', s.list()[0].count === 5);
  s.update([chip(2, 'BBB2B', 5, 20), chip(1, 'AAA1A', 1, 10), chip(3, 'CCC3C', 1, 30)], 30, 300, 12);
  check('T38.17: the source order does not move the chips', names(s).join() === 'BBB2B,AAA1A,CCC3C');
  s.update([chip(4, 'BBB2B', 3, 40), chip(5, 'DL?ABC', 1, 31)], 40, 300, 12);
  s.update([chip(5, 'DL2ABC', 2, 41)], 41, 300, 12);
  check('T38.17: a partial reading that gets complete keeps its place (same id)', names(s).join() === 'BBB2B,AAA1A,CCC3C,DL2ABC');
  check('T38.17: the same complete call under another id is the same chip', (() => {
    const t = new ChipSlots();
    t.update([chip(1, 'AAA1A', 1, 10), chip(2, 'BBB2B', 1, 11)], 11, 300, 12);
    t.update([chip(9, 'AAA1A', 2, 12), chip(2, 'BBB2B', 1, 11)], 12, 300, 12);
    return names(t).join() === 'AAA1A,BBB2B';
  })());
}

// ---- removal ----
{
  const s = new ChipSlots();
  s.update([chip(2, 'BBB2B', 1, 100), chip(1, 'AAA1A', 1, 10)], 100, 300, 12);
  s.update([chip(2, 'BBB2B', 1, 100)], 309, 300, 12);
  check('T38.17: a chip silent for less than the time stays (the source has dropped it)', names(s).join() === 'BBB2B,AAA1A');
  s.update([chip(1, 'AAA1A', 1, 10), chip(2, 'BBB2B', 1, 100)], 311, 300, 12);
  check('T38.17: a chip silent for the time goes, and a stale source does not bring it back', names(s).join() === 'BBB2B');
}

// ---- capacity ----
{
  const s = new ChipSlots();
  s.update([chip(1, 'AAA1A', 1, 10), chip(2, 'BBB2B', 1, 20)], 20, 300, 2);
  s.update([chip(3, 'CCC3C', 1, 30), chip(2, 'BBB2B', 1, 20)], 30, 300, 2);
  check('T38.17: a full list gives way to a newer chip by its least recently heard one', names(s).join() === 'BBB2B,CCC3C');
  s.update([chip(4, 'DDD4D', 1, 5), chip(2, 'BBB2B', 1, 20)], 30, 300, 2);
  check('T38.17: an older candidate does not take a place from a newer one', names(s).join() === 'BBB2B,CCC3C');
}

// ---- smaller capacity ----
{
  const s = new ChipSlots();
  const all = [chip(3, 'CCC3C', 1, 30), chip(2, 'BBB2B', 1, 20), chip(1, 'AAA1A', 1, 10)];
  s.update(all, 30, 300, 12);
  s.update(all, 30, 300, 2);
  check('T38.17: a smaller chip count trims the list to it, the least recently heard chips give way', names(s).join() === 'CCC3C,BBB2B');
}

// ---- empty source ----
{
  const s = new ChipSlots();
  s.update([chip(1, 'AAA1A', 1, 10)], 10, 300, 12);
  s.update([], 11, 300, 12);
  check('T38.17: an empty source (the text was cleared) empties the list at once', names(s).length === 0);
}

// ---- order set by the user ----
{
  const s = new ChipSlots();
  s.update([chip(3, 'CCC3C', 3, 80), chip(2, 'BBB2B', 3, 50), chip(1, 'AAA1A', 1, 100)], 100, 300, 12);
  s.reorder('surest');
  check('T38.17: the sort button sets the places once, in the order it names', names(s).join() === 'CCC3C,BBB2B,AAA1A');
  s.update([chip(4, 'DDD4D', 1, 110), chip(1, 'AAA1A', 1, 100)], 110, 300, 12);
  check('T38.17: later arrivals do not reorder the chips after that', names(s).join() === 'CCC3C,BBB2B,AAA1A,DDD4D');
  check('T38.17: the newest order sorts by the last heard', [...[chip(1, 'A', 1, 1), chip(2, 'B', 1, 2)]].sort(compareChips('newest'))[0].call === 'B');
}

// ---- freeze ----
{
  const f = new FreezeHold(FREEZE_HOLD_MS);
  check('T38.17: not frozen without a pointer', !f.isFrozen(0));
  f.setOver(true, 1000);
  check('T38.17: frozen while the pointer is on the list', f.isFrozen(5000));
  f.setOver(false, 5000);
  check('T38.17: still frozen a moment after the pointer left (1.5 s)', f.isFrozen(5000 + FREEZE_HOLD_MS - 1));
  check('T38.17: thawed after the hold', !f.isFrozen(5000 + FREEZE_HOLD_MS + 1));
  check('T38.17: the hold is 1.5 s', FREEZE_HOLD_MS === 1500);
}

// ---- freeze queues the changes ----
{
  const s = new ChipSlots();
  const f = new FreezeHold(FREEZE_HOLD_MS);
  s.update([chip(1, 'AAA1A', 1, 10)], 10, 300, 12);
  f.setOver(true, 1000);
  // what the page does on each render: no update while frozen
  const arrive = [chip(2, 'BBB2B', 1, 11), chip(1, 'AAA1A', 3, 10)];
  if (!f.isFrozen(2000)) s.update(arrive, 11, 300, 12);
  check('T38.17: a frozen list does not take the newcomer (it waits)', names(s).join() === 'AAA1A');
  f.setOver(false, 2000);
  if (!f.isFrozen(2000 + FREEZE_HOLD_MS + 1)) s.update(arrive, 11, 300, 12);
  check('T38.17: the queued change is applied after the thaw', names(s).join() === 'AAA1A,BBB2B' && s.list()[0].count === 3);
}

console.log(fails ? `${fails} failed` : 'all chip-slot checks passed');
process.exit(fails ? 1 : 0);
