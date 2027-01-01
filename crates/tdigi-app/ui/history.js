import { modes, groupedFreq, modeKey } from "./modes.js";

const el = id => document.getElementById(id);
const sender = record => record.dxInfo?.call ?? record.parsedMessage?.sender ?? record.call;
const absolute = record => record.dialHz + (record.toneHz ?? record.dfHz);
const stamp = record => record.slotUtc.slice(11).replace(/(\.\d*?)0+Z$/, "$1Z").replace(/\.?Z$/, "");
const identity = r => JSON.stringify([r.sessionId, r.sequence, r.slice, r.lineIndex]);

export const sharedColumns = [
  ["UTC", "utc"], ["SGT", "sgt"], ["Mode", "mode"], ["dB", "db"], ["DT", "dt"],
  ["Hz", "fr"], ["Message", "message"], ["Call", "call"], ["DXCC", "entity"],
  ["Prefix", "prefix"], ["km", "distance"], ["Bearing", "bearing"]
];

export function newestFirst(a, b) {
  return Date.parse(b.slotUtc) - Date.parse(a.slotUtc) || absolute(a) - absolute(b) || b.sequence - a.sequence;
}

export function related(records, selected) {
  const call = sender(selected);
  if (!call || call.startsWith("<")) return [];
  return records.filter(r => r.sessionId === selected.sessionId && sender(r) === call).sort(newestFirst);
}

function node(tag, text) {
  const n = document.createElement(tag);
  n.textContent = text;
  return n;
}

export class History {
  constructor(feed, scope, invoke) {
    this.invoke = invoke;
    this.uploads = node("div", "");
    this.uploads.className = "qrz-contacts";
    this.uploads.setAttribute("aria-live", "polite");
    this.contact = el("log-contact");
    el("contact-cancel").onclick = () => this.contact.close();
    el("contact-form").onsubmit = event => this.log(event);
    this.feed = feed;
    this.scope = scope;
    this.hidden = new Set();
    this.combined = el("combined");
    this.inspector = el("inspector");
    this.buttons = new Map();
    for (const [title, key] of sharedColumns) {
      const th = node("th", title);
      th.className = key;
      th.scope = "col";
      this.combined.querySelector("tr").append(th);
    }
    el("all-modes").onclick = () => this.activate(null);
    el("inspector-toggle").onclick = event => {
      this.inspector.hidden = !this.inspector.hidden;
      event.currentTarget.setAttribute("aria-pressed", String(!this.inspector.hidden));
    };
    for (const {key, name} of modes) {
      const button = node("button", name);
      button.onclick = () => this.activate(key);
      const label = node("label", "");
      const check = document.createElement("input");
      check.type = "checkbox";
      check.checked = true;
      check.onchange = () => {
        if (check.checked) this.hidden.delete(key);
        else this.hidden.add(key);
        this.activate(check.checked ? key : null);
      };
      label.append(check, name);
      el("pane-checks").append(label);
      el("mode-tabs").append(button);
      this.buttons.set(key, {button, check});
    }
    feed.history = this;
  }

  activate(key) {
    this.mode = key;
    this.spots?.activate(key === "spots");
    this.combined.scrollTop = 0;
    this.refresh();
  }

  refresh() {
    this.feed.render(this.feed.records ?? [], this.feed.state, true);
  }

  begin(hidden, columns) {
    if (this.mode && hidden(this.mode)) this.mode = null;
    const enabled = modes.filter(m => !hidden(m.key));
    if (enabled.length && enabled.every(m => this.hidden.has(m.key))) this.hidden.delete(enabled[0].key);
    const shown = enabled.filter(m => !this.hidden.has(m.key));
    for (const [key, {button, check}] of this.buttons) {
      button.hidden = hidden(key) || this.hidden.has(key);
      button.setAttribute("aria-pressed", String(this.mode === key));
      check.checked = !button.hidden;
      check.disabled = hidden(key) || (check.checked && shown.length === 1);
    }
    el("all-modes").setAttribute("aria-pressed", String(!this.mode));
    this.combined.hidden = !!this.mode;
    for (const th of this.combined.querySelectorAll("th")) th.hidden = columns[th.className] === false;
    const top = this.combined.getBoundingClientRect().top;
    const anchor = this.combined.scrollTop > 0 && this.entries?.find(e => e.row.getBoundingClientRect().bottom > top);
    this.anchor = anchor && {key:anchor.row.dataset.rowKey, y:anchor.row.getBoundingClientRect().top};
    this.entries = [];
    this.records = [];
    this.focusKey = document.activeElement?.dataset.rowKey;
  }

  add(row, record) {
    row.tabIndex = -1;
    row.dataset.rowKey = identity(record);
    row.onclick = () => this.select(record);
    row.onkeydown = event => {
      if (event.key === "ArrowUp" || event.key === "ArrowDown") {
        event.preventDefault();
        const next = event.key === "ArrowUp" ? row.previousElementSibling : row.nextElementSibling;
        if (next) {
          next.click();
          next.focus({preventScroll:true});
          next.scrollIntoView({block:"nearest"});
        }
      }
      if (event.key === "Enter" || event.key === " ") {
        event.preventDefault();
        this.select(record);
      }
    };
    this.entries.push({row, record});
  }

  finish() {
    for (const [key, {button}] of this.buttons) {
      const panel = this.feed.panels.get(key);
      button.title = panel.meta.textContent;
      panel.pane.hidden = key !== this.mode;
    }
    this.entries.sort((a, b) => newestFirst(a.record, b.record));
    this.combined.querySelector("tbody").replaceChildren(...(this.mode ? [] : this.entries.map(e => e.row)));
    this.combined.querySelector(".empty").hidden = this.entries.length > 0;
    if (this.anchor) {
      const row = this.entries.find(e => e.row.dataset.rowKey === this.anchor.key)?.row;
      if (row) this.combined.scrollTop += row.getBoundingClientRect().top - this.anchor.y;
    }
    if (this.mode === "spots") {
      this.spots.inspect();
      return;
    }
    const match = this.entries.find(e => e.row.dataset.rowKey === this.selected);
    this.select((match ?? this.entries[0])?.record, !!match);
    if (this.focusKey) this.entries.find(e => e.row.dataset.rowKey === this.focusKey)?.row.focus({preventScroll:true});
  }

  select(record, pinned = true) {
    this.selected = pinned && record ? identity(record) : null;
    const previous = this.scope.selection;
    const scroll = previous && record && previous.sessionId === record.sessionId &&
      sender(previous) === sender(record) ? this.inspector.scrollTop : 0;
    this.inspector.replaceChildren(node("h2", "Selected signal"));
    this.scope.selection = record;
    this.scope.markSelection();
    if (!record) {
      this.inspector.append(node("p", "Select a message to see station details."));
      return;
    }
    for (const entry of this.entries) {
      entry.row.tabIndex = entry.record === record ? 0 : -1;
      entry.row.setAttribute("aria-selected", String(entry.record === record));
    }
    const dx = record.dxInfo;
    this.inspector.append(node("strong", sender(record) || record.mode), node("p", dx?.entity || (record.spot ? "Unknown DXCC" : stamp(record) + " UTC")));
    const details = node("dl", "");
    const approx = dx?.approximate ? "~" : "";
    for (const [name, value] of [
      ["Freq (Hz)", groupedFreq(absolute(record))], ["Grid", record.parsedMessage?.grid],
      ["Distance", dx?.distanceKm == null ? null : approx + dx.distanceKm.toLocaleString("en-US") + " km"],
      ["Bearing", dx?.bearingDeg == null ? null : approx + dx.bearingDeg + "°"]
    ]) if (value != null) details.append(node("dt", name), node("dd", value));
    if (record.spot) {
      for (const [name, value] of [["UTC", record.spot.utc], ["Spotter", record.spot.spotter],
          ["Mode", record.spot.mode], ["Band", record.spot.band], ["Award", record.award]]) {
        if (value) details.append(node("dt", name), node("dd", value));
      }
    }
    this.inspector.append(details);
    if (record.spot?.comment) this.inspector.append(node("p", record.spot.comment));
    if (record.notice) this.inspector.append(node("p", record.notice));
    const matches = related(this.records, record);
    if (!matches.length) return;
    this.inspector.append(node("h2", "Heard in this session"));
    const list = node("div", "");
    for (const item of matches) {
      const button = node("button", stamp(item));
      button.title = item.message;
      button.append(node("span", item.mode), node("span", item.snrDb == null ? "—" : (item.snrDb > 0 ? "+" : "") + item.snrDb + " dB"));
      button.onclick = () => {
        this.selected = identity(item);
        this.hidden.delete(modeKey(item.mode));
        this.feed.filter.value = "all";
        this.activate(null);
        this.combined.querySelector('[aria-selected="true"]')?.scrollIntoView({block:"center"});
      };
      list.append(button);
    }
    this.inspector.append(list, node("h2", "QRZ Logbook"), this.uploads);
    if (this.call !== sender(record)) {
      this.call = sender(record);
      this.uploads.replaceChildren();
      void this.refreshUploads();
    }
    const log = node("button", "Log completed QSO…");
    log.onclick = () => this.openContact(record);
    this.inspector.append(log);
    this.inspector.scrollTop = scroll;
  }

  async refreshUploads() {
    clearTimeout(this.timer);
    const call = this.call;
    const request = this.request = Symbol();
    try {
      const rows = await this.invoke("qrz_history", {call});
      if (request !== this.request) return;
      this.uploads.replaceChildren(...rows.map(row => {
        const date = row.date.replace(/(....)(..)(..)/, "$1-$2-$3");
        const time = row.time.replace(/(..)(..)(..)/, "$1:$2:$3");
        const item = node("p", date + " " + time + " UTC · " + row.band + " · " +
          row.state + (row.reason ? " · " + row.reason : ""));
        if (row.state === "failed") {
          const retry = node("button", "Upload to QRZ");
          retry.onclick = async () => {
            clearTimeout(this.timer);
            retry.disabled = true;
            try {
              await this.invoke("retry_qrz_upload", {id:row.id});
            } catch {
              // Refresh the persisted failure reason even if a retry fails.
            }
            await this.refreshUploads();
          };
          item.append(retry);
        }
        return item;
      }));
      if (rows.some(row => row.state !== "uploaded")) {
        this.timer = setTimeout(() => this.refreshUploads(), 5000);
      }
    } catch {
      if (request === this.request) this.uploads.textContent = "QRZ history unavailable.";
    }
  }

  openContact(record) {
    this.target = record;
    const form = el("contact-form");
    form.reset();
    el("contact-manual").hidden = Boolean(record);
    form.elements.call.disabled = Boolean(record);
    el("contact-summary").textContent = record ? sender(record) + " · " + record.mode : "";
    el("contact-error").textContent = "";
    const start = new Date(record?.slotUtc ?? Date.now());
    form.elements.start.value = start.toISOString().slice(0,19);
    form.elements.end.value = new Date(Math.max(Date.now(), start.getTime())).toISOString().slice(0,19);
    form.elements.hz.value = record ? Math.round(absolute(record)) : "";
    form.elements.grid.value = record?.parsedMessage?.grid ?? "";
    this.contact.showModal();
  }

  async log(event) {
    event.preventDefault();
    if (this.logging) return;
    const fields = event.target.elements;
    const utc = field => new Date(field.value + "Z").toISOString();
    const qso = {
      dxCall:this.target ? sender(this.target) : fields.call.value.trim(),
      mode:this.target?.mode ?? fields.mode.value, dxGrid:fields.grid.value.trim(),
      txFrequencyHz:Number(fields.hz.value), timeOn:utc(fields.start), timeOff:utc(fields.end),
      reportSent:fields.sent.value.trim(), reportReceived:fields.received.value.trim()
    };
    for (const [key, field] of Object.entries({myCall:"station",myGrid:"mygrid",
      operatorCall:"operator",comments:"comment",qslSent:"qslSent",qslReceived:"qslReceived"})) {
      if (fields[field]?.value) qso[key] = fields[field].value;
    }
    this.logging = true;
    el("contact-cancel").disabled = true;
    try {
      await this.invoke("wsjtx_log_qso", {qso, manual:event.submitter?.value === "upload"});
      this.contact.close("saved");
    } catch (error) {
      el("contact-error").textContent = error.message || "Could not log contact.";
    } finally {
      this.logging = false;
      el("contact-cancel").disabled = false;
      if (this.call) void this.refreshUploads();
    }
  }
}
