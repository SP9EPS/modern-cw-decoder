// T13.8: the capture worklet in Node: no allocation in process() (static check) and its behaviour
// with a fake port: blocks, header, dropped blocks when the pool is empty, return of buffers.
import fs from 'node:fs';
import path from 'node:path';
import vm from 'node:vm';
import { fileURLToPath } from 'node:url';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
const source = fs.readFileSync(process.argv[2] ?? path.join(root, 'web/capture-processor.js'), 'utf8');
let failures = 0;
const check = (name, ok, detail = '') => {
  console.log(`${ok ? 'PASS' : 'FAIL'} ${name} ${detail}`);
  if (!ok) failures++;
};

// ---- static check of the body of process() ----
const start = source.indexOf('  process(');
const open = source.indexOf('{', start);
let depth = 0;
let end = open;
for (let i = open; i < source.length; i++) {
  if (source[i] === '{') depth++;
  if (source[i] === '}' && --depth === 0) {
    end = i;
    break;
  }
}
const body = source.slice(open + 1, end).replace(/\/\/.*$/gm, '');
const forbidden = [
  ['new', /\bnew\b/],
  ['array literal', /(^|[=(,:?!&|+\-*/\s])\[/m],
  ['object literal', /(^|[=(,:?]|\breturn)\s*\{/m],
  ['template literal', /`/],
  ['arrow function', /=>/],
  ['function expression', /\bfunction\b/],
  ['spread', /\.\.\./],
  ['slice/subarray/map/filter/concat', /\.(slice|subarray|map|filter|concat|from)\(/],
  ['string concatenation with +', /['"]\s*\+|\+\s*['"]/],
];
for (const [name, re] of forbidden) check(`process() has no ${name}`, !re.test(body));
check('process() body found', body.includes('postMessage'), `${body.length} chars`);

// ---- behaviour ----
let Processor;
const context = {
  AudioWorkletProcessor: class {
    constructor() {
      this.port = { onmessage: null, postMessage() {} };
    }
  },
  registerProcessor(name, cls) {
    context.registered = [name, cls];
  },
};
vm.createContext(context);
vm.runInContext(source, context);
check('registers "capture-processor"', context.registered && context.registered[0] === 'capture-processor');
Processor = context.registered[1];

const sent = [];
const out = { onmessage: null, postMessage(buffer, list) { sent.push({ buffer, list }); } };
const p = new Processor({ processorOptions: { blockSize: 256, pool: 2 } });
const inputs = (data) => [[data]];
const ramp = (from) => Float32Array.from({ length: 128 }, (_, i) => (from + i) / 1000);

check('without a port nothing is sent and process returns true', p.process(inputs(ramp(0))) === true && sent.length === 0);
p.port.onmessage({ data: { port: out } });
check('empty input is accepted', p.process([[]]) === true && p.process([]) === true);
for (let k = 0; k < 2; k++) p.process(inputs(ramp(k * 128)));
check('a full block is sent after 256 samples', sent.length === 1);
const first = new Float32Array(sent[0].buffer);
check('block size and transfer list', first.length === 2 + 256 && sent[0].list.length === 1 && sent[0].list[0] === sent[0].buffer);
check('header: dropped 0, sequence 0', first[0] === 0 && first[1] === 0);
check('samples are copied in order', Math.abs(first[2] - 0) < 1e-6 && Math.abs(first[2 + 255] - 0.255) < 1e-6);
// second block uses the second buffer of the pool
for (let k = 2; k < 4; k++) p.process(inputs(ramp(k * 128)));
check('second block sent, sequence 1', sent.length === 2 && new Float32Array(sent[1].buffer)[1] === 1);
// pool is empty now: the next 256 samples are dropped and counted
for (let k = 4; k < 6; k++) p.process(inputs(ramp(k * 128)));
check('with an empty pool nothing is sent', sent.length === 2);
// the worker gives a buffer back (a detached original is replaced here by a new one of the same size)
// (made in the worklet's own realm, as the browser's structured clone does)
out.onmessage({ data: vm.runInContext('new ArrayBuffer((2 + 256) * 4)', context) });
for (let k = 6; k < 8; k++) p.process(inputs(ramp(k * 128)));
check('after a buffer is returned blocks flow again', sent.length === 3);
const third = new Float32Array(sent[2].buffer);
check('the header counts the dropped samples (256)', third[0] === 256, `got ${third[0]}`);
out.onmessage({ data: 'not a buffer' });
check('messages that are not buffers are ignored', true);

// ---- K1: the channel of a stereo input ----
for (const [channel, expect] of [[undefined, 0.2], ['left', 0.2], ['right', 0.6], ['mix', 0.4]]) {
  const sink = [];
  const port = { onmessage: null, postMessage(buffer) { sink.push(new Float32Array(buffer)); } };
  const q = new Processor({ processorOptions: { blockSize: 128, pool: 2, channel } });
  q.port.onmessage({ data: { port } });
  const left = new Float32Array(128).fill(0.2);
  const right = new Float32Array(128).fill(0.6);
  q.process([[left, right]]);
  check(`stereo input, channel ${channel ?? 'default'}: sample ${expect}`, sink.length === 1 && Math.abs(sink[0][2] - expect) < 1e-6 && Math.abs(sink[0][2 + 127] - expect) < 1e-6, `${sink[0]?.[2]}`);
}
{
  const sink = [];
  const port = { onmessage: null, postMessage(buffer) { sink.push(new Float32Array(buffer)); } };
  const q = new Processor({ processorOptions: { blockSize: 128, pool: 2, channel: 'right' } });
  q.port.onmessage({ data: { port } });
  q.process([[new Float32Array(128).fill(0.3)]]);
  check('a one-channel input gives its only channel whatever was chosen', sink.length === 1 && Math.abs(sink[0][2] - 0.3) < 1e-6);
}

// ---- W6: a node that is let go ends its process() ----
{
  const sink = [];
  const port = { onmessage: null, postMessage(buffer) { sink.push(buffer); } };
  const q = new Processor({ processorOptions: { blockSize: 128, pool: 2 } });
  q.port.onmessage({ data: { port } });
  check('a running node returns true', q.process([[new Float32Array(128)]]) === true && sink.length === 1);
  q.port.onmessage({ data: { stop: true } });
  check('after {stop:true} process() returns false and sends nothing', q.process([[new Float32Array(128)]]) === false && sink.length === 1);
}

console.log(failures === 0 ? 'ALL PASS' : `${failures} FAILED`);
process.exit(failures === 0 ? 0 : 1);
