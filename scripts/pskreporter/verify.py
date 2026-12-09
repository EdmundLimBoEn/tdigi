"""Decode captured Rust UDP bytes using independent, patched python-ipfix."""
import argparse
import json
from datetime import datetime, timezone
from pathlib import Path
from struct import unpack

from ipfix import ie, message


HERE = Path(__file__).resolve().parent
FIXTURES = HERE.parents[1] / "crates/tdigi-core/tests/fixtures/pskreporter"
BASE = 1700000000
RX = {
    "receiverCallsign": "N1DQ",
    "receiverLocator": "FN42hn",
    "decoderSoftware": "TDIGI 0.1.0",
    "antennaInformation": "dipole",
    "rigInformation": "",
}

ie.use_iana_default()
for line in (HERE / "PSKReporter.IESpec").read_text().splitlines():
    ie.for_spec(line.replace("unsigned32>[4]", "octetArray>[5]"))
ie.for_spec("rigInformation(30351/13)<string>[65535]")


def verify(packet, parser, sender, sequence, slot, export, templates, domain):
    assert len(packet) <= 952
    assert unpack("!HHIII", packet[:16]) == (10, len(packet), export, sequence, domain)
    assert (packet[16:18] == b"\x00\x02") == templates
    parser.from_bytes(packet)
    rx, tx = parser.namedict_iterator()
    assert rx == RX
    assert tx == {
        "senderCallsign": sender,
        "frequency": (14075350).to_bytes(5, "big"),
        "sNR": -13,
        "mode": "FT8",
        "senderLocator": "FN31",
        "informationSource": 1,
        "flowStartSeconds": datetime.fromtimestamp(slot, timezone.utc).replace(tzinfo=None),
    }
    by_id = {t.tid: t for t in parser.templates.values()}
    assert set(by_id) == {0x50E2, 0x50E3}
    assert by_id[0x50E2].scopecount == 1
    assert len(by_id[0x50E2].ies) == 5
    assert by_id[0x50E3].scopecount == 0
    assert len(by_id[0x50E3].ies) == 7
    print(f"sequence={sequence} domain={domain:08x} {rx=} {tx=}")


def fixtures():
    original = (FIXTURES / "templates.bin").read_bytes()
    data_only = (FIXTURES / "data-only.bin").read_bytes()
    parser = message.MessageBuffer()
    verify(original, parser, "W1AW", 0, BASE, BASE+300, True, 0x10203040)
    verify(data_only, parser, "W1AW", 1, BASE, BASE+300, False, 0x10203040)
    fresh = message.MessageBuffer()
    fresh.from_bytes(data_only)
    assert list(fresh.namedict_iterator()) == [], "data-only packet unexpectedly decoded without templates"
    for name in ("pen", "order", "width", "scope"):
        packet = bytearray(original)
        if name == "pen":
            packet[31] ^= 1
        elif name == "order":
            packet[49], packet[57] = packet[57], packet[49]
        elif name == "width":
            packet[35] = 4
        elif name == "scope":
            packet[85] = 0
        try:
            verify(bytes(packet), message.MessageBuffer(), "W1AW", 0, BASE, BASE+300, True, 0x10203040)
        except Exception as exc:
            print(f"mutation {name} rejected: {type(exc).__name__}")
        else:
            raise AssertionError(f"mutation {name} accepted")


def worker(out):
    parser = message.MessageBuffer()
    domain = None
    for i, sender in enumerate(("W1AW", "W2ABC", "W3ABC", "W4ABC")):
        packet = (out / f"worker-{i}.bin").read_bytes()
        if domain is None:
            domain = unpack("!I", packet[12:16])[0]
        verify(packet, parser, sender, i, BASE+i*300, BASE+(i+1)*300, i < 3, domain)


def desktop(out):
    """Match real smoke datagrams to the operator-visible typed decode stream."""
    packets = sorted(out.glob("settings-loopback-*.ipfix"))
    assert packets, "missing desktop loopback datagrams"
    observed = json.loads((out / "settings-colors-feed.json").read_text())
    status = observed["observation"]["preferences"]["reporter"]
    records = observed["state"]["records"]
    # Expected sender/addressee direction and locator from the independently
    # generated IQ fixture. Compare actual RF, SNR and slot time to the
    # persisted smoke observation, not to guessed timing or decoder DF.
    grammar = {
        "CQ K1ABC FN42": ("K1ABC", "FN42", "FT8"),
        "K1ABC W9XYZ -12": ("W9XYZ", "", "FT8"),
        "CQ K2ABC FN31": ("K2ABC", "FN31", "FT4"),
        "K2ABC W1XYZ -09": ("W1XYZ", "", "FT4"),
    }
    expected = set()
    for row in records:
        if row["message"] not in grammar or row.get("lowConfidence") or row.get("offAir"):
            continue
        assert row["provenance"] == "live"
        sender, grid, mode = grammar[row["message"]]
        assert row["mode"] == mode
        utc = datetime.fromisoformat(row["slotUtc"]).astimezone(timezone.utc).replace(tzinfo=None, microsecond=0)
        expected.add((sender, grid, mode, row["dialHz"]+row["dfHz"], row["snrDb"], utc))
    parser = message.MessageBuffer()
    sequence = 0
    domain = None
    heard = set()
    for index, path in enumerate(packets):
        packet = path.read_bytes()
        version, length, export, seq, d = unpack("!HHIII", packet[:16])
        if domain is None:
            domain = d
        assert version == 10 and length == len(packet) <= 952
        assert seq == sequence and d == domain
        assert (packet[16:18] == b"\x00\x02") == (index < 3)
        parser.from_bytes(packet)
        rx, *spots = parser.namedict_iterator()
        # Smoke reloads and applies "External antenna" before the first datagram.
        assert rx == dict(RX, antennaInformation="External antenna"), rx
        assert spots
        for tx in spots:
            assert tx["informationSource"] == 1
            sender = tx["senderCallsign"]
            assert sender not in heard, "duplicate sender in less than five minutes"
            heard.add(sender)
            freq = int.from_bytes(tx["frequency"], "big")
            slot = tx["flowStartSeconds"]
            assert (sender, tx["senderLocator"], tx["mode"], freq, tx["sNR"], slot) in expected, tx
            assert 0 <= export - int(slot.replace(tzinfo=timezone.utc).timestamp()) <= 900
            print(f"desktop {path.name} {rx=} {tx=}")
        sequence += len(spots)
    assert sequence == status["sent"], (sequence, status)
    assert len(packets) == status["datagrams"], (len(packets), status)
    assert not status["enabled"] and status["queued"] == 0


if __name__ == "__main__":
    arg = argparse.ArgumentParser()
    arg.add_argument("out", type=Path)
    arg.add_argument("--desktop", type=Path)
    args = arg.parse_args()
    fixtures()
    worker(args.out)
    if args.desktop is not None:
        desktop(args.desktop)
