import assert from "node:assert/strict";
import test from "node:test";
import {ListenControls} from "../ui/listen.js";

const nextTurn = () => new Promise(resolve => setImmediate(resolve));
const stale = {code: "StaleRevision", message: "Scope viewport changed"};

function listenQueue(t) {
  const nodes = {}, calls = [];
  const el = id => nodes[id] ??= {id, options: [], style: {}, dataset: {}, querySelectorAll: () => [],
    focus() { document.activeElement = this; },
    setAttribute(key, value) { this[key] = value; }};
  const plot = {addEventListener() {}, getBoundingClientRect: () => ({left: 0, width: 1000}),
    hasPointerCapture: () => false};
  const previous = globalThis.document;
  globalThis.document = {getElementById: el, querySelector: () => plot, addEventListener() {}};
  t.after(() => {
    if (previous === undefined) delete globalThis.document;
    else globalThis.document = previous;
  });
  const frame = {centerHz: 14050000, rateHz: 240000, sessionId: 3, receiverId: "default", rfEpoch: 4, viewRevision: 5};
  const plan = {mode: "USB", dialHz: 14074000, lowHz: 300, highHz: 2700, volume: .5, agc: true};
  let state = {sequence: 10, phase: "running", sessionId: 3, listenRequestId: 8, scopeView: {revision: 5},
    listen: {...frame, vfoId: "listen", revision: 6, enabled: true, plan}};
  const snapshot = (listen = {}, changes = {}) => ({...state, sequence: state.sequence + 1,
    listen: {...state.listen, ...listen}, ...changes});
  const render = value => {
    if (value.sequence < state.sequence) return;
    state = value;
    controls.update(state);
  };
  const invoke = (command, args) => new Promise((resolve, reject) =>
    calls.push({command, request: args?.request, resolve, reject}));
  const controls = new ListenControls({frame}, invoke, () => state, render);
  render(state);
  function take(command = "set_listen") {
    const call = calls.shift();
    assert.equal(call?.command, command);
    return call;
  }
  function clickWaterfall() {
    const click = {pointerId: 1, button: 0, target: el("waterfall"), clientX: 625, preventDefault() {}};
    controls.down(click);
    controls.up(click);
  }
  function tune() {
    clickWaterfall();
    const call = take();
    assert.equal(call.request.plan.dialHz, 14080000);
    assert.equal(call.request.baseViewRevision, 5);
    return call;
  }
  function silence(action, undo = false) {
    if (action === "off") el("listen-toggle").onclick();
    else el("listen-volume").oninput({target: {value: undo ? "0.5" : "0"}});
  }
  async function rejectAndRefresh(call, state, error = stale) {
    call.reject(error);
    await nextTurn();
    take("get_state").resolve(state);
    await nextTurn();
  }
  async function acceptSilence(action, requestId = 10) {
    const call = take(), radio = state.listen;
    const enabled = action !== "off" && radio.enabled;
    const expected = action === "mute" ? {...radio.plan, volume: 0} : radio.plan;
    assert.deepEqual(call.request, {receiverId: radio.receiverId, sessionId: radio.sessionId, vfoId: radio.vfoId,
      baseVfoRevision: radio.revision, rfEpoch: radio.rfEpoch, baseViewRevision: null,
      requestId, enabled, plan: expected});
    call.resolve(snapshot({enabled, plan: expected, revision: radio.revision + 1}, {listenRequestId: requestId}));
    await nextTurn();
    assert.equal(el("listen-toggle")["aria-pressed"], String(enabled));
    assert.equal(el("listen-volume").value, expected.volume);
    assert.equal(controls.listenCommands.busy, false);
    assert.deepEqual(calls, []);
  }
  return {calls, take, tune, clickWaterfall, silence, rejectAndRefresh, acceptSilence, snapshot, render, plan, el};
}

for (const action of ["off", "mute"]) {
  test(`queued ${action} survives a rejected waterfall click without replaying its dial or view`, async t => {
    const ui = listenQueue(t), click = ui.tune();
    ui.silence(action);
    assert.deepEqual(ui.calls, []);
    await ui.rejectAndRefresh(click, ui.snapshot({}, {scopeView: {revision: 6}}));
    await ui.acceptSilence(action);
  });

  test(`queued ${action} uses the new RF plan even if an older acknowledgement arrives last`, async t => {
    const ui = listenQueue(t), click = ui.tune();
    ui.silence(action);
    const ack = ui.snapshot({plan: click.request.plan, revision: 7}, {listenRequestId: 9});
    const plan = {...ui.plan, dialHz: 7074000, agc: false, volume: action === "off" ? 0 : .8};
    ui.render(ui.snapshot({rfEpoch: 5, revision: 8, plan, enabled: action !== "mute"}, {sequence: 12, listenRequestId: 9}));
    assert.deepEqual(ui.calls, []);
    click.resolve(ack);
    await nextTurn();
    await ui.acceptSilence(action);
  });

  test(`direct ${action} retries a stale request once on a fresh plan`, async t => {
    const ui = listenQueue(t);
    ui.silence(action);
    await ui.rejectAndRefresh(ui.take(), ui.snapshot({rfEpoch: 5, plan: {...ui.plan, dialHz: 7074000}}));
    await ui.acceptSilence(action);
  });

  test(`a newer choice cancels queued ${action} before stale recovery`, async t => {
    const ui = listenQueue(t), click = ui.tune();
    ui.silence(action);
    ui.silence(action, true);
    await ui.rejectAndRefresh(click, ui.snapshot({rfEpoch: 5}));
    assert.deepEqual(ui.calls, []);
  });
}

for (const action of ["off", "mute"]) {
  test(`queued ${action} preserves other edits after a successful tuning step`, async t => {
    const ui = listenQueue(t);
    ui.el("listen-up").onclick();
    const step = ui.take();
    ui.el("listen-agc").onchange({target: {checked: false}});
    ui.el("listen-volume").oninput({target: {value: "0.2"}});
    ui.silence(action);
    step.resolve(ui.snapshot({plan: step.request.plan, revision: 7}, {listenRequestId: 9}));
    await nextTurn();
    const next = ui.take();
    assert.equal(next.request.enabled, action !== "off");
    assert.deepEqual(next.request.plan, {...step.request.plan, agc: false, volume: action === "off" ? .2 : 0});
    next.resolve(ui.snapshot({enabled: next.request.enabled, plan: next.request.plan, revision: 8},
      {listenRequestId: 10}));
    await nextTurn();
    assert.deepEqual(ui.calls, []);
  });

  test(`direct ${action} survives a rejected band change with unchanged tuning`, async t => {
    const ui = listenQueue(t);
    ui.silence(action);
    await ui.rejectAndRefresh(ui.take(), ui.snapshot({}, {retuning: true}),
      {code: "StaleSession", message: "Receive session changed"});
    assert.deepEqual(ui.calls, []);
    ui.render(ui.snapshot({}, {retuning: false}));
    await ui.acceptSilence(action);
  });
}

test("Off following a queued waterfall click keeps its view guard until acknowledgement", async t => {
  const ui = listenQueue(t);
  ui.el("listen-up").onclick();
  const step = ui.take();
  ui.clickWaterfall();
  ui.silence("off");
  step.resolve(ui.snapshot({plan: step.request.plan, revision: 7}, {listenRequestId: 9}));
  await nextTurn();
  const combined = ui.take();
  assert.equal(combined.request.baseViewRevision, 5);
  assert.equal(combined.request.enabled, false);
  await ui.rejectAndRefresh(combined, ui.snapshot({}, {scopeView: {revision: 6}}));
  await ui.acceptSilence("off", 11);
});

test("arrow steps update the focused MHz field before Enter can restore the old value", t => {
  const ui = listenQueue(t);
  const input = ui.el("listen-frequency");
  input.setCustomValidity = () => {};
  document.activeElement = input;
  input.onkeydown({key: "ArrowUp", preventDefault() {}, currentTarget: input});
  assert.equal(input.value, "14.074100");
  assert.equal(ui.take().request.plan.dialHz, 14074100);
});

test("Escape clears an invalid edit and returns to the dial without tuning", t => {
  const ui = listenQueue(t);
  const input = ui.el("listen-frequency");
  input.value = "bad";
  input.setCustomValidity = message => { input.error = message; };
  input.reportValidity = () => {};
  document.activeElement = input;
  const press = key => input.onkeydown({key, preventDefault() {}, currentTarget: input});
  press("Enter");
  assert.ok(input.error);
  press("Escape");
  assert.equal(input.error, "");
  assert.equal(input.value, "14.074000");
  assert.equal(document.activeElement, ui.el("dial"));
  assert.deepEqual(ui.calls, []);
});

test("typing an absolute frequency replaces a queued click and its view guard", async t => {
  const ui = listenQueue(t);
  ui.el("listen-up").onclick();
  const step = ui.take();
  ui.clickWaterfall();
  ui.el("listen-frequency").onkeydown({key: "Enter", preventDefault() {},
    currentTarget: {value: "14.077"}});
  assert.equal(document.activeElement, ui.el("dial"));
  ui.silence("off");
  step.resolve(ui.snapshot({plan: step.request.plan, revision: 7},
    {listenRequestId: 9, scopeView: {revision: 6}}));
  await nextTurn();
  const next = ui.take();
  assert.equal(next.request.enabled, false);
  assert.equal(next.request.baseViewRevision, null);
  assert.equal(next.request.plan.dialHz, 14077000);
  next.resolve(ui.snapshot({enabled: false, plan: next.request.plan, revision: 8}, {listenRequestId: 10}));
  await nextTurn();
  assert.deepEqual(ui.calls, []);
});

test("an already obsolete queued click is removed before sending Off", async t => {
  const ui = listenQueue(t);
  ui.el("listen-up").onclick();
  const step = ui.take();
  ui.clickWaterfall();
  ui.silence("off");
  step.resolve(ui.snapshot({plan: step.request.plan, revision: 7},
    {listenRequestId: 9, scopeView: {revision: 6}}));
  await nextTurn();
  await ui.acceptSilence("off");
});

test("an invalid edit combined with a mute falls back to the accepted filter once", async t => {
  const ui = listenQueue(t);
  ui.el("listen-up").onclick();
  const step = ui.take();
  ui.el("listen-squelch").onchange({target: {value: "9999"}});
  ui.silence("mute");
  step.resolve(ui.snapshot({plan: step.request.plan, revision: 7}, {listenRequestId: 9}));
  await nextTurn();
  const invalid = ui.take();
  assert.equal(invalid.request.plan.volume, 0);
  assert.equal(invalid.request.plan.squelchDb, 9999);
  invalid.reject({code: "Listen", message: "Invalid squelch"});
  await nextTurn();
  await ui.acceptSilence("mute", 11);
});

test("a rejected filter cannot keep Off from reaching the last accepted plan", async t => {
  const ui = listenQueue(t);
  ui.el("listen-low").onchange({target: {value: "450"}});
  const filter = ui.take();
  ui.silence("off");
  filter.reject({code: "Listen", message: "Invalid filter"});
  await nextTurn();
  await ui.acceptSilence("off");
});

test("a mute coalesced into a later click survives a change to just the viewport", async t => {
  const ui = listenQueue(t);
  ui.el("listen-up").onclick();
  const step = ui.take();
  ui.silence("mute");
  ui.clickWaterfall();
  step.resolve(ui.snapshot({plan: step.request.plan, revision: 7}, {listenRequestId: 9}));
  await nextTurn();
  const click = ui.take();
  assert.equal(click.request.plan.volume, 0);
  assert.equal(click.request.baseViewRevision, 5);
  await ui.rejectAndRefresh(click, ui.snapshot({}, {scopeView: {revision: 6}}));
  await ui.acceptSilence("mute", 11);
});

for (const retuning of [true, false]) {
  test(`Off survives a band change that is ${retuning ? "in progress" : "complete"} at refresh`, async t => {
    const ui = listenQueue(t);
    ui.silence("off");
    const tuned = {rfEpoch: 5, revision: 7, plan: {...ui.plan, dialHz: 7074000}};
    await ui.rejectAndRefresh(ui.take(), ui.snapshot(retuning ? {} : tuned, {retuning}),
      {code: "StaleSession", message: "Receive session changed"});
    if (retuning) {
      assert.deepEqual(ui.calls, []);
      ui.render(ui.snapshot(tuned, {retuning: false}));
    }
    await ui.acceptSilence("off");
  });
}

test("a stale mute waits for new coordinates and a second rejection cannot start a retry loop", async t => {
  const ui = listenQueue(t);
  ui.silence("mute");
  await ui.rejectAndRefresh(ui.take(), ui.snapshot());
  ui.render(ui.snapshot());
  assert.deepEqual(ui.calls, []);
  ui.render(ui.snapshot({rfEpoch: 5}));
  const retry = ui.take();
  assert.equal(retry.request.plan.volume, 0);
  await ui.rejectAndRefresh(retry, ui.snapshot({rfEpoch: 6}));
  assert.deepEqual(ui.calls, []);
});

test("a new filter edit keeps a mute waiting on a stale snapshot", async t => {
  const ui = listenQueue(t);
  ui.silence("mute");
  await ui.rejectAndRefresh(ui.take(), ui.snapshot());
  ui.el("listen-low").onchange({target: {value: "450"}});
  const edit = ui.take();
  assert.deepEqual(edit.request.plan, {...ui.plan, lowHz: 450, volume: 0});
  edit.resolve(ui.snapshot({plan: edit.request.plan, revision: 7}, {listenRequestId: 10}));
  await nextTurn();
  assert.deepEqual(ui.calls, []);
});

test("a terminal Listen rejection ends the request even when RF changes later", async t => {
  const ui = listenQueue(t);
  ui.silence("off");
  ui.take().reject({code: "Busy", message: "Receiver not running"});
  await nextTurn();
  assert.equal(ui.el("listen-status").textContent, "Receiver not running");
  ui.render(ui.snapshot({rfEpoch: 5}));
  assert.deepEqual(ui.calls, []);
  assert.equal(ui.el("listen-toggle")["aria-pressed"], "true");
});

test("an already muted receiver can still change filters without requesting another mute", async t => {
  const ui = listenQueue(t);
  ui.render(ui.snapshot({plan: {...ui.plan, volume: 0}}));
  ui.el("listen-low").onchange({target: {value: "450"}});
  const filter = ui.take();
  assert.equal(filter.request.plan.lowHz, 450);
  await ui.rejectAndRefresh(filter, ui.snapshot({rfEpoch: 5, plan: ui.plan}));
  assert.deepEqual(ui.calls, []);
});

test("a pending Off can be reversed after an RF gap while the old click is outstanding", async t => {
  const ui = listenQueue(t), click = ui.tune();
  ui.silence("off");
  ui.render(ui.snapshot({rfEpoch: 5, plan: {...ui.plan, dialHz: 7074000}}));
  assert.equal(ui.el("listen-toggle")["aria-pressed"], "false");
  ui.silence("off", true);
  click.reject(stale);
  await nextTurn();
  const newer = ui.take();
  assert.equal(newer.request.enabled, true);
  assert.equal(newer.request.rfEpoch, 5);
  assert.equal(newer.request.plan.dialHz, 7074000);
  newer.resolve(ui.snapshot({revision: 7}, {listenRequestId: 10}));
  await nextTurn();
  assert.deepEqual(ui.calls, []);
});

test("a newer acknowledged Listen request supersedes a stale mute", async t => {
  const ui = listenQueue(t);
  ui.silence("mute");
  await ui.rejectAndRefresh(ui.take(), ui.snapshot({revision: 7, plan: {...ui.plan, volume: .8}}, {listenRequestId: 10}));
  assert.deepEqual(ui.calls, []);
  assert.equal(ui.el("listen-volume").value, .8);
});

for (const replacement of [{sessionId: 4}, {receiverId: "other"}]) {
  test(`an old rejection cannot carry silence into a new ${Object.keys(replacement)[0]} or clear its input`, async t => {
    const ui = listenQueue(t), click = ui.tune();
    ui.silence("off");
    ui.render(ui.snapshot(replacement, {sessionId: replacement.sessionId ?? 3, listenRequestId: null}));
    ui.silence("mute");
    click.reject({code: "StaleSession", message: "Receive session changed"});
    await nextTurn();
    const call = ui.take();
    assert.equal(call.request.sessionId, replacement.sessionId ?? 3);
    assert.equal(call.request.receiverId, replacement.receiverId ?? "default");
    assert.equal(call.request.requestId, 1);
    assert.equal(call.request.enabled, true);
    assert.deepEqual(call.request.plan, {...ui.plan, volume: 0});
    call.resolve(ui.snapshot({plan: call.request.plan, revision: 7}, {listenRequestId: 1}));
    await nextTurn();
    assert.deepEqual(ui.calls, []);
  });
}
