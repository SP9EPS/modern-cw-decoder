"""Tests of the translation sources: the generated files are what the sources give, every language has every key, and every
character of the CJK texts is in the font subsets. usage: pytest tools/i18n"""
import json
import subprocess
import sys
from pathlib import Path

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
    r = run('subset-fonts.py', '--check')
    assert r.returncode == 0, r.stdout + r.stderr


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
# `tut_marks_orange`, T67.30). Every other text is one text in both: a new split key must be added here on purpose (L5-8). T39.56 left six exceptions.
SPLIT_OK = {
    'compact_tip', 'cq_here_sdr', 'drop_hint', 'second_opinion_hint', 'tnc_connect', 'tnc_help', 'tut_marks_orange', 'tut_where', 'ws_tip',
}


def test_only_the_texts_that_differ_between_the_editions_are_split_and_the_rtty_tab_is_not():
    split = {k.split(':', 1)[1] for k in extract.table() if k.startswith(('app:', 'web:'))}
    assert split == SPLIT_OK, (sorted(split - SPLIT_OK), sorted(SPLIT_OK - split))
    # the Decoder tab of RTTY and the Audio tab say the same words in both editions (L5-8)
    assert not [k for k in split if k.startswith('rtty_')], sorted(split)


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
