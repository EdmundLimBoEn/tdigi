import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { Scope } from "../ui/spectrum.js";
import { ReceiverSettings, settingsShortcut } from "../ui/settings.js";

const html = readFileSync(new URL("../ui/index.html", import.meta.url), "utf8");

function sourceDefaults(el) {
  for (const [, id, attributes] of html.matchAll(/<input id="(ic7760-[\w-]+)"([^>]*)>/g)) {
    el(id).value = attributes.match(/value="([^"]*)"/)?.[1] ?? "";
  }
  for (const [, id, options] of html.matchAll(/<select id="(ic7760-[\w-]+)"[^>]*>(.*?)<\/select>/gs)) {
    const choices = [...options.matchAll(/<option value="([^"]+)"([^>]*)>([^<]+)<\/option>/g)];
    el(id).options = choices.map(([, value, , label]) => [value, label]);
    el(id).value = (choices.find(([, , attrs]) => /\bselected\b/.test(attrs)) ?? choices[0])[1];
  }
}

test("IC-7760 selection sends the configured port and audio mapping", async () => {
  const elements = new Map();
  const element = id => {
    if (!elements.has(id)) elements.set(id, {
      value: "", valueAsNumber: 0, checked: false, querySelectorAll: () => [],
      querySelector: () => ({}), addEventListener() {}, append() {}, focus() {}, replaceChildren() {},
    });
    return elements.get(id);
  };
  globalThis.document = { getElementById: element, createElement: () => ({}) };
  globalThis.Option = class { constructor(label, value) { this.value = value; } };
  try {
    const state = { configRevision: 0, enabledSourceTypes: ["ic7760"] };
    const sent = [];
    sourceDefaults(element);
    const settings = new ReceiverSettings(async (command, args) => {
      if (command === "list_audio_inputs") return [["test-input", "USB audio"]];
      assert.equal(command, "select_source"); sent.push(args.selection); return state;
    }, () => state, () => {}, () => {}, () => {});
    settings.preferences.refresh = async () => {};
    element("kind").value = "ic7760";
    element("ic7760-port").value = "/dev/ttyUSB1";
    element("ic7760-virtual-port").value = "b";
    element("ic7760-address").value = "B2";
    element("ic7760-baud").valueAsNumber = 19200;
    await element("ic7760-audio-scan").onclick();
    element("ic7760-audio").value = "test-input";
    element("ic7760-channel").valueAsNumber = 1;
    element("ic7760-receiver").value = "sub";
    await settings.selectSource();
    assert.deepEqual(sent, [{ type: "ic7760", port: "/dev/ttyUSB1", virtualPort: "b", baud: 19200,
      address: 0xb2, pttMethod: "cat", audioDevice: "test-input", audioChannel: 1, receiver: "sub" }]);
  } finally { delete globalThis.document; delete globalThis.Option; }
});

test("port suggestions leave a manually configured port untouched", async () => {
  const nodes = {};
  const element = id => nodes[id] ??= { value: "", querySelectorAll: () => [], querySelector: () => ({}), addEventListener() {}, append() {}, replaceChildren(...options) { this.options = options; } };
  globalThis.document = { getElementById: element, createElement: () => ({}) };
  globalThis.Option = class { constructor(label, value) { this.value = value; } };
  try {
    new ReceiverSettings(async command => {
      assert.equal(command, "list_serial_ports");
      return ["/dev/cu.usbserial-A"];
    });
    element("ic7760-port").value = "/dev/cu.usbserial-B";
    await element("ic7760-port").onfocus();
    assert.equal(element("serial-ports").options[0].value, "/dev/cu.usbserial-A");
    assert.equal(element("ic7760-port").value, "/dev/cu.usbserial-B");
  } finally { delete globalThis.document; delete globalThis.Option; }
});

test("settings uses Command on Mac and Control elsewhere", () => {
  const command = { key: ",", metaKey: true, ctrlKey: false };
  const control = { key: ",", metaKey: false, ctrlKey: true };
  for (const platform of ["MacIntel", "Linux x86_64", "Win32"]) {
    assert.equal(settingsShortcut(command, platform), platform === "MacIntel");
    assert.equal(settingsShortcut(control, platform), platform !== "MacIntel");
    assert.equal(settingsShortcut({ ...command, ctrlKey: true }, platform), false);
  }
});

function serialPicker(t, revision = 7) {
  const elements = new Map();
  const el = id => {
    if (!elements.has(id)) elements.set(id, {
      value: "", options: [], querySelectorAll: () => [], addEventListener() {}, append() {},
      focus() {}, scrollIntoView() {}, removeAttribute() {}, replaceChildren(...options) { this.options = options; },
      get valueAsNumber() { return this.value === "" ? NaN : Number(this.value); },
    });
    return elements.get(id);
  };
  const drawer = new EventTarget();
  drawer.showModal = () => { drawer.open = true; };
  drawer.close = () => { drawer.open = false; drawer.dispatchEvent(new Event("close")); };
  elements.set("drawer", drawer);
  globalThis.document = { getElementById: el, createElement: () => ({}) };
  globalThis.Option = class { constructor(label, value) { this.value = value; } };
  t.after(() => { drawer.close(); delete globalThis.document; delete globalThis.Option; });
  sourceDefaults(el);
  const state = { configRevision: 7, enabledSourceTypes: ["ic7760"],
    requested: { source: "ic7760", centerHz: 14_030_000, offsetHz: 0, rateHz: 48_000 } };
  const source = { type: "ic7760", port: "/dev/ttyUSB2", baud: 9600, address: 0xa4, ptt_method: "rts",
    virtual_port: "a", audio_device: "default", audio_channel: 0, receiver: "main", rate: 48_000, freq_hz: 14_030_000 };
  const snapshot = { revision, settings: { source, swl: true, transmit: { enabled: false, ptt: null } } };
  const calls = [], sent = [];
  const settings = new ReceiverSettings(async (command, args) => {
    calls.push(command);
    if (command === "radio_manifests") return [
      { id: "file", label: "File", enabled: true }, { id: "ic7760", label: "Icom IC-7760", enabled: true },
    ];
    if (command === "qrz_status") return {};
    if (command === "get_settings") return structuredClone(snapshot);
    if (command === "select_source") {
      sent.push(args);
      const { port, baud, address, pttMethod } = args.selection;
      snapshot.settings.source = { ...source, port, baud, address, ptt_method: pttMethod };
      snapshot.revision = ++state.configRevision;
      state.requested.source = "ic7760";
      return state;
    }
    assert.fail(command);
  }, () => state, () => {}, () => settings.updateControls(false, false), (view, rebuild) => {
    if (rebuild) settings.revision = view.revision;
  });
  settings.preferences.load = () => {};
  const open = async () => {
    await settings.open();
    settings.preferences.tab("receiver");
    el("source-picker").open = true;
    el("kind").value = "ic7760";
    el("kind").onchange();
  };
  const submit = async () => {
    el("source-form").onsubmit(new Event("submit", { cancelable: true }));
    await new Promise(setImmediate);
  };
  return { settings, el, drawer, state, snapshot, calls, sent, open, submit };
}

test("reselecting the saved IC-7760 port keeps baud, hexadecimal CI-V address and RTS", async t => {
  const { settings, el, snapshot, calls, sent, open, submit } = serialPicker(t);
  await open();
  assert.deepEqual(calls, ["qrz_status", "radio_manifests", "get_settings"]);
  const initialPort = el("ic7760-port").value;
  el("ic7760-port").value = snapshot.settings.source.port;
  await submit();
  assert.deepEqual(sent, [{ expectedRevision: 7, selection: {
    type: "ic7760", port: "/dev/ttyUSB2", virtualPort: "a", baud: 9600, address: 0xa4, pttMethod: "rts",
    audioDevice: "default", audioChannel: 0, receiver: "main",
  } }]);
  assert.equal(initialPort, "/dev/ttyUSB2");
  assert.equal(el("ic7760-address").value, "A4");
  assert.deepEqual(settings.preferences.snapshot.settings.transmit, { enabled: false, ptt: null });
});

test("IC-7760 serial edits survive refresh and reopening without changing transmit consent", async t => {
  const { settings, el, drawer, snapshot, sent, open, submit } = serialPicker(t);
  snapshot.settings.transmit = { enabled: true, ptt: { kind: "ic7760" } };
  await open();
  el("ic7760-port").value = " COM7 ";
  el("ic7760-baud").value = "4800";
  el("ic7760-address").value = "0b";
  el("ic7760-keying").value = "dtr";
  await settings.preferences.refresh();
  drawer.close();
  await open();
  assert.deepEqual(sent, []);
  await submit();
  assert.deepEqual(sent[0].selection, {
    type: "ic7760", port: "COM7", virtualPort: "a", baud: 4800, address: 0x0b, pttMethod: "dtr",
    audioDevice: "default", audioChannel: 0, receiver: "main",
  });
  assert.deepEqual(settings.preferences.snapshot.settings.transmit, snapshot.settings.transmit);
  assert.equal(el("ic7760-port").value, "COM7");
  assert.equal(el("ic7760-address").value, "0B");
});

test("an IC-7760 snapshot must match the live revision before restoring or submitting", async t => {
  const { settings, el, snapshot, sent, open, submit } = serialPicker(t, 6);
  await open();
  assert.equal(el("ic7760-port").value, "");
  assert.equal(el("ic7760-baud").value, "19200");
  assert.equal(el("ic7760-address").value, "B2");
  assert.equal(el("select-source").disabled, true);
  await submit();
  assert.deepEqual(sent, []);
  snapshot.revision = 7;
  snapshot.settings.source.ptt_method = "dtr";
  snapshot.settings.source.address = 10;
  await settings.preferences.refresh();
  assert.equal(el("select-source").disabled, false);
  assert.equal(el("ic7760-address").value, "0A");
  await submit();
  assert.equal(sent[0].selection.pttMethod, "dtr");
  assert.equal(sent[0].selection.address, 10);
});

test("a different saved radio replaces pending serial and keying edits together", async t => {
  const { settings, el, state, snapshot, sent, open, submit } = serialPicker(t);
  await open();
  el("ic7760-baud").value = "38400";
  el("ic7760-keying").value = "cat";
  state.configRevision++;
  settings.loadReceiver(state);
  settings.updateControls(false, false);
  assert.equal(el("select-source").disabled, true);
  await submit();
  assert.deepEqual(sent, []);
  snapshot.revision = state.configRevision;
  Object.assign(snapshot.settings.source, { port: "COM8", address: 0x8e, ptt_method: "dtr" });
  await settings.preferences.refresh();
  assert.equal(el("select-source").disabled, false);
  assert.deepEqual(sent, []);
  await submit();
  assert.deepEqual(sent[0], { expectedRevision: 8, selection: {
    type: "ic7760", port: "COM8", virtualPort: "a", baud: 9600, address: 0x8e, pttMethod: "dtr",
    audioDevice: "default", audioChannel: 0, receiver: "main",
  } });
});

test("an active receiver tab can use refreshed serial settings without rebasing other edits", async t => {
  const { settings, el, state, snapshot, sent, open, submit } = serialPicker(t);
  await open();
  // A station-only update can arrive while a receiver edit still uses revision 7.
  el("fallback").value = "/opt/test/jt9";
  el("ic7760-keying").value = "dtr";
  state.configRevision = 8;
  settings.updateControls(false, false);
  await submit();
  assert.deepEqual(sent, []);
  snapshot.revision = 8;
  await settings.preferences.refresh();
  assert.equal(settings.revision, 7);
  assert.equal(el("fallback").value, "/opt/test/jt9");
  assert.equal(el("select-source").disabled, false);
  await submit();
  assert.equal(sent[0].expectedRevision, 8);
  assert.equal(sent[0].selection.pttMethod, "dtr");
  assert.equal(sent[0].selection.port, "/dev/ttyUSB2");
});

test("another saved source clears the old radio's serial values and leaves CAT as the default", async t => {
  const { el, drawer, state, snapshot, sent, open, submit } = serialPicker(t);
  await open();
  assert.equal(el("ic7760-port").value, "/dev/ttyUSB2");
  el("ic7760-keying").value = "dtr";
  el("ic7760-port").value = "COM3";
  el("ic7760-virtual-port").value = "b";
  el("ic7760-receiver").value = "sub";
  el("ic7760-channel").value = "1";
  drawer.close();
  state.requested.source = "rtlTcp";
  snapshot.revision = ++state.configRevision;
  snapshot.settings.source = { type: "rtl_tcp", endpoint: "127.0.0.1:1234" };
  await open();
  assert.equal(el("ic7760-port").value, "");
  assert.deepEqual(el("ic7760-keying").options, [["cat", "CAT"], ["rts", "RTS"], ["dtr", "DTR"]]);
  el("ic7760-port").value = "COM9";
  await submit();
  assert.deepEqual(sent[0].selection, {
    type: "ic7760", port: "COM9", virtualPort: "a", baud: 19200, address: 0xb2, pttMethod: "cat",
    audioDevice: "default", audioChannel: 0, receiver: "main",
  });
});

test("radio scope is opt-in, restores with the audio mapping and disables keying", async t => {
  const { el, snapshot, sent, open, submit } = serialPicker(t);
  snapshot.settings.source.radio_scope = true;
  await open();
  assert.equal(el("ic7760-scope").value, "radio");
  assert.equal(el("ic7760-keying").disabled, true);
  assert.equal(el("ic7760-scope-help").hidden, false);
  await submit();
  assert.equal(sent[0].selection.radioScope, true);
  assert.equal(sent[0].selection.audioDevice, "default");
  assert.equal(sent[0].selection.receiver, "main");
  el("ic7760-scope").value = "off";
  el("ic7760-scope").onchange();
  assert.equal(el("ic7760-keying").disabled, false);
  assert.equal(el("ic7760-scope-help").hidden, true);
});

test("a fixed radio scope accepts off-centre rows and tunes only the painted RF axis", () => {
  const scope = Object.create(Scope.prototype);
  Object.assign(scope, {sessionId: 42, schedule() {}, trimPending() {}, pendingFrames: [],
    canvas: {getBoundingClientRect: () => ({left: 10, width: 1000})}});
  scope.update({sessionId:42, phase:"running", effective:{readback:"ic7760Scope", centerHz:14_074_000}});
  const frame = {sessionId:42, sequence:7, dialHz:14_074_000, centerHz:14_100_000,
    viewRevision:3, viewLowHz:14_000_000, viewHighHz:14_200_000, bins:new Array(689).fill(100)};
  scope.receive(frame);
  assert.equal(scope.frame, frame);
  assert.equal(scope.radioTune(260), null);
  scope.renderEpoch = scope.mappingKey(frame);
  scope.paintedView = scope.viewOf(frame);
  assert.deepEqual(scope.radioTune(260), {sessionId:42, viewRevision:3, hz:14_050_000});
  scope.receive({...frame, sequence: 8});
  assert.equal(scope.radioTune(260).hz, 14_050_000);
  scope.receive({...frame, sequence: 9, viewRevision: 4});
  assert.equal(scope.radioTune(260), null);
  assert.deepEqual(scope.range(frame.bins), {low:0, high:200});
  assert.equal(scope.radioTune(1011), null);
  scope.radioScope = false;
  assert.equal(scope.radioTune(260), null);
});
