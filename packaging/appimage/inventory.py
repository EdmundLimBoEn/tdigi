#!/usr/bin/env python3
"""Generate native notices and corresponding-source packs from the final AppDir."""
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile

from ubuntu_inputs import fetch_all, load

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from notices import PROFILES, VAIL_NOTICE, WS_NAME, WS_VERSION, ws_copyright
from reproducible_tar import archive_tree


def sha(path):
    h = hashlib.sha256()
    with path.open("rb") as stream:
        for block in iter(lambda: stream.read(1024 * 1024), b""):
            h.update(block)
    return h.hexdigest()


def run(*args):
    return subprocess.check_output(args, text=True, stderr=subprocess.DEVNULL).strip()


def build_id(path):
    result = subprocess.run(["readelf", "-n", path], capture_output=True, text=True)
    match = re.search(r"Build ID: ([a-f0-9]+)", result.stdout)
    return match[1] if match else None


def find_owner(path):
    # dpkg tracks the pre-usrmerge spelling for some files.
    for file in [path, path.resolve()]:
        spellings = [str(file)]
        if str(file).startswith("/usr/"):
            spellings += [str(file)[4:]]
        for value in spellings:
            try:
                return run("dpkg-query", "-S", value).splitlines()[0].rsplit(": ", 1)[0]
            except subprocess.CalledProcessError:
                continue
    raise RuntimeError(f"No package owner for {path}")


def file_origin(relative, file, private_origins):
    prefix = "usr/lib/TDIGI/decoders/ws/"
    if relative == "usr/bin/bwrap.real":
        assert sha(file) == sha(Path("/usr/bin/bwrap"))
        return Path("/usr/bin/bwrap")
    if relative.startswith(prefix) and relative[len(prefix):] in private_origins:
        return Path(private_origins[relative[len(prefix):]])
    candidates = [Path("/" + relative)]
    if relative.startswith("usr/lib/"):
        candidates += [Path("/usr/lib/x86_64-linux-gnu/" + relative[len("usr/lib/"):]),
                       Path("/usr/lib/x86_64-linux-gnu/" + file.name),
                       Path("/lib/x86_64-linux-gnu/" + file.name)]
    digest = sha(file)
    bid = build_id(file) if elf(file) else None
    for candidate in candidates:
        if candidate.is_file() and (sha(candidate) == digest or (bid and build_id(candidate) == bid)):
            return candidate
    raise RuntimeError(f"No corroborated origin for {relative}")


def elf(path):
    with path.open("rb") as f:
        return f.read(4) == b"\x7fELF"


def check_abi(file):
    if not elf(file):
        return
    output = subprocess.check_output(["readelf", "--version-info", file], text=True)
    if "Version needs section" in output:
        versions = re.findall(r"Name: GLIBC_(\d+)\.(\d+)", output.split("Version needs section")[-1])
        assert all(tuple(map(int, version)) <= (2, 35) for version in versions), (file, versions)
    assert not re.match(r"(libc\.so|libm\.so|libmvec\.so|libpthread\.so|libdl\.so|librt\.so|ld-linux|.*_dri\.so|libGLX_mesa\.so|libEGL_mesa\.so)", file.name), file


def package_record(package, licenses, packages):
    if package in packages:
        return packages[package]
    binary, version, source, source_version = run(
        "dpkg-query", "-W", "-f=${binary:Package}\t${Version}\t${source:Package}\t${source:Version}", package
    ).split("\t")
    assert source and source_version
    copyright = Path("/usr/share/doc") / binary.split(":")[0] / "copyright"
    assert copyright.is_file(), copyright
    notice = licenses / binary.replace(":", "_") / "copyright"
    notice.parent.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(copyright, notice)
    record = dict(package=binary, version=version, source=source, source_version=source_version,
                  license_text=notice.relative_to(licenses.parent).as_posix())
    packages[package] = record
    return record


def native_source_pack(out, packages):
    source_lock = load("ubuntu-sources.lock.json")
    binary_lock = load("ubuntu-packages.lock.json")
    sources = {}
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        for record in sorted(packages.values(), key=lambda value: (value["source"], value["source_version"])):
            spec = f"{record['source']}={record['source_version']}"
            if spec in sources:
                continue
            assert spec in source_lock, f"Unpinned corresponding source: {spec}"
            path = root / record["source"]
            path.mkdir()
            entries = source_lock[spec]["files"]
            fetched = fetch_all(entries, "/cache/ubuntu-sources", binary_lock["snapshot_fallback"], workers=4)
            for file in fetched:
                shutil.copyfile(file, path / file.name)
            sources[spec] = {file.relative_to(root).as_posix(): sha(file) for file in sorted(path.iterdir())}
        archive_tree(out / "ubuntu-native-source.tar", root)
    return sources


def copy_release_sources(out, licenses):
    root = Path(__file__).resolve().parent
    entries = json.loads((root / "source-tools.lock.json").read_text())
    with tempfile.TemporaryDirectory() as tmp:
        path = Path(tmp)
        for name, entry in entries.items():
            file = path / name
            args = ["-fL", "--retry", "3", "--max-time", "600", "-o", file, entry["url"]]
            result = subprocess.run(["curl", *args])
            # curl's --retry skips HTTP/2 framing and stream errors.
            if result.returncode in (16, 92):
                file.unlink(missing_ok=True)
                result = subprocess.run(["curl", "--http1.1", *args])
            result.check_returncode()
            assert sha(file) == entry["sha256"], name
            with tarfile.open(file) as release:
                for suffix in entry["license_files"]:
                    matches = [member for member in release.getmembers()
                               if member.name.split("/", 1)[-1] == suffix]
                    assert len(matches) == 1, (name, suffix)
                    notice = licenses / file.stem / Path(suffix).name
                    notice.parent.mkdir(parents=True, exist_ok=True)
                    notice.write_bytes(release.extractfile(matches[0]).read())
        archive_tree(out / "appimage-tools-source.tar", path)
    return entries


def compiled_decoder_inputs(build, licenses, packages):
    # The dynamic ELF walk cannot find header-only Boost or members of static
    # system archives. Correlate CRC compilation dependencies with the link map.
    link_map = (build / "jt9.map").read_text()
    assert "crc14.cpp.o" in link_map, "CRC object missing from jt9 link map"
    dependencies = run("ninja", "-C", str(build), "-t", "deps", "CMakeFiles/ws_decoder.dir/lib/crc14.cpp.o")
    headers = sorted(set(re.findall(r"^\s+(/usr/include/boost/[^\s]+)$", dependencies, re.M)))
    assert "/usr/include/boost/crc.hpp" in headers, "Missing Boost CRC compile dependency"
    static_archives = sorted(set(re.findall(r"^(/[^\s(]+\.a)\(", link_map, re.M)))
    inputs = {}
    for filename in headers + static_archives:
        path = Path(filename)
        assert path.is_file(), filename
        inputs[filename] = package_record(find_owner(path), licenses, packages) | {"sha256": sha(path)}
    return inputs


def main(appdir, origins_path, out, build):
    private_origins = json.loads(origins_path.read_text())
    licenses = out / "licenses"
    licenses.mkdir(exist_ok=True)
    shutil.copytree(out.parent / "runtime-licenses", licenses / "appimage-runtime", dirs_exist_ok=True)
    with tarfile.open(out / "ws-decoder-source.tar.gz") as archive:
        attribution = archive.extractfile("source/doc/common/license.adoc").read()
        for member in archive.getmembers():
            if member.isfile() and (member.name == "source/doc/common/license.adoc" or Path(member.name).name in {"COPYING", "COPYING.outer", "AUTHORS", "README"}):
                dst = licenses / "WS" / Path(member.name).name
                dst.parent.mkdir(parents=True, exist_ok=True)
                dst.write_bytes(archive.extractfile(member).read())
    assert (licenses / "WS" / "COPYING").is_file()
    shutil.copytree("/usr/share/common-licenses", licenses / "common", dirs_exist_ok=True, symlinks=False)
    files, packages = {}, {}
    for file in sorted(appdir.rglob("*")):
        relative = file.relative_to(appdir).as_posix()
        if file.is_symlink():
            assert file.resolve(strict=True).is_relative_to(appdir), relative
            files[relative] = dict(symlink=str(file.readlink()))
            continue
        if not file.is_file():
            continue
        item = dict(sha256=sha(file), bytes=file.stat().st_size)
        files[relative] = item
        check_abi(file)
        if relative in {"AppRun", "AppRun.wrapped"}:
            if elf(file):
                assert item["sha256"] == load("tools.lock.json")["AppRun-x86_64"]["sha256"], relative
                item["source_asset"] = "appimage-tools-source.tar:apprun.tar.gz"
            else:
                assert relative == "AppRun" and "autogenerated by linuxdeploy" in file.read_text(), relative
                item["source_asset"] = "appimage-tools-source.tar:linuxdeploy.tar.gz"
                item["generated"] = "linuxdeploy wrapper sourcing the GTK AppRun hook"
        elif (relative in {"usr/bin/tdigi-desktop", "usr/bin/bwrap", "TDIGI.png", "TDIGI.desktop",
                          "usr/share/applications/TDIGI.desktop", "usr/share/doc/TDIGI/changelog.gz",
                          "usr/lib/TDIGI/LICENSE", "usr/lib/TDIGI/RUST-NOTICES.html",
                          "usr/lib/TDIGI/THIRD-PARTY-NOTICES.md"}
              or (relative.startswith("usr/share/icons/") and file.name in {"TDIGI.png", "tdigi-desktop.png"})):
            item["source_asset"] = "tdigi-source.tar.gz"
        elif relative == "usr/lib/TDIGI/decoders/ws/jt9":
            item["source_asset"] = "ws-decoder-source.tar.gz"
        elif relative == "usr/bin/tdigi-gst-env":
            item["source_asset"] = "tdigi-source.tar.gz"
            item["generated"] = "AppRun.wrapped GST system paths limited to bundled plugin directories"
        elif relative.startswith("apprun-hooks/") or file.name in {"giomodule.cache", "loaders.cache", "immodules.cache", "gschemas.compiled"}:
            item["source_asset"] = "appimage-tools-source.tar:tauri.tar.gz"
            item["generated"] = "Tauri GTK hook (including TDIGI sandbox-helper bind in tdigi-source.tar.gz) or package cache generator"
        else:
            origin = file_origin(relative, file, private_origins)
            owner = find_owner(origin)
            item.update(package_record(owner, licenses, packages))
            item.update(upstream_path=str(origin), upstream_sha256=sha(origin), build_id=build_id(file))
            if item["sha256"] != item["upstream_sha256"]:
                item["transformation"] = (
                    "Selective WebKit helper relocation preserving host sandbox binds (relocate-webkit.py)"
                    if file.name == "libwebkit2gtk-4.1.so.0"
                    else "Tauri linuxdeploy/GTK relocation or private decoder RUNPATH"
                )
    compiled_inputs = compiled_decoder_inputs(build, licenses, packages)
    native_sources = native_source_pack(out, packages)
    tools_sources = copy_release_sources(out, licenses)
    ws = json.loads((Path(__file__).resolve().parents[1] / "ws/inputs.lock.json").read_text())["source"]
    ws_url = "https://sourceforge.net/projects/wsjt-x-improved/files/WS_v3.2.0/" + ws["path"] + "/download"
    native_notices = [
        "# TDIGI AppImage third-party notices",
        "", VAIL_NOTICE,
        "",
        f"The receive-only decoder is derived from {WS_NAME}",
        f"{WS_VERSION}, GPL-3.0-or-later. SuperFox and unresolved Numerical Recipes",
        "code are excluded; see the exact source and patches in ws-decoder-source.tar.gz.",
        "Upstream: https://wsjt-x-improved.sourceforge.io/",
        f"Pinned original source: {ws_url}",
        f"Original source SHA-256: {ws['sha256']}. TDIGI supplies the audited file-only source archive, not the mixed upstream distribution.",
        "",
        ws_copyright(attribution),
        "",
        f"The matching {PROFILES['appimage']} artifact for revision {os.environ['TDIGI_SOURCE_SHA']}",
        "is available at https://github.com/EdmundLimBoEn/tdigi/actions.",
        "The same downloadable CI artifact contains the corresponding sources for",
        "the binary, including native Ubuntu source packages and the locked Rust sources.",
        "Keep these files alongside the binary for as long as the binary is distributed.",
        "For public release distribution use durable source assets with equivalent access.",
        "Individual package copyright/licence notices are in licenses/; common licence",
        "texts are in licenses/common/. Replace compatible LGPL libraries in the extracted",
        "AppDir; use the packaging/appimage scripts in tdigi-source.tar.gz to repack it.",
        "",
        "| Native package | Version | Corresponding source |",
        "|---|---|---|",
    ]
    for package in sorted(packages.values(), key=lambda p: p["package"]):
        native_notices.append(f"| {package['package']} | {package['version']} | {package['source']} {package['source_version']} |")
    if all(os.environ.get(key) for key in ("GITHUB_SERVER_URL", "GITHUB_REPOSITORY", "GITHUB_RUN_ID")):
        run_url = f"{os.environ['GITHUB_SERVER_URL']}/{os.environ['GITHUB_REPOSITORY']}/actions/runs/{os.environ['GITHUB_RUN_ID']}"
        (out / "ci-run.txt").write_text(f"Matching CI source and AppImage artifact: {run_url}\n")
    else:
        run_url = None
    native_notices += ["", "AppRun, the embedded AppImage runtime, and Tauri-generated hooks:",
                       "see appimage-tools-source.tar, appimage-runtime-source.tar.gz and source-index.json."]
    (out / "THIRD-PARTY-NOTICES.md").write_text("\n".join(native_notices) + "\n")
    index = dict(profile="appimage", archive_snapshot=load("ubuntu-packages.lock.json")["snapshot_fallback"],
                 signed_release_indexes=load("ubuntu-packages.lock.json")["signed_release_indexes"],
                 files=files, native_sources=native_sources, tools_sources=tools_sources,
                 runtime_source={"archive": "appimage-runtime-source.tar.gz", "sha256": sha(out / "appimage-runtime-source.tar.gz"),
                                 "binary_sha256": sha(out.parent / "runtime-x86_64"),
                                 "transformation": "Output plugin embeds the rebuilt runtime and fills type-2 digest metadata"},
                 source_revision=os.environ["TDIGI_SOURCE_SHA"],
                 artifact=PROFILES["appimage"], compiled_decoder_inputs=compiled_inputs,
                 source_assets={file.name: sha(file) for file in sorted(out.glob("*source.tar*"))},
                 generated=["THIRD-PARTY-NOTICES.md", "source-index.json", "licenses/"])
    (out / "source-index.json").write_text(json.dumps(index, indent=2, sort_keys=True) + "\n")


if __name__ == "__main__":
    main(*(Path(argument).resolve() for argument in sys.argv[1:]))
