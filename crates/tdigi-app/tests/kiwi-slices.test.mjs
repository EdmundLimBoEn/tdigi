import assert from "node:assert/strict";
import test from "node:test";
import { KiwiSlices, sliceLabel } from "../ui/kiwi-slices.js";
import { ReceiverSettings } from "../ui/settings.js";

test("slice status identifies receiver, RF centre, busy state and bounded retry", () => {
  assert.equal(sliceLabel({ id: 1, receiver: "ws://receiver:8073", centerHz: 14030000, phase: "tooBusy", retryInMs: 4000, error: "Receiver full." }), "Slice 2 · ws://receiver:8073 · 14.030000 MHz · Too busy · Retrying in up to 4 s · Receiver full.");
});

test("slice waterfalls stay independent and mark dropped spectra stale", () => {
  const ctx = () => ({
    writes: 0, history: [],
    clearRect(...rect) { assert.deepEqual(rect, [0, 0, 512, 64]); this.history = []; },
    drawImage() { this.history.unshift(null); },
    createImageData: () => ({ data: new Uint8Array(2048) }),
    putImageData(pixels) { this.history[0] = pixels.data; this.writes++; },
  });
  const node = () => ({ children: [], style: {}, context: ctx(), append(...nodes) { this.children.push(...nodes); }, replaceChildren() { this.children = []; }, setAttribute() {}, getContext() { return this.context; } });
  globalThis.document = { createElement: node };
  try {
    const root = node(), view = new KiwiSlices(root);
    const first = { id: 0, receiver: "ws://a", centerHz: 14078500, phase: "connected", attempt: 1, rateHz: 12000 };
    const second = { id: 1, receiver: "ws://b", centerHz: 14030000, phase: "connected", rateHz: 12000 };
    const state = { sessionId: 7, phase: "running", kiwiSlices: { 0: first, 1: second }, kiwiSpectra: { 0: [1, 2], 1: [3, 4] } };
    view.update(state);
    assert.equal(root.children.length, 2);
    const rows = [...view.rows.values()];
    assert.equal(rows[0].canvas.context.writes, 1);
    assert.equal(rows[1].canvas.context.writes, 1);
    state.kiwiSlices[1] = { ...second, phase: "dropped" };
    state.kiwiSpectra[0] = [5, 6];
    view.update(state);
    assert.equal(rows[0].canvas.context.writes, 2);
    assert.equal(rows[1].canvas.context.writes, 1);
    assert.equal(rows[1].canvas.style.opacity, "0.35");
    assert.match(rows[1].label.textContent, /Dropped/);
    const [a, b] = rows.map(row => row.canvas.context);
    assert.equal(b.history.length, 1);
    state.kiwiSlices[1] = second;
    view.update(state);
    assert.equal(b.writes, 2);
    assert.equal(b.history.length, 1);
    assert.equal(a.history.length, 2);

    // Polling can skip the dropped phase and the new attempt can start with identical bins.
    state.kiwiSlices[0] = { ...first, attempt: 2, rateHz: 20250 };
    view.update(state);
    assert.equal(a.writes, 3);
    assert.equal(a.history.length, 1);
    assert.equal(b.writes, 2);
    assert.equal(b.history.length, 1);
    state.kiwiSlices[0] = { ...state.kiwiSlices[0], attempt: 3 };
    delete state.kiwiSpectra[0];
    view.update(state);
    assert.equal(a.history.length, 0);
    assert.equal(b.history.length, 1);
    state.kiwiSlices[1] = { ...second, rateHz: 20250 };
    view.update(state);
    assert.equal(b.writes, 3);
    assert.equal(b.history.length, 1);
    view.update({ sessionId: 8 });
    assert.equal(root.children.length, 0);
    assert.equal(root.hidden, true);
  } finally { delete globalThis.document; }
});

test("multi-slice selection normalizes every URL and resets consent after an extra receiver changes", async () => {
  const elements = new Map();
  const el = id => {
    if (!elements.has(id)) elements.set(id, { value: "", checked: false, hidden: true, querySelectorAll: () => [], addEventListener() {}, append() {} });
    return elements.get(id);
  };
  globalThis.document = { getElementById: el, createElement: () => ({}) };
  try {
    const state = { configRevision: 0, enabledSourceTypes: ["webSdr"] }, sent = [];
    el("kind").value = "webSdr";
    el("websdr-url").value = "host:8073";
    const settings = new ReceiverSettings(async (_, args) => { sent.push(args.selection); return state; }, () => state, () => {}, () => {});
    settings.preferences.refresh = async () => {};
    el("websdr-add-slice").onclick();
    assert.equal(el("websdr-extra-2").hidden, false);
    el("websdr-url-2").value = "https://other/";
    el("websdr-mode-2").value = "CW";
    el("websdr-opt-in").checked = true;
    el("websdr-opt-in").onchange();
    await settings.selectSource();
    assert.deepEqual(sent[0], { type: "webSdr", url: "ws://host:8073", password: null, optedIn: true, extraSlices: [{ url: "wss://other", mode: "CW" }], allowSharedReceiver: false });
    el("websdr-url-2").value = "another:8073";
    el("websdr-url-2").oninput();
    assert.equal(el("websdr-opt-in").checked, false);
    await settings.selectSource();
    assert.equal(sent.length, 1);
  } finally { delete globalThis.document; }
});
