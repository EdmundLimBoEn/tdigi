"""Exercise both installed binaries without the SDK or any radio on PATH."""
import os
from pathlib import Path
import subprocess
import sys
import tempfile


def check(exe, env, status, *expected):
    result = subprocess.run([exe, "--soapy-diagnostics"], env=env, capture_output=True,
                            timeout=30, encoding="utf-8", errors="replace")
    print(exe, result.stdout, result.stderr, flush=True)
    if result.returncode != status or any(s not in result.stdout for s in expected):
        raise RuntimeError(f"{exe} exited {result.returncode}, expected {status} and {expected}")


def isolated_env():
    env = os.environ.copy()
    env["PATH"] = str(Path(env["SYSTEMROOT"]) / "System32")
    env.pop("SOAPY_SDR_ROOT", None)
    env.pop("SOAPY_SDR_PLUGIN_PATH", None)
    return env


def main(install):
    sdk = Path(os.environ["RUNNER_TEMP"]) / "soapy-sdk"
    env = isolated_env()
    dll = install / "soapy/bin/SoapySDR.dll"
    if dll.read_bytes() != (sdk / "bin/SoapySDR.dll").read_bytes():
        raise ValueError("installed SoapySDR.dll differs from verified build")
    programs = [install / name for name in ("tdigi.exe", "tdigi-desktop.exe")]
    with tempfile.TemporaryDirectory() as scratch:
        plugins = dict(env, SOAPY_SDR_PLUGIN_PATH=str(sdk / "modules"),
                       TDIGI_TEST_SOAPY_DIR=scratch)
        for exe in programs:
            check(exe, env, 0, "(ABI 0.8)", "no modules found")
            check(exe, plugins, 0, "fixtureSupport.dll: loaded", "device: driver=tdigi_fixture")
        hidden = dll.rename(dll.with_suffix(".disabled"))
        try:
            for exe in programs:
                check(exe, env, 1, "SoapySDR library: not found")
                check(exe, dict(plugins, SOAPY_SDR_ROOT=str(sdk)), 0,
                      "fixtureSupport.dll: loaded", "device: driver=tdigi_fixture")
        finally:
            hidden.rename(dll)


if __name__ == "__main__":
    main(Path(sys.argv[1]))
