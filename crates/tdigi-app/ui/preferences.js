const el = id => document.getElementById(id);
const value = id => el(id).value;
const set = (id, val) => { el(id).value = val ?? ""; };
const clone = val => JSON.parse(JSON.stringify(val));

export const highlightLabels = {
  cq: "CQ in message", own_call: "My Call in message",
  new_dxcc: "New DXCC", new_grid: "New Grid"
};

const preferenceControls = [
  "my-call", "my-grid", "iaru-region", "station-antenna", "decode-depth", "audio-output", "reporting-enabled", "alerts-dedupe",
  ...Object.keys(highlightLabels).flatMap(name => ["rule-", "fg-", "bg-"].map(prefix => prefix + name))
];
const controlValue = id => el(id).type === "checkbox" ? el(id).checked : value(id);
const setControl = (id, val) => {
  if (el(id).type === "checkbox") el(id).checked = val;
  else set(id, val);
};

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

export function clockStatus(snapshot, now = Date.now()) {
  const stamp = snapshot?.clockObservedUtc?.replace(/(\.\d{3})\d+Z$/, "$1Z");
  const age = now - Date.parse(stamp);
  return Number.isFinite(age) && age >= -1000 && age <= 10000 ? snapshot.clockSync : "unavailable";
}

export class StationPreferences {
  constructor(invoke, operation, onSnapshot) {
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
    el("alert-add").onclick = () => {
      this.alertDrafts.push({enabled:true,notification:true,sound:false,condition:{kind:"mode",value:"FT4"}});
      this.renderAlerts();
    };
    el("my-call").oninput = el("my-grid").oninput = () => this.updateConsent(true);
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
    set("my-grid", station.grid);
    set("iaru-region", station.iaru_region);
    set("station-antenna", station.antenna);
    set("decode-depth", decode.depth);
    const select = el("audio-output");
    const devices = snapshot.audioDevices ?? [];
    select.replaceChildren(...devices.map(device => new Option(device.label, device.id)));
    const output = audio.listen_output ?? "default";
    if (![...select.options].some(option => option.value === output)) select.append(new Option(output === "default" ? "System default" : output, output));
    select.value = output;
    el("audio-device-status").textContent = output !== "default" && !devices.some(device => device.id === output) ? "Audio unavailable" : "";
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
    this.alertDrafts = clone(this.draft.alerts.rules);
    set("alerts-dedupe", this.draft.alerts.dedupe_seconds);
    this.renderAlerts();
    for (const name of Object.keys(highlightLabels)) {
      el("rule-" + name).checked = highlights[name].enabled;
      set("fg-" + name, highlights[name].fg);
      set("bg-" + name, highlights[name].bg);
    }
    el("reporting-enabled").checked = reporting.psk_reporter.enabled;
    this.updateConsent();
    this.showStatus();
    this.initialControls = new Map(preferenceControls.map(id => [id, controlValue(id)]));
    this.initialOverrides = new Map(this.frequencyDrafts);
    this.initialAlerts = JSON.stringify(this.alertDrafts);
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
    const oldStation = this.draft.station;
    const oldRows = this.frequencyDrafts;
    const alertEdits = JSON.stringify(this.alertDrafts) !== this.initialAlerts ? clone(this.alertDrafts) : null;
    if (alertEdits && JSON.stringify(snapshot.settings.alerts.rules) !== this.initialAlerts) {
      throw new Error("pending:alerts.conflict");
    }
    const band = value("frequency-band");
    this.load(snapshot);
    for (const [id,val] of edited) {
      // Never carry a pending enable to a different receiver identity.
      if (id === "reporting-enabled" && val &&
          (oldStation.call !== this.draft.station.call || oldStation.grid !== this.draft.station.grid)) continue;
      setControl(id,val);
    }
    if (alertEdits) { this.alertDrafts = alertEdits; this.renderAlerts(); }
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

  renderAlerts() {
    const container = el("alert-rules");
    container.replaceChildren();
    const kinds = ["mode","callsign","entity","grid","new_dxcc","new_band_entity","new_mode_entity","band","channel","radio"];
    const emptyValue = new Set(["new_dxcc","new_band_entity","new_mode_entity"]);
    for (const [index, rule] of this.alertDrafts.entries()) {
      const row = document.createElement("div");
      row.className = "alert-rule";
      const kindLabel = document.createElement("label");
      kindLabel.textContent = "pending:alerts.condition";
      const kind = document.createElement("select");
      kind.replaceChildren(...kinds.map(name => new Option("pending:alerts.kind." + name, name)));
      kind.value = rule.condition.kind;
      kind.onchange = () => { rule.condition = {kind:kind.value, ...(emptyValue.has(kind.value) ? {} : {value:""})}; this.renderAlerts(); };
      kindLabel.append(kind);
      const valueLabel = document.createElement("label");
      valueLabel.textContent = "pending:alerts.value";
      valueLabel.hidden = emptyValue.has(rule.condition.kind);
      const input = document.createElement("input");
      input.type = "text";
      input.maxLength = 64;
      input.value = rule.condition.value ?? "";
      input.oninput = () => { rule.condition.value = input.value; };
      valueLabel.append(input);
      row.append(kindLabel, valueLabel);
      for (const field of ["enabled","notification","sound"]) {
        const label = document.createElement("label");
        label.className = "check-label";
        const checkbox = document.createElement("input");
        checkbox.type = "checkbox";
        checkbox.checked = rule[field];
        checkbox.onchange = () => { rule[field] = checkbox.checked; };
        label.append(checkbox, "pending:alerts." + field);
        row.append(label);
      }
      const remove = document.createElement("button");
      remove.type = "button";
      remove.textContent = "pending:alerts.remove";
      remove.onclick = () => { this.alertDrafts.splice(index,1); this.renderAlerts(); };
      row.append(remove);
      container.append(row);
    }
    el("alert-add").disabled = this.alertDrafts.length >= 128;
  }

  renderRows() {
    if (!this.frequencyDrafts) return;
    const container = el("frequency-rows");
    container.replaceChildren();
    for (const row of this.rows()) {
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
    el("frequency-add").disabled = this.receiving || this.busy || this.rows().length >= 3;
  }

  addRow() {
    const used = new Set(this.rows().map(row => row.mode));
    const mode = ["FT8","FT4","CW"].find(mode => !used.has(mode));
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
  }

  updateControls(receiving, busy) {
    this.receiving = receiving;
    this.busy = busy;
    for (const id of ["iaru-region","decode-depth","frequency-reset","audio-output"]) el(id).disabled = receiving || busy;
    for (const node of el("frequency-rows").querySelectorAll("input,button")) node.disabled = receiving || busy;
    el("frequency-add").disabled = receiving || busy || this.rowsIfReady().length >= 3;
    el("preferences-apply").disabled = busy || !this.draft;
    el("settings-reload").disabled = busy || receiving;
    if (!busy && this.errorFocus) {
      this.errorFocus.focus();
      this.errorFocus = null;
    }
  }

  rowsIfReady() { return this.frequencyDrafts ? this.rows() : []; }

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
    next.decode.depth = value("decode-depth");
    next.audio.listen_output = value("audio-output");
    const seconds = Number(value("alerts-dedupe"));
    if (!Number.isInteger(seconds) || seconds < 0 || seconds > 86400) this.invalid("alerts-dedupe", "pending:alerts.invalid_settings");
    next.alerts = {dedupe_seconds:seconds, rules:clone(this.alertDrafts)};
    for (const rule of next.alerts.rules) {
      if (rule.condition.kind === "entity") {
        const n = Number(rule.condition.value);
        if (!Number.isInteger(n) || n < 1 || n > 65535) { this.tab("alerts"); throw new Error("pending:alerts.invalid_rule"); }
        rule.condition.value = n;
      }
    }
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
      next.highlights[name] = {enabled:el("rule-"+name).checked,fg:value("fg-"+name),bg:value("bg-"+name)};
    }
    next.reporting.psk_reporter = el("reporting-enabled").checked ? { enabled:true, confirmed_call:call, confirmed_grid:grid } : { enabled:false };
    return next;
  }

  async apply() {
    await this.operation(async () => {
      const settings = this.candidate();
      try {
        this.accept(await this.invoke("apply_settings",{expectedRevision:this.revision,settings}),true);
      } catch (error) {
        const field = String(error.field ?? "");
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
