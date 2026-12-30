const el = id => document.getElementById(id);
const awards = {needed:"Needed", new_band:"New band", new_mode:"New mode", worked:"Worked", unknown:"Unknown"};
const key = s => JSON.stringify([s.utc, s.frequency_hz, s.call, s.spotter, s.comment]);
const khz = s => s.frequency_khz.toFixed(s.frequency_hz % 100 ? 3 : 1);
const detail = s => [s.utc, khz(s) + " kHz", s.call, s.entity, awards[s.credit], "via " + s.spotter, s.locator, s.comment].filter(Boolean).join(" · ");

export function sgt(utc) {
  return String((Number(utc.slice(0, 2)) + 8) % 24).padStart(2, "0") + utc.slice(2, 5);
}

export function filterSpots(spots, band, mode, needed) {
  return spots.filter(s => (!band || s.band === band) && (!mode || s.mode === mode) && (!needed || s.needed));
}

export function markerGroups(spots, view) {
  const groups = new Map();
  for (const spot of spots) {
    const x = (spot.frequency_hz - view.low) / view.span;
    if (x < 0 || x > 1) continue;
    if (!groups.has(x)) groups.set(x, []);
    groups.get(x).push(spot);
  }
  return groups;
}

function options(id, label, values) {
  const input = el(id), chosen = input.value;
  const items = [...new Set([...values, chosen].filter(Boolean))].sort((a,b) => a.localeCompare(b, "en", {numeric:true}));
  if (input.dataset.items === items.join(",")) return;
  input.dataset.items = items.join(",");
  input.replaceChildren(new Option(label, ""), ...items.map(item => new Option(item, item)));
  input.value = chosen;
}

function spotRow(spot, id) {
  const row = document.createElement("tr");
  row.className = "row";
  row.dataset.spot = id;
  row.dataset.credit = spot.credit;
  row.title = detail(spot);
  for (const value of [spot.utc.slice(0,5), sgt(spot.utc), khz(spot), spot.call, spot.band, spot.mode,
      spot.entity, awards[spot.credit], spot.spotter, spot.comment]) {
    const cell = document.createElement("td");
    cell.textContent = value ?? "—";
    row.append(cell);
  }
  row.onkeydown = event => {
    if (event.key === "Enter" || event.key === " ") {
      event.preventDefault();
      row.click();
    } else if (["ArrowUp","ArrowDown"].includes(event.key)) {
      event.preventDefault();
      const next = event.key === "ArrowUp" ? row.previousElementSibling : row.nextElementSibling;
      next?.focus();
    }
  };
  return row;
}

export class Spots {
  constructor(history, listener, invoke) {
    this.history = history;
    this.listener = listener;
    this.invoke = invoke;
    this.all = this.visible = [];
    this.tab = document.createElement("button");
    this.tab.textContent = "Spots";
    this.tab.onclick = () => history.activate("spots");
    el("mode-tabs").append(this.tab);
    history.spots = this;
    history.scope.drawSpots = () => this.markers();
    for (const id of ["spot-band", "spot-mode", "spot-needed"]) el(id).onchange = () => {
      el("spots").scrollTop = 0;
      this.render();
    };
  }

  activate(active) {
    this.tab.setAttribute("aria-pressed", String(active));
    el("spots").hidden = el("spot-filters").hidden = !active;
    for (const id of ["filter","columns","pane-menu","panes"]) el(id).hidden = active;
    if (active) this.render();
  }

  async refresh() {
    if (this.busy) return;
    this.busy = true;
    try {
      const data = await this.invoke("get_spots", {since:this.revision ?? null});
      if (!data) return;
      this.revision = data.revision;
      this.status = data.status || "Off";
      el("cluster-status").textContent = "DX cluster " + this.status.toLowerCase();
      el("cluster-status").title = data.error ?? "";
      this.all = data.spots;
      options("spot-band", "All bands", this.all.map(s => s.band));
      options("spot-mode", "All modes", this.all.map(s => s.mode));
      this.render();
    } catch {
      el("cluster-status").textContent = "DX cluster unavailable";
      this.revision = null;
    } finally {
      this.busy = false;
    }
  }

  render() {
    this.visible = filterSpots(this.all, el("spot-band").value, el("spot-mode").value, el("spot-needed").checked);
    this.markerView = null;
    this.markers();
    const panel = el("spots");
    if (panel.hidden) return;
    const previous = this.selected;
    this.selected = this.visible.find(s => key(s) === this.pinned) ?? this.visible[0];
    if (!this.selected || !previous || key(this.selected) !== key(previous)) this.notice = null;
    const empty = panel.querySelector(".empty");
    empty.hidden = !!this.visible.length;
    empty.textContent = this.all.length ? "No spots match these filters." :
      !this.status || this.status === "Off" ? "Turn on the DX cluster in General settings to see spots." : "Waiting for spots…";
    const body = panel.querySelector("tbody");
    const focused = document.activeElement?.dataset.spot;
    const anchor = panel.scrollTop && [...body.rows].find(r => r.offsetTop >= panel.scrollTop);
    const offset = anchor && anchor.offsetTop - panel.scrollTop;
    const existing = new Map([...body.rows].map(row => [row.dataset.spot, row]));
    const rows = this.visible.map(spot => {
      const id = key(spot);
      const cached = existing.get(id);
      existing.delete(id);
      const row = cached?.title === detail(spot) ? cached : spotRow(spot, id);
      row.tabIndex = this.selected === spot ? 0 : -1;
      row.setAttribute("aria-selected", String(this.selected === spot));
      row.onclick = () => this.select(spot);
      return row;
    });
    // Keep existing rows under the pointer when a batch arrives above them.
    rows.forEach((row, i) => {
      if (body.rows[i] !== row) body.insertBefore(row, body.rows[i] ?? null);
    });
    while (body.rows.length > rows.length) body.lastElementChild.remove();
    if (anchor) {
      const current = rows.find(r => r.dataset.spot === anchor.dataset.spot);
      if (current) panel.scrollTop = current.offsetTop - offset;
    }
    if (focused) rows.find(r => r.dataset.spot === focused)?.focus({preventScroll:true});
    this.inspect();
  }

  select(spot) {
    this.pinned = key(spot);
    this.selected = spot;
    this.notice = this.listener.tuneSpot(spot.frequency_hz);
    if (this.history.inspector.hidden) el("inspector-toggle").click();
    if (this.history.mode !== "spots") this.history.activate("spots");
    const body = el("spots").querySelector("tbody");
    for (const row of body.rows) {
      const selected = row.dataset.spot === this.pinned;
      row.setAttribute("aria-selected", String(selected));
      row.tabIndex = selected ? 0 : -1;
      if (selected) row.scrollIntoView({block:"nearest"});
    }
    this.inspect();
  }

  inspect() {
    const s = this.selected;
    this.history.select(s && {
      spot:s, call:s.call, award:awards[s.credit], notice:this.notice,
      sessionId:this.history.scope.sessionId, dialHz:s.frequency_hz, toneHz:0,
      dxInfo:{call:s.call, entity:s.entity, approximate:true, distanceKm:s.distance_km, bearingDeg:s.bearing_deg}
    }, false);
  }

  markers() {
    const scope = this.history.scope;
    const view = scope.shownView();
    const layer = el("spot-markers");
    const width = layer.clientWidth;
    const signature = [view?.low, view?.span, width].join("/");
    if (signature === this.markerView) return;
    this.markerView = signature;
    layer.replaceChildren();
    if (!view || !width) return;
    const occupied = [];
    for (const [x, group] of markerGroups(this.visible, view)) {
      const spot = group[0];
      const marker = document.createElement("button");
      marker.type = "button";
      marker.title = group.map(detail).join("\n");
      marker.textContent = spot.call + (group.length > 1 ? " +" + (group.length-1) : "");
      marker.dataset.credit = spot.credit;
      marker.style.left = x * 100 + "%";
      const left = Math.max(0, Math.min(x * width - 35, width - 94));
      const lane = [0,1,2].find(i => !occupied.some(([l,n]) => n === i && Math.abs(l-left) < 95));
      if (lane == null) marker.className = "tick";
      else occupied.push([left, lane]);
      marker.style.bottom = 5 + (lane ?? 0) * 21 + "px";
      marker.style.setProperty("--stem", x * width - left + "px");
      marker.onpointerdown = event => event.stopPropagation();
      marker.onclick = () => {
        const i = group.findIndex(s => key(s) === this.pinned);
        this.select(group[(i+1) % group.length]);
      };
      layer.append(marker);
    }
  }
}
