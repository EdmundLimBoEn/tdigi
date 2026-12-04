#!/usr/bin/env python3
"""Append each shipped crate's own licence/notice files to the generated notices.

cargo-about renders canonical licence texts, which replace project-specific
copyright lines with template placeholders. For every crate in the feature-resolved
normal dependency tree this appends the files packaged with the crate plus any
reviewed, commit-pinned upstream files under packaging/crate-notices/<name>-<version>/.
A crate with neither must be listed in packaging/notice-exceptions.txt with a reason;
anything else fails the build.
"""
import html
import json
import pathlib
import re
import subprocess
import sys

NOTICE_FILE = re.compile(r"^(licen[cs]e|copying|notice|copyright|authors)([-._].*)?$", re.IGNORECASE)
VENDORED = pathlib.Path(__file__).resolve().parent / "crate-notices"


def shipped_packages(manifest, target, features):
    tree = subprocess.check_output([
        "cargo", "tree", "--locked", "--manifest-path", manifest, "--target", target,
        "--features", features, "-e", "normal", "--prefix", "none", "--format", "{p}",
    ], text=True, encoding="utf-8")
    shipped = set()
    for line in tree.splitlines():
        name, version = line.split()[:2]
        shipped.add((name, version.lstrip("v")))
    meta = json.loads(subprocess.check_output([
        "cargo", "metadata", "--locked", "--format-version", "1", "--manifest-path", manifest,
        "--filter-platform", target, "--features", features,
    ], encoding="utf-8"))
    packages = [p for p in meta["packages"] if (p["name"], p["version"]) in shipped]
    return sorted(packages, key=lambda p: (p["name"], p["version"]))


def vendored_files(directory):
    """Return the files SOURCES.txt lists, failing if any is missing, empty or unlisted."""
    sources = directory / "SOURCES.txt"
    if not sources.is_file():
        sys.exit(f"{directory}: missing SOURCES.txt")
    listed = [url.rsplit("/", 1)[-1] for url in sources.read_text(encoding="utf-8").split()]
    files = [directory / name for name in listed]
    for path in files:
        if not path.is_file() or path.stat().st_size == 0:
            sys.exit(f"{path}: listed in SOURCES.txt but missing or empty")
    unlisted = {p.name for p in directory.iterdir()} - set(listed) - {"SOURCES.txt"}
    if not files or unlisted:
        sys.exit(f"{directory}: SOURCES.txt must list every vendored file (unlisted: {sorted(unlisted)})")
    return files


def section(path, label):
    text = path.read_text(encoding="utf-8", errors="replace")
    return f"<h4>{html.escape(label)}</h4>\n<pre>{html.escape(text)}</pre>\n"


def main():
    manifest, target, features, output, exceptions_path = sys.argv[1:6]
    exceptions = {}
    for line in pathlib.Path(exceptions_path).read_text(encoding="utf-8").splitlines():
        if line.strip() and not line.startswith("#"):
            label, reason = (part.strip() for part in line.split("|", 1))
            exceptions[label] = reason
    sections, missing = [], []
    for package in shipped_packages(manifest, target, features):
        if package["source"] is None:
            continue
        label = f'{package["name"]} {package["version"]}'
        root = pathlib.Path(package["manifest_path"]).parent
        packaged = sorted(p for p in root.iterdir() if p.is_file() and NOTICE_FILE.match(p.name))
        vendored_dir = VENDORED / f'{package["name"]}-{package["version"]}'
        vendored = vendored_files(vendored_dir) if vendored_dir.is_dir() else []
        body = "".join(section(p, p.name) for p in packaged)
        body += "".join(section(p, f"upstream {p.name}") for p in vendored)
        if not body:
            if label not in exceptions:
                missing.append(label)
                continue
            body = (f"<p>Licence {html.escape(package['license'] or 'unspecified')}: "
                    f"{html.escape(exceptions[label])}</p>\n")
        sections.append(f"<h3>{html.escape(label)}</h3>\n{body}")
    if missing:
        sys.exit("shipped crates without licence/notice files; vendor pinned upstream files under "
                 f"{VENDORED} or add a reasoned line to {exceptions_path}: " + ", ".join(missing))
    out = pathlib.Path(output)
    text = out.read_text(encoding="utf-8")
    appendix = "<h1>Crate-provided licence and notice files</h1>\n" + "".join(sections)
    out.write_text(text.replace("</html>", appendix + "</html>"), encoding="utf-8")


if __name__ == "__main__":
    main()
