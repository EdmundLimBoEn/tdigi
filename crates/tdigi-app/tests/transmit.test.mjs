import assert from "node:assert/strict";
import test from "node:test";
import { TransmitControls } from "../ui/transmit.js";

test("status displays the watchdog and stop works from both locations", async () => {
  const state = {}, watchdog = {}, buttons = [{}, {}];
  let transmitting = true;
  const invoke = async command => {
    if (command === "tx_stop") transmitting = false;
    return {active: transmitting, hotkeyReady: true, watchdogArmed: transmitting,
      state: transmitting ? "pending:tx.transmitting" : "pending:tx.stopped"};
  };
  const controls = new TransmitControls(invoke, state, watchdog, buttons);
  await controls.refresh();
  assert.equal(state.textContent, "pending:tx.transmitting");
  assert.equal(watchdog.textContent, "pending:tx.watchdog_armed");
  buttons[0].onclick();
  await new Promise(resolve => setTimeout(resolve, 0));
  assert.equal(state.textContent, "pending:tx.stopped");
  assert.equal(watchdog.textContent, "pending:tx.watchdog_idle");
  transmitting = true;
  buttons[1].onclick();
  await new Promise(resolve => setTimeout(resolve, 0));
  assert.equal(transmitting, false);
});

test("an unconfirmed stop is not hidden by a later status refresh", async () => {
  const state = {}, watchdog = {};
  let fail = true;
  const invoke = async command => {
    if (command === "tx_stop" && fail) throw new Error("transport failed");
    return {active: false, hotkeyReady: true, watchdogArmed: false, state: "pending:tx.idle"};
  };
  const controls = new TransmitControls(invoke, state, watchdog, []);
  await controls.stop();
  await controls.refresh();
  assert.equal(state.textContent, "pending:tx.release_unconfirmed");
  fail = false;
  await controls.stop();
  assert.equal(state.textContent, "pending:tx.idle");
});

test("an old status response cannot undo a stop result", async () => {
  const state = {}, watchdog = {};
  let resolveOld;
  const invoke = command => command === "tx_status"
    ? new Promise(resolve => { resolveOld = resolve; })
    : Promise.resolve({active:false, hotkeyReady:true, watchdogArmed:false, state:"pending:tx.stopped"});
  const controls = new TransmitControls(invoke, state, watchdog, []);
  const old = controls.refresh();
  await controls.stop();
  resolveOld({active:true, hotkeyReady:true, watchdogArmed:true, state:"pending:tx.transmitting"});
  await old;
  assert.equal(state.textContent, "pending:tx.stopped");
  assert.equal(watchdog.textContent, "pending:tx.watchdog_idle");
});

test("SWL banner reflects the session rather than persisted configuration", () => {
  const elements = {swl: {}, "swl-dialog": {}, "tx-arm": {}};
  const prior = globalThis.document;
  globalThis.document = {getElementById: id => elements[id]};
  try {
    const state = {}, watchdog = {};
    const controls = new TransmitControls(async () => {}, state, watchdog, []);
    const idle = {active: false, armed: false, hotkeyReady: true, watchdogArmed: false, state: "pending:tx.idle"};
    controls.render(idle);
    assert.equal(elements.swl.hidden, false);
    assert.equal(elements["swl-dialog"].hidden, false);
    assert.equal(elements["tx-arm"].disabled, false);
    controls.render({...idle, armed: true});
    assert.equal(elements.swl.hidden, true);
    assert.equal(elements["swl-dialog"].hidden, true);
    assert.equal(elements["tx-arm"].disabled, true);
    controls.render({...idle, active: true});
    assert.equal(elements.swl.hidden, true);
    controls.render(idle);
    assert.equal(elements.swl.hidden, false);
    assert.equal(elements["tx-arm"].disabled, false);
  } finally {
    if (prior === undefined) delete globalThis.document;
    else globalThis.document = prior;
  }
});
