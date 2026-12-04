import { Feed } from "./feed.js";
import { Scope } from "./spectrum.js";
import { ReceiverSettings } from "./settings.js";

const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const el = id => document.getElementById(id);
const text = (id, value) => { el(id).textContent = value; };
const active = state => ["starting", "running", "stopping"].includes(state.phase);
let state = null, commandPending = false, pending = [], smoke = false, smokeReplay = false, smokeCloseActive = false, smokeSent = false;
let heartbeats = [];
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
  state = snapshot;
  feed.render(state.records);
  scope.update(state);
  text("phase", state.phase);
  const requested = state.requested;
  const effective = state.effective;
  const plan = effective ?? requested;
  text("dial", plan ? mhz(plan.dialHz) : "—");
  text("center", plan ? mhz(plan.centerHz) : "—");
  text("rate", plan ? formatRate(plan.rateHz) : "—");
  const gain = formatGain(requested?.gain);
  text("gain", effective?.gainDb == null ? gain : (requested?.gain === "auto" ? "Auto · " : "") + effective.gainDb + " dB");
  const sourceNames = { file: "File replay", rtlTcp: "rtl_tcp", soapy: "SoapySDR" };
  text("source", requested ? sourceNames[requested.source] + " · " + requested.label : "Choose a source in Settings.");
  text("receiver-status", [state.phase, plan ? sourceNames[plan.source] : "No source",
    plan ? formatRate(plan.rateHz) : "— S/s", plan ? "Center " + mhz(plan.centerHz) : "Center —",
    plan ? "Dial " + mhz(plan.dialHz) : "Dial —", state.decodedRecords + " decodes"].join(" · "));
  const isLive = plan && plan.source !== "file";
  if (effective?.readback === "driver" && requested) {
    text("config-label", "Device readback shown above. Requested " + mhz(requested.centerHz) +
      " center · " + formatRate(requested.rateHz) + " · " + gain + " gain.");
  } else if (plan?.source === "file") {
    text("config-label", "File capture metadata");
  } else if (isLive) {
    text("config-label", plan.source === "rtlTcp" ? "Requested settings · rtl_tcp has no readback." : "Requested settings");
  } else {
    text("config-label", "");
  }
  text("timing", isLive ? "Live · host UTC sync unmeasured; check NTP." : "");
  text("decoder-label", effective?.decoderPath ? "Decoder: " + effective.decoderPath : "");
  text("records", state.decodedRecords.toLocaleString());
  for (const [id, counter] of [
    ["slots", "slotsDecoded"], ["dropped", "slotsDropped"], ["clipped", "clippedSamples"],
    ["captured", "capturedSamples"], ["lost", "droppedSamples"], ["overflows", "overflows"], ["unknown", "unknownGaps"]
  ]) text(id, state.counters?.[counter]?.toLocaleString() ?? "—");
  updateControls();
  showError(state.lastError);
  observe();
}

function observe() {
  if (!smoke || smokeSent || heartbeats.length < 2 || !state || (smokeCloseActive ? state.phase !== "running" : active(state)) || (smokeReplay && state.sessionId === 0)) return;
  smokeSent = true;
  requestAnimationFrame(() => requestAnimationFrame(async () => {
    try {
      const node = el("heartbeat");
      if (!node.getClientRects().length || !el("swl").getClientRects().length) throw new Error("Smoke elements not visible");
      smokeSent = await invoke("smoke_observed", { observation: {
        heartbeats: [...heartbeats], phase: el("phase").textContent, banner: el("swl").textContent,
        error: el("error").hidden ? null : el("error").textContent,
        rows: feed.observe(), spectrum: scope.observe()
      }});
    } catch (error) { showError(error); smokeSent = false; }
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

try {
  await listen("tdigi-status", event => state ? render(event.payload) : pending.push(event.payload));
  await listen("tdigi-heartbeat", event => heartbeat(event.payload));
  [smoke, smokeReplay, smokeCloseActive] = await invoke("smoke_enabled");
  render(await invoke("get_state"));
  for (const snapshot of pending) render(snapshot);
  pending = [];
  render(await invoke("view_ready"));
} catch (error) { showError(error); }
