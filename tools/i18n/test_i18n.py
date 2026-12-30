"""Tests of the translation sources: the generated files are what the sources give, every language has every key, and every
character of the CJK texts is in the font subsets. usage: pytest tools/i18n"""
import json
import re
import subprocess
import sys
from pathlib import Path

import pytest

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import extract  # noqa: E402
import gen  # noqa: E402


def run(*args):
    return subprocess.run([sys.executable, str(HERE / args[0]), *args[1:]], capture_output=True, text=True)


def test_every_language_has_every_key_with_the_placeholders_of_the_english_text():
    rows = extract.table()
    for code in gen.LANGS:
        _, errors = gen.load(code, rows)
        assert errors == [], errors


def test_the_generated_files_are_up_to_date():
    r = run('gen.py', '--check')
    assert r.returncode == 0, r.stdout + r.stderr


def test_the_font_subsets_hold_every_character_of_the_texts():
    for module in ('fontTools', 'brotli'):
        pytest.importorskip(module, reason=f'the fonts were NOT checked: no Python module {module} here: pip install fonttools brotli')
    r = run('subset-fonts.py', '--check')
    assert r.returncode == 0, r.stdout + r.stderr


@pytest.mark.parametrize('module', ['fontTools', 'brotli'])
def test_a_missing_module_gives_one_sentence_with_the_command(module):
    # `None` in sys.modules is how Python marks a module that cannot be imported
    code = f"import runpy, sys; sys.modules['{module}'] = None; sys.argv = ['subset-fonts.py', '--check']; " \
           f"runpy.run_path({str(HERE / 'subset-fonts.py')!r}, run_name='__main__')"
    if module == 'fontTools':
        code = "import sys; sys.modules['brotli'] = sys; " + code   # so that the sentence names the module of this case, installed or not
    r = subprocess.run([sys.executable, '-c', code], capture_output=True, text=True)
    assert r.returncode == 1
    assert r.stderr == f'subset-fonts.py needs the Python module {module}: pip install fonttools brotli\n'


def test_the_identical_list_names_only_keys_that_exist():
    rows = {k.split(':', 1)[-1] for k in extract.table()}
    listed = json.loads((HERE / 'identical.json').read_text(encoding="utf-8"))
    for lang, keys in listed.items():
        for k in keys:
            assert k in rows, (lang, k)


def test_the_cjk_fonts_and_their_licence_are_small_and_present():
    root = HERE.parents[1]
    total = 0
    for d in (root / 'crates/cw-app/assets/fonts', root / 'web/fonts'):
        assert (d / 'OFL.txt').read_text(encoding="utf-8").count('SIL OPEN FONT LICENSE') >= 1
        for f in d.glob('NotoSansCJK*'):
            total += f.stat().st_size
    assert 0 < total < 1_000_000, total


# The texts that really differ between the editions (the program says "window", the page "page"; the page has no TNC port of the
# system and no SDR: `cq_here_sdr`, FUNC4.3, docs/web.md; on a phone the page shows the first reading on a tap: `second_opinion_hint`,
# `tut_marks_orange`, T67.30, `tut_marks_noise`, T67.33a; the page has no Band mode: `sc_wf_back`, FUNC8.4). Every other text is one text in both: a new split key must be added here on purpose (L5-8). T39.56 left six exceptions.
SPLIT_OK = {
    'compact_tip', 'cq_here_sdr', 'drop_hint', 'sc_wf_back', 'second_opinion_hint', 'tnc_connect', 'tnc_help', 'tut_marks_noise', 'tut_marks_orange', 'tut_where', 'ws_tip',
}


def test_only_the_texts_that_differ_between_the_editions_are_split_and_the_rtty_tab_is_not():
    split = {k.split(':', 1)[1] for k in extract.table() if k.startswith(('app:', 'web:'))}
    assert split == SPLIT_OK, (sorted(split - SPLIT_OK), sorted(SPLIT_OK - split))
    # the Decoder tab of RTTY and the Audio tab say the same words in both editions (L5-8)
    assert not [k for k in split if k.startswith('rtty_')], sorted(split)


def test_the_tutorial_of_the_page_says_the_tap_in_both_sentences_about_the_first_reading():
    # a phone has no hover (T67.33a): what the page adds to the text of the program is the tap, and only the page says it
    for key in ('tut_marks_orange', 'tut_marks_noise'):
        app, web = (extract.table()[f'{ed}:{key}'] for ed in ('app', 'web'))
        assert 'tap' not in app['en'] and 'or tap it' in web['en'], key
        assert 'dotknij' not in app['pl'] and 'albo dotknij' in web['pl'], key
        for code in gen.LANGS:
            out, errors = gen.load(code, extract.table())
            assert not errors, errors
            assert len(out[f'web:{key}']) > len(out[f'app:{key}']), (code, key)


def test_korean_has_one_kind_of_quotation_marks():
    # “ ” as around received text (`quoted`), T67.33a; before it the file mixed them with ' ', ‘ ’, straight " " and Japanese 「 」
    for line in (gen.HERE / 'langs' / 'ko.txt').read_text(encoding='utf-8').splitlines():
        key, _, text = line.partition(' | ')
        assert not set(text) & set('\'"‘’「」『』„'), line
        inside = [c for c in text if c in '“”']
        assert inside == ['“', '”'] * (len(inside) // 2), (key, inside)


def test_the_generator_writes_rust_literals_that_rust_reads():
    # control characters are \u{..}, not the JSON forms \u0007 and \f
    assert gen.rust_str('a\x07b\fc"d\\e\n') == '"a\\u{7}b\\u{c}c\\"d\\\\e\\n"'
    assert gen.rust_str('Müller 日本語') == '"Müller 日本語"'


def test_the_js_extractor_reads_the_escapes_of_a_string_literal():
    assert extract.js_unescape(r"a\nb\u00e9\x41\'c\\d\u{1F600}") == "a\nbéA'c\\d\U0001F600"


def test_both_portuguese_have_their_own_source_and_names():
    assert 'pt-BR' in gen.LANGS and 'pt' in gen.LANGS
    assert gen.NAMES['pt-BR'] == 'Português (Brasil)' and gen.NAMES['pt'] == 'Português (Portugal)'
    br = (HERE / 'langs' / 'pt-BR.txt').read_text(encoding="utf-8")
    pt = (HERE / 'langs' / 'pt.txt').read_text(encoding="utf-8")
    # the Brazilian spelling and words, not the European ones
    assert 'arquivo' in br and 'ficheiro' not in br
    assert 'ficheiro' in pt
    assert 'Ouvindo' in br and 'A ouvir' in pt


def test_the_rule_of_a_contest_has_a_text_for_each_kind_in_every_language():
    rows = extract.table()
    for kind in ('assisted', 'multi_forbidden', 'allowed_all', 'allowed_no_classic'):
        assert f'rule_{kind}' in rows
        for code in gen.LANGS:
            texts, errors = gen.load(code, rows)
            # the sentence does not name the contest (the name stands in the list it was chosen from; L6-U3)
            assert errors == [] and '{}' not in texts[f'rule_{kind}'] and texts[f'rule_{kind}'].strip(), (code, kind)


def test_polish_is_one_text_in_both_editions_where_the_english_is_one_text():
    # L8-C6: `table()` takes the program's Polish for a shared key, so a second wording on the page went unseen; the other
    # languages come from one source and cannot differ
    app_en, app_pl = extract.rust_table(extract.RS / 'en.rs'), extract.rust_table(extract.RS / 'pl.rs')
    web_pl, web_en = extract.js_tables()
    differ = [k for k in app_en if k in web_en and app_en[k] == web_en[k] and app_pl[k] != web_pl[k]]
    assert differ == [], [(k, app_pl[k], web_pl[k]) for k in differ]


def test_the_hint_beside_the_card_does_not_say_where_to_enter_the_callsign():
    # L8-b12, L8-e12: the program opens the field in the bar and the page opens Settings, so the text names neither
    app_en = extract.rust_table(extract.RS / 'en.rs')
    web_pl, web_en = extract.js_tables()
    assert app_en['card_exchange_call_hint'] == web_en['card_exchange_call_hint'] == 'Enter your callsign'
    assert web_pl['card_exchange_call_hint'] == extract.rust_table(extract.RS / 'pl.rs')['card_exchange_call_hint']
    assert 'Ustawieniach' not in web_pl['card_exchange_call_hint']
    for code in gen.LANGS:
        src = (HERE / 'langs' / f'{code}.txt').read_text(encoding="utf-8")
        assert any(x.startswith('card_exchange_call_hint | ') for x in src.splitlines()), code


def test_the_switch_of_the_cards_per_channel_uses_the_word_of_the_bar_for_the_many_mode():
    # RU5-15, RU6-9: the label says "(<the bar's word>)" in all 16 languages, in the program and on the page
    for code in gen.LANGS:
        src = {}
        for line in (HERE / 'langs' / f'{code}.txt').read_text(encoding="utf-8").splitlines():
            k, _, v = line.partition(' | ')
            src[k] = v
        assert src['bar_many'] in src['per_channel_cards'], (code, src['bar_many'], src['per_channel_cards'])
    for path in (extract.RS / 'en.rs', extract.RS / 'pl.rs'):
        t = extract.rust_table(path)
        assert t['mode_multi'] in t['per_channel_cards'], (path.name, t['mode_multi'], t['per_channel_cards'])
    web_pl, web_en = extract.js_tables()
    for t in (web_pl, web_en):
        assert t['bar_many'] in t['per_channel_cards'], (t['bar_many'], t['per_channel_cards'])


def test_the_unit_of_the_afc_range_is_not_in_its_name():
    # both editions write "± ... Hz" beside the name themselves: with the unit in the text it stood on the screen twice (T67.42)
    assert '</span> (± Hz)</label>' in (gen.ROOT / 'web/index.html').read_text(encoding='utf-8')
    row = extract.table()['capture_range']
    texts = {'en': row['en'], 'pl': row['pl']}
    for code in gen.LANGS:
        texts[code] = gen.load(code, extract.table())[0]['capture_range']
    assert [code for code, text in texts.items() if 'Hz' in text] == []


def page_texts(key, rows):
    """{language: the page's text of a key} in all 16 languages"""
    return {'en': rows[key]['en'], 'pl': rows[key]['pl'], **{code: gen.load(code, rows)[0][key] for code in gen.LANGS}}


# how each language says "not", "no", "none" in the sentences below
NOT = {
    'en': r'\b(not|no|none)\b', 'pl': r'\bnie\b', 'de': r'\b(nicht|keinen?)\b', 'es': r'\bno\b', 'fr': r"\b(pas|aucun)\b", 'it': r'\bnon\b',
    'pt-BR': r'\bnão\b', 'pt': r'\bnão\b', 'ru': r'\b(не|нет)\b', 'uk': r'\b(не|немає)\b', 'cs': r'\b(ne|nemá|nemají)\b', 'nl': r'\b(niet|geen)\b',
    'sv': r'\b(inte|inget|ingen)\b', 'ja': r'(ません|ない)', 'zh': r'(没有|不)', 'ko': r'(없|않)',
}


def promises_the_sdr(code, text):
    """The clauses of a text that name the SDR without a "not"."""
    return [c for c in re.split(r'[.;。；]|で、|며,? ', text) if 'SDR' in c and not re.search(NOT[code], c, re.I)]


def test_the_page_does_not_promise_the_sound_of_a_file_or_an_sdr():
    # the page monitors only a sound card, the program also an SDR in Receiver mode (T67.42): each has its own text
    rows = extract.table()
    for app, page in (('learn_monitor_tip', 'learn_monitor_page_tip'), ('tut_learn_text', 'tut_learn_page_text'), ('mg_no_monitor', 'mg_no_monitor_page')):
        assert rows[app]['editions'] == ['app'] and rows[page]['editions'] == ['web'], page
    # the words themselves: a page text about the live sound that names the SDR says that it has none, in every language
    about = [k for k, r in rows.items() if 'web' in r['editions'] and 'SDR' in r['en']
             and re.search(r'sound card|listening sound|live sound|plays? the received', r['en'], re.I)]
    assert {'learn_monitor_page_tip', 'tut_learn_page_text', 'mg_no_monitor_page'} <= set(about)
    for key in about:
        for code, text in page_texts(key, rows).items():
            assert 'SDR' in text and promises_the_sdr(code, text) == [], (key, code, text)
    # the check itself: the program's texts, which do promise it, do not pass
    for key in ('learn_monitor_tip', 'tut_learn_text', 'mg_no_monitor'):
        for code, text in page_texts(key, rows).items():
            assert promises_the_sdr(code, text), (key, code, text)


def test_the_page_does_not_promise_an_archive_on_the_disk():
    # the program can keep the sound of a session by itself, the page saves only what the button records (T67.42)
    rows = extract.table()
    assert rows['record_tip']['editions'] == ['app'] and rows['record_page_tip']['editions'] == ['web']
    # the words themselves: the page's text is one sentence, about the button; the program's second one, about the archive, is not there
    for code, text in page_texts('record_page_tip', rows).items():
        assert len([c for c in re.split(r'[.。]', text) if c.strip()]) == 1 and 'WAV' in text, (code, text)
    for code, text in page_texts('record_tip', rows).items():
        assert len([c for c in re.split(r'[.。]', text) if c.strip()]) == 2, (code, text)
    page = [k for k, r in rows.items() if 'web' in r['editions'] and re.search(r'session archive|archive of the session|archiw\w* sesji', r['en'] + r['pl'], re.I)]
    assert page == [], page


@pytest.mark.parametrize('code', ['ru', 'uk'])
def test_the_units_of_the_readouts_stay_latin_in_russian_and_ukrainian(code):
    """B16 (T67.46c), rule 3 of docs/i18n-glossary.md: the readouts of both editions write `600 Hz` in every language, so the texts do not
    write Hz, kHz, dB, Bd and MB in Cyrillic beside them (the seconds and minutes of a sentence keep the abbreviation of the language)."""
    rows = [r.split(' | ', 1) for r in (HERE / 'langs' / f'{code}.txt').read_text(encoding='utf-8').splitlines() if ' | ' in r and not r.startswith('#')]
    letter = '[А-Яа-яЁёІіЇїЄєҐґ]'
    cyrillic = [k for k, text in rows if re.search(rf'(?<!{letter})([кМГ]?Гц|дБ|[кМГ]?Б|Бд)(?!{letter})', text)]
    assert rows and cyrillic == []


def test_the_word_for_the_own_transmission_looks_like_no_callsign():
    """B6 (T67.46c): the column of the sender has callsigns, so the word for the own transmission is a word (`JA` was the prefix of Japan)."""
    words = {p.stem: next(r.split(' | ', 1)[1] for r in p.read_text(encoding='utf-8').splitlines() if r.startswith('sender_me | ')) for p in (HERE / 'langs').glob('*.txt')}
    assert len(words) >= 14
    assert [c for c, w in words.items() if w.isascii() and w == w.upper()] == []
