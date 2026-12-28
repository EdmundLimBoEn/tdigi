import assert from "node:assert/strict";
import test from "node:test";
import { StationPreferences, highlightLabels } from "../ui/preferences.js";

const ft8 = { region: 2, meters: 20, mode: "FT8", dial_hz: 14_074_000, enabled: true };
const ft4 = { ...ft8, mode: "FT4", dial_hz: 14_080_000 };
const js8 = { ...ft8, mode: "JS8Fast", dial_hz: 14_078_000, enabled: false };
const cw = { ...ft8, mode: "CW", dial_hz: 14_059_300 };

function editor(t, imports = [js8], defaults = [ft8, ft4]) {
  const controls = new Map();
  const node = () => ({
    value: "", dataset: {}, options: [], children: [],
    append(...children) { this.children.push(...children); },
    replaceChildren(...children) { this.children = children; },
    setAttribute() {}, querySelectorAll: () => [],
    querySelector(selector) {
      const row = this.children.find(child => selector.includes(`[data-mode="${child.dataset.mode}"]`));
      return row.children.flatMap(label => label.children).find(child => child.type === "text");
    },
    focus() { document.activeElement = this; },
  });
  const el = id => {
    if (!controls.has(id)) controls.set(id, node());
    return controls.get(id);
  };
  globalThis.document = { getElementById: el, createElement: node };
  globalThis.Option = class { constructor(label, value) { this.value = value; } };
  t.after(() => { delete globalThis.document; delete globalThis.Option; });
  const form = new StationPreferences();
  const load = () => form.load({
    settings: {
      station: { iaru_region: 2 }, decode: {}, audio: {}, working_frequencies: imports,
      highlights: Object.fromEntries(Object.keys(highlightLabels).map(name => [name, {}])),
      reporting: { psk_reporter: { enabled: false } },
    },
    defaultWorkingFrequencies: defaults,
  });
  return { form, load, el, add: el("frequency-add") };
}

test("an imported JS8Fast row leaves room for CW alongside seeded FT8 and FT4", t => {
  const { form, load, add } = editor(t);
  load();
  assert.deepEqual(form.rows().map(row => row.mode), ["FT4", "FT8", "JS8Fast"]);
  assert.equal(add.disabled, false);
  add.onclick();
  assert.equal(add.disabled, true);
  const input = document.activeElement;
  input.value = "14.059300";
  input.oninput();
  form.updateControls(false, false);
  assert.equal(add.disabled, true);
  form.addRow();
  assert.deepEqual(form.candidate().working_frequencies, [js8, cw]);
});

test("Add stays blocked until loaded and idle, including across renders", t => {
  const { form, load, add } = editor(t);
  form.updateControls(false, false);
  assert.equal(add.disabled, true);
  form.addRow();
  load();
  for (const [receiving, busy] of [[true, false], [false, true]]) {
    form.updateControls(receiving, busy);
    assert.equal(add.disabled, true);
    form.renderRows();
    assert.equal(add.disabled, true);
    form.addRow();
    assert.deepEqual(form.candidate().working_frequencies, [js8]);
    form.updateControls(false, false);
    assert.equal(add.disabled, false);
  }
});

test("Add counts disabled CW as present but permits missing FT4 on 160 m", t => {
  const disabledCW = { ...cw, region: 3, enabled: false };
  const fast160 = { ...js8, region: 3, meters: 160, dial_hz: 1_842_000, enabled: true };
  const imports = [js8, disabledCW, fast160];
  const { form, load, el, add } = editor(t, imports, [
    ft8, ft4, ...[ft8, ft4, cw].map(row => ({ ...row, region: 3 })),
    { ...ft8, region: 3, meters: 160, dial_hz: 1_840_000 },
    { ...cw, region: 3, meters: 160, dial_hz: 1_835_300 },
  ]);
  load();
  for (const [id, value, disabled] of [
    ["iaru-region", "3", true], ["frequency-band", "160", false],
    ["frequency-band", "20", true], ["iaru-region", "2", false],
  ]) {
    el(id).value = value;
    el(id).onchange();
    assert.equal(add.disabled, disabled);
    form.updateControls(false, false);
    assert.equal(add.disabled, disabled);
  }
  assert.deepEqual(form.candidate().working_frequencies, imports);
});
