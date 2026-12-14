import assert from "node:assert/strict";
import test from "node:test";
import { readFileSync, readdirSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { TransmitControls, TX_TEXT } from "../ui/transmit.js";

test("status displays the watchdog and stop works from both locations", async () => {
  const state = {}, watchdog = {}, buttons = [{}, {}];
  let transmitting = true;
  const invoke = async command => {
    if (command === "tx_stop") transmitting = false;
    return {active: transmitting, hotkeyReady: true, watchdogArmed: transmitting,
      state: transmitting ? TX_TEXT.transmitting : TX_TEXT.stopped};
  };
  const controls = new TransmitControls(invoke, state, watchdog, buttons);
  await controls.refresh();
  assert.equal(state.textContent, TX_TEXT.transmitting);
  assert.equal(watchdog.textContent, TX_TEXT.watchdogArmed);
  buttons[0].onclick();
  await new Promise(resolve => setTimeout(resolve, 0));
  assert.equal(state.textContent, TX_TEXT.stopped);
  assert.equal(watchdog.textContent, TX_TEXT.watchdogIdle);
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
    return {active: false, hotkeyReady: true, watchdogArmed: false, state: TX_TEXT.idle};
  };
  const controls = new TransmitControls(invoke, state, watchdog, []);
  await controls.stop();
  await controls.refresh();
  assert.equal(state.textContent, TX_TEXT.releaseUnconfirmed);
  fail = false;
  await controls.stop();
  assert.equal(state.textContent, TX_TEXT.idle);
});

test("an old status response cannot undo a stop result", async () => {
  const state = {}, watchdog = {};
  let resolveOld;
  const invoke = command => command === "tx_status"
    ? new Promise(resolve => { resolveOld = resolve; })
    : Promise.resolve({active:false, hotkeyReady:true, watchdogArmed:false, state:TX_TEXT.stopped});
  const controls = new TransmitControls(invoke, state, watchdog, []);
  const old = controls.refresh();
  await controls.stop();
  resolveOld({active:true, hotkeyReady:true, watchdogArmed:true, state:TX_TEXT.transmitting});
  await old;
  assert.equal(state.textContent, TX_TEXT.stopped);
  assert.equal(watchdog.textContent, TX_TEXT.watchdogIdle);
});

test("unchanged idle TX status skips DOM writes while active status stays current", () => {
  let writes = 0;
  const state = { set textContent(value) { writes++; this.value = value; } };
  const controls = new TransmitControls(async () => {}, state, {}, []);
  const idle = {active:false, armed:false, hotkeyReady:true, watchdogArmed:false, state:TX_TEXT.idle};
  controls.render(idle);
  controls.render({...idle});
  assert.equal(writes, 1);
  assert.equal(controls.pollFast, false);
  controls.render({...idle, active:true, state:TX_TEXT.transmitting});
  assert.equal(writes, 2);
  assert.equal(controls.pollFast, true);
});

test("SWL banner reflects the session rather than persisted configuration", () => {
  const elements = {swl: {}, "swl-dialog": {}, "tx-arm": {}};
  const prior = globalThis.document;
  globalThis.document = {getElementById: id => elements[id]};
  try {
    const state = {}, watchdog = {};
    const controls = new TransmitControls(async () => {}, state, watchdog, []);
    const idle = {active: false, armed: false, hotkeyReady: true, watchdogArmed: false, state: TX_TEXT.idle};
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

test("transmit controls ship readable text instead of untranslated keys", () => {
  const file = path => fileURLToPath(new URL(path, import.meta.url));
  const sources = ["../ui/transmit.js", "../src/transmit_session.rs", "../src/transmit_audio.rs"].map(file);
  const core = file("../../tdigi-core/src/transmit");
  for (const name of readdirSync(core, { recursive: true })) if (name.endsWith(".rs")) sources.push(join(core, name));
  for (const source of sources) {
    assert.doesNotMatch(readFileSync(source, "utf8"), source.endsWith(".rs") ? /"[^"\n]*pending:[\w.]/ : /pending:/, source);
  }
  const html = readFileSync(file("../ui/index.html"), "utf8");
  for (const [, id, body] of html.matchAll(/id="(tx-[\w-]+)"[^>]*>([^<]*)</g)) {
    assert.doesNotMatch(body, /pending:/, id);
  }
  assert.match(html, new RegExp(">" + TX_TEXT.arm + "<"));
  assert.equal(new Set(Object.values(TX_TEXT)).size, Object.keys(TX_TEXT).length);
});
