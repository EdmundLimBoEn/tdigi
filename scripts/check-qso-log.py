"""Check actual exports offline on Linux. See docs/LOGBOOK.md for the inputs."""

import argparse
import json
import os
from pathlib import Path
import re
import sqlite3
import subprocess
import sys
import tempfile

import adif_io


def check(exe, samples, spec, profile):
    def cli(*args):
        return subprocess.run(
            [exe, "log", *args], cwd=profile, text=True, check=True,
            env={**os.environ, "XDG_DATA_HOME": str(profile), "XDG_CONFIG_HOME": str(profile)},
            stdout=subprocess.PIPE,
        ).stdout

    expected = []
    for name, count in [("wsjtx", 2), ("jtdx", 1), ("log4om", 22)]:
        path = samples / (name + ".adi")
        rows, _ = adif_io.read_from_file(path)
        assert len(rows) == count
        assert cli("import", path, "--check").startswith(f"{count} new (check only)")
        assert len(json.loads(cli("list"))) == len(expected)
        assert cli("import", path).startswith(f"{count} added")
        expected.extend(rows)
    assert "22 duplicates" in cli("import", samples / "log4om-std.adi")
    actual = list(reversed(json.loads(cli("list"))))
    assert len(actual) == len(expected)
    for row, source in zip(actual, expected):
        for key, value in source.items():
            if value:
                assert row["fields"][key].upper() == value.upper(), (key, value)
    assert actual[0]["fields"]["FREQ"] == "432.175814"
    assert actual[2]["fields"]["SUBMODE"] == "FT4"
    assert actual[2]["fields"]["QSO_DATE_OFF"] == "20240301"
    assert actual[3]["fields"]["SUBMODE"] == "USB"
    cli("backup", "snapshot.sqlite3")
    with sqlite3.connect(profile / "snapshot.sqlite3") as backup:
        assert backup.execute("PRAGMA integrity_check").fetchone() == ("ok",)
        assert backup.execute("SELECT count(*) FROM contacts").fetchone() == (25,)
    print("25 external QSOs, 22 duplicate records and live snapshot verified")

    table = spec.split('id="Band_Enumeration"')[1].split("<table", 1)[1].split("</table>")[0]
    bands = re.sub("<[^>]*>", "", "<table" + table).split()[7:]
    assert len(bands) == 99
    with (profile / "edges.adi").open("w") as out:
        for i, (band, low, high) in enumerate(zip(*[iter(bands)] * 3)):
            for endpoint, freq in enumerate((low, high)):
                call = f"K{i}A{endpoint}"
                out.write(f"<CALL:{len(call)}>{call}<MODE:2>CW<QSO_DATE:8>20250101"
                          f"<TIME_ON:4>0300<FREQ:{len(freq)}>{freq}<EOR>\n")
                expected.append({"CALL":call,"FREQ":freq,"BAND":band,"MODE":"CW"})
    assert cli("import", "edges.adi").startswith("66 added")
    print(cli("export", "out.adi").strip())
    output = (profile / "out.adi").read_text(encoding="ascii")
    exported, header = adif_io.read_from_string(output)
    assert header["ADIF_VER"] == "3.1.8"
    assert len(exported) == len(expected)
    for row, source in zip(exported, expected):
        for key, value in source.items():
            if value and key not in {"PROGRAMID", "PROGRAMVERSION"}:
                assert row[key].upper() == value.encode("ascii", "replace").decode().upper(), key
    assert "91 duplicates" in cli("import", "out.adi")
    print("Independent ADIF readback passed for 91 QSOs including all 66 band edges")

    (profile / "settings.yaml").write_text("version: 1\nswl: true\nstation: {call: W1AW, grid: FN31}\n")
    expected_modes = [("FT4","MFSK","FT4"), ("JS8","MFSK","JS8"), ("RTTY","RTTY",None), ("CW","CW",None)]
    for mode, _, _ in expected_modes:
        contact = dict(dxCall="K2ABC", dxGrid="FM19", mode=mode, txFrequencyHz=14081010,
                       timeOn="2024-03-01T07:59:30+08:00", timeOff="2024-03-01T08:00:30+08:00",
                       operatorCall="N1XYZ", comments="TU <EOR>", reportSent="-07",
                       reportReceived="+05", qslSent="R", qslReceived="Y")
        (profile / "qso.json").write_text(json.dumps(contact))
        subprocess.run([exe, "log-qso", "--settings", "settings.yaml", "qso.json"],
                       cwd=profile, check=True, env={**os.environ, "XDG_DATA_HOME": str(profile),
                                                     "XDG_CONFIG_HOME": str(profile)})
    cli("export", "modes.adi")
    modes, _ = adif_io.read_from_file(profile / "modes.adi")
    assert len(modes) == 95
    for row, (_, mode, submode) in zip(modes[-4:], expected_modes):
        wanted = dict(CALL="K2ABC", GRIDSQUARE="FM19", MODE=mode, BAND="20M",
                      FREQ="14.081010", RST_SENT="-07", RST_RCVD="+05", COMMENT="TU <EOR>",
                      QSO_DATE="20240229", TIME_ON="235930", QSO_DATE_OFF="20240301",
                      TIME_OFF="000030", STATION_CALLSIGN="W1AW", MY_GRIDSQUARE="FN31",
                      OPERATOR="N1XYZ", QSL_SENT="R", QSL_RCVD="Y")
        if submode:
            wanted["SUBMODE"] = submode
        assert dict(row) == wanted, (dict(row), wanted)
    print("All fields matched for FT4, JS8, RTTY and CW over UTC midnight")


if __name__ == "__main__":
    if not sys.platform.startswith("linux") or not __debug__:
        sys.exit("Run with Python on Linux and assertions enabled")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("tdigi", type=Path)
    parser.add_argument("samples", type=Path)
    parser.add_argument("spec", type=Path)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as tmp:
        check(args.tdigi.resolve(), args.samples.resolve(), args.spec.read_text(), Path(tmp))
