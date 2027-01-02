"""Build the WS file decoder in a private, locked UCRT64 toolchain on Windows.

Only the reviewed PE import closure is copied into Tauri's resource stage.
The original WS binaries are kept in a separate runner scratch directory.
"""
import argparse
import concurrent.futures
from contextlib import contextmanager
import hashlib
import io
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile

import pefile

HERE = Path(__file__).resolve().parent
REPO = HERE.parent.parent
sys.path.insert(0, str(HERE.parent))
WS = HERE.parent / "ws"
LOCK = json.loads((HERE / "msys2.lock.json").read_text())
POLICY = json.loads((HERE / "decoder-policy.json").read_text())
PREFIX = "mingw-w64-ucrt-x86_64-"
TAR = Path(os.environ["SystemRoot"]) / "System32" / "tar.exe" if os.name == "nt" else "tar"


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def verify(path, item):
    if not path.is_file() or path.stat().st_size != item["bytes"] or digest(path) != item["sha256"]:
        raise RuntimeError(f"Size or SHA-256 mismatch: {path}")


def fetch(base, name, item, cache, offline=False):
    path = cache / name
    if path.exists():
        verify(path, item)
        return path
    if offline:
        raise RuntimeError(f"Offline rebuild requires the pinned cached archive: {name}")
    cache.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=cache) as scratch:
        partial = Path(scratch) / name
        run(["curl.exe", "-fL", "--retry", "3", "--connect-timeout", "30", "--max-time", "900",
             "-o", partial, base + name])
        verify(partial, item)
        os.replace(partial, path)
    return path


def run(args, **kwargs):
    return subprocess.run([str(a) for a in args], check=True, **kwargs)


def record_test(args, report, env=None):
    result = subprocess.run([str(a) for a in args], env=env,
                            stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
    report.write_bytes(result.stdout)
    sys.stdout.buffer.write(result.stdout)
    sys.stdout.buffer.flush()
    result.check_returncode()


def tar_contents(archive):
    return run([TAR, "-tf", archive], stdout=subprocess.PIPE, text=True).stdout.splitlines()


def tar_member(archive, member):
    return run([TAR, "-xOf", archive, member], stdout=subprocess.PIPE).stdout


def imports(path):
    with pefile.PE(str(path), fast_load=True) as pe:
        if pe.FILE_HEADER.Machine != 0x8664 or pe.OPTIONAL_HEADER.Magic != 0x20B:
            raise RuntimeError(f"{path}: expected AMD64 PE32+")
        pe.parse_data_directories(directories=[
            pefile.DIRECTORY_ENTRY["IMAGE_DIRECTORY_ENTRY_IMPORT"],
            pefile.DIRECTORY_ENTRY["IMAGE_DIRECTORY_ENTRY_DELAY_IMPORT"],
        ])
        return sorted({
            entry.dll.decode("ascii").lower()
            for table in ("DIRECTORY_ENTRY_IMPORT", "DIRECTORY_ENTRY_DELAY_IMPORT")
            for entry in getattr(pe, table, [])
        })


def assert_system_dll(name):
    if not (Path(os.environ["SystemRoot"]) / "System32" / name).is_file():
        raise RuntimeError(f"Required Windows system DLL unavailable: {name}")


def stage_reference(cache, root):
    spec = json.loads((HERE / "reference-manifest.json").read_text())
    archive = Path(run([sys.executable, WS / "fetch.py", "--cache", cache, "windows"],
                       stdout=subprocess.PIPE, text=True).stdout.strip())
    if digest(archive) != spec["installerSha256"]:
        raise RuntimeError("Pinned WS reference installer mismatch")
    root.mkdir()
    files = {i["name"].lower(): i for i in spec["files"]}
    seven_zip = Path(os.environ["ProgramFiles"]) / "7-Zip" / "7z.exe"
    run([seven_zip, "e", "-tNsis", "-y", f"-o{root}", archive,
         *[f"bin/{i['name']}" for i in files.values()]])
    if {p.name.lower() for p in root.iterdir()} != files.keys():
        raise RuntimeError("Unexpected files in private stock reference stage")
    system = set()
    for item in files.values():
        path = root / item["name"]
        verify(path, item)
        seen = imports(path)
        if seen != item["imports"]:
            raise RuntimeError(f"Stock WS import graph changed: {path}")
        system.update(set(seen) - files.keys())
    if system != set(spec["systemImports"]):
        raise RuntimeError("Unexpected system imports in pinned WS reference")
    for name in system:
        assert_system_dll(name)
    return root / "jt9.exe", root / "ft8sim.exe"


def extract_toolchain(cache, dest, offline=False):
    packages = LOCK["packages"]
    dest.mkdir()
    with concurrent.futures.ThreadPoolExecutor(max_workers=6) as executor:
        archives = list(executor.map(
            lambda p: fetch(LOCK["binaryBaseUrl"], p["filename"], p, cache, offline), packages
        ))
    owners = {}
    for p, archive in zip(packages, archives):
        members = tar_contents(archive)
        for member in members:
            key = member.casefold()
            if not key.startswith("ucrt64/bin/") or not key.endswith(".dll"):
                continue
            name = Path(member).name.lower()
            if name in owners:
                raise RuntimeError(f"Duplicate package owner for DLL {name}")
            owners[name] = (p, archive, member)
        # Extract only the native UCRT64 prefix, not pacman metadata or hooks.
        if any(member.startswith("ucrt64/") for member in members):
            run([TAR, "-xf", archive, "-C", dest, "ucrt64"])
    return dest / "ucrt64", owners


def build(source, build_dir, root, env):
    bin_dir = root / "bin"
    run([bin_dir / "cmake.exe", "-S", source, "-B", build_dir, "-G", "Ninja",
         "-DCMAKE_BUILD_TYPE=Release", "-DTDIGI_BUILD_SIMULATORS=ON",
         "-DFETCHCONTENT_FULLY_DISCONNECTED=ON",
         f"-DPython3_EXECUTABLE={Path(sys.executable).as_posix()}",
         f"-DCMAKE_C_COMPILER={bin_dir / 'gcc.exe'}",
         f"-DCMAKE_CXX_COMPILER={bin_dir / 'g++.exe'}",
         f"-DCMAKE_Fortran_COMPILER={bin_dir / 'gfortran.exe'}",
         f"-DCMAKE_MAKE_PROGRAM={bin_dir / 'ninja.exe'}",
         f"-DCMAKE_PREFIX_PATH={root.as_posix()}"], env=env)
    run([bin_dir / "cmake.exe", "--build", build_dir, "--parallel"], env=env)
    run([bin_dir / "ctest.exe", "--test-dir", build_dir, "--output-on-failure"], env=env)


def build_environment(root):
    return dict(os.environ, PATH=str(root / "bin") + os.pathsep + os.environ["PATH"],
                SOURCE_DATE_EPOCH="1790208000", LC_ALL="C")


def rebuild_from_pack(archive, dest, root, env, build_dir=None):
    dest.mkdir()
    source = dest / "source"
    with tarfile.open(archive) as tar:
        tar.extractall(dest, filter="data")
    (dest / "ws-file-decoder").rename(source)
    build_dir = build_dir if build_dir is not None else dest / "build"
    build(source, build_dir, root, env)
    return build_dir


@contextmanager
def separate_build_drive(directory):
    """Exercise a distinct Windows drive letter without requiring another disk."""
    directory.mkdir()
    drive = next(
        (Path(f"{letter}:\\") for letter in reversed("DEFGHIJKLMNOPQRSTUVWXYZ")
         if not Path(f"{letter}:\\").exists()),
        None,
    )
    if drive is None:
        raise RuntimeError("No free drive letter for cross-drive rebuild")
    run(["subst.exe", drive.drive, directory])
    try:
        yield drive
    finally:
        run(["subst.exe", drive.drive, "/D"])


def stage_closure(exe, target, root, owners):
    target.mkdir(parents=True)
    pending = [exe.name.lower()]
    graph = {}
    while pending:
        name = pending.pop()
        if name in graph:
            continue
        if name == exe.name.lower():
            path, package, member = exe, None, None
        else:
            if name not in POLICY["runtimeFiles"] or name not in owners:
                raise RuntimeError(f"Unexpected bundled DLL: {name}")
            package, archive, member = owners[name]
            path = root / "bin" / name
            # Proof of package ownership stronger than resolving a PATH or pacman name:
            # compare the actual runtime bytes to the exact, hash-locked package member.
            if hashlib.sha256(tar_member(archive, member)).hexdigest() != digest(path):
                raise RuntimeError(f"Package member mismatch: {name}")
        deps = imports(path)
        shutil.copy2(path, target / path.name)
        record = {"name": path.name, "sha256": digest(path), "bytes": path.stat().st_size,
                  "imports": deps}
        if package is not None:
            record.update(package=package["name"], version=package["version"],
                          packageSha256=package["sha256"], packageMember=member,
                          packageUrl=LOCK["binaryBaseUrl"] + package["filename"],
                          license=package["license"], source=package["source"])
        else:
            record.update(source="ws-file-decoder-source.tar.gz", license=["GPL-3.0-or-later"])
        graph[name] = record
        for dep in deps:
            if dep in POLICY["systemImports"]:
                # API-set contracts are system aliases, not necessarily on-disk DLLs.
                if not dep.startswith(("api-ms-", "ext-ms-")):
                    assert_system_dll(dep)
            elif dep in POLICY["runtimeFiles"]:
                pending.append(dep)
            else:
                raise RuntimeError(f"Unreviewed import {dep} in {name}")
    system = sorted({dep for item in graph.values() for dep in item["imports"]} - graph.keys())
    if exe.name.lower() == "jt9.exe":
        if set(graph) != {"jt9.exe", *POLICY["runtimeFiles"]} or system != POLICY["systemImports"]:
            raise RuntimeError(f"Rebuilt PE closure differs from the measured pinned toolchain: {list(graph)}, {system}")
    return {"files": list(graph.values()), "systemImports": system}


def deliver_sources(source, root, cache, generated, graph):
    from notices import PROFILES, VAIL_NOTICE, WS_NAME, WS_VERSION, ws_copyright

    sources = generated / "source"
    sources.mkdir()
    licenses = generated / "licenses"
    licenses.mkdir()
    ws_licenses = licenses / "ws"
    ws_licenses.mkdir()
    for name in ("COPYING", "COPYING.outer", "AUTHORS"):
        file = source / name
        if not file.is_file():
            raise RuntimeError(f"Sanitized source is missing {name}")
        shutil.copy2(file, ws_licenses / name)
    attribution = (source / "doc/common/license.adoc").read_bytes()
    (ws_licenses / "license.adoc").write_bytes(attribution)
    if (source / "README").is_file():
        shutil.copy2(source / "README", ws_licenses)
    with tarfile.open(sources / "ws-file-decoder-source.tar.gz", "w:gz") as archive:
        archive.add(source, arcname="ws-file-decoder")
    package_names = {
        item["package"].removeprefix(PREFIX)
        for item in graph["files"] if "package" in item
    } | set(POLICY["staticSources"])
    packages = [p for p in LOCK["packages"] if p["name"].removeprefix(PREFIX) in package_names]
    selected_sources = sorted({p["source"] for p in packages})
    for name in selected_sources:
        if name not in LOCK["correspondingSources"]:
            raise RuntimeError(f"Missing locked corresponding source for {name}")
        path = fetch(LOCK["sourceBaseUrl"], name, LOCK["correspondingSources"][name], cache)
        shutil.copy2(path, sources / name)
    recipes = {}
    for name in selected_sources:
        archive = sources / name
        recipe = next(member for member in tar_contents(archive) if member.endswith("/PKGBUILD"))
        recipes[name] = hashlib.sha256(tar_member(archive, recipe)).hexdigest()
    for package in packages:
        record = tar_member(cache / package["filename"], ".BUILDINFO").decode("utf-8")
        recorded_hash = next(line.split(" = ", 1)[1] for line in record.splitlines()
                             if line.startswith("pkgbuild_sha256sum = "))
        if recorded_hash != recipes[package["source"]]:
            raise RuntimeError(f"PKGBUILD digest does not match binary package: {package['name']}")
    graph["packageRecipeSha256"] = recipes
    for package in packages:
        name = package["name"].removeprefix(PREFIX)
        package_license = root / "share" / "licenses" / name
        if package_license.is_dir():
            shutil.copytree(package_license, licenses / name)
        elif name != "fftw":
            raise RuntimeError(f"Missing licence texts for {package['name']}")
    # The FFTW binary package contains no license directory; take the actual
    # GPL text and copyright notice from its exact source in the recipe archive.
    fftw = next(p for p in packages if p["name"] == PREFIX + "fftw")
    fftw_archive = sources / fftw["source"]
    upstream = next(n for n in tar_contents(fftw_archive) if n.endswith(".tar.gz"))
    (licenses / "fftw").mkdir()
    with tarfile.open(fileobj=io.BytesIO(tar_member(fftw_archive, upstream)), mode="r:gz") as tar:
        for name in ("COPYING", "COPYRIGHT"):
            member = next(m for m in tar if Path(m.name).name == name and len(Path(m.name).parts) == 2)
            (licenses / "fftw" / name).write_bytes(tar.extractfile(member).read())
    if "libquadmath" in package_names:
        # The library-level LGPL grant doesn't capture every math routine's
        # additional permissive copyright and attribution conditions.
        gcc = next(p for p in packages if p["name"] == PREFIX + "gcc")
        gcc_archive = sources / gcc["source"]
        member = next(n for n in tar_contents(gcc_archive) if n.endswith(".tar.xz"))
        notices = []
        with tarfile.open(fileobj=io.BytesIO(tar_member(gcc_archive, member)), mode="r|xz") as tar:
            for item in tar:
                if not item.isfile() or "/libquadmath/" not in item.name or not item.name.endswith((".c", ".h")):
                    continue
                data = tar.extractfile(item).read().decode("utf-8", errors="replace")
                blocks = [block for block in re.findall(r"/\*.*?\*/", data, re.S)
                          if re.search(r"(?i)copyright|permission to use|redistribution", block)]
                if blocks:
                    notices.append(item.name + "\n" + "\n".join(blocks))
        if not notices:
            raise RuntimeError("GCC libquadmath source is missing component notices")
        (licenses / "libquadmath" / "MATH-NOTICES.txt").write_text("\n\n".join(notices), encoding="utf-8")
    for fn in ("msys2.lock.json", "decoder-policy.json", "stage-decoder.py", "requirements.txt"):
        shutil.copy2(HERE / fn, sources)
    (sources / "REBUILD-WINDOWS.md").write_text(
        """# Rebuilding the Windows decoder

These are the actual modified WS file decoder sources, without restricted
or unused upstream components. They include the exact CMake build definition,
source file inventory and applicable patches.

With Windows and Python 3.12, install the PE inspector (pinned in
requirements.txt). From this directory:

```powershell
python -m pip install --require-hashes --only-binary=:all: -r requirements.txt
python stage-decoder.py --rebuild-from ws-file-decoder-source.tar.gz --cache ./cache --work-dir ./rebuild
```

This downloads and verifies only the exact native MSYS2 compiler/toolchain
packages in msys2.lock.json, rebuilds the source pack and writes a runtime
closure to rebuild/decoders/ws. To build without network access, retain
the verified package archives in cache, choose a fresh work directory,
disconnect and add `--offline`. The CI job re-extracts this same source
archive, rebuilds it with the locked toolchain and tests the output against
the independent, private stock WS reference.

The corresponding MSYS2 source archives beside this document contain
each required upstream source plus its exact package recipe and patches.
Package build records identify the original makepkg inputs; PKGBUILD
digests were matched against each binary package's .BUILDINFO.
""", encoding="utf-8")
    graph["sourceArchives"] = [
        {"name": path.name, "bytes": path.stat().st_size, "sha256": digest(path),
         "artifactPath": "source/" + path.name,
         **({"upstream": LOCK["sourceBaseUrl"] + path.name}
            if path.name in LOCK["correspondingSources"] else {})}
        for path in sorted(sources.glob("*.tar.*"))
    ]
    graph["staticAndRuntimePackages"] = packages
    graph["originalSource"] = {
        "name": "ws-3.2.0_260924.tgz",
        "sha256": "140768926112f5e17f4435c4a9a91e2a3b176256b1960960a848d110d3cb238d",
        "url": "https://sourceforge.net/projects/wsjt-x-improved/files/WS_v3.2.0/Source%20code/ws-3.2.0_260924.tgz/download",
    }
    graph["distribution"] = {
        "scheme": "GPL-3.0 section 6(d): exact matching source archives alongside the unsigned CI installer",
        "artifact": PROFILES["windows"],
        "run": os.environ.get("GITHUB_RUN_ID"),
        "revision": os.environ.get("GITHUB_SHA"),
    }
    (generated / "source-index.json").write_text(json.dumps(graph, indent=2) + "\n", encoding="utf-8")
    rows = "\n".join(
        f"| {p['name']} | {p['version']} | {'; '.join(p['license'])} | "
        f"[{p['source']}]({LOCK['sourceBaseUrl'] + p['source']}) |"
        for p in packages
    )
    notices = f"""# Windows TDIGI third-party notices

{VAIL_NOTICE}

TDIGI is GPL-3.0-or-later. See LICENSE and RUST-NOTICES.html for the
application and selected Rust dependency terms. The corresponding sources
are distributed in the same GitHub Actions artifact, {PROFILES["windows"]},
as the unsigned installer. See source-index.json for exact archive names,
source origins, digests, build identity and runtime file ownership.

{WS_NAME}, version {WS_VERSION}
(https://wsjt-x-improved.sourceforge.io/), is modified by TDIGI and built
from the pinned source. It is licensed GPL-3.0-or-later. The private file
decoder excludes SuperFox and replaces the two sorting implementations
whose provenance could not be established. See licenses/ws and the
sanitized/modified source archive, not the unmodified upstream installer.
The original WS installer is a private compatibility reference only.
The WS decoder is separate from TDIGI and may be replaced independently.

{ws_copyright(attribution)}

| MSYS2 component | Locked version | Licence | Exact matching source recipe/archive |
| --- | --- | --- | --- |
{rows}

Each recipe archive includes the upstream sources and applied package
patches/PKGBUILD. Package and upstream license/copyright notices accompany
the binaries in licenses/. The private decoder runtime is not installed
in the global PATH; compatible libraries can be replaced by the recipient
in decoders/ws alongside jt9.exe. Source retrieval and build inputs are
recorded by exact hash.

This CI artifact requires the independently installed Windows Evergreen
WebView2 system runtime. TDIGI's existing Microsoft WebView2 SDK static
loader remains a platform-component licensing decision for Edmund before
public distribution. This installer is not claimed to be strictly FOSS in
its entirety. It does not include the Evergreen runtime installer.

For distribution beyond CI, the binary distributor must provide equivalent
access to the matching sources (including build scripts and licenses) for
as long as the binaries are offered. CI artifacts are not a public release.
"""
    (generated / "THIRD-PARTY-NOTICES.md").write_text(notices, encoding="utf-8")


def main():
    if os.name != "nt":
        raise RuntimeError("Native Windows build required")
    scratch = Path(os.environ["RUNNER_TEMP"]) / "tdigi-windows-build"
    cache = Path(os.environ["RUNNER_TEMP"]) / "tdigi-windows-cache"
    generated = REPO / "packaging" / "generated" / "windows"
    scratch.mkdir()
    generated.mkdir(parents=True)
    reference, sim = stage_reference(cache / "upstream", scratch / "reference")
    source_archive = Path(run(
        [sys.executable, WS / "fetch.py", "--cache", cache / "upstream", "source"],
        stdout=subprocess.PIPE, text=True,
    ).stdout.strip())
    source = scratch / "source"
    run([sys.executable, WS / "prepare-source.py", source_archive, source])
    root, owners = extract_toolchain(cache, scratch / "toolchain")
    env = build_environment(root)
    build_dir = scratch / "build"
    build(source, build_dir, root, env)
    decoder = generated / "decoders" / "ws"
    graph = stage_closure(build_dir / "jt9.exe", decoder, root, owners)
    deliver_sources(source, root, cache, generated, graph)
    for receipt in (cache / "upstream").rglob("*.receipt.json"):
        shutil.copy2(receipt, generated / "source")
    record_test([sys.executable, WS / "audit-binary.py", "--source", source_archive,
                 "--binary", decoder / "jt9.exe", "--map", build_dir / "jt9.map",
                 "--reference", reference], generated / "source" / "decoder-audit.txt")

    ft4sim = build_dir / "ft4sim.exe"
    compare_args = [sys.executable, WS / "compare.py", "--reference", reference,
                    "--candidate", decoder / "jt9.exe", "--simulator", sim]
    if ft4sim.is_file():
        stage_closure(ft4sim, scratch / "ft4sim", root, owners)
        compare_args.extend(["--ft4sim", scratch / "ft4sim" / "ft4sim.exe"])
    else:
        raise RuntimeError("FT4 simulator not built")
    # Test both reference and rebuilt binary with system PATH only.
    test_env = dict(os.environ, PATH=os.pathsep.join(os.path.join(os.environ["SystemRoot"], p)
                    for p in ("System32", "")))
    record_test(compare_args, generated / "source" / "decoder-comparison.txt", test_env)

    # Rebuild from the publishable source archive alone (not the original WS
    # archive or the working source tree), using the same pre-fetched toolchain.
    with separate_build_drive(scratch / "offline-build-volume") as drive:
        rebuild_dir = rebuild_from_pack(generated / "source" / "ws-file-decoder-source.tar.gz",
                                        scratch / "offline-rebuild", root, env, drive / "build")
        # Confirm the CMake configuration actually used different drive letters.
        cache_text = (rebuild_dir / "CMakeCache.txt").read_text()
        source_drive = Path(re.search(r"^CMAKE_HOME_DIRECTORY:INTERNAL=(.+)$", cache_text, re.M)[1]).drive
        build_drive = Path(re.search(r"^CMAKE_CACHEFILE_DIR:INTERNAL=(.+)$", cache_text, re.M)[1]).drive
        if not source_drive or not build_drive or source_drive.casefold() == build_drive.casefold():
            raise RuntimeError("Source-pack rebuild did not exercise different drives")
        stage_closure(rebuild_dir / "jt9.exe", scratch / "offline-stage", root, owners)
    first_hash = digest(decoder / "jt9.exe")
    rebuild_hash = digest(scratch / "offline-stage" / "jt9.exe")
    compare_args[compare_args.index("--candidate") + 1] = scratch / "offline-stage" / "jt9.exe"
    record_test(compare_args, generated / "source" / "offline-comparison.txt", test_env)
    if first_hash != rebuild_hash:
        raise RuntimeError(f"Clean decoder builds differ: {first_hash} != {rebuild_hash}")
    (generated / "source" / "offline-rebuild.txt").write_text(
        f"First build: {digest(decoder / 'jt9.exe')}\n"
        f"Source-pack rebuild: {digest(scratch / 'offline-stage' / 'jt9.exe')}\n"
        f"Cross-drive source-pack rebuild: source {source_drive}, build {build_drive}\n"
        "Byte-identical clean builds; both passed the independent WS comparison corpus.\n",
        encoding="utf-8",
    )
    for file in build_dir.glob("*.map"):
        shutil.copy2(file, generated / "source")
    for file in ("CMakeCache.txt", "compile_commands.json"):
        path = build_dir / file
        if path.is_file():
            shutil.copy2(path, generated / "source")
    # Preserve exact package build recipes and ownership records for staged DLLs.
    build_records = generated / "source" / "package-build-records"
    build_records.mkdir()
    for p in graph["staticAndRuntimePackages"]:
        archive = cache / p["filename"]
        for member in (".BUILDINFO", ".PKGINFO"):
            (build_records / f"{p['name']}{member}").write_bytes(tar_member(archive, member))
    with Path(os.environ["GITHUB_ENV"]).open("a", encoding="utf-8") as out:
        out.write(f"TDIGI_JT9={decoder / 'jt9.exe'}\nTDIGI_FT8SIM={sim}\nTDIGI_WS_REFERENCE={reference}\n")
    print(f"Staged {len(graph['files'])} verified runtime files in {decoder}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--rebuild-from", type=Path)
    parser.add_argument("--cache", type=Path)
    parser.add_argument("--work-dir", type=Path)
    parser.add_argument("--offline", action="store_true")
    args = parser.parse_args()
    if args.rebuild_from:
        if not args.cache or not args.work_dir:
            parser.error("--rebuild-from requires --cache and --work-dir")
        args.cache = args.cache.resolve()
        args.work_dir = args.work_dir.resolve()
        args.work_dir.mkdir(parents=True)
        root, owners = extract_toolchain(args.cache, args.work_dir / "toolchain", args.offline)
        result = rebuild_from_pack(args.rebuild_from, args.work_dir / "rebuild", root,
                                   build_environment(root))
        graph = stage_closure(result / "jt9.exe", args.work_dir / "decoders" / "ws", root, owners)
        (args.work_dir / "decoder-manifest.json").write_text(json.dumps(graph, indent=2) + "\n")
    else:
        main()
