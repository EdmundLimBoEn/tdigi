#!/usr/bin/env python3
"""Exercise QRZ credentials in a throwaway Linux Secret Service session."""
import os
from pathlib import Path
import secrets
import subprocess
import sys
import tempfile
import time


def run_test(name, env):
    subprocess.run([
        "cargo", "test", "--locked", "-p", "tdigi-core", f"qrz::tests::{name}",
        "--", "--ignored", "--exact",
    ], env=env, check=True)


if len(sys.argv) > 1 and sys.argv[1] == "session":
    env = dict(os.environ)
    with subprocess.Popen(
        ["gnome-keyring-daemon", "--foreground", "--unlock", "--components=secrets"],
        stdin=subprocess.PIPE, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, env=env,
    ) as daemon:
        try:
            daemon.stdin.write((secrets.token_hex(32) + "\n").encode())
            daemon.stdin.close()
            deadline = time.monotonic() + 15
            while time.monotonic() < deadline:
                if daemon.poll() is not None:
                    raise RuntimeError("isolated keyring exited before becoming ready")
                ready = subprocess.run([
                    "gdbus", "call", "--session", "--dest", "org.freedesktop.DBus",
                    "--object-path", "/org/freedesktop/DBus", "--method",
                    "org.freedesktop.DBus.NameHasOwner", "org.freedesktop.secrets",
                ], capture_output=True, text=True)
                if ready.returncode == 0 and ready.stdout.strip() == "(true,)":
                    break
                time.sleep(.1)
            else:
                raise RuntimeError("isolated keyring did not become ready")
            run_test("isolated_secret_service_roundtrip", env)
        finally:
            daemon.terminate()
            daemon.wait(timeout=10)
else:
    with tempfile.TemporaryDirectory(prefix="tdigi-qrz-keychain-") as temp:
        root = Path(temp)
        for name in ("home", "config", "data", "runtime"):
            (root / name).mkdir(mode=0o700)
        env = dict(os.environ, HOME=str(root / "home"), XDG_CONFIG_HOME=str(root / "config"),
                   XDG_DATA_HOME=str(root / "data"), XDG_RUNTIME_DIR=str(root / "runtime"),
                   TDIGI_QRZ_TEST_DIRECTORY=temp,
                   TDIGI_QRZ_TEST_SERVICE="systems.edmundlim.tdigi.qrz.test." + secrets.token_hex(12),
                   TDIGI_QRZ_TEST_SECRET="fixture-" + secrets.token_hex(32))
        env.setdefault("CARGO_HOME", str(Path.home() / ".cargo"))
        env.setdefault("RUSTUP_HOME", str(Path.home() / ".rustup"))
        env.pop("GNOME_KEYRING_CONTROL", None)
        env.pop("DBUS_SESSION_BUS_ADDRESS", None)
        subprocess.run(["dbus-run-session", "--", sys.executable, __file__, "session"], env=env, check=True)
        env["DBUS_SESSION_BUS_ADDRESS"] = "unix:path=" + str(root / "missing-bus")
        run_test("unavailable_secret_service_fails_closed", env)
