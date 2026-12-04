import { modes, configuredSlices, sessionPlan, modeKey, freq } from "./modes.js";

const formatter = timeZone => new Intl.DateTimeFormat("en-GB", {
  timeZone, year: "numeric", month: "2-digit", day: "2-digit",
  hour: "2-digit", minute: "2-digit", second: "2-digit", hourCycle: "h23"
});
const utc = formatter("UTC"), sgt = formatter("Asia/Singapore");
const cq = record => /^CQ(?:\s|$)/.test(record.message);

function element(tag, className, content) {
  const node = document.createElement(tag);
  node.className = className;
  if (content != null) node.textContent = content;
  return node;
}

export class Feed {
  constructor() {
    this.grid = document.getElementById("panels");
    this.filter = document.getElementById("filter");
    this.filter.onchange = () => this.render(this.records ?? [], this.state, true);
    this.panels = new Map();
    for (const mode of modes) {
      const pane = element("section", "pane h-" + mode.key);
      pane.dataset.mode = mode.name;
      pane.setAttribute("aria-label", mode.name);
      const header = element("header", "ph");
      const meta = element("span", "meta");
      const engine = element("span", "engine");
      header.append(element("span", "m " + mode.key, mode.name), meta, engine);
      const cols = element("div", "cols");
      for (const name of (mode.key === "cw" ? ["UTC", "SGT", "Freq", "Text"] : ["UTC", "SGT", "dB", "DT", "Freq", "Message"])) cols.append(element("span", "", name));
      const rows = element("div", "rows");
      rows.tabIndex = 0;
      rows.setAttribute("aria-label", mode.name + " Activity");
      const empty = element("p", "empty");
      pane.append(header, cols, rows);
      this.grid.append(pane);
      this.panels.set(mode.key, { pane, meta, engine, rows, empty });
    }
  }

  render(records, state, force = false) {
    if (!state) return;
    const slices = configuredSlices(state);
    const call = sessionPlan(state)?.stationCall;
    const key = JSON.stringify([records.length, records.at(-1)?.sequence, slices, call, state.effective?.decoderPath, state.sessionId]);
    if (!force && key === this.key) return;
    this.key = key;
    this.records = records;
    this.state = state;

    for (const [mode, panel] of this.panels) {
      const configured = slices.filter(slice => slice.key === mode);
      const retained = records.filter(record => modeKey(record.mode) === mode);
      const visible = this.filter.value === "cq" ? retained.filter(cq) : retained;
      panel.pane.dataset.slices = configured.map(slice => slice.name).join(",");
      const pauseLabels = {outsideUsableSpan: "Outside usable span", centreUnverified: "Centre unverified"};
      const paused = configured.filter(slice => pauseLabels[slice.phase]);
      const available = configured.length > paused.length && Boolean(state.effective && (mode === "cw" || state.effective.decoderPath));
      panel.pane.dataset.active = String(available);
      panel.pane.classList.toggle("inactive", !available);
      const latestCw = mode === "cw" ? retained.at(-1) : null;
      const count = available ? (latestCw?.wpm != null ? "~" + Math.round(latestCw.wpm) + " WPM" : retained.length + " decodes") : "Inactive";
      const reasons = [...new Set(paused.map(slice => pauseLabels[slice.phase]))];
      panel.meta.textContent = configured.length ? configured.map(slice => freq(slice.dialHz)).join(" / ") + " · " +
        (paused.length === configured.length ? reasons.join(" / ") : [count, ...reasons].join(" · ")) : "Inactive";
      panel.meta.title = panel.meta.textContent;
      panel.engine.textContent = configured.length ? "engine: " + [...new Set(configured.map(slice => slice.decoder))].join(", ") : "";
      panel.engine.title = configured.length && mode !== "cw" ? state.effective?.decoderPath ?? "" : "";
      const fragment = document.createDocumentFragment();
      for (const record of [...visible].reverse()) {
        const row = element("div", "row");
        row.dataset.session = record.sessionId;
        row.dataset.mode = record.mode;
        if (cq(record)) row.classList.add("cq");
        else if (call && record.message.split(/\s+/).includes(call.toUpperCase())) row.classList.add("own");
        const stamp = new Date(record.slotUtc);
        for (const formatter of [utc, sgt]) {
          const full = formatter.format(stamp);
          const time = element("span", "time", full.match(/\d{2}:\d{2}:\d{2}/)[0].replaceAll(":", ""));
          time.title = full;
          row.append(time);
        }
        const isCw = record.mode === "CW";
        const rf = freq(record.dialHz + (isCw ? record.toneHz ?? record.dfHz : record.dfHz));
        const df = element("span", "fr", isCw ? rf : String(record.dfHz));
        df.title = rf;
        if (isCw && record.confidence != null && record.confidence < .5) row.classList.add("low-confidence");
        const message = element("span", "message", record.message);
        message.title = record.message;
        if (isCw) row.append(df, message);
        else row.append(element("span", "db", String(record.snrDb ?? "")), element("span", "dt", record.dtS?.toFixed(2) ?? ""), df, message);
        fragment.append(row);
      }
      if (!visible.length && configured.length) {
        panel.empty.textContent = retained.length ? "No CQ messages in retained activity" : "No decoded messages yet.";
        fragment.append(panel.empty);
      }
      panel.rows.replaceChildren(fragment);
    }
  }

  observe() {
    return [...this.grid.querySelectorAll(".row")].filter(row => {
      const viewport = row.closest(".rows").getBoundingClientRect();
      const bounds = row.getBoundingClientRect();
      return bounds.width > 0 && bounds.height > 0 && bounds.top >= viewport.top && bounds.bottom <= viewport.bottom;
    }).map(row => {
      const cw = row.dataset.mode === "CW";
      const [utc, sgt] = row.children;
      const [df, message] = Array.from(row.children).slice(-2);
      return { sessionId: Number(row.dataset.session), cells: [
        utc.title, sgt.title, row.dataset.mode, df.title, df.textContent,
        cw ? "" : row.children[2].textContent, cw ? "" : row.children[3].textContent, message.textContent
      ] };
    });
  }
}
