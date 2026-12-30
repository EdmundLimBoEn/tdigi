import assert from "node:assert/strict";
import test from "node:test";
import { StationPreferences, highlightLabels } from "../ui/preferences.js";

function loadPreferences(t, hiddenModes) {
  const controls = {};
  const el = id => controls[id] ??= {
    type: id.startsWith("mode-visible-") ? "checkbox" : "text",
    value: "", options: [], append() {}, replaceChildren() {}, querySelectorAll: () => [],
    closest: () => ({ id: "panel-panes" }), focus() {},
  };
  globalThis.document = { getElementById: el, createElement: () => ({}) };
  globalThis.Option = class { constructor(label, value) { this.value = value; } };
  t.after(() => {
    delete globalThis.document;
    delete globalThis.Option;
  });
  const form = new StationPreferences();
  form.load({ revision: 1, settings: {
    station: { call: "", grid: "", iaru_region: 2, antenna: "" },
    decode: { depth: "normal", hidden_modes: hiddenModes }, audio: {},
    highlights: Object.fromEntries(Object.keys(highlightLabels).map(name => [name, {}])),
    reporting: { psk_reporter: { enabled: false } },
  } });
  return { form, el };
}

for (const hidden of [["JS8Fast", "JS8Turbo", "JS8Slow", "OLIVIA16"], ["CW", "FT4"]]) {
  test(`a live antenna edit preserves [${hidden.join(", ")}] in order`, t => {
    const { form, el } = loadPreferences(t, hidden);
    form.updateControls(true, false);
    el("station-antenna").value = "Dipole";
    const next = form.candidate();
    assert.equal(next.station.antenna, "Dipole");
    assert.deepEqual(next.decode.hidden_modes, hidden);
  });
}

test("hiding and showing JS8Call and Olivia retains individual variant exclusions", t => {
  const original = ["CW", "JS8Fast", "OLIVIA16", "FT4"];
  const { form, el } = loadPreferences(t, original);
  const js8 = el("mode-visible-2"), olivia = el("mode-visible-3");
  assert.equal(js8.checked, true);
  assert.equal(olivia.checked, true);
  js8.checked = olivia.checked = false;
  const next = form.candidate();
  assert.deepEqual(next.decode.hidden_modes, [...original, "JS8Call", "OLIVIA"]);
  assert.deepEqual(form.draft.decode.hidden_modes, original);

  form.load({ revision: 2, settings: next });
  assert.equal(js8.checked, false);
  assert.equal(olivia.checked, false);
  js8.checked = true;
  assert.deepEqual(form.candidate().decode.hidden_modes, [...original, "OLIVIA"]);
  olivia.checked = true;
  assert.deepEqual(form.candidate().decode.hidden_modes, original);
});

test("seven exclusions can leave JS8Call visible, but hiding the last family is invalid", t => {
  const hidden = ["FT8", "FT4", "JS8Fast", "OLIVIA", "RTTY", "CW", "PSK31"];
  const { form, el } = loadPreferences(t, hidden);
  el("station-antenna").value = "Loop";
  assert.deepEqual(form.candidate().decode.hidden_modes, hidden);
  el("mode-visible-2").checked = false;
  assert.throws(() => form.candidate(), /Keep at least one decoder mode visible/);
  assert.equal(form.activeTab, "panes");
});

test("receive locks pane changes and explains how to unlock them", t => {
  const { form, el } = loadPreferences(t, ["FT4"]);
  form.updateControls(true, false);
  assert.equal(el("panes-locked").hidden, false);
  assert.equal(el("mode-visible-0").disabled, true);
  assert.equal(el("mode-visible-1").disabled, true);
  form.updateControls(false, false);
  assert.equal(el("panes-locked").hidden, true);
  assert.equal(el("mode-visible-1").disabled, false);
  assert.equal(el("mode-visible-1").checked, false);
});
