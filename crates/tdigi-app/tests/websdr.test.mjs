import assert from "node:assert/strict";
import test from "node:test";
import { Feed } from "../ui/feed.js";
import { ReceiverSettings, receiverUrl } from "../ui/settings.js";
import { readFileSync, readdirSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { join } from "node:path";

function receiverDrawer(t, state) {
  const nodes = new Map(), sent = [];
  const el = id => {
    if (!nodes.has(id)) nodes.set(id, {
      value: "", options: [], checked: false, querySelectorAll: () => [],
      get valueAsNumber() { return this.value === "" ? NaN : Number(this.value); },
      addEventListener() {}, append() {}, replaceChildren() {}, removeAttribute() {},
      close() { this.open = false; },
    });
    return nodes.get(id);
  };
  globalThis.document = { getElementById: el, createElement: () => ({}) };
  t.after(() => { delete globalThis.document; });
  const refresh = () => drawer.updateControls(state.phase === "running", false);
  const drawer = new ReceiverSettings(async (command, args) => {
    sent.push({ command, args });
    return state;
  }, () => state, () => {}, refresh);
  drawer.preferences.refresh = async () => {};
  drawer.loadReceiver(state);
  el("drawer").open = true;
  refresh();
  const tuning = () => ["rate-input", "center-input", "offset-input"].map(id => el(id).valueAsNumber);
  return { drawer, el, refresh, sent, tuning };
}

test("open WebSDR settings follow reconnects and Stop without losing a fallback draft", t => {
  const requested = { source: "webSdr", rateHz: 12000, centerHz: 14078500, offsetHz: -4500 };
  const state = { configRevision: 7, enabledSourceTypes: ["webSdr"], requested, phase: "running",
    sessionRequested: { ...requested, rateHz: 20250 } };
  const { el, refresh, tuning } = receiverDrawer(t, state);
  assert.deepEqual(tuning(), [20250, 14078500, -4500]);
  el("fallback").value = "/draft/jt9";
  el("kind").value = "webSdr";
  el("websdr-url").value = "https://other.example";
  el("websdr-url").oninput();
  state.sessionRequested = { ...requested, rateHz: 24000 };
  refresh();
  assert.deepEqual(tuning(), [24000, 14078500, -4500]);
  state.phase = "idle";
  refresh();
  assert.deepEqual(tuning(), [12000, 14078500, -4500]);
  assert.equal(el("fallback").value, "/draft/jt9");
  assert.equal(el("websdr-url").value, "https://other.example");
  assert.equal(el("websdr-opt-in").checked, false);
  assert.equal(el("select-source").disabled, true);
});

test("applying a WebSDR fallback after Stop sends the saved rate, center and offset", async t => {
  const requested = { source: "webSdr", rateHz: 12000, centerHz: 10139500, offsetHz: -3500 };
  const state = { configRevision: 9, enabledSourceTypes: ["webSdr"], requested, phase: "running",
    sessionRequested: { ...requested, rateHz: 20250, centerHz: 10136500, offsetHz: -500 } };
  const { drawer, el, refresh, sent, tuning } = receiverDrawer(t, state);
  assert.deepEqual(tuning(), [20250, 10136500, -500]);
  el("fallback").value = "/draft/jt9";
  state.phase = "idle";
  refresh();
  const stopped = tuning();
  await drawer.applyReceiver();
  assert.deepEqual(sent, [{ command: "set_receiver", args: {
    receiver: { rateHz: 12000, centerHz: 10139500, offsetHz: -3500, gain: null },
    fallback: "/draft/jt9", expectedRevision: 9,
  } }]);
  assert.deepEqual(stopped, [12000, 10139500, -3500]);
  assert.equal(el("draft-dial").value, "10.136000 MHz");
});

test("receiver status updates leave editable tuning drafts alone", t => {
  const requested = { source: "rtlTcp", rateHz: 240000, centerHz: 14050000, offsetHz: 24000 };
  const state = { configRevision: 3, enabledSourceTypes: ["rtlTcp"], requested, phase: "running",
    sessionRequested: requested };
  const { el, refresh, tuning } = receiverDrawer(t, state);
  el("center-input").value = "7050000";
  el("offset-input").value = "25000";
  el("rate-input").value = "480000";
  state.phase = "idle";
  refresh();
  assert.deepEqual(tuning(), [480000, 7050000, 25000]);
});

for (const source of ["usbAudio", "usbIq"]) {
  test(`${source} keeps its offset and gain rules across receiver status updates`, async t => {
    const requested = { source, zeroOffsetOnly: source === "usbAudio", rateHz: 48000, centerHz: 14075000, offsetHz: 0 };
    const state = { configRevision: 4, enabledSourceTypes: ["usbAudio"], requested, phase: "running",
      sessionRequested: { ...requested, centerHz: 7074000 } };
    const { drawer, el, refresh, sent } = receiverDrawer(t, state);
    assert.equal(el("offset-input").disabled, source === "usbAudio");
    assert.equal(el("gain-fields").hidden, true);
    el("center-input").value = "10136000";
    if (source === "usbIq") el("offset-input").value = "-1500";
    state.phase = "idle";
    refresh();
    await drawer.applyReceiver();
    assert.deepEqual(sent[0].args.receiver, {
      rateHz: 48000, centerHz: 10136000, offsetHz: source === "usbAudio" ? 0 : -1500, gain: null,
    });
  });
}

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
