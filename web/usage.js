// Anonymous usage counts of the published page: a visit, a start of the decoder, how long it ran (a range), a decoder that
// did not load. They go to PostHog (servers in the EU) as plain requests: no script of anybody else runs in the page, there is no cookie, and the id is a
// random one that lives as long as the open page. Never sent: sound, decoded text, callsigns, frequencies, file or device names, texts of errors.
// Only the public address sends: a local copy, the bridge, the tests and a copy on another address do not. The switch is in Settings, Session.

/** The one address whose copy of the page sends the counts. */
export const USAGE_HOST = 'sp9eps.github.io';
/** The project key of PostHog. It is public by design: it can only add events, not read them. */
export const USAGE_KEY = 'phc_rZnxdK3UwzPwWKxED2yTDapfWnKXzATiBfGj7VKHeN3B';
/** Where the events go. The body is base64 in text/plain, as PostHog's own library sends its last events: no preflight, so it also works while the page closes. */
export const USAGE_URL = 'https://eu.i.posthog.com/i/v0/e/?compression=base64';

/** What each event may carry. A property that is not here is dropped, so that nothing more leaves the page by mistake. */
const ALLOWED = {
  $pageview: ['lang'],
  decode_start: ['source', 'decoder', 'mode', 'area', 'lang', 'version', 'model'],
  decode_end: ['source', 'minutes'],
  load_failed: ['lang'],
};

/** Whether this copy of the page is the one that counts. */
export function usageAvailable(location = globalThis.location) {
  return location?.protocol === 'https:' && location.hostname === USAGE_HOST;
}

/** Whether the counts are on: the choice in Settings, and without one yes, unless the browser asks not to be tracked. `stored` is '1', '0' or null. */
export function usageWanted(stored, nav = globalThis.navigator) {
  if (stored === '1' || stored === '0') return stored === '1';
  return nav?.doNotTrack !== '1' && nav?.globalPrivacyControl !== true;
}

/** The range of a time of decoding in minutes, as it is sent. */
export function minutesRange(seconds) {
  const m = seconds / 60;
  if (m < 1) return '<1';
  if (m < 5) return '1-5';
  if (m < 15) return '5-15';
  if (m < 60) return '15-60';
  return m < 180 ? '60-180' : '180+';
}

/** The event as it is sent. `$ip: null`, no GeoIP and no profile of a person: PostHog keeps the count only. */
export function usageEvent(name, props, id) {
  const kept = Object.fromEntries((ALLOWED[name] ?? []).filter((k) => props[k] !== undefined && props[k] !== null).map((k) => [k, String(props[k])]));
  return { api_key: USAGE_KEY, event: name, distinct_id: id, properties: { ...kept, $process_person_profile: false, $geoip_disable: true, $ip: null } };
}

/** The counts of one open page. A failure to send (an ad blocker, no network) is silent and nothing is tried again. */
export class Usage {
  /** `wanted()` is asked before every event, so the switch in Settings acts at once. */
  constructor({ available = usageAvailable(), wanted, send = postUsage, now = () => performance.now() }) {
    this.available = available;
    this.wanted = wanted;
    this.send = send;
    this.now = now;
    this.id = null;
    this.run = null;
  }

  /** Sends one event when the counts are on; true when it was handed over. It never throws: a count must not stop the decoder. */
  count(name, props = {}) {
    try {
      if (!this.available || !this.wanted() || !ALLOWED[name]) return false;
      this.id ??= crypto.randomUUID(); // (a browser without it, e.g. Safari before 15.4, is not counted)
      this.send(usageEvent(name, props, this.id));
      return true;
    } catch {
      return false;
    }
  }

  /** The decoder started. A start that was not counted (the switch was off) has no end either. */
  begin(props) {
    this.run = this.count('decode_start', props) ? { source: props.source, t0: this.now() } : null;
  }

  /** The decoder stopped, or the page closes; one start has at most one end. */
  end() {
    if (!this.run) return;
    const { source, t0 } = this.run;
    this.run = null;
    this.count('decode_end', { source, minutes: minutesRange((this.now() - t0) / 1000) });
  }
}

/** Posts an event; it outlives the page (`keepalive`) and carries no cookie and no address of the page. */
function postUsage(event) {
  try {
    void fetch(USAGE_URL, {
      method: 'POST',
      body: btoa(JSON.stringify(event)), // names and values are ASCII: codes, numbers, versions
      headers: { 'Content-Type': 'text/plain' },
      keepalive: true,
      credentials: 'omit',
      referrerPolicy: 'no-referrer',
    }).catch(() => {});
  } catch {
    /* a count that cannot be sent is lost */
  }
}
