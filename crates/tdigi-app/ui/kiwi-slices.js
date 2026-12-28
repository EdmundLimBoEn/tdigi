import { palette } from "./spectrum.js";
const phases = { connecting: "Connecting", connected: "Connected", tooBusy: "Too busy", dropped: "Dropped", reconnecting: "Reconnecting", stopped: "Stopped" };

export function sliceLabel(slice) {
  const retry = slice.retryInMs == null ? "" : ` · Retrying in up to ${Math.ceil(slice.retryInMs / 1000)} s`;
  return `Slice ${slice.id + 1} · ${slice.receiver} · ${(slice.centerHz / 1e6).toFixed(6)} MHz · ${phases[slice.phase] ?? slice.phase}${retry}${slice.error ? ` · ${slice.error}` : ""}`;
}

export class KiwiSlices {
  constructor(root) { this.root = root; this.rows = new Map(); this.session = null; }
  update(state) {
    if (this.session !== state.sessionId) {
      this.session = state.sessionId;
      this.rows.clear();
      this.root.replaceChildren();
    }
    const superseded = ["idle", "failed"].includes(state.phase) && state.sessionRevision !== (state.planRevision ?? state.configRevision);
    const slices = superseded ? [] : Object.values(state.kiwiSlices ?? {});
    this.root.hidden = !slices.length;
    for (const slice of slices) {
      const connection = slice.phase === "connected" ? `${slice.attempt}:${slice.rateHz}` : null;
      let row = this.rows.get(slice.id);
      if (!row) {
        const container = document.createElement("div"), label = document.createElement("p"), canvas = document.createElement("canvas");
        canvas.width = 512; canvas.height = 64;
        container.append(label, canvas); this.root.append(container);
        row = { label, canvas, bins: null, connection }; this.rows.set(slice.id, row);
      }
      if (connection !== null && connection !== row.connection) {
        row.canvas.getContext("2d").clearRect(0, 0, row.canvas.width, row.canvas.height);
        row.bins = null;
      }
      row.connection = connection;
      row.label.textContent = sliceLabel(slice);
      row.canvas.setAttribute("aria-label", `Slice ${slice.id + 1} waterfall`);
      const bins = state.kiwiSpectra?.[slice.id];
      if (!bins || connection === null || state.phase !== "running") {
        row.canvas.style.opacity = "0.35";
        row.bins = null;
        continue;
      }
      row.canvas.style.opacity = "1";
      const key = bins.join(",");
      if (key === row.bins) continue;
      row.bins = key;
      const ctx = row.canvas.getContext("2d");
      ctx.drawImage(row.canvas, 0, 0, 512, 63, 0, 1, 512, 63);
      const pixels = ctx.createImageData(512, 1);
      for (let x = 0; x < 512; x++) {
        const value = bins[Math.floor(x * bins.length / 512)];
        pixels.data.set([...palette[value], 255], x * 4);
      }
      ctx.putImageData(pixels, 0, 0);
    }
  }
}
