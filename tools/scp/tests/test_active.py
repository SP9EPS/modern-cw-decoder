"""Tests of tools/scp/active.py on a small invented archive."""
import datetime
import zipfile

import pytest

import active

HEADER = "callsign,de_pfx,de_cont,freq,band,dx,dx_pfx,dx_cont,mode,db,date,speed,tx_mode"


def spot(skimmer, freq, call, clock, mode="CQ", tx="CW"):
    return f"{skimmer},,,{freq},20m,{call},,,{mode},10,2026-05-01 {clock}:00,25,{tx}"


def archive(folder, days):
    folder.mkdir()
    for name, rows in days.items():
        with zipfile.ZipFile(folder / f"{name}.zip", "w") as z:
            z.writestr(f"{name}.csv", "\n".join([HEADER, *rows]) + "\n")
    return folder


def heard(call, n, freq=14020.0, clock="10:00"):
    return [spot(f"S{i}AA-{i}", freq, call, clock) for i in range(n)]


@pytest.fixture
def small(tmp_path):
    # 7 and 8 May 2026 are Thursday and Friday, 9 May is a Saturday
    thursday = heard("K1ABC", 9) + heard("K1ABD", 3) + heard("SP9XYZ", 4, 14030) + heard("W1AW", 5, 14040) + heard("DL1ONE", 6, 14050)
    friday = heard("K1ABC", 9) + heard("K1ABD", 3) + heard("SP9XYZ", 4, 14030) + heard("N0TWO", 2, 14060) + heard("TEST", 5, 14070)
    saturday = heard("SP9XYZ", 7, 14030) + heard("G4SAT", 5, 14080) + heard("TEST", 5, 14070) + heard("DL1ONE", 6, 14050)[:2]
    sunday = heard("G4SAT", 5, 14080)
    other = heard("F5OLD", 9)
    days = {"20260506": other, "20260507": thursday, "20260508": friday, "20260509": saturday, "20260510": sunday}
    scp = tmp_path / "MASTER.SCP"
    scp.write_text("!!Order,1,1\n# c\nw1aw\nZZ1Z\nK1ABC\n")
    return archive(tmp_path / "zips", days), scp, tmp_path / "out.txt"


def make(small, *more):
    zips, scp, out = small
    code = active.main([str(zips), str(scp), str(out), "--first", "20260507", "--last", "20260510", *more])
    return code, out.read_bytes() if out.exists() else b""


def test_the_file_has_the_right_callsigns_and_weights(small, capsys):
    code, data = make(small)
    assert code == 0
    lines = data.decode("ascii").splitlines()
    assert [x[0] for x in lines[:4]] == ["#"] * 4 and "7 May to 10 May 2026." in lines[1]
    # skimmers of Thursday and Friday: K1ABC 18, SP9XYZ 8, W1AW 5, together 31; the mean 31 / 3, a hundredth of it is the last part and is 10 in the file
    # K1ABD is K1ABC misread; DL1ONE was heard on one day; N0TWO by two skimmers; TEST is no callsign; ZZ1Z has no spots
    # G4SAT was heard at the weekend only: it has the least weight
    k, s, w = (round(x * 1000 / (31 / 3)) + 10 for x in (18, 8, 5))
    assert lines[4:] == ["* 0", "G4SAT 10", f"K1ABC {k}", f"SP9XYZ {s}", f"W1AW {w}"]
    assert "4 days, 4 callsigns, 2 of them not in MASTER.SCP" in capsys.readouterr().out


def test_the_number_of_jobs_does_not_matter(small):
    assert make(small)[1] == make(small, "--jobs", "4")[1]


def test_an_explained_spot_takes_its_share_of_the_weight(tmp_path):
    # half of the spots of K1ABD stand beside K1ABC, the others alone
    rows = heard("K1ABC", 9) + heard("K1ABD", 3) + heard("K1ABD", 3, 14100)
    zips = archive(tmp_path / "zips", {"20260507": rows})
    name, calls = active.day(zips / "20260507.zip")
    assert (name, calls["K1ABD"], calls["K1ABC"]) == ("20260507", (3, 6, 3), (9, 9, 0))
    own, rest = active.weights({name: calls}, {"K1ABC", "K1ABD"})
    assert own["K1ABD"] == pytest.approx(1.5 + rest) and rest == pytest.approx(0.01 * (9 + 1.5) / 2)
    assert active.new_ones({"20260507": calls, "20260508": calls}, set()) == {"K1ABC"}


def test_only_cw_spots_of_stations_count_and_a_damaged_row_is_left_out(tmp_path):
    rows = [spot("A1A", 14020, "K1ABC", "10:00"), spot("B1B", 14020, "K1ABC", "10:00", mode="BEACON"), spot("C1C", 14020, "K1ABC", "10:00", tx="RTTY"), "x,y",
            spot("D1D", "much", "K1ABC", "10:00")]
    zips = archive(tmp_path / "zips", {"20260507": rows})
    assert list(active.spots_of(zips / "20260507.zip")) == [("K1ABC", "A1A", 28040, 120)]


def test_other_columns_are_an_error(tmp_path):
    with zipfile.ZipFile(tmp_path / "20260507.zip", "w") as z:
        z.writestr("20260507.csv", "a,b\n1,2\n")
    with pytest.raises(ValueError, match="columns"):
        list(active.spots_of(tmp_path / "20260507.zip"))


def test_rounding_and_the_days_in_words():
    assert [active.whole(x) for x in (0.2, 1.4999, 1.49996, 2.5, 3.5)] == [1, 1, 2, 3, 4]
    assert active.in_words("20261015", "20261125") == "15 October to 25 November 2026"
    assert active.in_words("20261220", "20270105") == "20 December 2026 to 5 January 2027"
    assert active.keys("AB") == {"AB", "B", "A"}


def test_no_days_and_a_wrong_day(small, capsys):
    zips, scp, out = small
    assert active.main([str(zips), str(scp), str(out), "--first", "20270101", "--last", "20270102"]) == 1
    assert "no zip files" in capsys.readouterr().err and not out.exists()
    with pytest.raises(SystemExit):
        active.main([str(zips), str(scp), str(out), "--first", "15 October", "--last", "20270102"])


def test_a_form_may_have_a_stroke():
    taken = ["SP9XYZ", "SP9XYZ/P", "SP9XYZ/QRP", "SP9XYZ/3", "DL/SP9XYZ", "F/SP9XYZ", "4X4/SP9XYZ", "9A/SP9XYZ", "DL/SP9XYZ/P", "DL12/SP9XYZ/MM", "K1A/P"]
    assert [c for c in taken if not active.FORM.match(c)] == []
    refused = ["/SP9XYZ", "SP9XYZ/", "SP9XYZ//P", "DL//SP9XYZ", "SP9XYZ/PPPPP", "DLABC/SP9XYZ", "SP9XYZ/P/M", "DL/F/SP9XYZ", "DL/P", "SP9/P", "DL12/SP9XYZ/QRP",
               "OE1234/SP9XYZ", "SP9XYZ-P"]
    assert [c for c in refused if active.FORM.match(c)] == []
    assert len("DL12/SP9XYZ/MM") == 14 and len("DL12/SP9XYZ/QRP") == 15


def test_callsigns_with_a_stroke_change_nothing_else(tmp_path):
    days = {"20260507": heard("K1ABC", 9) + heard("SP9XYZ", 4, 14030) + heard("W1AW/4", 3, 14040),
            "20260508": heard("K1ABC", 9) + heard("SP9XYZ", 4, 14030)}
    strokes = {"20260507": heard("SP9XYZ/P", 20, 14090) + heard("DL/SP9XYZ", 8, 14100), "20260508": heard("SP9XYZ/P", 20, 14090) + heard("DL/SP9XYZ", 8, 14100)}
    scp = tmp_path / "MASTER.SCP"
    scp.write_text("K1ABC\nW1AW/4\n")
    lines = []
    for name, extra in (("without", {}), ("with", strokes)):
        zips = archive(tmp_path / name, {d: rows + extra.get(d, []) for d, rows in days.items()})
        out = tmp_path / f"{name}.txt"
        assert active.main([str(zips), str(scp), str(out), "--first", "20260507", "--last", "20260508"]) == 0
        lines.append(out.read_text().splitlines())
    without, with_strokes = lines
    new = [x for x in with_strokes if "/" in x and not x.startswith(("#", "W1AW"))]
    assert [x.split()[0] for x in new] == ["DL/SP9XYZ", "SP9XYZ/P"]
    assert [x for x in with_strokes if x not in new] == without
    # the callsign of MASTER.SCP with a stroke counts in the mean as before: (18 + 8 + 3) / 3, a hundredth of it 0.097, so 3 is 3000 / 29 x 3 + 10
    assert "* 0" in without and "W1AW/4 320" in without


def year(working):
    """`working` days from Monday to Friday from 5 January 2026 on, and the Saturdays between them."""
    out, day = [], datetime.date(2026, 1, 5)
    while sum(d.weekday() < 5 for d in out) < working:
        if day.weekday() < 6:
            out.append(day)
        day += datetime.timedelta(1)
    return [d.strftime("%Y%m%d") for d in out]


def test_the_days_before_the_last_thirty_count_for_a_quarter_per_thirty():
    names = year(40)
    working = [d for d in names if datetime.datetime.strptime(d, "%Y%m%d").weekday() < 5]
    saturday = next(d for d in names if d not in working)
    days = {d: {} for d in names}
    for d in working[-30:]:
        days[d]["K1ABC"] = (6, 6, 0)
    for d in working[:10]:
        days[d]["SP9OLD"] = (8, 8, 0)
        days[d]["K1ABC"] = (4, 4, 0)
    days[saturday]["G4SAT"] = (50, 50, 0)
    days[working[-1]]["DL/SP9XYZ"] = (9, 9, 0)
    own, add = active.weights(days, {"K1ABC", "SP9OLD", "G4SAT", "DL/SP9XYZ", "ZZ1Z"}, {"K1ABC"})
    # the mean is that of the last thirty days, of K1ABC alone: the stroke that MASTER.SCP does not have and the old one are not in it
    assert add == pytest.approx(0.01 * 180)
    assert own["K1ABC"] == pytest.approx(180 + 0.25 * 40 * 30 / 10 + add)
    assert own["SP9OLD"] == pytest.approx(0.25 * 80 * 30 / 10 + add)
    assert own["G4SAT"] == pytest.approx(add) and own["DL/SP9XYZ"] == pytest.approx(9 + add)
    assert "ZZ1Z" not in own
    text = active.the_list(days, {"K1ABC", "ZZ1Z", "G4SAT"}, names[0], names[-1])
    # 180 / 1.8 = 100 times the least weight; no line for the one that was never heard
    lines = text.splitlines()[4:]
    assert lines[0] == "* 0" and "G4SAT 10" in lines and "K1ABC 1177" in lines
    assert not any(x.startswith("ZZ1Z ") for x in lines)


def test_with_thirty_working_days_there_is_nothing_before():
    names = [d for d in year(30) if datetime.datetime.strptime(d, "%Y%m%d").weekday() < 5]
    days = {d: {"K1ABC": (6, 6, 0)} for d in names}
    own, add = active.weights(days, {"K1ABC"})
    assert own["K1ABC"] == pytest.approx(180 + add)
