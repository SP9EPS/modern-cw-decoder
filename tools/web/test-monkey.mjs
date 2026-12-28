// T67.51: a short run of the random operator (monkey.mjs) on every kind of start: a sound card, files, a browser that takes away sound, network and storage, two
// tabs, the settings of v0.0.5 and damaged ones. The seeds are fixed, so the steps are the same in every run; a long run with other seeds: docs/web.md.
// usage: node tools/web/test-monkey.mjs (after build.sh)
import { PROFILES, prepare, run } from './monkey.mjs';

const env = await prepare();
let failed = 0;
// the slow processor is for the long runs; two at a time, because each is a decoder that works
const jobs = PROFILES.filter((p) => p !== 'slow').map((profile, i) => ({ profile, seed: 1 + i }));
const work = async () => {
  while (jobs.length > 0) {
    const { profile, seed } = jobs.shift();
    const { faults, steps, seconds } = await run({ ...env, seed, profile, steps: 80, budgetMs: 15000 });
    const ok = faults.length === 0;
    if (!ok) failed++;
    console.log(`${ok ? 'PASS' : 'FAIL'} ${profile}, seed ${seed}: ${steps} steps in ${seconds.toFixed(0)} s ${faults.map((f) => `${f.kind} at step ${f.step}: ${f.detail.slice(0, 400)}`).join(' | ')}`);
  }
};
await Promise.all([work(), work()]);
await env.close();
console.log(failed === 0 ? 'ALL PASS (monkey)' : `${failed} FAILED (monkey)`);
process.exit(failed ? 1 : 0);
