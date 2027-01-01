import test from "node:test";
import assert from "node:assert/strict";
import { Feed } from "../ui/feed.js";
import { cqControl, manualTxMode, summaryText } from "../ui/periods.js";
import { TransmitControls } from "../ui/transmit.js";

function dom(t) {
  function element() {
    return {
      children: [], value: "", dataset: {}, classList: {add() {}, toggle() {}},
      before(node) { this.previousElementSibling = node; },
      after(node) { this.nextElementSibling = node; },
      append(...nodes) { this.children.push(...nodes); },
      replaceChildren(...nodes) { this.children = nodes; },
      setAttribute(key, value) { this[key] = value; },
      addEventListener(key, fn) { this[key] = fn; },
    };
  }
  const nodes = {filter: element(), panels: element()};
  globalThis.document = { createElement: element, createDocumentFragment: element, getElementById: id => nodes[id] };
  t.after(() => { delete globalThis.document; });
  return element;
}

test("mode panes preserve fractional UTC, filter independently and ignore stale summaries", async t => {
  dom(t);
  const feed = new Feed();
  const pending = [];
  feed.history = {
    refresh() { feed.render(feed.records, feed.state, true); }, hidden: new Set(), records: [], begin() {}, add() {}, finish() {},
    invoke: (cmd, args) => new Promise(resolve => pending.push({cmd, args, resolve})),
  };
  const state = {sessionId: 1, phase: "running", sessionRequested: {source: "file", slices: []}};
  const rows = ["00", "07.5", "15"].map((s, i) => ({
    mode: "FT4", slotUtc: "2027-01-01T00:00:" + s + "Z", sessionId: 1, sequence: i + 1,
    period: i === 1 ? "odd" : "even", dialHz: 14080000, dfHz: 800, snrDb: -9,
    message: i === 2 ? "K0EDL K1ABC -05" : "CQ K1ABC FN42",
    dxInfo: {prefix: "K", distanceKm: 905, approximate: true},
  }));
  rows.push({...rows[1], sequence:4, mode:"FT8", slotUtc:"2027-01-01T00:00:15Z"},
    {...rows[0], sequence:5, mode:"JS8Call"});
  feed.render(rows, state);
  const {even, odd, filter} = feed.panels.get("ft4").periods;
  const cells = key => feed.panels.get(key).body.children[0].children.map(row => row.children[0]);
  const times = key => cells(key).map(cell => cell.textContent);
  assert.deepEqual(times("ft4"), ["00:00:15", "00:00:07.5", "00:00:00"]);
  assert.deepEqual(cells("ft4").map(cell => cell.dataset.period), ["E","O","E"]);
  assert.deepEqual(times("ft8"), ["00:00:15"]);
  assert.deepEqual(times("js8"), ["00:00:00"]);
  filter.value = "odd";
  filter.onchange();
  assert.deepEqual(times("ft4"), ["00:00:07.5"]);
  assert.deepEqual(times("ft8"), ["00:00:15"]);
  assert.deepEqual(times("js8"), ["00:00:00"]);
  assert.equal(pending.length, 3);
  assert.equal(pending[0].cmd, "period_summary");
  assert.deepEqual(pending[1].args.samples[1], {period:"odd", prefix:"K", distanceKm:905, approximate:true});
  feed.filter.value = "cq";
  feed.filter.onchange();
  assert.deepEqual(times("ft4"), ["00:00:07.5"]);
  assert.equal(pending[3].args.samples.length, 2);
  pending[3].resolve({even:{newDxcc:1, medianKm:905, approximate:true}});
  pending[1].resolve({even:{newDxcc:2, medianKm:200}});
  await Promise.resolve();
  assert.equal(even.textContent, "1 decode  ·  1 new DXCC  ·  Median ~905 km");
  assert.equal(odd.textContent, "1 decode");
});

test("only CQ can send a period override and editing into a reply clears it", async t => {
  const input = dom(t)();
  const choice = cqControl(input);
  const label = input.nextElementSibling;
  assert.equal(label.hidden, true);
  const requests = [];
  const controls = new TransmitControls(async (cmd, args) => {
    requests.push({cmd, args});
    return {armed:false, hotkeyReady:true};
  }, {}, {}, []);
  for (const message of ["cq dx K0EDL OJ11", "K1ABC K0EDL -12"]) {
    input.value = message;
    input.input();
    if (message.startsWith("cq")) {
      assert.equal(label.hidden, false);
      label.children[0].value = "odd";
    }
    controls.render({armed:true, hotkeyReady:true, requestEpoch:"9"});
    await controls.send(1, 2, "FT4", message, choice());
  }
  assert.equal(requests[0].args.cqPeriod, "odd");
  assert.equal(label.hidden, true);
  assert.ok(!("cqPeriod" in requests[1].args));
  input.value = "CQ K0EDL";
  assert.equal(choice(), undefined);
});

test("manual FT4 replies stay on the primary dial when a wider plan lists FT8 first", () => {
  const state = {effective: {dialHz:14080000}, sessionRequested: {source:"openhpsdr", slices:[
    {mode:"FT8", dialHz:14074000, offsetHz:-6000}, {mode:"FT4", dialHz:14080000, offsetHz:0}
  ]}};
  assert.equal(manualTxMode(state, "FT8"), "FT4");
  state.sessionRequested.slices.push({mode:"FT8", dialHz:14080000, offsetHz:0});
  assert.equal(manualTxMode(state, "FT8"), "FT8");
  assert.equal(manualTxMode(state, "FT4"), "FT4");
});

test("period summaries distinguish measured zeroes from missing data", () => {
  assert.equal(summaryText(0), "0 decodes");
  assert.equal(summaryText(2, {newDxcc: 0, rare: null, medianKm: 0}),
    "2 decodes  ·  0 new DXCC  ·  Median 0 km");
});
