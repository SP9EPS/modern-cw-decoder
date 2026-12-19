#!/usr/bin/env python3
"""Lists the strings of the two editions (the program's crates/cw-app/src/strings/{en,pl}.rs and the page's web/strings.js)
as one table, the source of the translations: `tools/i18n/langs/<code>.json`.

A key that has the same English text in both editions is shared (`key`); a key whose text differs gets `app:key` and `web:key`;
a key that exists in one edition only keeps its name. The program's `note_labels` array is `note_0` .. `note_8` (the page's names).

usage: extract.py [--json]    (prints `key<TAB>edition<TAB>en` or the table as JSON for the generator)
"""
import json
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
RS = ROOT / 'crates/cw-app/src/strings'


def rust_table(path):
    text = path.read_text(encoding="utf-8")
    out = {}
    for m in re.finditer(r'^    (\w+): ("(?:[^"\\]|\\.)*"),$', text, re.M):
        out[m.group(1)] = json.loads(m.group(2))
    arr = re.search(r'note_labels: \[(.*?)\],', text, re.S)
    if arr:
        for i, m in enumerate(re.finditer(r'"((?:[^"\\]|\\.)*)"', arr.group(1))):
            out[f'note_{i}'] = json.loads('"' + m.group(1) + '"')
    return out


def js_unescape(s):
    """The text of a JS string literal: `\\n`, `\\t`, `\\xHH`, `\\uHHHH`, `\\u{H..}` and `\\<any>`."""
    def one(m):
        e = m.group(1)
        if e[0] in 'xu' and len(e) > 1:
            return chr(int(e[1:].strip('{}'), 16))
        return {'n': '\n', 't': '\t', 'r': '\r', 'b': '\b', 'f': '\f'}.get(e, e)

    return re.sub(r"\\(u\{[0-9a-fA-F]+\}|u[0-9a-fA-F]{4}|x[0-9a-fA-F]{2}|.)", one, s)


def js_tables():
    text = (ROOT / 'web/strings.js').read_text(encoding="utf-8")
    i = text.index('\n  en: {')
    out = []
    for part in (text[:i], text[i:]):
        d = {}
        for m in re.finditer(r"^    (\w+): '((?:[^'\\]|\\.)*)',$", part, re.M):
            d[m.group(1)] = js_unescape(m.group(2))
        out.append(d)
    return out  # pl, en


def table():
    """{key: {'en': text, 'pl': text, 'editions': ['app', 'web']}} with `app:`/`web:` keys where the English differs."""
    app_en, app_pl = rust_table(RS / 'en.rs'), rust_table(RS / 'pl.rs')
    web_pl, web_en = js_tables()
    keys = list(dict.fromkeys(list(app_en) + list(web_en)))
    rows = {}
    for k in keys:
        a, w = k in app_en, k in web_en
        if a and w and app_en[k] != web_en[k]:
            rows[f'app:{k}'] = {'en': app_en[k], 'pl': app_pl[k], 'editions': ['app']}
            rows[f'web:{k}'] = {'en': web_en[k], 'pl': web_pl[k], 'editions': ['web']}
        elif a and w:
            rows[k] = {'en': app_en[k], 'pl': app_pl[k], 'editions': ['app', 'web']}
        elif a:
            rows[k] = {'en': app_en[k], 'pl': app_pl[k], 'editions': ['app']}
        else:
            rows[k] = {'en': web_en[k], 'pl': web_pl[k], 'editions': ['web']}
    return rows


if __name__ == '__main__':
    rows = table()
    if '--json' in sys.argv:
        json.dump(rows, sys.stdout, ensure_ascii=False, indent=1)
    else:
        for k, v in rows.items():
            print(f"{k}\t{'+'.join(v['editions'])}\t{v['en']}")
