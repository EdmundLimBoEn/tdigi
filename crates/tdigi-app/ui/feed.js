import { cwChoices } from "./cw-choices.js";
import { sharedColumns } from "./history.js";
import { HighlightReducer, customColors } from "./highlights.js";
import { modes, configuredSlices, plannedSlices, sessionPlan, modeKey, freq, groupedFreq } from "./modes.js";

const formatter = timeZone => new Intl.DateTimeFormat("en-GB", {
  timeZone, year: "numeric", month: "2-digit", day: "2-digit",
  hour: "2-digit", minute: "2-digit", second: "2-digit", hourCycle: "h23"
});
const utc = formatter("UTC"), sgt = formatter("Asia/Singapore");
const continuous = mode => ["cw", "rtty", "oli", "psk"].includes(mode);
const inactiveLabels = {
  missingJs8Helpers: "JS8 decoder unavailable · Install js8 and tdigi-js8-text",
  outsideUsableSpan: "Outside usable span",
  disabled: "Disabled in Working Frequencies"
};
function inactiveLabel(state, displayed) {
  if (!displayed.length) return "Not in this band plan";
  if (displayed[0].inactiveReason) return inactiveLabels[displayed[0].inactiveReason];
  if (state.phase === "starting") return "Receiver starting";
  if (state.phase === "stopping") return "Receiver stopping";
  if (state.phase !== "running") return "Receiver stopped";
  if (state.decodingPaused) return "Decoding paused";
  return displayed.some(slice => slice.decoderAvailable) ? "Waiting for signal capture" : "Decoder unavailable";
}
const cq = record => record.js8?.cq ?? /^CQ(?:\s|$)/.test(record.message);
const sameRfContext = (a, b) => a?.receiverId === b?.receiverId && a?.sessionId === b?.sessionId
  && a?.rfEpoch === b?.rfEpoch && a?.sliceId === b?.sliceId;

// One decoder fragment can end a line and start the next. Keep raw records intact.
function textLines(records) {
  const lines = [], latest = new Map(), pendingSpaces = new Set();
  for (const record of records) {
    if (modeKey(record.mode) === "cw" && record.message === " ") {
      pendingSpaces.add(record.slice);
      continue;
    }
    const stamp = Date.parse(record.slotUtc);
    const start = Date.parse(record.markStartUtc ?? record.slotUtc);
    const gap = Math.max(3000, 16800 / (record.wpm || 20));
    for (const [i, text] of record.message.split(/[\r\n]+/).entries()) {
      if (i > 0) latest.delete(record.slice);
      if (!text) continue;
      let line = latest.get(record.slice);
      if (!line || !sameRfContext(record.rfContext, line.rfContext)
          || start - line.lastStamp > gap || record.segment !== line.segment
          || (record.fragmentIndex != null && record.fragmentIndex !== line.lastFragment + 1)
          || record.dialHz !== line.dialHz || Math.abs(record.dfHz - line.dfHz) > 100) {
        line = { ...record, lineIndex: i, message: "" };
        lines.push(line);
        latest.set(record.slice, line);
      } else if (pendingSpaces.has(record.slice)) {
        line.message += " ";
      }
      line.message += text;
      if (record.mode === "CW" && record.confidence != null) {
        line.confidence = Math.min(line.confidence ?? record.confidence, record.confidence);
      }
      line.lastStamp = stamp;
      line.lastFragment = record.fragmentIndex;
    }
    pendingSpaces.delete(record.slice);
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
  constructor(tuneMode, selectCw) {
    this.selectCw = selectCw;
    this.grid = document.getElementById("panels");
    this.filter = document.getElementById("filter");
    this.filter.onchange = () => this.render(this.records ?? [], this.state, true);
    this.panels = new Map();
    this.highlights = new HighlightReducer();
    for (const mode of modes) {
      const pane = element("section", "pane h-" + mode.key);
      pane.dataset.mode = mode.name;
      pane.setAttribute("aria-label", mode.name);
      const header = element("header", "ph");
      const meta = element("span", "meta");
      const engine = element("span", "engine");
      const tune = element("button", "tune-mode", "Listen");
      tune.type = "button";
      tune.hidden = true;
      tune.setAttribute("aria-label", "Listen on " + mode.name);
      tune.onclick = () => tuneMode?.(mode.name);
      header.append(element("span", "m " + mode.key, mode.name), meta, engine, tune);
      const cols = element("tr", "cols");
      for (const [name, key] of mode.columns) {
        const th = element("th", key, name);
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
      const choices = element("div", "cw-choices");
      choices.hidden = true;
      if (mode.key === "cw") pane.append(choices);
      pane.append(rows);
      this.grid.append(pane);
      this.panels.set(mode.key, { pane, meta, engine, tune, choices, rows, body, empty, columns: mode.columns, head: cols });
    }
  }

  setPreferences(snapshot) {
    this.preferences = snapshot;
    this.render(this.records ?? [], this.state);
  }

  setAwards(matches) {
    this.highlights.setAwards(matches);
    this.render(this.records ?? [], this.state, true);
  }

  render(records, state, force = false) {
    if (!state) return;
    this.renderCalls = (this.renderCalls ?? 0) + 1;
    const ended = ["idle", "failed"].includes(state.phase);
    const superseded = ended && state.sessionRevision !== (state.planRevision ?? state.configRevision);
    // Dial tracking updates only the session plan. Keep its last band with the retained rows.
    const last = state.sessionRequested;
    const keepDial = ended && !superseded && state.sessionId && records.length && last?.live &&
      last.source === state.requested?.source && last.centerHz !== state.requested?.centerHz;
    const feedState = keepDial ? { ...state, requested: last } : state;
    const slices = configuredSlices(feedState);
    const planned = plannedSlices(feedState);
    const call = this.preferences && this.preferences.revision === state.configRevision ? this.preferences.settings.station.call : sessionPlan(state)?.stationCall;
    const rules = this.preferences?.settings.highlights;
    this.highlights.ingest(records, state.sessionId);
    const key = JSON.stringify([records.length, records.at(-1)?.sequence, slices, planned, call, state.sliceStates, state.effective?.decoderPath, state.decodingPaused, state.retuning, state.sessionId, state.phase, state.configRevision, state.sessionRevision, superseded, this.preferences?.revision]);
    if (!force && key === this.key) return;
    this.domRenders = (this.domRenders ?? 0) + 1;
    this.key = key;
    this.records = records;
    this.state = state;

    const hiddenModes = new Set(this.preferences?.settings.decode?.hidden_modes ?? []);
    const columns = this.preferences?.settings.decode?.columns ?? {call:true,entity:true,prefix:false,distance:true,bearing:false};
    const hidden = mode => hiddenModes.has(mode === "oli" ? "OLIVIA" : modes.find(item => item.key === mode)?.name);
    this.history?.begin(hidden, columns);
    for (const [mode, panel] of this.panels) {
      panel.pane.hidden = hidden(mode);
      for (const cell of panel.head.children ?? []) if (cell.className in columns) cell.hidden = !columns[cell.className];
      if (panel.pane.hidden) {
        panel.pane.dataset.active = "false";
        panel.meta.textContent = panel.meta.title = "Hidden in settings";
        panel.body.replaceChildren(document.createDocumentFragment());
        continue;
      }
      const configured = slices.filter(slice => slice.key === mode);
      const retained = superseded ? [] : records.filter(record => modeKey(record.mode) === mode &&
        (sessionPlan(state)?.source === "file" || sessionPlan(state)?.live === false || !sessionPlan(state)?.source || configured.some(slice => slice.dialHz === record.dialHz)));
      const lines = continuous(mode) ? textLines(retained) : retained;
      // CQ is a message-based filter, not a filter on continuous text.
      this.history?.records.push(...lines);
      const visible = this.filter.value === "mine" ? lines.filter(r => this.highlights.flagsFor(r, call).own_call)
        : this.filter.value === "cq" && !continuous(mode) ? lines.filter(cq) : lines;
      panel.pane.dataset.slices = configured.map(slice => slice.name).join(",");
      const pauseLabels = {outsideUsableSpan: "Outside usable span", centreUnverified: "Centre unverified"};
      const paused = configured.filter(slice => pauseLabels[slice.phase]);
      const available = state.phase === "running" && !state.decodingPaused && configured.some(slice => slice.decoderAvailable && slice.phase === "capturing");
      const displayed = configured.length ? configured : planned.filter(slice => slice.key === mode);
      panel.tune.hidden = sessionPlan(state)?.source !== "webSdr" || (configured.length > 0 && !paused.length);
      panel.tune.disabled = state.retuning || ["starting","stopping"].includes(state.phase) || (state.phase === "running" && Object.keys(state.kiwiSlices ?? {}).length > 0);
      panel.pane.dataset.active = String(available);
      panel.pane.classList.toggle("inactive", !available);
      if (mode === "cw" && this.selectCw) {
        const disabled = state.retuning || ["starting", "stopping"].includes(state.phase);
        const signature = JSON.stringify([disabled, configured.map(s => [s.name, s.decoder])]);
        if (signature !== panel.choiceKey) {
          panel.choiceKey = signature;
          cwChoices(panel.choices, configured, this.selectCw, disabled);
        }
      }
      const latestCw = mode === "cw" ? retained.at(-1) : null;
      const count = available ? (mode === "cw" && latestCw?.wpm != null ? "~" + Math.round(latestCw.wpm) + " WPM"
        : continuous(mode) ? lines.length + (lines.length === 1 ? " line" : " lines")
        : mode === "js8" ? retained.reduce((n, record) => n + (record.js8?.frames?.length ?? 1), 0) + " frames"
        : retained.length + " decodes") : inactiveLabel(state, displayed);
      const reasons = [...new Set(paused.map(slice => pauseLabels[slice.phase]))];
      panel.meta.textContent = displayed.length ? displayed.map(slice => groupedFreq(slice.dialHz) + (slice.profile ? " · " + slice.profile : "")).join(" / ") + " · " +
        (configured.length && paused.length === configured.length ? reasons.join(" / ") : [count, ...reasons].join(" · ")) : count;
      panel.meta.title = panel.meta.textContent;
      panel.engine.textContent = configured.length ? "engine: " + [...new Set(configured.map(slice => slice.decoder))].join(", ") : "";
      panel.engine.title = configured.length && ["ft8", "ft4"].includes(mode) ? state.effective?.decoderPath ?? "" : "";
      if (this.history?.hidden.has(mode) || (this.history?.mode && this.history.mode !== mode)) {
        panel.body.replaceChildren();
        continue;
      }
      const combined = this.history && !this.history.mode;
      const fragment = document.createDocumentFragment();
      for (const record of [...visible].reverse()) {
        this.rowsBuilt = (this.rowsBuilt ?? 0) + 1;
        const row = element("tr", "row");
        row.dataset.session = record.sessionId;
        row.dataset.mode = record.mode;
        const highlight = this.highlights.classify(record, call, rules);
        if (highlight) {
          row.classList.add(highlight.rule === "own_call" ? "own" : highlight.rule);
          if (highlight.rule.startsWith("award_")) row.dataset.award = highlight.rule;
          if (highlight.fg && highlight.bg) {
            row.dataset.highlight = highlight.rule;
            if (customColors(highlight)) row.dataset.customHighlight = "true";
            row.style.setProperty("--highlight-fg",highlight.fg);
            row.style.setProperty("--highlight-bg",highlight.bg);
          }
          row.title = highlight.label;
        }
        if (record.js8?.complete === false) row.dataset.partial = "true";
        const stamp = new Date(record.slotUtc);
        for (const [, key] of combined ? sharedColumns : panel.columns) {
          let cell;
          if (key === "mode") {
            cell = element("td", key, record.mode);
            cell.title = panel.meta.title;
          } else if (key === "utc" || key === "sgt") {
            const full = (key === "utc" ? utc : sgt).format(stamp);
            cell = element("td", key, full.match(/\d{2}:\d{2}:\d{2}/)[0] + (stamp.getMilliseconds() ? "." + String(stamp.getMilliseconds()).padStart(3,"0").replace(/0+$/, "") : ""));
            cell.title = full;
          } else if (key === "fr") {
            const absolute = record.dialHz + (record.mode === "CW" ? record.toneHz ?? record.dfHz : record.dfHz);
            cell = element("td", key, combined || mode === "ft8" || mode === "ft4" ? String(Math.round(absolute - record.dialHz)) : groupedFreq(absolute));
            cell.title = freq(absolute);
            cell.dataset.dfHz = record.dfHz;
          } else if (key === "db") {
            cell = element("td", key, record.snrDb == null ? "—" : (record.snrDb >= 0 ? "+" : "") + record.snrDb);
          } else if (key === "dt") {
            cell = element("td", key, record.dtS == null ? "—" : record.dtS.toFixed(1));
          } else if (key === "call") {
            cell = element("td", key, record.dxInfo?.call ?? record.parsedMessage?.sender ?? record.call ?? "—");
          } else if (key === "entity" || key === "prefix") {
            cell = element("td", key, record.dxInfo?.[key] ?? "—");
            if (record.dxInfo?.[key]) cell.title = record.dxInfo[key];
          } else if (key === "distance" || key === "bearing") {
            const value = key === "distance" ? record.dxInfo?.distanceKm : record.dxInfo?.bearingDeg;
            cell = element("td", key, value == null ? "" : (record.dxInfo.approximate ? "~" : "") + (key === "bearing" ? value + "°" : value.toLocaleString("en-US")));
            if (record.dxInfo?.approximate && value != null) cell.title = "Approximate: DXCC country centre";
          } else {
            cell = element("td", key, record.message);
            cell.title = highlight ? highlight.label + " · " + record.message : record.message;
            if (record.js8?.complete === false) cell.title += " (Incomplete frame sequence)";
            if (record.lowConfidence) {
              cell.dataset.lowConfidence = "true";
              cell.title = "Low confidence · " + cell.title;
            }
            if (highlight || record.lowConfidence) cell.setAttribute("aria-label", cell.title);
          }
          if (key in columns) cell.hidden = !columns[key];
          row.append(cell);
        }
        if (record.mode === "CW" && record.confidence != null && record.confidence < .5) row.classList.add("low-confidence");
        this.history?.add(row, record);
        if (!combined) fragment.append(row);
      }
      panel.empty.hidden = visible.length > 0 || !configured.length;
      if (!panel.empty.hidden) panel.empty.textContent = !lines.length ? "No decoded messages yet." : this.filter.value === "mine" ? "No messages for my call." : "No CQ messages in retained activity";
      panel.body.replaceChildren(fragment);
    }
    this.history?.finish();
  }

  observe() {
    return [...this.grid.querySelectorAll(".row")].filter(row => {
      const viewport = row.closest(".rows").getBoundingClientRect();
      const bounds = row.getBoundingClientRect();
      return bounds.width > 0 && bounds.height > 0 && bounds.top >= viewport.top && bounds.bottom <= viewport.bottom;
    }).map(row => {
      const cell = key => row.querySelector("." + key);
      return { sessionId: Number(row.dataset.session), cells: [
        cell("utc").title, cell("sgt").title, row.dataset.mode, cell("fr").title, cell("fr").dataset.dfHz.toString(), cell("db")?.textContent ?? "—", cell("dt")?.textContent ?? "—", cell("message").textContent
      ] };
    });
  }
}
