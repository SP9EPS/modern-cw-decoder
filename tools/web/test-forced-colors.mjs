// The forced colours of the browser (the high contrast of the system, T67.38p): what is chosen and what is on is told without our own colours.
// usage: node tools/web/test-forced-colors.mjs (after tools/web/build.sh)
import { start } from './harness.mjs';

const t = await start('forced-colors');
const { check } = t;
try {
  for (const scheme of ['dark', 'light']) {
    const p = await t.open({ width: 1366, height: 768, lang: 'en', theme: 'system' });
    await p.emulateMedia({ forcedColors: 'active', colorScheme: scheme });
    const look = await p.evaluate(async () => {
      const style = (e, pseudo) => getComputedStyle(e, pseudo);
      const system = (name) => { const e = document.createElement('b'); e.style.cssText = `forced-color-adjust: none; background: ${name}`; document.body.append(e); const c = style(e).backgroundColor; e.remove(); return c; };
      const [highlight, ink, onHighlight] = ['Highlight', 'CanvasText', 'HighlightText'].map(system);
      const line = (e) => { const c = style(e); return `${c.outlineStyle} ${c.outlineWidth} ${c.outlineColor}`; };
      document.getElementById('ws-contest-btn').click();
      const twins = {};
      for (const [name, on, off] of [['area', 'ws-contest-btn', 'ws-dx-btn'], ['mode', 'mode-one-btn', 'mode-many-btn']]) twins[name] = [line(document.getElementById(on)), line(document.getElementById(off))];
      const on = document.getElementById('ws-contest-btn');
      const size = on.getBoundingClientRect().width;
      on.focus({ focusVisible: true });
      await new Promise((r) => setTimeout(r, 250));
      const focused = { full: style(on).backgroundColor === highlight, still: on.getBoundingClientRect().width === size };
      document.getElementById('settings-btn').click();
      document.getElementById('tab-btn-context').click();
      document.getElementById('tab-btn-text').click();
      document.activeElement.blur();
      twins.tab = [line(document.getElementById('tab-btn-text')), line(document.getElementById('tab-btn-context'))];
      // the meter and the symbol of the reception, set as the page sets them
      const level = document.createElement('span'); // (the page draws its own ones again and again)
      level.className = 'meter';
      level.innerHTML = '<i class="on"></i><i></i>';
      document.body.append(level);
      const steps = level.children;
      await new Promise((r) => setTimeout(r, 250));
      const meter = [style(steps[0]).backgroundColor, style(steps[1]).backgroundColor];
      const own = document.createElement('div');
      own.className = 'txt';
      own.innerHTML = '<span class="mc-exact">SP9ABC</span><span>SP9ABC</span><span class="k-call">DL1ABC</span>';
      document.body.append(own);
      const weight = [...own.children].slice(1).map((e) => Number(style(e).fontWeight));
      const call = [...own.children].map((e) => style(e).backgroundColor);
      own.remove();
      // the words on the system's colour: a chosen row of "Stations" with the focus, the chip of the own callsign with its count
      const box = document.createElement('div');
      box.innerHTML = `<div class="stations-list"><button class="st-row st-ok selected" aria-pressed="true"><span class="st-mark">OK</span><span class="st-reach">x</span></button><button class="st-row st-hard selected" aria-pressed="true"><span class="st-mark">x</span></button></div>
        <div class="chips"><button class="chip own"><span class="chip-call">SP9ABC</span><span class="chip-rest"> ×3</span></button></div>`;
      document.body.append(box);
      const words = {};
      for (const row of box.querySelectorAll('.st-row')) {
        row.focus({ focusVisible: true });
        await new Promise((r) => setTimeout(r, 250));
        for (const e of row.children) words[`${row.className} ${e.className}`] = style(e).color;
      }
      for (const e of box.querySelectorAll('.chip.own *')) words[e.className] = style(e).color;
      // the chosen line of the list of the Radar, whose own rule has more weight
      box.innerHTML = '<button class="rd-listline" aria-pressed="true">x</button><button class="rd-listline" aria-pressed="false">x</button>';
      document.activeElement.blur();
      twins['line of the Radar'] = [...box.children].map(line);
      box.remove();
      const rx = document.getElementById('status-rx');
      rx.innerHTML = '<span class="rx-sym">x</span>';
      const symbols = ['waiting', 'receiving'].map((state) => { rx.dataset.state = state; const c = style(rx.firstElementChild, '::before'); return `${c.backgroundImage} ${c.backgroundColor}`; });
      return { twins, focused, meter, call, weight, symbols, highlight, ink, onHighlight, words };
    });
    for (const [name, [on, off]] of Object.entries(look.twins)) check(`${scheme}: the chosen ${name} has a frame, the others do not`, /^solid 3px/.test(on) && /^none/.test(off), JSON.stringify([on, off]));
    check(`${scheme}: a chosen button with the focus is full and keeps its size`, look.focused.full && look.focused.still, JSON.stringify(look.focused));
    check(`${scheme}: a lit step of the level meter differs from a dark one`, look.meter[0] === look.ink && look.meter[1] !== look.ink, JSON.stringify(look.meter));
    check(`${scheme}: the own callsign in the text differs from the text`, look.call[0] === look.highlight && look.call[1] !== look.highlight, JSON.stringify(look.call));
    check(`${scheme}: another callsign in the text is bold (B14)`, look.weight[1] >= 700 && look.weight[0] < 600, JSON.stringify(look.weight));
    check(`${scheme}: the words on the system's colour have the colour that belongs to it`, Object.values(look.words).every((c) => c === look.onHighlight), JSON.stringify([look.onHighlight, look.words]));
    check(`${scheme}: waiting is drawn as half a circle, receiving as a full one`, look.symbols[0].startsWith('linear-gradient') && look.symbols[1] === `none ${look.ink}`, JSON.stringify(look.symbols));
    await p.close();
  }
} catch (err) {
  check('test ran to the end', false, err.message.split('\n')[0]);
}
await t.finish();
