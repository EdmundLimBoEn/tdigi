import { modes, configuredSlices, plannedSlices, sessionPlan, modeKey, freq } from "./modes.js";

const formatter = timeZone => new Intl.DateTimeFormat("en-GB", {
  timeZone, year: "numeric", month: "2-digit", day: "2-digit",
  hour: "2-digit", minute: "2-digit", second: "2-digit", hourCycle: "h23"
});
const utc = formatter("UTC"), sgt = formatter("Asia/Singapore");
const continuous = mode => ["cw", "rtty", "oli", "psk"].includes(mode);
const cq = record => record.js8?.cq ?? /^CQ(?:\s|$)/.test(record.message);

// CW events are characters/prosigns; keep them as raw records but present
// contiguous text by slice. A long silent interval starts a new line.
function textLines(records) {
  const lines = [], latest = new Map(), pendingSpaces = new Set();
  for (const record of records) {
    if (modeKey(record.mode) === "cw" && record.message === " ") {
      pendingSpaces.add(record.slice);
      continue;
    }
    const stamp = Date.parse(record.slotUtc);
    const start = Date.parse(record.markStartUtc ?? record.slotUtc);
    let line = latest.get(record.slice);
    const gap = Math.max(3000, 16800 / (record.wpm || 20));
    if (!line || start - line.lastStamp > gap || record.segment !== line.segment || (record.fragmentIndex != null && record.fragmentIndex !== line.lastFragment + 1) || record.dialHz !== line.dialHz
        || Math.abs(record.dfHz - line.dfHz) > 100) {
      line = { ...record, message: "", lastStamp: stamp };
      lines.push(line);
      latest.set(record.slice, line);
    } else if (pendingSpaces.has(record.slice)) {
      line.message += " ";
    }
    pendingSpaces.delete(record.slice);
    line.message += record.message;
    line.lastStamp = stamp;
    line.lastFragment = record.fragmentIndex;
  }
  return lines;
}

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
      for (const name of continuous(mode.key) ? ["UTC", "Freq", "Text"] : mode.key === "js8" ? ["UTC", "SNR", "Freq", "Call", "Message"] : ["UTC", "SGT", "dB", "DT", "Freq", "Message"]) {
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
      pane.append(rows);
      this.grid.append(pane);
      this.panels.set(mode.key, { pane, meta, engine, rows, body, empty });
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
      const lines = continuous(mode) ? textLines(retained) : retained;
      // CQ is a message-based filter, not a filter on continuous CW text.
      const visible = this.filter.value === "cq" && !continuous(mode) ? lines.filter(cq) : lines;
      panel.pane.dataset.slices = configured.map(slice => slice.name).join(",");
      const available = configured.some(slice => slice.decoderAvailable && state.sliceStates?.[slice.name]);
      const displayed = configured.length ? configured : planned.filter(slice => slice.key === mode);
      panel.pane.dataset.active = String(available);
      panel.pane.classList.toggle("inactive", !available);
      panel.meta.textContent = displayed.length ? displayed.map(slice => freq(slice.dialHz) + (slice.profile ? " · " + slice.profile : "")).join(" / ") + " · " + (available ? (continuous(mode) ? lines.length + (lines.length === 1 ? " line" : " lines") : mode === "js8" ? retained.reduce((n, record) => n + (record.js8?.frames?.length ?? 1), 0) + " frames" : retained.length + " decodes") : "Inactive") : "Inactive";
      panel.engine.textContent = configured.length ? "engine: " + [...new Set(configured.map(slice => slice.decoder))].join(", ") : "";
      panel.engine.title = configured.length && ["ft8", "ft4"].includes(mode) ? state.effective?.decoderPath ?? "" : "";
      const fragment = document.createDocumentFragment();
      for (const record of [...visible].reverse()) {
        const row = element("tr", "row");
        row.dataset.session = record.sessionId;
        row.dataset.mode = record.mode;
        if (record.js8?.complete === false) row.dataset.partial = "true";
        if (cq(record)) row.classList.add("cq");
        else if (call && record.message.split(/\s+/).some(token => token.replace(/^<([^<>]+)>$/, "$1").toUpperCase() === call.toUpperCase())) row.classList.add("own");
        const stamp = new Date(record.slotUtc);
        for (const formatter of continuous(mode) || mode === "js8" ? [utc] : [utc, sgt]) {
          const full = formatter.format(stamp);
          const time = element("td", "time", full.match(/\d{2}:\d{2}:\d{2}/)[0].replaceAll(":", ""));
          time.title = full;
          row.append(time);
        }
        const df = element("td", "fr", continuous(mode) || mode === "js8" ? freq(record.dialHz + record.dfHz) : String(record.dfHz));
        df.title = freq(record.dialHz + record.dfHz);
        const message = element("td", "message", record.message);
        message.title = record.message;
        if (record.js8?.complete === false) message.title += " (Incomplete frame sequence)";
        if (continuous(mode)) {
          row.append(df, message);
        } else if (mode === "js8") {
          row.append(element("td", "db", String(record.snrDb)), df, element("td", "call", record.js8?.sender ?? ""), message);
        } else row.append(element("td", "db", record.snrDb == null ? "—" : String(record.snrDb)), element("td", "dt", record.dtS == null ? "—" : record.dtS.toFixed(2)), df, message);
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
      if (continuous(modeKey(row.dataset.mode))) {
        const [utc, df, message] = row.children;
        return { sessionId: Number(row.dataset.session), cells: [
          utc.title, "", row.dataset.mode, df.title, df.textContent, "—", "—", message.textContent
        ] };
      }
      if (modeKey(row.dataset.mode) === "js8") {
        const [utc, db, df, , message] = row.children;
        return { sessionId: Number(row.dataset.session), cells: [
          utc.title, "", row.dataset.mode, df.title, df.textContent, db.textContent, "—", message.textContent
        ] };
      }
      const [utc, sgt, db, dt, df, message] = row.children;
      return { sessionId: Number(row.dataset.session), cells: [
        utc.title, sgt.title, row.dataset.mode, df.title, df.textContent, db.textContent, dt.textContent, message.textContent
      ] };
    });
  }
}
