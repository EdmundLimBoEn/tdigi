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

export function configuredSlices(state) {
  const plan = sessionPlan(state);
  const center = state.effective?.centerHz ?? plan?.centerHz;
  return (plan?.slices ?? []).map(slice => ({
    ...slice, dialHz: center + slice.offsetHz, key: modeKey(slice.mode)
  }));
}

export const bands = [
  { name: "40 m", low: 7000000, high: 7300000, dial: 7074000 },
  { name: "20 m", low: 14000000, high: 14350000, dial: 14074000 },
  { name: "15 m", low: 21000000, high: 21450000, dial: 21074000 },
  { name: "10 m", low: 28000000, high: 29700000, dial: 28074000 }
];
export const bandFor = hz => bands.find(band => hz >= band.low && hz <= band.high);
