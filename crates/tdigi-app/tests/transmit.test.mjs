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

test("an identical status restores the display after a failed refresh", async () => {
  const state = {}, watchdog = {};
  let fail = false;
  const invoke = async () => {
    if (fail) throw new Error("transport failed");
    return {active: true, hotkeyReady: true, watchdogArmed: true, state: TX_TEXT.transmitting};
  };
  const controls = new TransmitControls(invoke, state, watchdog, []);
  await controls.refresh();
  assert.equal(state.textContent, TX_TEXT.transmitting);
  fail = true;
  await controls.refresh();
  assert.equal(state.textContent, TX_TEXT.statusUnavailable);
  assert.equal(watchdog.textContent, TX_TEXT.watchdogArmed);
  assert.equal(controls.pollFast, true);
  fail = false;
  await controls.refresh();
  assert.equal(state.textContent, TX_TEXT.transmitting);
});

test("Arm needs a current status and stays disabled until Stop returns", async t => {
  const arm = {}, state = {};
  const prior = globalThis.document;
  globalThis.document = {getElementById: id => id === "tx-arm" ? arm : null};
  t.after(() => {
    if (prior === undefined) delete globalThis.document;
    else globalThis.document = prior;
  });
  const stopped = {active: false, armed: false, hotkeyReady: true, state: TX_TEXT.stopped};
  let finishStop, unavailable = false, attempts = 0;
  const controls = new TransmitControls(async command => {
    if (command === "tx_arm") ++attempts;
    if (command === "tx_stop") return new Promise(resolve => { finishStop = resolve; });
    if (unavailable) throw new Error("no status");
    return stopped;
  }, state, {}, []);
  assert.equal(arm.disabled, true);
  await controls.arm({});
  await controls.refresh();
  assert.equal(arm.disabled, false);
  unavailable = true;
  await controls.refresh();
  assert.equal(state.textContent, TX_TEXT.statusUnavailable);
  assert.equal(arm.disabled, true);
  await controls.arm({});
  unavailable = false;
  await controls.refresh();
  assert.equal(arm.disabled, false);
  const stopping = controls.stop();
  assert.equal(arm.disabled, true);
  await controls.arm({});
  finishStop(stopped);
  await stopping;
  assert.equal(arm.disabled, false);
  assert.equal(attempts, 0);
  await controls.arm({});
  assert.equal(attempts, 1);
});

test("a successful stop retry clears the warning even with the same stopped status", async () => {
  const state = {};
  let attempts = 0;
  const invoke = async command => {
    if (command === "tx_stop" && ++attempts === 2) throw new Error("transport failed");
    return {active: false, hotkeyReady: true, watchdogArmed: false, state: TX_TEXT.stopped};
  };
  const controls = new TransmitControls(invoke, state, {}, []);
  await controls.stop();
  assert.equal(state.textContent, TX_TEXT.stopped);
  await controls.stop();
  assert.equal(state.textContent, TX_TEXT.releaseUnconfirmed);
  await controls.stop();
  assert.equal(state.textContent, TX_TEXT.stopped);
  assert.equal(attempts, 3);
});

test("failed and successful refreshes preserve an unconfirmed stop until stop succeeds", async () => {
  const state = {}, watchdog = {};
  let fail = true;
  const invoke = async () => {
    if (fail) throw new Error("transport failed");
    return {active: false, hotkeyReady: true, watchdogArmed: false, state: TX_TEXT.idle};
  };
  const controls = new TransmitControls(invoke, state, watchdog, []);
  await controls.stop();
  assert.equal(state.textContent, TX_TEXT.releaseUnconfirmed);
  await controls.refresh();
  assert.equal(state.textContent, TX_TEXT.releaseUnconfirmed);
  fail = false;
  await controls.refresh();
  assert.equal(state.textContent, TX_TEXT.releaseUnconfirmed);
  await controls.stop();
  assert.equal(state.textContent, TX_TEXT.idle);
});

test("a session release warning survives a failed poll and clears after an external stop", async () => {
  const state = {}, arm = {};
  const prior = globalThis.document;
  globalThis.document = {getElementById: id => id === "tx-arm" ? arm : null};
  const warning = "Release needs confirmation";
  let status = {active: true, hotkeyReady: true, watchdogArmed: false, state: warning, releaseUnconfirmed: true};
  const invoke = async () => {
    if (!status) throw new Error("transport failed");
    return status;
  };
  try {
    const controls = new TransmitControls(invoke, state, {}, []);
    await controls.refresh();
    assert.equal(state.textContent, warning);
    assert.equal(arm.disabled, true);
    status = null;
    await controls.refresh();
    assert.equal(state.textContent, warning);
    status = {active: false, hotkeyReady: true, watchdogArmed: false, state: TX_TEXT.stopped, releaseUnconfirmed: false};
    await controls.refresh();
    assert.equal(state.textContent, TX_TEXT.stopped);
    assert.equal(arm.disabled, false);
    assert.equal(controls.pollFast, false);
  } finally {
    if (prior === undefined) delete globalThis.document;
    else globalThis.document = prior;
  }
});

test("a failed arm clears on the next identical status and stale arm results cannot undo Stop", async () => {
  const idle = {active: false, armed: false, hotkeyReady: true, state: TX_TEXT.idle};
  const state = {}, args = {expectedRevision: 7, mode: "FT4", licensed: true};
  let respond;
  const invoke = (command, request) => {
    if (command === "tx_arm") {
      assert.deepEqual(request, args);
      return new Promise((resolve, reject) => {
        respond = success => success ? resolve({...idle, armed: true}) : reject(new Error("busy"));
      });
    }
    return command === "tx_stop" ? {...idle, state: TX_TEXT.stopped} : idle;
  };
  const controls = new TransmitControls(invoke, state, {}, []);
  await controls.refresh();
  const attempt = controls.arm(args);
  respond(false);
  await attempt;
  assert.equal(state.textContent, TX_TEXT.armRequired);
  await controls.refresh();
  assert.equal(state.textContent, TX_TEXT.idle);
  for (const success of [true, false]) {
    const delayed = controls.arm(args);
    await controls.stop();
    respond(success);
    await delayed;
    assert.equal(state.textContent, TX_TEXT.stopped);
  }
});

test("a failed overlapping request cannot hide an armed or unconfirmed session", async () => {
  const elements = {swl: {}, "tx-arm": {}};
  const prior = globalThis.document;
  globalThis.document = {getElementById: id => elements[id]};
  try {
    const idle = {active: false, armed: false, hotkeyReady: true, state: TX_TEXT.idle};
    for (const command of ["tx_arm", "tx_status"]) {
      const accepted = command === "tx_arm"
        ? {...idle, armed: true}
        : {...idle, active: true, releaseUnconfirmed: true, state: TX_TEXT.releaseUnconfirmed};
      for (const olderFirst of [true, false]) {
        const state = {}, replies = [];
        const invoke = name => new Promise((resolve, reject) => {
          replies.push(() => name === command ? resolve(accepted) : reject(new Error("unavailable")));
        });
        const controls = new TransmitControls(invoke, state, {}, []);
        controls.render(idle);
        const first = command === "tx_arm" ? controls.arm({}) : controls.refresh();
        const second = command === "tx_arm" ? controls.refresh() : controls.arm({});
        if (olderFirst) {
          replies[0]();
          await first;
          replies[1]();
        } else {
          replies[1]();
          await second;
          replies[0]();
        }
        await Promise.all([first, second]);
        assert.equal(elements.swl.hidden, true);
        assert.equal(elements["tx-arm"].disabled, true);
        assert.equal(controls.pollFast, true);
        assert.equal(state.textContent, !accepted.armed ? accepted.state
          : olderFirst ? TX_TEXT.statusUnavailable : TX_TEXT.armed);
      }
    }
  } finally {
    if (prior === undefined) delete globalThis.document;
    else globalThis.document = prior;
  }
});

test("Arm and a concurrent poll use the session observation order in both reply orders", async t => {
  const elements = {swl: {}, "swl-dialog": {}, "tx-arm": {}};
  const prior = globalThis.document;
  globalThis.document = {getElementById: id => elements[id]};
  t.after(() => {
    if (prior === undefined) delete globalThis.document;
    else globalThis.document = prior;
  });
  const idle = {active: false, armed: false, hotkeyReady: true, state: TX_TEXT.idle};
  const armed = {...idle, armed: true, sequence: 2};
  const stopped = {...idle, state: TX_TEXT.stopped, sequence: 3};
  for (const snapshot of [{...idle, sequence: 1}, stopped]) {
    for (const armFirst of [true, false]) {
      const state = {}, replies = {};
      const invoke = command => new Promise(resolve => { replies[command] = resolve; });
      const controls = new TransmitControls(invoke, state, {}, []);
      controls.render(idle);
      const arm = controls.arm({});
      const poll = controls.refresh();
      if (armFirst) {
        replies.tx_arm(armed);
        await arm;
        replies.tx_status(snapshot);
      } else {
        replies.tx_status(snapshot);
        await poll;
        replies.tx_arm(armed);
      }
      await Promise.all([arm, poll]);
      const stillArmed = snapshot !== stopped;
      assert.equal(state.textContent, stillArmed ? TX_TEXT.armed : TX_TEXT.stopped);
      assert.equal(elements.swl.hidden, stillArmed);
      assert.equal(elements["swl-dialog"].hidden, stillArmed);
      assert.equal(elements["tx-arm"].disabled, stillArmed);
      assert.equal(controls.pollFast, stillArmed);
      const next = controls.refresh();
      replies.tx_status({...stopped, sequence: 4});
      await next;
      assert.equal(state.textContent, TX_TEXT.stopped);
      assert.equal(controls.pollFast, false);
    }
  }
});

test("a failed Stop invalidates all earlier command and poll results", async () => {
  const state = {}, deferred = [], watchdog = {};
  const invoke = command => command === "tx_stop"
    ? Promise.reject(new Error("timeout"))
    : new Promise(resolve => deferred.push(resolve));
  const controls = new TransmitControls(invoke, state, watchdog, []);
  controls.render({active: false, armed: false, hotkeyReady: true, state: TX_TEXT.idle});
  const poll = controls.refresh();
  const arm = controls.arm({});
  await controls.stop();
  for (const reply of deferred) reply({active: true, armed: true, watchdogArmed: true});
  await Promise.all([poll, arm]);
  assert.equal(state.textContent, TX_TEXT.releaseUnconfirmed);
  assert.equal(watchdog.textContent, TX_TEXT.watchdogIdle);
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
  controls.render({...idle, sequence: 5});
  controls.render({...idle, sequence: 6});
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
    controls.render({...idle, releaseUnconfirmed: true, state: TX_TEXT.releaseUnconfirmed});
    assert.equal(elements.swl.hidden, true);
    assert.equal(elements["swl-dialog"].hidden, true);
    assert.equal(elements["tx-arm"].disabled, true);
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
