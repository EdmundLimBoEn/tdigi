#!/usr/bin/env python3
"""Exercise one manual FT4 slot or Ctrl+C against a loopback HL2 and test tone."""
import argparse
from pathlib import Path
import select
import signal
import socket
import struct
import subprocess
import tempfile
import time


def run(binary, cancel, root, radio):
    encoder = root / "test-encoder"
    encoder.write_text("""#!/usr/bin/env python3
import math, struct, sys
assert sys.argv[1:3] == ['--tdigi-tx-wave', '4']
with open(sys.argv[-1], 'wb') as f:
    for i in range(60480):
        f.write(struct.pack('<h', round(4000 * math.cos(math.pi * i / 4))))
""")
    encoder.chmod(0o700)
    endpoint = "127.0.0.1:" + str(radio.getsockname()[1])
    settings = root / "tx.yaml"
    settings.write_text(f"""version: 1
swl: true
station: {{call: K0EDL, iaru_region: 2}}
source:
  type: driver
  driver: openhpsdr
  rate: 48000
  freq_hz: 14074000
  settings: {{endpoint: "{endpoint}", protocol: 1, drive: 16}}
receive_plan:
  kind: explicit
  slices:
    - {{name: ft4, mode: FT4, offset_hz: 0, decoder: jt9}}
transmit:
  enabled: true
  ptt: {{kind: openhpsdr}}
""")
    proc = subprocess.Popen([
        binary, "openhpsdr-tx", "--settings", settings, "--message", "CQ K0EDL",
        "--jt9", encoder, "--ft4", "--arm"
    ], stderr=subprocess.PIPE)
    deadline = time.monotonic() + 38
    next_rx = None
    seq = packets = 0
    keyed = released = stopped = False
    frame = bytes.fromhex("7f7f7f0002000000") + bytes(504)
    try:
        while time.monotonic() < deadline:
            if next_rx and time.monotonic() >= next_rx:
                radio.sendto(bytes.fromhex("effe0106") + struct.pack("!I", seq) + frame * 2, peer)
                seq += 1
                next_rx += 126 / 48000
            if not select.select([radio], [], [], 0.002)[0]:
                if proc.poll() is not None:
                    break
                continue
            packet, peer = radio.recvfrom(2048)
            if packet[:3] == bytes.fromhex("effe02"):
                radio.sendto(bytes.fromhex("effe02") + bytes(7) + bytes([6]) + bytes(49), peer)
            elif packet[:3] == bytes.fromhex("effe04"):
                if packet[3] == 0:
                    stopped = True
                    break
                assert packet[3] == 1
                next_rx = time.monotonic()
            elif packet[:4] == bytes.fromhex("effe0102"):
                if not packet[11] & 1:
                    released = keyed
                    continue
                assert not released
                keyed = True
                if not any(packet[16:520]):
                    continue
                if packets == 0:
                    # The 1.5 kHz analytic tone advances by pi/16 each sample.
                    q, i = struct.unpack("!hh", packet[20:24])
                    assert abs(i - 4000) < 5 and abs(q) < 5, (q, i)
                    q, i = struct.unpack("!hh", packet[28:32])
                    assert q > 700 and i > 3800, (q, i)
                packets += 1
                if packets == 8 and cancel:
                    proc.send_signal(signal.SIGINT)
    finally:
        if proc.poll() is None and not stopped:
            proc.kill()
        try:
            _, stderr = proc.communicate(timeout=5)
        except subprocess.TimeoutExpired:
            proc.kill()
            proc.wait()
            raise
    print(f"RX packets {seq}, TX packets {packets}, released {released}, stopped {stopped}")
    assert keyed and released and stopped, stderr
    if cancel:
        assert 8 <= packets < 1920 and proc.returncode != 0, stderr
    else:
        assert proc.returncode == 0 and packets == 1920, stderr


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--cancel", action="store_true")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as directory, socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as sock:
        sock.bind(("127.0.0.1", 0))
        run(args.binary.resolve(), args.cancel, Path(directory), sock)
