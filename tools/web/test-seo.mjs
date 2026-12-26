// What search engines and link previews read (docs/web.md): the title, the description, the canonical address and the preview picture of
// the decoder page and of the two description pages, the language pairs, the site map, and that every local link leads to a file.
// No browser and no build needed. usage: node tools/web/test-seo.mjs
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { STRINGS } from '../../web/strings.js';

const web = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../../web');
const BASE = 'https://sp9eps.github.io/modern-cw-decoder/';
const PAGES = ['', 'morse-code-decoder/', 'dekoder-cw/'];
let failures = 0;
const check = (name, ok, detail = '') => {
  if (!ok) failures += 1;
  console.log(`${ok ? 'PASS' : 'FAIL'} ${name}${ok || !detail ? '' : `: ${detail}`}`);
};
/** The file of a public address or of a path under web/. */
const fileOf = (rel) => path.join(web, rel === '' || rel.endsWith('/') ? `${rel}index.html` : rel);
const attrs = (html, re) => [...html.matchAll(re)].map((m) => m[1]);

const seen = { title: new Set(), description: new Set() };
const pairs = [];
for (const page of PAGES) {
  const name = page || 'the decoder';
  const html = fs.readFileSync(fileOf(page), 'utf8');
  const head = html.slice(0, html.indexOf('</head>'));
  const title = attrs(head, /<title>([^<]+)<\/title>/g);
  const description = attrs(head, /<meta name="description" content="([^"]+)">/g);
  check(`${name}: one title and one description, of a length that a result page shows`, title.length === 1 && title[0].length <= 70 && description.length === 1 && description[0].length >= 70 && description[0].length <= 175, `${title[0]?.length} ${description[0]?.length}`);
  seen.title.add(title[0]);
  seen.description.add(description[0]);
  check(`${name}: the canonical address and og:url are its own`, attrs(head, /<link rel="canonical" href="([^"]+)">/g).join() === BASE + page && attrs(head, /<meta property="og:url" content="([^"]+)">/g).join() === BASE + page);
  const image = attrs(head, /<meta property="og:image" content="([^"]+)">/g);
  const png = image.length === 1 && image[0].startsWith(BASE) ? fs.readFileSync(fileOf(image[0].slice(BASE.length))) : null;
  check(`${name}: the preview picture exists and is 1200x630`, png !== null && png.readUInt32BE(16) === 1200 && png.readUInt32BE(20) === 630, image.join());
  check(`${name}: not hidden from search engines`, !/noindex/i.test(head));
  const local = attrs(html, /(?:href|src)="([^"]+)"/g).filter((u) => !/^(?:[a-z]+:|#)/i.test(u));
  // dist/ is made by build.sh
  const missing = local.map((u) => path.posix.join(page, u).replace(/^\.\/?/, '')).filter((u) => !u.startsWith('dist/') && !fs.existsSync(fileOf(u)));
  check(`${name}: every local link leads to a file (${local.length})`, local.length > 0 && missing.length === 0, missing.join());
  if (page) {
    pairs.push(attrs(head, /(<link rel="alternate" hreflang="[^"]+" href="[^"]+">)/g).join());
    check(`${name}: one h1, and it names itself among the language versions`, attrs(html, /(<h1>)/g).length === 1 && pairs.at(-1).includes(`href="${BASE}${page}"`));
  }
}
check('no two pages have the same title or description', seen.title.size === PAGES.length && seen.description.size === PAGES.length);
check('the description pages name the same language versions', pairs[0] === pairs[1] && pairs[0].includes('x-default'));

const index = fs.readFileSync(fileOf(''), 'utf8');
// a search engine runs the page: the title that app.js sets must be the one of the file
check('app.js sets the title that index.html has', [STRINGS.en.app_title, STRINGS.pl.app_title].every((s) => index.includes(`<title>${s}</title>`)));
const data = JSON.parse(attrs(index, /<script type="application\/ld\+json">([\s\S]*?)<\/script>/g)[0]);
check('the structured data is a WebApplication at the address of the page', data['@type'] === 'WebApplication' && data.url === BASE);

const locs = attrs(fs.readFileSync(path.join(web, 'sitemap.xml'), 'utf8'), /<loc>([^<]+)<\/loc>/g);
check('the site map lists exactly the pages', locs.join() === PAGES.map((p) => BASE + p).join(), locs.join());

console.log(failures === 0 ? 'ALL PASS' : `${failures} FAILED`);
process.exit(failures === 0 ? 0 : 1);
