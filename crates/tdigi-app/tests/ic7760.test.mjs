import assert from "node:assert/strict";
import test from "node:test";
import { ReceiverSettings, settingsShortcut } from "../ui/settings.js";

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
    await settings.scanAudio();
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
