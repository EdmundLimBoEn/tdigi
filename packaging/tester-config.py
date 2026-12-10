#!/usr/bin/env python3
"""Add an immutable tester version to an existing Tauri bundle config."""

import json
import re
import sys
from pathlib import Path

source, version, output = sys.argv[1:]
if not re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+-[0-9a-f]{7,40}-tester", version):
    raise SystemExit("invalid tester version")
config = json.loads(Path(source).read_text(encoding="utf-8"))
config["version"] = version
Path(output).write_text(json.dumps(config), encoding="utf-8")
