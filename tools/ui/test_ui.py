"""Tests of the bar's data file: the generated files are what it gives, and the media queries of the page's style sheet that are
width thresholds of the bar use the numbers of the file. usage: pytest tools/ui"""
import json
import re
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent
DATA = json.loads((HERE / 'bar.json').read_text(encoding="utf-8"))
CSS = (ROOT / 'web/style.css').read_text(encoding="utf-8")


def px(name):
    return DATA['thresholds'][name]['px']


def test_the_generated_files_are_up_to_date():
    r = subprocess.run([sys.executable, str(HERE / 'gen.py'), '--check'], capture_output=True, text=True)
    assert r.returncode == 0, r.stdout + r.stderr


def test_every_step_is_known_and_listed_once():
    known = {'file-full', 'file-short', 'file-icon', 'no-meter', 'rec-dot', 'no-tempo'}
    assert sorted(DATA['steps']) == sorted(known)


def test_the_style_sheet_breakpoints_are_the_numbers_of_the_data_file():
    phone = px('phone_below_px') - 1
    level = px('level_text_min_px') - 1
    for rule in ['.signal-readout, .speed-readout', '#open-wav-btn', '#open-wav-sep']:
        m = re.search(r'@media \(max-width: (\d+)px\) \{ ' + re.escape(rule) + r' \{ display: none; \} \}', CSS)
        assert m and int(m.group(1)) == phone, rule
    # the level number has no media query any more: the page sets body.level-narrow from the generated BAR.levelTextMinPx
    assert 'max-width: %dpx) { .level-db' % level not in CSS and 'max-width: %dpx) { #clip-indicator' % level not in CSS
    assert 'body.level-narrow .level-db { display: none; }' in CSS
    assert 'levelTextMinPx' in (ROOT / 'web/bar-plan.js').read_text(encoding="utf-8")
    assert f'@media (min-width: {phone + 1}px) and (max-width: 1099px)' in CSS
