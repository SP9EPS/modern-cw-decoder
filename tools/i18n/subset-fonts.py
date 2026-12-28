#!/usr/bin/env python3
"""Makes the CJK font subsets of the program and of the page from Noto Sans CJK (SIL OFL 1.1).

Source: the Ubuntu/Debian package `fonts-noto-cjk` (`apt-get install -y fonts-noto-cjk`; file
/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc). Needs fonttools and brotli (`pip install fonttools brotli`).

Each of Japanese, Chinese (simplified) and Korean gets one subset made from the face of its region (the Han shapes differ):
the characters of the texts of that language (tools/i18n/langs/<code>.txt, both editions) plus ASCII, the punctuation of the
language and the three language names (日本語, 中文（简体）, 한국어; each in the face of its own language). Written:

  crates/cw-app/assets/fonts/NotoSansCJK-<code>-subset.otf   the program embeds them (always, they are small)
  web/fonts/NotoSansCJK-<code>.woff2                          the page loads the one of the chosen language
  web/fonts/NotoSansCJK-names.woff2                           the three names only (the list of languages shows them in any language)
  <both folders>/OFL.txt                                      the licence

  subset-fonts.py [--check]   --check fails when a character of the texts is missing in a subset, in the program's .otf, the page's
                              .woff2 of the language or its small file of names (used by the tests)
"""
import io
import sys
from pathlib import Path

try:
    import brotli  # noqa: F401  fontTools needs it for .woff2 and names it only deep inside a read
    from fontTools import subset
    from fontTools.ttLib import TTCollection, TTFont
except ModuleNotFoundError as e:
    sys.exit(f'subset-fonts.py needs the Python module {e.name}: pip install fonttools brotli')

ROOT = Path(__file__).resolve().parents[2]
SRC = Path('/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc')
DOC = Path('/usr/share/doc/fonts-noto-cjk/copyright')
FACE = {'ja': 0, 'ko': 1, 'zh': 2}  # the index of the JP, KR and SC face in the collection
NAME = {'ja': '日本語', 'zh': '中文（简体）', 'ko': '한국어'}
APP_DIR = ROOT / 'crates/cw-app/assets/fonts'
WEB_DIR = ROOT / 'web/fonts'
EXTRA = '…–—·×≠±°′″‘’“”"«»‹›„‚'


DEJAVU = set(TTFont(str(ROOT / 'crates/cw-app/assets/fonts/DejaVuSans.ttf')).getBestCmap())


def text_chars(code):
    """The characters of the texts of a language (the part after ` | ` of every line of its source), the names and ASCII."""
    chars = set()
    for line in (ROOT / f'tools/i18n/langs/{code}.txt').read_text(encoding="utf-8").splitlines():
        if ' | ' in line:
            chars.update(line.partition(' | ')[2])
    chars.update(NAME[code])
    chars.update(chr(c) for c in range(0x20, 0x7F))
    chars.update(EXTRA)
    chars.discard('\n')
    return sorted(chars)


def make(code, chars, flavor=None):
    font = TTCollection(str(SRC)).fonts[FACE[code]]
    options = subset.Options()
    options.layout_features = ['kern', 'palt']
    options.name_IDs = [0, 1, 2, 3, 4, 5, 6, 13, 14]
    options.notdef_outline = True
    options.hinting = False
    options.desubroutinize = True
    options.flavor = flavor
    sub = subset.Subsetter(options)
    sub.populate(text=''.join(chars))
    sub.subset(font)
    buf = io.BytesIO()
    font.flavor = flavor
    font.save(buf)
    return buf.getvalue()


def licence():
    head = TTCollection(str(SRC)).fonts[0]['name'].getDebugName(0) or ''
    lines = DOC.read_text(encoding="utf-8").splitlines()
    start = next(i for i, l in enumerate(lines) if 'SIL OPEN FONT LICENSE Version 1.1' in l) - 1
    body = [(l[1:] if l.startswith(' ') else l) for l in lines[start:]]
    body = ['' if l == '.' else l for l in body]
    return (f'{head}\n\nNoto Sans CJK, subset for Modern CW Decoder (the glyphs of the texts of the interface only).\n'
            'Source: https://github.com/notofonts/noto-cjk (package fonts-noto-cjk).\n\n' + '\n'.join(body) + '\n')


def glyphs_of(data):
    return set(TTFont(io.BytesIO(data)).getBestCmap())


def main():
    check = '--check' in sys.argv
    bad = 0
    APP_DIR.mkdir(parents=True, exist_ok=True)
    WEB_DIR.mkdir(parents=True, exist_ok=True)
    for code in ('ja', 'zh', 'ko'):
        chars = text_chars(code)
        if check:
            # the shipped subset must hold every character of the texts (the source font is not needed for that)
            path = APP_DIR / f'NotoSansCJK-{code}-subset.otf'
            if not path.exists() or not (WEB_DIR / f'NotoSansCJK-{code}.woff2').exists():
                print('MISSING FILE for', code)
                bad += 1
                continue
            otf = path.read_bytes()
            woff2 = None
            # the page's files too (L5-10): the font of the language holds every character of its texts, and the
            # small file of the names holds the name of the language
            for web_path, need in ((WEB_DIR / f'NotoSansCJK-{code}.woff2', chars), (WEB_DIR / f'NotoSansCJK-names-{code}.woff2', sorted(set(NAME[code])))):
                if not web_path.exists():
                    print('MISSING FILE', web_path.name)
                    bad += 1
                    continue
                web_have = glyphs_of(web_path.read_bytes())
                web_missing = [c for c in need if ord(c) not in web_have and c != ' ' and ord(c) not in DEJAVU]
                if web_missing:
                    print(f'MISSING in {web_path.name}:', ''.join(web_missing))
                    bad += 1
        else:
            otf = make(code, chars)
            woff2 = make(code, chars, 'woff2')
        have = glyphs_of(otf)
        # a symbol that the fallback font DejaVu Sans of the program has (⚑ ✓) is not drawn from this one
        missing = [c for c in chars if ord(c) not in have and c not in ' ' and ord(c) not in DEJAVU]
        if missing:
            print(f'MISSING in {code}:', ''.join(missing))
            bad += 1
        targets = {APP_DIR / f'NotoSansCJK-{code}-subset.otf': otf, WEB_DIR / f'NotoSansCJK-{code}.woff2': woff2}
        for path, data in targets.items():
            if not check:
                path.write_bytes(data)
                print(f'{path.relative_to(ROOT)}: {len(data)} bytes, {len(chars)} characters')
    if not check:
        names = {}
        for code in ('ja', 'zh', 'ko'):
            (WEB_DIR / f'NotoSansCJK-names-{code}.woff2').write_bytes(make(code, sorted(set(NAME[code])), 'woff2'))
            print(f'web/fonts/NotoSansCJK-names-{code}.woff2:', (WEB_DIR / f'NotoSansCJK-names-{code}.woff2').stat().st_size, 'bytes')
        for d in (APP_DIR, WEB_DIR):
            (d / 'OFL.txt').write_text(licence(), encoding='utf-8', newline='\n')
    sys.exit(1 if bad else 0)


if __name__ == '__main__':
    main()
