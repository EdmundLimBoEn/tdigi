import assert from "node:assert/strict";
import test from "node:test";
import { ReceiverSettings } from "../ui/settings.js";

test("USB audio selects one CAT endpoint and restores manual tuning", async () => {
  const nodes = {};
  const element = id => nodes[id] ??= {
    value: "", checked: false, querySelectorAll: () => [], querySelector: () => ({}),
    addEventListener() {}, append() {}, focus() {},
  };
  globalThis.document = { getElementById: element, createElement: () => ({}) };
  try {
    const state = { configRevision: 0, enabledSourceTypes: ["usbAudio"] };
    const sent = [];
    const settings = new ReceiverSettings(async (command, args) => {
      assert.equal(command, "select_source");
      sent.push(args.selection.settings);
      return state;
    }, () => state, () => {}, () => {}, () => {});
    settings.preferences.refresh = async () => {};
    element("kind").value = "usbAudio";
    settings.audioInputs["usb-device"] = new Set(["radio"]);
    element("usb-device").value = "radio";
    element("usb-channel").value = "left";
    element("usb-rate").valueAsNumber = 48000;
    element("usb-center").valueAsNumber = 14074000;
    const select = element("usb-cat-kind");
    select.value = "flrig";
    select.onchange();
    assert.equal(element("usb-center").readOnly, true);
    assert.equal(element("usb-cat").value, "127.0.0.1:12345");
    element("usb-cat").value = " 127.0.0.1:2222 ";
    await settings.selectSource();
    select.value = "rigctld";
    select.onchange();
    await settings.selectSource();
    select.value = "";
    select.onchange();
    assert.equal(element("usb-center").readOnly, false);
    assert.equal(element("usb-cat").disabled, true);
    await settings.selectSource();
    const audio = { device: "radio", channel: "left", swap: false };
    assert.deepEqual(sent, [
      { ...audio, flrig: "127.0.0.1:2222" },
      { ...audio, rigctld: "127.0.0.1:4532" },
      audio,
    ]);
  } finally { delete globalThis.document; }
});
