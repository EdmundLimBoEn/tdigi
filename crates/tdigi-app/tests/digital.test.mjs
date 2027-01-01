import {test} from "node:test";
import assert from "node:assert/strict";
import {observedSlot} from "../ui/digital.js";

test("JS8 replies use the last complete matching frame on this dial and speed", () => {
  const frame = (speed, slotUtc) => ({speed, slotUtc});
  const good = {dialHz: 14078000, js8: {complete: true, sender: "K1ABC",
    frames: [frame("B", "12:00:00"), frame("B", "12:00:10")]}};
  const records = [good, {...good, provenance: "replay", js8: {...good.js8, frames: [frame("B", "12:01:10")]}}, {...good, dialHz: 7078000},
    {...good, js8: {...good.js8, frames: [frame("A", "12:00:15")]}},
    {...good, js8: {...good.js8, complete: false, frames: [frame("B", "12:00:20")]}}];
  assert.equal(observedSlot(records, "js8-fast", 14078000, "k1abc MSG HELLO"), "12:00:10");
  assert.equal(observedSlot(records, "js8-fast", 14078000, "CQ DX"), null);
  assert.equal(observedSlot(records, "js8-fast", 14078000, "K2ABC ACK"), null);
  assert.equal(observedSlot(records, "js8-slow", 14078000, "K1ABC ACK"), null);
});

import {digitalControls} from "../ui/digital.js";
import {TransmitControls} from "../ui/transmit.js";

function harness(t, failure) {
  const fields = {profile: {value: "js8-fast"}, dial: {}, limit: {value: "35"},
    message: {value: "K1ABC MSG HELLO"}};
  const dialog = {showModal() {this.open = true;}, close() {this.open = false; this.onclose();}};
  const elements = {"digital-dialog": dialog, "digital-form": {elements: {namedItem: id => fields[id]}}};
  for (const id of ["open", "radio", "result", "stop", "close", "fields"]) elements["digital-" + id] = {};
  globalThis.document = {getElementById: id => elements[id]};
  globalThis.window = {confirm: () => true};
  t.after(() => {delete globalThis.document; delete globalThis.window;});

  let status = {sequence: 0, requestEpoch: "41", hotkeyReady: true, armed: false, active: false};
  const calls = [];
  const invoke = async (command, args) => {
    if (command === "tx_status") return status;
    calls.push({command, args});
    if (command === "tx_arm") status = {...status, sequence: 1, requestEpoch: "42", armed: true};
    if (command === "tx_stop") status = {...status, sequence: 2, requestEpoch: "43", armed: false};
    if (failure === command) throw new Error("lost IPC reply");
    return status;
  };
  const tx = new TransmitControls(invoke, {}, {}, []);
  tx.render(status);
  digitalControls(invoke, tx, () => ({sessionId: 6, configRevision: 8,
    effective: {dialHz: 14078000, readback: "ic705"}}), () => []);
  elements["digital-open"].onclick();
  const submit = value => elements["digital-form"].onsubmit({preventDefault() {}, submitter: {value}});
  return {calls, fields, submit, dialog, tx};
}

test("Save and Simulate never call the radio arm command", async t => {
  const {calls, submit} = harness(t);
  await submit("save");
  await submit("simulate");
  assert.deepEqual(calls.map(call => call.command), ["digital_tx", "digital_tx"]);
  assert.deepEqual(calls.map(call => call.args.operation), [
    {action: "save"}, {action: "simulate", epoch: "41", licensed: true}]);
});

test("radio send requires a second action and preserves the reviewed request", async t => {
  const {calls, submit, fields, dialog} = harness(t);
  await submit("live");
  assert.deepEqual(calls.map(call => call.command), ["tx_arm"]);
  assert.equal(calls[0].args.mode, "JS8Fast");
  fields.message.value = "unexpected edit";
  await submit("live");
  assert.deepEqual(calls[1], {command: "digital_tx", args: {
    expectedRevision: 8, operation: {action: "live", session: 6, epoch: "42"},
    request: {profile: "js8-fast", dialHz: 14078000, maxSeconds: 35,
      message: "K1ABC MSG HELLO", replyToUtc: null}}});
  assert.equal(dialog.open, false);
});

for (const failure of ["tx_arm", "digital_tx"]) {
  test("lost " + failure + " reply stops a pending radio request", async t => {
    const {calls, submit, tx} = harness(t, failure);
    await submit("live");
    if (failure === "digital_tx") await submit("live");
    assert.equal(calls.at(-1).command, "tx_stop");
    assert.equal(tx.armed, false);
  });
}
