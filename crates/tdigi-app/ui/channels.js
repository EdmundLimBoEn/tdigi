import { awardQuery, bandFor, groupedFreq } from "./modes.js";

const el = id => document.getElementById(id);
const active = phase => ["starting", "running", "stopping"].includes(phase);

function displayRecords(records) {
  const result = [], latest = new Map(), spaces = new Set();
  for (const record of records) {
    if (record.mode !== "CW") { result.push(record); continue; }
    const key = JSON.stringify([record.channelId, record.slice, record.dialHz]);
    if (record.message === " ") { spaces.add(key); continue; }
    const stamp = Date.parse(record.slotUtc);
    const start = Date.parse(record.markStartUtc ?? record.slotUtc);
    let line = latest.get(key);
    if (!line || start - line.lastStamp > Math.max(3000, 16800 / (record.wpm || 20)) || Math.abs(record.dfHz - line.dfHz) > 100) {
      line = {...record, message: "", lastStamp: stamp};
      result.push(line);
      latest.set(key, line);
    } else if (spaces.has(key)) line.message += " ";
    spaces.delete(key);
    line.message += record.message;
    line.lastStamp = stamp;
  }
  return result;
}

export class ChannelsView {
  constructor(invoke, state, bands) {
    this.invoke = invoke;
    this.state = state;
    this.bands = bands;
    this.snapshot = {revision: -1, channels: [], records: []};
    this.awards = new Map();
    this.awardRequest = 0;
    el("channels-toggle").onclick = () => {
      const open = el("channel-panel").hidden;
      el("channel-panel").hidden = !open;
      el("channel-feed").hidden = !open;
      el("panels").hidden = open;
      el("channels-toggle").setAttribute("aria-expanded", String(open));
      this.render();
    };
    el("channel-form").onsubmit = async event => {
      event.preventDefault();
      const id = el("channel-name").value.trim();
      if (!id) return;
      await this.command("start_selected_channel", {id});
    };
    el("channel-filter").onchange = () => this.renderRecords();
    el("filter").addEventListener("change", () => this.renderRecords());
    try {
      const saved = Number(localStorage.getItem("tdigi.channelLimit"));
      if (Number.isInteger(saved) && saved >= 1 && saved <= 128) el("channel-limit").value = String(saved);
    } catch (_) {}
    el("channel-limit").oninput = () => {
      const value = Number(el("channel-limit").value);
      if (Number.isInteger(value) && value >= 1 && value <= 128) {
        try { localStorage.setItem("tdigi.channelLimit", String(value)); } catch (_) {}
      }
      this.renderWarning();
    };
  }

  async command(name, args) {
    const error = el("channel-error");
    error.hidden = true;
    try { await this.invoke(name, args); }
    catch (problem) { error.textContent = problem.message ?? String(problem); error.hidden = false; }
  }

  update(snapshot) {
    if (snapshot.revision < this.snapshot.revision) return;
    const previous = this.snapshot.records.at(-1)?.sequence;
    this.snapshot = snapshot;
    this.render();
    if (previous !== snapshot.records.at(-1)?.sequence) void this.refreshAwards();
  }

  async refreshAwards() {
    const request = ++this.awardRequest;
    const records = this.snapshot.records.filter(record => record.parsedMessage?.sender);
    try {
      const matches = await this.invoke("lookup_awards", {queries: records.map(record => awardQuery(record, this.bands()))});
      if (request === this.awardRequest) {
        this.awards = new Map(records.map((record, index) => [record.sequence, matches[index]]));
        this.renderRecords();
      }
    } catch (_) {
      if (request === this.awardRequest) this.awards = new Map();
    }
  }

  renderWarning() {
    const limit = Number(el("channel-limit").value);
    const count = this.snapshot.channels.filter(channel => active(channel.phase)).length + Number(active(this.state()?.phase));
    el("channel-warning").hidden = !Number.isInteger(limit) || limit < 1 || count <= limit;
  }

  render() {
    const state = this.state();
    const plan = state?.requested;
    el("channel-add").disabled = !plan;
    el("channel-source").textContent = plan ? [plan.label, groupedFreq(plan.dialHz), plan.slices.map(slice => slice.mode).join(" / ")].join(" · ") : "pending:channel.select_source";
    this.renderWarning();
    const signature = JSON.stringify(this.snapshot.channels);
    if (signature !== this.channelSignature) {
      this.channelSignature = signature;
      this.renderChannels();
    }
    const filter = el("channel-filter"), selected = filter.value;
    const ids = new Set([...this.snapshot.channels.map(channel => channel.id), ...this.snapshot.records.map(record => record.channelId)]);
    const filterSignature = JSON.stringify([...ids].sort());
    if (filterSignature !== this.filterSignature) {
      this.filterSignature = filterSignature;
      const options = [new Option("pending:channel.all", "all"), ...[...ids].sort().map(id => new Option(id === "primary" ? "pending:channel.primary" : id, id))];
      filter.replaceChildren(...options);
      filter.value = ids.has(selected) ? selected : "all";
    }
    this.renderRecords();
  }

  renderChannels() {
    const list = document.createDocumentFragment();
    for (const channel of this.snapshot.channels) {
      const entry = document.createElement("div");
      entry.className = "channel-entry";
      const name = document.createElement("strong");
      name.textContent = channel.id;
      name.title = channel.id;
      const detail = document.createElement("span");
      detail.className = "channel-detail";
      detail.textContent = [channel.radioId, channel.receiverId, groupedFreq(channel.dialHz), channel.modes.join(" / ")].join(" · ");
      detail.title = detail.textContent;
      const phase = document.createElement("output");
      phase.textContent = "pending:channel.phase." + channel.phase;
      phase.className = "channel-phase";
      phase.setAttribute("data-phase", channel.phase);
      const error = document.createElement("span");
      error.textContent = channel.error ?? "";
      error.className = "channel-error-detail";
      error.hidden = !channel.error;
      const start = document.createElement("button");
      start.type = "button";
      start.textContent = "pending:channel.start";
      start.disabled = active(channel.phase);
      start.onclick = () => void this.command("restart_channel", {id: channel.id});
      const stop = document.createElement("button");
      stop.type = "button";
      stop.textContent = "pending:channel.stop";
      stop.disabled = !["starting", "running"].includes(channel.phase);
      stop.onclick = () => void this.command("stop_channel", {id: channel.id});
      const remove = document.createElement("button");
      remove.type = "button";
      remove.textContent = "pending:channel.remove";
      remove.disabled = channel.phase === "stopping";
      remove.onclick = () => void this.command("remove_channel", {id: channel.id});
      entry.append(name, detail, phase, start, stop, remove, error);
      list.append(entry);
    }
    el("channel-list").replaceChildren(list);
  }

  renderRecords() {
    const selected = el("channel-filter").value;
    const cqOnly = el("filter").value === "cq";
    const rows = document.createDocumentFragment();
    for (const record of displayRecords(this.snapshot.records).reverse()) {
      if (selected !== "all" && record.channelId !== selected) continue;
      if (cqOnly && !/^CQ(?:\s|$)/.test(record.message)) continue;
      const row = document.createElement("tr");
      row.className = "row";
      row.title = [record.radioId, record.receiverId].join(" · ");
      const status = this.awards.get(record.sequence)?.status;
      const needed = status && (!status.entityWorked ? "entity" : !status.bandWorked ? "band" : !status.modeWorked ? "mode" : !status.entityConfirmed || (status.bandModeWorked && !status.bandModeConfirmed) ? "unconfirmed" : null);
      if (needed) row.classList.add("award_" + needed);
      else if (/^CQ(?:\s|$)/.test(record.message)) row.classList.add("cq");
      const band = bandFor(this.bands(), record.dialHz + record.dfHz);
      const values = [record.slotUtc.slice(11, 19), (record.channelId === "primary" ? "pending:channel.primary" : record.channelId) + (band ? " · " + band.meters + " m" : ""), record.mode, groupedFreq(record.dialHz + record.dfHz), record.snrDb ?? "—", record.dtS == null ? "—" : record.dtS.toFixed(1), record.message];
      for (const [index, value] of values.entries()) {
        const cell = document.createElement("td");
        cell.textContent = String(value);
        if (index === values.length - 1) cell.className = "message";
        row.append(cell);
      }
      rows.append(row);
    }
    el("channel-records").replaceChildren(rows);
  }
}
