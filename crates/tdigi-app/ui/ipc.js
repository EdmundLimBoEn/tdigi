const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const el = id => document.getElementById(id);
const text = (id, value) => { el(id).textContent = value; };
const active = state => ["starting", "running", "stopping"].includes(state.phase);
let state = null, settings = null, pending = [], smoke = false, smokeReplay = false, smokeCloseActive = false, smokeSent = false;
let heartbeats = [];

function showError(error) {
  const node = el("error");
  node.hidden = !error;
  node.textContent = error ? (error.message ?? String(error)) : "";
}

function render(snapshot) {
  if (state && snapshot.sequence < state.sequence) return;
  state = snapshot;
  text("phase", state.phase);
  const e = state.effective;
  if (!settings && e) settings = {configPath: e.configPath, fallback: null};
  /** Frequencies are integer Hz; sample rate is samples/s. */
  text("dial", e ? (e.dialHz / 1e6).toFixed(6) + " MHz" : "—");
  text("center", e ? (e.centerHz / 1e6).toFixed(6) + " MHz" : "—");
  text("rate", e ? e.rateHz.toLocaleString() + " S/s" : "—");
  text("source", e ? (e.source === "file" ? "File replay" : "rtl_tcp (requested)") : "Not selected");
  text("config-label", settings?.configPath ?? e?.configPath ?? "Select a receive YAML in Settings.");
  text("decoder-label", e ? "Decoder: " + e.decoderPath : "");
  text("records", state.decodedRecords);
  text("slots", state.counters?.slotsDecoded ?? "—");
  text("dropped", state.counters?.slotsDropped ?? "—");
  text("clipped", state.counters?.clippedSamples ?? "—");
  el("start").disabled = active(state) || !settings;
  el("stop").disabled = !active(state) || state.phase === "stopping";
  el("apply").disabled = active(state);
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
        error: el("error").hidden ? null : el("error").textContent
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

el("settings").onclick = () => {
  el("config").value = settings?.configPath ?? state?.effective?.configPath ?? "";
  el("fallback").value = settings?.fallback ?? "";
  el("drawer").showModal();
};
el("dismiss").onclick = () => el("drawer").close();
el("drawer").addEventListener("close", () => el("settings").focus());
el("settings-form").onsubmit = event => {
  event.preventDefault();
  if (!state || active(state)) return;
  settings = { configPath: el("config").value.trim(), fallback: el("fallback").value.trim() || null };
  el("drawer").close();
  render(state);
};
el("start").onclick = async () => {
  try { render(await invoke("start", settings)); } catch (error) { showError(error); }
};
el("stop").onclick = async () => {
  try { render(await invoke("stop", {sessionId: state.sessionId})); } catch (error) { showError(error); }
};

try {
  await listen("tdigi-status", event => state ? render(event.payload) : pending.push(event.payload));
  await listen("tdigi-heartbeat", event => heartbeat(event.payload));
  [smoke, smokeReplay, smokeCloseActive] = await invoke("smoke_enabled");
  render(await invoke("get_state"));
  for (const snapshot of pending) render(snapshot);
  pending = [];
  render(await invoke("view_ready"));
} catch (error) { showError(error); }
