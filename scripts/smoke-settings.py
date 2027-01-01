#!/usr/bin/env python3
"""Packaged Tauri/WebKit settings smoke, inside the existing Xvfb session."""
import json, os, pathlib, shutil, socket, subprocess, sys, threading, time
app, tmp, out = sys.argv[1:]
tmp, out = pathlib.Path(tmp), pathlib.Path(out)
# Settings exercise: use the generated combined IQ on an actual rtl_tcp
# connection paced to the local UTC sample clock. Public reporting is
# replaced by an app smoke-only loopback endpoint; no synthetic spots leave CI.
from array import array
settings_tmp = tmp / "settings-smoke"
settings_tmp.mkdir()
real_jt9 = pathlib.Path(shutil.which("jt9")).resolve()
argv_log = settings_tmp / "jt9-argv.jsonl"
wrapper_dir = settings_tmp / "bin"
wrapper_dir.mkdir()
wrapper = wrapper_dir / "jt9"
wrapper.write_text("#!/usr/bin/env python3\nimport json, os, sys\n"
                   f"if sys.argv[1:] != ['--help']:\n with open({str(argv_log)!r}, 'a') as f: f.write(json.dumps(sys.argv[1:]) + '\\n')\n"
                   f"os.execv({str(real_jt9)!r}, [{str(real_jt9)!r}, *sys.argv[1:]])\n")
wrapper.chmod(0o755)
env = dict(os.environ, PATH=str(wrapper_dir) + os.pathsep + os.environ["PATH"])
samples = array("f")
samples.frombytes((tmp / "combined-iq/combined.cf32").read_bytes())
if sys.byteorder != "little":
    samples.byteswap()
wire = bytes(max(0,min(255, int(value * 127.5 + 128))) for value in samples)
del samples
assert len(wire) == 15 * 240000 * 2
settings_listener = socket.socket()
settings_listener.bind(("127.0.0.1",0))
settings_listener.listen(4)
settings_listener.settimeout(.5)
settings_endpoint = "%s:%d" % settings_listener.getsockname()
collector = socket.socket(socket.AF_INET,socket.SOCK_DGRAM)
collector.bind(("127.0.0.1",0))
collector.settimeout(.25)
collector_endpoint = "%s:%d" % collector.getsockname()
settings_stop = threading.Event()
datagrams = []
rtl_requests = []

def collect_datagrams():
    with collector:
        while not settings_stop.is_set():
            try:
                packet,_ = collector.recvfrom(4096)
                datagrams.append(packet)
            except socket.timeout:
                continue

def live_settings_stream():
    with settings_listener:
        while not settings_stop.is_set():
            try:
                conn,_ = settings_listener.accept()
            except socket.timeout:
                continue
            with conn:
                conn.settimeout(5)
                try:
                    conn.sendall(b"RTL0"+bytes(8))
                    commands = bytearray()
                    while len(commands)<30:
                        block=conn.recv(30-len(commands))
                        if not block:
                            break
                        commands.extend(block)
                    if len(commands)!=30:
                        continue
                    rate = int.from_bytes(commands[6:10],"big")
                    center = int.from_bytes(commands[11:15],"big")
                    rtl_requests.append((rate,center))
                    assert rate==240000 and center==14050000,rtl_requests
                    # The live receiver discards exactly one second of settling
                    # samples. Deliver those first, then anchor the retained IQ
                    # clock to actual wall time at the first paced block.
                    conn.sendall(bytes([128]) * (240000 * 2))
                    interval = .05
                    block_size = 24000
                    index = None
                    target = time.monotonic()+interval
                    while not settings_stop.is_set():
                        settings_stop.wait(max(0,target-time.monotonic()))
                        if settings_stop.is_set():
                            return
                        if index is None:
                            index = int(((time.time()-interval)%15)*240000)*2
                        end=index+block_size
                        block=wire[index:end]
                        if end>len(wire):
                            block+=wire[:end-len(wire)]
                        index=end%len(wire)
                        conn.sendall(block)
                        target+=interval
                except (BrokenPipeError,ConnectionResetError,socket.timeout):
                    pass

threading.Thread(target=collect_datagrams,daemon=True).start()
threading.Thread(target=live_settings_stream,daemon=True).start()

def settings_run(stages,first):
    for stage in stages:
        (settings_tmp/(stage+".ready")).unlink(missing_ok=True)
        (settings_tmp/(stage+".json")).unlink(missing_ok=True)
    args=[app,"--smoke-settings-dir",str(settings_tmp),"--smoke-settings-endpoint",collector_endpoint]
    if first:
        args.extend(["--smoke-settings-source",settings_endpoint])
    observed={}
    failure = settings_tmp / "failure.json"
    failure.unlink(missing_ok=True)
    with subprocess.Popen(args,cwd=tmp,env=env) as process:
        try:
            for stage in stages:
                checkpoint=settings_tmp/(stage+".json")
                deadline=time.monotonic()+100
                while process.poll() is None and not checkpoint.exists() and not failure.exists() and time.monotonic()<deadline:
                    time.sleep(.05)
                if failure.exists():
                    shutil.copyfile(failure, out / "settings-failure.json")
                    diagnostic = json.loads(failure.read_text())
                    raise AssertionError(f"Settings stage {stage}: {diagnostic['observation']}; counters {diagnostic['state'].get('counters')}")
                assert checkpoint.exists(),f"Missing settings stage {stage}"
                data=json.loads(checkpoint.read_text())
                observed[stage]=data
                shutil.copyfile(checkpoint,out/f"settings-{stage}.json")
                if stage!="done":
                    name="feed-ft4-only.png" if stage=="feed-ft4-only" else f"settings-{stage}.png"
                    subprocess.run(["import","-window","root",str(out/name)],check=True,timeout=15)
                    assert int(subprocess.check_output(["identify","-format","%k",str(out/name)]))>10
                    if stage in ("award-settings", "award-feed") and os.environ.get("TDIGI_REVIEW_DIR"):
                        review = pathlib.Path(os.environ["TDIGI_REVIEW_DIR"])
                        review.mkdir(parents=True, exist_ok=True)
                        shutil.copyfile(out/name, review/name)
                if stage == "external-edit":
                    profile = settings_tmp / "profile/config.yaml"
                    contents = profile.read_text()
                    empty_antenna = '  antenna: ""'
                    assert empty_antenna in contents
                    profile.write_text(contents.replace(empty_antenna, "  antenna: External antenna", 1))
                (settings_tmp/(stage+".ready")).touch()
            assert process.wait(timeout=15)==0
        finally:
            if process.poll() is None:
                subprocess.run(["import","-window","root",str(out/"settings-failed.png")],check=False,timeout=15)
                process.kill()
                process.wait()
    return observed

try:
    settings_obs=settings_run(["general","award-settings","external-edit","rebased","dx-settings","dx-all-feed","mixed","reporting","revoked","default-colors","dxcc","grid","colors-feed","stopped-colors","dx-hidden-settings","dx-hidden-feed","frequencies","feed-ft4-only","award-feed","done"],True)
    general=settings_obs["general"]["observation"]
    assert all(general[key] for key in ["keyboardTab","invalidFocus","invalidUntouched","cancelDiscarded"]),general
    assert general["call"]=="N1DQ" and general["grid"]=="FN42hn",general
    assert not general["preferences"]["reporter"]["enabled"] and general["preferences"]["reporter"]["sent"]==0
    assert general["preferences"]["clockSync"]=="unavailable" and general["clockUi"]=="Unavailable",general
    rebase_obs=settings_obs["rebased"]["observation"]
    assert rebase_obs["customForeground"] == "rgb(255, 255, 255)" and rebase_obs["confidenceUnderline"] == "underline",rebase_obs
    rebased=rebase_obs["preferences"]["settings"]
    assert rebased["station"]["antenna"] == "External antenna" and rebased["highlights"]["cq"]["fg"] == "#ffffff",rebased
    mixed=settings_obs["mixed"]
    expected_mixed = {"FT8": 14074000, "FT4": 14080000, "RTTY": 14083000, "PSK31": 14070000, "Olivia": 14107000}
    if os.environ.get("TDIGI_JS8_TEXT") or (shutil.which("js8") and shutil.which("tdigi-js8-text")):
        expected_mixed["JS8Call"] = 14078000
    slices = mixed["state"]["sessionRequested"]["slices"]
    assert sorted((s["mode"], s["dialHz"]) for s in slices) == sorted(expected_mixed.items()), slices
    assert {"CQ K1ABC FN42","K1ABC W9XYZ -12","CQ K2ABC FN31","K2ABC W1XYZ -09"}.issubset(r["message"] for r in mixed["state"]["records"])
    assert all(r["provenance"]=="live" for r in mixed["state"]["records"])
    assert mixed["observation"]["preferences"]["settings"]["audio"]["listen_output"]=="smoke-null"
    assert mixed["observation"]["selectedOutput"]=="smoke-null" and mixed["observation"]["audioStatus"]=="Listening"
    assert mixed["observation"]["observedFrames"]>=4800
    assert mixed["state"]["listen"]["phase"]=="listening" and mixed["state"]["listen"]["enabled"]
    assert mixed["state"]["listen"]["audioStats"]["observedFrames"]>=4800
    all_feed=settings_obs["dx-all-feed"]["observation"]
    hidden_feed=settings_obs["dx-hidden-feed"]["observation"]
    for feed in [all_feed, hidden_feed]:
        assert all(row["pane"] == row["mode"] for row in feed["rows"]), feed
    assert not all_feed["panes"]["JS8Call"]["hidden"] and all_feed["panes"]["FT8"]["width"]>0
    assert all(hidden_feed["panes"][mode]["hidden"] for mode in ("JS8Call","Olivia","RTTY"))
    assert hidden_feed["panes"]["FT8"]["width"] > 0 and not any(r["mode"] in ("JS8Call","Olivia","RTTY") for r in hidden_feed["rows"])
    assert settings_obs["dx-hidden-settings"]["observation"]["tab"]=="panes"
    assert settings_obs["dx-hidden-settings"]["observation"]["preferences"]["settings"]["decode"]["hidden_modes"]==["JS8Call","OLIVIA","RTTY"]
    reporting=settings_obs["reporting"]["observation"]["preferences"]["reporter"]
    assert reporting["enabled"] and reporting["sent"]>0 and datagrams,reporting
    revoked=settings_obs["revoked"]["observation"]["preferences"]["reporter"]
    assert not revoked["enabled"] and revoked["queued"]==0
    assert revoked["datagrams"]==len(datagrams), (revoked, len(datagrams))
    fixture_messages={"CQ K1ABC FN42","CQ K2ABC FN31","K1ABC W9XYZ -12","K2ABC W1XYZ -09"}
    default_rows=[r for r in settings_obs["default-colors"]["observation"]["rows"] if r.get("highlight")=="cq"]
    def default_tint(r):
        if r["selected"]:
            return r["background"] == "rgb(36, 58, 84)" and r["cells"]["message"] == "rgb(239, 240, 242)"
        return r["cells"]["message"] == "rgb(205, 226, 255)" and r["cells"]["db"] == "rgb(190, 192, 197)"
    assert default_rows and all(default_tint(r) for r in default_rows),default_rows
    for stage,rule in [("dxcc","new_dxcc"),("grid","new_grid")]:
        rows=[r for r in settings_obs[stage]["observation"]["rows"] if r.get("highlight")==rule and r["message"] in fixture_messages]
        assert rows and all(default_tint(r) for r in rows),rows
    colors=settings_obs["colors-feed"]["observation"]
    assert colors["sameSession"] and not colors["preferences"]["reporter"]["enabled"]
    own=[r for r in colors["rows"] if r["message"] in ["CQ K1ABC FN42","K1ABC W9XYZ -12"]]
    assert own and all(r.get("highlight")=="own_call" and r["background"]=="rgb(27, 31, 42)" and set(r["cells"].values())=={"rgb(140, 191, 255)"} for r in own),own
    stopped=settings_obs["stopped-colors"]["observation"]["rows"]
    assert {r["message"] for r in stopped} >= fixture_messages
    assert all(set(r["cells"].values())=={"rgb(134, 239, 172)"} for r in stopped if r.get("highlight")=="own_call")
    argv=[json.loads(line) for line in argv_log.read_text().splitlines()]
    assert argv and all("-d" in args and args[args.index("-d")+1]=="3" for args in argv),argv
    shutil.copyfile(argv_log,out/"settings-jt9-argv.jsonl")
    assert any(r.get("highlight") in ("new_grid","new_dxcc") for r in colors["rows"]),colors["rows"]
    freqs=settings_obs["frequencies"]["observation"]["preferences"]
    assert any(r["mode"]=="FT8" and r["meters"]==20 and r["region"]==3 and not r["enabled"] for r in freqs["workingFrequencies"])
    assert any(r["mode"]=="FT4" and r["meters"]==20 and r["region"]==3 and r["dial_hz"]==14080100 for r in freqs["workingFrequencies"])
    ft4_only=settings_obs["feed-ft4-only"]
    assert ft4_only["observation"]["invalidDialUntouched"]
    slices = ft4_only["state"]["sessionRequested"]["slices"]
    assert sorted((s["mode"], s["dialHz"]) for s in slices) == [("FT4", 14080100), ("PSK31", 14070000)], slices
    assert {r["mode"] for r in ft4_only["state"]["records"]}=={"FT4"}
    assert all(r["dialHz"]==14080100 for r in ft4_only["state"]["records"])
    assert {"CQ K2ABC FN31","K2ABC W1XYZ -09"}.issubset(r["message"] for r in ft4_only["state"]["records"])
    assert ft4_only["state"]["sessionId"]!=mixed["state"]["sessionId"]
    assert ft4_only["observation"]["preferences"]["settings"]["audio"]["listen_output"]=="smoke-disconnected"
    assert ft4_only["state"]["phase"]=="running" and ft4_only["state"]["listen"]["phase"]=="audioUnavailable"
    assert any(row.get("award") == "award_entity" for row in settings_obs["award-feed"]["observation"]["rows"])
    assert ft4_only["state"]["listen"]["error"] and ft4_only["observation"]["audioErrorStatus"],ft4_only["state"]["listen"]
    restart=settings_run(["restart","done"],False)["restart"]["observation"]
    assert set(restart["panes"]) == set(all_feed["panes"])
    for mode, pane in restart["panes"].items():
        hidden = mode in ("JS8Call", "Olivia", "RTTY")
        assert pane["hidden"] == hidden and (pane["width"] == 0 if hidden else pane["width"] > 0), (mode, pane)
    assert restart["call"]=="K1ABC" and restart["grid"]=="FN42hn"
    assert not restart["preferences"]["reporter"]["enabled"]
    assert restart["preferences"]["clockSync"]=="unavailable"
    assert restart["preferences"]["settings"]["audio"]["listen_output"]=="smoke-disconnected"
    assert len(rtl_requests)>=2
    for index,packet in enumerate(datagrams):
        assert packet[:2]==b"\x00\x0a" and int.from_bytes(packet[2:4],"big")==len(packet)<=952
        (out/f"settings-loopback-{index:02}.ipfix").write_bytes(packet)
    print("Validated packaged settings, actual mixed/FT4-only live decode, repaint and loopback spotting:",out)
finally:
    settings_stop.set()
