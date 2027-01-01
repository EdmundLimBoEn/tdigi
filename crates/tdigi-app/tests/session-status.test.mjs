import assert from "node:assert/strict";
import test from "node:test";

async function desktop(t, bands = [], receivePlan) {
  const node = () => ({
    value: "", textContent: "", children: [], dataset: {}, style: { setProperty() {} }, classList: { toggle() {} },
    addEventListener() {}, setAttribute(key, value) { this[key] = value; },
    append(child) { this.children.push(child); }, replaceChildren() {},
    getBoundingClientRect: () => ({top:0}), querySelector: node, querySelectorAll: () => [], getContext: () => ({ clearRect() {} })
  });
  const nodes = new Map();
  const el = id => {
    if (!nodes.has(id)) nodes.set(id, node());
    return nodes.get(id);
  };
  const initial = { sessionId: 0, sequence: 0, phase: "idle", configRevision: 1,
    enabledSourceTypes: [], decodedRecords: 0, records: [], counters: null };
  const replies = {
    smoke_enabled: {}, band_presets: bands, get_state: initial, view_ready: initial,
    get_settings: { revision: 1, settings: { station: { call: "" }, highlights: {}, receive_plan: receivePlan } },
    lookup_awards: [], tx_status: {}
  };
  const handlers = new Map();
  globalThis.window = { __TAURI__: {
    core: { invoke: async command => replies[command] },
    event: { listen: async (name, handler) => handlers.set(name, handler) }
  } };
  globalThis.document = { visibilityState: "hidden", getElementById: el, createElement: node,
    createDocumentFragment: node, querySelector: el, addEventListener() {} };
  globalThis.ResizeObserver = class { observe() {} };
  t.mock.method(globalThis, "setTimeout", () => 0);
  t.after(() => {
    delete globalThis.window;
    delete globalThis.document;
    delete globalThis.ResizeObserver;
  });
  await import(`../ui/ipc.js?${encodeURIComponent(t.name)}`);
  assert.equal(el("error").textContent, "");
  const plan = { source: "rtlTcp", label: "Receiver", centerHz: 14050000, dialHz: 14074000, rateHz: 12000, gain: "auto" };
  const render = snapshot => handlers.get("tdigi-status")({ payload: {
    ...initial, sessionId: 1, sessionRevision: 1, phase: "running", requested: plan, sessionRequested: plan, ...snapshot
  } });
  return { el, render };
}

test("first-run setup yields to the selected receiver even before starting", async t => {
  const { el, render } = await desktop(t);
  assert.equal(el("setup").hidden, false);
  assert.equal(el("section.scope").hidden, true);
  assert.equal(el("receiver-status").textContent, "No source");
  render({sequence:1, phase:"idle", sessionId:0});
  assert.equal(el("setup").hidden, true);
  assert.equal(el("section.scope").hidden, false);
  assert.equal(el("start").disabled, false);
});

test("session status distinguishes failed decoder slots from dropped data", async t => {
  const { el, render } = await desktop(t);
  const status = el("receiver-status");
  const number = new Intl.NumberFormat().format;
  const normal = `rtl_tcp · ${number(12000)} S/s · Center 14.050.000 · Auto`;
  render({ sequence: 1, counters: { slotsFailedBySlice: { ft4: 0, ft8: 0 }, slotsDropped: 3 } });
  assert.equal(status.textContent, normal);
  assert.equal(el("dropped").textContent, number(3));

  const counters = { slotsFailedBySlice: { "A <b>&": 1234, ft4: 2, ft8: 0 }, slotsDropped: 0 };
  const warning = `Failed slots: A <b>& ${number(1234)}; ft4 ${number(2)} · ${normal}`;
  render({ sequence: 2, counters });
  assert.equal(status.textContent, warning);
  assert.equal(status.title, warning);
  assert.equal(status.innerHTML, undefined);
  assert.equal(el("dropped").textContent, number(0));
  assert.equal(el("cw-drops").hidden, true);

  const recovered = { ...counters, slotsDecoded: 5, slotsDropped: 7, digitalEventsDropped: { ft8: 4 } };
  render({ sequence: 3, counters: recovered });
  assert.equal(status.textContent, warning);
  assert.equal(el("slots").textContent, number(5));
  assert.equal(el("dropped").textContent, number(7));
  assert.equal(el("cw-drops").textContent, "Dropped live data: ft8 " + number(4));
  render({ sequence: 4, phase: "idle", counters: recovered });
  assert.equal(status.textContent, warning);

  const kiwi = { source: "webSdr", label: "KiwiSDR", centerHz: 14074000, rateHz: 12000, gain: "auto" };
  const next = { sessionId: 2, requested: kiwi, sessionRequested: kiwi };
  const kiwiStatus = `KiwiSDR / Web-888 · ${number(12000)} S/s · Center 14.074.000 · Auto`;
  render({ ...next, sequence: 5, phase: "starting", counters: null });
  render({ sequence: 4, phase: "idle", counters: recovered });
  assert.equal(status.textContent, kiwiStatus);
  assert.equal(status.title, kiwiStatus);
  assert.equal(el("cw-drops").hidden, true);
  assert.equal(el("cw-drops").textContent, "");

  const stopped = id => ({ id, receiver: "receiver-" + id, centerHz: kiwi.centerHz, phase: "stopped" });
  render({ ...next, sequence: 6, phase: "idle", kiwiSlices: { 0: stopped(0), 1: stopped(1) },
    counters: { slotsFailedBySlice: { "kiwi1-ft8": 0, "kiwi2-ft8": 1 } } });
  assert.equal(status.textContent, `Failed slots: kiwi2-ft8 ${number(1)} · ${kiwiStatus}`);
});

test("Listen diagnostics separate starvation and queue loss from retune discards", async t => {
  const { el, render } = await desktop(t);
  const drops = el("cw-drops");
  const listen = { sessionId: 1, monitorDrops: 5, audioStats: { droppedFrames: 480 } };
  render({ sequence: 1, listen });
  assert.equal(drops.hidden, true);
  render({ sequence: 2, listen: { ...listen, monitorOverflows: 2, pcmWriteDrops: 72,
    audioStats: { underrunEvents: 3, underruns: 128, deviceXruns: 1 } } });
  assert.equal(drops.hidden, false);
  for (const [label, count] of [["Listen underruns", 3], ["missing frames", 128],
    ["device xruns", 1], ["Listen IQ blocks", 2], ["Listen PCM frames", 72]]) {
    assert.ok(drops.textContent.includes(label + " " + count.toLocaleString()), drops.textContent);
  }
  render({ sequence: 3, sessionId: 2 });
  assert.equal(drops.hidden, true);
});

test("the band label and buttons follow the live dial until the receiver stops", async t => {
  const { el, render } = await desktop(t, [
    { meters: 20, lowHz: 14000000, highHz: 14350000 },
    { meters: 40, lowHz: 7000000, highHz: 7200000 }
  ], { kind: "band", meters: 20 });
  const saved = { source: "driver", label: "TCI", centerHz: 14050000, dialHz: 14074000, rateHz: 192000 };
  const update = (sequence, dialHz, phase = "running") => {
    const live = { ...saved, centerHz: dialHz - 24000, dialHz };
    render({ sequence, phase, requested: saved, sessionRequested: live, effective: { ...live, readback: "tci" } });
  };
  const pressed = () => el("bands").children.filter(button => button["aria-pressed"] === "true").map(button => button.textContent);
  update(1, 14074000);
  assert.deepEqual(pressed(), ["20 m"]);
  update(2, 7074000);
  assert.equal(el("dial").textContent, "7.074.000");
  assert.equal(el("band").textContent, "40 m");
  assert.deepEqual(pressed(), ["40 m"]);
  update(3, 10000000);
  assert.equal(el("band").hidden, true);
  assert.deepEqual(pressed(), []);
  update(4, 10000000, "idle");
  assert.equal(el("band").textContent, "20 m");
  assert.deepEqual(pressed(), ["20 m"]);
});

test("an unchanged working frequency keeps its saved regional band", async t => {
  const { el, render } = await desktop(t, [
    { meters: 40, lowHz: 7000000, highHz: 7200000 }
  ], { kind: "band", meters: 40 });
  // A Region 2 operator can save a dial beyond the Region 3 preset.
  const saved = { source: "rtlTcp", label: "Receiver", centerHz: 7010000, dialHz: 7225000, rateHz: 2048000 };
  render({ sequence: 1, requested: saved, sessionRequested: saved, effective: saved });
  assert.equal(el("band").textContent, "40 m");
  assert.equal(el("bands").children[0]["aria-pressed"], "true");
});
