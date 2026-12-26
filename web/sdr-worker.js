// The worker of sdr-pump.js. From the page: {type:'start', base, since}, {type:'port', port} (null: let go of the decoder's session; the answer is
// {type:'detached'}). To the page: what `SdrPump` tells. The page ends it with `terminate()`.
import { SdrPump } from './sdr-pump.js';

let pump = null;

self.onmessage = ({ data: m }) => {
  if (m.type === 'start') {
    pump = new SdrPump(m.base, m.since, (what) => self.postMessage(what));
    pump.run().catch((e) => setTimeout(() => { throw e; })); // a rejected promise alone does not reach the page's `onerror`
  } else if (m.type === 'port') {
    pump?.setPort(m.port);
  }
};
