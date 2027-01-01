import assert from "node:assert/strict";
import test from "node:test";
import { Scope } from "../ui/spectrum.js";

test("waterfall contrast follows the upper median across unrelated rows", () => {
  const scope = Object.create(Scope.prototype);
  let seed = 0x8524;
  const next = () => (seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0) >>> 24;
  for (const count of [2048, 1, 2, 127, 513, 4096, 4095]) {
    for (const bins of [Array(count).fill(255), Array(count).fill(0), Array.from({length: count}, next)]) {
      const original = bins.slice();
      const sorted = bins.toSorted((a, b) => a - b);
      const low = Math.max(0, sorted[Math.floor(count / 2)] - 5);
      assert.deepEqual(scope.range(bins), {low, high: Math.min(255, low + 93)});
      assert.deepEqual(bins, original);
    }
  }
});

test("resizing preserves narrow peaks and clears old pixel values", () => {
  const scope = Object.create(Scope.prototype);
  const frame = {centerHz: 14050000, rateHz: 240000, binHz: 40000, bins: [1, 255, 2, 3, 4, 200]};
  assert.deepEqual([...scope.levels(frame, 3)], [255, 3, 200]);
  assert.deepEqual([...scope.levels(frame, 12)], [1,1,255,255,2,2,3,3,4,4,200,200]);
  frame.bins.fill(0);
  assert.deepEqual([...scope.levels(frame, 12)], Array(12).fill(0));
});
