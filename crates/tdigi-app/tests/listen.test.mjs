import assert from "node:assert/strict";
import test from "node:test";
import {parseMhz, zoomViewport, clampView, frequencyAt, adjustEdge, LatestCommand, ListenControls} from "../ui/listen.js";
import {rfViewport, levelForPixel} from "../ui/spectrum.js";

assert.equal(parseMhz("14.074001"), 14074001);
assert.equal(parseMhz("14"), 14000000);
assert.equal(parseMhz("0.000001"), 1);
for (const invalid of ["14.1234567", "14e6", "0", "-14.074", "14,074", ".1", "14."]) assert.equal(parseMhz(invalid), null);
const source = {centerHz: 14050000, rateHz: 240000};
const view = rfViewport(source);
for (const mode of [0,1,2]) {
  const zoom = zoomViewport(view, source, .6, -[100,3,1][mode], mode);
  assert.equal(zoom.spanHz, 120000);
  assert.equal(zoom.centerHz, 14062000);
  assert.equal(zoom.centerHz + .1 * zoom.spanHz, view.low + .6 * view.span);
  const reset = zoomViewport({low: zoom.centerHz - zoom.spanHz/2, span: zoom.spanHz}, source, .6, [100,3,1][mode], mode);
  assert.deepEqual(reset, {centerHz: source.centerHz, spanHz: source.rateHz});
}
assert.deepEqual(clampView(0, 30000, source), {centerHz:13945000,spanHz:30000});
assert.equal(frequencyAt(view, 1), 14169999);
assert.equal(frequencyAt(view, .6), 14074000);
assert.deepEqual(adjustEdge({mode:"AM", lowHz:-5000, highHz:5000}, "low", -17000), {mode:"AM", lowHz:-8000, highHz:8000});
assert.deepEqual(adjustEdge({mode:"AM", lowHz:-5000, highHz:5000}, "low", 6000), {mode:"AM", lowHz:-2000, highHz:2000});
assert.deepEqual(adjustEdge({mode:"USB", lowHz:300, highHz:2700}, "low", 3000), {mode:"USB", lowHz:2400, highHz:2700});
assert.deepEqual(adjustEdge({mode:"LSB", lowHz:-2700, highHz:-300}, "high", -2900), {mode:"LSB", lowHz:-2700, highHz:-2400});

const mapped = rfViewport({viewLowHz: 5.4, viewHighHz: 9.4, firstBinHz: 5, binHz: 1});
assert.equal(levelForPixel([4, 5, 6, 7, 8], mapped, 0, 4), 5);
assert.equal(levelForPixel([4, 5, 6, 7, 8], mapped, 3, 4), 8);

function listener(t, centerHz = 50000) {
  const nodes = {}, handlers = {}, requests = [];
  const el = id => nodes[id] ??= {id, options: [], style: {}, dataset: {}, focus() {}, blur() {},
    setAttribute() {}, querySelectorAll: () => []};
  const plot = {addEventListener(type, fn) { handlers[type] = fn; },
    getBoundingClientRect: () => ({left: 0, width: 1000}), hasPointerCapture: () => false};
  const previous = globalThis.document;
  globalThis.document = {getElementById: el, querySelector: () => plot, addEventListener() {}};
  t.after(() => {
    if (previous === undefined) delete globalThis.document;
    else globalThis.document = previous;
  });
  const select = el("listen-mode");
  select.options = ["AM", "NFM", "WFM", "USB", "LSB", "CW"].map(value => ({value}));
  const frame = {receiverId: "default", sessionId: 7, rfEpoch: 0, viewRevision: 3, centerHz, rateHz: 240000};
  const listen = {...frame, tuningCapability: "fixed", revision: 0, enabled: true, vfoId: "listen",
    plan: {mode: "LSB", dialHz: centerHz, lowHz: -2700, highHz: -300}};
  const state = {phase: "running", sessionId: frame.sessionId, listen};
  const controls = new ListenControls({frame}, (command, {request}) => {
    requests.push({command, ...request});
    listen.enabled = request.enabled;
    listen.plan = request.plan;
    listen.revision++;
    return state;
  }, () => state, () => {});
  controls.update(state);
  const pointer = (start, end = start, id = "waterfall") => {
    const event = {pointerId: 1, button: 0, target: el(id), clientX: start, preventDefault() {}};
    handlers.pointerdown(event);
    if (end !== start) handlers.pointermove({...event, clientX: end});
    handlers.pointerup({...event, clientX: end});
    return settledCommands();
  };
  async function change(id, value) {
    controls.update(state);
    const target = el(id);
    if (target === select) assert.equal(select.options.find(o => o.value === value).disabled, false);
    target.value = value;
    target.onchange({target});
    await settledCommands();
    assert.equal(requests.length, 1);
    const {command, ...request} = requests.pop();
    assert.equal(command, "set_listen");
    return request;
  }
  return {el, requests, pointer, listen, select, change, controls};
}

const settledCommands = () => new Promise(resolve => setImmediate(resolve));

test("a finished replay keeps only the final audio failure visible", t => {
  const {el, controls, listen} = listener(t);
  const state = controls.getState();
  const status = el("listen-status");
  listen.phase = "listening";
  controls.update(state);
  assert.equal(status.textContent, "Listening");
  Object.assign(listen, {phase: "audioUnavailable", error: "Audio output unavailable", audioStats: {deviceError: true}});
  controls.update(state);
  assert.equal(status.textContent, "Audio output unavailable · Turn Listen off and on to retry");
  controls.showError("old command error");
  assert.equal(status.textContent, "old command error");
  state.phase = "finished";
  listen.enabled = false;
  controls.update(state);
  assert.equal(status.textContent, "Audio output unavailable");
  assert.equal(status.title, status.textContent);
  assert.equal(el("listen-toggle").disabled, true);
  Object.assign(listen, {audioStats: null, error: "The audio device did not confirm shutdown."});
  controls.update(state);
  assert.equal(status.textContent, listen.error);
  assert.equal(status.title, listen.error);
  state.listen = null;
  controls.update(state);
  assert.equal(status.textContent, "");
  assert.equal(status.title, "");
  state.listen = listen;
  for (const phase of ["idle", "stopping", "failed", "finished"]) {
    state.phase = phase;
    if (phase === "finished") listen.phase = "disabled";
    controls.update(state);
    assert.equal(status.textContent, "");
    assert.equal(status.title, "");
  }
});

test("fixed Listen clicks and steps respect the dial and guarded RF floor", async t => {
  const {el, requests, pointer} = listener(t);
  const frequency = el("listen-frequency");
  assert.equal(frequency.title, "0.002801–0.158200 MHz");
  for (const x of [300, 250]) {
    await pointer(x);
    assert.equal(requests.at(-1).command, "set_listen");
    assert.equal(requests.at(-1).baseViewRevision, 3);
    assert.equal(requests.at(-1).plan.dialHz, 2801);
    assert.equal(frequency.value, "0.002801");
    assert.equal(el("listen-down").disabled, true);
  }
  assert.equal(requests.length, 2);
  el("listen-up").onclick();
  await settledCommands();
  assert.equal(requests.at(-1).plan.dialHz, 2901);
  assert.equal(el("listen-down").disabled, false);
  el("listen-mode").onchange({target: {value: "USB"}});
  await settledCommands();
  assert.equal(frequency.title, "0.000001–0.155200 MHz");
  await pointer(250);
  assert.equal(requests.at(-1).plan.dialHz, 1);
  el("listen-mode").onchange({target: {value: "CW"}});
  await settledCommands();
  assert.equal(requests.at(-1).plan.dialHz, 351);
  assert.equal(frequency.title, "0.000351–0.157650 MHz");
  frequency.value = "0.000400";
  frequency.onkeydown({key: "Enter", currentTarget: frequency, preventDefault() {}});
  await settledCommands();
  await pointer(294, 314, "listen-high-handle");
  const {dialHz, lowHz, highHz} = requests.at(-1).plan;
  assert.deepEqual([dialHz, lowHz, highHz], [400, -299, 299]);
});

test("a fixed capture with no room above zero keeps the previous mode", t => {
  const {el, requests} = listener(t);
  el("listen-mode").onchange({target: {value: "WFM"}});
  assert.equal(requests.length, 0);
  assert.equal(el("listen-mode").value, "LSB");
  assert.equal(el("listen-status").textContent, "Fixed source: frequency outside usable RF span");
});

test("dragging fixed filter edges uses the remaining RF without moving the dial", async t => {
  const {el, requests, pointer} = listener(t);
  await pointer(304);
  await pointer(293, 280, "listen-low-handle");
  const plan = requests.at(-1).plan;
  assert.equal(plan.dialHz, 2960);
  assert.equal(plan.lowHz, -2859);
  assert.equal(el("listen-frequency").title, "0.002960–0.158200 MHz");
  assert.ok(requests.every(({plan}) => plan.dialHz + plan.lowHz - 100 >= 1));
});

test("ordinary fixed receivers clamp to the capture, tunable receivers can move beyond it", async t => {
  const {el, requests, pointer, listen} = listener(t, 14050000);
  for (const capability of ["fixed", "verified", "requestedOnly"]) {
    listen.tuningCapability = capability;
    await pointer(0);
    const fixed = capability === "fixed";
    assert.equal(el("listen-frequency").title, fixed ? "13.944800–14.158200 MHz" : "");
    assert.equal(requests.at(-1).plan.dialHz, fixed ? 13944800 : 13930000);
    await pointer(1000);
    assert.equal(requests.at(-1).plan.dialHz, fixed ? 14158200 : 14169999);
  }
});

function listenForm(t) {
  const form = listener(t, source.centerHz);
  Object.assign(form.listen, {enabled: false, plan: {mode: "USB", dialHz: source.centerHz + 1000,
    lowHz: 300, highHz: 2700, agc: true, volume: .3, bfoHz: 700, squelchDb: null, deemphasisUs: 75}});
  return form;
}

for (const [mode, agc, cases] of [
  ["AM", true, [[12000, 4600, 0], [12050, 4622, 0], [12850, 4982, 0], [12900, 5000, 5], [240000, 5000, 1000]]],
  ["NFM", false, [[15000, 5550, 0], [15050, 5572, 0], [16550, 6247, 0], [16600, 6250, 20], [240000, 6250, 1000]]]
]) {
  test(mode + " defaults fit the reported IQ rate including both transition bands", async t => {
    const {listen, change} = listenForm(t);
    const plan = {...listen.plan, agc: !agc};
    const radios = [["fixed", false], ["fixed", true], ["requestedOnly", false], ["verified", true]];
    for (const [rateHz, highHz, fixedOffset] of cases) {
      for (const [tuningCapability, enabled] of radios) {
        Object.assign(listen, {rateHz, tuningCapability, enabled, plan});
        const request = await change("listen-mode", mode);
        const dialHz = tuningCapability === "fixed" ? source.centerHz + fixedOffset : plan.dialHz;
        assert.equal(request.enabled, enabled);
        assert.deepEqual(request.plan, {...plan, mode, dialHz, lowHz: -highHz, highHz, agc},
          `${rateHz} Hz, ${tuningCapability}, enabled=${enabled}`);
      }
    }
  });
}

test("Listen keeps mode restrictions, sideband edges and manual filter changes", async t => {
  const {listen, select, change} = listenForm(t);
  listen.rateHz = 12000;
  Object.assign(listen.plan, {mode: "AM", lowHz: -3200, highHz: 3200});
  const limited = await change("listen-low", "-6000");
  assert.deepEqual([limited.plan.lowHz, limited.plan.highHz], [-3600, 3600]);
  await change("listen-high", "3500");
  const {plan} = await change("listen-squelch", "-80");
  assert.deepEqual([plan.lowHz, plan.highHz, plan.squelchDb], [-3500, 3500, -80]);
  for (const [mode, lowHz, highHz] of [["LSB", -2700, -300], ["USB", 300, 2700], ["CW", -250, 250]]) {
    const {plan} = await change("listen-mode", mode);
    assert.deepEqual([plan.lowHz, plan.highHz], [lowHz, highHz]);
  }
  assert.deepEqual(select.options.filter(o => o.disabled).map(o => o.value), ["NFM", "WFM"]);
  listen.rateHz = 240000;
  const wide = await change("listen-mode", "WFM");
  assert.deepEqual([wide.plan.lowHz, wide.plan.highHz], [-90000, 90000]);
});

test("a narrower WFM passband remains selectable near zero RF", async t => {
  const {change, listen, el} = listener(t, 100000);
  listen.enabled = false;
  const {plan} = await change("listen-mode", "WFM");
  assert.equal(plan.mode, "WFM");
  assert.equal(plan.dialHz + plan.lowHz - 17000, 1);
  assert.ok(plan.dialHz + plan.highHz + 17000 <= 208000);
  await change("listen-low", "-80000");
  el("listen-toggle").onclick();
  await settledCommands();
  assert.equal(listen.enabled, true);
  assert.equal(listen.plan.lowHz, -80000);
});

test("invalid tunable edits cannot carry an unusable plan into Listen Off", async t => {
  const {el, listen, requests, controls} = listener(t);
  for (const tuningCapability of ["verified", "requestedOnly"]) {
    for (const edit of ["edge", "dial"]) {
      Object.assign(listen, {enabled: true, tuningCapability});
      listen.plan.dialHz = 3000;
      listen.plan.lowHz = -2700;
      requests.length = 0;
      controls.invoke = async (command, {request}) => {
        requests.push(request);
        await Promise.resolve();
        if (request.plan.dialHz + request.plan.lowHz <= 100) throw new Error("VFO passband outside usable RF span");
        Object.assign(listen, {enabled: request.enabled, plan: request.plan, revision: listen.revision + 1});
      };
      if (edit === "edge") el("listen-low").onchange({target: {value: "-3000"}});
      else {
        const input = el("listen-frequency");
        input.value = "0.0028";
        input.onkeydown({key: "Enter", currentTarget: input, preventDefault() {}});
      }
      el("listen-toggle").onclick();
      await settledCommands();
      assert.equal(listen.enabled, false);
      assert.equal(requests.at(-1).enabled, false);
      assert.ok(requests.every(({plan}) => plan.dialHz + plan.lowHz > 100));
    }
  }
});

test("narrow receivers constrain manual edges before a following Listen Off", async t => {
  const {el, listen, requests} = listener(t, 14050000);
  for (const tuningCapability of ["fixed", "verified", "requestedOnly"]) {
    Object.assign(listen, {rateHz: 12000, enabled: true, tuningCapability});
    Object.assign(listen.plan, {mode: "AM", lowHz: -3500, highHz: 3500});
    requests.length = 0;
    el("listen-high").onchange({target: {value: "7500"}});
    el("listen-toggle").onclick();
    await settledCommands();
    assert.equal(requests.length, 2);
    assert.equal(listen.enabled, false);
    assert.deepEqual(requests.map(({plan}) => plan.highHz), [4600, 4600]);
    assert.equal(listen.plan.dialHz, 14050000);
  }
});

let release, done;
let sent = [];
const cmd = new LatestCommand(async x => {
  sent.push(x);
  if (x === 1) await new Promise(r => {release = r;});
}, () => done?.());
const settled = new Promise(r => done = r);
cmd.submit(1);
cmd.submit(2);
cmd.submit(3);
assert.deepEqual(sent, [1]);
release();
await settled;
assert.deepEqual(sent, [1,3]);

// A drag spans multiple backend view acknowledgements. Accepted views can
// clear the displayed frame before the next pointermove or pointerup.
const gesture = Object.create(ListenControls.prototype);
const radio = {receiverId:"default", sessionId:9, rfEpoch:2};
const sourceFrame = {centerHz:14050000, rateHz:240000, receiverId:"default", sessionId:9, rfEpoch:2};
let phase = {phase:"running", retuning:false, listen:radio};
gesture.getState = () => phase;
gesture.scope = {frame:null};
gesture.plot = {getBoundingClientRect:()=>({width:1000}),hasPointerCapture:()=>false};
gesture.overlay = ()=>{};
gesture.drag = {id:7, kind:"pan", clientX:500, rfEpoch:2, view:{low:14035000,high:14065000,span:30000},
  source:sourceFrame,lastSent:-1000,moved:false};
const views = [];
gesture.viewCommands = {submit:change=>views.push(change)};
gesture.move({pointerId:7,clientX:550});
assert.equal(views.at(-1).centerHz,14048500);
assert.equal(gesture.drag.moved,true);
gesture.move({pointerId:7,clientX:600});
gesture.up({pointerId:7,clientX:620});
assert.equal(views.at(-1).centerHz,14046400);
assert.equal(views.at(-1).rfEpoch,2);
assert.equal(gesture.drag,null);
const n = views.length;
gesture.setView({centerHz:14000000,spanHz:30000},{...sourceFrame,rfEpoch:1});
assert.equal(views.length,n);
phase = {...phase, retuning:true};
assert.equal(gesture.live,false);
gesture.setView({centerHz:14000000,spanHz:30000},sourceFrame);
assert.equal(views.length,n);
