#!/usr/bin/env bash
# Debian 12/13 and Ubuntu 24.04 build/run dependencies:
# sudo apt-get install -y --no-install-recommends build-essential pkg-config ca-certificates curl wget file libgtk-3-dev libwebkit2gtk-4.1-dev libxdo-dev libssl-dev libdbus-1-dev libayatana-appindicator3-dev librsvg2-dev libsoapysdr-dev libasound2-dev wsjtx python3 xvfb xauth xdotool dbus-daemon imagemagick fonts-dejavu-core libgl1-mesa-dri
set -euo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$root"
app=""
out=""
fixture=""
bundled=""
missing=0
extract=0
while (( $# )); do
  case "$1" in
    --app) app="$(realpath "$2")"; shift 2;;
    --out) out="$2"; shift 2;;
    --fixture-dir) fixture="$(realpath "$2")"; shift 2;;
    --bundled-replay) bundled="$2"; shift 2;;
    --missing-decoder) missing=1; shift;;
    --extract-and-run) extract=1; shift;;
    *) echo "Unknown argument: $1" >&2; exit 2;;
  esac
done
if [[ -z "$app" ]]; then
  # Cargo may place this build outside the checkout, leaving an older local binary.
  app="$(
    cargo +1.100.1 build --locked --release -p tdigi-app --features custom-protocol,soapy \
      --message-format=json-render-diagnostics | python3 -c '
import json, sys
apps = [
    item["executable"] for item in map(json.loads, sys.stdin)
    if item["reason"] == "compiler-artifact"
    and item["target"]["name"] == "tdigi-desktop"
    and "bin" in item["target"]["kind"]
    and item["executable"]
]
if len(apps) != 1:
    sys.exit("Expected one tdigi-desktop executable from Cargo.")
print(apps[0])
'
  )"
fi
if [[ ! -f "$app" || ! -x "$app" ]]; then
  printf 'Cannot run desktop executable %s\n' "$app" >&2
  exit 1
fi
command -v xvfb-run xauth xdotool dbus-run-session python3 c++ import identify convert
if [[ -z "$fixture" ]]; then command -v jt9 ft8sim cc; fi
source "$root/scripts/smoke-cleanup.sh"
tmp="$(mktemp -d)"
trap 'cleanup_desktop_smoke "$tmp" "$tmp/runtime"' EXIT
out="${out:-$root/target/desktop-smoke}"
mkdir -p "$out" "$tmp/examples" "$tmp/runtime"
chmod 700 "$tmp/runtime"
out="$(realpath "$out")"
if [[ -n "$fixture" ]]; then
  cp -r "$fixture/demo-iq" "$tmp/demo-iq"
  cp "$fixture/examples/m1-file.yaml" "$tmp/examples/"
else
  cp examples/m1-file.yaml "$tmp/examples/"
  TDIGI_FIXTURE_DIR="$tmp/demo-iq" cargo +1.100.1 test --locked -p tdigi-cli --release --test replay replay_expected_messages -- --exact
fi
if [[ -z "$fixture" ]]; then
  TDIGI_COMBINED_FIXTURE_DIR="$tmp/combined-iq" cargo +1.100.1 test --locked -p tdigi-cli --release --test replay combined_replay_exact_messages -- --exact
  sed 's@../demo-iq/combined.cf32@../combined-iq/combined.cf32@' examples/m3-ft8-ft4-file.yaml > "$tmp/examples/m3-ft8-ft4-file.yaml"
  TDIGI_WIDE_FIXTURE_DIR="$tmp/wide-iq" cargo +1.100.1 test --locked -p tdigi-cli --release --test replay generate_wide_spectrum_fixture -- --ignored --exact
  sed 's@../demo-iq/combined.cf32@../wide-iq/wide.cf32@;s/rate: 240000/rate: 2048000/' examples/m3-ft8-ft4-file.yaml > "$tmp/examples/wide-spectrum.yaml"
fi
sed 's/offset_hz: 24000/offset_hz: 60000/' "$tmp/examples/m1-file.yaml" > "$tmp/examples/wrong-offset.yaml"
printf 'swl: false\n' > "$tmp/examples/invalid.yaml"
python3 scripts/cw-smoke-fixture.py "$tmp"
python3 scripts/rtty-smoke-fixture.py "$tmp"
python3 scripts/psk-smoke-fixture.py "$tmp"
c++ -std=c++14 -O2 -Icrates/tdigi-core/vendor/olivia scripts/olivia-fixture.cpp -o "$tmp/olivia-fixture"
/usr/bin/python3 scripts/olivia-smoke-fixture.py "$tmp" "$tmp/olivia-fixture"
if [[ -n "${TDIGI_JS8_TEXT:-}" ]]; then
  python3 scripts/js8-smoke-fixture.py "$tmp"
  /usr/bin/python3 scripts/a2-composite.py "$tmp"
fi
export GDK_BACKEND=x11 LIBGL_ALWAYS_SOFTWARE=1 WEBKIT_DISABLE_DMABUF_RENDERER=1 XDG_RUNTIME_DIR="$tmp/runtime"
xvfb-run -a -s '-screen 0 1440x900x24' dbus-run-session -- python3 - "$app" "$tmp" "$out" "$root/crates/tdigi-cli/tests/data/expected.tsv" "$root/crates/tdigi-cli/tests/data/combined-expected.tsv" "$root/docs/review/call-history/mockup-1440.png" "$bundled" "$missing" "$extract" <<'PY'
import json, math, os, pathlib, shutil, signal, socket, subprocess, sys, threading, time
from collections import Counter
app, tmp, out, expected_path, combined_path, mockup, bundled, missing, extract = sys.argv[1:]
missing, extract = missing == "1", extract == "1"
launch = [app] + (["--appimage-extract-and-run"] if extract else [])
tmp, out = pathlib.Path(tmp), pathlib.Path(out)

if bundled:
    sys.path.insert(0, str(pathlib.Path(expected_path).resolve().parents[4] / "packaging/appimage"))
    from smoke_bundle import check_bundle_maps

def run(config, filename, capture=False, compact=False, env=None):
    report = out / filename
    report.unlink(missing_ok=True)
    args = launch + ["--smoke-report", str(report)]
    if compact:
        args.append("--smoke-compact")
    if config:
        args.extend(["--replay", str(tmp/"examples"/config)])
    if capture:
        ready = tmp / (filename + ".capture-ready")
        ready.unlink(missing_ok=True)
        args.extend(["--smoke-capture-ready", str(ready)])
        png = out / (capture if isinstance(capture, str) else "tdigi-compact.png" if compact else "tdigi-replay.png")
        png.unlink(missing_ok=True)
        with subprocess.Popen(args, cwd=tmp, env=env) as process:
            try:
                deadline = time.monotonic() + 120
                while not report.is_file() and process.poll() is None and time.monotonic() < deadline:
                    time.sleep(0.05)
                if bundled and report.is_file():
                    observed = pathlib.Path(json.loads(report.read_text())["state"]["effective"]["decoderPath"])
                    assert observed.is_file(), observed
                    if extract:
                        # The runtime selects an ephemeral AppDir. Compare the staged file
                        # by content while it still exists, then verify its path inside AppDir.
                        import hashlib
                        assert observed.parts[-6:] == ("usr", "lib", "TDIGI", "decoders", "ws", "jt9"), observed
                        assert hashlib.sha256(observed.read_bytes()).digest() == hashlib.sha256(pathlib.Path(bundled).read_bytes()).digest(), observed
                    else:
                        assert observed.samefile(bundled), (observed, bundled)
                    check_bundle_maps(process.pid, observed.parents[5], out)
                # Capture while the actual observed window is still alive, even for a failed assertion.
                subprocess.run(["import", "-window", "root", str(png)], check=True, timeout=15)
                assert report.is_file() and process.poll() is None, "No live DOM observation"
                dimensions, colors = subprocess.check_output(
                    ["identify", "-format", "%wx%h %k", str(png)], text=True).split()
                assert dimensions == "1440x900" and int(colors) > 10, (dimensions, colors)
                print("Replay screenshot:", png.resolve())
                if capture is True:
                    comparison = out / ("tdigi-compact-comparison.png" if compact else "tdigi-replay-comparison.png")
                    subprocess.run(["convert", mockup, str(png), "+append", str(comparison)], check=True)
                    print("Replay comparison:", comparison.resolve())
                ready.touch()
                assert process.wait(timeout=10) == 0
            finally:
                if process.poll() is None:
                    process.kill()
                    process.wait()
    else:
        subprocess.run(args, cwd=tmp, env=env, check=True, timeout=120)
    data = json.loads(report.read_text())
    assert len(data["heartbeats"]) == 2 and data["heartbeats"][0] < data["heartbeats"][1], data
    assert data["banner"] == "SWL MODE — RX ONLY, TX DISABLED", data
    print("Webview observation:", report)
    return data

LOG_COLUMNS = ["UTC", "SGT", "Mode", "dB", "DT", "Hz", "Message", "Call", "DXCC", "km"]

def assert_layout(data, expected_slices, expected_band):
    layout = data["layout"]
    assert [p["mode"] for p in layout["panels"]] == ["FT8", "FT4", "JS8Call", "Olivia", "RTTY", "CW", "PSK31"], layout
    assert len(layout["gridColumns"].split()) == 2, layout
    assert [b["name"] for b in layout["bands"]] == ["160 m", "80 m", "60 m", "40 m", "30 m", "20 m", "17 m", "15 m", "12 m", "10 m"], layout
    plan = data["state"]["sessionRequested"]
    assert {s["name"] for s in plan["slices"]} == set(expected_slices), plan
    assert {m["name"] for m in layout["markers"]} == set(expected_slices), layout
    assert [b["name"] for b in layout["bands"] if b["selected"]] == [expected_band], layout
    for marker in layout["markers"]:
        configured = next(s for s in plan["slices"] if s["name"] == marker["name"])
        assert marker["mode"] == configured["mode"], marker
        assert marker["dialHz"] == plan["centerHz"] + configured["offsetHz"], marker
        assert abs(marker["fraction"] - (.5 + configured["offsetHz"] / plan["rateHz"])) < 1 / data["spectrum"]["width"], marker
        whole, fraction = f'{marker["dialHz"] / 1e6:.6f}'.split(".")
        assert marker["label"] == marker["mode"] + " " + whole + "." + fraction.rstrip("0").ljust(3, "0"), marker
    for panel in layout["panels"]:
        assert panel["headers"] == LOG_COLUMNS, panel
        assert all(row["mode"] == panel["mode"] for row in panel["rows"]), panel
        for row in panel["rows"]:
            observed, = [r for r in data["rows"] if r["cells"][-1] == row["message"]]
            assert row["utc"].split(".")[0] == observed["cells"][0][-8:], row
            assert row["sgt"].split(".")[0] == observed["cells"][1][-8:], row
            assert row["cq"] == row["message"].startswith("CQ "), row
            assert row["dtFits"], row
        assert (panel["active"] == "true") == (data["phase"] == "running" and any(data["state"]["sliceStates"].get(s, {}).get("phase") == "capturing" for s in panel["slices"].split(","))), panel
        expected = [s["name"] for s in plan["slices"] if s["mode"] == panel["mode"]]
        assert panel["slices"] == ",".join(expected), panel
        if not expected:
            assert panel["meta"] == "Not in this band plan" and not panel["rows"], panel
    assert "UTC" in layout["status"] and "SGT" in layout["status"] and "Center" in layout["status"], layout
    controls = layout["txControls"]
    ids = [control.split('id="', 1)[1].split('"', 1)[0] if 'id="' in control else control for control in controls]
    expected_controls = {"tx-arm", "tx-stop", "tx-stop-dialog", "tx-send", "ic705-output", "ic705-enable", "g90-method", "contact-frequency"}
    assert Counter(ids) == Counter(expected_controls), controls

idle = run(None, "idle.json")
assert idle["phase"] == "idle" and not idle["rows"], idle
data = run("m1-file.yaml", "replay.json", capture=bool(bundled or missing))
if missing:
    assert data["phase"] == "failed" and "jt9 not found" in data["error"] and not data["rows"], data
    sys.exit(0)
assert data["phase"] == "finished" and data["error"] is None, data
assert_layout(data, ["ft8"], "20 m")
assert data["state"]["decodedRecords"] == len(data["rows"]), data
assert data["state"]["counters"]["slotsDecoded"] == 1, data
expected = [line.split("\t")[-1] for line in pathlib.Path(expected_path).read_text().splitlines()
            if line.startswith("usb\t")]
assert sorted(row["cells"][-1] for row in data["rows"]) == sorted(expected), data
for line in pathlib.Path(expected_path).read_text().splitlines():
    if line.startswith("usb\t"):
        _, utc, mode, df, message = line.split("\t")
        row, = [r for r in data["rows"] if r["cells"][-1] == message]
        cells = row["cells"]
        assert row["sessionId"] == data["state"]["sessionId"], row
        assert "04/12/2026" in cells[0] and "12:00:00" in cells[0], row
        assert "04/12/2026" in cells[1] and "20:00:00" in cells[1], row
        assert cells[2] == mode and abs(int(cells[4]) - int(df)) <= 4, row
        assert abs(float(cells[3]) * 1e6 - (14074000 + int(cells[4]))) < 0.01, row
spectrum = data["spectrum"]
assert spectrum["rows"] > 0 and spectrum["nonempty"] and spectrum["sequence"] > 0, spectrum
assert spectrum["width"] > 100 and spectrum["height"] > 40, spectrum
assert spectrum["sequence"] == data["state"]["spectrum"]["sequence"] and len(data["state"]["spectrum"]["bins"]) == 2048, spectrum
assert "14.074.000" == spectrum["dial"] and "13.930" in spectrum["axis"] and "14.170" in spectrum["axis"], spectrum
if bundled:
    print("Bundled decoder verified:", data["state"]["effective"]["decoderPath"])
    sys.exit(0)
# Independent pixel oracle: compare every max-pooled column to the median-ranged blue power scale.
# The fixture peaks are on the positive-frequency side of the FFT.
def palette(level):
    stops = [(4,6,9), (11,17,27), (26,56,89), (65,127,197), (154,206,255), (243,249,255)]
    i = min(4, level // 51)
    t = level - i*51
    rgb = [(a*(51-t)+b*t)/51 for a,b in zip(stops[i],stops[i+1])]
    return [round(c) for c in rgb] + [255]

def check_pixels(spectrum, bins):
    width = spectrum["pixelWidth"]
    pixels = spectrum["pixels"]
    assert len(pixels) == 4*width
    expected = []
    floor = max(0, sorted(bins)[len(bins)//2] - 5)
    ceiling = min(255, floor + 93)
    for x in range(width):
        lo = x*len(bins)//width
        hi = max(lo+1, (x+1)*len(bins)//width)
        scaled = min(255, max(0, math.floor(255*(max(bins[lo:hi])-floor)/(ceiling-floor)+0.5)))
        expected.extend(palette(scaled))
    assert len(set(tuple(expected[i:i+4]) for i in range(0, len(expected), 4))) > 5
    assert all(abs(a-b) <= 1 for a, b in zip(pixels, expected)), "Waterfall RGB differs from max-pooled final FFT"

bins = data["state"]["spectrum"]["bins"]
check_pixels(spectrum, bins)
reg = data["regression"]
assert reg["tabForward"] and reg["tabBackward"] and reg["hiddenTuneRejected"], reg
assert "File replay" in reg["status"] and "Center 14.050.000" in reg["status"], reg["status"]
assert "Next: rtl_tcp · 7.074.000" in reg["source"], reg["source"]
assert data["state"]["requested"]["dialHz"] == 7074000
assert data["state"]["requested"]["centerHz"] == 7010000
assert data["state"]["requested"]["rateHz"] == 2048000
requested = data["state"]["requested"]
expected_next = {"FT8": 7074000, "FT4": 7047500, "CW": 7029300,
                 "RTTY": 7045000, "PSK31": 7070000, "Olivia": 7072000}
if os.environ.get("TDIGI_JS8_TEXT") or (shutil.which("js8") and shutil.which("tdigi-js8-text")):
    expected_next["JS8Call"] = 7078000
    assert not requested["plannedSlices"], requested
else:
    js8, = requested["plannedSlices"]
    assert (js8["mode"], js8["dialHz"], js8["inactiveReason"]) == ("JS8Call", 7078000, "missingJs8Helpers"), js8
assert sorted((s["mode"], s["dialHz"]) for s in requested["slices"]) == sorted(expected_next.items()), requested
assert data["state"]["sessionRequested"]["dialHz"] == 14074000
before, resized, after = (reg[key] for key in ("before", "resized", "after"))
assert before["rows"] == resized["rows"] == after["rows"] > 0
assert before["sequence"] == resized["sequence"] == after["sequence"]
assert resized["pixelWidth"] < before["pixelWidth"] == after["pixelWidth"]
assert len(before["rowSamples"]) == len(resized["rowSamples"]) > 0
for old_row, new_row in zip(before["rowSamples"], resized["rowSamples"]):
    for x in range(resized["pixelWidth"]):
        # Nearest neighbour scaling can choose either adjacent source column at a tie.
        source = (x + .5) * before["pixelWidth"] / resized["pixelWidth"] - .5
        actual = new_row[4*x:4*x+4]
        assert any(actual == old_row[4*k:4*k+4]
                   for k in {max(0, math.floor(source)), min(before["pixelWidth"]-1, math.ceil(source))}), (x, actual)
assert data["state"]["spectrumProduced"] >= spectrum["delivered"] >= spectrum["drawn"] > 0

combined = run("m3-ft8-ft4-file.yaml", "combined-replay.json")
assert combined["phase"] == "finished" and combined["error"] is None, combined
assert_layout(combined, ["ft8", "ft4"], "20 m")
assert combined["state"]["counters"]["slotsDecoded"] == 3, combined
def assert_mixed(combined):
    expected_combined = [line.split("\t") for line in pathlib.Path(combined_path).read_text().splitlines()[1:]]
    assert Counter((record["slice"], record["dialHz"], record["slotUtc"], record["mode"], record["message"])
                   for record in combined["records"]) == Counter(
        (slice_name, int(dial), utc, mode, message)
        for slice_name, dial, utc, mode, _, message in expected_combined), combined
    oracle = {message: (slice_name, dial, utc, mode, df)
              for slice_name, dial, utc, mode, df, message in expected_combined}
    for record in combined["records"]:
        slice_name, dial, utc, mode, df = oracle[record["message"]]
        assert (record["slice"], record["dialHz"], record["slotUtc"], record["mode"]) == (slice_name, int(dial), utc, mode), record
        assert abs(record["dfHz"] - int(df)) <= 4, record
    # The unified log has room for all four golden rows at 1440×900.
    assert Counter((row["cells"][2], row["cells"][-1]) for row in combined["rows"]) == Counter(
        (mode, message) for _, _, _, mode, _, message in expected_combined), combined
    for row in combined["rows"]:
        cells = row["cells"]
        _, dial, _, mode, df = oracle[cells[-1]]
        assert cells[2] == mode and abs(int(cells[4]) - int(df)) <= 4, row
        assert abs(float(cells[3]) * 1e6 - (int(dial) + int(cells[4]))) < 0.01, row


assert_mixed(combined)
history = combined["layout"]["historyCheck"]
assert history["order"] == ["K2ABC W1XYZ -09", "CQ K1ABC FN42", "K1ABC W9XYZ -12", "CQ K2ABC FN31"], history
assert history["station"] == history["marker"] == "K1ABC" and history["jump"] == "CQ K1ABC FN42", history
assert history["menu"] and history["hidden"] == ["K2ABC W1XYZ -09", "CQ K2ABC FN31"], history
assert history["single"] == ["FT8", "FT8"] and history["restored"] == history["order"], history
assert history["cq"] == ["CQ K1ABC FN42", "CQ K2ABC FN31"], history
compact = run("m3-ft8-ft4-file.yaml", "compact-replay.json", capture=True, compact=True)
assert compact["phase"] == "finished", compact
numeric = compact["compactNumeric"]
assert numeric["width"] == 1024 and len(numeric["panels"]) == 6, numeric
for panel in numeric["panels"]:
    assert all(cell["fits"] for cell in panel["cells"]), panel
    texts = [cell["text"] for cell in panel["cells"]]
    expected_cells = ["16:00:15", "00:00:15"] + (
        ["—", "—", "700"] if panel["mode"] == "CW" else
        ["-24", "-0.2", "1500" if panel["mode"] in ("RTTY", "Olivia") else "2200"])
    assert texts == expected_cells, panel
# Native discovery still finds the system decoder when PATH is empty.
empty_path = tmp / "no-decoder-path"
empty_path.mkdir()
system_jt9 = run("m3-ft8-ft4-file.yaml", "system-jt9.json", env=dict(os.environ, PATH=str(empty_path)))
assert system_jt9["phase"] == "finished" and system_jt9["error"] is None, system_jt9
assert pathlib.Path(system_jt9["state"]["effective"]["decoderPath"]).samefile(shutil.which("jt9")), system_jt9
assert_mixed(system_jt9)
try:
    assert_mixed(dict(combined, records=combined["records"][:-1] + combined["records"][:1]))
except AssertionError:
    print("Mutation rejected: duplicate retained record replaces unique mixed-mode message")
else:
    raise AssertionError("Combined message oracle accepted a duplicate and missing record")

# A CW-only replay exercises the in-tree decoder and real desktop transcript,
# without using jt9 or providing any invented slotted metrics.
cw = run("cw.yaml", "cw-replay.json", capture="tdigi-cw-replay.png")
assert cw["phase"] == "finished" and cw["error"] is None, cw
assert cw["state"]["effective"]["decoderPath"] == "", cw
assert cw["state"]["counters"]["slotsDecoded"] == 0, cw
assert cw["state"]["counters"]["cwEventsDropped"] == {"cw": 0}, cw
assert cw["state"]["sliceStates"]["cw"]["phase"] == "captureEnded", cw
assert "".join(record["message"] for record in cw["records"]) == "CQ TEST", cw
for record in cw["records"]:
    assert record["mode"] == "CW" and record["slice"] == "cw" and record["provenance"] == "replay", record
    assert record["dialHz"] == 14059300 and abs(record["toneHz"] - 700) < 5, record
    assert abs(record["wpm"] - 20) < 2, record
    assert record["snrDb"] is None and record["dtS"] is None, record
panel, = [panel for panel in cw["layout"]["panels"] if panel["mode"] == "CW"]
assert panel["active"] == "false" and panel["slices"] == "cw", panel
assert panel["headers"] == LOG_COLUMNS, panel
assert len(panel["rows"]) == 1 and panel["rows"][0]["message"] == "CQ TEST", panel
assert [marker["label"] for marker in cw["layout"]["markers"]] == ["CW 14.0593"], cw
assert len(cw["rows"]) == 1 and cw["rows"][0]["cells"][2] == "CW" and cw["rows"][0]["cells"][-1] == "CQ TEST", cw

rtty = run("rtty.yaml", "rtty-replay.json", capture="tdigi-rtty-replay.png")
assert rtty["phase"] == "finished" and rtty["error"] is None, rtty
assert "".join(r["message"] for r in rtty["records"]) == "CQ TEST 73", rtty
panel, = [p for p in rtty["layout"]["panels"] if p["mode"] == "RTTY"]
assert panel["active"] == "false" and panel["headers"] == LOG_COLUMNS, panel
assert panel["rows"][0]["message"] == "CQ TEST 73", panel

psk = run("psk.yaml", "psk-replay.json", capture="tdigi-psk31-replay.png")
assert psk["phase"] == "finished" and psk["error"] is None, psk
assert "".join(r["message"] for r in psk["records"]) == "CQ TEST 73", psk
panel, = [p for p in psk["layout"]["panels"] if p["mode"] == "PSK31"]
assert panel["active"] == "false" and "".join(row["message"] for row in reversed(panel["rows"])) == "CQ TEST 73", panel


for tones in (8, 16):
    oli = run(f"olivia{tones}.yaml", f"olivia{tones}-replay.json", capture=f"tdigi-olivia{tones}-replay.png")
    assert oli["phase"] == "finished" and oli["error"] is None, oli
    assert "".join(r["message"] for r in oli["records"]) == "CQ TEST 73", oli
    panel, = [p for p in oli["layout"]["panels"] if p["mode"] == "Olivia"]
    assert panel["active"] == "false" and panel["headers"] == LOG_COLUMNS, panel
    assert "".join(row["message"] for row in reversed(panel["rows"])) == "CQ TEST 73", panel
    negative = run(f"olivia{tones}-lsb.yaml", f"olivia{tones}-lsb-replay.json")
    assert negative["phase"] == "finished" and not negative["records"], negative

if (tmp / "examples" / "js8.yaml").exists():
    js8 = run("js8.yaml", "js8-replay.json", capture="tdigi-js8-replay.png")
    assert js8["phase"] == "finished" and js8["error"] is None, js8
    js8_expected = "HELLO WORLD THIS IS A RECEIVE ONLY RADIO TEST"
    record, = js8["records"]
    assert record["message"] == js8_expected and record["mode"] == "JS8Call", record
    assert record["dialHz"] == 14078000 and abs(record["dfHz"] - 1500) <= 5, record
    panel, = [p for p in js8["layout"]["panels"] if p["mode"] == "JS8Call"]
    assert panel["active"] == "false" and panel["headers"] == LOG_COLUMNS, panel
    assert panel["rows"][0]["message"] == js8_expected, panel

    # One IQ capture drives both JT9 workers, JS8 and five streaming channels.
    composite = run("a2-composite.yaml", "a2-composite.json", capture="tdigi-a2-composite.png")
    assert composite["phase"] == "finished" and composite["error"] is None, composite
    want = {"cw": "CQ TEST", "rtty": "CQ TEST 73", "psk": "CQ TEST 73", "olivia8": "CQ TEST 73", "olivia16": "CQ TEST 73", "js8": js8_expected}
    for name, expected_text in want.items():
        actual = "".join(record["message"] for record in composite["records"] if record["slice"] == name)
        assert actual == expected_text, (name, actual, expected_text)
    assert {r["message"] for r in composite["records"] if r["slice"] == "ft8"} == {"CQ K1ABC FN42", "K1ABC W9XYZ -12"}, composite
    assert {r["message"] for r in composite["records"] if r["slice"] == "ft4"} == {"CQ K2ABC FN31", "K2ABC W1XYZ -09"}, composite
    counters = composite["state"]["counters"]
    assert counters["capturedSamples"] == (tmp/"a2-composite.cf32").stat().st_size // 8, counters
    assert not any(counters["slotsDroppedBySlice"].values()), counters
    assert not any(counters["textEventsDropped"].values()), counters
    assert not any(counters["digitalEventsDropped"].values()), counters
    # Finished sessions show their panes inactive, as in the single-mode checks above;
    # each visible pane must still list its decoded rows.
    panels = {p["mode"]: p for p in composite["layout"]["panels"]}
    assert set(panels) == {"FT8", "FT4", "JS8Call", "Olivia", "RTTY", "CW", "PSK31"}, composite["layout"]["panels"]
    assert all(p["active"] == "false" for p in panels.values()), composite["layout"]["panels"]
    composite_rows = {
        "FT8": ["CQ K1ABC FN42", "K1ABC W9XYZ -12"],
        "FT4": ["CQ K2ABC FN31", "K2ABC W1XYZ -09"],
        "JS8Call": [js8_expected],
        "Olivia": ["CQ TEST 73", "CQ TEST 73"],
        "RTTY": ["CQ TEST 73"],
        "PSK31": ["CQ TEST 73"],
        "CW": ["CQ TEST"],
    }
    for mode, expected_rows in composite_rows.items():
        actual_rows = sorted(row["message"] for row in panels[mode]["rows"])
        assert actual_rows == sorted(expected_rows), (mode, actual_rows, expected_rows)
# A long character is not a long silence: three 8 WPM zeros each exceed
# the old end-to-end cutoff, but only the four-second pause starts a row.
slow = run("cw-slow.yaml", "cw-slow-replay.json")
assert slow["phase"] == "finished" and slow["error"] is None, slow
assert "".join(record["message"] for record in slow["records"]) == "CQ000 TEST", slow
panel, = [panel for panel in slow["layout"]["panels"] if panel["mode"] == "CW"]
assert [row["message"] for row in panel["rows"]] == ["TEST", "CQ000"], panel

wide = run("wide-spectrum.yaml", "wide-replay.json", capture=True)
assert wide["phase"] == "finished" and wide["error"] is None, wide
assert_layout(wide, ["ft8", "ft4"], "20 m")
assert_mixed(wide)
assert wide["state"]["counters"]["capturedSamples"] == 15 * 2048000
assert wide["state"]["spectrumProduced"] >= 119
check_pixels(wide["spectrum"], wide["state"]["spectrum"]["bins"])

def assert_signal_contrast(spectrum):
    assert spectrum["paintedRows"] == spectrum["rows"] >= 80, spectrum["rows"]
    width = spectrum["pixelWidth"]
    rows = spectrum["historySamples"]
    assert len(rows) >= 6
    def peak(row, hz):
        x = round((.5 + hz / 2048000) * width)
        return max(sum(row[4*i:4*i+3])/3 for i in range(max(0, x-2), min(width, x+3)))
    # Known synthetic CW / AM carriers persist; the FT8/FT4 copies appear
    # during their real bursts. Compare against adjacent unoccupied bins.
    for signal, noise, threshold in [
            (-30000, -50000, 45), (10000, -6000, 45), (150000, 125000, 45),
            (158000, 175000, 20), (25200, -6000, 30), (31500, 45000, 30),
            (105200, 80000, 30), (201500, 240000, 30)]:
        contrast = max(peak(row, signal) - peak(row, noise) for row in rows)
        assert contrast > threshold, (signal, noise, contrast, threshold)
    assert len({tuple(row[i:i+3]) for row in rows for i in range(0, len(row), 4)}) > 12

assert_signal_contrast(wide["spectrum"])
# The smoke-only mutation runs the actual production painter on a second
# WebKit canvas with the FFT input zeroed. The real screenshot is untouched.
flat = wide["flatSpectrum"]
assert flat["rows"] == wide["spectrum"]["rows"] and flat["paintedRows"] == 0, flat
try:
    assert_signal_contrast(flat)
except AssertionError:
    print("Mutation rejected: flattened FFT history fails signal/noise canvas oracle")
else:
    raise AssertionError("Flat-spectrum mutation survived")

# Exactly one 2048-sample FFT before EOF leaves every older row transparent.
with (tmp / "demo-iq/sample.cf32").open("rb") as iq:
    (tmp / "demo-iq/one-frame.cf32").write_bytes(iq.read(2048 * 8))
config = (tmp / "examples/m1-file.yaml").read_text().replace("sample.cf32", "one-frame.cf32")
(tmp / "examples/one-frame.yaml").write_text(config)
single = run("one-frame.yaml", "one-frame.json")
assert single["phase"] == "finished" and single["state"]["spectrumProduced"] == 1
before = single["spectrum"]
shorter, restored = (single["heightResize"][key] for key in ("shorter", "restored"))
assert 0 < shorter["pixelHeight"] < before["pixelHeight"] == restored["pixelHeight"]
assert before["pixelWidth"] == shorter["pixelWidth"] == restored["pixelWidth"]
assert before["rows"] == shorter["rows"] == restored["rows"] == 1
assert before["sequence"] == shorter["sequence"] == restored["sequence"]
assert all(alpha == 255 for alpha in before["pixels"][3::4]) and before["nonempty"]
assert before["pixels"] == shorter["pixels"] == restored["pixels"], "Newest waterfall row changed on height resize"

# 40 m FT4 is a half-kHz dial. A real one-frame session must expose the
# complete visible label, and the R3 7.200 MHz band edge excludes 7.250 MHz.
config40 = (tmp / "examples/m3-ft8-ft4-file.yaml").read_text().replace(
    "../combined-iq/combined.cf32", "../demo-iq/one-frame.cf32").replace(
    "freq_hz: 14050000", "freq_hz: 7050000").replace("offset_hz: 30000", "offset_hz: -2500")
(tmp / "examples/40m-marker.yaml").write_text(config40)
marker40 = run("40m-marker.yaml", "40m-marker.json")
assert_layout(marker40, ["ft8", "ft4"], "40 m")
assert any(marker["label"] == "FT4 7.0475" for marker in marker40["layout"]["markers"])
(tmp / "examples/outside-band.yaml").write_text(config.replace("freq_hz: 14050000", "freq_hz: 7226000"))
outside = run("outside-band.yaml", "outside-band.json")
assert outside["phase"] == "finished" and not any(band["selected"] for band in outside["layout"]["bands"])

# Remove FT4 from the valid combined fixture, leaving the original FT8 IQ
# and decoder intact. The DOM must lose the FT4 slice marker and activity.
(tmp / "examples/missing-slice.yaml").write_text(
    "\n".join(line for line in (tmp / "examples/m3-ft8-ft4-file.yaml").read_text().splitlines()
              if "name: ft4" not in line) + "\n")
missing = run("missing-slice.yaml", "missing-slice.json")
assert missing["phase"] == "finished" and missing["error"] is None, missing
assert_layout(missing, ["ft8"], "20 m")
assert sorted(row["cells"][-1] for row in missing["rows"]) == sorted(expected), missing
try:
    assert_layout(missing, ["ft8", "ft4"], "20 m")
except AssertionError:
    print("Mutation rejected: removing FT4 slice fails layout assertion")
else:
    raise AssertionError("Layout oracle accepted missing FT4 slice")

negative = run("wrong-offset.yaml", "wrong-offset.json")
assert negative["phase"] == "finished" and negative["error"] is None, negative
assert not set(expected).intersection(row["cells"][-1] for row in negative["rows"]), negative
failed = run("invalid.yaml", "invalid.json")
assert failed["phase"] == "failed" and "SWL must be true" in failed["error"], failed
# Pace a local synthetic receiver at the real sample rate; no hardware or RF transmission.
# CPU covers the desktop process and its descendant WebKit/decoder processes.
listener = socket.socket()
listener.bind(("127.0.0.1", 0))
listener.listen(1)
endpoint = "%s:%d" % listener.getsockname()
stop_stream = threading.Event()
def paced_iq():
    with listener:
        listener.settimeout(20)
        conn, _ = listener.accept()
        with conn:
            conn.sendall(b"RTL0" + bytes(8))
            commands = bytearray()
            while len(commands) < 30:
                chunk = conn.recv(30-len(commands))
                if not chunk:
                    return
                commands.extend(chunk)
            # 12,000 samples: both tones have an integer number of cycles
            # per block, so the loopback stream is phase-continuous.
            # Gesture oracle tunes +21 kHz. The +22 kHz tone passes the
            # original USB filter; +24.1 kHz enters only after widening.
            block = bytearray()
            for n in range(12000):
                a, b = math.tau * 22000*n/240000, math.tau * 24100*n/240000
                i = .08*math.cos(a) + .45*math.cos(b)
                q = .08*math.sin(a) + .45*math.sin(b)
                block.extend([round(127.5 + 127.5*i), round(127.5 + 127.5*q)])
            deadline = time.monotonic()
            try:
                while not stop_stream.is_set():
                    conn.sendall(block)
                    deadline += len(block) / 480000
                    stop_stream.wait(max(0, deadline-time.monotonic()))
            except (BrokenPipeError, ConnectionResetError):
                pass

def cpu_ticks(pid):
    stats = {}
    for path in pathlib.Path("/proc").glob("[0-9]*/stat"):
        try:
            parts = path.read_text().rsplit(")", 1)[1].split()
            stats[int(path.parent.name)] = (int(parts[1]), int(parts[11])+int(parts[12]))
        except (OSError, ValueError, IndexError):
            pass
    if pid not in stats:
        raise RuntimeError(f"Cannot measure desktop CPU: check /proc/{pid}/stat access")
    pids = {pid}
    while True:
        added = {p for p, (parent, _) in stats.items() if parent in pids} - pids
        if not added:
            break
        pids.update(added)
    return {p: stats[p][1] for p in pids}

worker = threading.Thread(target=paced_iq, daemon=True)
worker.start()
perf_path = out / "performance.json"
perf_path.unlink(missing_ok=True)
stages = ["full", "zoom", "filter"]
for stage in stages:
    for ext in ["json", "png"]:
        (out / f"listen-{stage}.{ext}").unlink(missing_ok=True)
    (tmp / f"listen-{stage}.ready").unlink(missing_ok=True)
with subprocess.Popen([app, "--smoke-report", str(perf_path), "--smoke-perf-endpoint", endpoint,
                       "--smoke-listen-dir", str(tmp)], cwd=tmp) as process:
    try:
        start = time.monotonic()
        samples = []
        baseline_end = None
        observed = {}
        while process.poll() is None and time.monotonic()-start < 90 and not perf_path.exists():
            if baseline_end is None:
                samples.append((time.monotonic(), cpu_ticks(process.pid)))
            for stage in stages:
                checkpoint = tmp / f"listen-{stage}.json"
                if stage in observed or not checkpoint.is_file():
                    continue
                if stage == "full":
                    baseline_end = time.monotonic()
                shot = out / f"listen-{stage}.png"
                subprocess.run(["import", "-window", "root", str(shot)], check=True, timeout=15)
                data = json.loads(checkpoint.read_text())
                observed[stage] = data
                shutil.copyfile(checkpoint, out / checkpoint.name)
                (tmp / f"listen-{stage}.ready").touch()
                if stage in ("full", "zoom"):
                    # The backend snapshot and recorded CSS handle coordinates
                    # correspond to the just-rendered zoom frame.
                    o = data["observation"]
                    target = "marker" if stage == "full" else "handle"
                    x, y = round(o[target]["x"]), round(o[target]["y"])
                    delta = 18 if stage == "full" else max(5, round(600 * o["plotWidth"] / (o["highHz"]-o["lowHz"])))
                    window = subprocess.check_output(["xdotool", "search", "--onlyvisible", "--name", "^TDIGI"], text=True).split()[-1]
                    subprocess.run(["xdotool", "mousemove", "--window", window, str(x), str(y), "mousedown", "1"], check=True)
                    for i in range(1, 5):
                        subprocess.run(["xdotool", "mousemove", "--window", window, str(x+round(delta*i/4)), str(y)], check=True)
                        time.sleep(.08)
                    subprocess.run(["xdotool", "mouseup", "1"], check=True)
            time.sleep(.1)
        assert set(observed) == set(stages), "Listening gesture observations missing"
        full, zoom, changed = (observed[k] for k in stages)
        f, z, c = (k["observation"] for k in (full, zoom, changed))
        assert full["state"]["listen"]["plan"]["mode"] == "CW" and f["filterHighHz"] - f["filterLowHz"] <= 500
        dragged = z["dragged"]
        assert abs((dragged["dialHz"] - f["dialHz"]) - 18*(f["highHz"]-f["lowHz"])/f["plotWidth"]) <= f["binHz"]
        assert dragged["viewRevision"] == f["viewRevision"] and dragged["filterLowHz"] == f["filterLowHz"] and dragged["filterHighHz"] == f["filterHighHz"]
        zoomed, panned = z["zoomed"], z["panned"]
        assert zoomed["highHz"]-zoomed["lowHz"] < f["highHz"]-f["lowHz"]
        assert zoomed["binHz"] < f["binHz"]
        anchor = z["anchorFraction"]
        before, stepped, pinched = z["beforeStep"], z["stepped"], z["pinched"]
        assert stepped["dialHz"] == before["dialHz"] + 100 and stepped["viewRevision"] == before["viewRevision"]
        assert pinched["dialHz"] == zoomed["dialHz"] == stepped["dialHz"]
        assert pinched["highHz"] - pinched["lowHz"] == (f["highHz"] - f["lowHz"]) / 2
        assert abs((f["lowHz"] + anchor*(f["highHz"]-f["lowHz"])) -
                   (pinched["lowHz"] + anchor*(pinched["highHz"]-pinched["lowHz"]))) <= f["binHz"]
        assert zoomed["rows"] >= pinched["rows"] >= stepped["rows"] > 0, "Zoom lost waterfall history"
        assert abs((f["lowHz"] + anchor*(f["highHz"]-f["lowHz"])) -
                   (zoomed["lowHz"] + anchor*(zoomed["highHz"]-zoomed["lowHz"]))) <= f["binHz"]
        assert panned["lowHz"] < zoomed["lowHz"] and panned["viewRevision"] > zoomed["viewRevision"]
        assert panned["highHz"]-panned["lowHz"] == zoomed["highHz"]-zoomed["lowHz"]
        assert f["rfEpoch"] == z["rfEpoch"] == c["rfEpoch"], "In-span tuning changed RF epoch"
        assert abs(z["dialHz"]-z["expectedTuneHz"]) <= z["binHz"]
        assert zoom["state"]["listen"]["plan"]["dialHz"] == z["dialHz"]
        assert zoom["state"]["listen"]["enabled"] is True
        assert changed["state"]["listen"]["plan"]["highHz"] == c["filterHighHz"]
        assert c["dialHz"] == z["dialHz"] and c["filterHighHz"] > z["filterHighHz"]
        assert c["vfoRevision"] > z["vfoRevision"] and c["passbandWidth"] > z["passbandWidth"]
        assert all(item["frameId"] > 0 for item in (f,z,c))
        # Do not mistake an optimistic IPC acknowledgement for applied DSP.
        for stage, observation in [(zoom, z), (changed, c)]:
            listen = stage["state"]["listen"]
            assert observation["appliedPhase"] == listen["phase"] == "listening"
            assert listen["enabled"] and not listen["plan"]["agc"]
            assert listen["revision"] == observation["vfoRevision"]
            assert observation["observedFrames"] >= 4800 and listen["audioStats"]["observedFrames"] >= 4800
            assert observation["observedPeak"] > 0 and listen["audioStats"]["observedPeak"] > 0
        assert c["observedPeak"] > 2.5 * z["observedPeak"]
        assert changed["state"]["listen"]["audioStats"]["observedPeak"] > 2.5 * zoom["state"]["listen"]["audioStats"]["observedPeak"]
        print(f"Listening scope: zoom, pan, click, captured filter drag, applied audio peak {z['observedPeak']:.4f} → {c['observedPeak']:.4f}")
        assert perf_path.exists(), "Timed spectrum observation missing"
        perf = json.loads(perf_path.read_text())
        metrics = perf["performance"]
        end = samples[-1][0]
        start_index = min(range(len(samples)), key=lambda i: abs(samples[i][0] - (end-metrics["seconds"])))
        begin, previous = samples[start_index]
        assert end > begin, "Collect at least two timed CPU samples"
        # Account for children before they exit and disappear from /proc.
        ticks = 0
        for _, current in samples[start_index+1:]:
            ticks += sum(max(0, count - previous.get(pid, 0)) for pid, count in current.items())
            previous = current
        cpu = 100*ticks/os.sysconf("SC_CLK_TCK")/(end-begin)
        fps = metrics["delivered"]/metrics["seconds"]
        skipped = metrics["produced"]-metrics["delivered"]
        draw_skipped = metrics["delivered"]-metrics["drawn"]
        assert 5 <= metrics["seconds"] <= 10 and 0 < fps <= 8.2 and skipped >= 0 and draw_skipped >= 0, metrics
        assert cpu > 0, "No CPU ticks during active spectrum capture. Check /proc sampling."
        metrics.update(deliveredFps=fps, skippedFrames=skipped, skippedDraws=draw_skipped, cpuPercent=cpu)
        perf_path.write_text(json.dumps(perf))
        print(f"Steady spectrum: {fps:.2f} delivered FPS · {skipped} skipped frames · {draw_skipped} skipped draws · {cpu:.1f}% CPU over {metrics['seconds']:.2f}s")
        assert process.wait(timeout=10) == 0
    finally:
        stop_stream.set()
        if process.poll() is None:
            if not perf_path.exists():
                try:
                    subprocess.run(["import", "-window", "root", str(out / "listen-failed.png")], check=False, timeout=15)
                except subprocess.TimeoutExpired:
                    pass
            process.kill()
            process.wait()

# Independently drive the native webview by X11 mouse input. The persisted
# source is an isolated V4L fixture, with verified readback and tagged IQ.
band_tmp = tmp / "band-switch"
band_tmp.mkdir()
config_home = band_tmp / "config"
config_dir = config_home / "org.tdigi.desktop"
config_dir.mkdir(parents=True)
settings = config_dir / "last-receiver.json"
settings.write_text(json.dumps({"swl": True, "source": {"type": "soapy", "driver": "rtlsdr",
    "serial": "retune-ok", "channel": 0, "rate": 240000, "freq_hz": 14050000, "gain": "auto"},
    "slices": [{"name": "ft8", "mode": "FT8", "offset_hz": 24000, "decoder": "jt9"},
               {"name": "ft4", "mode": "FT4", "offset_hz": 30000, "decoder": "jt9"}]}))
(band_tmp / "sample.cf32").write_bytes(bytes(3001 * 8))
fixture = pathlib.Path.cwd() / "crates/tdigi-cli/tests/soapy/fixture.cpp"
subprocess.run(["sh", "-ec", 'c++ -std=c++17 -O2 -Wall -Werror -fPIC -shared "$1" -o "$2" $(pkg-config --cflags --libs SoapySDR)',
                "build-fixture", str(fixture), str(band_tmp / "fixtureSupport.so")], check=True)
env = dict(os.environ, XDG_CONFIG_HOME=str(config_home), SOAPY_SDR_ROOT=str(band_tmp),
           SOAPY_SDR_PLUGIN_PATH=str(band_tmp), TDIGI_TEST_SOAPY_DIR=str(band_tmp),
           TDIGI_TEST_SOAPY_PACED="1")
report = out / "live-band-switch.json"
subprocess.run(["xdotool", "mousemove", "1400", "850"], check=True)
with subprocess.Popen([app, "--smoke-report", str(report), "--smoke-band-dir", str(band_tmp)], cwd=tmp, env=env) as process:
    def band_report(stage):
        path = band_tmp / (stage + ".json")
        deadline = time.monotonic() + 60
        while not path.exists() and process.poll() is None and time.monotonic() < deadline:
            time.sleep(.05)
        assert path.exists(), f"Missing band stage: {stage}"
        data = json.loads(path.read_text())
        assert data["state"]["phase"] == ("idle" if stage == "stopped" else "running"), data["state"]
        assert all(b["hits"] and not b["disabled"] for b in data["layout"]["bands"]), data["layout"]["bands"]
        shutil.copy(path, out / ("band-" + stage + ".json"))
        return data
    def screenshot(stage):
        path = out / ("band-" + stage + ".png")
        subprocess.run(["import", "-window", "root", str(path)], check=True, timeout=15)
        assert int(subprocess.check_output(["identify", "-format", "%k", str(path)])) > 10
    try:
        selected = band_report("selected")
        bands = selected["layout"]["bands"]
        active, = [b for b in bands if b["selected"]]
        assert active["name"] == "20 m" and active["shadow"] != "none", bands
        screenshot("selected")
        target, = [b for b in bands if b["name"] == "40 m"]
        window = subprocess.check_output(["xdotool", "search", "--onlyvisible", "--name", "^TDIGI$"], text=True).splitlines()[-1]
        subprocess.run(["xdotool", "mousemove", "--window", window, str(round(target["x"])), str(round(target["y"]))], check=True)
        hovered = band_report("hover")
        hover, = [b for b in hovered["layout"]["bands"] if b["hovered"]]
        assert hover["name"] == "40 m" and hover["background"] != target["background"] and not hover["selected"], hover
        assert next(b for b in hovered["layout"]["bands"] if b["selected"])["name"] == "20 m"
        screenshot("hover")
        subprocess.run(["xdotool", "click", "1"], check=True)
        switched = band_report("switched")
        assert switched["state"]["sessionId"] == selected["state"]["sessionId"]
        assert switched["state"]["effective"]["centerHz"] == 7010000
        assert switched["state"]["effective"]["dialHz"] == 7074000
        assert not switched["state"]["decodingPaused"]
        assert next(b for b in switched["layout"]["bands"] if b["selected"])["name"] == "40 m"
        assert {m["mode"]:m["dialHz"] for m in switched["layout"]["markers"] if m["mode"] in ("FT8", "FT4")} == {"FT8":7074000,"FT4":7047500}
        assert "RF 7010000" in (band_tmp / "retune-ok.log").read_text()
        assert "freq_hz: 7010000" in (config_dir / "config.yaml").read_text()
        assert switched["layout"]["dial"] == "7.074.000", switched["layout"]["dial"]
        screenshot("switched")
        # DOM state alone can get ahead of the X11 compositor. Read the actual
        # captured pixels at the inner bottom edge of both band chips.
        geometry = dict(line.split("=", 1) for line in subprocess.check_output(
            ["xdotool", "getwindowgeometry", "--shell", window], text=True).splitlines())
        png = out / "band-switched.png"
        def underline(band):
            chip = next(b for b in switched["layout"]["bands"] if b["name"] == band)
            x = int(geometry["X"]) + round(chip["x"])
            y = int(geometry["Y"]) + math.ceil(chip["bottom"]) - 1
            return subprocess.check_output(["convert", str(png), "-crop", f"1x1+{x}+{y}",
                                            "+repage", "-depth", "8", "rgb:-"])
        assert underline("40 m") == bytes((140, 191, 255)), "40 m selected underline not painted"
        assert underline("20 m") != bytes((140, 191, 255)), "Stale 20 m underline still painted"
        stop = switched["layout"]["stop"]
        next_band, = [b for b in switched["layout"]["bands"] if b["name"] == "20 m"]
        subprocess.run(["xdotool", "mousemove", "--window", window, str(round(stop["x"])), str(round(stop["y"])),
                        "click", "1", "mousemove", "--window", window, str(round(next_band["x"])), str(round(next_band["y"])),
                        "click", "1"], check=True)
        stopped = band_report("stopped")
        assert stopped["state"]["requested"]["dialHz"] == 14074000
        assert next(b for b in stopped["layout"]["bands"] if b["selected"])["name"] == "20 m"
        assert stopped["layout"]["historyFetches"] == 0, stopped["layout"]
        screenshot("stopped")
        (band_tmp / "ready").touch()
        assert process.wait(timeout=15) == 0
        print("Verified actual hover and mid-session band switch:", out)
    finally:
        if process.poll() is None:
            process.kill()
            process.wait()

# Keep the actual jt9 executable alive with a test-only preload constructor.
# Normal golden replay above uses unmodified jt9; this removes the race between
# a fast decoder completing and a real window-close request reaching the worker.
close_tmp = tmp / "close-active"
close_tmp.mkdir()
bin_dir = close_tmp / "bin"
bin_dir.mkdir()
pidfile = close_tmp / "pid"
ready = close_tmp / "ready"
report = out / "close-active.json"
report.unlink(missing_ok=True)
real_jt9 = pathlib.Path(shutil.which("jt9")).resolve()
preload = close_tmp / "hold-jt9.so"
subprocess.run(["cc", "-shared", "-fPIC", "-x", "c", "-o", str(preload), "-"],
               input=r"""
#include <stdio.h>
#include <stdlib.h>
#include <unistd.h>
__attribute__((constructor)) static void hold_jt9(void) {
    FILE *f = fopen(getenv("TDIGI_CLOSE_PID"), "w");
    if (!f) _exit(1);
    fprintf(f, "%ld\n", (long)getpid());
    fclose(f);
    for (;;) pause();
}
""", text=True, check=True)
wrapper = bin_dir / "jt9"
wrapper.write_text('#!/bin/sh\n' '[ "$1" = --help ] && exec "$TDIGI_REAL_JT9" "$@"\n' 'export LD_PRELOAD="$TDIGI_CLOSE_PRELOAD"\n' 'exec "$TDIGI_REAL_JT9" "$@"\n')
wrapper.chmod(0o755)
env = dict(os.environ, PATH=f"{bin_dir}:{os.environ['PATH']}", TMPDIR=str(close_tmp),
           TDIGI_CLOSE_PID=str(pidfile), TDIGI_REAL_JT9=str(real_jt9), TDIGI_CLOSE_PRELOAD=str(preload))
args = [app, "--replay", str(tmp/"examples/m1-file.yaml"), "--smoke-report", str(report),
        "--smoke-close-ready", str(ready)]
with subprocess.Popen(args, cwd=tmp, env=env) as process:
    decoder_pid = None
    try:
        deadline = time.monotonic() + 60
        while time.monotonic() < deadline and process.poll() is None:
            if pidfile.exists():
                try:
                    decoder_pid = int(pidfile.read_text())
                    cmdline = pathlib.Path(f"/proc/{decoder_pid}/cmdline").read_bytes().split(b"\0")
                    decoder_env = pathlib.Path(f"/proc/{decoder_pid}/environ").read_bytes().split(b"\0")
                    if os.fsencode(real_jt9) in cmdline and os.fsencode(f"TDIGI_CLOSE_PRELOAD={preload}") in decoder_env:
                        workdirs = list(close_tmp.glob("tdigi-jt9-*"))
                        assert len(workdirs) == 1 and list(workdirs[0].glob("*.wav")), workdirs
                        break
                except (FileNotFoundError, ProcessLookupError, ValueError):
                    pass
            time.sleep(0.005)
        else:
            raise AssertionError("Did not observe a running real jt9 child")
        ready.touch()
        assert process.wait(timeout=10) == 0, "Window close failed"
        observed = json.loads(report.read_text())
        assert observed["phase"] == "running" and observed["state"]["phase"] == "running", observed
        assert all(b["disabled"] and b["hits"] for b in observed["layout"]["bands"]), observed["layout"]["bands"]
        assert observed["layout"]["replayClickIgnored"]
        assert observed["state"]["counters"]["capturedSamples"] > 0, observed
        assert observed["state"]["counters"]["slotsDecoded"] == 0, observed
        assert not pathlib.Path(f"/proc/{decoder_pid}").exists(), "jt9 leaked after close"
        assert not list(close_tmp.glob("tdigi-jt9-*")), "decoder temp directory leaked"
        print("Active close observation:", report)
    finally:
        if process.poll() is None:
            process.kill()
            process.wait()
        if decoder_pid is not None:
            # Only clean up our exact scratch decoder, never a system receiver.
            try:
                decoder_env = pathlib.Path(f"/proc/{decoder_pid}/environ").read_bytes().split(b"\0")
                if os.fsencode(f"TDIGI_CLOSE_PRELOAD={preload}") in decoder_env:
                    os.kill(decoder_pid, signal.SIGKILL)
            except (FileNotFoundError, ProcessLookupError):
                pass

subprocess.run([sys.executable, "scripts/smoke-settings.py", app, str(tmp), str(out)],check=True)
PY
