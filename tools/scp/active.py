#!/usr/bin/env python3
"""The callsigns of ordinary traffic with their weights (`databases/active-calls.txt`), from the archive of the Reverse Beacon Network.

    python3 tools/scp/active.py FOLDER_OF_ZIPS MASTER.SCP OUT --first 20261015 --last 20261125 [--jobs 4]

FOLDER_OF_ZIPS holds the daily files of the archive as they come (`20261015.zip`, a CSV in each). Nothing is downloaded. The result does not depend
on the number of jobs.

Which callsigns: those heard by at least SKIMMERS skimmers on one day, on at least DAYS days, that have the form of a callsign and at most the share
SHARE of whose spots another callsign explains. The form may have a stroke: before the callsign a prefix of one to four letters or digits
(DL/SP9XYZ), behind it an ending of one to four (SP9XYZ/P, SP9XYZ/QRP, SP9XYZ/3), or both; three to fourteen characters altogether. A spot is explained when at the same time (5 minutes to either side) and place (0.5 kHz to either
side) three times as many skimmers heard another callsign, one letter off or with this one inside: then this one is that station, misread.
The file holds every one of them, and every callsign of MASTER.SCP, that at least SKIMMERS skimmers heard on any day, the weekend included.

The weight: S of some days is the sum over them of the skimmers that heard the callsign (a day with fewer than SKIMMERS does not count), less the
explained share of its spots of that day. "Lately" are the last LATELY days from Monday to Friday of the archive, "before" the earlier ones from Monday
to Friday. The weight is S(lately) + EARLIER x S(before) x LATELY / (number of days before) + ADD of the mean of S(lately) of the callsigns heard lately
that have no stroke or are in MASTER.SCP (a stroke of another one does not change the weight of any other), because a station that only answers is in
no spot. All weights are multiplied so that this last part is LEAST. Whole numbers, half up.
The line with `*` is the weight of a callsign of MASTER.SCP that is not in the file: 0, nobody heard it, it is not expected.
"""
import argparse
import csv
import io
import re
import sys
import zipfile
from collections import Counter, defaultdict
from datetime import datetime
from decimal import ROUND_HALF_UP, Decimal
from multiprocessing import Pool
from pathlib import Path

SKIMMERS, DAYS, SHARE = 3, 2, 0.2
LATELY, EARLIER, ADD = 30, 0.25, 0.01
# the weight of a callsign that was heard only at weekends
LEAST = 10
# no longer than 14: the program takes no longer callsign, and one bad line makes it refuse the whole file
FORM = re.compile(r"(?=.{3,14}$)(?:[A-Z0-9]{1,4}/)?(?:[A-Z]{1,2}|[0-9][A-Z]{1,2}|[A-Z][0-9])[0-9]{1,4}[A-Z]{1,4}(?:/[A-Z0-9]{1,4})?$")
HEAD = """\
# Callsigns heard on the amateur bands, with weights: a second list beside MASTER.SCP, for ordinary contacts outside contests.
# Made from data of the Reverse Beacon Network (https://www.reversebeacon.net), {days}.
# A line holds a callsign and its weight. The line with * is the weight of a callsign of MASTER.SCP that is not in this file: 0 = nobody heard it, it is not expected.
# Made by tools/scp/active.py, do not edit by hand.
"""
MONTHS = "January February March April May June July August September October November December".split()


def keys(call):
    """Two callsigns one letter off (another letter, one more or one less) share one of these."""
    return {call} | {call[:i] + call[i + 1:] for i in range(len(call))}


def spots_of(path):
    """(callsign, skimmer, place in 0.5 kHz, five minutes) of the CW spots of a day."""
    with zipfile.ZipFile(path) as z:
        for name in z.namelist():
            if not name.endswith(".csv"):
                continue
            rows = csv.reader(io.TextIOWrapper(z.open(name), encoding="utf-8", errors="replace"))
            ix = {h: i for i, h in enumerate(next(rows, []))}
            wanted = ("freq", "dx", "callsign", "date", "tx_mode", "mode")
            if any(x not in ix for x in wanted):
                raise ValueError(f"{path.name}: {name} has not the columns {', '.join(wanted)}")
            f, d, s, t, m, k = (ix[x] for x in wanted)
            for r in rows:
                if len(r) <= max(f, d, s, t, m, k) or r[k] not in ("CQ", "DX") or r[m] != "CW":
                    continue
                try:
                    yield r[d].strip().upper(), r[s].split("-")[0], round(float(r[f]) * 2), (int(r[t][11:13]) * 60 + int(r[t][14:16])) // 5
                except ValueError:
                    continue


def day(path):
    """The name of a day and, for each callsign that enough skimmers heard, (skimmers, spots looked at, spots explained)."""
    cells, who = defaultdict(lambda: defaultdict(set)), defaultdict(set)
    for call, skimmer, place, when in spots_of(path):
        cells[place, when][call].add(skimmer)
        who[call].add(skimmer)
    good = {c for c, s in who.items() if len(s) >= SKIMMERS}
    explained, looked = Counter(), Counter()
    for (place, when), here in cells.items():
        mine = [c for c in here if c in good]
        if not mine:
            continue
        near = defaultdict(set)
        for a in (-1, 0, 1):
            for b in (-1, 0, 1):
                for c, s in cells.get((place + a, when + b), {}).items():
                    near[c] |= s
        strong = {c: len(s) for c, s in near.items() if len(s) >= SKIMMERS}
        for c in mine:
            looked[c] += len(here[c])
            k = None
            for x, n in strong.items():
                if x == c or n < 3 * len(near[c]):
                    continue
                k = k or keys(c)
                if c in x or not k.isdisjoint(keys(x)):
                    explained[c] += len(here[c])
                    break
    return path.stem[:8], {c: (len(who[c]), looked[c], explained[c]) for c in good}


def callsigns(path):
    """The callsigns of a file like MASTER.SCP."""
    lines = (w.strip().upper() for w in path.read_text(encoding="utf-8", errors="replace").splitlines())
    return {w for w in lines if w and w[0] not in "#!"}


def new_ones(days, scp):
    """The callsigns of the days that are not in `scp`, without the misread ones."""
    sums = defaultdict(lambda: [0, 0, 0])
    for heard in days.values():
        for c, (_, looked, explained) in heard.items():
            t = sums[c]
            t[0] += 1
            t[1] += looked
            t[2] += explained
    return {c for c, (n, looked, explained) in sums.items() if n >= DAYS and explained <= SHARE * max(looked, 1) and FORM.match(c) and c not in scp}


def weights(days, names, scp=frozenset()):
    """({callsign: weight}, the part of every weight that is there without any spot) for those of the callsigns `names` that were heard on a day, before the
    scale and the rounding; `scp` = those of MASTER.SCP."""
    working = [d for d in sorted(days) if datetime.strptime(d, "%Y%m%d").weekday() < 5]

    def heard(some):
        n = Counter()
        for name in some:
            for call, (skimmers, looked, explained) in days[name].items():
                if call in names:
                    n[call] += skimmers * (1 - explained / max(1, looked))
        return n

    lately, before = heard(working[-LATELY:]), heard(working[:-LATELY])
    earlier = len(working[:-LATELY])
    # a callsign with a stroke that only the archive has does not move the mean, so no other weight changes by it
    counted = [x for c, x in lately.items() if x > 0 and ("/" not in c or c in scp)]
    if not counted:
        raise ValueError("no callsign was heard from Monday to Friday")
    add = sum(counted) / len(counted) * ADD
    own = {}
    for c in set().union(*days.values()) & names:
        old = EARLIER * before[c] * LATELY / earlier if earlier else 0
        own[c] = lately[c] + old + add
    return own, add


def whole(x):
    """A weight as it stands in the file: from four digits after the point, half up, at least 1."""
    return max(1, int(Decimal(f"{x:.4f}").quantize(Decimal(1), rounding=ROUND_HALF_UP)))


def in_words(first, last):
    """`15 October to 25 November 2026`; the program reads the days from it."""
    a, b = (datetime.strptime(d, "%Y%m%d") for d in (first, last))
    year = "" if a.year == b.year else f" {a.year}"
    return f"{a.day} {MONTHS[a.month - 1]}{year} to {b.day} {MONTHS[b.month - 1]} {b.year}"


def the_list(days, scp, first, last):
    """The text of the file."""
    new = new_ones(days, scp)
    own, add = weights(days, scp | new, scp)
    lines = ["* 0\n"] + [f"{c} {whole(own[c] * LEAST / add)}\n" for c in sorted(own)]
    return HEAD.format(days=in_words(first, last)) + "".join(lines)


def date(text):
    """An argument YYYYMMDD."""
    try:
        return datetime.strptime(text, "%Y%m%d").strftime("%Y%m%d")
    except ValueError:
        raise argparse.ArgumentTypeError(f"{text} is not a day like 20261015") from None


def main(argv=None):
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("zips", type=Path)
    p.add_argument("scp", type=Path)
    p.add_argument("out", type=Path)
    p.add_argument("--first", type=date, required=True)
    p.add_argument("--last", type=date, required=True)
    p.add_argument("--jobs", type=int, default=2)
    a = p.parse_args(argv)
    paths = [x for x in sorted(a.zips.glob("*.zip")) if a.first <= x.name[:8] <= a.last]
    if not paths:
        print(f"no zip files from {a.first} to {a.last} in {a.zips}", file=sys.stderr)
        return 1
    scp = callsigns(a.scp)
    with Pool(max(1, a.jobs), maxtasksperchild=8) as pool:
        days = dict(pool.imap_unordered(day, paths))
    text = the_list(days, scp, a.first, a.last)
    a.out.write_bytes(text.encode("ascii"))
    calls = [line.split()[0] for line in text.splitlines() if line[0] not in "#*"]
    print(f"{len(days)} days, {len(calls)} callsigns, {sum(c not in scp for c in calls)} of them not in {a.scp.name}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
