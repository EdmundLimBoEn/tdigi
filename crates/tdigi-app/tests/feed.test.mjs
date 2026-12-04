import assert from "node:assert/strict";
import { cells } from "../ui/feed.js";

const record = {
  slotUtc: "2026-12-04T16:00:15Z", mode: "FT8", dialHz: 14074000,
  dfHz: 1200, snrDb: -12, dtS: -0.2, message: "CQ K1ABC FN42"
};
assert.deepEqual(cells(record), [
  "04/12/2026, 16:00:15", "05/12/2026, 00:00:15", "FT8",
  "14.075200", "1200", "-12", "-0.20", "CQ K1ABC FN42"
]);

const { Feed } = await import("../ui/feed.js");
const makeNode = () => ({ children: [], append(node) { this.children.push(node); },
  replaceChildren(node) { this.children = [node]; }, dataset: {} });
const nodes = { filter: { value: "cq" }, "feed-count": {}, "feed-empty": {} };
globalThis.document = {
  querySelector: () => makeNode(),
  getElementById: id => nodes[id],
  createDocumentFragment: makeNode,
  createElement: makeNode
};
const feed = new Feed();
feed.render([]);
assert.equal(nodes["feed-empty"].textContent, "No decoded messages yet.");
feed.render([{ ...record, sequence: 1, message: "K1ABC K2DEF -10" }]);
assert.equal(nodes["feed-empty"].textContent, "No CQ messages in retained activity");
assert.equal(nodes["feed-count"].textContent, "0 shown · 1 retained");
nodes.filter.value = "all";
nodes.filter.onchange();
assert.equal(nodes["feed-empty"].hidden, true);

const cw = {
  ...record, sequence: 2, mode: "CW", dfHz: 700, toneHz: 700.1,
  snrDb: null, dtS: null, wpm: 20, confidence: 0.9, message: "C"
};
assert.deepEqual(cells(cw), [
  "04/12/2026, 16:00:15", "05/12/2026, 00:00:15", "CW",
  "14.074700", "700", "—", "—", "C"
]);
assert.deepEqual(cells({ ...cw, dtS: undefined, snrDb: undefined }), cells(cw));
feed.render([{ ...record, sequence: 1 }, cw]);
assert.deepEqual(feed.body.children[0].children.map(row =>
  row.children.map(cell => cell.textContent)), [cells(cw), cells(record)]);
assert.equal(nodes["feed-count"].textContent, "2 shown · 2 retained");
