import assert from "node:assert/strict";
import test from "node:test";
import { ReceiverSettings } from "../ui/settings.js";

const sdr = (id, serial, driver = "rtlsdr", label = "RTL-SDR") => ({ id, driver, serial, label });

function picker(t, kind, profile) {
  const elements = new Map([["drawer", new EventTarget()]]);
  const el = id => {
    if (!elements.has(id)) elements.set(id, {
      value: "", querySelectorAll: () => [], addEventListener() {}, append() {}, focus() { document.activeElement = this; }, scrollIntoView() {},
      get valueAsNumber() { return Number(this.value); },
    });
    return elements.get(id);
  };
  globalThis.document = { getElementById: el, createElement: () => ({}) };
  globalThis.Option = class {
    constructor(label, value) { this.label = label; this.value = value; }
  };
  t.after(() => { delete globalThis.document; delete globalThis.Option; });
  const soapy = kind === "soapy";
  const usb = kind === "usbAudio";
  const device = el(soapy ? "device" : usb ? "usb-device" : "ic7760-audio");
  const channel = el(soapy ? "channel" : usb ? "usb-channel" : "ic7760-channel");
  const submit = el("select-source");
  // A single-select picks its first enabled option when its children are replaced.
  device.replaceChildren = function (...options) {
    this.options = options;
    this.value = options.find(option => !option.disabled)?.value ?? "";
  };
  device.append = function (option) {
    this.options.push(option);
    if (this.options.length === 1) this.value = option.value;
  };
  device.replaceChildren(soapy ? new Option("Scan to find a device", "") : new Option("System default", "default"));
  channel.value = usb ? "mono" : "0";
  if (!soapy) {
    const other = el(usb ? "ic7760-audio" : "usb-device");
    other.replaceChildren = device.replaceChildren;
    other.replaceChildren(new Option("System default", "default"));
  }
  el("kind").value = kind;
  el("drawer").open = true;
  el("supported-rates").replaceChildren = () => {};
  el("gain-mode").options = [];
  el("gain-input").removeAttribute = () => {};
  el("ic7760-virtual-port").value = "a";
  el("ic7760-address").value = "B2";
  el("ic7760-baud").value = "19200";
  el("ic7760-keying").value = "cat";
  el("ic7760-receiver").value = "main";
  const state = { configRevision: 7, enabledSourceTypes: [kind] };
  const sent = [];
  let catalog;
  const settings = new ReceiverSettings(async (command, args) => {
    if (profile && (command === "get_settings" || command === "reload_settings")) return structuredClone(profile);
    if (command === "select_source") {
      sent.push(args);
      return profile ? { ...state, configRevision: profile.revision } : state;
    }
    assert.equal(command, soapy ? "list_sources" : "list_audio_inputs");
    return soapy ? { soapyAvailable: true, devices: await catalog } : catalog;
  }, () => state, view => Object.assign(state, view), () => settings.updateControls(false, false), (view, rebuild) => {
    if (rebuild) settings.revision = view.revision;
  });
  settings.preferences.updateControls = () => {};
  if (profile) settings.preferences.load = () => {};
  else settings.preferences.refresh = async () => {};
  settings.loadReceiver(state);
  settings.updateControls(false, false);
  const scan = devices => {
    catalog = devices;
    return el(soapy ? "scan" : el("kind").value === "usbAudio" ? "usb-scan" : "ic7760-audio-scan").onclick();
  };
  const choose = id => {
    assert.ok(device.options.some(option => option.value === id && !option.disabled));
    device.value = id;
    device.onchange();
  };
  return { el, settings, scan, choose, device, channel, submit, sent };
}

test("Soapy keeps a unique driver and serial across reorder and submits the new scan ID", async t => {
  const { settings, scan, choose, device, channel, submit, sent } = picker(t, "soapy");
  assert.equal(submit.disabled, true);
  await scan([sdr("1/0", "A"), sdr("1/1", "B")]);
  assert.equal(device.value, "");
  assert.equal(submit.disabled, true);
  assert.equal(device.options[0].label, "Choose a device");
  channel.value = "3";
  choose("1/1");
  assert.equal(channel.valueAsNumber, 0);
  channel.value = "2";
  await scan([sdr("2/0", "B", "airspy"), sdr("2/1", "A"), sdr("2/2", "B", "rtlsdr", "Renamed")]);
  assert.equal(device.value, "2/2");
  assert.equal(submit.disabled, false);
  await settings.selectSource();
  assert.deepEqual(sent, [{ selection: { type: "soapy", id: "2/2", channel: 2 }, expectedRevision: 7 }]);
});

test("an RTL-SDR model change requires a fresh choice even with the same unique serial", async t => {
  const p = picker(t, "soapy");
  const blog = (id, model) => ({ ...sdr(id, "00000001"), model });
  await p.scan([blog("1/0", "blogV4"), sdr("1/1", "B")]);
  p.choose("1/0");
  p.channel.value = "1";
  await p.scan([blog("2/0", "blogV4Lite")]);
  assert.equal(p.device.value, "");
  assert.equal(p.submit.disabled, true);
  await p.settings.selectSource();
  assert.deepEqual(p.sent, []);
  p.choose("2/0");
  await p.settings.selectSource();
  assert.deepEqual(p.sent[0].selection, { type: "soapy", id: "2/0", channel: 0 });
});

test("first Soapy scan keeps the saved RX channel only for a unique matching receiver", async t => {
  const source = { type: "soapy", driver: "lime", serial: "A", channel: 1 };
  const device = { ...sdr("1/0", "A", "lime"), model: "other" };
  const other = { ...device, serial: "B", id: "1/1" };
  const p = picker(t, "soapy");
  p.settings.preferences.snapshot = { revision: 7, settings: { source }, soapyModel: "other" };
  await p.scan([other, device]);
  await p.settings.selectSource();
  assert.deepEqual(p.sent[0].selection, { type: "soapy", id: "1/0", channel: 1 });
  for (const [devices, revision] of [
    [[other], 7], [[device, { ...device, id: "1/1" }], 7], [[device], 6],
    [[{ ...device, model: "blogV4" }], 7],
  ]) {
    const q = picker(t, "soapy");
    q.settings.preferences.snapshot = { revision, settings: { source }, soapyModel: "other" };
    await q.scan(devices);
    assert.equal(q.submit.disabled, true);
    await q.settings.selectSource();
    assert.deepEqual(q.sent, []);
  }
});

test("an active receiver with no current settings snapshot cannot silently switch devices", async t => {
  for (const kind of ["soapy", "ic7760", "usbAudio"]) {
    const p = picker(t, kind);
    const state = p.settings.getState();
    state.requested = { source: kind, centerHz: 14_074_000, offsetHz: 0, rateHz: 48_000 };
    p.settings.loadReceiver(state);
    await p.scan(kind === "soapy" ? [sdr("1/0", "B")] : [["usb-b", "Codec"]]);
    assert.equal(p.device.value, "");
    assert.equal(p.submit.disabled, true);
    await p.settings.selectSource();
    assert.deepEqual(p.sent, []);
  }
});

test("first IC-7760 input refresh preserves the saved mapping or requires a new choice", async t => {
  for (const [id, receiver] of [["line-in", "sub"], ["default", "main"], ["missing", "sub"]]) {
    const p = picker(t, "ic7760");
    const source = { type: "ic7760", port: "/dev/ttyUSB1", virtual_port: "b", receiver,
      audio_device: id, audio_channel: 1 };
    p.settings.preferences.snapshot = { revision: 7, settings: { source } };
    p.settings.loadReceiver(p.settings.getState());
    p.settings.updateControls(false, false);
    p.el("ic7760-port").value = source.port;
    if (id !== "default") {
      assert.equal(p.device.value, "");
      await p.settings.selectSource();
      assert.deepEqual(p.sent, []);
    }
    await p.scan([["usb-a", "Codec"], ["line-in", "Codec"]]);
    await p.settings.selectSource();
    if (id === "missing") {
      assert.deepEqual(p.sent, []);
      assert.equal(p.submit.disabled, true);
      await p.scan([["missing", "Codec"]]);
      assert.equal(p.device.value, "");
      p.choose("missing");
      assert.equal(p.channel.valueAsNumber, 0);
    } else {
      assert.deepEqual(p.sent[0].selection, {
        type: "ic7760", port: source.port, virtualPort: "b", baud: 19200, address: 0xb2,
        pttMethod: "cat", audioDevice: id, audioChannel: 1, receiver,
      });
    }
  }
});

test("IC-7760 restores the receiver independently of channel and keeps edits across reopening", async t => {
  const { el, settings, channel, scan, sent } = picker(t, "ic7760");
  const source = { type: "ic7760", virtual_port: "a", receiver: "sub", audio_device: "line-in", audio_channel: 0 };
  settings.getState().requested = { source: "ic7760", centerHz: 14_074_000, offsetHz: 0, rateHz: 48_000 };
  const drawer = el("drawer");
  drawer.open = false;
  drawer.showModal = () => { drawer.open = true; };
  drawer.close = () => { drawer.open = false; drawer.dispatchEvent(new Event("close")); };
  t.after(() => clearInterval(settings.pollTimer));
  el("kind").replaceChildren = () => {};
  settings.setSourceManifests([{ id: "ic7760", label: "IC-7760", enabled: true }]);
  settings.qrz.open = async () => {};
  settings.preferences.open = async () => { settings.preferences.snapshot = { revision: 7, settings: { source } }; };
  const opener = el("source-picker-shortcut");
  await settings.open("receiver", opener);
  assert.equal(document.activeElement, el("tab-receiver"));
  assert.equal(el("source-picker").open, true);
  assert.equal(el("ic7760-receiver").value, "sub");
  assert.equal(el("ic7760-virtual-port").value, "a");
  assert.equal(channel.valueAsNumber, 0);
  el("ic7760-port").value = "/dev/ttyUSB1";
  el("ic7760-receiver").value = "main";
  el("ic7760-virtual-port").value = "b";
  channel.value = "1";
  for (let i = 0; i < 2; i++) {
    drawer.close();
    assert.equal(document.activeElement, i ? el("settings") : opener);
    await settings.open();
    await scan([["line-in", "Codec"]]);
  }
  await settings.selectSource();
  assert.deepEqual(sent[0].selection, {
    type: "ic7760", port: "/dev/ttyUSB1", virtualPort: "b", baud: 19200, address: 0xb2,
    pttMethod: "cat", audioDevice: "line-in", audioChannel: 1, receiver: "main",
  });
});

async function radioPicker(t) {
  const profile = { revision: 7, settings: { source: { type: "ic7760", port: "COM7",
    address: 0xb2, baud: 19200, ptt_method: "cat", virtual_port: "a",
    receiver: "main", audio_device: "default", audio_channel: 0 } } };
  const p = picker(t, "ic7760", profile);
  const state = p.settings.getState();
  state.requested = { source: "ic7760", centerHz: 14_074_000, offsetHz: 0, rateHz: 48_000 };
  await p.settings.preferences.open();
  p.settings.loadReceiver(state);
  p.settings.preferences.tab("receiver");
  return { ...p, state, profile };
}

for (const operation of ["Reload settings", "YAML import"]) {
  test(operation + " replaces the previous IC-7760 mapping in the open drawer", async t => {
    const { el, settings, profile, state, scan, device, submit, sent } = await radioPicker(t);
    profile.revision++;
    Object.assign(profile.settings.source, { port: "COM8", address: 0xa4, baud: 9600, ptt_method: "rts",
      audio_device: "line-in", audio_channel: 1, receiver: "sub", virtual_port: "b" });
    if (operation === "Reload settings") {
      settings.preferences.tab("general");
      await el("settings-reload").onclick();
      state.configRevision = profile.revision;
      settings.loadReceiver(state);
      settings.preferences.tab("receiver");
    } else {
      await scan([["usb-a", "Codec"]]);
      el("kind").value = "file";
      el("kind").onchange();
      el("config").value = "radio.yaml";
      await settings.selectSource();
      assert.equal(sent.shift().selection.type, "file");
    }
    el("kind").value = "ic7760";
    el("kind").onchange();
    assert.equal(device.value, "");
    assert.equal(submit.disabled, true);
    await settings.selectSource();
    assert.deepEqual(sent, []);
    await scan([["usb-a", "Codec"], ["line-in", "Codec"]]);
    await settings.selectSource();
    assert.deepEqual(sent, [{ expectedRevision: 8, selection: {
      type: "ic7760", port: "COM8", virtualPort: "b", baud: 9600, address: 0xa4,
      pttMethod: "rts", audioDevice: "line-in", audioChannel: 1, receiver: "sub",
    } }]);
  });
}

test("a matching settings poll unlocks IC-7760 selection without rebasing other receiver edits", async t => {
  const { settings, el, profile, state, submit, sent, scan, choose, channel } = await radioPicker(t);
  await scan([["usb-a", "Codec"]]);
  choose("usb-a");
  channel.value = "1";
  el("fallback").value = "/pending/decoder";
  // While Receiver is active, status events update controls but leave its draft alone.
  state.configRevision++;
  settings.updateControls(false, false);
  assert.equal(submit.disabled, true);
  await settings.selectSource();
  assert.deepEqual(sent, []);
  profile.revision = state.configRevision;
  await settings.preferences.refresh();
  assert.equal(submit.disabled, false);
  assert.equal(settings.revision, 7);
  assert.equal(el("fallback").value, "/pending/decoder");
  await settings.selectSource();
  assert.equal(sent[0].expectedRevision, 8);
  assert.equal(sent[0].selection.audioDevice, "usb-a");
  assert.equal(sent[0].selection.audioChannel, 1);
});

test("a delayed settings reply cannot roll back the IC-7760 picker or select a missing input", async t => {
  const { settings, profile, state, submit, sent, scan, device } = await radioPicker(t);
  state.configRevision++;
  settings.loadReceiver(state);
  await settings.preferences.refresh(true);
  assert.equal(settings.revision, 8);
  assert.equal(submit.disabled, true);
  profile.revision = state.configRevision;
  profile.settings.source.audio_device = "usb-b";
  await settings.preferences.refresh();
  await scan([["usb-a", "Codec"]]);
  profile.revision = ++state.configRevision;
  await settings.preferences.refresh();
  await scan([["usb-b", "Codec"]]);
  assert.equal(device.value, "");
  assert.equal(submit.disabled, true);
  await settings.selectSource();
  assert.deepEqual(sent, []);
});

test("losing a Soapy device never falls back to another device, even after another scan", async t => {
  const { settings, scan, choose, device, channel, submit, sent } = picker(t, "soapy");
  await scan([]);
  assert.equal(submit.disabled, true);
  await scan([sdr("1/0", "A")]);
  assert.equal(device.value, "1/0");
  channel.value = "3";
  for (const list of [[sdr("2/0", "B")], [], [sdr("4/0", "B")]]) {
    await scan(list);
    assert.equal(device.value, "");
    assert.equal(submit.disabled, true);
    await settings.selectSource();
    assert.equal(sent.length, 0);
  }
  choose("4/0");
  assert.equal(submit.disabled, false);
  await settings.selectSource();
  assert.deepEqual(sent[0].selection, { type: "soapy", id: "4/0", channel: 0 });
});

test("Soapy needs a nonblank identity unique in both scans, even if a label matches", async t => {
  const { settings, scan, choose, device, submit, sent } = picker(t, "soapy");
  const a = sdr("1/0", "A"), b = sdr("2/0", "A");
  for (const [before, after] of [
    [[a, sdr("1/1", "A")], [b]],
    [[a], [b, sdr("2/1", "A", "rtlsdr", "Other")]],
    [[sdr("1/0", "")], [sdr("2/0", "")]],
    [[sdr("1/0", "  ")], [sdr("2/0", "  ")]],
    [[sdr("1/0", "A", "")], [sdr("2/0", "A", "")]],
    [[a], [sdr("2/0", "A", "airspy")]],
  ]) {
    await scan(before);
    choose("1/0");
    await scan(after);
    assert.equal(device.value, "");
    assert.equal(submit.disabled, true);
    await settings.selectSource();
  }
  assert.deepEqual(sent, []);
});

test("a failed Soapy scan invalidates previous IDs and blocks direct submission", async t => {
  const { settings, scan, device, submit, sent, el } = picker(t, "soapy");
  await scan([sdr("1/0", "A")]);
  await scan(Promise.reject(new Error("Scan failed")));
  assert.equal(el("settings-error").textContent, "Scan failed");
  assert.equal(el("scan-status").textContent, "");
  assert.equal(device.value, "");
  assert.equal(submit.disabled, true);
  device.value = "1/0";
  await settings.selectSource();
  assert.deepEqual(sent, []);
  await scan([sdr("3/0", "B")]);
  assert.equal(device.value, "");
});

test("a Soapy rescan uses the latest choice, and closing Settings discards pending results", async t => {
  const { el, settings, scan, choose, device, sent } = picker(t, "soapy");
  await scan([sdr("1/0", "A"), sdr("1/1", "B")]);
  let finish;
  const pending = scan(new Promise(resolve => { finish = resolve; }));
  choose("1/1");
  finish([sdr("2/0", "A"), sdr("2/1", "B")]);
  await pending;
  assert.equal(device.value, "2/1");

  const next = scan(new Promise(resolve => { finish = resolve; }));
  el("drawer").open = false;
  finish([sdr("3/0", "B")]);
  await next;
  el("drawer").dispatchEvent(new Event("close"));
  assert.equal(device.value, "");
  assert.equal(el("scan-status").textContent, "");
  await settings.selectSource();
  assert.deepEqual(sent, []);
});

test("IC-7760 keeps the input ID and channel when labels are duplicated or change", async t => {
  const { el, settings, scan, choose, device, channel, submit, sent } = picker(t, "ic7760");
  el("ic7760-port").value = "/dev/ttyUSB1";
  el("ic7760-virtual-port").value = "b";
  el("ic7760-receiver").value = "sub";
  assert.equal(submit.disabled, false);
  await scan([["usb-a", "Codec"], ["usb-b", "Codec"]]);
  assert.equal(device.value, "default");
  choose("usb-b");
  channel.value = "1";
  await scan([["usb-b", "Radio"], ["usb-a", "Codec"]]);
  assert.equal(device.value, "usb-b");
  await settings.selectSource();
  assert.deepEqual(sent, [{ expectedRevision: 7, selection: {
    type: "ic7760", port: "/dev/ttyUSB1", virtualPort: "b", baud: 19200, address: 0xb2,
    pttMethod: "cat", audioDevice: "usb-b", audioChannel: 1, receiver: "sub",
  } }]);
});

test("a missing IC-7760 input requires a choice, including for System default", async t => {
  const { el, settings, scan, choose, device, channel, submit, sent } = picker(t, "ic7760");
  el("ic7760-port").value = "/dev/ttyUSB1";
  await scan([["usb-a", "Codec"]]);
  choose("usb-a");
  channel.value = "1";
  for (const list of [[["usb-b", "Codec"]], []]) {
    await scan(list);
    assert.equal(device.value, "");
    assert.equal(device.options[0].label, "Choose an audio input");
    assert.equal(submit.disabled, true);
    await settings.selectSource();
    assert.equal(sent.length, 0);
  }
  device.value = "usb-a";
  await settings.selectSource();
  assert.deepEqual(sent, []);
  choose("default");
  assert.equal(submit.disabled, false);
  await settings.selectSource();
  assert.equal(sent[0].selection.audioDevice, "default");
  assert.equal(sent[0].selection.audioChannel, 0);
});

test("an input refresh cannot undo a more recent choice or submit while pending", async t => {
  const { settings, scan, choose, device, submit, sent } = picker(t, "ic7760");
  const inputs = [["usb-a", "A"], ["usb-b", "B"]];
  await scan(inputs);
  choose("usb-a");
  let finish;
  const pending = scan(new Promise(resolve => { finish = resolve; }));
  assert.equal(submit.disabled, true);
  await settings.selectSource();
  assert.deepEqual(sent, []);
  choose("usb-b");
  finish(inputs);
  await pending;
  assert.equal(device.value, "usb-b");
});

test("changing source while refreshing inputs discards stale results and errors", async t => {
  const { el, scan, choose, device } = picker(t, "ic7760");
  await scan([["usb-a", "A"]]);
  choose("usb-a");
  for (const failed of [false, true]) {
    const pending = scan(failed ? Promise.reject(new Error("Old scan")) : []);
    el("kind").value = "file";
    el("kind").onchange();
    await pending;
    assert.equal(device.value, "usb-a");
    assert.equal(el("settings-error").textContent, "");
    el("kind").value = "ic7760";
    el("kind").onchange();
  }
});

for (const channel of ["mono", "iq"]) {
  test("a saved USB " + channel + " input keeps its channel, swap and CAT settings across rescans", async t => {
    const { settings, el, scan, device, submit, sent } = picker(t, "usbAudio");
    const iq = channel === "iq";
    const options = { device: "line-b", channel, swap: iq, rigctld: "127.0.0.1:4532" };
    const source = { type: "driver", driver: "usbAudio", settings: options, rate: 96000, freq_hz: 7074000 };
    const state = settings.getState();
    state.requested = { source: iq ? "usbIq" : "usbAudio", centerHz: source.freq_hz, offsetHz: 0, rateHz: source.rate };
    settings.preferences.snapshot = { revision: 7, settings: { source } };
    settings.loadReceiver(state);
    settings.updateControls(false, false);
    assert.equal(device.value, "");
    assert.equal(submit.disabled, true);
    assert.equal(el("usb-swap").disabled, !iq);
    assert.equal(el("usb-center").readOnly, true);
    await scan([["line-a", "Codec"], ["line-b", "Codec"]]);
    assert.equal(device.value, "line-b");
    el("usb-rate").value = "48000";
    await scan([["line-b", "Renamed"], ["line-a", "Codec"]]);
    await settings.selectSource();
    assert.deepEqual(sent, [{ expectedRevision: 7, selection: {
      type: "usbAudio", rateHz: 48000, centerHz: source.freq_hz, settings: options,
    } }]);
  });
}

test("USB and IC-7760 scans keep independent choices and never use an implicit fallback", async t => {
  const { settings, el, scan, choose, device, submit, sent } = picker(t, "usbAudio");
  await scan([["line-b", "Codec"]]);
  choose("line-b");
  el("usb-channel").value = "iq";
  el("usb-channel").onchange();
  el("usb-swap").checked = true;
  el("kind").value = "ic7760";
  el("kind").onchange();
  await scan([["line-a", "Codec"]]);
  el("ic7760-audio").value = "line-a";
  el("ic7760-audio").onchange();
  el("ic7760-channel").value = "1";
  el("kind").value = "usbAudio";
  el("kind").onchange();
  assert.equal(device.value, "line-b");
  assert.equal(submit.disabled, false);
  await scan([["line-a", "Codec"]]);
  assert.equal(device.value, "");
  assert.equal(submit.disabled, true);
  await settings.selectSource();
  assert.deepEqual(sent, []);
  await scan([["line-b", "Codec"]]);
  assert.equal(device.value, "");
  choose("default");
  await settings.selectSource();
  assert.deepEqual(sent[0].selection.settings, { device: "default", channel: "iq", swap: true });
  assert.equal(el("ic7760-audio").value, "line-a");
  assert.equal(el("ic7760-channel").value, "1");
});

for (const [kind, cat] of [
  ["flrig", { flrig: "127.0.0.1:23456" }],
  ["native", { native: { model: "ic705", port: "COM7", baud: 9600, address: 0xA5 } }],
]) {
  test("a USB rescan preserves a saved " + kind + " controller", async t => {
    const { settings, scan, sent } = picker(t, "usbAudio");
    const options = { device: "line-b", channel: "left", swap: false, ...cat };
    const source = { type: "driver", driver: "usbAudio", settings: options, rate: 48000, freq_hz: 7074000 };
    const state = settings.getState();
    state.requested = { source: "usbAudio", centerHz: source.freq_hz, offsetHz: 0, rateHz: source.rate };
    settings.preferences.snapshot = { revision: 7, settings: { source } };
    settings.loadReceiver(state);
    await scan([["line-a", "Codec"], ["line-b", "Codec"]]);
    await scan([["line-b", "Renamed"]]);
    await settings.selectSource();
    assert.deepEqual(sent[0].selection.settings, options);
  });
}

test("G90 pairs DE-19 on selection, locks mono, and accepts manual CE-19 overrides", async t => {
  const { settings, el, choose, channel, sent, device } = picker(t, "usbAudio");
  const normal = settings.invoke;
  const inputs = [["other", "USB Audio"], ["codec", "USB Audio"]];
  let detected = { input: "codec", output: "out", port: "COM9" };
  settings.invoke = async (cmd, args) => {
    if (cmd === "list_audio_inputs") return inputs;
    if (cmd === "detect_de19") {
      assert.deepEqual(args.inputs, inputs);
      return detected;
    }
    return normal(cmd, args);
  };
  channel.value = "iq";
  el("usb-swap").checked = true;
  el("usb-radio").value = "xiegu-g90";
  await el("usb-radio").onchange(new Event("change"));
  assert.equal(device.value, "codec");
  assert.equal(channel.disabled, true);
  assert.equal(el("g90-setup").hidden, false);
  await settings.selectSource();
  assert.deepEqual(sent[0].selection.settings, {
    device: "codec", channel: "mono", swap: false,
    native: { model:"xiegu-g90", port:"COM9", baud:19200, address:0x88 }
  });
  detected = null;
  await el("usb-radio").onchange(new Event("change"));
  assert.equal(device.value, "");
  assert.equal(el("native-port").value, "");
  assert.match(el("g90-match").textContent, /manually/);
  choose("other");
  el("native-port").value = "COM2";
  el("native-address").value = "70";
  await settings.selectSource();
  assert.equal(sent[1].selection.settings.device, "other");
  assert.equal(sent[1].selection.settings.native.port, "COM2");
  assert.equal(sent[1].selection.settings.native.address, 0x70);
});

test("IC-7760 Main IQ needs no audio, serial or transmit settings", async t => {
  const { settings, sent, submit, el } = picker(t, "ic7760-iq");
  assert.equal(submit.disabled, false);
  await settings.selectSource();
  assert.deepEqual(sent, [{ selection: { type: "ic7760-iq" }, expectedRevision: 7 }]);
  settings.loadReceiver({ requested: { source: "ic7760-iq", label: "Main", rateHz: 1920000, centerHz: 14074000, offsetHz: 0 },
    phase: "running", sessionRequested: { source: "ic7760-iq", rateHz: 1920000, centerHz: 7074000, offsetHz: 0 } });
  assert.equal(el("center-input").readOnly, true);
  assert.equal(el("center-input").valueAsNumber, 7074000);
  assert.equal(el("rate-input").readOnly, true);
  assert.equal(el("gain-fields").hidden, true);
});
