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

function controlsDocument(t) {
  const elements = {swl: {}, "swl-dialog": {}, "tx-arm": {}};
  const prior = globalThis.document;
  globalThis.document = {getElementById: id => elements[id]};
  t.after(() => {
    if (prior === undefined) delete globalThis.document;
    else globalThis.document = prior;
  });
  return elements;
}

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
  const arm = controlsDocument(t)["tx-arm"], state = {};
  const stopped = {active: false, armed: false, hotkeyReady: true, state: TX_TEXT.stopped, requestEpoch: "1"};
  let finishStop, unavailable = false, attempts = 0, confirmations = 0;
  const confirm = () => { ++confirmations; return true; };
  const controls = new TransmitControls(async command => {
    if (command === "tx_arm") ++attempts;
    if (command === "tx_stop") return new Promise(resolve => { finishStop = resolve; });
    if (unavailable) throw new Error("no status");
    return stopped;
  }, state, {}, []);
  assert.equal(arm.disabled, true);
  await controls.arm(7, 41, "FT8", confirm);
  await controls.refresh();
  assert.equal(arm.disabled, false);
  unavailable = true;
  await controls.refresh();
  assert.equal(state.textContent, TX_TEXT.statusUnavailable);
  assert.equal(arm.disabled, true);
  await controls.arm(7, 41, "FT8", confirm);
  unavailable = false;
  await controls.refresh();
  assert.equal(arm.disabled, false);
  const stopping = controls.stop();
  assert.equal(arm.disabled, true);
  await controls.arm(7, 41, "FT8", confirm);
  finishStop(stopped);
  await stopping;
  assert.equal(arm.disabled, false);
  assert.equal(confirmations, 0);
  assert.equal(attempts, 0);
  await controls.arm(7, 41, "FT8", confirm);
  assert.equal(confirmations, 1);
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

test("failed and successful refreshes preserve an unconfirmed stop until stop succeeds", async t => {
  const state = {}, watchdog = {}, elements = controlsDocument(t);
  let fail = true;
  const invoke = async () => {
    if (fail) throw new Error("transport failed");
    return {active: false, hotkeyReady: true, watchdogArmed: false, state: TX_TEXT.idle, requestEpoch: "1"};
  };
  const controls = new TransmitControls(invoke, state, watchdog, []);
  await controls.stop();
  assert.equal(state.textContent, TX_TEXT.releaseUnconfirmed);
  await controls.refresh();
  assert.equal(state.textContent, TX_TEXT.releaseUnconfirmed);
  fail = false;
  await controls.refresh();
  assert.equal(state.textContent, TX_TEXT.releaseUnconfirmed);
  assert.equal(elements["tx-arm"].disabled, true);
  assert.equal(elements.swl.hidden, true);
  await controls.stop();
  assert.equal(state.textContent, TX_TEXT.idle);
  assert.equal(elements["tx-arm"].disabled, false);
  assert.equal(elements.swl.hidden, false);
});

test("a session release warning survives a failed poll and clears after an external stop", async t => {
  const state = {}, arm = controlsDocument(t)["tx-arm"];
  const warning = "Release needs confirmation";
  let status = {active: true, hotkeyReady: true, watchdogArmed: false, state: warning, releaseUnconfirmed: true};
  const invoke = async () => {
    if (!status) throw new Error("transport failed");
    return status;
  };
  const controls = new TransmitControls(invoke, state, {}, []);
  await controls.refresh();
  assert.equal(state.textContent, warning);
  assert.equal(arm.disabled, true);
  status = null;
  await controls.refresh();
  assert.equal(state.textContent, warning);
  status = {active: false, hotkeyReady: true, watchdogArmed: false, state: TX_TEXT.stopped, releaseUnconfirmed: false, requestEpoch: "3"};
  await controls.refresh();
  assert.equal(state.textContent, TX_TEXT.stopped);
  assert.equal(arm.disabled, false);
  assert.equal(controls.pollFast, false);
});

test("an Arm reply lost after Stop cannot restore the armed display", async () => {
  const state = {};
  const idle = {active:false, armed:false, hotkeyReady:true, state:TX_TEXT.idle, requestEpoch:"1"};
  const stopped = {...idle, state:TX_TEXT.stopped, requestEpoch:"3"};
  let failArm;
  let latest = idle;
  const controls = new TransmitControls(async (command, request) => {
    if (command === "tx_arm" && request.expectedSessionId === 41 && request.expectedEpoch === "1") {
      latest = {...idle, armed:true, requestEpoch:"2"};
      return new Promise((_, reject) => { failArm = reject; });
    }
    if (command === "tx_stop") latest = stopped;
    return latest;
  }, state, {}, []);
  await controls.refresh();
  const pending = controls.arm(7, 41, "FT8", () => true);
  assert.equal(latest.armed, true);
  await controls.stop();
  failArm(new Error("lost response"));
  await pending;
  assert.equal(state.textContent, TX_TEXT.stopped);
  assert.equal(controls.pollFast, false);
});

test("a delayed Arm reply cannot hide an audio stop warning or allow another Arm", async () => {
  const state = {};
  const idle = {active:false, armed:false, hotkeyReady:true, state:TX_TEXT.idle, requestEpoch:"1"};
  let resolveArm, armCalls = 0;
  const controls = new TransmitControls(async command => {
    if (command === "tx_arm") {
      armCalls++;
      return new Promise(resolve => { resolveArm = resolve; });
    }
    if (command === "tx_stop") throw TX_TEXT.audioStopUnconfirmed;
    return idle;
  }, state, {}, []);
  await controls.refresh();
  const pending = controls.arm(7, 41, "FT8", () => true);
  await controls.stop();
  resolveArm({...idle, armed:true, requestEpoch:"2"});
  await pending;
  assert.equal(state.textContent, TX_TEXT.audioStopUnconfirmed);
  await controls.arm(7, 41, "FT8", () => true);
  assert.equal(armCalls, 1);
});

test("Arm respects Stop during confirmation and refreshes after a lost reply", async () => {
  for (const stop of [false, true]) {
    const initial = "9007199254740993";
    let applied = false, epoch = BigInt(initial);
    const state = {};
    const controls = new TransmitControls(async (command, request) => {
      if (command === "tx_arm") {
        if (request?.licensed && request.expectedRevision === 7 &&
            request.expectedSessionId === 41 && request.expectedEpoch === String(epoch)) {
          applied = true;
          epoch++;
        }
        throw new Error("lost response");
      }
      return {active:false, armed:applied, requestEpoch:String(epoch), hotkeyReady:true, state:TX_TEXT.stopped};
    }, state, {}, []);
    await controls.refresh();
    await controls.arm(7, 41, "FT8", () => false);
    assert.equal(applied, false);
    await controls.arm(7, 41, "FT8", () => {
      if (stop) {
        epoch++;
        controls.render({active:false, armed:false, requestEpoch:String(epoch), hotkeyReady:true, state:TX_TEXT.stopped});
      }
      return true;
    });
    assert.equal(applied, !stop);
    assert.equal(state.textContent, stop ? TX_TEXT.stopped : TX_TEXT.armed);
  }
});

test("a failed arm clears on the next identical status and stale arm results cannot undo Stop", async () => {
  const idle = {active: false, armed: false, hotkeyReady: true, state: TX_TEXT.idle, requestEpoch: "1"};
  const state = {}, args = {expectedRevision: 7, expectedSessionId: 41, expectedEpoch: "1", mode: "FT4", licensed: true};
  let respond, received;
  const invoke = (command, request) => {
    if (command === "tx_arm") {
      received = request;
      return new Promise((resolve, reject) => {
        respond = success => success ? resolve({...idle, armed: true}) : reject(new Error("busy"));
      });
    }
    return command === "tx_stop" ? {...idle, state: TX_TEXT.stopped} : idle;
  };
  const controls = new TransmitControls(invoke, state, {}, []);
  await controls.refresh();
  const attempt = controls.arm(7, 41, "FT4", () => true);
  assert.deepEqual(received, args);
  respond(false);
  await attempt;
  assert.equal(state.textContent, TX_TEXT.armRequired);
  await controls.refresh();
  assert.equal(state.textContent, TX_TEXT.idle);
  for (const success of [true, false]) {
    const delayed = controls.arm(7, 41, "FT4", () => true);
    await controls.stop();
    respond(success);
    await delayed;
    assert.equal(state.textContent, TX_TEXT.stopped);
  }
});

test("a failed Arm recovery poll keeps Arm disabled until status is known", async t => {
  const state = {}, arm = controlsDocument(t)["tx-arm"];
  const idle = {active: false, armed: false, hotkeyReady: true, state: TX_TEXT.idle, requestEpoch: "1"};
  let failRecovery;
  const controls = new TransmitControls(async command => {
    if (command === "tx_arm") throw new Error("lost reply");
    if (!failRecovery) return new Promise((_, reject) => { failRecovery = reject; });
    return idle;
  }, state, {}, []);
  controls.render(idle);
  const attempt = controls.arm(7, 41, "FT8", () => true);
  await Promise.resolve();
  assert.equal(arm.disabled, true);
  failRecovery(new Error("transport failed"));
  await attempt;
  assert.equal(state.textContent, TX_TEXT.statusUnavailable);
  assert.equal(arm.disabled, true);
  await controls.refresh();
  assert.equal(state.textContent, TX_TEXT.idle);
  assert.equal(arm.disabled, false);
});

test("a failed overlapping request cannot hide an armed or unconfirmed session", async t => {
  const elements = controlsDocument(t);
  const idle = {active: false, armed: false, hotkeyReady: true, state: TX_TEXT.idle, requestEpoch: "1"};
  for (const command of ["tx_arm", "tx_status"]) {
    const accepted = command === "tx_arm"
      ? {...idle, armed: true}
      : {...idle, active: true, releaseUnconfirmed: true, state: TX_TEXT.releaseUnconfirmed};
    for (const olderFirst of [true, false]) {
      const state = {}, replies = [];
      const invoke = name => {
        if (replies.length === 2) return Promise.reject(new Error("recovery unavailable"));
        return new Promise((resolve, reject) => {
          replies.push(() => name === command ? resolve(accepted) : reject(new Error("unavailable")));
        });
      };
      const controls = new TransmitControls(invoke, state, {}, []);
      controls.render(idle);
      const first = command === "tx_arm" ? controls.arm(7, 41, "FT8", () => true) : controls.refresh();
      const second = command === "tx_arm" ? controls.refresh() : controls.arm(7, 41, "FT8", () => true);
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
});

test("Arm and a concurrent poll use the session observation order in both reply orders", async t => {
  const elements = controlsDocument(t);
  const idle = {active: false, armed: false, hotkeyReady: true, state: TX_TEXT.idle, requestEpoch: "1"};
  const armed = {...idle, armed: true, sequence: 2, requestEpoch: "2"};
  const stopped = {...idle, state: TX_TEXT.stopped, sequence: 3, requestEpoch: "3"};
  for (const snapshot of [{...idle, sequence: 1}, stopped]) {
    for (const armFirst of [true, false]) {
      const state = {}, replies = {};
      const invoke = command => new Promise(resolve => { replies[command] = resolve; });
      const controls = new TransmitControls(invoke, state, {}, []);
      controls.render(idle);
      const arm = controls.arm(7, 41, "FT8", () => true);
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
  controls.render({active: false, armed: false, hotkeyReady: true, state: TX_TEXT.idle, requestEpoch: "1"});
  const poll = controls.refresh();
  const arm = controls.arm(7, 41, "FT8", () => true);
  assert.equal(deferred.length, 2);
  await controls.stop();
  for (const reply of deferred) reply({active: true, armed: true, watchdogArmed: true});
  await Promise.all([poll, arm]);
  assert.equal(state.textContent, TX_TEXT.releaseUnconfirmed);
  assert.equal(watchdog.textContent, TX_TEXT.watchdogIdle);
});

test("audio stop warnings survive refresh and yield to an unconfirmed PTT retry", async () => {
  const state = {};
  const audio = "Audio stop not confirmed. Transmit remains blocked.";
  let warning = audio;
  let status = TX_TEXT.stopped;
  const controls = new TransmitControls(async command => {
    if (command === "tx_stop" && warning) throw warning;
    return {active: Boolean(warning), hotkeyReady: true, watchdogArmed: false,
      releaseUnconfirmed: status !== TX_TEXT.stopped, state: status};
  }, state, {}, []);
  await controls.stop();
  assert.equal(state.textContent, audio);
  assert.equal(state.title, audio);
  await controls.refresh();
  assert.equal(state.textContent, audio);
  status = TX_TEXT.releaseUnconfirmed;
  await controls.refresh();
  assert.equal(state.textContent, TX_TEXT.releaseUnconfirmed);
  status = audio;
  await controls.refresh();
  assert.equal(state.textContent, audio);
  await controls.stop();
  assert.equal(state.textContent, audio);
  warning = TX_TEXT.releaseUnconfirmed;
  await controls.stop();
  assert.equal(state.textContent, TX_TEXT.releaseUnconfirmed);
  warning = null;
  status = TX_TEXT.stopped;
  await controls.stop();
  assert.equal(state.textContent, TX_TEXT.stopped);
});

test("a hotkey Stop warning survives a failed status request and reflects a retry", async () => {
  for (const first of [TX_TEXT.releaseUnconfirmed, TX_TEXT.audioStopUnconfirmed, "Output still active"]) {
    const state = {};
    let message = first;
    const controls = new TransmitControls(async () => {
      if (!message) throw new Error("status failed");
      return {active: true, hotkeyReady: true, releaseUnconfirmed: true, state: message};
    }, state, {}, []);
    await controls.refresh();
    assert.equal(state.textContent, first);
    message = null;
    await controls.refresh();
    assert.equal(state.textContent, first);
    message = first === TX_TEXT.releaseUnconfirmed
      ? TX_TEXT.audioStopUnconfirmed : TX_TEXT.releaseUnconfirmed;
    await controls.refresh();
    assert.equal(state.textContent, message);
  }
});

test("an uncertain Stop response takes priority over a previous audio warning", async () => {
  const state = {};
  let failing = false;
  const controls = new TransmitControls(async command => {
    if (failing && command === "tx_stop") throw new Error("private device error");
    if (command === "tx_stop") throw TX_TEXT.audioStopUnconfirmed;
    return {active: true, hotkeyReady: true, releaseUnconfirmed: true, state: TX_TEXT.audioStopUnconfirmed};
  }, state, {}, []);
  await controls.stop();
  assert.equal(state.textContent, TX_TEXT.audioStopUnconfirmed);
  failing = true;
  await controls.stop();
  assert.equal(state.textContent, TX_TEXT.releaseUnconfirmed);
  failing = false;
  await controls.refresh();
  assert.equal(state.textContent, TX_TEXT.releaseUnconfirmed);
});

test("a failed Stop in Settings stays visible in the dialog until release is confirmed", async t => {
  const nodes = {"tx-stop-warning": {}, "tx-arm": {}, swl: {}, "swl-dialog": {},
    "openhpsdr-submit": {}, "tci-send": {}};
  const prior = globalThis.document;
  globalThis.document = {getElementById: id => nodes[id]};
  t.after(() => {
    if (prior === undefined) delete globalThis.document;
    else globalThis.document = prior;
  });
  const state = {}, buttons = [{}, {}];
  let warning = TX_TEXT.audioStopUnconfirmed;
  const controls = new TransmitControls(async command => {
    if (command === "tx_stop" && warning) throw warning;
    if (warning) throw new Error("status failed");
    return {active: false, hotkeyReady: true, requestEpoch: "4", releaseUnconfirmed: false, state: TX_TEXT.stopped};
  }, state, {}, buttons);
  for (const value of [TX_TEXT.audioStopUnconfirmed, TX_TEXT.releaseUnconfirmed]) {
    warning = value;
    buttons[1].onclick();
    await new Promise(resolve => setImmediate(resolve));
    await controls.refresh();
    assert.equal(nodes["tx-stop-warning"].textContent, value);
    assert.equal(state.textContent, value);
    assert.equal(nodes["tx-arm"].disabled, true);
    assert.equal(nodes["openhpsdr-submit"].disabled, true);
    assert.equal(nodes["tci-send"].disabled, true);
    assert.equal(nodes["swl-dialog"].hidden, true);
  }
  warning = null;
  await controls.refresh();
  assert.equal(nodes["tx-stop-warning"].textContent, "");
  assert.equal(state.textContent, TX_TEXT.stopped);
  assert.equal(nodes["tx-arm"].disabled, false);
  assert.equal(nodes["swl-dialog"].hidden, false);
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
  controls.render({...idle, active:true, state:TX_TEXT.transmitting, sequence: 7});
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
    const idle = {active: false, armed: false, hotkeyReady: true, watchdogArmed: false, state: TX_TEXT.idle, requestEpoch: "0"};
    controls.render({...idle, requestEpoch: undefined});
    assert.equal(elements["tx-arm"].disabled, true);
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

test("OpenHPSDR Send consumes the observed arm and ignores repeat clicks", async () => {
  const sent = [];
  const controls = new TransmitControls(async (command, args) => {
    sent.push([command, args]);
    return { active: true, armed: false, requestEpoch: "9" };
  }, {}, {}, []);
  const send = () => controls.send(8, 12, "FT8", "CQ K0EDL");
  await send();
  controls.render({ active: false, armed: true, hotkeyReady: true, requestEpoch: "8" });
  await Promise.all([send(), send()]);
  await send();
  assert.deepEqual(sent, [["tx_send", { expectedRevision: 8, expectedSessionId: 12, expectedEpoch: "8", mode: "FT8", message: "CQ K0EDL" }]]);
});

test("TCI send requires an arm and uses the current session and one-shot epoch", async () => {
  const calls = [];
  const controls = new TransmitControls(async (command, request) => {
    calls.push([command, request]);
    return { active: true, armed: false, requestEpoch: "13" };
  }, {}, {}, []);
  const send = () => controls.send(2, 8, "FT8", "CQ K0EDL EM12");
  await send();
  controls.render({ armed: true, requestEpoch: "12" });
  await send();
  await send();
  assert.deepEqual(calls, [["tx_send", { expectedRevision: 2, expectedSessionId: 8,
    expectedEpoch: "12", mode: "FT8", message: "CQ K0EDL EM12" }]]);
});

test("a delayed Send reply cannot rearm the previous session after Stop", async () => {
  for (const dialog of [false, true]) {
    let reply;
    const stopped = { sequence: 3, active: false, armed: false, requestEpoch: "9", hotkeyReady: true, state: TX_TEXT.stopped };
    const controls = new TransmitControls(command => {
      if (command === "tx_stop") return stopped;
      assert.equal(command, "tx_send");
      return new Promise(resolve => { reply = resolve; });
    }, {}, {}, []);
    const armed = { sequence: 1, active: false, armed: true, requestEpoch: "8", hotkeyReady: true };
    controls.render(armed);
    const pending = dialog
      ? controls.sendRequest({ expectedEpoch: "8" }, "CQ K0EDL")
      : controls.send(3, 9, "FT8", "CQ K0EDL");
    await controls.stop();
    reply({ ...armed, sequence: 2 });
    await pending;
    assert.equal(controls.armed, false);
    assert.equal(controls.requestEpoch, "9");
    assert.equal(controls.state.textContent, TX_TEXT.stopped);
  }
});

test("TCI and OpenHPSDR show a sender mismatch only while the request is still armed", async () => {
  const state = {};
  const mismatch = "The sending callsign must match My Call in Station Details.";
  const status = { armed: true, active: false, hotkeyReady: true, requestEpoch: "12" };
  let rejection = mismatch;
  const controls = new TransmitControls(async command => {
    if (command === "tx_send") throw rejection;
    return status;
  }, state, {}, []);
  controls.render(status);
  const send = () => controls.send(2, 8, "FT8", "CQ K1ABC FN42");
  await send();
  assert.equal(state.textContent, mismatch);
  await controls.refresh();
  assert.equal(state.textContent, mismatch);
  rejection = "unexpected transport detail";
  await send();
  assert.equal(state.textContent, TX_TEXT.failed);
  rejection = mismatch;
  Object.assign(status, {armed: false, state: TX_TEXT.stopped, requestEpoch: "13"});
  await send();
  assert.equal(state.textContent, TX_TEXT.stopped);
});
