import assert from "node:assert/strict";
import test from "node:test";
import { Feed } from "../ui/feed.js";
import { ReceiverSettings, receiverUrl } from "../ui/settings.js";
import { readFileSync, readdirSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { join } from "node:path";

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

    url.value = "http://host:8073/?f=14074usb";
    url.oninput();
    consent.checked = true;
    consent.onchange();
    password.value = "secret";
    await settings.selectSource();
    assert.equal(sent.length, 1);
    assert.match(element("settings-error").textContent, /https/);
    password.value = "";
    await settings.selectSource();
    assert.deepEqual(sent.at(-1), { type: "webSdr", url: "ws://host:8073", password: null, optedIn: true });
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
      { id: "webSdr", label: "KiwiSDR / Web-888", enabled: true },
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

function radioForm(t, drivers) {
  const fields = {};
  const element = id => fields[id] ??= {
    value: "", checked: false, dataset: {}, querySelectorAll: () => [],
    addEventListener() {}, append() {}, replaceChildren() {},
    get valueAsNumber() { return Number(this.value); },
  };
  globalThis.document = { getElementById: element, createElement: () => ({}) };
  globalThis.Option = class { constructor(label, value) { this.label = label; this.value = value; } };
  t.after(() => { delete globalThis.document; delete globalThis.Option; });

  const rate = element("driver-rate"), center = element("driver-center"), json = element("driver-settings");
  rate.defaultValue = rate.value = "48000";
  center.defaultValue = center.value = "14074000";
  const state = { configRevision: 0, enabledSourceTypes: drivers };
  const sent = [];
  const picker = new ReceiverSettings(async (command, args) => {
    assert.equal(command, "select_source");
    sent.push(args.selection);
    return state;
  }, () => state, () => {}, () => picker.updateControls(false, false), () => {});
  picker.preferences.refresh = async () => {};
  picker.preferences.updateControls = () => {};
  const manifests = state.enabledSourceTypes.map(id => ({ id, label: id, enabled: true, genericSettings: id !== "file" }));
  picker.setSourceManifests(manifests);
  picker.updateControls(false, false);
  return { picker, sent, element, rate, center, json };
}

test("generic radio selections validate JSON and preserve driver settings", async t => {
  const { picker, sent, element, json } = radioForm(t, ["testDriver"]);
  json.value = "not-json";
  await picker.selectSource();
  assert.deepEqual(sent, []);
  assert.match(element("settings-error").textContent, /JSON/);
  json.value = '{"serial":"abc"}';
  await picker.selectSource();
  assert.deepEqual(sent, [{ type: "driver", driver: "testDriver", settings: { serial: "abc" }, rateHz: 48000, centerHz: 14074000 }]);
});

test("switching radio drivers keeps each address, center and sample rate together", async t => {
  const { picker, sent, element, rate, center, json } = radioForm(t, ["file", "tci", "smartsdr", "openhpsdr"]);
  const choose = id => {
    element("kind").value = id;
    element("kind").onchange();
    return [json.value, rate.value, center.value];
  };

  assert.deepEqual(JSON.parse(choose("tci")[0]), { endpoint: "127.0.0.1:50001", receiver: 0, stream: "iq" });
  const draft = ['{"endpoint":"127.0.0.1:50004","receiver":1,"stream":"iq"}', "96000", "7074000"];
  [json.value, rate.value, center.value] = draft;
  assert.deepEqual(choose("smartsdr"), ["", "48000", "14074000"]);
  json.value = '{"address":';
  picker.updateControls(false, false);
  choose("file");
  assert.deepEqual(choose("openhpsdr"), ["", "48000", "14074000"]);
  assert.deepEqual(choose("smartsdr"), ['{"address":', "48000", "14074000"]);
  assert.deepEqual(choose("tci"), draft);
  await picker.selectSource();
  assert.deepEqual(sent, [{ type: "driver", driver: "tci", settings: JSON.parse(draft[0]), rateHz: 96000, centerHz: 7074000 }]);
});

test("browser and bare receiver addresses retain proxy paths and TLS", () => {
  for (const [address, expected] of [
    [" http://sdr.autreradioautreculture.com:8073/ ", "ws://sdr.autreradioautreculture.com:8073"],
    ["sdr.autreradioautreculture.com:8073", "ws://sdr.autreradioautreculture.com:8073"],
    ["https://host/", "wss://host"], ["host", "ws://host:8073"],
    ["http://host:8073/?f=14074usb", "ws://host:8073"],
    ["wss://host/proxy/kiwi/?x#f", "wss://host/proxy/kiwi"],
    ["[::1]:8073", "ws://[::1]:8073"], ["[::1]/proxy", "ws://[::1]:8073/proxy"],
  ]) assert.equal(receiverUrl(address), expected);
  for (const invalid of ["", "bad address", "http://", "ftp://host", "host/wb", "host?camp=1", "host:65536", "x@host"]) {
    assert.throws(() => receiverUrl(invalid), Error, invalid);
  }
  assert.throws(() => receiverUrl("host", "secret"), /secure/);
  assert.equal(receiverUrl("https://host", "secret"), "wss://host");
});

test("no untranslated keys in desktop assets or Rust strings", () => {
  for (const folder of ["../ui", "../src", "../../tdigi-core/src", "../../tdigi-cli/src"]) {
    const root = fileURLToPath(new URL(folder, import.meta.url));
    for (const file of readdirSync(root, { recursive: true })) {
      if (!/\.(js|css|html|rs)$/.test(file)) continue;
      const content = readFileSync(join(root, file), "utf8");
      const prefix = ["pending", ":"].join("");
      assert.doesNotMatch(content, file.endsWith(".rs") ? new RegExp('"[^"\\n]*' + prefix + '[\\w.]') : new RegExp(prefix), file);
    }
  }
});

test("Listen targets an inactive Kiwi mode and stays hidden for wide receivers", () => {
  const node = () => ({
    dataset: {}, classList: { toggle() {} }, setAttribute() {}, append() {}, replaceChildren() {},
  });
  globalThis.document = { getElementById: node, createElement: node, createDocumentFragment: node };
  try {
    const clicks = [];
    const feed = new Feed(mode => clicks.push(mode));
    const ft4 = feed.panels.get("ft4");
    const ft8 = feed.panels.get("ft8");
    const plan = { source: "webSdr", slices: [
      { mode: "FT8", name: "ft8", dialHz: 7074000, decoder: "jt9", decoderAvailable: true },
    ] };
    const state = { phase: "running", sessionId: 1, sessionRequested: plan, sliceStates: { ft8: { phase: "capturing" } } };
    feed.render([], state);
    assert.equal(ft8.tune.hidden, true);
    assert.equal(ft4.tune.hidden, false);
    // Receive-only rule: pane retune buttons must never read as transmit/tuner controls.
    assert.doesNotMatch(ft4.tune.textContent, /\b(?:TX|Tune|PTT|Transmit)\b/i);
    ft4.tune.onclick();
    assert.deepEqual(clicks, ["FT4"]);
    feed.render([], { ...state, retuning: true });
    assert.equal(ft4.tune.disabled, true);
    feed.render([], { ...state, sessionId: 2, sessionRequested: { ...plan, source: "soapy" } });
    assert.equal(ft4.tune.hidden, true);
  } finally {
    delete globalThis.document;
  }
});
