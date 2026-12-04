import { Feed } from "./feed.js";
import { Scope } from "./spectrum.js";
import { ReceiverSettings } from "./settings.js";

const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const el = id => document.getElementById(id);
const text = (id, value) => { el(id).textContent = value; };
const active = state => ["starting", "running", "stopping"].includes(state.phase);
let state = null, commandPending = false, pending = [], smoke = false, smokeReplay = false, smokeCloseActive = false, smokeSent = false;
let heartbeats = [], records = [], recordWatermark = 0;
let observationRunning = false, recovering = false, perfEndpoint, perfStart, perfResult;
const feed = new Feed(), scope = new Scope();

function showError(error) {
  const node = el("error");
  node.hidden = !error;
  node.textContent = error ? (error.message ?? String(error)) : "";
}

const mhz = hz => (hz / 1e6).toFixed(6) + " MHz";
const formatRate = rate => rate.toLocaleString() + " S/s";
function formatGain(gain) {
  if (gain === "auto") return "Auto";
  if (gain === "driverDefault") return "Driver default";
  return gain?.manualDb == null ? "—" : gain.manualDb + " dB";
}

const drawer = new ReceiverSettings(invoke, () => state, render, updateControls);

function updateControls() {
  const receiving = state && active(state);
  el("start").disabled = !state?.requested || receiving || commandPending || drawer.busy;
  el("stop").disabled = !receiving || state.phase === "stopping" || commandPending;
  drawer.updateControls(Boolean(receiving), commandPending);
}

function render(snapshot) {
  if (state && snapshot.sequence < state.sequence) return;
  if (state?.sessionId !== snapshot.sessionId) {
    records = [];
    recordWatermark = 0;
    feed.render(records);
  }
  state = snapshot;
  scope.update(state);
  text("phase", state.phase);
  const requested = state.requested;
  const effective = state.effective;
  const sessionPlan = state.sessionId ? state.sessionRequested : requested;
  const plan = effective ?? sessionPlan;
  text("dial", plan ? mhz(plan.dialHz) : "—");
  text("center", plan ? mhz(plan.centerHz) : "—");
  text("rate", plan ? formatRate(plan.rateHz) : "—");
  const gain = formatGain(sessionPlan?.gain);
  text("gain", effective?.gainDb == null ? gain : (sessionPlan?.gain === "auto" ? "Auto · " : "") + effective.gainDb + " dB");
  const sourceNames = { file: "File replay", rtlTcp: "rtl_tcp", soapy: "SoapySDR" };
  const label = sessionPlan ? sourceNames[sessionPlan.source] + " · " + sessionPlan.label : "Choose a source in Settings.";
  const next = state.sessionId && requested && state.sessionRevision !== state.configRevision
    ? " · Next: " + sourceNames[requested.source] + " · " + mhz(requested.dialHz) : "";
  text("source", label + next);
  const receiver = sessionPlan?.source === "soapy" ? sessionPlan.label : plan && sourceNames[plan.source];
  text("receiver-status", [state.phase, receiver ?? "No source",
    plan ? formatRate(plan.rateHz) : "— S/s", plan ? "Center " + mhz(plan.centerHz) : "Center —",
    plan ? "Dial " + mhz(plan.dialHz) : "Dial —", state.decodedRecords + " decodes"].join(" · "));
  const isLive = plan && plan.source !== "file";
  if (effective?.readback === "driver" && sessionPlan) {
    text("config-label", "Device readback shown above. Requested " + mhz(sessionPlan.centerHz) +
      " center · " + formatRate(sessionPlan.rateHz) + " · " + gain + " gain.");
  } else if (plan?.source === "file") {
    text("config-label", "File capture metadata");
  } else if (isLive) {
    text("config-label", plan.source === "rtlTcp" ? "Requested settings · rtl_tcp has no readback." : "Requested settings");
  } else {
    text("config-label", "");
  }
  text("timing", isLive ? "Live · host UTC sync unmeasured; check NTP." : "");
  const slices = Object.values(state.sliceStates ?? {});
  text("decoder-label", slices.length ? "Decoders: " + slices.map(slice =>
    `${slice.slice} · ${slice.mode === "CW" ? "CW (in-tree)" : slice.mode + " (jt9)"} · ${slice.phase}`
  ).join("; ") : "");
  text("records", state.decodedRecords.toLocaleString());
  for (const [id, counter] of [
    ["slots", "slotsDecoded"], ["dropped", "slotsDropped"], ["clipped", "clippedSamples"],
    ["captured", "capturedSamples"], ["lost", "droppedSamples"], ["overflows", "overflows"], ["unknown", "unknownGaps"]
  ]) text(id, state.counters?.[counter]?.toLocaleString() ?? "—");
  const cwDrops = Object.entries(state.counters?.cwEventsDropped ?? {});
  text("cw-drops", cwDrops.length ? "Dropped CW events: " + cwDrops.map(([slice, count]) =>
    `${slice} ${count.toLocaleString()}`).join("; ") : "");
  updateControls();
  showError(state.lastError);
  observe();
}

function applySnapshot(snapshot) {
  render(snapshot);
  if (state.sessionId !== snapshot.sessionId) return;
  if (recordWatermark > snapshot.sequence) return;
  records = snapshot.records;
  recordWatermark = snapshot.sequence;
  feed.render(records, true);
  if (snapshot.spectrum) scope.receive(snapshot.spectrum);
  observe();
}

function decodeDelta(delta) {
  const fresh = delta.filter(record => record.sessionId === state.sessionId && record.sequence > recordWatermark);
  if (!fresh.length) return;
  if (fresh[0].ordinal !== (records.at(-1)?.ordinal ?? 0) + 1) {
    recoverHistory();
    return;
  }
  recordWatermark = fresh.at(-1).sequence;
  records = records.concat(fresh).slice(-500);
  feed.render(records);
  observe();
}

async function recoverHistory() {
  if (recovering) return;
  recovering = true;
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
  if (frame.sessionId !== state.sessionId) return;
  scope.receive(frame);
  observe();
}

function observe() {
  if (perfEndpoint && state?.phase === "running" && scope.delivered > 0 && scope.frame?.sequence === state.spectrumSequence && scope.drawn === scope.frame.sequence) {
    const now = performance.now();
    if (!perfStart) perfStart = { now, produced: state.spectrumProduced, delivered: scope.delivered, drawn: scope.totalDrawn };
    const seconds = (now - perfStart.now) / 1000;
    if (seconds >= 5 && !perfResult) {
      perfResult = { seconds, produced: state.spectrumProduced - perfStart.produced,
        delivered: scope.delivered - perfStart.delivered, drawn: scope.totalDrawn - perfStart.drawn };
    }
  }
  if (perfEndpoint && !perfResult) return;
  if (!smoke || smokeSent || heartbeats.length < 2 || !state || ((smokeCloseActive || perfEndpoint) ? state.phase !== "running" : active(state)) || (smokeReplay && state.sessionId === 0)) return;
  if (observationRunning || records.length !== Math.min(state.decodedRecords, 500)
      || (state.spectrumSequence && scope.frame?.sequence !== state.spectrumSequence)) return;
  smokeSent = true;
  observationRunning = true;
  requestAnimationFrame(() => requestAnimationFrame(async () => {
    try {
      const node = el("heartbeat");
      if (!node.getClientRects().length || !el("swl").getClientRects().length) throw new Error("Smoke elements not visible");
      const spectrum = scope.observe();
      let regression = null, heightResize = null;
      if (smokeReplay && !smokeCloseActive && state.phase === "finished" && records.length === 2) {
        regression = await completedReplayChecks();
      } else if (smokeReplay && state.phase === "finished" && state.spectrumProduced === 1) {
        heightResize = await resizeWaterfallHeight();
      }
      smokeSent = await invoke("smoke_observed", { observation: {
        heartbeats: [...heartbeats], phase: el("phase").textContent, banner: el("swl").textContent,
        error: el("error").hidden ? null : el("error").textContent,
        rows: feed.observe(), spectrum, regression, heightResize, performance: perfResult ?? null
      }});
    } catch (error) { showError(error); smokeSent = false; }
    finally { observationRunning = false; }
  }));
}

function heartbeat(payload) {
  text("heartbeat", "Backend · #" + payload.sequence);
  const date = new Date(payload.utc);
  const format = timeZone => new Intl.DateTimeFormat("en-GB", { timeZone, dateStyle: "short", timeStyle: "medium" }).format(date);
  text("utc", "UTC " + format("UTC"));
  text("sgt", "SGT " + format("Asia/Singapore"));
  requestAnimationFrame(() => {
    const observed = Number(el("heartbeat").textContent.split("#")[1]);
    if (Number.isInteger(observed) && observed > (heartbeats.at(-1) ?? 0)) {
      heartbeats = [...heartbeats.slice(-1), observed];
      if (state && ((records.at(-1)?.ordinal ?? 0) < state.decodedRecords ||
          (!active(state) && state.spectrumSequence > (scope.frame?.sequence ?? 0)))) recoverHistory();
      observe();
    }
  });
}

async function runCommand(command, args) {
  if (commandPending) return;
  commandPending = true;
  updateControls();
  try { render(await invoke(command, args)); }
  catch (error) { showError(error); }
  finally { commandPending = false; updateControls(); }
}

el("start").onclick = () => runCommand("start", {
  expectedRevision: state.configRevision, fallback: drawer.fallback
});
el("stop").onclick = () => runCommand("stop", { sessionId: state.sessionId });

const paint = () => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));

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
  const before = scope.observe();
  const width = scope.canvas.style.width;
  scope.canvas.style.width = "75%";
  await paint();
  const resized = scope.observe();
  scope.canvas.style.width = width;
  await paint();
  drawer.open();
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
  render(await invoke("set_receiver", { expectedRevision: selected.configRevision, receiver: {
    rateHz: 240000, centerHz: 7050000, offsetHz: 24000, gain: "auto"
  }}));
  await paint();
  return { before, resized, tabForward, tabBackward, status: el("receiver-status").textContent,
    source: el("source").textContent, after: scope.observe() };
}

function subscribe(name, handler) {
  return listen(name, event => state && !recovering ? handler(event.payload) : pending.push([handler, event.payload]));
}

try {
  await subscribe("tdigi-status", render);
  await subscribe("tdigi-decode", decodeDelta);
  await subscribe("tdigi-spectrum", receiveSpectrum);
  await listen("tdigi-heartbeat", event => heartbeat(event.payload));
  [smoke, smokeReplay, smokeCloseActive, perfEndpoint] = await invoke("smoke_enabled");
  applySnapshot(await invoke("get_state"));
  const initialEvents = pending;
  pending = [];
  for (const [handler, payload] of initialEvents) handler(payload);
  render(await invoke("view_ready"));
  if (perfEndpoint) {
    render(await invoke("select_source", { selection: {type: "rtlTcp", endpoint: perfEndpoint, profile: "tuner"}, expectedRevision: state.configRevision }));
    render(await invoke("set_receiver", { receiver: {rateHz: 240000, centerHz: 14050000, offsetHz: 24000, gain: "auto"}, expectedRevision: state.configRevision }));
    await runCommand("start", { expectedRevision: state.configRevision, fallback: null });
  }
} catch (error) { showError(error); }
