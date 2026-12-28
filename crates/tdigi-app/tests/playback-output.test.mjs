import assert from "node:assert/strict";
import test from "node:test";
import { StationPreferences, highlightLabels } from "../ui/preferences.js";

test("Reload keeps an edited playback output when the device scan returns only Default", async t => {
  const output = {
    options: [],
    replaceChildren(...options) { this.options = options; this.value = options[0]?.value; },
    append(option) { this.options.push(option); },
    get value() { return this.selected; },
    set value(id) { this.selected = this.options.find(option => option.value === id)?.value ?? ""; },
  };
  const controls = { "audio-output": output };
  const el = id => controls[id] ??= {
    value: "", append() {}, replaceChildren() {}, querySelectorAll: () => [],
  };
  globalThis.document = { getElementById: el, createElement: () => ({}) };
  globalThis.Option = class { constructor(label, value) { this.label = label; this.value = value; } };
  t.after(() => {
    delete globalThis.document;
    delete globalThis.Option;
  });

  const system = { id: "default", label: "Default" };
  const usb = { id: "usb", label: "USB speaker" };
  const settings = {
    station: { call: "", grid: "", iaru_region: 2, antenna: "" },
    decode: { depth: "normal" }, audio: { listen_output: system.id },
    highlights: Object.fromEntries(Object.keys(highlightLabels).map(name => [name, {}])),
    reporting: { psk_reporter: { enabled: false } },
  };
  const form = new StationPreferences(async command => {
    assert.equal(command, "reload_settings");
    return { revision: 2, settings, audioDevices: [system] };
  }, action => action(), () => {});
  form.load({ revision: 1, settings, audioDevices: [system, usb] });
  output.value = usb.id;
  await el("settings-reload").onclick();
  assert.equal(form.candidate().audio.listen_output, usb.id);
  assert.equal(el("audio-device-status").textContent, "Audio unavailable");
  assert.equal(form.draft.audio.listen_output, system.id);

  form.rebase({ revision: 3, settings, audioDevices: [system, usb] });
  assert.equal(output.value, usb.id);
  assert.deepEqual(output.options.map(option => option.label), [system.label, usb.label]);
  assert.equal(el("audio-device-status").textContent, "");
});
