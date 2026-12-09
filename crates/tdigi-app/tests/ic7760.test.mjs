import assert from "node:assert/strict";
import test from "node:test";
import { ReceiverSettings } from "../ui/settings.js";

test("IC-7760 selection sends the configured port and audio mapping", async () => {
  const elements = new Map();
  const element = id => {
    if (!elements.has(id)) elements.set(id, {
      value: "", valueAsNumber: 0, checked: false, querySelectorAll: () => [],
      querySelector: () => ({}), addEventListener() {}, append() {}, focus() {},
    });
    return elements.get(id);
  };
  globalThis.document = { getElementById: element, createElement: () => ({}) };
  try {
    const state = { configRevision: 0, enabledSourceTypes: ["ic7760"] };
    const sent = [];
    const settings = new ReceiverSettings(async (command, args) => {
      assert.equal(command, "select_source"); sent.push(args.selection); return state;
    }, () => state, () => {}, () => {}, () => {});
    settings.preferences.refresh = async () => {};
    element("kind").value = "ic7760";
    element("ic7760-port").value = "/dev/ttyUSB1";
    element("ic7760-virtual-port").value = "b";
    element("ic7760-address").value = "B2";
    element("ic7760-baud").valueAsNumber = 19200;
    element("ic7760-ptt").value = "rts";
    element("ic7760-audio").value = "test-input";
    element("ic7760-channel").valueAsNumber = 1;
    element("ic7760-receiver").value = "sub";
    await settings.selectSource();
    assert.deepEqual(sent, [{ type: "ic7760", port: "/dev/ttyUSB1", virtualPort: "b", baud: 19200,
      address: 0xb2, pttMethod: "rts", audioDevice: "test-input", audioChannel: 1, receiver: "sub" }]);
  } finally { delete globalThis.document; }
});
