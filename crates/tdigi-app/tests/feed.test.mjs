import assert from "node:assert/strict";
import { waterfallStep } from "../ui/spectrum.js";
import { Feed } from "../ui/feed.js";
import { bandFor, configuredSlices } from "../ui/modes.js";

const record = {
  slotUtc: "2026-12-04T16:00:15Z", mode: "FT8", dialHz: 14074000,
  dfHz: 1200, snrDb: -12, dtS: -0.2, message: "CQ K1ABC FN42",
  sessionId: 1, sequence: 1
};
const makeNode = () => ({
  children: [], dataset: {}, classList: Object.assign(new Set(), { toggle() {} }),
  append(...nodes) { this.children.push(...nodes); },
  replaceChildren(node) { this.children = node.children; },
  setAttribute() {}
});
const nodes = { filter: { value: "cq" }, panels: makeNode() };
globalThis.document = {
  getElementById: id => nodes[id],
  createDocumentFragment: makeNode,
  createElement: makeNode
};
const state = {
  sessionId: 1,
  sessionRequested: { centerHz: 14050000, stationCall: "K0EDL", slices: [
    { name: "ft8", mode: "FT8", offsetHz: 24000, dialHz: 14074000, decoder: "jt9", decoderAvailable: true },
    { name: "ft4", mode: "FT4", offsetHz: 30000, dialHz: 14080000, decoder: "jt9", decoderAvailable: true }
  ] },
  effective: { centerHz: 14050000, decoderPath: "/usr/bin/jt9" }
};
const feed = new Feed();
feed.render([], state);
const ft8 = feed.panels.get("ft8"), ft4 = feed.panels.get("ft4");
assert.equal(ft8.empty.textContent, "No decoded messages yet.");
assert.equal(feed.panels.get("cw").pane.dataset.active, "false");
assert.equal(ft4.pane.dataset.active, "true");
feed.render([{ ...record, message: "K1ABC K2DEF -10" }], state);
assert.equal(ft8.empty.textContent, "No CQ messages in retained activity");
nodes.filter.value = "all";
nodes.filter.onchange();
assert.equal(ft8.body.children.length, 1);
assert.equal(ft8.body.children[0].children[0].title, "04/12/2026, 16:00:15");
assert.equal(ft8.body.children[0].children[1].title, "05/12/2026, 00:00:15");
assert.equal(ft8.body.children[0].children[4].title, "14.075200");
feed.render([record, { ...record, mode: "FT4", dialHz: 14080000, sequence: 2 }], state);
assert.equal(ft4.body.children[0].dataset.mode, "FT4");
assert.equal(ft8.body.children[0].dataset.mode, "FT8");
assert(ft8.body.children[0].classList.has("cq"));
feed.render([{ ...record, sequence: 3, message: "W9XYZ K0EDL R-06" }], state);
assert(ft8.body.children[0].classList.has("own"));
feed.render([{ ...record, sequence: 4, message: "K1ABC <W9XYZ> RR73; CQ TEST" }],
  { ...state, sessionRequested: { ...state.sessionRequested, stationCall: "W9XYZ" } });
assert(ft8.body.children[0].classList.has("own"));
assert.deepEqual(configuredSlices(state).map(slice => slice.dialHz), [14074000, 14080000]);
assert.equal(bandFor([{ meters: 20, lowHz: 14000000, highHz: 14350000 }], 14074000).meters, 20);
feed.render([], { ...state, sessionRequested: { ...state.sessionRequested, slices: state.sessionRequested.slices.slice(0, 1) } });
assert.equal(ft4.pane.dataset.slices, "");
assert.equal(ft4.pane.dataset.active, "false");

const cwState = {
  sessionId: 2, sessionRequested: { centerHz: 14050000, slices: [
    { name: "cw", mode: "CW", offsetHz: 9300, dialHz: 14059300, decoder: "cw", decoderAvailable: true }
  ] }, effective: { centerHz: 14050000, decoderPath: "" }
};
feed.render([{ ...record, sessionId: 2, mode: "CW", dialHz: 14059300, dfHz: 700,
  snrDb: null, dtS: null, message: "CQ K0EDL", sequence: 4 }], cwState);
const cw = feed.panels.get("cw");
assert.equal(cw.pane.dataset.active, "true");
assert.equal(cw.body.children[0].children.length, 4);
assert.equal(cw.body.children[0].children[2].textContent, "14.060.000");
assert.equal(cw.body.children[0].children[3].textContent, "CQ K0EDL");
feed.render([], { ...cwState, sessionRequested: { ...cwState.sessionRequested,
  plannedSlices: [{ ...cwState.sessionRequested.slices[0], decoderAvailable: false }], slices: []
} });
assert.equal(cw.pane.dataset.active, "false");
assert.equal(cw.meta.textContent, "14.059.300 · Inactive");

assert.equal(waterfallStep(1), 1);
assert.equal(waterfallStep(1.5), 2);
assert.equal(waterfallStep(2), 2);
