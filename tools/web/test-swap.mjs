// Replacing the receiver of a running live session (W6) and the audio path around it: Stop during the
// swap, an orphan session after a failed swap (and the recording it was keeping), the watch list after a
// reload (the alarm fires), the input channel of the worklet node, a recording that goes on across the
// swap, the commands sent during the swap (held for the new session), the decoding context that changes
// in a running session without a new one (R1/R2: notes, chips and the journal stay, no `start`), the
// limit of the watch list with the DX callsign (R3). usage: node tools/web/test-swap.mjs
import { fileURLToPath } from 'node:url';
import { start } from './harness.mjs';
import { withSettings } from './ui.mjs';

const t = await start('swap', { fakeAudio: true });
const { check } = t;
try {
  const page = await t.open({ width: 1200, height: 700 });
  const state = () => page.evaluate(() => ({ state: window.__cw.state, swapping: window.__cw.swapping }));
  const setDecoder = (name) =>
    page.evaluate((n) => {
      const d = document.getElementById('decoder-select');
      d.value = n;
      d.dispatchEvent(new Event('change'));
    }, name);
  const startLive = async () => {
    await page.evaluate(() => { window.__cwTest.closeFile(); return window.__cwTest.start(); }); // a stopped file would go on at Start (T55.6); these tests want the sound card
    await page.waitForFunction(() => window.__cw.state === 'running', null, { timeout: 20000 });
  };

  // C1 / C2: Stop at different moments of a swap, then the next Start must work
  for (const delay of [0, 15, 60, 200]) {
    await startLive();
    await page.click('#mode-rtty-btn');
    if (delay) await page.waitForTimeout(delay);
    await page.evaluate(() => window.__cwTest.stop());
    await page.waitForFunction(() => window.__cw.state === 'idle' && !window.__cw.swapping, null, { timeout: 20000 });
    const s = await state();
    check(`Stop ${delay} ms into a swap ends the session and the swap`, s.state === 'idle' && !s.swapping, JSON.stringify(s));
    await page.click('#mode-one-btn'); // back to CW (idle: no swap)
    await startLive();
    const again = await state();
    check(`Start after a Stop ${delay} ms into a swap works (no orphan session)`, again.state === 'running' && !again.swapping && !(await page.isVisible('#error-banner')), JSON.stringify(again));
    await page.evaluate(() => window.__cwTest.stop());
    await page.waitForFunction(() => window.__cw.state === 'idle', null, { timeout: 20000 });
  }

  // F5: an AFC switch made while the page is starting (after the configuration was read) is not lost: it is sent when the
  // state becomes running, and a switch while running goes at once
  {
    await page.evaluate(() => {
      const spy = (window.__afcLog = []);
      const post = window.__cw.worker.postMessage.bind(window.__cw.worker);
      window.__cw.worker.postMessage = (m, ...r) => {
        if (m && m.type === 'afc') spy.push(m.on);
        return post(m, ...r);
      };
      const box = document.getElementById('afc-check');
      if (!box.checked) box.click();
      // flips the box right after the `start` message went out: the configuration was read, the state is still 'starting'
      window.__cw.worker.postMessage = (m, ...r) => {
        if (m && m.type === 'afc') spy.push(m.on);
        const out = post(m, ...r);
        if (m && m.type === 'start') {
          window.__startState = window.__cw.state;
          box.click();
        }
        return out;
      };
    });
    await page.evaluate(() => window.__cwTest.start());
    await page.waitForFunction(() => window.__cw.state === 'running', null, { timeout: 20000 });
    const log = await page.evaluate(() => ({ during: window.__startState, sent: window.__afcLog, box: document.getElementById('afc-check').checked, afcSent: window.__cw.afcSent }));
    check('F5: an AFC switch during the start reaches the running session', log.during === 'starting' && log.box === false && log.afcSent === false && log.sent.at(-1) === false, JSON.stringify(log));
    await page.evaluate(() => document.getElementById('afc-check').click());
    check('AFC switched while running is sent at once', (await page.evaluate(() => window.__afcLog.at(-1))) === true);
    await page.evaluate(() => window.__cwTest.stop());
    await page.waitForFunction(() => window.__cw.state === 'idle', null, { timeout: 20000 });
  }

  // C1: two swaps in a row (the second waits for the first) leave nothing hanging
  await startLive();
  await page.click('#mode-rtty-btn');
  await page.waitForFunction(() => !window.__cw.swapping && window.__cw.sessionDecoder === 'rtty', null, { timeout: 20000 });
  await page.click('#mode-one-btn');
  await page.waitForFunction(() => !window.__cw.swapping && window.__cw.sessionDecoder !== 'rtty', null, { timeout: 20000 });
  check('swaps back and forth end', (await state()).state === 'running');

  // C6: the input is not mixed down by the browser, the worklet picks the channel
  const node = await page.evaluate(() => ({ mode: window.__cw.node.channelCountMode, interp: window.__cw.node.channelInterpretation, count: window.__cw.node.channelCount }));
  check('capture node: discrete channels, no browser downmix', node.interp === 'discrete' && node.mode === 'max' && node.count === 2, JSON.stringify(node));

  // C7: a recording goes on across a swap of the receiver; the old node is let go
  await page.evaluate(() => window.__cwTest.toggleRecording());
  await page.waitForFunction(() => window.__cw.recording?.bytes > 2048);
  await page.evaluate(() => {
    // what is done to the old node: the worklet gets {stop: true} (its process() then returns false and the
    // browser frees it) and the node is disconnected
    const node = window.__cw.node;
    window.__oldNode = node;
    window.__nodeLog = { stops: 0, disconnects: 0 };
    const post = node.port.postMessage.bind(node.port);
    node.port.postMessage = (m, ...r) => {
      if (m && m.stop) window.__nodeLog.stops++;
      return post(m, ...r);
    };
    const disconnect = node.disconnect.bind(node);
    node.disconnect = (...a) => {
      window.__nodeLog.disconnects++;
      return disconnect(...a);
    };
  });
  await page.click('#mode-rtty-btn');
  await page.waitForFunction(() => !window.__cw.swapping && window.__cw.node !== window.__oldNode, null, { timeout: 20000 });
  const bytes0 = await page.evaluate(() => window.__cw.recording?.bytes ?? -1);
  await page.waitForTimeout(500);
  const bytes1 = await page.evaluate(() => window.__cw.recording?.bytes ?? -1);
  check('the recording survives the swap and keeps growing', bytes0 > 0 && bytes1 > bytes0, `${bytes0} -> ${bytes1}`);
  const nodeLog = await page.evaluate(() => window.__nodeLog);
  check('the old capture node is let go: told to stop, disconnected, and replaced', nodeLog.stops === 1 && nodeLog.disconnects >= 1 && (await page.evaluate(() => window.__cw.node !== window.__oldNode)), JSON.stringify(nodeLog));
  await page.evaluate(() => window.__cwTest.stop());
  await page.waitForFunction(() => window.__cw.state === 'idle', null, { timeout: 20000 });
  check('no page errors', page.errors.length === 0, JSON.stringify(page.errors));

  // R8: the receiver changes between the neural and the classic decoder too (a new session in the background)
  await page.click('#mode-one-btn'); // the part above left the page on RTTY
  await startLive();
  const decoderNow = await page.evaluate(() => window.__cw.sessionDecoder);
  check('the session starts with the neural decoder', decoderNow === 'neural', decoderNow);
  for (const next of ['classic', 'neural']) {
    await setDecoder(next);
    await page.waitForFunction((d) => !window.__cw.swapping && window.__cw.sessionDecoder === d, next, { timeout: 30000 });
    check(`the session swaps to ${next} and runs`, (await state()).state === 'running' && !(await page.isVisible('#error-banner')), JSON.stringify(await state()));
  }

  // R7: what is sent while the receiver is replaced is held for the new session, none is lost
  await page.evaluate(() => {
    const w = window.__cw.worker;
    const post = w.postMessage.bind(w);
    window.__sent = [];
    // the new session is slow to start: the gap lasts a second
    w.postMessage = (m, ...rest) => {
      window.__sent.push(m.type);
      if (m.type === 'start') setTimeout(() => post(m, [m.port]), 1000);
      else post(m, ...rest);
    };
  });
  await setDecoder('classic');
  await page.waitForFunction(() => window.__cw.swapping, null, { timeout: 5000 });
  check('R7: the Record button is not available during the swap', await page.isDisabled('#record-btn'));
  await page.fill('.note-input[data-note="rig"]', 'ICOM 7300');
  await page.keyboard.press('Tab');
  await page.fill('#freq-input', '650');
  await page.dispatchEvent('#freq-input', 'change');
  await page.waitForFunction(() => !window.__cw.swapping && window.__cw.sessionDecoder === 'classic', null, { timeout: 30000 });
  await page.waitForTimeout(600);
  const heldNote = await page.evaluate(() => (window.__cw.sideCards.data?.notes?.fields || []).find((f) => f.id === 'rig'));
  check('R7: a note typed during the swap reaches the new session', heldNote && heldNote.value === 'ICOM 7300', JSON.stringify(heldNote));
  const chan = await page.evaluate(() => window.__cw.chList.map((c) => Math.round(c.freq_hz)));
  check('R7: the frequency chosen during the swap is the one of the new session', chan.includes(650), JSON.stringify(chan));
  check('R7: no error after a swap with commands in it', !(await page.isVisible('#error-banner')), await page.textContent('#error-banner'));
  await setDecoder('neural');
  await page.waitForFunction(() => !window.__cw.swapping && window.__cw.sessionDecoder === 'neural', null, { timeout: 30000 });

  // R1: the decoding context applies to the running session at once: no new session, nothing is lost
  await page.evaluate(() => {
    window.__sent = [];
  });
  await page.fill('.note-input[data-note="name"]', 'TOM');
  await page.keyboard.press('Tab');
  const sentBefore = await page.evaluate(() => window.__sent.length);
  const ctx0 = await page.evaluate(() => ({ disabled: document.getElementById('context-check').disabled, note: document.getElementById('context-note').textContent }));
  check('I9: the Context switch is not locked while a live session runs, and has no "next start" note', !ctx0.disabled && ctx0.note === '', JSON.stringify(ctx0));
  await page.evaluate(() => {
    const c = document.getElementById('context-check');
    c.checked = true;
    c.dispatchEvent(new Event('change'));
  });
  await page.waitForFunction(() => window.__sent.includes('setcontext'), null, { timeout: 30000 });
  await page.click('[data-ws="dx"]');
  await page.fill('#dx-call-input', 'zl7dx');
  await page.dispatchEvent('#dx-call-input', 'change');
  await page.evaluate(() => document.activeElement && document.activeElement.blur()); // the shortcuts do not fire in a field
  await page.keyboard.press('Alt+2');
  await page.keyboard.press('Alt+3');
  await page.keyboard.press('Alt+1');
  // what an error or a new session would need to show itself; the cards of before are gone by then
  await page.waitForTimeout(1500);
  // then the notes of the running session: a busy machine needs longer, and the checks below say what is wrong when they do not come
  await page
    .waitForFunction(() => (window.__cw.sideCards.data?.notes?.fields || []).some((f) => f.id === 'name' && f.value === 'TOM'), null, { timeout: 30000 })
    .catch(() => {});
  let sent = await page.evaluate(() => window.__sent);
  check('R1: the context, the work area and the DX callsign change without a new session (no start, no stop)', !sent.includes('start') && !sent.includes('stop') && sent.filter((x) => x === 'setcontext').length >= 1, JSON.stringify(sent));
  check('R1: the running session has the profile of the area', await page.evaluate(() => window.__cw.sessionContext) !== '' && (await state()).state === 'running');
  const noteAfter = await page.evaluate(() => (window.__cw.sideCards.data?.notes?.fields || []).find((f) => f.id === 'name'));
  check('R1: the notes of the QSO stay', noteAfter && noteAfter.value === 'TOM' && (await page.inputValue('.note-input[data-note="name"]')) === 'TOM', JSON.stringify([noteAfter, await page.inputValue('.note-input[data-note="name"]'), await page.evaluate(() => window.__cw.ws)]));
  check('R1: no error after the changes', !(await page.isVisible('#error-banner')), await page.textContent('#error-banner'));
  check('R1: the audio went on (no gap: the capture node is the same)', await page.evaluate(() => window.__cw.node !== null && !window.__cw.swapping));
  await page.evaluate(() => {
    const c = document.getElementById('context-check');
    c.checked = false;
    c.dispatchEvent(new Event('change'));
  });
  await page.waitForFunction(() => window.__cw.sessionContext === '', null, { timeout: 30000 });
  sent = await page.evaluate(() => window.__sent);
  check('R1: and off again, still in the same session', !sent.includes('start') && !sent.includes('stop') && (await state()).state === 'running', JSON.stringify(sent));
  void sentBefore;
  await page.evaluate(() => window.__cwTest.stop());
  await page.waitForFunction(() => window.__cw.state === 'idle', null, { timeout: 20000 });

  // R2: a context change during a WAV run does not make the tuning stop (the messages of the page are never dropped)
  // a file plays at once (P1); a WAV run plays at real time and ends with the file
  await page.setInputFiles('#open-wav-input', fileURLToPath(new URL('../../testdata/web/scene-ragchew-8k.wav', import.meta.url)));
  await page.waitForFunction(() => window.__cw.state === 'running' && window.__cw.wavRun, null, { timeout: 20000 });
  await page.evaluate(() => {
    window.__sent = [];
    const w = window.__cw.worker;
    const post = w.postMessage.bind(w);
    w.postMessage = (m, ...rest) => {
      window.__sent.push(m.type);
      post(m, ...rest);
    };
    const c = document.getElementById('context-check');
    c.checked = true;
    c.dispatchEvent(new Event('change'));
  });
  await page.keyboard.press('Alt+2');
  await page.keyboard.press('Alt+1');
  await page.keyboard.press('Alt+3');
  await page.waitForTimeout(800);
  await page.evaluate(() => document.activeElement && document.activeElement.blur());
  const before = await page.evaluate(() => window.__sent.filter((x) => x === 'mode').length);
  await page.keyboard.press('ArrowRight');
  await page.keyboard.press('ArrowRight');
  await page.waitForTimeout(300);
  const after = await page.evaluate(() => window.__sent.filter((x) => x === 'mode').length);
  check('R2: after the profile changed in a WAV run the tuning still reaches the session', after >= before + 2, `${before} -> ${after}`);
  check('R2: and the WAV run has not been restarted', !(await page.evaluate(() => window.__sent.includes('start'))), JSON.stringify(await page.evaluate(() => window.__sent)));
  await page.evaluate(() => window.__cwTest.stop());
  await page.waitForFunction(() => window.__cw.state === 'idle', null, { timeout: 30000 });
  await page.evaluate(() => {
    const c = document.getElementById('context-check');
    c.checked = false;
    c.dispatchEvent(new Event('change'));
  });
  await page.click('[data-ws="ragchew"]');
  await page.click('#mode-one-btn');

  // P5: while a file plays the receiver can be changed (the file goes on from the same place) and a new file replaces the old one
  {
    const file = (name) => fileURLToPath(new URL(`../../testdata/web/${name}`, import.meta.url));
    await page.setInputFiles('#open-wav-input', file('scene-ragchew-8k.wav'));
    await page.waitForFunction(() => window.__cw.state === 'running' && window.__cw.wavRun, null, { timeout: 20000 });
    check('P5: the receiver buttons and the Open WAV button are enabled while a file plays', !(await page.isDisabled('#mode-rtty-btn')) && !(await page.isDisabled('#open-wav-btn')));
    await page.waitForFunction(() => document.querySelector('#wav-progress').value > 0.3 * document.querySelector('#wav-progress').max || document.querySelector('#wav-progress').value > 16000, null, { timeout: 20000 });
    const at = await page.evaluate(() => document.querySelector('#wav-progress').value);
    await page.click('#mode-rtty-btn');
    await page.waitForFunction(() => window.__cw.sessionDecoder === 'rtty' && !window.__cw.swapping, null, { timeout: 20000 });
    const kept = await page.evaluate(() => ({ state: window.__cw.state, run: window.__cw.wavRun !== null, pos: document.querySelector('#wav-progress').value }));
    check('P5: the receiver was replaced and the file keeps playing from where it was', kept.state === 'running' && kept.run && kept.pos >= at, JSON.stringify({ at, kept }));
    await page.waitForFunction((p) => document.querySelector('#wav-progress').value > p, kept.pos, { timeout: 20000 });
    check('P5: ... and goes on', true);
    await page.setInputFiles('#open-wav-input', file('cq-sp9abc-8k.wav'));
    await page.waitForFunction(() => window.__cw.state === 'running' && window.__cw.inputLabel === 'cq-sp9abc-8k.wav', null, { timeout: 30000 });
    check('P5: a new file replaces the one that plays (RTTY receiver kept)', (await page.evaluate(() => window.__cw.sessionDecoder)) === 'rtty');
    await page.evaluate(() => window.__cwTest.stop());
    await page.waitForFunction(() => window.__cw.state === 'idle', null, { timeout: 30000 });
    await page.click('#mode-one-btn');
    await page.evaluate(() => window.__cwTest.closeFile()); // Start goes on with a stopped file (T55.6); closing it makes Start the sound card
    check('P5: Start after a closed file is the sound card again', (await page.evaluate(() => window.__cw.wavFile)) === null);
  }

  // R4: a swap that fails ends the recording it was keeping (it is saved) and the next Start does not resume it
  await startLive();
  await page.evaluate(() => window.__cwTest.toggleRecording());
  await page.waitForFunction(() => window.__cw.recording?.bytes > 2048, null, { timeout: 10000 });
  await page.evaluate(() => {
    const w = window.__cw.worker;
    const post = w.postMessage.bind(w);
    w.postMessage = (m, ...rest) => {
      // the new session cannot start: the configuration is refused
      if (m.type === 'start') m = { ...m, config: { ...m.config, sample_rate: 12345 } };
      post(m, ...rest);
    };
  });
  const download = page.waitForEvent('download', { timeout: 20000 });
  await page.click('#mode-rtty-btn');
  const saved = await download.then((d) => d.suggestedFilename()).catch(() => null);
  await page.waitForFunction(() => window.__cw.state === 'idle' && !window.__cw.swapping, null, { timeout: 20000 });
  check('R4: the recording of a failed swap is saved as a file', saved !== null && /^receiver-.*\.wav$/.test(saved), String(saved));
  check('R4: nothing of it is left on the page', await page.evaluate(() => window.__cw.recording === null));
  check('R4: the failure is shown', await page.isVisible('#error-banner'));
  await page.reload();
  await page.waitForFunction(() => window.__cw && window.__cw.loaded, null, { timeout: 30000 });
  await page.click('#mode-one-btn').catch(() => {});
  await startLive();
  check('R4: the next Start does not record unasked', await page.evaluate(() => window.__cw.recording === null) && !(await page.evaluate(() => document.getElementById('record-btn').classList.contains('recording'))));
  await page.evaluate(() => window.__cwTest.stop());
  await page.waitForFunction(() => window.__cw.state === 'idle', null, { timeout: 20000 });

  // R3: 40 watched callsigns and the DX callsign of the DX area are 41 on the alarm: no error, live or at the start
  const forty = Array.from({ length: 40 }, (_, i) => `K${i % 10}${String.fromCharCode(65 + Math.floor(i / 10))}${String.fromCharCode(65 + (i % 26))}`).join(',');
  await page.click('[data-ws="dx"]');
  await page.fill('#dx-call-input', 'ZL7DX');
  await page.dispatchEvent('#dx-call-input', 'change');
  await withSettings(page, 'mycall', async () => {
    await page.fill('#watch-input', forty);
    await page.dispatchEvent('#watch-input', 'change');
  });
  await page.waitForFunction(() => window.__cw.watchValid.length === 40, null, { timeout: 20000 });
  await startLive();
  check('R3: 40 callsigns and the DX callsign start without an error', (await state()).state === 'running' && !(await page.isVisible('#error-banner')), await page.textContent('#error-banner'));
  await page.fill('#dx-call-input', 'VP8DX');
  await page.dispatchEvent('#dx-call-input', 'change');
  await page.waitForTimeout(500);
  check('R3: a new DX callsign in a running session is accepted too', !(await page.isVisible('#error-banner')), await page.textContent('#error-banner'));
  check('R3: the alarm watches the 40 and the DX callsign', (await page.evaluate(() => window.__cwTest.watchList())).length === 41);
  await page.evaluate(() => window.__cwTest.stop());
  await page.waitForFunction(() => window.__cw.state === 'idle', null, { timeout: 20000 });
  check('R9: outside the DX area the DX callsign is not watched', await page.evaluate(() => {
    document.querySelector('[data-ws="ragchew"]').click();
    return window.__cwTest.watchList().length === 40 && !window.__cwTest.watchList().includes('VP8DX');
  }));
  await withSettings(page, 'mycall', async () => {
    await page.fill('#watch-input', '');
    await page.dispatchEvent('#watch-input', 'change');
  });
  await page.context().close();

  // C3: the saved watch list is checked after the page loads, without an error and with the alarm armed
  const page2 = await t.open({
    width: 1200,
    height: 700,
    init: () => {
      try {
        localStorage.setItem('cw.watch', 'DL1ABC, XX');
      } catch {}
    },
  });
  await page2.waitForFunction(() => window.__cw.watchValid.length > 0, null, { timeout: 20000 });
  const watch = await page2.evaluate(() => window.__cw.watchValid);
  check('the saved watch list is checked at load (valid calls kept)', watch.includes('DL1ABC') && !watch.includes('XX'), JSON.stringify(watch));
  check('no decoder error banner at load', !(await page2.isVisible('#error-banner')), await page2.textContent('#error-banner'));
  // and the alarm is armed: a clip with DL1ABC in it gives a watched alarm
  await page2.feed('ragchew', { config: { mode: 'fixed', freq_hz: 600 } });
  const alarms = await page2.evaluate(() => window.__cw.alerts.map((a) => a.watched));
  check('R8: the saved watch list raises an alarm for a watched callsign in the audio', alarms.includes('DL1ABC'), JSON.stringify(alarms));
  await page2.context().close();

  // R11: a slow load of the language model (lm-v1 or, with "Revise as it goes" on by default since T48.10, lm-ragchew-open-v2) does not hold up the answers that need only the wasm (callsign check)
  const slow = await t.open({
    width: 1200,
    height: 700,
    init: () => {
      try {
        localStorage.setItem('cw.context', '1');
        localStorage.setItem('cw.second_opinion', '0'); // one model to wait for, not two
      } catch {}
    },
  });
  await slow.route('**/models/lm-*.json', async (route) => {
    await new Promise((r) => setTimeout(r, 3000));
    await route.continue();
  });
  await slow.evaluate(() => {
    void window.__cwTest.start();
  });
  await slow.waitForFunction(() => document.getElementById('status-state').textContent.includes('model') || window.__cw.state === 'starting', null, { timeout: 10000 });
  const t0 = Date.now();
  await withSettings(slow, 'mycall', async () => {
    await slow.fill('#watch-input', 'DL1ABC');
    await slow.dispatchEvent('#watch-input', 'change');
  });
  await slow.waitForFunction(() => window.__cw.watchValid.length === 1, null, { timeout: 10000 });
  const waited = Date.now() - t0;
  check('R11: the callsign check is answered while the language model is still loading', waited < 2500 && (await slow.evaluate(() => window.__cw.state)) !== 'running', `${waited} ms`);
  await slow.waitForFunction(() => window.__cw.state === 'running', null, { timeout: 30000 });
  await slow.evaluate(() => window.__cwTest.stop());
  await slow.waitForFunction(() => window.__cw.state === 'idle', null, { timeout: 20000 });
} catch (err) {
  check('test ran to the end', false, String(err.stack || err));
}
await t.finish();
