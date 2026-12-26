import { StationPreferences } from "./preferences.js";
import { QrzSettings } from "./qrz.js";

// Keep consent tied to the exact input. Rust validates the final authority
// and constructs the per-connection SND URL.
export function receiverUrl(input, password = "") {
  const [address, query] = input.trim().split("#", 1)[0].split("?", 2);
  const match = /^(?:(https?|wss?):\/\/)?([^/]+)(.*)$/i.exec(address);
  const invalid = "Couldn't read that receiver address. Try host:8073 or http://host:8073.";
  if (!match || /[\s@\\]/.test(match[2]) || (!match[1] && address.includes("://"))) throw new Error(invalid);
  const [, scheme, authority, path] = match;
  const host = /^(\[[\da-f:.]+\]|[\w.-]+)(?::(\d+))?$/i.exec(authority);
  if (!host || (host[2] && (+host[2] < 1 || +host[2] > 65535))) throw new Error(invalid);
  if (query?.split("&").some(part => part.split("=")[0] === "camp")) throw new Error("Camp mode is unsupported. Open the regular receiver address.");
  if (path.split("/").includes("wb")) throw new Error("Wideband mode is unsupported. Use the regular receiver address.");
  const secure = /^(https|wss)$/i.test(scheme);
  if (password.trim() && !secure) throw new Error("A receiver password needs a secure connection. Use https:// or wss://.");
  return (secure ? "wss://" : "ws://") + authority + (!scheme && !host[2] ? ":8073" : "") + path.replace(/\/+$/, "");
}

export function settingsShortcut(event, platform) {
  const mac = platform.startsWith("Mac");
  return event.key === "," && !event.altKey && !event.shiftKey && !event.isComposing &&
    (mac ? event.metaKey && !event.ctrlKey : event.ctrlKey && !event.metaKey);
}

const el = id => document.getElementById(id);
const number = id => el(id).valueAsNumber;
const setValue = (id, value) => { el(id).value = value ?? ""; };

function formatRange({ minimum, maximum, step }) {
  const range = minimum === maximum ? minimum.toLocaleString() : minimum.toLocaleString() + "–" + maximum.toLocaleString();
  return step > 0 && minimum !== maximum ? range + " (step " + step.toLocaleString() + ")" : range;
}

function matchingSoapyDevice(selected, previous, devices) {
  if (!selected || !selected.driver?.trim() || !selected.serial?.trim()) return;
  // Scan IDs expire, and even identical labels can refer to different receivers.
  const same = device => device.driver === selected.driver && device.serial === selected.serial;
  if (previous && previous.filter(same).length !== 1) return;
  const matches = devices.filter(same);
  if (matches.length === 1 && matches[0].model === selected.model) return matches[0];
}

function replaceDevices(select, options, id, prompt) {
  if (!id) {
    const placeholder = new Option(prompt, "");
    placeholder.disabled = true;
    options.unshift(placeholder);
  }
  select.replaceChildren(...options);
  select.value = id || "";
}

export class ReceiverSettings {
  constructor(invoke, getState, render, refresh, onPreferences) {
    this.invoke = invoke;
    this.getState = getState;
    this.render = render;
    this.refresh = refresh;
    this.busy = false;
    this.revision = 0;
    this.sourceManifestKey = null;
    this.sourceManifests = [];
    this.soapyDevices = null;
    this.audioInputs = null;
    this.initialAudio = null;
    this.savedInput = null;
    this.radioDefaults = Object.fromEntries(["port", "baud", "address", "keying", "receiver", "virtual-port", "channel"]
      .map(name => [name, el("ic7760-" + name).value]));
    this.scanRevision = 0;
    this.preferences = new StationPreferences(invoke, action => this.perform(action), (snapshot, rebuild) => {
      const radio = this.getState()?.requested?.source === "ic7760" || snapshot.settings?.source?.type === "ic7760";
      onPreferences?.(snapshot, rebuild && (!radio || snapshot.revision >= this.revision));
      if (!this.busy && el("drawer").open && el("kind").value === "ic7760") this.refresh();
    });
    this.qrz = new QrzSettings(invoke);
    this.pollTimer = null;

    el("settings").onclick = () => this.open();
    el("dismiss").onclick = () => el("drawer").close();
    el("drawer").addEventListener("keydown", event => {
      if (event.key !== "Tab") return;
      const controls = this.focusable();
      const first = controls[0], last = controls.at(-1);
      if (event.shiftKey && document.activeElement === first) {
        event.preventDefault();
        last.focus();
      } else if (!event.shiftKey && document.activeElement === last) {
        event.preventDefault();
        first.focus();
      }
    });
    el("drawer").addEventListener("close", () => {
      this.scanRevision++;
      clearInterval(this.pollTimer);
      this.pollTimer = null;
      el("settings").focus();
    });
    el("kind").onchange = () => { this.scanRevision++; this.refresh(); };
    this.webSdrEndpoint = el("websdr-url").value.trim();
    this.webSdrConsent = null;
    this.webSdrLayout = "";
    el("websdr-url").oninput = () => {
      this.syncWebSdrEndpoint();
      this.refresh();
    };
    for (const id of ["websdr-url-2", "websdr-url-3", "websdr-mode-2", "websdr-mode-3", "websdr-shared"]) {
      el(id).oninput = () => { this.syncWebSdrEndpoint(); this.refresh(); };
    }
    el("websdr-add-slice").onclick = () => {
      if (el("websdr-extra-2").hidden) el("websdr-extra-2").hidden = false;
      else { el("websdr-extra-3").hidden = false; el("websdr-add-slice").disabled = true; }
    };
    el("websdr-opt-in").onchange = () => {
      const checked = el("websdr-opt-in").checked;
      const endpoint = this.syncWebSdrEndpoint();
      el("websdr-opt-in").checked = checked;
      this.webSdrConsent = checked && endpoint ? endpoint : null;
      this.refresh();
    };
    el("profile").onchange = () => this.refresh();
    el("gain-mode").onchange = () => this.refresh();
    el("scan").onclick = () => this.scan();
    el("device").onchange = () => { setValue("channel", 0); this.refresh(); };
    el("ic7760-audio").onchange = () => { setValue("ic7760-channel", 0); this.refresh(); };
    el("ic7760-port").onfocus = async () => {
      const ports = await this.invoke("list_serial_ports");
      el("serial-ports").replaceChildren(...ports.map(port => new Option(port, port)));
    };
    el("ic7760-audio-scan").onclick = () => this.scanAudio();
    el("source-form").onsubmit = event => {
      event.preventDefault();
      this.selectSource();
    };
    el("settings-form").onsubmit = event => {
      event.preventDefault();
      this.applyReceiver();
    };
    el("center-input").oninput = el("offset-input").oninput = () => this.updateDial();
  }

  focusable() {
    return [...el("drawer").querySelectorAll("button, input, select, textarea, summary, [tabindex]")]
      .filter(node => node.tabIndex >= 0 && !node.matches(":disabled") && node.getClientRects().length);
  }

  async open() {
    const state = this.getState();
    if (!state) return;
    this.showError(null);
    this.loadReceiver(state);
    el("source-picker").open = !state.requested;
    setValue("fallback", state.requested?.decoderFallback);
    this.refresh();
    this.preferences.draft = null;
    this.preferences.tab("general");
    el("drawer").showModal();
    void this.qrz.open();
    await this.perform(async () => {
      if (this.sourceManifestKey === null) this.setSourceManifests(await this.invoke("radio_manifests"));
      await this.preferences.open();
      this.restoreInput();
    });
    if (el("drawer").open) this.pollTimer = setInterval(() => {
      this.preferences.showStatus();
      if (!this.busy) this.preferences.refresh().catch(error => this.showError(error));
    }, 4000);
  }

  resetInput(id) {
    this.audioInputs = null;
    this.initialAudio = id;
    const selected = id === "default" ? id : "";
    replaceDevices(el("ic7760-audio"), [new Option("System default", "default")], selected, "Choose an audio input");
  }

  restoreInput() {
    const snapshot = this.preferences.snapshot;
    const saved = snapshot?.settings?.source;
    const state = this.getState();
    const radio = state?.requested?.source === "ic7760";
    if (!state || (snapshot?.revision ?? this.revision) !== state.configRevision || (radio && saved?.type !== "ic7760")) {
      if (radio && !this.savedInput && !this.audioInputs && el("ic7760-audio").value) this.resetInput(null);
      return false;
    }
    // Preserve edits across station-only polls, but never carry keying or audio
    // choices over to a different saved receiver.
    const input = saved?.type === "ic7760" ? saved : null;
    if (!input && !this.savedInput) return true;
    if (input && this.savedInput && ["port", "baud", "address", "ptt_method", "virtual_port", "receiver", "audio_device", "audio_channel"]
      .every(key => this.savedInput[key] === input[key])) return true;
    this.savedInput = input;
    const values = {
      port: input?.port, baud: input?.baud, address: input?.address?.toString(16).toUpperCase().padStart(2, "0"),
      keying: input?.ptt_method, receiver: input?.receiver, "virtual-port": input?.virtual_port, channel: input?.audio_channel,
    };
    for (const [name, value] of Object.entries(values)) setValue("ic7760-" + name, value ?? this.radioDefaults[name]);
    if (input && this.audioInputs?.has(input.audio_device)) setValue("ic7760-audio", input.audio_device);
    else this.resetInput(input?.audio_device ?? "default");
    return true;
  }

  loadReceiver(state) {
    this.revision = state.configRevision;
    this.restoreInput();
    const plan = state.phase === "running" && state.sessionRequested?.source === "webSdr" ? state.sessionRequested : state.requested;
    setValue("fallback", plan?.decoderFallback);
    el("settings-form").hidden = !plan;
    if (!plan) return;
    el("selected-label").textContent = plan.label;
    setValue("center-input", plan.centerHz);
    setValue("offset-input", plan.offsetHz);
    setValue("rate-input", plan.rateHz);
    this.updateDial();
    const isFile = plan.source === "file";
    const radioAudio = plan.source === "ic7760";
    el("center-input").readOnly = isFile || radioAudio || plan.source === "webSdr";
    el("rate-input").readOnly = isFile || radioAudio || plan.source === "webSdr";
    el("gain-fields").hidden = isFile || radioAudio;
    const caps = state.capabilities;
    const hints = [];
    const rates = el("supported-rates");
    rates.replaceChildren();
    if (plan.directSampling) hints.push("Direct-Q bypasses the tuner, so manual gain is unavailable.");
    if (caps) {
      hints.push(caps.channels + " RX channel" + (caps.channels === 1 ? "" : "s"));
      if (caps.rates.length) hints.push("Rates (S/s) " + caps.rates.map(formatRange).join(", "));
      if (caps.frequencies.length) hints.push("RF (Hz) " + caps.frequencies.map(formatRange).join(", "));
      if (caps.manualGain) hints.push("Manual gain (dB) " + formatRange(caps.manualGain));
      for (const range of caps.rates) {
        if (range.minimum === range.maximum) rates.append(new Option(String(range.minimum)));
      }
    }
    el("capabilities").textContent = hints.join(" · ");
    const mode = el("gain-mode");
    for (const option of mode.options) {
      option.disabled = option.value === "driverDefault" ? plan.source !== "soapy"
        : option.value === "auto" ? !!caps && !caps.autoGain : plan.directSampling || (!!caps && !caps.manualGain);
    }
    mode.value = typeof plan.gain === "object" && plan.gain !== null ? "manual" : plan.gain ?? "auto";
    const manual = el("gain-input");
    if (caps?.manualGain) {
      manual.min = caps.manualGain.minimum;
      manual.max = caps.manualGain.maximum;
    } else {
      manual.removeAttribute("min");
      manual.removeAttribute("max");
    }
    setValue("gain-input", plan.gain?.manualDb ?? caps?.manualGain?.minimum);
  }

  updateDial() {
    const hz = number("center-input") + number("offset-input");
    el("draft-dial").value = Number.isSafeInteger(hz) && hz > 0 ? (hz / 1e6).toFixed(6) + " MHz" : "—";
  }

  syncWebSdrEndpoint() {
    const endpoint = el("websdr-url").value.trim();
    const layout = JSON.stringify([2, 3].map(id => [el(`websdr-url-${id}`).value.trim(), el(`websdr-mode-${id}`).value]).concat(el("websdr-shared").checked));
    if (endpoint !== this.webSdrEndpoint || (this.webSdrLayout && layout !== this.webSdrLayout)) {
      this.webSdrEndpoint = endpoint;
      this.webSdrConsent = null;
      el("websdr-opt-in").checked = false;
      setValue("websdr-password", "");
    }
    this.webSdrLayout = layout;
    return endpoint;
  }

  webSdrConfirmed() {
    return this.syncWebSdrEndpoint() === this.webSdrConsent && el("websdr-opt-in").checked;
  }

  setSourceManifests(manifests) {
    const key = JSON.stringify(manifests.map(({ id, label, enabled }) => [id, label, enabled]));
    if (key !== this.sourceManifestKey) {
      const picker = el("kind"), selected = picker.value;
      picker.replaceChildren(...manifests.map(manifest => {
        const option = new Option(manifest.label, manifest.id);
        option.disabled = !manifest.enabled;
        return option;
      }));
      picker.value = manifests.some(manifest => manifest.id === selected && manifest.enabled)
        ? selected : manifests.find(manifest => manifest.enabled)?.id ?? "";
      this.sourceManifestKey = key;
    }
    this.sourceManifests = manifests;
  }

  deviceReady(kind) {
    if (kind === "soapy") {
      const id = el("device").value;
      return !!id && this.soapyDevices?.some(device => device.id === id);
    }
    if (kind === "ic7760") {
      if (!this.restoreInput()) return false;
      const id = el("ic7760-audio").value;
      return this.audioInputs ? this.audioInputs.has(id) : id === "default";
    }
    return true;
  }

  updateControls(receiving, commandPending) {
    const state = this.getState();
    const blocked = !state || receiving || commandPending || this.busy;
    const kind = el("kind").value;
    const native = state?.enabledSourceTypes.includes("soapy");
    el("settings").disabled = !state || this.busy;
    el("soapy-unavailable").hidden = native || kind !== "soapy";
    el("kind").disabled = this.busy;
    const generic = this.sourceManifests.some(manifest => manifest.id === kind && manifest.genericSettings);
    for (const fields of el("source-form").querySelectorAll("[data-source-kind]")) {
      fields.hidden = fields.dataset.sourceKind !== (generic ? "driver" : kind);
      fields.disabled = fields.hidden || this.busy;
    }
    const converter = el("profile").value === "converter";
    el("converter-field").hidden = !converter;
    el("converter").disabled = !converter;
    el("scan").disabled = blocked;
    el("select-source").disabled = blocked || !kind || !this.deviceReady(kind)
      || (kind === "webSdr" && !this.webSdrConfirmed());
    const webSdr = state?.requested?.source === "webSdr";
    const driver = state?.requested?.source === "driver";
    const radioAudio = state?.requested?.source === "ic7760";
    el("gain-fields").hidden = state?.requested?.source === "file" || webSdr || driver || radioAudio;
    el("offset-input").disabled = this.busy || webSdr || radioAudio;
    if (radioAudio) setValue("offset-input", 0);
    const manual = state?.requested?.source !== "file" && !webSdr && !driver && !radioAudio && el("gain-mode").value === "manual";
    el("gain-input-wrap").hidden = !manual;
    el("gain-input").disabled = !manual;
    el("receiver-fields").disabled = this.busy;
    el("fallback").disabled = this.busy;
    el("apply").disabled = blocked;
    this.preferences.updateControls(receiving, this.busy || commandPending);
    el("edit-status").textContent = receiving ? "Stop receiving to apply changes or scan for devices." : "";
  }

  showError(error) {
    const node = el("settings-error");
    node.hidden = !error;
    node.textContent = error ? (error.message ?? String(error)) : "";
    if (error && el("drawer").open) node.scrollIntoView({ block: "nearest" });
  }

  async perform(action) {
    if (this.busy) return;
    this.busy = true;
    this.showError(null);
    this.refresh();
    try { await action(); return true; }
    catch (error) { this.showError(error); return false; }
    finally { this.busy = false; this.refresh(); }
  }

  async readCatalog(command) {
    const revision = this.scanRevision;
    const open = el("drawer").open;
    const current = () => revision === this.scanRevision && el("drawer").open === open;
    try {
      const catalog = await this.invoke(command);
      if (current()) return catalog;
    } catch (error) {
      if (current()) throw error;
    }
  }

  setSoapyDevices(devices) {
    const select = el("device");
    // Only an initial search can pick a sole receiver automatically. An empty
    // rescan after a previous choice must still require a choice next time.
    const first = this.soapyDevices === null && !select.value;
    const snapshot = this.preferences.snapshot;
    const source = snapshot?.settings?.source;
    const saved = first && (source?.type === "soapy" || this.getState()?.requested?.source === "soapy");
    const selected = saved && source?.type === "soapy" && snapshot.revision === this.revision
      ? { ...source, model: snapshot.soapyModel }
      : this.soapyDevices?.find(device => device.id === select.value);
    const match = first && !saved && devices.length === 1 ? devices[0]
      : matchingSoapyDevice(selected, this.soapyDevices, devices);
    if (saved || !first || devices.length) this.soapyDevices = devices;
    const options = devices.map(device => {
      const details = [device.driver, device.serial].filter(Boolean).join(" · ");
      return new Option(device.label + (details ? " · " + details : ""), device.id);
    });
    replaceDevices(select, options, match?.id, devices.length ? "Choose a device" : "Scan to find a device");
    if (match && saved) setValue("channel", selected.channel);
    if (!match) setValue("channel", 0);
  }

  scan() {
    return this.perform(async () => {
      const status = el("scan-status");
      status.textContent = "Scanning…";
      let scan;
      try { scan = await this.readCatalog("list_sources"); }
      finally {
        status.textContent = "";
        // Rust expires the previous catalog even when enumeration fails.
        this.setSoapyDevices(scan?.devices ?? []);
      }
      if (!scan) return;
      const { devices } = scan;
      status.textContent = devices.length
        ? devices.length + (devices.length === 1 ? " device found." : " devices found.")
        : "No local devices found. Check the connection and device permissions, then scan again.";
    });
  }

  scanAudio() {
    return this.perform(async () => {
      const devices = await this.readCatalog("list_audio_inputs");
      if (!devices) return;
      const select = el("ic7760-audio");
      this.audioInputs = new Set(["default"]);
      const options = [new Option("System default", "default")];
      for (const [id, label] of devices) {
        if (!id.trim() || this.audioInputs.has(id)) continue;
        this.audioInputs.add(id);
        options.push(new Option(label, id));
      }
      const id = select.value || this.initialAudio;
      this.initialAudio = null;
      const selected = this.audioInputs.has(id) ? id : "";
      replaceDevices(select, options, selected, "Choose an audio input");
      if (!selected) setValue("ic7760-channel", 0);
    });
  }

  async selectSource() {
    const type = el("kind").value;
    if (!type || !this.deviceReady(type)) return;
    const selected = await this.perform(async () => {
      let selection;
      if (type === "file") selection = { type, configPath: el("config").value.trim() };
      else if (type === "rtlTcp") {
        const profile = el("profile").value;
        selection = { type, endpoint: el("endpoint").value.trim(), profile,
          converterOffsetHz: profile === "converter" ? number("converter") : 0 };
      } else if (type === "webSdr") {
        if (!this.webSdrConfirmed()) return;
        selection = { type, url: receiverUrl(this.webSdrConsent, el("websdr-password").value), password: el("websdr-password").value || null,
          optedIn: true };
        const extraSlices = [2, 3].filter(id => el(`websdr-url-${id}`).value.trim()).map(id => ({
          url: receiverUrl(el(`websdr-url-${id}`).value, ""), mode: el(`websdr-mode-${id}`).value,
        }));
        if (extraSlices.length) {
          selection.extraSlices = extraSlices;
          selection.allowSharedReceiver = el("websdr-shared").checked;
        }
      } else if (this.sourceManifests.some(manifest => manifest.id === type && manifest.genericSettings)) {
        let settings;
        try { settings = JSON.parse(el("driver-settings").value); }
        catch { throw new Error("Invalid driver settings. Enter valid JSON."); }
        selection = { type: "driver", driver: type, settings, rateHz: number("driver-rate"), centerHz: number("driver-center") };
      } else if (type === "ic7760") {
        selection = { type, port: el("ic7760-port").value.trim(), virtualPort: el("ic7760-virtual-port").value,
          baud: number("ic7760-baud"), address: parseInt(el("ic7760-address").value, 16), pttMethod: el("ic7760-keying").value,
          audioDevice: el("ic7760-audio").value, audioChannel: number("ic7760-channel"), receiver: el("ic7760-receiver").value };
      } else {
        selection = { type, id: el("device").value, channel: number("channel") };
      }
      // A settings poll can refresh the input picker while the receiver form still has older edits.
      const expectedRevision = type === "ic7760" ? this.preferences.snapshot?.revision ?? this.revision : this.revision;
      const state = await this.invoke("select_source", { selection, expectedRevision });
      this.render(state);
      this.loadReceiver(this.getState());
      el("source-picker").open = false;
      await this.preferences.refresh(true);
    });
    if (selected && el("drawer").open) el("offset-input").focus();
  }

  async applyReceiver() {
    const applied = await this.perform(async () => {
      const mode = el("gain-mode").value;
      const gain = ["file", "webSdr", "driver", "ic7760"].includes(this.getState().requested.source) ? null
        : mode === "manual" ? { manualDb: number("gain-input") } : mode;
      const receiver = { rateHz: number("rate-input"), centerHz: number("center-input"),
        offsetHz: number("offset-input"), gain };
      const fallback = el("fallback").value.trim() || null;
      const state = await this.invoke("set_receiver", { receiver, fallback, expectedRevision: this.revision });
      this.render(state);
      this.loadReceiver(this.getState());
      await this.preferences.refresh(true);
    });
    if (applied) el("drawer").close();
  }
}
