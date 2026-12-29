// T39.68: the link to the public repository in the status bar: its address (once in the page, the same as in the About tab), its names in every
// language, the keyboard, the looks, and its place: it takes only room that is left over, so nothing of the bar is cut for it.
// usage: node tools/web/test-repo-link.mjs (after tools/web/build.sh)
import { start } from './harness.mjs';

const t = await start('repo-link');
const { check } = t;
/** The bar as it is drawn: the link, whether it is whole, what is cut, the height. */
const bar = (page) => page.evaluate(() => {
  const foot = document.getElementById('status');
  const a = document.getElementById('repo-link');
  foot.scrollIntoView({ block: 'end' }); // (on a phone the bar is under the edge of the window, a scroll away)
  const r = a.getBoundingClientRect();
  const box = foot.getBoundingClientRect();
  const others = [...foot.children].filter((e) => !e.contains(a) && !e.classList.contains('spacer') && e.textContent && e.offsetWidth > 0);
  const place = (e) => { const b = e.getBoundingClientRect(); return { id: e.id, left: b.left, right: b.right, top: b.top, bottom: b.bottom, cut: e.scrollWidth > e.clientWidth }; };
  const range = document.createRange();
  range.selectNodeContents(a);
  const word = range.getBoundingClientRect();
  const hit = document.elementFromPoint(word.left + word.width / 2, word.top + word.height / 2);
  // how high the place is that a finger can hit
  let target = 0;
  for (let y = Math.floor(box.top); y < box.bottom; y++) if (document.elementFromPoint(word.left + word.width / 2, y) === a) target++;
  const place0 = document.getElementById('status-repo');
  place0.style.display = 'none';
  const heightWithout = foot.getBoundingClientRect().height;
  place0.style.display = '';
  return {
    heightWithout,
    shown: getComputedStyle(a).visibility === 'visible' && r.width > 0,
    whole: word.left >= box.left && word.right <= box.right && word.top >= box.top && word.bottom <= box.bottom && (hit === a),
    word: { left: word.left, right: word.right, top: word.top, bottom: word.bottom }, target,
    others: others.map(place), height: box.height, bottom: box.bottom, end: box.right,
  };
});
const over = (b) => b.others.filter((o) => o.left < b.word.right && o.right > b.word.left && o.top < b.word.bottom && o.bottom > b.word.top).map((o) => o.id);
try {
  const page = await t.open({ width: 1280, height: 800, lang: 'pl' });
  const link = await page.$eval('#repo-link', (a) => ({ href: a.getAttribute('href'), target: a.target, rel: a.rel, text: a.textContent, inside: a.innerHTML }));
  const about = await page.$$eval('#tab-about a[href]', (as) => as.map((a) => a.getAttribute('href')));
  check('the address is that of the About tab, in a new tab without opener', about.includes(link.href) && /^https:\/\/github\.com\/[^/]+\/modern-cw-decoder$/.test(link.href) && link.target === '_blank' && link.rel.includes('noopener'), JSON.stringify(link));
  check('the link is a word alone: no picture, nothing from outside', link.text === 'GitHub' && link.inside === 'GitHub');

  // every language, with a file open, at the three sizes of the task
  const names = new Set();
  const bad = [];
  await page.feed('cq');
  for (const code of await page.$$eval('#lang-select option', (os) => os.map((o) => o.value))) {
    await page.setLang(code);
    const n = await page.$eval('#repo-link', (a) => [a.title, a.getAttribute('aria-label')]);
    names.add(n[0]);
    if (n[0] !== n[1] || !n[0].startsWith('GitHub')) bad.push([code, n]);
    for (const [width, height] of [[1280, 800], [1024, 600], [360, 640]]) {
      await page.setViewportSize({ width, height });
      await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));
      const b = await bar(page);
      if (!b.shown || !b.whole || over(b).length > 0 || (width >= 1024 && b.height > 40) || b.height > b.heightWithout + 20) bad.push([code, width, b.shown, b.whole, over(b), b.height, b.heightWithout]);
      if (width === 360 && b.target < 30) bad.push([code, 'the target of a finger', b.target]);
    }
  }
  check('16 languages: a name of its own that begins with the word seen; shown whole at 1280, 1024 and 360 px, over nothing, one row from 1024 px, at most one row more on a phone', names.size >= 15 && bad.length === 0, JSON.stringify(bad));

  // an item without a text takes no gap (a page that receives has eight of them): the texts before the spacer stand one gap apart, in every row
  await page.setViewportSize({ width: 1280, height: 800 });
  const apart = await page.evaluate(() => {
    const foot = document.getElementById('status');
    const gap = parseFloat(getComputedStyle(foot).columnGap);
    const all = [...foot.children];
    const before = all.slice(0, all.findIndex((e) => e.classList.contains('spacer'))).filter((e) => e.id !== 'status-time');
    const seen = before.filter((e) => e.textContent && e.offsetWidth > 0).map((e) => [e.id, e.getBoundingClientRect()]).sort((a, b) => a[1].left - b[1].left);
    return { gap, empty: before.filter((e) => !e.textContent && !e.hidden).length, seen: seen.length, wrong: seen.slice(1).map((x, i) => [x[0], Math.round(x[1].left - seen[i][1].right)]).filter((x) => Math.abs(x[1] - gap) > 1) };
  });
  check('an item of the bar without a text takes no room', apart.empty >= 5 && apart.seen >= 4 && apart.wrong.length === 0, JSON.stringify(apart));

  // the bar with a long text: what stands there is cut no earlier than without the link, and the link is whole or not there (not for the keyboard either)
  await page.setLang('pl');
  const wrong = [];
  let gone = 0;
  let there = 0;
  for (let width = 1500; width >= 660; width -= 20) {
    await page.setViewportSize({ width, height: 700 });
    const w = await page.evaluate(() => {
      // written at every width: the page draws its bar again now and then, and a note of its own takes the place of this one
      document.getElementById('status-note').textContent = 'ton poza zakresem, a do tego długa uwaga, jaka bywa na pasku';
      const foot = document.getElementById('status');
      const place = document.getElementById('status-repo');
      const a = document.getElementById('repo-link');
      const at = () => [...foot.children].filter((e) => e !== place && !e.classList.contains('spacer') && e.textContent).map((e) => { const b = e.getBoundingClientRect(); return [e.id, Math.round(b.left), Math.round(b.right)]; });
      const withLink = at();
      const shown = getComputedStyle(a).visibility === 'visible';
      a.focus();
      const focused = document.activeElement === a;
      a.blur();
      place.style.display = 'none';
      const without = at();
      place.style.display = '';
      return { shown, focused, moved: withLink.filter((x, i) => Math.abs(x[1] - without[i][1]) + Math.abs(x[2] - without[i][2]) > (x[0] === 'status-privacy' ? 1e9 : 2)), privacy: [withLink, without].map((l) => l.filter((x) => x[0] === 'status-privacy').map((x) => x[2] - x[1])[0]) };
    });
    if (w.shown) there++; else gone++;
    if (w.focused !== w.shown || w.moved.length > 0 || Math.abs(w.privacy[0] - w.privacy[1]) > 1) wrong.push([width, w]);
    const b = await bar(page);
    if (w.shown && (!b.whole || over(b).length > 0)) wrong.push([width, 'not whole', over(b)]);
  }
  check('a full bar at 1500..660 px: nothing is cut for the link, only the sentence about privacy moves, and it is whole or away', wrong.length === 0 && there > 0 && gone > 0, JSON.stringify([there, gone, wrong.slice(0, 3)]));
  await page.context().close();

  // the keyboard: the last stop of the bar; the looks: 4.5 : 1 on the ground of the bar
  for (const theme of ['dark', 'light', 'contrast', 'night']) {
    const p = await t.open({ width: 1024, height: 600, theme });
    const c = await p.evaluate(() => {
      const lum = (v) => { const [r, g, b] = v.match(/[\d.]+/g).slice(0, 3).map((x) => x / 255).map((x) => (x <= 0.03928 ? x / 12.92 : ((x + 0.055) / 1.055) ** 2.4)); return 0.2126 * r + 0.7152 * g + 0.0722 * b; };
      const [x, y] = [lum(getComputedStyle(document.getElementById('repo-link')).color), lum(getComputedStyle(document.getElementById('status')).backgroundColor)];
      return (Math.max(x, y) + 0.05) / (Math.min(x, y) + 0.05);
    });
    check(`${theme}: the link reads at 4.5 : 1`, c >= 4.5, c.toFixed(1));
    if (theme === 'dark') {
      const last = await p.evaluate(() => { const all = [...document.querySelectorAll('#status a, #status button')]; return all.at(-1).id; });
      check('it is the last stop of the bar', last === 'repo-link', last);
      await p.focus('#repo-link');
      const [tab] = await Promise.all([p.context().waitForEvent('page'), p.context().route('https://github.com/**', (r) => r.fulfill({ body: 'x' })).then(() => p.keyboard.press('Enter'))]);
      check('Enter opens a new tab and the decoder stays', /github\.com/.test(tab.url()) || tab.url() === 'about:blank', tab.url());
      check('the page is still there', await p.evaluate(() => window.__cw.loaded));
    }
    check(`${theme}: no page errors`, p.errors.length === 0, p.errors.join('|'));
    await p.context().close();
  }
} catch (e) {
  console.log('FAIL exception', e);
  process.exitCode = 1;
}
await t.finish();
