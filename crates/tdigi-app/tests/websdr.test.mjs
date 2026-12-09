import assert from "node:assert/strict";
import test from "node:test";
import { ReceiverSettings } from "../ui/settings.js";

test("WebSDR consent and password are reset on endpoint changes", async () => {
  const elements = new Map();
  const element = id => {
    if (!elements.has(id)) elements.set(id, {
      value: "", checked: false, querySelectorAll: () => [], querySelector: () => ({}),
      addEventListener() {}, append() {},
    });
    return elements.get(id);
  };
  globalThis.document = { getElementById: element, createElement: () => ({}) };
  try {
    const url = element("websdr-url");
    const password = element("websdr-password");
    const consent = element("websdr-opt-in");
    const select = element("select-source");
    const state = { configRevision: 0, enabledSourceTypes: ["webSdr"] };
    const sent = [];
    element("kind").value = "webSdr";
    url.value = "wss://receiver-a.example";
    const settings = new ReceiverSettings(async (command, args) => {
      assert.equal(command, "select_source");
      sent.push(args.selection);
      return state;
    }, () => state, () => {}, () => settings.updateControls(false, false));
    settings.preferences.updateControls = () => {};
    settings.preferences.refresh = async () => {};

    password.value = "fixture-a";
    consent.checked = true;
    consent.onchange();
    assert.equal(select.disabled, false);

    url.value = "wss://receiver-b.example";
    url.oninput?.();
    assert.equal(consent.checked, false);
    assert.equal(password.value, "");
    assert.equal(select.disabled, true);
    await settings.selectSource();
    assert.equal(sent.length, 0);

    consent.checked = true;
    consent.onchange();
    await settings.selectSource();
    assert.deepEqual(sent, [{ type: "webSdr", url: url.value, password: null, optedIn: true }]);

    password.value = "fixture-b";
    url.value = "wss://receiver-c.example";
    await settings.selectSource();
    assert.equal(sent.length, 1);
    assert.equal(password.value, "");
  } finally {
    delete globalThis.document;
  }
});
