import assert from "node:assert/strict";
import {parseMhz, zoomViewport, clampView, frequencyAt, adjustEdge, LatestCommand} from "../ui/listen.js";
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
