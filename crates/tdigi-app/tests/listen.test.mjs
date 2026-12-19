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

test("a finished replay keeps only the final audio failure visible", t => {
  const nodes = {};
  const previous = globalThis.document;
  const element = id => nodes[id] ??= {options: [], setAttribute() {}, querySelectorAll: () => []};
  globalThis.document = {getElementById: element};
  t.after(() => { globalThis.document = previous; });
  const controls = Object.create(ListenControls.prototype);
  const listen = {...radio, enabled: true, plan: {mode: "USB", dialHz: 14074000}, phase: "listening"};
  const state = {sessionId: radio.sessionId, phase: "running", listen};
  controls.getState = () => state;
  controls.listenCommands = controls.viewCommands = {clear() {}};
  controls.overlay = () => {};
  controls.update(state);
  const status = element("listen-status");
  assert.equal(status.textContent, "Listening");
  Object.assign(listen, {phase: "audioUnavailable", error: "Audio output unavailable", audioStats: {deviceError:true}});
  controls.update(state);
  assert.match(status.textContent, /Turn Listen off and on/);
  controls.commandError = "old command error";
  state.phase = "finished";
  listen.enabled = false;
  controls.update(state);
  assert.equal(status.textContent, "Audio output unavailable");
  assert.equal(status.title, status.textContent);
  Object.assign(listen, {audioStats: null, error: "speaker disconnected"});
  controls.update(state);
  assert.equal(status.textContent, listen.error);
  assert.equal(status.title, listen.error);
  assert.equal(element("listen-toggle").disabled, true);
  for (const phase of ["idle", "stopping", "failed", "finished"]) {
    state.phase = phase;
    if (phase === "finished") listen.phase = "disabled";
    controls.update(state);
    assert.equal(status.textContent, "");
    assert.equal(status.title, "");
  }
});
