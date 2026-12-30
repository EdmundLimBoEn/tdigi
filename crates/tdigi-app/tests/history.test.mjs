import assert from "node:assert/strict";
import test from "node:test";
import { newestFirst, related } from "../ui/history.js";
import { desktopColors } from "../ui/highlights.js";
import { Scope } from "../ui/spectrum.js";

const cq = {
  sessionId: 7, sequence: 3, mode: "FT8", dialHz: 14074000, dfHz: 1370,
  slotUtc: "2026-12-04T12:00:30Z", parsedMessage: {sender:"P44W", grid:"FK52"}
};
const next = {
  ...cq, mode:"FT4", sequence: 1, dialHz:14080000, dfHz:360,
  slotUtc:"2026-12-04T12:00:37.5Z", parsedMessage:null, dxInfo:{call:"P44W"}
};

test("mixed slots use UTC before arrival order and RF before audio offset", () => {
  const sameSlot = {...next, slotUtc:cq.slotUtc, sequence:2};
  const earlier = {...cq, slotUtc:"2026-12-04T11:59:45Z", sequence:4};
  assert.deepEqual([earlier, sameSlot, cq, next].sort(newestFirst).map(r => r.sequence), [1,3,2,4]);
});

test("history follows the sender across modes, excluding other sessions and addressed calls", () => {
  const records = [cq, {...cq, sessionId:6}, next, {...cq, parsedMessage:{sender:"W1XYZ", addressee:"P44W"}}];
  assert.deepEqual(related(records, cq), [next,cq]);
  assert.equal(records[0], cq);
});

test("unknown senders cannot collapse into a fictitious station", () => {
  for (const call of [null, "<...>", "<12345>"]) {
    const row = {...cq, parsedMessage:null, call};
    assert.deepEqual(related([row, {...row, sequence:5}], row), []);
  }
});

test("a selection belongs only to the receiver and RF epoch that produced it", t => {
  const marker = {style:{}, firstElementChild:{}, classList:{toggle(){}}};
  globalThis.document = {getElementById: () => marker};
  t.after(() => { delete globalThis.document; });
  const scope = Object.create(Scope.prototype);
  scope.selection = {...cq, rfContext:{receiverId:"default",rfEpoch:2}};
  scope.sessionId = 7;
  scope.frame = {receiverId:"default",epoch:2,centerHz:14078000,rateHz:24000};
  scope.markSelection();
  assert.equal(marker.hidden, false);
  assert.equal(marker.firstElementChild.textContent, "P44W");
  assert.ok(Math.abs(parseFloat(marker.style.left) - 39.04167) < 0.001);
  scope.preview = {low:14074000, span:2000};
  scope.markSelection();
  assert.equal(marker.style.left, "68.5%");
  scope.frame.epoch++;
  scope.markSelection();
  assert.equal(marker.hidden, true);
  scope.frame.epoch--;
  scope.frame.receiverId = "kiwi2";
  scope.markSelection();
  assert.equal(marker.hidden, true);
});

test("old default colors adapt to the desktop without replacing an edited pair", () => {
  const stored = {fg:"#FDA4AF",bg:"#3f1320",enabled:false};
  const adapted = desktopColors("own_call", stored);
  assert.equal(adapted.fg, "#8cbfff");
  assert.equal(adapted.enabled, false);
  assert.equal(stored.fg, "#FDA4AF");
  const custom = {...stored, bg:"#000000"};
  assert.deepEqual(desktopColors("own_call",custom), custom);
});
