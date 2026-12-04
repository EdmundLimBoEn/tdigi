#!/usr/bin/env python3
"""Append each shipped crate's own licence/notice files to the generated notices.

cargo-about renders canonical licence texts, which replace project-specific
copyright lines with template placeholders. A crate without such files falls back
to its Cargo.toml authors, then to a reviewed line in packaging/notice-exceptions.txt;
anything else fails the build.
"""
import html
import json
import pathlib
import re
import subprocess
import sys

NOTICE_FILE = re.compile(r"^(licen[cs]e|copying|notice|copyright|authors)([-._].*)?$", re.IGNORECASE)


def shipped_packages(manifest, target, features):
    meta = json.loads(subprocess.check_output([
        "cargo", "metadata", "--locked", "--format-version", "1",
        "--manifest-path", manifest, "--filter-platform", target, "--features", features,
    ]))
    packages = {p["id"]: p for p in meta["packages"]}
    nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
    root = meta["resolve"]["root"]
    seen, stack = set(), [root]
    while stack:
        node = nodes[stack.pop()]
        for dep in node["deps"]:
            if any(kind["kind"] is None for kind in dep["dep_kinds"]) and dep["pkg"] not in seen:
                seen.add(dep["pkg"])
                stack.append(dep["pkg"])
    return [packages[i] for i in sorted(seen, key=lambda i: (packages[i]["name"], packages[i]["version"]))]


def main():
    manifest, target, features, output, exceptions_path = sys.argv[1:6]
    exceptions = {}
    for line in pathlib.Path(exceptions_path).read_text(encoding="utf-8").splitlines():
        if line.strip() and not line.startswith("#"):
            label, attribution, source = (part.strip() for part in line.split("|"))
            exceptions[label] = (attribution, source)
    sections, missing = [], []
    for package in shipped_packages(manifest, target, features):
        if package["source"] is None:
            continue
        label = f'{package["name"]} {package["version"]}'
        root = pathlib.Path(package["manifest_path"]).parent
        files = sorted(p for p in root.iterdir() if p.is_file() and NOTICE_FILE.match(p.name))
        if files:
            body = "".join(
                f"<h4>{html.escape(f.name)}</h4>\n<pre>{html.escape(f.read_text(encoding='utf-8', errors='replace'))}</pre>\n"
                for f in files
            )
        elif package["authors"]:
            body = (f"<p>Licence {html.escape(package['license'] or 'unspecified')}; "
                    f"authors per Cargo.toml: {html.escape(', '.join(package['authors']))}</p>\n")
        elif label in exceptions:
            attribution, source = exceptions[label]
            body = (f"<p>Licence {html.escape(package['license'] or 'unspecified')}; "
                    f"{html.escape(attribution)} (from {html.escape(source)})</p>\n")
        else:
            missing.append(label)
            continue
        sections.append(f"<h3>{html.escape(label)}</h3>\n{body}")
    if missing:
        sys.exit("shipped crates without licence/notice files (review and add to "
                 f"{exceptions_path} with the attribution source): " + ", ".join(missing))
    out = pathlib.Path(output)
    text = out.read_text(encoding="utf-8")
    appendix = "<h1>Crate-provided licence and notice files</h1>\n" + "".join(sections)
    out.write_text(text.replace("</html>", appendix + "</html>"), encoding="utf-8")


if __name__ == "__main__":
    main()
