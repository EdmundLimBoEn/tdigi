#!/usr/bin/env python3
"""Exercise check-branches.sh offline, including the caller's next Cargo check."""

import os
import subprocess
import tempfile
from pathlib import Path

script = Path(__file__).resolve().with_name("check-branches.sh")

with tempfile.TemporaryDirectory(prefix="branch check ") as tmp:
    root = Path(tmp)
    repo = root / "project"
    repo.mkdir()
    env = {key: value for key, value in os.environ.items() if not key.startswith("GIT_")}
    env.update(
        GIT_CONFIG_GLOBAL=os.devnull,
        GIT_CONFIG_NOSYSTEM="1",
        GIT_AUTHOR_NAME="Test",
        GIT_AUTHOR_EMAIL="test@example.invalid",
        GIT_COMMITTER_NAME="Test",
        GIT_COMMITTER_EMAIL="test@example.invalid",
        CARGO_NET_OFFLINE="true",
        CARGO_TARGET_DIR=str(root / "target"),
        CARGO_BUILD_BUILD_DIR=str(root / "build"),
    )

    def run(*args, failure=None):
        p = subprocess.run(args, cwd=repo, env=env, text=True, capture_output=True)
        if failure is None:
            expected = p.returncode == 0
        else:
            expected = p.returncode != 0 and failure in p.stderr
        if not expected:
            raise RuntimeError(f"{args} returned {p.returncode}\n{p.stdout}{p.stderr}")
        return p.stdout.strip()

    def commit(name):
        run("git", "add", ".")
        run("git", "commit", "-qm", name)
        return run("git", "rev-parse", "HEAD")

    run("git", "init", "-q", "--template=")
    (repo / "Cargo.toml").write_text(
        '[package]\nname="example"\nversion="0.1.0"\nedition="2024"\n'
        "[features]\ncustom-protocol=[]\nsoapy=[]\n"
    )
    (repo / "src").mkdir()
    lib = repo / "src/lib.rs"
    lib.write_text("pub fn dial() {}\n")
    run("cargo", "generate-lockfile")
    base = commit("Base")
    lib.write_text("pub fn dial(_hz: u32) {}\n")
    changed = commit("Change the API")
    run("git", "switch", "--detach", base)
    (repo / "tests").mkdir()
    (repo / "tests/dial.rs").write_text("#[test] fn check() { example::dial(); }\n")
    caller = commit("Call the old API")
    run("git", "switch", "--detach", base)
    (repo / "README").write_text("Example\n")
    docs = commit("Add documentation")

    lib.write_text('compile_error!("caller failure");\n')
    check = [
        "cargo", "check", "--locked", "--workspace", "--all-targets",
        "--features", "custom-protocol,soapy", "--keep-going",
    ]
    run(*check, failure="caller failure")
    run(script, base, changed, docs)
    run(script, base, caller, docs)
    run(*check, failure="caller failure")
    run(script, base, changed, caller, failure="E0061")
