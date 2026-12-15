import re
from pathlib import Path

sleep_then_cancel = re.compile(r"\b(?:thread::)?sleep\([^;]*\);\s*\w+\.cancel\(\)")
failed = False
for path in Path("crates").rglob("*.rs"):
    if "examples" in path.parts:
        continue
    source = path.read_text()
    for match in sleep_then_cancel.finditer(source):
        line = source.count("\n", 0, match.start()) + 1
        print(f"{path}:{line}: wait for readiness before cancellation instead of sleeping")
        failed = True
raise SystemExit(int(failed))
