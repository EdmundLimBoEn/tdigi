import { Spots } from "./spots.js";
import { History } from "./history.js";
import { KiwiSlices } from "./kiwi-slices.js";
import { LOCATION_CONFLICT } from "./qrz.js";
import { active, modeKey, awardQuery, bandFor, canSelectBand, sessionPlan, displayPlan, groupedFreq } from "./modes.js";
import { Feed } from "./feed.js";
import { createAwardRefresh, desktopColors } from "./highlights.js";
import { Scope } from "./spectrum.js";
import { ListenControls } from "./listen.js";
import { ReceiverSettings, settingsShortcut } from "./settings.js";
import { TransmitControls, TX_TEXT } from "./transmit.js";

const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const el = id => document.getElementById(id);
const text = (id, value) => {
  const node = el(id);
  if (node.textContent !== String(value)) node.textContent = value;
};
let state = null, commandPending = false, pending = [], smoke = false, smokeReplay = false, smokeCloseActive = false, smokeSent = false;
let heartbeats = [], records = [], recordWatermark = 0;
let smokeBand = false;
let bandStages = new Set();
let historyFetches = 0;
let observationRunning = false, recovering = false, perfEndpoint, perfSeconds, perfRate, perfStart, perfResult;
const perfEvents = { status: 0, statusBytes: 0, spectrum: 0, spectrumBytes: 0,
  decode: 0, decodeBytes: 0, txStatus: 0 };
const perfCounts = () => ({...perfEvents, feedCalls: feed.renderCalls ?? 0, feedDomRenders: feed.domRenders ?? 0,
  feedRowsBuilt: feed.rowsBuilt ?? 0, drawCalls: scope.drawCalls ?? 0});
let smokeListen = false, smokeListenStarted = false, smokeListenDone = false;
let smokeSettings = false, settingsSource, kiwiPort;
const feed = new Feed(mode => {
  const band = bandFor(bands, sessionPlan(state)?.dialHz);
  if (!band || state.retuning || drawer.busy) return;
  const focus = mode === "JS8Call" ? mode : mode.toUpperCase();
  void runCommand("select_band", { meters: band.meters, focus, expectedRevision: state.configRevision });
}), scope = new Scope();
const history = new History(feed, scope, invoke);
const kiwiSlices = new KiwiSlices(el("kiwi-slices"));
const listener = new ListenControls(scope, invoke, () => state, render);
const spots = new Spots(history, listener, invoke);
const tx = new TransmitControls(invoke, el("tx-state"), el("tx-watchdog"), [el("tx-stop"), el("tx-stop-dialog")]);
el("tx-arm").onclick = async () => {
  if (!state || scope.radioScope) return;
  const mode = state.sessionRequested?.slices?.find(slice => ["FT8", "FT4"].includes(slice.mode)
    && (state.sessionRequested.source !== "openhpsdr" || slice.offsetHz === 0))?.mode;
  if (mode) await tx.arm(state.configRevision, state.sessionId, mode, () => window.confirm(TX_TEXT.licenceConfirmation));
};

for (const id of ["ic705-text", "openhpsdr-message", "tci-message"]) {
  el(id).addEventListener("change", event => {
    void invoke("remember_calls", {message: event.target.value});
  });
}

const messageDialog = el("ic705-message");
el("ic705-cancel").onclick = () => messageDialog.close("cancel");
el("tx-send").onclick = () => {
  const mode = state?.sessionRequested?.slices?.find(slice => ["FT8", "FT4"].includes(slice.mode))?.mode;
  if (!["ic705","xiegu-g90"].includes(state?.effective?.readback) || !mode || !tx.armed) return;
  const request = {expectedRevision:state.configRevision, expectedSessionId:state.sessionId,
    expectedEpoch:tx.requestEpoch, expectedDialHz:state.effective.dialHz, mode};
  el("ic705-prompt").textContent = mode + " standard message · " + mhz(state.effective.dialHz);
  el("ic705-text").value = "";
  messageDialog.returnValue = "";
  messageDialog.onclose = () => {
    if (messageDialog.returnValue === "send") void tx.sendRequest(request, el("ic705-text").value.trim());
  };
  messageDialog.showModal();
  };

el("openhpsdr-send").onsubmit = async event => {
  event.preventDefault();
  const plan = state?.sessionRequested;
  const mode = plan?.slices.find(slice => ["FT8", "FT4"].includes(slice.mode) && slice.offsetHz === 0)?.mode;
  if (plan?.source !== "openhpsdr" || !mode) return;
  await tx.send(state.configRevision, state.sessionId, mode, el("openhpsdr-message").value.trim());
  };

el("tci-send").onclick = async () => {
  if (!state?.effective?.tciTransmit || state.phase !== "running") return;
  const mode = state.sessionRequested?.slices?.find(slice => ["FT8", "FT4"].includes(slice.mode))?.mode;
  if (mode) await tx.send(state.configRevision, state.sessionId, mode, el("tci-message").value.trim());
};

async function pollTx() {
  if (perfEndpoint) perfEvents.txStatus++;
  await tx.refresh();
  el("tx-send").hidden = !tx.armed || !["ic705","xiegu-g90"].includes(state?.effective?.readback);
  setTimeout(pollTx, tx.pollFast ? 500 : 2000);
}
void pollTx();

const awardRefresh = createAwardRefresh(
  () => records,
  eligible => invoke("lookup_awards", {queries: eligible.map(record => awardQuery(record, bands))}),
  matches => feed.setAwards(matches)
);

el("adif-import").onclick = async () => {
  const file = el("adif-file").files[0];
  if (!file || file.size > 64 * 1024 * 1024) { text("adif-status", "Choose an ADIF file up to 64 MB."); return; }
  el("adif-import").disabled = true;
  try {
    await invoke("import_adif", {input: await file.text()});
    text("adif-status", "Log imported.");
    await awardRefresh.refresh();
  } catch (error) {
    const empty = "No contacts found. Check the ADIF file.";
    text("adif-status", error === empty || error === LOCATION_CONFLICT ? error : "Import failed. Check the ADIF file and storage permissions.");
  } finally { el("adif-import").disabled = false; }
};
el("country-import").onclick = async () => {
  const dat = el("country-dat").files[0], csv = el("country-csv").files[0];
  if (!dat || !csv || dat.size > 5000000 || csv.size > 5000000) { text("country-status", "Import failed. Check both country files and the 5 MB limit."); return; }
  el("country-import").disabled = true;
  try {
    await invoke("import_country_files", {dat:await dat.text(), csv:await csv.text()});
    text("country-status", "Country list updated.");
    await awardRefresh.refresh();
  } catch (_) { text("country-status", "Import failed. Check both country files and the 5 MB limit."); }
  finally { el("country-import").disabled = false; }
};

function showError(error) {
  const node = el("error");
  node.hidden = !error;
  node.textContent = error ? (error.message ?? String(error)) : "";
}

const mhz = hz => groupedFreq(hz);
const formatRate = rate => rate.toLocaleString() + " S/s";
const formatSliceCounts = entries => entries.map(([slice, count]) => `${slice} ${count.toLocaleString()}`).join("; ");
function formatGain(gain) {
  if (gain === "auto") return "Auto";
  if (gain === "driverDefault") return "Driver default";
  return gain?.manualDb == null ? "—" : gain.manualDb + " dB";
}

const drawer = new ReceiverSettings(invoke, () => state, render, updateControls, (snapshot,rebuild) => {
  if (rebuild) {
    drawer.revision = snapshot.revision;
    if (state?.configRevision === snapshot.revision && drawer.preferences.activeTab !== "receiver") drawer.loadReceiver(state);
  }
  feed.setPreferences(snapshot);
  updateStation();
});
document.addEventListener("keydown", event => {
  if (event.defaultPrevented || !settingsShortcut(event, navigator.platform)) return;
  event.preventDefault();
  if (!event.repeat && !el("settings").disabled && !document.querySelector("dialog[open]")) {
    void drawer.open("general", document.activeElement === document.body ? el("settings") : document.activeElement);
  }
});
el("spot-settings").onclick = async () => {
  await drawer.open("general", el("spot-settings"));
  if (!el("drawer").open || drawer.preferences.activeTab !== "general") return;
  el("cluster-title").scrollIntoView({block:"center"});
  el("cluster-enabled").focus();
};
for (const id of ["source-picker-shortcut", "setup-source", "setup-audio"]) {
  el(id).onclick = () => drawer.open(id === "setup-audio" ? "audio" : "receiver", el(id));
}
for (const id of ["columns", "decoder-settings"]) el(id).onclick = () => {
  if (el("pane-options").matches(":popover-open")) el("pane-options").hidePopover();
  void drawer.open(id === "columns" ? "advanced" : "panes", el(id === "columns" ? "columns" : "pane-menu"));
  el(id === "columns" ? "decode-columns" : "mode-visibility").scrollIntoView({block:"nearest"});
};
el("pane-options").onbeforetoggle = event => {
  if (event.newState !== "open") return;
  const bounds = el("pane-menu").getBoundingClientRect();
  el("pane-options").style.left = Math.max(8, bounds.right - 175) + "px";
  el("pane-options").style.top = Math.max(8, Math.min(innerHeight - 315, bounds.bottom + 6)) + "px";
};
function updateStation() {
  const settings = drawer.preferences.snapshot?.settings;
  const call = settings && (!state || drawer.preferences.snapshot.revision === state.configRevision)
    ? settings.station.call : sessionPlan(state ?? {})?.stationCall ?? "";
  text("station", call);
  text("own-call", call);
  for (const [rule,id] of [["cq","cq-legend"],["own_call","own-legend"],["new_grid","new-grid-legend"],["new_dxcc","new-dxcc-legend"]]) {
    const legend = el(id);
    const config = settings?.highlights[rule];
    legend.hidden = rule === "own_call" ? !call || config?.enabled === false : config ? !config.enabled : rule !== "cq";
    if (config) {
      const tag = legend.querySelector("b");
      const {fg, bg} = desktopColors(rule, config);
      tag.style.backgroundColor = bg;
      tag.style.color = fg;
    }
  }
}
let preferencesRefreshing = false;
let bands = [], queuedBand = null, inFlightBand = null;
function installBands(presets) {
  bands = presets;
  for (const band of bands) {
    const button = document.createElement("button");
    button.textContent = band.meters + " m";
    button.dataset.meters = band.meters;
    button.onclick = () => { queuedBand = band.meters; updateControls(); void flushBand(); };
    el("bands").append(button);
  }
}

async function flushBand() {
  if (queuedBand == null || commandPending || state?.retuning || drawer.busy || ["starting", "stopping"].includes(state?.phase)) return;
  const meters = queuedBand;
  queuedBand = null;
  if (!canSelectBand(state)) {
    updateControls();
    return;
  }
  inFlightBand = meters;
  await runCommand("select_band", { meters, expectedRevision: state.configRevision });
  if (!state.retuning && inFlightBand === meters) inFlightBand = null;
  updateControls();
}

let recording = false, recordBusy = false;
async function updateRecording(enabled = null) {
  if (recordBusy) return;
  recordBusy = true;
  el("record").disabled = true;
  try {
    const status = await invoke("recording", { enabled, raw: el("record-iq").checked });
    recording = Boolean(status);
    el("record").setAttribute("aria-pressed", String(recording));
    text("record", recording ? "Stop recording" : "Record");
    el("record-time").hidden = !recording;
    if (status) {
      const [seconds, dropped] = status;
      const elapsed = [Math.floor(seconds / 3600), Math.floor(seconds / 60) % 60, seconds % 60]
        .map(n => String(n).padStart(2, "0")).join(":");
      text("record-time", "● " + elapsed + (dropped ? " · " + dropped + " dropped" : ""));
      if (enabled) el("record-iq").checked = false;
    }
  } catch (error) {
    text("record-error", "Recording failed: " + error);
  } finally {
    recordBusy = false;
    el("record").disabled = state?.phase !== "running" && !recording;
  }
}
el("record").onclick = () => {
  text("record-error", "");
  void updateRecording(!recording);
};
// unref lets the Node UI tests exit; browsers return a number, so this is a no-op there.
setInterval(() => { if (recording) void updateRecording(); }, 1000).unref?.();
void updateRecording();

function updateControls() {
  el("record").disabled = recordBusy || (!recording && state?.phase !== "running");
  const receiving = state && active(state);
  for (const id of ["source-picker-shortcut", "setup-source", "setup-audio"]) el(id).disabled = !state || drawer.busy;
  el("start").hidden = Boolean(receiving);
  el("stop").hidden = !receiving;
  el("start").disabled = !state?.requested || receiving || commandPending || drawer.busy;
  el("stop").disabled = !receiving || state.phase === "stopping" || commandPending;
  drawer.updateControls(Boolean(receiving), commandPending);
  const bandsDisabled = drawer.busy || !canSelectBand(state);
  for (const button of el("bands").children) {
    button.disabled = bandsDisabled;
    const pending = Number(button.dataset.meters) === (queuedBand ?? inFlightBand);
    button.classList.toggle("pending", pending);
    button.setAttribute("aria-busy", String(pending));
  }
}

function render(snapshot) {
  if (perfEndpoint) {
    perfEvents.status++;
    perfEvents.statusBytes += JSON.stringify(snapshot).length;
  }
  if (state && snapshot.sequence < state.sequence) return;
  if (state?.sessionId !== snapshot.sessionId) {
    records = [];
    recordWatermark = 0;
    awardRefresh.reset();
  }
  const previousRevision = state?.configRevision;
  state = snapshot;
  if (el("drawer").open && previousRevision !== state.configRevision && drawer.preferences.activeTab !== "receiver") drawer.loadReceiver(state);
  kiwiSlices.update(state);
  const plan = displayPlan(state);
  el("setup").hidden = !!plan;
  document.querySelector("section.scope").hidden = !plan || !el("kiwi-slices").hidden;
  scope.update(state);
  el("tx-arm").hidden = scope.radioScope;
  el("radio-scope-label").hidden = !scope.radioScope;
  for (const id of ["zoom-in", "zoom-out", "scope-full"]) el(id).hidden = scope.radioScope;
  text("metrics-kind", scope.radioScope ? "Scope" : "IQ");
  text("capture-kind", scope.radioScope ? "Audio" : "IQ");
  listener.update(state);
  feed.render(records, state);
  text("phase", state.phase);
  const requested = state.requested;
  const effective = ["idle", "failed"].includes(state.phase) ? null : state.effective;
  const selectedPlan = sessionPlan(state);
  const hasFrequency = plan && (plan.source !== "ic7760-iq" || state.phase === "running");
  text("dial", hasFrequency ? mhz(plan.dialHz) : "—");
  const preferences = drawer.preferences.snapshot;
  const bandPlan = preferences?.settings.receive_plan;
  const showingSavedDial = !effective || effective.dialHz === requested?.dialHz;
  const selectedBand = !hasFrequency ? null : showingSavedDial && bandPlan?.kind === "band" && preferences.revision === state.configRevision &&
      (!state.sessionId || state.sessionRevision === (state.planRevision ?? state.configRevision) || state.phase === "idle")
    ? bands.find(band=>band.meters===bandPlan.meters) : bandFor(bands, plan?.dialHz);
  if (!state.retuning && !commandPending) inFlightBand = null;
  text("band", selectedBand ? selectedBand.meters + " m" : "");
  el("band").hidden = !selectedBand;
  for (const button of el("bands").children) {
    const on = Number(button.dataset.meters) === selectedBand?.meters;
    button.classList.toggle("on", on);
    button.setAttribute("aria-pressed", String(on));
  }
  updateStation();
  const radio = state.sessionRequested;
  const txMode = radio?.slices?.find(slice => ["FT8", "FT4"].includes(slice.mode) && slice.offsetHz === 0)?.mode;
  el("openhpsdr-send").hidden = state.phase !== "running" || radio?.source !== "openhpsdr" || !txMode;
  if (txMode) text("openhpsdr-submit", "Send " + txMode + " once");
  text("center", hasFrequency ? mhz(plan.centerHz) : "—");
  text("rate", plan ? formatRate(plan.rateHz) : "—");
  const gain = formatGain(selectedPlan?.gain);
  text("gain", effective?.gainDb == null ? gain : (selectedPlan?.gain === "auto" ? "Auto · " : "") + effective.gainDb + " dB");
  const sourceNames = { openhpsdr: "OpenHPSDR", usbIq: "Stereo IQ", usbAudio: "USB audio", file: "File replay", rtlTcp: "rtl_tcp", soapy: "SoapySDR", webSdr: "KiwiSDR / Web-888", ic7760: "Icom IC-7760", "ic7760-iq": "IC-7760 Main I/Q" };
  const sourceName = plan => plan?.source === "driver" ? plan.label : sourceNames[plan?.source];
  const label = selectedPlan ? sourceName(selectedPlan) + (["driver", "openhpsdr", "ic7760-iq"].includes(selectedPlan.source) ? "" : " · " + selectedPlan.label) : "Choose source";
  const next = state.phase !== "idle" && state.sessionId && requested && state.sessionRevision !== (state.planRevision ?? state.configRevision)
    ? " · Next: " + sourceName(requested) + " · " + mhz(requested.dialHz) : "";
  const shortDevice = selectedPlan?.label.split(" — ")[0].split(" · RX")[0];
  text("source", scope.radioScope ? "IC-7760 radio scope" : selectedPlan ? (selectedPlan.source === "soapy" ? shortDevice : sourceName(selectedPlan)) : label);
  el("source").title = label + next;
  const receiver = selectedPlan?.source === "soapy" ? shortDevice : plan && sourceName(plan);
  const status = [scope.radioScope ? "IC-7760 · USB audio" : receiver ?? "No source", plan ? formatRate(plan.rateHz) : "— S/s",
    hasFrequency ? "Center " + mhz(plan.centerHz) : "Center —", el("gain").textContent];
  if (state.decodingPaused && state.phase === "running") status.push("Requested settings");
  const failed = Object.entries(state.counters?.slotsFailedBySlice ?? {}).filter(([, count]) => count > 0);
  if (failed.length) status.unshift("Failed slots: " + formatSliceCounts(failed));
  text("receiver-status", plan ? status.join(" · ") : status[0]);
  el("receiver-status").title = el("receiver-status").textContent;
  const isLive = plan && plan.source !== "file" && plan.live !== false;
  el("tci-tx").hidden = !effective?.tciTransmit || state.phase !== "running";
  if (scope.radioScope) {
    text("config-label", "IC-7760 radio display · USB audio decoding · RX only");
  } else if (plan?.source === "ic7760-iq") {
    text("config-label", "Tune Main on the IC-7760. Receive only.");
  } else if (effective?.readback === "tci") {
    text("config-label", "Following TCI receiver");
  } else if (effective?.readback === "flrig") {
    text("config-label", "Following flrig dial and mode");
  } else if (effective?.readback === "xiegu-g90") {
    text("config-label", "Following Xiegu G90 in USB-D · Untested on hardware");
  } else if (["nativeCat","ic705"].includes(effective?.readback)) {
    text("config-label", "Following the radio dial and mode");
  } else if (effective?.readback === "rigctld") {
    text("config-label", "Following rigctld dial and mode");
  } else if (effective?.readback === "driver" && selectedPlan) {
    text("config-label", "Device readback shown above. Requested " + mhz(selectedPlan.centerHz) +
      " center · " + formatRate(selectedPlan.rateHz) + " · " + gain + " gain.");
  } else if (plan?.source === "file") {
    text("config-label", "File capture metadata");
  } else if (isLive) {
    text("config-label", plan.source === "rtlTcp" ? "Requested settings · rtl_tcp has no readback." : "Requested settings");
  } else {
    text("config-label", "");
  }
  text("timing", isLive ? "Live · host UTC offset unmeasured; check NTP." : "");
  text("records", state.decodedRecords.toLocaleString());
  for (const [id, counter] of [
    ["slots", "slotsDecoded"], ["dropped", "slotsDropped"], ["clipped", "clippedSamples"],
    ["captured", "capturedSamples"], ["lost", "droppedSamples"], ["overflows", "overflows"], ["unknown", "unknownGaps"]
  ]) text(id, state.counters?.[counter]?.toLocaleString() ?? "—");
  const cwDrops = Object.entries(state.counters?.cwEventsDropped ?? {}).filter(([, count]) => count > 0);
  const digitalDrops = Object.entries(state.counters?.digitalEventsDropped ?? {}).filter(([, count]) => count > 0);
  const drops = [...cwDrops, ...digitalDrops, ...Object.entries(state.counters?.audioBlocksDroppedBySlice ?? {}).filter(([, count]) => count > 0).map(([slice, count]) => [slice + " audio blocks", count]), ...Object.entries(state.counters?.textEventsDropped ?? {}).filter(([, count]) => count > 0)];
  const audio = state.listen?.audioStats;
  for (const [label, count] of [
    ["Listen underruns", audio?.underrunEvents], ["missing frames", audio?.underruns],
    ["device xruns", audio?.deviceXruns], ["Listen IQ blocks", state.listen?.monitorOverflows],
    ["Listen PCM frames", state.listen?.pcmWriteDrops]
  ]) if (count > 0) drops.push([label, count]);
  el("cw-drops").hidden = !drops.length;
  text("cw-drops", drops.length ? "Dropped live data: " + formatSliceCounts(drops) : "");
  updateControls();
  showError(state.lastError);
  if (!state.retuning && state.phase !== "starting") void flushBand();
  if (!drawer.busy && !preferencesRefreshing && drawer.preferences.snapshot?.revision !== state.configRevision) {
    preferencesRefreshing = true;
    drawer.preferences.refresh().catch(showError).finally(()=>{ preferencesRefreshing=false; });
  }
  observe();
}

function applySnapshot(snapshot) {
  render(snapshot);
  if (state.sessionId !== snapshot.sessionId) return;
  if (recordWatermark > snapshot.sequence) return;
  records = snapshot.records;
  recordWatermark = snapshot.sequence;
  feed.render(records, state, true);
  void awardRefresh.refresh();
  if (snapshot.spectrumHistory?.length) scope.receive(snapshot.spectrumHistory);
  else if (snapshot.spectrum) scope.receive(snapshot.spectrum);
  observe();
}

function decodeDelta(delta) {
  if (perfEndpoint) {
    perfEvents.decode++;
    perfEvents.decodeBytes += JSON.stringify(delta).length;
  }
  const fresh = delta.filter(record => record.sessionId === state.sessionId && record.sequence > recordWatermark);
  if (!fresh.length) return;
  if (fresh[0].ordinal !== (records.at(-1)?.ordinal ?? 0) + 1) {
    recoverHistory();
    return;
  }
  recordWatermark = fresh.at(-1).sequence;
  records = records.concat(fresh).slice(-500);
  feed.render(records, state);
  // A stream of text must not supersede an in-flight lookup for a digital row.
  if (fresh.some(record => awardQuery(record, bands)?.call)) void awardRefresh.onDecode();
  observe();
}

async function recoverHistory() {
  if (recovering) return;
  recovering = true;
  historyFetches++;
  try { applySnapshot(await invoke("get_state")); }
  catch (error) { showError(error); }
  finally {
    recovering = false;
    const events = pending;
    pending = [];
    for (const [handler, payload] of events) handler(payload);
  }
}

function receiveSpectrum(frame) {
  if (perfEndpoint) {
    perfEvents.spectrum++;
    perfEvents.spectrumBytes += JSON.stringify(frame).length;
  }
  scope.receive(frame);
  observe();
}

function observe() {
  const sample = perfEndpoint && !perfResult && state?.phase === "running" && scope.paintedCounts();
  if (sample) {
    const now = performance.now();
    if (!perfStart) perfStart = { now, ...sample, counts: perfCounts() };
    const seconds = (now - perfStart.now) / 1000;
    if (seconds >= perfSeconds) {
      perfResult = { seconds, produced: sample.produced - perfStart.produced,
        delivered: sample.delivered - perfStart.delivered, drawn: sample.drawn - perfStart.drawn,
        events: Object.fromEntries(Object.entries(perfCounts()).map(([key, value]) => [key, value - perfStart.counts[key]])) };
    }
  }
  if (perfEndpoint && !perfResult) return;
  if (smokeListen && !smokeListenDone) {
    if (!smokeListenStarted) {
      smokeListenStarted = true;
      listenGestureChecks().then(() => {
        smokeListenDone = true;
        observe();
      }).catch(showError);
    }
    return;
  }
  if (smokeSettings || (kiwiPort && !records.length)) return;
  if (!smoke || smokeSent || heartbeats.length < 2 || !state || (smokeBand ? state.phase !== "idle" || !bandStages.has("stopped") : (smokeCloseActive || perfEndpoint || kiwiPort) ? state.phase !== "running" : active(state)) || (smokeReplay && state.sessionId === 0)) return;
  if (observationRunning || records.length !== Math.min(state.decodedRecords, 500)
      || (state.spectrumSequence && scope.needsRecovery(state))) return;
  smokeSent = true;
  observationRunning = true;
  requestAnimationFrame(() => requestAnimationFrame(async () => {
    try {
      const node = el("heartbeat");
      if (!node.getClientRects().length || !el("swl").getClientRects().length) throw new Error("Smoke elements not visible");
      const spectrum = scope.observe();
      const flatSpectrum = smokeReplay && state.phase === "finished" &&
        state.effective?.rateHz === 2048000 && spectrum.rows >= 80 ? scope.flatMutation() : null;
      let regression = null, heightResize = null;
      if (smokeReplay && !smokeCloseActive && state.phase === "finished" && records.length === 2) {
        regression = await completedReplayChecks();
      } else if (smokeReplay && state.phase === "finished" && state.spectrumProduced === 1) {
        heightResize = await resizeWaterfallHeight();
      }
      let replayClickIgnored = null;
      if (smokeReplay && smokeCloseActive && state.phase === "running") {
        const revision = state.configRevision, session = state.sessionId;
        el("bands").querySelector('[data-meters="40"]').click();
        await paint();
        const snapshot = await invoke("get_state");
        replayClickIgnored = snapshot.configRevision === revision && snapshot.sessionId === session &&
          snapshot.effective?.dialHz === state.effective?.dialHz;
      }
      const historyCheck = smokeReplay && state.phase === "finished" && records.length === 4 &&
        records.some(r => r.mode === "FT8") && records.some(r => r.mode === "FT4") ? observeHistory() : null;
      smokeSent = await invoke("smoke_observed", { observation: {
        heartbeats: [...heartbeats], phase: el("phase").textContent, banner: el("swl").textContent,
        error: el("error").hidden ? null : el("error").textContent,
        rows: feed.observe(), spectrum, flatSpectrum, regression, heightResize, performance: perfResult ?? null, layout: { ...observeLayout(), replayClickIgnored, historyCheck },
        compactNumeric: innerWidth === 1024 ? compactNumericCheck() : null
      }});
    } catch (error) { showError(error); smokeSent = false; }
    finally { observationRunning = false; }
  }));
}

function txControls() {
  return [...document.querySelectorAll("button, input, select, textarea, [role=button]")].filter(node => {
    const associated = [...(node.labels ?? [])].map(label => label.textContent);
    for (const id of (node.getAttribute("aria-labelledby") ?? "").split(/\s+/)) {
      if (id) associated.push(el(id)?.textContent);
    }
    return /\b(?:TX|Tune|PTT|Transmit)\b/i.test([
      node.textContent, node.value, node.id, node.title, node.getAttribute("aria-label"), ...associated
    ].join(" "));
  });
}

function observeHistory() {
  const rows = () => [...el("combined").querySelectorAll(".row")];
  const messages = () => rows().map(row => row.querySelector(".message").textContent);
  const order = messages();
  rows()[1].dispatchEvent(new KeyboardEvent("keydown", {key:"Enter", bubbles:true}));
  const station = el("inspector").querySelector("strong")?.textContent;
  const marker = el("signal").hidden ? null : el("signal").textContent;
  el("inspector").querySelector("button")?.click();
  const jump = el("combined").querySelector('[aria-selected=true] .message')?.textContent;
  const ft8 = feed.history.buttons.get("ft8");
  el("pane-menu").click();
  const menu = ft8.check.getClientRects().length > 0;
  ft8.check.click();
  const hidden = messages();
  ft8.check.click();
  const single = [...el("panels").querySelectorAll(".pane .row")].filter(row => row.getClientRects().length).map(row => row.dataset.mode);
  el("pane-menu").click();
  el("all-modes").click();
  el("filter").value = "cq";
  el("filter").dispatchEvent(new Event("change"));
  const cq = messages();
  el("filter").value = "all";
  el("filter").dispatchEvent(new Event("change"));
  rows()[0].click();
  return {order, station, marker, jump, menu, hidden, single, cq, restored:messages()};
}

function compactNumericCheck() {
  const modes = ["FT8", "FT4", "JS8Call", "Olivia", "RTTY", "CW"];
  const sample = modes.map((mode, sequence) => ({
    sessionId: state.sessionId, sequence, mode, slotUtc: "2026-12-04T16:00:15Z",
    dialHz: 14074000, dfHz: mode === "CW" ? 700 : ["RTTY", "Olivia"].includes(mode) ? 1500 : 2200,
    snrDb: mode === "CW" ? null : -24, dtS: mode === "CW" ? null : -0.2, message: "CQ"
  }));
  const plan = { ...state.sessionRequested, source: "file", slices: modes.map(mode => ({
    name: mode, mode, offsetHz: 14074000 - state.effective.centerHz, decoder: "test", decoderAvailable: true
  })) };
  feed.render(sample, { ...state, sessionRequested: plan }, true);
  try {
    return { width: innerWidth, panels: [...el("combined").querySelectorAll(".row")].map(row => ({
      mode: row.dataset.mode,
      cells: [...row.querySelectorAll("td.utc, td.sgt, td.db, td.dt, td.fr")].filter(cell => cell.getClientRects().length).map(cell => {
        const range = document.createRange();
        range.selectNodeContents(cell);
        const style = getComputedStyle(cell);
        const available = cell.clientWidth - parseFloat(style.paddingLeft) - parseFloat(style.paddingRight);
        return { text: cell.textContent, fits: range.getBoundingClientRect().width <= available + 0.5 };
      })
    })) };
  } finally {
    feed.render(records, state, true);
  }
}

function observeLayout() {
  const visible = node => Boolean(node.getClientRects().length);
  return {
    panels: [...feed.panels.values()].filter(({pane}) => visible(feed.history.buttons.get(modeKey(pane.dataset.mode)).button)).map(({pane}) => ({
      mode: pane.dataset.mode, slices: pane.dataset.slices, active: pane.dataset.active,
      meta: pane.querySelector(".meta").textContent,
      headers: [...el("combined").querySelectorAll("table thead th[scope=col]")].filter(visible).map(th => th.textContent),
      rows: [...el("combined").querySelectorAll(".row")].filter(row => row.dataset.mode === pane.dataset.mode).map(row => {
        const dt = row.querySelector(".dt");
        return {
          mode: row.dataset.mode, utc: row.children[0].textContent,
          sgt: row.querySelector(".sgt")?.textContent ?? "",
          message: row.querySelector(".message").textContent, cq: row.classList.contains("cq"),
          dtFits: !dt || dt.scrollWidth <= dt.clientWidth
        };
      })
    })),
    markers: [...el("markers").children].filter(visible).map(marker => ({
      name: marker.dataset.slice, mode: marker.dataset.mode, dialHz: Number(marker.dataset.dial),
      fraction: (marker.getBoundingClientRect().left - el("markers").getBoundingClientRect().left) / el("markers").clientWidth,
      label: [...el("bandmap").children].find(label => label.dataset.slice === marker.dataset.slice && visible(label))?.textContent
    })),
    bands: [...el("bands").children].filter(visible).map(button => {
      const r = button.getBoundingClientRect(), x = r.x + r.width / 2, y = r.y + r.height / 2;
      const points = [[x,y], [r.left + 1,y], [r.right - 1,y], [x,r.top + 1], [x,r.bottom - 1]];
      const css = getComputedStyle(button);
      return { name: button.textContent, selected: button.getAttribute("aria-pressed") === "true", disabled: button.disabled,
        hovered: button.matches(":hover"), x, y, bottom: r.bottom, background: css.backgroundColor, shadow: css.boxShadow,
        hits: points.every(([px, py]) => document.elementFromPoint(px,py)?.closest("button") === button) };
    }),
    stop: (() => {
      const button = el("stop"), r = button.getBoundingClientRect();
      return { x: r.x + r.width / 2, y: r.y + r.height / 2, disabled: button.disabled };
    })(),
    dial: el("dial").textContent,
    txState: el("tx-state").textContent,
    txWatchdog: el("tx-watchdog").textContent,
    status: document.querySelector(".statusbar").innerText,
    gridColumns: getComputedStyle(document.querySelector("main")).gridTemplateColumns,
    txControls: txControls().map(node => node.outerHTML)
  };
}

async function observeBandSwitch() {
  if (smokeBand && bandStages.has("switched") && state?.phase === "idle" &&
      bandFor(bands, state.requested?.dialHz)?.meters === 20 && !bandStages.has("stopped")) {
    bandStages.add("stopped");
    const fetches = historyFetches;
    const firstHeartbeat = heartbeats.at(-1);
    while (heartbeats.at(-1) < firstHeartbeat + 3) await paint();
    await invoke("smoke_band_state", { stage: "stopped", layout: { ...observeLayout(), historyFetches: historyFetches - fetches } });
    return;
  }
  if (!smokeBand || state?.phase !== "running" || state.retuning || !scope.frame ||
      scope.frame.centerHz !== state.effective?.centerHz) return;
  const layout = observeLayout();
  const selected = layout.bands.find(b => b.selected);
  const hovered = layout.bands.find(b => b.hovered);
  const stage = selected?.name === "40 m" ? "switched" :
    hovered?.name === "40 m" ? "hover" : "selected";
  if (bandStages.has(stage) || !layout.markers.some(marker => marker.dialHz === state.effective?.dialHz)) return;
  bandStages.add(stage);
  await paint();
  const painted = observeLayout();
  if (state.phase !== "running" || state.retuning ||
      painted.bands.find(b => b.selected)?.name !== selected?.name ||
      painted.dial !== layout.dial ||
      !painted.markers.some(marker => marker.dialHz === state.effective?.dialHz)) {
    bandStages.delete(stage);
    return;
  }
  await invoke("smoke_band_state", { stage, layout: painted });
}

function heartbeat(payload) {
  void spots.refresh();
  el("heartbeat").dataset.sequence = String(payload.sequence);
  el("heartbeat").classList.add("connected");
  el("heartbeat").title = "Backend · #" + payload.sequence;
  el("heartbeat").setAttribute("aria-label", el("heartbeat").title);
  const date = new Date(payload.utc);
  const format = timeZone => new Intl.DateTimeFormat("en-GB", { timeZone, hour: "2-digit", minute: "2-digit", hourCycle: "h23" }).format(date);
  text("utc", "UTC " + format("UTC"));
  text("sgt", "SGT " + format("Asia/Singapore"));
  requestAnimationFrame(() => {
    const observed = Number(el("heartbeat").dataset.sequence);
    if (Number.isInteger(observed) && observed > (heartbeats.at(-1) ?? 0)) {
      heartbeats = [...heartbeats.slice(-1), observed];
      if (state && ((records.at(-1)?.ordinal ?? 0) < state.decodedRecords ||
          (!active(state) && scope.needsRecovery(state)))) recoverHistory();
      observe();
      observeBandSwitch().catch(showError);
    }
  });
}

async function runCommand(command, args) {
  if (commandPending) return;
  commandPending = true;
  updateControls();
  try { render(await invoke(command, args)); }
  catch (error) { showError(error); }
  finally { commandPending = false; updateControls(); void flushBand(); }
}

scope.canvas.onclick = event => {
  if (state?.phase !== "running" || event.button !== 0) return;
  const request = scope.radioTune(event.clientX);
  if (request) void runCommand("tune_radio_scope", request);
};

el("start").onclick = () => runCommand("start", {
  expectedRevision: state.configRevision, fallback: state.requested?.decoderFallback ?? null
});
el("stop").onclick = () => runCommand("stop", { sessionId: state.sessionId });

const paint = () => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));

// These are actual DOM events in the Tauri webview. The final handle drag
// is driven by trusted X11 pointer events so pointer capture is exercised.
async function waitFor(predicate, description) {
  const deadline = performance.now() + 10000;
  while (performance.now() < deadline) {
    if (predicate()) {
      await paint();
      if (predicate()) return;
    }
    await new Promise(resolve => setTimeout(resolve, 25));
  }
  throw new Error("Gesture timeout: " + description);
}

function listenObservation(extra = {}) {
  const axis = el("axis").dataset;
  const overlay = el("listen-overlay").dataset;
  const handle = el("listen-high-handle").getBoundingClientRect();
  const plot = document.querySelector(".scope-plot").getBoundingClientRect();
  const marker = el("listen-marker").getBoundingClientRect();
  const passband = el("listen-passband").getBoundingClientRect();
  return {
    lowHz: Number(axis.lowHz), highHz: Number(axis.highHz), binHz: Number(axis.binHz), rows: scope.rows,
    viewRevision: Number(axis.viewRevision), rfEpoch: Number(axis.rfEpoch), frameId: Number(scope.canvas.dataset.frameId),
    dialHz: Number(overlay.dialHz), filterLowHz: Number(overlay.lowHz), filterHighHz: Number(overlay.highHz),
    vfoRevision: Number(overlay.revision), passbandWidth: passband.width, plotWidth: plot.width,
    appliedPhase: state.listen?.phase, observedFrames: state.listen?.audioStats?.observedFrames,
    observedPeak: state.listen?.audioStats?.observedPeak,
    marker: {x: marker.left + marker.width / 2, y: marker.top + marker.height / 2},
    handle: {x: handle.left + handle.width / 2, y: handle.top + handle.height / 2},
    ...extra
  };
}

async function screenshotCheckpoint(stage, extra, eligible = () => true) {
  const deadline = performance.now() + 15000;
  while (performance.now() < deadline) {
    // Monitor loss may reset a PCM epoch between paint and IPC. Offer a
    // fresh observation each time; the backend only persists a matching
    // applied revision with enough observed audio.
    if (eligible() && await invoke("smoke_listen_checkpoint", {stage, observation: listenObservation(extra)})) return;
    await new Promise(resolve => setTimeout(resolve, 75));
  }
  throw new Error("Screenshot timeout: " + stage);
}

function pointerGesture(from, to = from) {
  const rect = scope.canvas.getBoundingClientRect();
  const event = (type, fraction) => scope.canvas.dispatchEvent(new PointerEvent(type, {
    bubbles: true, cancelable: true, pointerId: 91, pointerType: "mouse", button: 0,
    clientX: rect.left + rect.width * fraction, clientY: rect.top + 20
  }));
  event("pointerdown", from);
  if (from !== to) event("pointermove", to);
  event("pointerup", to);
}

async function listenGestureChecks() {
  const selectMode = async mode => {
    const control = el("listen-mode");
    control.value = mode;
    control.dispatchEvent(new Event("change", {bubbles: true}));
    await waitFor(() => state.listen.plan.mode === mode && !listener.listenCommands.busy, mode + " filter");
  };
  await selectMode("CW");
  const full = listenObservation();
  await screenshotCheckpoint("full", {});
  await waitFor(() => !listener.drag && !listener.listenCommands.busy && state.listen.plan.dialHz !== full.dialHz, "trusted full-span CW marker drag");
  const dragged = listenObservation();
  if (dragged.filterHighHz !== full.filterHighHz || dragged.filterLowHz !== full.filterLowHz || dragged.viewRevision !== full.viewRevision) throw new Error("CW marker drag changed the passband or viewport");
  await selectMode("USB");
  const rect = scope.canvas.getBoundingClientRect();
  const anchorFraction = .6;
  const x = rect.left + rect.width * anchorFraction;
  const axis = el("axis").getBoundingClientRect();
  const y = axis.top + axis.height / 2;
  const wheel = (clientY, deltaY) => scope.canvas.dispatchEvent(new WheelEvent("wheel", {
    bubbles: true, cancelable: true, deltaY, clientX: x, clientY
  }));
  // Keep the event target on the plot as the cursor crosses into a number.
  const beforeStep = listenObservation();
  wheel(y, -100);
  await waitFor(() => state.listen.plan.dialHz !== beforeStep.dialHz && !listener.listenCommands.busy, "scale tuning");
  const stepped = listenObservation();
  const waitView = revision => waitFor(() => scope.frame?.viewRevision > revision
    && Number(el("axis").dataset.viewRevision) === scope.frame.viewRevision
    && scope.drawn === scope.frame.sequence && !listener.viewCommands.busy, "zoom frame");
  window.__tdigiNativePinch(0, 1, x, y);
  window.__tdigiNativePinch(1, 2, x + 30, y);
  window.__tdigiNativePinch(2, 2, x + 30, y);
  await waitView(stepped.viewRevision);
  const pinched = listenObservation();
  wheel(rect.top + 20, -200);
  await waitView(pinched.viewRevision);
  const zoomed = listenObservation();
  pointerGesture(.5, .55);
  await waitFor(() => scope.frame?.viewRevision > zoomed.viewRevision && Number(el("axis").dataset.viewRevision) === scope.frame.viewRevision
    && scope.drawn === scope.frame.sequence && !listener.viewCommands.busy, "pan frame");
  const panned = listenObservation();
  const clickFraction = .55;
  const expectedTuneHz = panned.lowHz + clickFraction * (panned.highHz - panned.lowHz);
  const revision = state.listen.revision;
  pointerGesture(clickFraction);
  await waitFor(() => state.listen.revision > revision && !listener.listenCommands.busy
    && Number(el("listen-overlay").dataset.dialHz) === state.listen.plan.dialHz, "click tune");

  // The headless sink is the same playback boundary as CPAL. Disable AGC
  // so the admitted RF tone raises the measured audio peak predictably.
  if (el("listen-controls").hidden) el("listen-settings").click();
  if (state.listen.plan.agc) {
    el("listen-agc").checked = false;
    el("listen-agc").dispatchEvent(new Event("change", {bubbles: true}));
    await waitFor(() => !state.listen.plan.agc && !listener.listenCommands.busy, "AGC disabled");
  }
  if (!state.listen.enabled) el("listen-toggle").click();
  const appliedAudio = () => state.listen.enabled && state.listen.phase === "listening"
    && state.listen.audioStats?.observedFrames >= 4800
    && Number.isFinite(state.listen.audioStats?.observedPeak)
    && state.listen.audioStats.observedPeak > 0 && !listener.listenCommands.busy;
  await waitFor(appliedAudio, "applied audio branch");
  const beforeDrag = listenObservation();
  await screenshotCheckpoint("zoom", {anchorFraction, dragged, beforeStep, stepped, pinched, zoomed, panned, clickFraction, expectedTuneHz});
  const filterApplied = () => appliedAudio() && !listener.drag && state.listen.revision > beforeDrag.vfoRevision
    && state.listen.plan.highHz !== beforeDrag.filterHighHz
    && state.listen.audioStats.observedPeak > 2.5 * beforeDrag.observedPeak;
  await waitFor(filterApplied, "trusted passband drag admitting RF tone");
  await screenshotCheckpoint("filter", {}, filterApplied);
}

async function resizeWaterfallHeight() {
  const height = scope.canvas.style.height;
  scope.canvas.style.height = Math.max(1, Math.floor(scope.canvas.clientHeight / 3)) + "px";
  await paint();
  const shorter = scope.observe();
  scope.canvas.style.height = height;
  await paint();
  return { shorter, restored: scope.observe() };
}

async function completedReplayChecks() {
  const hiddenTune = document.createElement("input");
  hiddenTune.type = "button";
  hiddenTune.value = "Tune";
  hiddenTune.hidden = true;
  document.body.append(hiddenTune);
  const hiddenTuneRejected = txControls().includes(hiddenTune);
  hiddenTune.remove();
  const before = scope.observe();
  const width = scope.canvas.style.width;
  scope.canvas.style.width = "75%";
  await paint();
  const resized = scope.observe();
  scope.canvas.style.width = width;
  await paint();
  await drawer.open();
  const dialog = el("drawer");
  const controls = drawer.focusable();
  const first = controls[0], last = controls.at(-1);
  last.focus();
  last.dispatchEvent(new KeyboardEvent("keydown", { key: "Tab", bubbles: true, cancelable: true }));
  const tabForward = document.activeElement === first;
  first.focus();
  first.dispatchEvent(new KeyboardEvent("keydown", { key: "Tab", shiftKey: true, bubbles: true, cancelable: true }));
  const tabBackward = document.activeElement === last;
  dialog.close();
  const selected = await invoke("select_source", { selection: { type: "rtlTcp", endpoint: "127.0.0.1:1234", profile: "tuner" }, expectedRevision: state.configRevision });
  render(selected);
  el("bands").querySelector('[data-meters="40"]').click();
  while (commandPending) await paint();
  await paint();
  return { before, resized, tabForward, tabBackward, hiddenTuneRejected, status: el("receiver-status").textContent,
    source: el("source").title, after: scope.observe() };
}

async function settingsCheckpoint(stage, observation = {}) {
  await paint();
  const preferences = await invoke("get_settings");
  const deadline = performance.now() + 20000;
  while (performance.now() < deadline) {
    if (await invoke("smoke_settings_checkpoint", {stage,observation:{
      ...observation, preferences, drawer:el("drawer").open, tab:drawer.preferences.activeTab,
      panes:Object.fromEntries([...feed.history.buttons.values()].map(({button}) =>
        [button.textContent,{hidden:button.hidden,width:Math.round(button.getBoundingClientRect().width)}])),
      rows:[...el("panels").querySelectorAll(".row")].map(row => ({
        message:row.querySelector(".message")?.textContent, mode:row.dataset.mode, highlight:row.dataset.highlight, award:row.dataset.award,
        selected:row.getAttribute("aria-selected") === "true",
        background:getComputedStyle(row).backgroundColor, color:getComputedStyle(row).color,
        cells:Object.fromEntries([...row.cells].map(cell => [cell.className,getComputedStyle(cell).color]))
      }))
    }})) return;
    await new Promise(resolve => setTimeout(resolve,75));
  }
  throw new Error("Settings checkpoint timeout: " + stage);
}

async function settingsApply() {
  await waitFor(() => !el("preferences-apply").disabled, "Settings apply available");
  const revision = drawer.preferences.revision;
  el("preferences-apply").click();
  await waitFor(() => !drawer.busy && drawer.preferences.revision > revision &&
    state.configRevision >= drawer.preferences.revision,"Settings committed");
}

async function liveMessages(session,messages) {
  const deadline = performance.now()+85000;
  while (performance.now() < deadline) {
    if (state.sessionId === session && messages.every(message => records.some(record => record.message === message))) {
      await paint();
      return;
    }
    if (state.lastError || state.phase === "failed") throw new Error("Live receive failed: " + state.lastError?.message);
    await new Promise(resolve=>setTimeout(resolve, 100));
  }
  throw new Error("Fixture messages missing: " + records.map(record=>record.message).join(", "));
}

function change(id,newValue) {
  const node = el(id);
  node.value = newValue;
  node.dispatchEvent(new Event("input",{bubbles:true}));
  node.dispatchEvent(new Event("change",{bubbles:true}));
}

async function settingsChecks() {
  await drawer.open();
  const prefs = drawer.preferences;
  if (!settingsSource) {
    await settingsCheckpoint("restart",{call:el("my-call").value,grid:el("my-grid").value});
    await settingsCheckpoint("done");
    return;
  }
  const initial = prefs.snapshot;
  if (initial.settings.station.call || initial.reporter.enabled) throw new Error("Nonempty first-run profile");
  el("tab-general").focus();
  el("tab-general").dispatchEvent(new KeyboardEvent("keydown",{key:"ArrowRight",bubbles:true,cancelable:true}));
  const keyboardTab = document.activeElement === el("tab-receiver") && prefs.activeTab === "receiver";
  const originalKind = el("kind").value;
  change("kind", "usbAudio");
  // Use the saved-preset path so this check never scans real devices.
  el("usb-radio").value = "xiegu-g90";
  el("usb-radio").onchange();
  if (!el("g90-setup").getClientRects().length || el("usb-channel").value !== "mono" ||
      !el("network-cat").hidden || el("native-address").value !== "88") throw new Error("G90 preset unavailable");
  change("usb-radio", "");
  change("kind", originalKind);
  el("tab-receiver").dispatchEvent(new KeyboardEvent("keydown",{key:"ArrowDown",bubbles:true,cancelable:true}));
  if (document.activeElement !== el("tab-colors")) throw new Error("Settings row navigation failed");
  el("tab-colors").dispatchEvent(new KeyboardEvent("keydown",{key:"Home",bubbles:true,cancelable:true}));
  change("my-grid","ZZ99");
  el("preferences-apply").click();
  await waitFor(()=>!drawer.busy && !el("settings-error").hidden,"Invalid grid rejected");
  const invalidFocus = document.activeElement === el("my-grid");
  const invalidUntouched = (await invoke("get_settings")).revision === initial.revision;
  change("my-call","K1ABC");
  change("my-grid","FN42");
  el("dismiss").click();
  await drawer.open();
  const cancelDiscarded = !el("my-call").value && !el("my-grid").value;
  change("my-call","N1DQ");
  change("my-grid","FN42hn");
  await settingsApply();
  await settingsCheckpoint("general",{keyboardTab,invalidFocus,invalidUntouched,cancelDiscarded,
    call:el("my-call").value,grid:el("my-grid").value,clockUi:el("clock-sync").textContent});
  el("adif-file").scrollIntoView({block:"start"});
  await settingsCheckpoint("award-settings");
  el("tab-colors").click();
  change("fg-cq","#ffffff");
  await settingsCheckpoint("external-edit");
  el("settings-reload").click();
  await waitFor(()=>!drawer.busy && el("station-antenna").value === "External antenna","Reload external edit");
  await settingsApply();
  const cwBody = document.querySelector(".h-cw tbody");
  const lowConfidenceRow = cwBody.insertRow();
  lowConfidenceRow.className = "row low-confidence";
  lowConfidenceRow.dataset.highlight = "cq";
  lowConfidenceRow.dataset.customHighlight = "true";
  lowConfidenceRow.style.setProperty("--highlight-fg",prefs.snapshot.settings.highlights.cq.fg);
  const cell = lowConfidenceRow.insertCell();
  cell.className = "message";
  const customForeground = getComputedStyle(cell).color;
  const confidenceUnderline = getComputedStyle(cell).textDecorationLine;
  lowConfidenceRow.remove();
  await settingsCheckpoint("rebased",{customForeground,confidenceUnderline});
  change("fg-cq",desktopColors("cq",initial.settings.highlights.cq).fg);
  await settingsApply();
  el("tab-receiver").click();
  change("kind","rtlTcp");
  change("endpoint",settingsSource);
  el("select-source").click();
  await waitFor(()=> !drawer.busy && state.requested?.source === "rtlTcp" && !el("settings-form").hidden, "Select loopback tuner");
  change("rate-input","240000");
  el("apply").click();
  await waitFor(()=>!drawer.busy && !el("drawer").open && state.requested?.rateHz === 240000, "Apply actual rate");
  await drawer.open();
  el("tab-frequencies").click();
  change("frequency-band","20");
  const cw = el("frequency-rows").querySelector('[data-mode=CW] input[type=checkbox]');
  if(cw?.checked) cw.click();
  el("tab-audio").click();
  change("audio-output","smoke-null");
  el("tab-advanced").click();
  change("decode-depth","deep");
  await settingsApply();
  await settingsCheckpoint("dx-settings");
  el("tab-reporting").click();
  el("reporting-enabled").click();
  await settingsApply();
  el("dismiss").click();
  const firstSession = state.sessionId + 1;
  el("start").click();
  const ft8 = ["CQ K1ABC FN42","K1ABC W9XYZ -12"], ft4 = ["CQ K2ABC FN31","K2ABC W1XYZ -09"];
  await liveMessages(firstSession,[...ft8,...ft4]);
  await settingsCheckpoint("dx-all-feed");
  await waitFor(()=>!el("listen-toggle").disabled,"Listen control available");
  el("listen-toggle").click();
  await waitFor(()=>state.listen?.phase==="listening" && state.listen.enabled &&
    state.listen.audioStats?.observedFrames>=4800 && !listener.listenCommands.busy,"Selected null sink playing received PCM");
  await settingsCheckpoint("mixed",{audioStatus:el("listen-status").textContent,selectedOutput:prefs.snapshot.settings.audio.listen_output,
    observedFrames:state.listen.audioStats.observedFrames});
  el("listen-toggle").click();
  await waitFor(()=>!state.listen?.enabled && !listener.listenCommands.busy,"Disable selected null sink");
  await drawer.open();
  el("tab-reporting").click();
  const sendDeadline=performance.now()+20000;
  while (performance.now()<sendDeadline && prefs.snapshot.reporter.sent===0) {
    await prefs.refresh();
    await new Promise(resolve=>setTimeout(resolve,200));
  }
  await settingsCheckpoint("reporting",{status:el("reporting-state").textContent,sent:el("reporting-sent").textContent});
  // Start Apply, then click Disable while the drawer is still busy.
  change("station-antenna","Updated antenna");
  el("preferences-apply").click();
  if (!drawer.busy) throw new Error("Apply not in flight");
  el("reporting-disable").click();
  await waitFor(()=>!drawer.busy && !prefs.snapshot.reporter.enabled,"Immediate reporter disable");
  await prefs.refresh();
  await settingsCheckpoint("revoked");
  el("dismiss").click();
  await settingsCheckpoint("default-colors");
  await drawer.open();
  el("tab-colors").click();
  for (const rule of ["new_grid","new_dxcc"]) if(!el("rule-"+rule).checked) el("rule-"+rule).click();
  if(el("rule-cq").checked) el("rule-cq").click();
  if(el("rule-own_call").checked) el("rule-own_call").click();
  await settingsApply();
  el("dismiss").click();
  await settingsCheckpoint("dxcc");
  await drawer.open();
  el("tab-colors").click();
  el("rule-new_dxcc").click();
  await settingsApply();
  el("dismiss").click();
  await settingsCheckpoint("grid");
  await drawer.open();
  el("tab-general").click();
  change("my-call","K1ABC");
  el("tab-colors").click();
  change("bg-own_call","#1b1f2a");
  if(!el("rule-own_call").checked) el("rule-own_call").click();
  for (const rule of ["new_grid","new_dxcc"]) if(!el("rule-"+rule).checked) el("rule-"+rule).click();
  if(el("rule-cq").checked) el("rule-cq").click();
  await settingsApply();
  el("dismiss").click();
  await settingsCheckpoint("colors-feed",{sameSession:state.sessionId===firstSession});
  el("stop").click();
  await waitFor(()=>!active(state),"Stop receive");
  await drawer.open();
  el("tab-colors").click();
  change("fg-own_call","#86efac");
  await settingsApply();
  el("dismiss").click();
  await settingsCheckpoint("stopped-colors");
  el("panes").click();
  await waitFor(() => drawer.preferences.activeTab === "panes" && !drawer.busy, "Panes ready");
  for (const id of ["mode-visible-2","mode-visible-3","mode-visible-4"]) el(id).click();
  await settingsApply();
  await settingsCheckpoint("dx-hidden-settings");
  el("dismiss").click();
  await settingsCheckpoint("dx-hidden-feed");
  await drawer.open();
  el("tab-frequencies").click();
  change("frequency-band","20");
  const frequencyRow = mode => el("frequency-rows").querySelector('[data-mode='+mode+']');
  frequencyRow("FT8").querySelector("input[type=checkbox]").click();
  const input = frequencyRow("FT4").querySelector("input[type=text]");
  input.value="14.080100";
  input.dispatchEvent(new Event("input",{bubbles:true}));
  await settingsApply();
  await settingsCheckpoint("frequencies");
  // Reject an out-of-band active edit without changing the committed plan.
  const revision = prefs.revision;
  const invalid = frequencyRow("FT4").querySelector("input[type=text]");
  invalid.value="1.000000";
  invalid.dispatchEvent(new Event("input",{bubbles:true}));
  el("preferences-apply").click();
  await waitFor(()=>!drawer.busy && !el("settings-error").hidden,"Invalid dial rejected");
  const invalidDialUntouched=(await invoke("get_settings")).revision===revision;
  el("dismiss").click();
  await drawer.open();
  el("tab-audio").click();
  change("audio-output","smoke-disconnected");
  await settingsApply();
  el("dismiss").click();
  const secondSession=state.sessionId+1;
  el("start").click();
  await waitFor(()=>state.sessionId===secondSession && !el("listen-toggle").disabled,"Second live session Listen control available");
  el("listen-toggle").click();
  await waitFor(()=>state.listen?.phase==="audioUnavailable" && state.listen.error &&
    !listener.listenCommands.busy && !!el("listen-status").textContent,"Disconnected sink error");
  const audioErrorStatus=el("listen-status").textContent;
  await liveMessages(secondSession,ft4);
  await settingsCheckpoint("feed-ft4-only",{invalidDialUntouched,audioErrorStatus});
  await invoke("import_adif", {input:"<CALL:5>9V1AA<QSO_DATE:8>20261209<TIME_ON:4>1200<BAND:3>20m<MODE:3>FT8<DXCC:3>381<EOR>"});
  await awardRefresh.refresh();
  await waitFor(()=>el("panels").querySelector(".row.award_entity"),"Award highlight available");
  await settingsCheckpoint("award-feed");
  await settingsCheckpoint("done");
}

function subscribe(name, handler) {
  return listen(name, event => state && !recovering ? handler(event.payload) : pending.push([handler, event.payload]));
}

try {
  await subscribe("tdigi-status", render);
  await subscribe("tdigi-decode", decodeDelta);
  await subscribe("tdigi-awards-changed", () => { void awardRefresh.refresh(); });
  await subscribe("tdigi-spectrum", receiveSpectrum);
  await listen("tdigi-heartbeat", event => heartbeat(event.payload));
  ({ smoke, smokeReplay, smokeCloseActive, perfEndpoint, perfSeconds, perfRate, smokeListen, smokeBand, smokeSettings, settingsSource, kiwiPort } = await invoke("smoke_enabled"));
  installBands(await invoke("band_presets"));
  applySnapshot(await invoke("get_state"));
  await drawer.preferences.refresh();
  const initialEvents = pending;
  pending = [];
  for (const [handler, payload] of initialEvents) handler(payload);
  render(await invoke("view_ready"));
  await drawer.preferences.refresh();
  if (smokeSettings) await settingsChecks();
  if (kiwiPort) {
    await drawer.open();
    drawer.preferences.tab("receiver");
    el("kind").value = "webSdr";
    el("kind").dispatchEvent(new Event("change"));
    el("websdr-url").value = `http://127.0.0.1:${kiwiPort}/?f=14074usb`;
    el("websdr-url").dispatchEvent(new Event("input"));
    if (!el("select-source").disabled) throw new Error("WebSDR consent was not required");
    el("websdr-opt-in").click();
    if (el("select-source").disabled) throw new Error("WebSDR selection unavailable");
    await drawer.selectSource();
    el("drawer").close();
    if (state.requested?.source !== "webSdr") throw new Error("WebSDR selection failed");
    await runCommand("start", { expectedRevision: state.configRevision, fallback: null });
  }
  if (perfEndpoint) {
    render(await invoke("select_source", { selection: {type: "rtlTcp", endpoint: perfEndpoint, profile: "tuner"}, expectedRevision: state.configRevision }));
    render(await invoke("set_receiver", { receiver: {rateHz: perfRate, centerHz: 14050000, offsetHz: 24000, gain: "auto"}, expectedRevision: state.configRevision }));
    await runCommand("start", { expectedRevision: state.configRevision, fallback: null });
  }
} catch (error) {
  showError(error);
  if (smokeSettings) {
    try { await invoke("smoke_settings_checkpoint", {stage:"failure",observation:{error:error.message ?? String(error)}}); }
    catch (_) { /* The external smoke watchdog still captures the failure. */ }
  }
}
