"""Acceptance test of the actual NSIS-installed decoder with an OS-only PATH."""
import argparse
import csv
import ctypes
import importlib
import json
import os
from pathlib import Path
import re
import shutil
import struct
import subprocess
import wave

stage = importlib.import_module("stage-decoder")


def report_run(exe, cwd, wav, env):
    # Avoid an interactive loader error dialog on the mutation run.
    command = [str(exe), "-8", "-p", "15", "-m", "1", "-d", "2", "-w", "0",
               "-a", ".", "-t", ".", wav.name]
    result = subprocess.run(command, cwd=cwd, env=env, capture_output=True,
                            text=True, errors="replace", timeout=45)
    stdout = result.stdout + result.stderr
    rows = []
    for line in result.stdout.splitlines():
        match = re.match(r"^\s*(\d{6})\s+(-?\d+)\s+(-?\d+\.\d+)\s+(\d+)\s+~\s+(.*?)\s*$", line)
        if match:
            time, snr, dt, df, message = match.groups()
            message = re.sub(r"\s+a\d\s*$", "", message).strip()
            rows.append({"time":time,"snr":int(snr),"dt":float(dt),"df":int(df),"message":message})
    return {"exit":result.returncode & 0xffffffff, "stdout":stdout,"rows":rows}


def make_wav(sim, folder, env):
    signals = []
    commands = []
    for name, message, tone in (("u1", "CQ K1ABC FN42", "1200"), ("u2", "K1ABC W9XYZ -12", "2200")):
        cwd = folder / name
        cwd.mkdir()
        args = [str(sim), message, tone, "0", "0", "0", "1", "99"]
        subprocess.run(args, cwd=cwd, env=env, check=True, capture_output=True, timeout=30)
        with wave.open(str(cwd / "000000_000001.wav"), "rb") as src:
            assert src.getnchannels() == 1 and src.getframerate() == 12000
            assert src.getsampwidth() == 2 and src.getnframes() == 180000
            signals.append(struct.unpack("<180000h", src.readframes(180000)))
        commands.append(args)
    dst = folder / "261204_120000.wav"
    with wave.open(str(dst), "wb") as out:
        out.setparams((1, 2, 12000, 180000, "NONE", ""))
        out.writeframes(struct.pack("<180000h", *(int(.22 * a + .16 * b)
                        for a, b in zip(*signals))))
    return dst, commands


def assert_golden(result, expected):
    if result["exit"] != 0:
        raise RuntimeError(f"Installed decoder exit failure: {result}")
    if len(result["rows"]) != len(expected):
        raise RuntimeError(f"Expected exactly {len(expected)} independent fixture decodes: {result}")
    for row in expected:
        matching = [r for r in result["rows"] if r["message"] == row["message"]]
        if len(matching) != 1 or abs(matching[0]["df"] - int(row["df_hz"])) > 4:
            raise RuntimeError(f"Incorrect golden decode {row}: {result}")
        if matching[0]["time"] != "120000" or abs(matching[0]["dt"]) > .3:
            raise RuntimeError(f"Incorrect decode slot/DT: {matching[0]}")
    if "<DecodeFinished>" not in result["stdout"]:
        raise RuntimeError("Missing completion record")


def check_absent_external(env):
    import winreg
    if shutil.which("jt9.exe", path=env["PATH"]) or shutil.which("ft8sim.exe", path=env["PATH"]):
        raise RuntimeError("External WS/WSJT-X decoder is available")
    roots = [Path("C:/WS/3.2.0"), Path("C:/WSJT/wsjtx"),
             Path.home() / "Documents" / "WS" / "3.2.0"]
    try:
        with winreg.OpenKey(winreg.HKEY_CURRENT_USER,
                            r"Software\Microsoft\Windows\CurrentVersion\Explorer\User Shell Folders") as key:
            documents, _ = winreg.QueryValueEx(key, "Personal")
            roots.append(Path(winreg.ExpandEnvironmentStrings(documents)) / "WS" / "3.2.0")
    except FileNotFoundError:
        pass
    for key in ("ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"):
        if env.get(key.upper()):
            root = Path(env[key.upper()])
            roots.extend(root / suffix for suffix in ("wsjtx", "WSJT/wsjtx", "Programs/wsjtx"))
    for hive in (winreg.HKEY_CURRENT_USER, winreg.HKEY_LOCAL_MACHINE):
        for view in (winreg.KEY_WOW64_32KEY, winreg.KEY_WOW64_64KEY):
            for suffix, value in (("WS", "LastInstallDir"), ("WS 3.2.0", "")):
                try:
                    with winreg.OpenKey(hive, "Software\\Uwe Risse, DG2YCB\\" + suffix,
                                        0, winreg.KEY_READ | view) as key:
                        root, _ = winreg.QueryValueEx(key, value)
                        roots.append(Path(winreg.ExpandEnvironmentStrings(root)))
                except FileNotFoundError:
                    pass
    for root in roots:
        if (root / "bin" / "jt9.exe").is_file():
            raise RuntimeError(f"External decoder found in default install location: {root}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check-external-only", action="store_true")
    for arg in ("install", "fixture", "simulator", "reference", "report"):
        parser.add_argument(f"--{arg}", type=Path)
    args = parser.parse_args()
    env = {key.upper(): value for key, value in os.environ.items()}
    env["PATH"] = os.pathsep.join([str(Path(env["SYSTEMROOT"]) / "System32"), env["SYSTEMROOT"]])
    for key in ("TDIGI_JT9", "TDIGI_FT8SIM", "TDIGI_WS_REFERENCE", "TDIGI_FIXTURE_DIR"):
        env.pop(key, None)
    check_absent_external(env)
    if args.check_external_only:
        print("No external WS/WSJT-X in OS PATH or standard locations")
        return
    if not all((args.install, args.fixture, args.simulator, args.reference, args.report)):
        parser.error("All install, fixture, simulator, reference and report paths are required")
    ctypes.windll.kernel32.SetErrorMode(0x0001 | 0x0002 | 0x8000)
    decoder = args.install / "decoders" / "ws"
    manifest = json.loads((args.install / "source-index.json").read_text(encoding="utf-8"))
    expected_files = {item["name"].lower(): item for item in manifest["files"]}
    actual = {p.name.lower(): p for p in decoder.iterdir() if p.is_file()}
    if set(actual) != set(expected_files) or len(list(decoder.iterdir())) != len(actual):
        raise RuntimeError(f"Installed decoder tree mismatch: {actual.keys()} != {expected_files.keys()}")
    for name, file in actual.items():
        stage.verify(file, expected_files[name])
        if stage.imports(file) != expected_files[name]["imports"]:
            raise RuntimeError(f"Installed PE graph mismatch: {file}")
    for path in args.install.rglob("*"):
        if path.is_file() and path.name.lower() in expected_files and path.parent != decoder:
            raise RuntimeError(f"Unexpected duplicate runtime PE outside decoder directory: {path}")
    for name in ("LICENSE", "RUST-NOTICES.html", "THIRD-PARTY-NOTICES.md", "source-index.json"):
        if not (args.install / name).is_file():
            raise RuntimeError(f"Missing installed notice: {name}")
    for name in ("ws/COPYING", "ws/AUTHORS", "fftw/COPYING", "fftw/COPYRIGHT"):
        if not (args.install / "licenses" / name).is_file():
            raise RuntimeError(f"Missing installed component notice: {name}")
    args.fixture.mkdir()
    wav, commands = make_wav(args.simulator, args.fixture, env)
    exe = decoder / "jt9.exe"
    oracle_path = stage.REPO / "crates" / "tdigi-cli" / "tests" / "data" / "expected.tsv"
    with oracle_path.open(newline="") as source:
        expected = [r for r in csv.DictReader(source, delimiter="\t") if r["sideband"] == "usb"]

    def decode(label, executable):
        cwd = args.fixture / label
        cwd.mkdir()
        shutil.copy2(wav, cwd / wav.name)
        return report_run(executable, cwd, cwd / wav.name, env)

    stock = decode("reference", args.reference)
    positive = decode("installed", exe)
    assert_golden(stock, expected)
    assert_golden(positive, expected)
    for row in stock["rows"]:
        candidate = next(r for r in positive["rows"] if r["message"] == row["message"])
        if (abs(row["snr"] - candidate["snr"]) > 2 or
                abs(row["dt"] - candidate["dt"]) > .100001 or abs(row["df"] - candidate["df"]) > 4):
            raise RuntimeError(f"Decoder reference parity failed: {row} vs {candidate}")
    mutant = args.fixture / "mutated-decoder"
    shutil.copytree(decoder, mutant)
    required_dll = mutant / "libfftw3f-3.dll"
    if not required_dll.is_file() or not any(required_dll.name in r["imports"] for r in expected_files.values()):
        raise RuntimeError("The selected mutation DLL is not a required PE dependency")
    required_dll.unlink()
    negative = decode("missing-fftw", mutant / "jt9.exe")
    if negative["exit"] != 0xC0000135 or negative["rows"]:
        raise RuntimeError(f"Expected missing-DLL loader failure with no decoded rows: {negative}")
    shutil.copy2(decoder / required_dll.name, required_dll)
    restored = decode("restored-fftw", mutant / "jt9.exe")
    assert_golden(restored, expected)
    report = {
        "installed": str(exe.resolve()),
        "path": env["PATH"],
        "fixture": {"sha256":stage.digest(wav), "bytes":wav.stat().st_size,
                    "simulatorSha256":stage.digest(args.simulator), "commands":commands},
        "reference": stock,
        "positive": positive,
        "mutation": {"removed":required_dll.name, **negative},
        "restored": restored,
        "tolerance":{"snrDb":2,"dtSeconds":.1,"dfHz":4},
    }
    args.report.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
    print(f"Installed decoder verified: {exe}")
    print(f"Missing DLL mutation exited 0x{negative['exit']:08x} with zero rows; restoring DLL passed.")


if __name__ == "__main__":
    main()
