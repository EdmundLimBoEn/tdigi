import assert from "node:assert/strict";
import test from "node:test";
import { ReceiverSettings } from "../ui/settings.js";

test("the selected radio stream determines whether a slice offset is available", () => {
  const nodes = {};
  const element = id => nodes[id] ??= {
    value: "", checked: false, dataset: {}, querySelectorAll: () => [],
    addEventListener() {}, append() {},
  };
  globalThis.document = { getElementById: element, createElement: () => ({}) };
  try {
    const state = { enabledSourceTypes: ["driver"], requested: { source: "driver", zeroOffsetOnly: true } };
    const settings = new ReceiverSettings(() => {}, () => state, () => {}, () => {}, () => {});
    const offset = element("offset-input");
    offset.value = "4000";
    settings.updateControls(false, false);
    assert.equal(offset.disabled, true);
    assert.equal(Number(offset.value), 0);

    state.requested.zeroOffsetOnly = false;
    offset.value = "-2000";
    settings.updateControls(false, false);
    assert.equal(offset.disabled, false);
    assert.equal(Number(offset.value), -2000);
  } finally {
    delete globalThis.document;
  }
});
