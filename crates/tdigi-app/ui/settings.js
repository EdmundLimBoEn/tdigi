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

function audioInput(kind) {
  if (kind === "ic7760") return "ic7760-audio";
  if (kind === "usbAudio" || kind === "usbIq") return "usb-device";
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
    this.driverDrafts = new Map();
    this.editingDriver = null;
    this.soapyDevices = null;
    this.audioInputs = {};
    this.initialAudio = {};
    this.savedUsb = null;
    this.savedInput = null;
    this.radioDefaults = Object.fromEntries(["port", "baud", "address", "keying", "receiver", "virtual-port", "channel"]
      .map(name => [name, el("ic7760-" + name).value]));
    this.scanRevision = 0;
    this.preferences = new StationPreferences(invoke, action => this.perform(action), (snapshot, rebuild) => {
      const source = snapshot.settings?.source;
      const audio = audioInput(this.getState()?.requested?.source) || audioInput(source?.type === "driver" ? source.driver : source?.type);
      onPreferences?.(snapshot, rebuild && (!audio || snapshot.revision >= this.revision));
      if (!this.busy && el("drawer").open && audioInput(el("kind").value)) this.refresh();
    });
    this.qrz = new QrzSettings(invoke);
    this.pollTimer = null;

    el("panes").onclick = () => this.open("panes");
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
      if (el("drawer").open) return;
      this.scanRevision++;
      clearInterval(this.pollTimer);
      this.pollTimer = null;
      this.opener?.focus();
      if (document.activeElement !== this.opener) el("settings").focus();
    });
    const tci = write => this.perform(async () => {
      const sessionId = this.getState().sessionId;
      const [hz, mode] = await this.invoke("tci_cat", {
        sessionId, frequency: write && el("tci-frequency").value ? number("tci-frequency") : null,
        modulation: write && el("tci-modulation").value || null,
      });
      if (this.getState()?.sessionId === sessionId) el("tci-state").textContent = hz + " Hz · " + mode;
    });
    el("tci-read").onclick = () => tci(false);
    el("tci-cat").onsubmit = event => { event.preventDefault(); void tci(true); };
    el("kind").onchange = () => {
      this.scanRevision++;
      this.refresh();
    };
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
    el("ic7760-scope").onchange = () => {
      const scope = el("ic7760-scope").value === "radio";
      el("ic7760-keying").disabled = scope;
      el("ic7760-scope-help").hidden = !scope;
    };
    el("ic7760-audio").onchange = () => { setValue("ic7760-channel", 0); this.refresh(); };
    el("native-port").onfocus = el("ic7760-port").onfocus = async () => {
      const ports = await this.invoke("list_serial_ports");
      el("serial-ports").replaceChildren(...ports.map(port => new Option(port, port)));
    };
    el("ic7760-audio-scan").onclick = () => this.scanAudio("ic7760-audio");
    el("usb-scan").onclick = () => this.scanAudio("usb-device");
    el("g90-detect").onclick = () => this.scanAudio("usb-device", true);
    el("usb-device").onchange = () => this.refresh();
    let editableRate = null;
    el("usb-channel").onchange = () => {
      const iq = el("usb-channel").value === "iq";
      el("usb-swap").disabled = !iq;
      if (!iq) el("usb-swap").checked = false;
      const rate = el("usb-rate");
      rate.readOnly = iq && el("usb-radio").value === "kx3";
      if (rate.readOnly) {
        editableRate ??= rate.value;
        rate.value = 48000;
      } else if (editableRate !== null) {
        rate.value = editableRate;
        editableRate = null;
      }
    };
    el("usb-radio").onchange = (event) => {
      const model = el("usb-radio").value;
      const g90 = model === "xiegu-g90";
      el("g90-setup").hidden = !g90;
      el("native-advice").hidden = g90;
      el("native-baud").readOnly = g90;
      el("usb-channel").disabled = g90;
      if (g90) el("usb-channel").value = "mono";
      const address = {"xiegu-g90":"88", ic705:"A4", ic7300:"94", ic7610:"98", ic9700:"A2", ic905:"AC"}[model];
      el("native-cat").hidden = el("native-cat").disabled = !model;
      el("native-icom").hidden = el("native-address").disabled = !address;
      el("native-address").value = address ?? "";
      el("native-baud").value = address ? 19200 : model.startsWith("ts") ? 115200 : 38400;
      el("native-route").textContent = g90
        ? "Check the detected pair or choose the audio input and CAT port manually for CE-19."
        : model === "kx3"
        ? "ACC1 for CAT. Use PHONES for audio or RX I/Q into a 48000 Hz stereo line input."
        : "Select the radio’s USB audio input and match the CAT baud rate.";
      el("network-cat").hidden = !!model;
      el("usb-cat-kind").disabled = !!model;
      el("usb-cat").disabled = !!model || !el("usb-cat-kind").value;
      el("usb-center").readOnly = !!model || !!el("usb-cat").value.trim();
      const audioOnly = !!model && model !== "kx3";
      el("usb-iq").disabled = audioOnly;
      if (audioOnly && el("usb-channel").value === "iq") el("usb-channel").value = "mono";
      el("usb-channel").onchange();
      el("g90-match").textContent = "";
      if (g90 && event) {
        setValue("native-port", "");
        setValue("usb-device", "");
        this.initialAudio["usb-device"] = null;
        setValue("usb-rate", 48000);
        return this.scanAudio("usb-device", true);
      }
    };
    el("usb-cat-kind").onchange = () => {
      const kind = el("usb-cat-kind").value;
      el("usb-cat").disabled = !kind;
      el("usb-cat").value = kind === "flrig" ? "127.0.0.1:12345" : kind ? "127.0.0.1:4532" : "";
      el("usb-center").readOnly = !!kind || !!el("usb-radio").value;
    };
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

  async open(tab = "general", opener = el(tab === "panes" ? "panes" : "settings")) {
    const state = this.getState();
    if (!state) return;
    this.showError(null);
    this.loadReceiver(state);
    el("source-picker").open = tab === "receiver" || !state.requested;
    this.refresh();
    this.preferences.draft = null;
    this.opener = opener;
    clearInterval(this.pollTimer);
    this.preferences.tab(tab);
    el("drawer").showModal();
    el("tab-" + tab).focus();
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

  restoreAudio(input, id) {
    if (this.audioInputs[input]?.has(id)) {
      setValue(input, id);
      return;
    }
    this.audioInputs[input] = null;
    this.initialAudio[input] = id;
    const selected = id === "default" ? id : "";
    replaceDevices(el(input), [new Option("System default", "default")], selected, "Choose an audio input");
  }

  restoreInput() {
    const snapshot = this.preferences.snapshot;
    const saved = snapshot?.settings?.source;
    const state = this.getState();
    const active = audioInput(state?.requested?.source);
    const usb = saved?.type === "driver" && saved.driver === "usbAudio" ? saved : null;
    if (!state || (snapshot?.revision ?? this.revision) !== state.configRevision ||
        (active === "ic7760-audio" && saved?.type !== "ic7760") || (active === "usb-device" && !usb)) {
      if (active && !this.savedInput && !this.savedUsb && !this.audioInputs[active] && el(active).value) {
        this.restoreAudio(active, null);
      }
      return false;
    }
    this.restoreUsb(usb);
    this.restoreRadio(saved?.type === "ic7760" ? saved : null);
    return true;
  }

  restoreUsb(usb) {
    const previous = this.savedUsb;
    this.savedUsb = usb;
    if (usb && (usb.rate !== previous?.rate || usb.freq_hz !== previous?.freq_hz ||
        ["device", "channel", "swap", "rigctld", "flrig"].some(key => usb.settings[key] !== previous?.settings[key]) ||
        ["model", "port", "address", "baud"].some(key => usb.settings.native?.[key] !== previous?.settings.native?.[key]))) {
      this.restoreAudio("usb-device", usb.settings.device);
      setValue("usb-rate", usb.rate);
      setValue("usb-center", usb.freq_hz);
      setValue("usb-channel", usb.settings.channel);
      el("usb-swap").checked = !!usb.settings.swap;
      const { native, flrig, rigctld } = usb.settings;
      setValue("usb-cat-kind", flrig ? "flrig" : rigctld ? "rigctld" : "");
      setValue("usb-cat", flrig ?? rigctld);
      setValue("usb-radio", native?.model);
      el("usb-radio").onchange();
      setValue("native-port", native?.port);
      if (native) {
        if (native.baud != null) setValue("native-baud", native.baud);
        if (native.address != null) setValue("native-address", native.address.toString(16).padStart(2, "0").toUpperCase());
      }
    }
  }

  restoreRadio(input) {
    // Preserve edits across station-only polls, but never carry keying or audio
    // choices over to a different saved receiver.
    if (!input && !this.savedInput) return;
    if (input && this.savedInput && ["port", "baud", "address", "ptt_method", "virtual_port", "receiver", "audio_device", "audio_channel", "radio_scope"]
      .every(key => this.savedInput[key] === input[key])) return;
    this.savedInput = input;
    setValue("ic7760-scope", input?.radio_scope ? "radio" : "off");
    el("ic7760-scope").onchange();
    const values = {
      port: input?.port, baud: input?.baud, address: input?.address?.toString(16).toUpperCase().padStart(2, "0"),
      keying: input?.ptt_method, receiver: input?.receiver, "virtual-port": input?.virtual_port, channel: input?.audio_channel,
    };
    for (const [name, value] of Object.entries(values)) setValue("ic7760-" + name, value ?? this.radioDefaults[name]);
    this.restoreAudio("ic7760-audio", input?.audio_device ?? "default");
  }

  loadReceiver(state) {
    this.revision = state.configRevision;
    this.restoreInput();
    const plan = state.requested;
    setValue("fallback", plan?.decoderFallback);
    el("settings-form").hidden = !plan;
    if (!plan) return;
    el("selected-label").textContent = plan.label;
    this.loadTuning(state);
    const isFile = plan.source === "file";
    const radioControlled = ["ic7760", "ic7760-iq"].includes(plan.source);
    el("center-input").readOnly = isFile || radioControlled || plan.source === "webSdr";
    el("rate-input").readOnly = isFile || radioControlled || plan.source === "webSdr";
    el("gain-fields").hidden = isFile || radioControlled;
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

  loadTuning({ phase, requested, sessionRequested }) {
    const plan = ["webSdr", "ic7760-iq"].includes(requested.source) && phase === "running" && sessionRequested?.source === requested.source
      ? sessionRequested : requested;
    const waiting = plan.source === "ic7760-iq" && phase !== "running";
    el("center-input").placeholder = waiting ? "Main VFO" : "";
    if (number("rate-input") !== plan.rateHz) setValue("rate-input", plan.rateHz);
    if (number("center-input") !== plan.centerHz || number("offset-input") !== plan.offsetHz) {
      setValue("center-input", waiting ? null : plan.centerHz);
      setValue("offset-input", plan.offsetHz);
      this.updateDial();
    }
  }

  updateDial() {
    const hz = el("center-input").value === "" ? NaN : number("center-input") + number("offset-input");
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
    const input = audioInput(kind);
    if (input) {
      if (!this.restoreInput()) return false;
      const id = el(input).value;
      return this.audioInputs[input] ? this.audioInputs[input].has(id) : id === "default";
    }
    return true;
  }

  showDriver(kind) {
    if (kind === this.editingDriver) return;
    const rate = el("driver-rate"), center = el("driver-center"), settings = el("driver-settings");
    if (this.editingDriver) {
      this.driverDrafts.set(this.editingDriver, {rate: rate.value, center: center.value, settings: settings.value});
    }
    this.editingDriver = kind;
    const draft = this.driverDrafts.get(kind);
    rate.value = draft?.rate ?? rate.defaultValue;
    center.value = draft?.center ?? center.defaultValue;
    settings.value = draft?.settings ?? (kind === "tci"
      ? JSON.stringify({ endpoint: "127.0.0.1:50001", receiver: 0, stream: "iq" }) : "");
  }

  updateControls(receiving, commandPending) {
    const state = this.getState();
    const blocked = !state || receiving || commandPending || this.busy;
    const kind = el("kind").value;
    const native = state?.enabledSourceTypes.includes("soapy");
    el("tci-cat").hidden = state?.effective?.readback !== "tci" || state?.phase !== "running";
    el("tci-read").disabled = el("tci-apply").disabled = this.busy || commandPending;
    if (this.tciSession !== state?.sessionId) {
      this.tciSession = state?.sessionId;
      el("tci-state").textContent = el("tci-frequency").value = el("tci-modulation").value = "";
    }
    el("panes").disabled = el("settings").disabled = !state || this.busy;
    el("soapy-unavailable").hidden = native || kind !== "soapy";
    el("kind").disabled = this.busy;
    el("openhpsdr-hint").hidden = kind !== "openhpsdr";
    el("driver-settings").placeholder = kind === "smartsdr"
      ? '{"address":"192.168.1.20:4992","channel":1}' : "";
    const generic = this.sourceManifests.some(manifest => manifest.id === kind && manifest.genericSettings);
    if (generic) this.showDriver(kind);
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
    if ((webSdr || (receiving && state?.requested?.source === "ic7760-iq")) && el("drawer").open && this.revision === state.configRevision) this.loadTuning(state);
    const driver = ["driver", "openhpsdr", "usbAudio", "usbIq", "ic7760-iq"].includes(state?.requested?.source);
    const zeroOffsetOnly = state?.requested?.zeroOffsetOnly === true;
    el("gain-fields").hidden = state?.requested?.source === "file" || webSdr || driver || zeroOffsetOnly;
    el("offset-input").disabled = this.busy || webSdr || zeroOffsetOnly;
    if (zeroOffsetOnly) setValue("offset-input", 0);
    const manual = state?.requested?.source !== "file" && !webSdr && !driver && !zeroOffsetOnly && el("gain-mode").value === "manual";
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

  async readCatalog(command, args) {
    const revision = this.scanRevision;
    const open = el("drawer").open;
    const kind = el("kind").value;
    const current = () => revision === this.scanRevision && el("drawer").open === open && el("kind").value === kind;
    try {
      const catalog = await this.invoke(command, args);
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
    const selected = saved && source?.type === "soapy" && snapshot.revision === this.getState()?.configRevision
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

  scanAudio(input, detect = false) {
    return this.perform(async () => {
      if (detect) el("g90-match").textContent = "Looking for a DE-19…";
      const devices = await this.readCatalog("list_audio_inputs");
      if (!devices) return;
      const select = el(input);
      const ids = new Set(["default"]);
      this.audioInputs[input] = ids;
      const options = [new Option("System default", "default")];
      for (const [id, label] of devices) {
        if (!id.trim() || ids.has(id)) continue;
        ids.add(id);
        options.push(new Option(label, id));
      }
      if (detect) {
        const outputs = (this.preferences.snapshot?.audioDevices ?? []).map(d => [d.id, d.label]);
        const pair = await this.readCatalog("detect_de19", {inputs: devices, outputs});
        if (el("usb-radio").value !== "xiegu-g90" || pair === undefined) return;
        this.preferences.de19 = pair;
        el("g90-match").textContent = pair
          ? "Possible DE-19 found. Check both devices before starting."
          : "No unique DE-19 pair. Choose the audio input and CAT port manually.";
        if (pair) {
          setValue("native-port", pair.port);
          this.initialAudio[input] = pair.input;
          select.value = "";
        }
      }
      const id = select.value || this.initialAudio[input];
      this.initialAudio[input] = null;
      const selected = ids.has(id) ? id : "";
      replaceDevices(select, options, selected, "Choose an audio input");
      if (!selected && input === "ic7760-audio") setValue("ic7760-channel", 0);
    });
  }

  async selectSource() {
    const type = el("kind").value;
    if (this.busy || !type || !this.deviceReady(type)) return;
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
      } else if (type === "usbAudio") {
        const settings = { device: el("usb-device").value, channel: el("usb-channel").value,
          swap: el("usb-swap").checked };
        const model = el("usb-radio").value;
        if (model) {
          settings.native = { model, port: el("native-port").value.trim(), baud: number("native-baud"),
            address: !el("native-address").disabled ? parseInt(el("native-address").value, 16) : null };
        } else {
          const cat = el("usb-cat-kind").value;
          if (cat) settings[cat] = el("usb-cat").value.trim();
        }
        selection = { type, rateHz: number("usb-rate"), centerHz: number("usb-center"), settings };
      } else if (type === "ic7760-iq") {
        selection = { type };
      } else if (type === "ic7760") {
        selection = { type, port: el("ic7760-port").value.trim(), virtualPort: el("ic7760-virtual-port").value,
          baud: number("ic7760-baud"), address: parseInt(el("ic7760-address").value, 16), pttMethod: el("ic7760-keying").value,
          audioDevice: el("ic7760-audio").value, audioChannel: number("ic7760-channel"), receiver: el("ic7760-receiver").value };
        if (el("ic7760-scope").value === "radio") selection.radioScope = true;
      } else {
        selection = { type, id: el("device").value, channel: number("channel") };
      }
      // A settings poll can refresh the input picker while the receiver form still has older edits.
      const expectedRevision = audioInput(type) ? this.preferences.snapshot?.revision ?? this.revision : this.revision;
      const state = await this.invoke("select_source", { selection, expectedRevision });
      this.render(state);
      this.loadReceiver(this.getState());
      el("source-picker").open = false;
      await this.preferences.refresh(true);
    });
    if (selected && el("drawer").open) {
      const offset = el("offset-input");
      (offset.disabled ? el("center-input") : offset).focus();
    }
  }

  async applyReceiver() {
    const applied = await this.perform(async () => {
      const { requested } = this.getState();
      const mode = el("gain-mode").value;
      const gain = ["file", "webSdr", "driver", "openhpsdr", "ic7760", "usbAudio", "usbIq", "ic7760-iq"].includes(requested.source) ? null
        : mode === "manual" ? { manualDb: number("gain-input") } : mode;
      const receiver = requested.source === "webSdr"
        ? { rateHz: requested.rateHz, centerHz: requested.centerHz, offsetHz: requested.offsetHz, gain }
        : { rateHz: number("rate-input"), centerHz: requested.source === "ic7760-iq" ? requested.centerHz : number("center-input"), offsetHz: number("offset-input"), gain };
      const fallback = el("fallback").value.trim() || null;
      const state = await this.invoke("set_receiver", { receiver, fallback, expectedRevision: this.revision });
      this.render(state);
      this.loadReceiver(this.getState());
      await this.preferences.refresh(true);
    });
    if (applied) el("drawer").close();
  }
}
