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

test("source picker follows registry availability and keeps selection across updates", () => {
  const elements = new Map();
  const element = id => {
    if (!elements.has(id)) elements.set(id, {
      value: "", checked: false, dataset: {}, querySelectorAll: () => [],
      addEventListener() {}, append() {},
      replaceChildren(...children) { this.children = children; this.replacements = (this.replacements ?? 0) + 1; },
    });
    return elements.get(id);
  };
  globalThis.document = { getElementById: element, createElement: () => ({}) };
  globalThis.Option = class { constructor(label, value) { this.label = label; this.value = value; } };
  try {
    const state = { enabledSourceTypes: ["file", "webSdr"], sourceManifests: [
      { id: "file", label: "File / receive YAML", enabled: true },
      { id: "soapy", label: "Local SDR (SoapySDR)", enabled: false },
      { id: "webSdr", label: "pending:websdr.option", enabled: true },
    ] };
    const settings = new ReceiverSettings(() => {}, () => state, () => {}, () => {}, () => {});
    settings.preferences.updateControls = () => {};
    settings.setSourceManifests(state.sourceManifests);
    settings.updateControls(false, false);
    const picker = element("kind");
    assert.deepEqual(picker.children.map(option => [option.value, option.disabled]), [
      ["file", false], ["soapy", true], ["webSdr", false],
    ]);
    assert.equal(picker.value, "file");
    picker.value = "webSdr";
    state.sourceManifests = state.sourceManifests.map(manifest => ({ ...manifest }));
    settings.setSourceManifests(state.sourceManifests);
    settings.updateControls(false, false);
    assert.equal(picker.replacements, 1);
    assert.equal(picker.value, "webSdr");
    state.sourceManifests[2].enabled = false;
    settings.setSourceManifests(state.sourceManifests);
    settings.updateControls(false, false);
    assert.equal(picker.value, "file");
    assert.equal(picker.children[2].disabled, true);
  } finally {
    delete globalThis.document;
    delete globalThis.Option;
  }
});

test("generic radio selections validate JSON and preserve driver settings", async () => {
  const elements = new Map();
  const element = id => {
    if (!elements.has(id)) elements.set(id, {
      value: "", valueAsNumber: 0, checked: false, dataset: {},
      querySelectorAll: () => [], addEventListener() {}, append() {}, replaceChildren() {},
    });
    return elements.get(id);
  };
  globalThis.document = { getElementById: element, createElement: () => ({}) };
  globalThis.Option = class { constructor(label, value) { this.label = label; this.value = value; } };
  try {
    const sent = [];
    const state = { configRevision: 0, enabledSourceTypes: ["testDriver"] };
    const settings = new ReceiverSettings(async (command, args) => {
      assert.equal(command, "select_source");
      sent.push(args.selection);
      return state;
    }, () => state, () => {}, () => {}, () => {});
    settings.preferences.refresh = async () => {};
    settings.setSourceManifests([{ id: "testDriver", label: "pending:test.radio", enabled: true, genericSettings: true }]);
    element("driver-rate").valueAsNumber = 48000;
    element("driver-center").valueAsNumber = 14074000;
    element("driver-settings").value = "not-json";
    await settings.selectSource();
    assert.deepEqual(sent, []);
    assert.equal(element("settings-error").textContent, "pending:radio.driver.invalid_json");
    element("driver-settings").value = '{"serial":"abc"}';
    await settings.selectSource();
    assert.deepEqual(sent, [{ type: "driver", driver: "testDriver", settings: { serial: "abc" }, rateHz: 48000, centerHz: 14074000 }]);
  } finally {
    delete globalThis.document;
    delete globalThis.Option;
  }
});
