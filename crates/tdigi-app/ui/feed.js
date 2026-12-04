import { modes, configuredSlices, plannedSlices, sessionPlan, modeKey, freq } from "./modes.js";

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
      const cols = element("tr", "cols");
      for (const name of ["UTC", "SGT", "dB", "DT", "Freq", "Message"]) {
        const th = element("th", "", name);
        th.scope = "col";
        cols.append(th);
      }
      const table = element("table", "decode-table");
      table.setAttribute("aria-label", mode.name);
      const head = element("thead", "");
      head.append(cols);
      const body = element("tbody", "");
      table.append(head, body);
      const rows = element("div", "rows");
      rows.tabIndex = 0;
      rows.setAttribute("aria-label", mode.name + " Activity");
      const empty = element("p", "empty");
      rows.append(table, empty);
      pane.append(header);
      const transcript = mode.key === "cw" ? element("p", "cw-transcript") : null;
      if (transcript) {
        transcript.setAttribute("aria-label", "CW text");
        transcript.hidden = true;
        pane.append(transcript);
      }
      pane.append(rows);
      this.grid.append(pane);
      this.panels.set(mode.key, { pane, meta, engine, rows, body, empty, transcript });
    }
  }

  render(records, state, force = false) {
    if (!state) return;
    const slices = configuredSlices(state);
    const planned = plannedSlices(state);
    const call = sessionPlan(state)?.stationCall;
    const key = JSON.stringify([records.length, records.at(-1)?.sequence, slices, planned, call, state.sliceStates, state.effective?.decoderPath, state.sessionId]);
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
      const available = configured.some(slice => slice.decoderAvailable && state.sliceStates?.[slice.name] && !pauseLabels[slice.phase]);
      const displayed = configured.length ? configured : planned.filter(slice => slice.key === mode);
      panel.pane.dataset.active = String(available);
      panel.pane.classList.toggle("inactive", !available);
      const latestCw = mode === "cw" ? retained.at(-1) : null;
      const count = available ? (latestCw?.wpm != null ? "~" + Math.round(latestCw.wpm) + " WPM" : retained.length + " decodes") : "Inactive";
      const reasons = [...new Set(paused.map(slice => pauseLabels[slice.phase]))];
      panel.meta.textContent = displayed.length ? displayed.map(slice => freq(slice.dialHz)).join(" / ") + " · " +
        (configured.length && paused.length === configured.length ? reasons.join(" / ") : [count, ...reasons].join(" · ")) : "Inactive";
      panel.meta.title = panel.meta.textContent;
      panel.engine.textContent = configured.length ? "engine: " + [...new Set(configured.map(slice => slice.decoder))].join(", ") : "";
      panel.engine.title = configured.length && mode !== "cw" ? state.effective?.decoderPath ?? "" : "";
      if (panel.transcript) {
        const lines = configured.map(slice => {
          const message = retained.filter(record => record.slice === slice.name).map(record => record.message).join("");
          return message && (configured.length > 1 ? slice.name + ": " + message : message);
        }).filter(Boolean);
        panel.transcript.textContent = lines.join("\n");
        panel.transcript.hidden = !lines.length;
      }
      const fragment = document.createDocumentFragment();
      for (const record of [...visible].reverse()) {
        const row = element("tr", "row");
        row.dataset.session = record.sessionId;
        row.dataset.mode = record.mode;
        if (cq(record)) row.classList.add("cq");
        else if (call && record.message.split(/\s+/).some(token => token.replace(/^<([^<>]+)>$/, "$1").toUpperCase() === call.toUpperCase())) row.classList.add("own");
        const stamp = new Date(record.slotUtc);
        for (const formatter of [utc, sgt]) {
          const full = formatter.format(stamp);
          const time = element("td", "time", full.match(/\d{2}:\d{2}:\d{2}/)[0].replaceAll(":", ""));
          time.title = full;
          row.append(time);
        }
        const df = element("td", "fr", String(record.dfHz));
        df.title = freq(record.dialHz + (record.mode === "CW" ? record.toneHz ?? record.dfHz : record.dfHz));
        if (record.mode === "CW" && record.confidence != null && record.confidence < .5) row.classList.add("low-confidence");
        const message = element("td", "message", record.message);
        message.title = record.message;
        row.append(element("td", "db", record.snrDb == null ? "—" : String(record.snrDb)), element("td", "dt", record.dtS == null ? "—" : record.dtS.toFixed(2)), df, message);
        fragment.append(row);
      }
      panel.empty.hidden = visible.length > 0 || !configured.length;
      if (!panel.empty.hidden) panel.empty.textContent = retained.length ? "No CQ messages in retained activity" : "No decoded messages yet.";
      panel.body.replaceChildren(fragment);
    }
  }

  observe() {
    return [...this.grid.querySelectorAll(".row")].filter(row => {
      const viewport = row.closest(".rows").getBoundingClientRect();
      const bounds = row.getBoundingClientRect();
      return bounds.width > 0 && bounds.height > 0 && bounds.top >= viewport.top && bounds.bottom <= viewport.bottom;
    }).map(row => {
      const [utc, sgt, db, dt, df, message] = row.children;
      return { sessionId: Number(row.dataset.session), cells: [
        utc.title, sgt.title, row.dataset.mode, df.title, df.textContent, db.textContent, dt.textContent, message.textContent
      ] };
    });
  }
}
