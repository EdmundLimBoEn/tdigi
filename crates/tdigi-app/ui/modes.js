export const modes = [
  { name: "FT8", key: "ft8" },
  { name: "FT4", key: "ft4" },
  { name: "JS8Call", key: "js8" },
  { name: "Olivia", key: "oli" },
  { name: "RTTY", key: "rtty" },
  { name: "CW", key: "cw" }
];

export const modeKey = mode => modes.find(item => item.name.toLowerCase() === mode.toLowerCase())?.key ?? "other";
export const freq = hz => (hz / 1e6).toFixed(6);
export const sessionPlan = state => state.sessionId ? state.sessionRequested : state.requested;

function slicesOf(state, field) {
  const plan = sessionPlan(state);
  const center = plan?.centerHz ?? state.effective?.centerHz;
  return (plan?.[field] ?? []).map(slice => {
    const dialHz = slice.dialHz ?? center + slice.offsetHz;
    const live = state.sliceStates?.[slice.name];
    return {...slice, dialHz, phase: live?.dialHz == null || live.dialHz === dialHz ? live?.phase : undefined, key: modeKey(slice.mode)};
  });
}

export const configuredSlices = state => slicesOf(state, "slices");
export const plannedSlices = state => slicesOf(state, "plannedSlices");

export const bandFor = (bands, hz) => bands.find(band => hz >= band.lowHz && hz <= band.highHz);
