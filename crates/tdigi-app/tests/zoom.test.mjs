import assert from "node:assert/strict";
import {zoomViewport, zoomByPixels, wheelPixels, wheelIntent, panByPixels, clampView, ListenControls} from "../ui/listen.js";
import {rfViewport, Scope} from "../ui/spectrum.js";

const source = {centerHz: 14050000, rateHz: 240000};
const view = rfViewport(source);
const near = (a, b, eps = 1e-6) => assert.ok(Math.abs(a - b) <= eps, `${a} != ${b}`);
const anchorHz = (v, f) => v.low + f * v.span;

// deltaMode normalisation: one mouse detent is 100 px, 3 lines or 1 page.
assert.equal(wheelPixels(-100, 0), -100);
assert.equal(wheelPixels(-3, 1), -100);
assert.equal(wheelPixels(-1, 2), -100);
assert.equal(wheelPixels(NaN, 0), 0);
for (const mode of [0, 1, 2]) {
  const zoom = zoomViewport(view, source, .6, -[100, 3, 1][mode], mode);
  near(zoom.spanHz, 120000);
  near(zoom.centerHz, 14062000);
}

// Continuous exponential zoom: many small trackpad deltas equal one detent,
// and zoom in then out by the same amount returns to the start.
let v = {low: view.low, span: view.span};
for (let i = 0; i < 20; i++) {
  const z = zoomByPixels(v, source, .37, -5);
  v = {low: z.centerHz - z.spanHz / 2, span: z.spanHz};
}
near(v.span, 120000, 1e-6);
const there = zoomByPixels(view, source, .37, -43.5);
const back = zoomByPixels({low: there.centerHz - there.spanHz / 2, span: there.spanHz}, source, .37, 43.5);
near(back.spanHz, view.span);
near(back.centerHz, source.centerHz);

// Cursor anchor invariance: the frequency under the pointer stays put while zooming,
// including across a stream of small deltas, until an edge clamp binds.
for (const fraction of [0.1, 0.37, 0.5, 0.83]) {
  let cur = {low: view.low, span: view.span};
  const fixed = anchorHz(cur, fraction);
  for (const px of [-4, -7, -2.5, -12, -30]) {
    const z = zoomByPixels(cur, source, fraction, px);
    cur = {low: z.centerHz - z.spanHz / 2, span: z.spanHz};
    const lowEdge = source.centerHz - source.rateHz / 2, highEdge = source.centerHz + source.rateHz / 2;
    if (cur.low > lowEdge + 1e-6 && cur.low + cur.span < highEdge - 1e-6) near(anchorHz(cur, fraction), fixed, 1e-6);
  }
}

// Clamping: span never below 1 kHz or above the source rate; view stays inside the IQ band.
near(zoomByPixels(view, source, .5, -100000).spanHz, 1000);
near(zoomByPixels({low: 14000000, span: 100000}, source, .5, 100000).spanHz, 240000);
const narrow = {centerHz: 100000, rateHz: 500};
near(zoomByPixels(rfViewport(narrow), narrow, .5, -100).spanHz, 500);
const edge = zoomByPixels(view, source, 0.0, -200);
assert.ok(edge.centerHz - edge.spanHz / 2 >= source.centerHz - source.rateHz / 2 - 1e-6);
assert.deepEqual(clampView(0, 30000, source), {centerHz: 13945000, spanHz: 30000});

// Wheel routing: pinch (ctrl+wheel) zooms, horizontal swipes and Shift+wheel pan, vertical zooms.
assert.equal(wheelIntent({deltaY: -10, deltaX: 0, ctrlKey: true}).kind, "zoom");
assert.ok(wheelIntent({deltaY: -10, deltaX: 0, ctrlKey: true}).pixels < -10, "pinch gain");
assert.equal(wheelIntent({deltaY: -10, deltaX: 1}).kind, "zoom");
assert.equal(wheelIntent({deltaY: -10, deltaX: 1}).pixels, -10);
assert.equal(wheelIntent({deltaY: 2, deltaX: 30}).kind, "pan");
assert.equal(wheelIntent({deltaY: 2, deltaX: 30}).pixels, 30);
assert.equal(wheelIntent({deltaY: -20, deltaX: 0, shiftKey: true}).kind, "pan");
assert.equal(wheelIntent({deltaY: -3, deltaX: 0, deltaMode: 1}).pixels, -100);
assert.equal(wheelIntent({deltaY: -5000, deltaX: 0}).pixels, -300, "extreme deltas clamp");
// Diagonal jitter: a vertical scroll with small horizontal noise still zooms.
assert.equal(wheelIntent({deltaY: -12, deltaX: 3}).kind, "zoom");

// Pan keeps the span and clamps to the band.
const panned = panByPixels({low: 14000000, span: 100000}, source, 100, 1000);
near(panned.spanHz, 100000);
near(panned.centerHz, 14060000);
near(panByPixels({low: 14000000, span: 100000}, source, 1e6, 1000).centerHz, 14120000);

const tick = {closest: () => true, matches: selector => selector === "#axis > span"};
const plotHit = {closest: () => true, matches: () => false};
const control = {closest: () => false};
globalThis.document = {
  elementFromPoint(x, y) {
    if (x > 900 || y > 280) return control; // Drawer over the plot, or audio controls below it.
    if (y > 250 && x === 400) return tick;
    return plotHit;
  }
};

// Native pinch (Linux WebKitGTK) anchors at the gesture start view and pointer frequency.
{
  const calls = [];
  const fake = Object.create(ListenControls.prototype);
  const plot = {getBoundingClientRect: () => ({left: 100, width: 1000, top: 50, height: 200})};
  Object.defineProperty(fake, "live", {value: true});
  Object.assign(fake, {
    plot, viewTarget: null,
    scope: {frame: {...source, viewLowHz: 14000000, viewHighHz: 14100000}, preview: null, sourceGeometry() { return this.frame; }},
    getState: () => ({scopeView: {centerHz: 14050000, spanHz: 100000}}),
    setView(view) { calls.push(view); },
  });
  fake.nativePinch(0, 1, 400, 100); // fraction .3 -> 14.030 MHz
  fake.nativePinch(1, 2, 460, 115); // drift during the gesture cannot change the anchor
  near(calls.at(-1).spanHz, 50000);
  near(anchorHz({low: calls.at(-1).centerHz - calls.at(-1).spanHz / 2, span: calls.at(-1).spanHz}, .3), 14030000);
  fake.nativePinch(1, 0.5, 400, 100); // relative to gesture start, not cumulative
  near(calls.at(-1).spanHz, 200000);
  fake.nativePinch(2, 0.5, 400, 100);
  const count = calls.length;
  fake.nativePinch(1, 3, 400, 100);
  assert.equal(calls.length, count, "updates after end are ignored");
  fake.nativePinch(0, 1, 400, 600); // outside the plot: page must not zoom, waterfall unchanged
  fake.nativePinch(1, 2, 400, 600);
  fake.nativePinch(0, 1, 950, 100);
  fake.nativePinch(1, 2, 950, 100);
  assert.equal(calls.length, count, "a drawer over the plot blocks native pinch");
  fake.nativePinch(0, 1, 400, 260);
  fake.nativePinch(1, 2, 400, 260);
  near(calls.at(-1).centerHz, 14040000);
  assert.equal(calls.length, count + 1, "pinching a frequency number zooms");
}

// Wheel events during a viewport change (frame cleared) still zoom using kept geometry.
{
  const calls = [];
  const fake = Object.create(ListenControls.prototype);
  Object.defineProperty(fake, "live", {value: true});
  Object.assign(fake, {
    plot: {getBoundingClientRect: () => ({left: 0, width: 1000})},
    viewTarget: null,
    scope: {frame: null, geometry: {...source}, preview: null, sourceGeometry() { return this.frame ?? this.geometry; }},
    getState: () => ({scopeView: {centerHz: 14050000, spanHz: 240000}}),
    setView(view) { calls.push(view); },
  });
  let prevented = false;
  fake.wheel({clientX: 500, clientY: 100, deltaY: -100, deltaX: 0, deltaMode: 0, preventDefault() { prevented = true; }});
  assert.ok(prevented);
  assert.equal(calls.length, 1);
  near(calls[0].spanHz, 120000);
  const steps = [];
  fake.step = direction => steps.push(direction);
  const wheel = {target: plotHit, clientX: 400, clientY: 260, deltaY: -100, preventDefault() {}};
  fake.wheel(wheel);
  fake.wheel({...wheel, deltaY: 100});
  assert.deepEqual(steps, [1, -1]);
  assert.equal(calls.length, 1);
  fake.wheel({...wheel, ctrlKey: true});
  fake.wheel({...wheel, target: tick, clientX: 450});
  near(calls.at(-1).centerHz, 14044000);
  fake.wheel({...wheel, target: tick, clientY: 320});
  assert.equal(calls.length, 3, "pinching a label and scrolling between labels both zoom");
  assert.equal(steps.length, 2);
}

// History reprojection places old frequencies at their new pixel positions.
{
  const draws = [];
  const ctx = {clearRect() {}, drawImage(...args) { draws.push(args.slice(1)); }, set imageSmoothingEnabled(v) {}};
  globalThis.document = {createElement: () => ({getContext: () => ({drawImage() {}})})};
  const scope = Object.create(Scope.prototype);
  Object.assign(scope, {canvas: {width: 1000, height: 100}, context: ctx, rows: 50});
  // Zoom in 2x around 1/4 of the old span: old [0, 1000] -> [125, 625].
  scope.reproject({low: 0, span: 1000}, {low: 125, span: 500});
  const [dx, dy, dw, dh] = draws[0];
  near(dx, (0 - 125) / 500 * 1000);
  near(dw, 1000 / 500 * 1000);
  assert.equal(dy, 0); assert.equal(dh, 100);
  // Frequency 125 Hz was at old pixel 125; now at pixel 0.
  near(dx + 125 / 1000 * dw, 0);
  // Frequency 625 Hz was at old pixel 625; now at pixel 1000.
  near(dx + 625 / 1000 * dw, 1000);
  draws.length = 0;
  scope.reproject({low: 0, span: 1000}, {low: 0, span: 1000});
  assert.equal(draws.length, 0, "no-op when unchanged");
}
console.log("zoom tests ok");
