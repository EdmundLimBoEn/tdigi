import assert from "node:assert/strict";
import test from "node:test";
import { StationPreferences, highlightLabels } from "../ui/preferences.js";

test("correcting a failed opt-out preserves the edited station and keeps consent off", async t => {
  const controls = new Map();
  const el = id => {
    if (!controls.has(id)) controls.set(id, {
      type: id === "reporting-enabled" ? "checkbox" : "text",
      value: "", options: [], replaceChildren() {}, append() {}, querySelectorAll: () => [],
      closest: () => ({id:"panel-reporting"}), focus() { this.focused = true; },
    });
    return controls.get(id);
  };
  globalThis.document = { getElementById: el, createElement: () => ({}) };
  globalThis.Option = class { constructor(label, value) { this.value = value; } };
  t.after(() => {
    delete globalThis.document;
    delete globalThis.Option;
  });
  let saved = {
    station: { call: "W1AW", grid: "FN31", iaru_region: 2, antenna: "" },
    decode: { depth: "normal" }, audio: {},
    highlights: Object.fromEntries(Object.keys(highlightLabels).map(key => [key, {}])),
    reporting: { psk_reporter: { enabled: true } },
  };
  let revision = 8;
  const snapshot = () => ({ revision, settings: structuredClone(saved) });
  const invoke = async (command, args) => {
    if (command === "get_settings") return snapshot();
    assert.equal(command, "apply_settings");
    if (args.expectedRevision !== revision) throw new Error("Stale revision");
    const { settings } = args;
    if (saved.reporting.psk_reporter.enabled && !settings.reporting.psk_reporter.enabled) {
      saved.reporting.psk_reporter.enabled = false;
      revision++;
    }
    if (settings.reporting.wsjtx_udp.host === "localhost") {
      throw { field:"wsjtx_udp", message:"Enter a numeric IP address" };
    }
    saved = settings;
    revision++;
    return snapshot();
  };
  const form = new StationPreferences(invoke, fn => fn(), () => {});
  el("drawer").open = true;
  await form.open();
  el("my-grid").value = "FN42";
  el("my-grid").oninput();
  el("station-antenna").value = "Dipole";
  el("wsjtx-host").value = "localhost";
  await assert.rejects(form.apply(), /numeric IP/);
  assert.equal(saved.station.grid, "FN31");
  assert.equal(saved.reporting.psk_reporter.enabled, false);
  assert.equal(el("wsjtx-host").focused, true);
  assert.equal(el("wsjtx-host").value, "localhost");
  assert.equal(el("reporting-enabled").checked, false);

  el("wsjtx-host").value = "127.0.0.1";
  await form.apply();
  assert.equal(saved.station.grid, "FN42");
  assert.equal(saved.station.antenna, "Dipole");
  assert.equal(saved.reporting.psk_reporter.enabled, false);

  // An older tab with consent checked must not acquire a fresh revision on retry.
  saved.reporting.psk_reporter.enabled = true;
  revision++;
  await form.open();
  saved.reporting.psk_reporter.enabled = false;
  revision++;
  el("station-antenna").value = "Wire";
  await assert.rejects(form.apply(), /Stale revision/);
  await assert.rejects(form.apply(), /Stale revision/);
  assert.equal(saved.station.antenna, "Dipole");
  assert.equal(saved.reporting.psk_reporter.enabled, false);
});

test("DE-19 playback is only a suggestion and G90 PTT requires an explicit enable", t => {
  const controls = new Map();
  const el = id => {
    if (!controls.has(id)) controls.set(id, {
      type: id === "ic705-enable" ? "checkbox" : "text", value:"", options:[],
      replaceChildren(...options) { this.options = options; }, append() {}, querySelectorAll: () => [],
      closest: () => ({id:"panel-audio"}), focus() {},
    });
    return controls.get(id);
  };
  globalThis.document = { getElementById: el, createElement: () => ({}) };
  globalThis.Option = class { constructor(label, value) { this.value = value; } };
  t.after(() => { delete globalThis.document; delete globalThis.Option; });
  const form = new StationPreferences(() => {}, fn => fn(), () => {});
  const snapshot = {
    revision: 1, audioDevices:[{id:"out",label:"Codec"}],
    settings: {
      station:{call:"W1AW", grid:"FN31", iaru_region:2, antenna:""},
      source:{settings:{native:{model:"xiegu-g90", port:"COM7"}, device:"input"}},
      transmit:{enabled:false,ptt:null,output_device:""},
      decode:{depth:"normal"}, audio:{},
      highlights:Object.fromEntries(Object.keys(highlightLabels).map(key => [key, {}])),
      reporting:{psk_reporter:{enabled:false}},
    },
  };
  form.de19 = {port:"COM7", input:"input", output:"out"};
  el("drawer").open = true;
  form.accept(snapshot, true);
  assert.equal(el("ic705-output").value, "out");
  assert.equal(form.candidate().transmit.enabled, false);
  el("ic705-enable").checked = true;
  assert.deepEqual(form.candidate().transmit.ptt, {kind:"xiegu-g90",rts:false});
  el("g90-method").value = "rts";
  assert.deepEqual(form.candidate().transmit, {enabled:true,ptt:{kind:"xiegu-g90",rts:true},output_device:"out"});
  el("tx-limit").value = "45";
  assert.equal(form.candidate().transmit.watchdog_seconds, 45);
  el("tx-limit").value = "61";
  assert.throws(() => form.candidate(), /between 15 and 60/);
  snapshot.settings.source.settings.native.port = "COM8";
  form.rebase(snapshot);
  assert.equal(el("ic705-output").value, "");
  assert.equal(form.candidate().transmit.enabled, false);
});
