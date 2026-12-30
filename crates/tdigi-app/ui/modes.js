const slots = [["UTC", "utc"], ["SGT", "sgt"], ["dB", "db"], ["DT", "dt"], ["Freq", "fr"], ["Message", "message"]];
const text = [["UTC", "utc"], ["SGT", "sgt"], ["Freq", "fr"], ["Text", "message"]];
const js8 = [["UTC", "utc"], ["SGT", "sgt"], ["SNR", "db"], ["Freq", "fr"], ["Call", "call"], ["Message", "message"]];
const dx = [["Call", "call"], ["DXCC", "entity"], ["Prefix", "prefix"], ["km", "distance"], ["Bearing", "bearing"]];
export const modes = [
  { name: "FT8", key: "ft8", columns: [...slots.slice(0,-1), ...dx, slots.at(-1)] },
  { name: "FT4", key: "ft4", columns: [...slots.slice(0,-1), ...dx, slots.at(-1)] },
  { name: "JS8Call", key: "js8", columns: [...js8.slice(0,-1), ...dx.slice(1), js8.at(-1)] },
  { name: "Olivia", key: "oli", columns: [...text.slice(0,-1), ...dx, text.at(-1)] },
  { name: "RTTY", key: "rtty", columns: [...text.slice(0,-1), ...dx, text.at(-1)] },
  { name: "CW", key: "cw", columns: [...text.slice(0,-1), ...dx, text.at(-1)] },
  { name: "PSK31", key: "psk", columns: [...text.slice(0,-1), ...dx, text.at(-1)] }
];

export const modeKey = mode => modes.find(item => item.name.toLowerCase() === mode.toLowerCase())?.key ?? "other";
export const freq = hz => (hz / 1e6).toFixed(6);
export const groupedFreq = hz => Math.round(hz).toString().replace(/\B(?=(\d{3})+(?!\d))/g, ".");
export const active = state => ["starting", "running", "stopping"].includes(state.phase);
const editable = state => state.phase === "idle" || state.phase === "failed";
export const sessionPlan = state => editable(state) || !state.sessionId ? state.requested : state.sessionRequested;
export const displayPlan = state => editable(state) ? state.requested : state.effective ?? sessionPlan(state);

function currentKiwiCapture(state, name, live) {
  // A single receiver can have a user-named "kiwi1-..." slice. Only multi-Kiwi tags the receiver.
  const receiver = /^kiwi([1-9]\d*)$/.exec(live.receiverId);
  if (!receiver) return Object.keys(state.kiwiSlices ?? {}).length === 0;
  const id = Number(receiver[1]) - 1;
  const status = state.kiwiSlices?.[id];
  return status?.id === id && status.phase === "connected" && status.attempt > 0
    && live.slice === name && name.startsWith(`${live.receiverId}-`)
    && live.sessionId === state.sessionId && live.rfEpoch === status.attempt;
}

function slicesOf(state, field) {
  const plan = sessionPlan(state);
  const center = plan?.centerHz ?? state.effective?.centerHz;
  return (plan?.[field] ?? []).map(slice => {
    const dialHz = slice.dialHz ?? center + slice.offsetHz;
    const live = state.sliceStates?.[slice.name];
    const sameDial = live?.dialHz == null || live.dialHz === dialHz;
    const current = live?.phase !== "capturing" || plan.source !== "webSdr" || currentKiwiCapture(state, slice.name, live);
    return {...slice, dialHz, phase: sameDial && current ? live?.phase : undefined, key: modeKey(slice.mode)};
  });
}

export const configuredSlices = state => slicesOf(state, "slices");
export const plannedSlices = state => slicesOf(state, "plannedSlices");

export const bandFor = (bands, hz) => bands.find(band => hz >= band.lowHz && hz <= band.highHz);

export function canSelectBand(state) {
  const plan = state?.requested;
  if (!plan || plan.source === "file" || plan.source === "ic7760-iq" || plan.live === false) return false;
  if (state.phase === "running" && state.listen?.tuningCapability === "fixed") return false;
  return !active(state) || Object.keys(state.kiwiSlices ?? {}).length === 0;
}

export function awardQuery(record, bands) {
  const ownBand = record.band;
  const band = typeof ownBand === "string" && /^(?:\d+(?:\.\d+)?(?:c|m)?m|submm)$/i.test(ownBand) ? ownBand :
    typeof ownBand === "number" ? ownBand + "m" :
    bands.find(item => record.dialHz + (record.dfHz ?? 0) >= item.lowHz && record.dialHz + (record.dfHz ?? 0) <= item.highHz)?.meters;
  const hz = record.dialHz + (record.dfHz ?? 0);
  const vhf = hz >= 50e6 && hz <= 54e6 ? "6m" : hz >= 144e6 && hz <= 148e6 ? "2m" : "";
  return {call:record.parsedMessage?.sender ?? record.call, band:typeof band === "number" ? band + "m" : band || vhf, mode:record.mode === "JS8Call" ? "JS8" : record.mode, grid:record.parsedMessage?.grid ?? null};
}
