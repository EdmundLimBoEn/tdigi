"""Build the x64 MSVC runtime from verified source. Never package the test plugin."""
import hashlib
import os
from pathlib import Path
import shutil
import subprocess
import tarfile
import tempfile

HERE = Path(__file__).resolve().parent
STAGE = HERE.parent / "generated/windows"
VERSION = "0.8.1"
URL = f"https://codeload.github.com/pothosware/SoapySDR/tar.gz/refs/tags/soapy-sdr-{VERSION}"
DIGEST = "a508083875ed75d1090c24f88abef9895ad65f0f1b54e96d74094478f0c400e6"


def unpack(archive, dest):
    if hashlib.sha256(archive.read_bytes()).hexdigest() != DIGEST:
        raise ValueError("SoapySDR source SHA-256 mismatch")
    with tarfile.open(archive) as source:
        source.extractall(dest, filter="data")
    return dest / f"SoapySDR-soapy-sdr-{VERSION}"


def build(src, build_dir, prefix, *flags):
    subprocess.run(["cmake", "-S", src, "-B", build_dir, "-A", "x64",
                    "-DCMAKE_POLICY_VERSION_MINIMUM=3.5", f"-DCMAKE_INSTALL_PREFIX={prefix}",
                    *flags], check=True)
    subprocess.run(["cmake", "--build", build_dir, "--config", "Release",
                    "--target", "install", "--parallel", "2"], check=True)


def stage(src, sdk, dest):
    shutil.copyfile(sdk / "bin/SoapySDR.dll", dest / "SoapySDR.dll")
    shutil.copyfile(src / "LICENSE_1_0.txt", dest / "licenses/SoapySDR.txt")
    with (dest / "THIRD-PARTY-NOTICES.md").open("a", encoding="utf-8") as out:
        out.write(f"\n## SoapySDR {VERSION}\n\nBoost Software License 1.0 "
                  f"(licenses/SoapySDR.txt). [Source]({URL}), SHA-256 `{DIGEST}`. "
                  "Receiver modules and their drivers are installed separately.\n")


def main():
    temp = Path(os.environ["RUNNER_TEMP"])
    sdk = temp / "soapy-sdk"
    archive = STAGE / f"source/SoapySDR-{VERSION}.tar.gz"
    subprocess.run(["curl.exe", "-fL", "--retry", "3", "-o", archive, URL], check=True)
    with tempfile.TemporaryDirectory(dir=temp) as scratch:
        work = Path(scratch)
        src = unpack(archive, work)
        build(src, work / "runtime", sdk, "-DENABLE_APPS=OFF", "-DENABLE_TESTS=OFF",
              "-DENABLE_DOCS=OFF", "-DENABLE_PYTHON=OFF", "-DENABLE_PYTHON3=OFF")
        build(HERE, work / "fixture", sdk, f"-DCMAKE_PREFIX_PATH={sdk}")
        stage(src, sdk, STAGE)
    # soapysdr-sys probes PATH for bin/SoapySDR.dll with sibling include and lib.
    with open(os.environ["GITHUB_PATH"], "a", encoding="utf-8") as out:
        print(sdk / "bin", file=out)


if __name__ == "__main__":
    main()
