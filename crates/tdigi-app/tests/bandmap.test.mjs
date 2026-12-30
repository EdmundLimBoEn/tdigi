import assert from "node:assert/strict";
import test from "node:test";
import { configuredSlices } from "../ui/modes.js";
import { Scope } from "../ui/spectrum.js";

function renderScale(slices, view = {}, radioScope = false) {
  const node = () => ({
    children: [], dataset: {}, style: {},
    get offsetWidth() { return 12 + (this.textContent?.length ?? 0) * 6; },
    append(child) { this.children.push(child); },
    replaceChildren() { this.children = []; }
  });
  const nodes = { axis: node(), markers: node(), bandmap: { ...node(), clientWidth: 1600 }, "scope-info": {} };
  globalThis.document = { createElement: node, getElementById: id => nodes[id] };
  try {
    const requested = { centerHz: 14078000, rateHz: 96000, slices };
    Scope.prototype.renderScale.call({
      radioScope, plan: { ...requested, ...view }, slices: configuredSlices({ phase: "idle", requested })
    });
    return { labels: nodes.bandmap.children, markers: nodes.markers.children, ticks: nodes.axis.children };
  } finally { delete globalThis.document; }
}

const js8 = ["Normal", "Fast", "Turbo", "Slow"].map((profile, i) => ({
  name: `js8-${i}`, mode: "JS8Call", profile, offsetHz: 0, dialHz: 14078000, decoder: "js8call", decoderAvailable: true
}));
const olivia = ["8/500", "16/500"].map((profile, i) => ({
  name: `olivia-${i}`, mode: "Olivia", profile, offsetHz: 29000, dialHz: 14107000, decoder: "olivia", decoderAvailable: true
}));
const ft8 = { name: "ft8", mode: "FT8", offsetHz: -4000, dialHz: 14074000, decoder: "jt9", decoderAvailable: true };

test("band map distinguishes JS8 speeds at one dial without moving markers or showing off-screen slices", () => {
  const { labels, markers } = renderScale([...js8, ...olivia, ft8], { viewLowHz: 14070000, viewHighHz: 14086000 });
  assert.deepEqual(labels.map(label => label.textContent), [
    "FT8 14.074", "JS8Call Normal 14.078", "JS8Call Fast 14.078", "JS8Call Turbo 14.078", "JS8Call Slow 14.078"
  ]);
  assert.deepEqual(labels.map(label => label.dataset.slice), [ft8, ...js8].map(slice => slice.name));
  assert.equal(parseFloat(labels[0].style.left), 400 - labels[0].offsetWidth / 2);
  assert.equal(parseFloat(labels[1].style.left), 800 - labels[1].offsetWidth / 2);
  assert.deepEqual(markers.map(marker => [marker.dataset.slice, marker.dataset.mode, marker.style.left]), [
    ["ft8", "FT8", "25%"], ...js8.map(slice => [slice.name, "JS8Call", "50%"])
  ]);
});

test("right-edge profiles leave room for nearby labels without moving distant ones", () => {
  const cw = { name: "cw", mode: "CW", offsetHz: -12000, dialHz: 14066000, decoder: "cw", decoderAvailable: true };
  const { labels, markers } = renderScale([...js8, ft8, cw], { viewLowHz: 14062000, viewHighHz: 14078000 });
  assert.deepEqual(labels.map(label => label.dataset.slice), [cw, ft8, ...js8].map(slice => slice.name));
  assert.equal(parseFloat(labels[0].style.left), 400 - labels[0].offsetWidth / 2);
  assert.deepEqual(markers.map(marker => marker.style.left), ["25%", "75%", "100%", "100%", "100%", "100%"]);
  let right = 0;
  for (const label of labels) {
    const left = parseFloat(label.style.left);
    assert.ok(left >= right + 4);
    right = left + label.offsetWidth;
    assert.ok(right <= 1600, `${label.textContent} ends at ${right}px`);
  }
});

test("band map shows Olivia variants only when profiles share a mode and dial", () => {
  const { labels } = renderScale(olivia);
  assert.deepEqual(labels.map(label => label.textContent), ["Olivia 8/500 14.107", "Olivia 16/500 14.107"]);
  const separate = renderScale([olivia[0], { ...olivia[1], offsetHz: 30500, dialHz: 14108500 }]);
  assert.deepEqual(separate.labels.map(label => label.textContent), ["Olivia 14.107", "Olivia 14.1085"]);
});

test("a single profile per mode keeps the original labels even on a shared dial", () => {
  assert.equal(renderScale([js8[0]]).labels[0].textContent, "JS8Call 14.078");
  const rtty = { name: "rtty", mode: "RTTY", profile: "45.45 baud", offsetHz: 0, dialHz: 14078000,
    decoder: "rtty", decoderAvailable: true };
  const { labels } = renderScale([js8[0], rtty, { ...js8[0], name: "second" }]);
  assert.deepEqual(labels.map(label => label.textContent), ["JS8Call 14.078", "RTTY 14.078", "JS8Call 14.078"]);
});

test("radio scope axis keeps hertz after a click between kHz ticks", () => {
  const { ticks } = renderScale([], { viewLowHz: 14_037_472, viewHighHz: 14_137_472 }, true);
  assert.equal(ticks[0].textContent, "14.037472");
  assert.equal(ticks[5].textContent, "14.087472");
  assert.equal(ticks.at(-1).textContent, "14.137472");
});
