// T66.2: the parts of web/cardkit.js (header that folds, tile, chip, segment, group row, frames of a fact and a supposition): every target is at least 44 px,
// the toggles carry aria-pressed / aria-expanded, a group has its shape and its word, a supposition has a dashed frame and a fact a solid one; the same in every theme
// (the dark, light, contrast and night palettes) and in a phone-size window. usage: node tools/web/test-cardkit.mjs (after tools/web/build.sh)
import { start } from './harness.mjs';

const t = await start('cardkit');
const { check } = t;
try {
  for (const [theme, w] of [['dark', 1200], ['light', 1200], ['contrast', 800], ['night', 390]]) {
    const page = await t.open({ width: w, height: 800, theme });
    const r = await page.evaluate(async () => {
      const k = await import('/cardkit.js');
      const host = document.createElement('div');
      host.id = 'ck-host';
      host.style.cssText = 'position:fixed;left:0;top:0;width:360px;background:var(--bg-panel);z-index:9999';
      document.body.append(host);
      const size = (e) => { const b = e.getBoundingClientRect(); return { w: Math.round(b.width), h: Math.round(b.height) }; };
      const out = {};
      const head = k.cardHeader('Radar', { open: true });
      head.body.textContent = 'body';
      host.append(head.head, head.body);
      out.head = size(head.head);
      out.bodyOpen = getComputedStyle(head.body).display !== 'none';
      head.head.click();
      out.expandedAfter = head.head.getAttribute('aria-expanded');
      out.bodyHidden = getComputedStyle(head.body).display === 'none';
      host.append(k.fieldTile('RST', '5NN'));
      out.tile = size(host.lastChild);
      let clicked = 0;
      const c1 = k.chip('1', { pressed: false, onClick: () => clicked++ });
      host.append(c1);
      c1.click();
      out.chip = size(c1);
      out.chipPressed = c1.getAttribute('aria-pressed');
      const seg = k.segment([['a', 'One'], ['b', 'Many']], 'a', (v) => { out.picked = v; });
      host.append(seg);
      seg.children[1].click();
      out.seg = size(seg.children[0]);
      out.segPressed = [...seg.children].map((x) => x.getAttribute('aria-pressed'));
      const rows = {};
      for (const g of ['window', 'prepare', 'watch', 'outside']) {
        const row = k.groupRow(g, g, document.createTextNode(' x'));
        host.append(row);
        rows[g] = { h: size(row).h, text: row.textContent, bar: getComputedStyle(row).borderLeftColor, mark: getComputedStyle(row.firstChild).color };
      }
      out.rows = rows;
      const fact = k.evidenceFrame(false, document.createTextNode('fact'));
      const sup = k.evidenceFrame(true, document.createTextNode('sup'));
      host.append(fact, sup);
      out.factStyle = getComputedStyle(fact).borderTopStyle;
      out.supStyle = getComputedStyle(sup).borderTopStyle;
      out.supItalic = getComputedStyle(sup).fontStyle;
      out.glyphs = k.GROUP_GLYPH;
      out.clicked = clicked;
      return out;
    });
    const tag = `${theme} ${w}px`;
    check(`${tag}: the header is 44 px high`, r.head.h >= 44, JSON.stringify(r.head));
    check(`${tag}: the header folds its body`, r.bodyOpen && r.expandedAfter === 'false' && r.bodyHidden);
    check(`${tag}: the tile is at least 44 px`, r.tile.h >= 44 && r.tile.w >= 44, JSON.stringify(r.tile));
    check(`${tag}: a one-character chip is 44 x 44`, r.chip.h >= 44 && r.chip.w >= 44, JSON.stringify(r.chip));
    check(`${tag}: a chip click reaches its handler and aria-pressed is a string`, r.clicked === 1 && r.chipPressed === 'false');
    check(`${tag}: the segment buttons are 44 px and the choice moves`, r.seg.h >= 44 && r.seg.w >= 44 && r.picked === 'b' && r.segPressed.join() === 'false,true', JSON.stringify([r.seg, r.picked, r.segPressed]));
    for (const g of ['window', 'prepare', 'watch', 'outside']) {
      const row = r.rows[g];
      check(`${tag}: the ${g} row is 44 px, has its shape and its word`, row.h >= 44 && row.text.startsWith(r.glyphs[g]) && row.text.includes(g), JSON.stringify(row));
      check(`${tag}: the ${g} bar and shape have the same colour`, row.bar === row.mark, `${row.bar} ${row.mark}`);
    }
    check(`${tag}: the four shapes differ`, new Set(Object.values(r.glyphs)).size === 4);
    check(`${tag}: a fact has a solid frame, a supposition a dashed one and italics`, r.factStyle === 'solid' && r.supStyle === 'dashed' && r.supItalic === 'italic', JSON.stringify([r.factStyle, r.supStyle, r.supItalic]));
    check(`${tag}: no page errors`, page.errors.length === 0, page.errors.join(' | '));
    await page.close();
  }
} catch (e) {
  check('test ran to the end', false, String(e.stack || e));
}
await t.finish();
