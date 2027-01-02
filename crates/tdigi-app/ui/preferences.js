import { cwChoices } from "./cw-choices.js";
import { configuredSlices } from "./modes.js";
import { desktopColors } from "./highlights.js";
const el = id => document.getElementById(id);
const value = id => el(id).value;
const set = (id, val) => { el(id).value = val ?? ""; };
const clone = val => JSON.parse(JSON.stringify(val));
const modeChoices = ["FT8", "FT4", "JS8Call", "OLIVIA", "RTTY", "CW", "PSK31"];
const columnChoices = {call:"Call", entity:"DXCC country", prefix:"DXCC prefix", distance:"Distance (km)", bearing:"Bearing (°)"};
const defaultColumns = {call:true, entity:true, prefix:false, distance:true, bearing:false};

export const highlightLabels = {
  cq: "CQ in message", own_call: "My Call in message",
  new_dxcc: "New DXCC", new_grid: "New Grid"
};

const preferenceControls = [
  "cluster-enabled", "cluster-node", "cluster-host", "cluster-backfill",
  "my-call", "my-grid", "iaru-region", "station-antenna", "decode-depth", "audio-output", "ic705-enable", "ic705-output", "g90-method", "reporting-enabled",
  "qrz-upload", "wsjtx-enabled", "wsjtx-host", "wsjtx-port", "wsjtx-client-id", "wsjtx-ttl",
  ...Object.keys(highlightLabels).flatMap(name => ["rule-", "fg-", "bg-"].map(prefix => prefix + name)),
  ...modeChoices.map((_, index) => "mode-visible-" + index),
  ...Object.keys(columnChoices).map(name => "column-" + name)
];
const controlValue = id => el(id).type === "checkbox" ? el(id).checked : value(id);
const setControl = (id, val) => {
  if (el(id).type === "checkbox") el(id).checked = val;
  else set(id, val);
};

function selectAudioOutput(output, devices = []) {
  const select = el("audio-output");
  if (![...select.options].some(option => option.value === output)) {
    select.append(new Option(output === "default" ? "System default" : output, output));
  }
  select.value = output;
  el("audio-device-status").textContent = output !== "default" && !devices.some(device => device.id === output) ? "Audio unavailable" : "";
}

const key = row => [row.region, row.meters, row.mode].join("/");
export function mhzToHz(mhz) {
  const match = mhz.trim().match(/^(\d+)(?:\.(\d{1,6}))?$/);
  if (!match) throw new Error("Enter MHz with up to six decimal places");
  const hz = Number(match[1]) * 1e6 + Number((match[2] ?? "").padEnd(6, "0"));
  if (!Number.isSafeInteger(hz) || hz <= 0) throw new Error("Invalid frequency");
  return hz;
}

function callIdentity(call) {
  return call.trim().toUpperCase();
}
function gridIdentity(grid) {
  const text = grid.trim();
  return text.slice(0,4).toUpperCase() + text.slice(4).toLowerCase();
}
function validCall(call) {
  return /^[A-Z0-9]+(?:\/[A-Z0-9]+)*$/.test(call) && call.split("/").some(part => /[A-Z].*\d|\d.*[A-Z]/.test(part));
}
function validGrid(grid) {
  return /^[A-R]{2}\d{2}(?:[A-X]{2})?$/i.test(grid);
}

export const WSJTX_DEFAULTS = Object.freeze({ enabled:false, host:"127.0.0.1", port:2237, client_id:"TDIGI", multicast_ttl:1 });

// Returns [settings, null] or [null, [controlId, message]] for the WSJT-X UDP form.
export function wsjtxCandidate({ enabled, host, port, clientId, ttl }) {
  const portNumber = Number(port), ttlNumber = Number(ttl);
  host = host.trim();
  // Qt consumes an initial byte-order mark. Keep interior and trailing U+FEFF.
  clientId = clientId.replace(/^[\p{White_Space}\uFEFF]+|(\P{White_Space})\p{White_Space}+$/gu, "$1");
  if (!host) return [null, ["wsjtx-host", "Enter a numeric IP address"]];
  if (!Number.isInteger(portNumber) || portNumber < 1 || portNumber > 65535) return [null, ["wsjtx-port", "Port must be 1 to 65535"]];
  if (!/^[^\p{Cc}\p{Cs}]{1,32}$/u.test(clientId)) return [null, ["wsjtx-client-id", "Client ID must be 1 to 32 characters"]];
  if (!Number.isInteger(ttlNumber) || ttlNumber < 1 || ttlNumber > 255) return [null, ["wsjtx-ttl", "Multicast TTL must be 1 to 255"]];
  return [{ enabled: Boolean(enabled), host, port: portNumber, client_id: clientId, multicast_ttl: ttlNumber }, null];
}

export function wsjtxErrorControl(message) {
  const text = String(message);
  return text.includes("port") ? "wsjtx-port" : text.includes("client ID") ? "wsjtx-client-id" :
    text.includes("TTL") ? "wsjtx-ttl" : "wsjtx-host";
}

export function clockStatus(snapshot, now = Date.now()) {
  const stamp = snapshot?.clockObservedUtc?.replace(/(\.\d{3})\d+Z$/, "$1Z");
  const age = now - Date.parse(stamp);
  return Number.isFinite(age) && age >= -1000 && age <= 10000 ? snapshot.clockSync : "unavailable";
}

export class StationPreferences {
  constructor(invoke, operation, onSnapshot, getState) {
    this.getState = getState;
    this.invoke = invoke;
    this.operation = operation;
    this.onSnapshot = onSnapshot;
    this.tabs = [...el("settings-tabs").querySelectorAll("[role=tab]")];
    for (const tab of this.tabs) {
      tab.onclick = () => this.tab(tab.id.slice(4));
      tab.onkeydown = event => {
        const index = this.tabs.indexOf(tab);
        const next = { ArrowRight: (index + 1) % this.tabs.length, ArrowLeft: (index + this.tabs.length - 1) % this.tabs.length,
          Home: 0, End: this.tabs.length - 1 }[event.key];
        if (next != null) {
          event.preventDefault();
          this.tabs[next].click();
          this.tabs[next].focus();
        }
      };
    }
    this.tabs.forEach(tab => { tab.tabIndex = tab.id === "tab-general" ? 0 : -1; });
    this.tab("general");
    el("preferences-form").onsubmit = event => {
      event.preventDefault();
      this.apply();
    };
    el("iaru-region").onchange = () => this.renderRows();
    el("frequency-band").onchange = () => this.renderRows();
    el("frequency-add").onclick = () => this.addRow();
    el("frequency-reset").onclick = () => this.resetRows();
    el("my-call").oninput = el("my-grid").oninput = () => this.updateConsent(true);
    el("cluster-enabled").onchange = el("cluster-node").onchange = () => this.updateConsent();
    el("reporting-enabled").onchange = () => {
      if (!el("reporting-enabled").checked && (this.snapshot?.reporter?.enabled || this.busy)) this.disable();
      this.showStatus();
    };
    el("reporting-disable").onclick = () => this.disable();
    el("settings-reload").onclick = () => this.operation(async () => {
      this.accept(await this.invoke("reload_settings"), false);
      this.rebase(this.snapshot);
    });
    for (const [rule, label] of Object.entries(highlightLabels)) {
      const node = document.createElement("div");
      node.className = "color-rule";
      node.innerHTML = '<label class="check-label"><input type="checkbox" id="rule-' + rule + '"> ' + label + '</label>' +
        '<label>Foreground<input id="fg-' + rule + '" type="color" aria-label="' + label + ' foreground"></label>' +
        '<label>Background<input id="bg-' + rule + '" type="color" aria-label="' + label + ' background"></label>';
      el("color-rules").append(node);
    }
    for (const [index, mode] of modeChoices.entries()) {
      const label = document.createElement("label");
      label.className = "check-label";
      label.innerHTML = '<input type="checkbox" id="mode-visible-' + index + '"> ' + (mode === "OLIVIA" ? "Olivia" : mode);
      el("mode-visibility").append(label);
    }
    for (const [key, labelText] of Object.entries(columnChoices)) {
      const label = document.createElement("label");
      label.className = "check-label";
      label.innerHTML = '<input type="checkbox" id="column-' + key + '"> ' + labelText;
      el("decode-columns").append(label);
    }
  }

  tab(name) {
    for (const tab of this.tabs) {
      const selected = tab.id === "tab-" + name;
      tab.setAttribute("aria-selected", String(selected));
      tab.tabIndex = selected ? 0 : -1;
      el(tab.getAttribute("aria-controls")).hidden = !selected;
    }
    el("preferences-form").hidden = name === "receiver";
    this.activeTab = name;
  }

  accept(snapshot, rebuild) {
    if (this.snapshot && snapshot.revision < this.snapshot.revision) return;
    this.snapshot = snapshot;
    this.onSnapshot(snapshot,rebuild);
    this.showStatus();
    if (rebuild && el("drawer").open) this.load(snapshot);
  }

  async refresh(rebuild = false) {
    const snapshot = await this.invoke("get_settings");
    this.accept(snapshot, rebuild);
    return snapshot;
  }

  async open() {
    await this.refresh(true);
    if (this.snapshot.error) throw new Error(this.snapshot.error);
  }

  load(snapshot) {
    this.draft = clone(snapshot.settings);
    this.revision = snapshot.revision;
    const { station, decode, audio, highlights, reporting } = this.draft;
    set("my-call", station.call);
    const cluster = this.draft.cluster;
    el("cluster-enabled").checked = !!cluster?.enabled;
    el("cluster-backfill").checked = !!cluster?.backfill;
    set("cluster-node", cluster?.custom != null ? "custom" : "sarts");
    set("cluster-host", cluster?.custom ?? "");
    set("my-grid", station.grid);
    set("iaru-region", station.iaru_region);
    set("station-antenna", station.antenna);
    set("decode-depth", decode.depth);
    const state = this.getState?.();
    if (state) {
      cwChoices(el("cw-settings"), configuredSlices(state).filter(s => s.key === "cw"), (name, engine) => {
        decode.cw_decoders = {...decode.cw_decoders, [name]: engine};
        return true;
      });
    }
    for (const [index, mode] of modeChoices.entries()) el("mode-visible-" + index).checked = !(decode.hidden_modes ?? []).includes(mode);
    for (const name of Object.keys(columnChoices)) el("column-" + name).checked = decode.columns?.[name] ?? defaultColumns[name];
    const devices = snapshot.audioDevices ?? [];
    el("audio-output").replaceChildren(...devices.map(device => new Option(device.label, device.id)));
    selectAudioOutput(audio.listen_output ?? "default", devices);
    const tx = this.draft.transmit;
    const source = this.draft.source?.settings;
    const model = source?.native?.model;
    const g90 = model === "xiegu-g90";
    el("ic705-tx").hidden = !g90 && model !== "ic705";
    if (g90 || model === "ic705") {
      el("native-tx-title").textContent = g90 ? "Xiegu G90 transmit" : "IC-705 transmit";
      el("native-enable-label").textContent = g90 ? "Enable G90 PTT" : "Enable IC-705 CAT PTT";
      el("ic705-advice").hidden = g90;
      el("g90-ptt").hidden = !g90;
      set("g90-method", g90 && tx.ptt?.kind === model && tx.ptt.rts ? "rts" : "cat");
      const outputs = devices.filter(device => device.id !== "default");
      el("ic705-output").replaceChildren(new Option("Choose the radio output", ""),
        ...outputs.map(device => new Option(device.label, device.id)));
      const suggested = g90 && this.de19?.port === source.native.port && this.de19?.input === source.device
        ? this.de19.output : "";
      set("ic705-output", tx.ptt?.kind === model ? tx.output_device : suggested);
      el("ic705-enable").checked = tx.enabled && tx.ptt?.kind === model;
    }
    const band = el("frequency-band");
    const meters = [...new Set([...(snapshot.defaultWorkingFrequencies ?? []), ...(snapshot.workingFrequencies ?? []), ...(this.draft.working_frequencies ?? [])].map(row => row.meters))].sort((a,b) => b-a);
    const activeBand = this.draft.receive_plan?.meters ?? (Number(band.value) || 20);
    band.replaceChildren(...meters.map(meter => new Option(meter + " m", meter)));
    band.value = String(meters.includes(activeBand) ? activeBand : meters[0]);
    this.frequencyDrafts = new Map((this.draft.working_frequencies ?? []).map(row => [key(row), row]));
    this.frequencyDefaults = new Map((snapshot.defaultWorkingFrequencies ?? []).map(row => [key(row), row]));
    // The snapshot's effective rows can fill the initial display but only
    // changed rows are persisted as overrides.
    this.frequencyInitial = new Map((snapshot.workingFrequencies ?? []).map(row => [key(row), row]));
    this.renderRows();
    for (const name of Object.keys(highlightLabels)) {
      el("rule-" + name).checked = highlights[name].enabled;
      const {fg, bg} = desktopColors(name, highlights[name]);
      set("fg-" + name, fg);
      set("bg-" + name, bg);
    }
    el("reporting-enabled").checked = reporting.psk_reporter.enabled;
    const udp = { ...WSJTX_DEFAULTS, ...(reporting.wsjtx_udp ?? {}) };
    el("qrz-upload").checked = reporting.qrz_upload ?? false;
    el("wsjtx-enabled").checked = udp.enabled;
    set("wsjtx-host", udp.host);
    set("wsjtx-port", udp.port);
    set("wsjtx-client-id", udp.client_id);
    set("wsjtx-ttl", udp.multicast_ttl);
    this.updateConsent();
    this.showStatus();
    this.initialControls = new Map(preferenceControls.map(id => [id, controlValue(id)]));
    this.initialOverrides = new Map(this.frequencyDrafts);
  }

  rebase(snapshot) {
    if (!this.draft) {
      this.load(snapshot);
      return;
    }
    const edited = preferenceControls.filter(id => controlValue(id) !== this.initialControls.get(id))
      .map(id => [id, controlValue(id)]);
    const frequencyEdits = new Map();
    for (const id of new Set([...this.initialOverrides.keys(), ...this.frequencyDrafts.keys()])) {
      const before = this.initialOverrides.get(id), after = this.frequencyDrafts.get(id);
      if (!after) {
        frequencyEdits.set(id, null);
        continue;
      }
      const baseline = before ?? this.frequencyInitial.get(id);
      if (!baseline) {
        frequencyEdits.set(id, after);
        continue;
      }
      const patch = {};
      if (after.mhzInput != null) patch.mhzInput = after.mhzInput;
      if (after.dial_hz !== baseline.dial_hz) patch.dial_hz = after.dial_hz;
      if (after.enabled !== baseline.enabled) patch.enabled = after.enabled;
      if (Object.keys(patch).length) frequencyEdits.set(id, {region:after.region, meters:after.meters, mode:after.mode, ...patch});
    }
    const oldSource = this.draft.source?.settings;
    const oldStation = this.draft.station;
    const oldRows = this.frequencyDrafts;
    const band = value("frequency-band");
    this.load(snapshot);
    for (const [id,val] of edited) {
      // Never carry a pending enable to a different receiver identity.
      if (["ic705-enable", "ic705-output", "g90-method"].includes(id) &&
          JSON.stringify(oldSource) !== JSON.stringify(this.draft.source?.settings)) continue;
      if (["reporting-enabled", "cluster-enabled"].includes(id) && val &&
          (oldStation.call !== this.draft.station.call || oldStation.grid !== this.draft.station.grid)) continue;
      if (id === "audio-output") selectAudioOutput(val, snapshot.audioDevices);
      else setControl(id,val);
    }
    for (const [id,patch] of frequencyEdits) {
      if (!patch) this.frequencyDrafts.delete(id);
      else this.frequencyDrafts.set(id, {...(this.frequencyDrafts.get(id) ?? this.frequencyInitial.get(id) ?? oldRows.get(id)), ...patch});
    }
    set("frequency-band",band);
    this.renderRows();
    this.updateConsent(true);
    this.showStatus();
  }

  rows() {
    const region = Number(value("iaru-region")), meters = Number(value("frequency-band"));
    const effective = new Map(this.frequencyDefaults.size ? this.frequencyDefaults : this.frequencyInitial);
    for (const [id,row] of this.frequencyDrafts) effective.set(id, row);
    return [...effective.values()].filter(row => row.region === region && row.meters === meters).sort((a,b) => a.mode.localeCompare(b.mode));
  }

  renderRows() {
    if (!this.frequencyDrafts) return;
    const container = el("frequency-rows");
    container.replaceChildren();
    const rows = this.rows();
    for (const row of rows) {
      const node = document.createElement("div");
      node.className = "frequency-row";
      node.dataset.mode = row.mode;
      const modeLabel = document.createElement("label");
      modeLabel.textContent = "Mode";
      const mode = document.createElement("output");
      mode.textContent = row.mode;
      modeLabel.append(document.createElement("br"), mode);
      const freqLabel = document.createElement("label");
      freqLabel.textContent = "Frequency (MHz)";
      const input = document.createElement("input");
      input.type = "text";
      input.inputMode = "decimal";
      input.value = row.mhzInput ?? (row.dial_hz / 1e6).toFixed(6);
      input.setAttribute("aria-label", row.mode + " frequency (MHz)");
      input.oninput = () => { this.frequencyDrafts.set(key(row), {...row, ...this.frequencyDrafts.get(key(row)), mhzInput: input.value}); };
      freqLabel.append(input);
      const enableLabel = document.createElement("label");
      enableLabel.className = "check-label";
      const checkbox = document.createElement("input");
      checkbox.type = "checkbox";
      checkbox.checked = row.enabled;
      checkbox.setAttribute("aria-label", row.mode + " enabled");
      checkbox.onchange = () => this.frequencyDrafts.set(key(row), {...row, ...this.frequencyDrafts.get(key(row)), enabled: checkbox.checked});
      enableLabel.append(checkbox," Enabled");
      const remove = document.createElement("button");
      remove.type = "button";
      remove.textContent = "Remove";
      remove.onclick = () => {
        const seed = this.frequencyDefaults.get(key(row));
        if (seed) this.frequencyDrafts.set(key(row), {...seed, enabled: false});
        else {
          this.frequencyDrafts.delete(key(row));
        }
        this.renderRows();
      };
      node.append(modeLabel, freqLabel, enableLabel, remove);
      container.append(node);
      if (this.receiving || this.busy) for (const control of [input,checkbox,remove]) control.disabled = true;
    }
    el("frequency-add").disabled = !this.nextFrequencyMode(rows);
  }

  nextFrequencyMode(rows) {
    if (!this.draft || this.receiving || this.busy) return;
    const used = new Set((rows ?? this.rows()).map(row => row.mode));
    return ["FT8","FT4","CW"].find(mode => !used.has(mode));
  }

  addRow() {
    const mode = this.nextFrequencyMode();
    if (!mode) return;
    const row = { region: Number(value("iaru-region")), meters: Number(value("frequency-band")), mode, dial_hz: 0, enabled: true, mhzInput: "" };
    this.frequencyDrafts.set(key(row), row);
    this.renderRows();
    el("frequency-rows").querySelector('[data-mode="' + mode + '"] input[type=text]').focus();
  }

  resetRows() {
    const region = Number(value("iaru-region")), meters = Number(value("frequency-band"));
    for (const [id,row] of this.frequencyDrafts) if (row.region === region && row.meters === meters) this.frequencyDrafts.delete(id);
    this.renderRows();
  }

  updateConsent(identityChanged = false) {
    if (!this.draft) return;
    const call = callIdentity(value("my-call")), grid = gridIdentity(value("my-grid"));
    el("cluster-address").hidden = value("cluster-node") !== "custom";
    el("cluster-warning").hidden = !el("cluster-enabled").checked || !!call;
    const changed = call !== callIdentity(this.draft.station.call ?? "") || grid !== gridIdentity(this.draft.station.grid ?? "");
    const checkbox = el("reporting-enabled");
    if (identityChanged && changed) checkbox.checked = false;
    checkbox.disabled = changed || !validCall(call) || !validGrid(grid);
  }

  showStatus() {
    const snapshot = this.snapshot, reporter = snapshot?.reporter;
    if (!snapshot) return;
    const clock = clockStatus(snapshot);
    el("clock-sync").textContent = ({synchronized:"Synchronized",unsynchronized:"Unsynchronized",unavailable:"Unavailable"})[clock] ?? "Unavailable";
    el("clock-observed").textContent = snapshot.clockObservedUtc ?? "—";
    el("reporting-state").textContent = reporter?.enabled ? "Yes" : "No";
    el("reporting-eligible").textContent = reporter?.eligible ? "Yes" : "No";
    for (const count of ["queued","sent","datagrams","dropped","deduplicated","expired"]) el("reporting-"+count).textContent = reporter?.[count] ?? 0;
    el("reporting-last-send").textContent = reporter?.lastSendUtc == null ? "—" : new Date(reporter.lastSendUtc*1000).toISOString();
    el("reporting-error").textContent = reporter?.lastError ?? "—";
    el("reporting-disable").hidden = !reporter?.enabled && !el("reporting-enabled").checked;
    const udp = snapshot.wsjtx;
    el("wsjtx-target").textContent = udp?.enabled ? udp.target ?? "—" : "Off";
    el("wsjtx-clients").textContent = udp?.enabled && udp.clients?.length ? udp.clients.join(", ") : "—";
    el("wsjtx-sent").textContent = udp?.sent ?? 0;
    el("wsjtx-dropped").textContent = udp?.dropped ?? 0;
    el("wsjtx-last-send").textContent = udp?.lastSendUtc == null ? "—" : new Date(udp.lastSendUtc*1000).toISOString();
    el("wsjtx-error").textContent = udp?.lastError ?? "—";
  }

  updateControls(receiving, busy) {
    this.receiving = receiving;
    el("panes-locked").hidden = !receiving;
    this.busy = busy;
    for (const id of ["iaru-region","decode-depth","frequency-reset","audio-output","ic705-enable","ic705-output","g90-method"]) el(id).disabled = receiving || busy;
    for (const [index] of modeChoices.entries()) el("mode-visible-" + index).disabled = receiving || busy;
    for (const node of el("frequency-rows").querySelectorAll("input,button")) node.disabled = receiving || busy;
    el("frequency-add").disabled = !this.nextFrequencyMode();
    el("preferences-apply").disabled = busy || !this.draft;
    el("settings-reload").disabled = busy || receiving;
    if (!busy && this.errorFocus) {
      this.errorFocus.focus();
      this.errorFocus = null;
    }
  }

  invalid(id, message) {
    const node = el(id);
    this.tab(node.closest('[role="tabpanel"]').id.slice(6));
    node.focus();
    throw new Error(message);
  }

  candidate() {
    const next = clone(this.draft);
    const call = callIdentity(value("my-call")), grid = gridIdentity(value("my-grid"));
    if (call && call !== this.draft.station.call && !validCall(call)) this.invalid("my-call","Invalid call");
    if (grid && !validGrid(grid)) this.invalid("my-grid","Invalid locator");
    Object.assign(next.station,{call,grid,iaru_region:Number(value("iaru-region")),antenna:value("station-antenna")});
    next.cluster = {
      enabled: el("cluster-enabled").checked,
      custom: value("cluster-node") === "custom" ? value("cluster-host").trim() : null,
      backfill: el("cluster-backfill").checked
    };
    if (next.cluster.enabled && !call) {
      this.invalid("my-call", "Enter My Call above to see spots.");
    }
    next.decode.depth = value("decode-depth");
    const hidden = modeChoices.filter((_, index) => !el("mode-visible-" + index).checked);
    if (hidden.length === modeChoices.length) this.invalid("mode-visible-0", "Keep at least one decoder mode visible");
    // The controller compares the ordered list, including imported variants without checkboxes.
    const saved = next.decode.hidden_modes ?? [];
    next.decode.hidden_modes = [
      ...saved.filter(mode => !modeChoices.includes(mode) || hidden.includes(mode)),
      ...hidden.filter(mode => !saved.includes(mode)),
    ];
    next.decode.columns = Object.fromEntries(Object.keys(columnChoices).map(name => [name, el("column-" + name).checked]));
    const model = next.source?.settings?.native?.model;
    if (model === "ic705" || model === "xiegu-g90") {
      if (el("ic705-enable").checked) {
        const output = value("ic705-output");
        if (!output || output === "default") this.invalid("ic705-output", "Choose the radio output");
        const ptt = {kind:model};
        if (model === "xiegu-g90") ptt.rts = value("g90-method") === "rts";
        Object.assign(next.transmit, {enabled:true, output_device:output, ptt});
      } else if (next.transmit.ptt?.kind === model) next.transmit.enabled = false;
    }
    next.audio.listen_output = value("audio-output");
    next.working_frequencies = [...this.frequencyDrafts.values()].map(row => {
      const { mhzInput, ...fields } = row;
      if (mhzInput != null) {
        try { fields.dial_hz = mhzToHz(mhzInput); }
        catch (error) {
          set("iaru-region", row.region);
          set("frequency-band", row.meters);
          this.tab("frequencies");
          this.renderRows();
          el("frequency-rows").querySelector('[data-mode="' + row.mode + '"] input[type=text]').focus();
          throw error;
        }
      }
      return fields;
    });
    for (const name of Object.keys(highlightLabels)) {
      const original = desktopColors(name, next.highlights[name]);
      const fg = value("fg-" + name), bg = value("bg-" + name);
      if (fg !== original.fg?.toLowerCase() || bg !== original.bg?.toLowerCase()) {
        Object.assign(next.highlights[name], {fg, bg});
      }
      next.highlights[name].enabled = el("rule-" + name).checked;
    }
    next.reporting.psk_reporter = el("reporting-enabled").checked ? { enabled:true, confirmed_call:call, confirmed_grid:grid } : { enabled:false };
    const [udp, udpError] = wsjtxCandidate({ enabled: el("wsjtx-enabled").checked, host: value("wsjtx-host"),
      port: value("wsjtx-port"), clientId: value("wsjtx-client-id"), ttl: value("wsjtx-ttl") });
    if (udpError) this.invalid(...udpError);
    next.reporting.wsjtx_udp = udp;
    next.reporting.qrz_upload = el("qrz-upload").checked;
    return next;
  }

  async apply() {
    await this.operation(async () => {
      const settings = this.candidate();
      try {
        this.accept(await this.invoke("apply_settings",{expectedRevision:this.revision,settings}),true);
      } catch (error) {
        // Revocation takes effect before validation. Keep the draft editable
        // without rebasing an old opt-in or obscuring the original field error.
        if (this.draft.reporting.psk_reporter.enabled && !settings.reporting.psk_reporter.enabled) {
          const latest = await this.refresh().catch(() => null);
          if (latest && latest === this.snapshot && latest.revision === this.revision + 1 &&
              !latest.settings.reporting.psk_reporter.enabled) {
            this.rebase(latest);
            el("reporting-enabled").checked = false;
          }
        }
        const field = String(error.field ?? "");
        if (field === "wsjtx_udp") this.invalid(wsjtxErrorControl(error.message), error.message);
        const input = field.includes("grid") ? "my-grid" : field.includes("call") ? "my-call" :
          field.includes("antenna") ? "station-antenna" : null;
        if (input) this.invalid(input,error.message ?? String(error));
        if (field.includes("frequenc")) {
          this.tab("frequencies");
          // Keep the failed frequency draft visible and editable after the backend rejects it.
          const edited = this.rows().find(row => this.frequencyDrafts.has(key(row)) && row.mhzInput != null);
          const node = edited && el("frequency-rows").querySelector('[data-mode="' + edited.mode + '"] input[type=text]');
          this.errorFocus = node;
        }
        throw error;
      }
    });
  }

  async disable() {
    // Do not go through the busy Apply guard: consent can always be withdrawn.
    el("reporting-enabled").checked = false;
    try {
      this.accept(await this.invoke("revoke_reporting"), false);
    } catch (error) {
      const node = el("settings-error");
      node.hidden = false;
      node.textContent = error.message ?? String(error);
    } finally {
      await this.refresh();
      if (this.draft) {
        this.rebase(this.snapshot);
        el("reporting-enabled").checked = false;
      }
    }
  }
}
