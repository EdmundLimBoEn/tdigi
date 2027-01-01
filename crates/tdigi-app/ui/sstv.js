import { active, configuredSlices } from "./modes.js";

const el = name => document.getElementById("sstv-" + name);
const mhz = hz => (hz / 1e6).toFixed(6) + " MHz";
const utc = stamp => stamp.slice(0, 19).replace("T", " ");

export function pictureInfo(name) {
  const [, time, dial, mode] = name.split("_");
  return { utc: time.slice(0,11) + time.slice(11).replaceAll("-", ":"), dial,
    mode: mode.replace(/(Martin|Scottie)/, "$1 ") };
}

export function paintScan(canvas, scan) {
  if (!scan.row) {
    canvas.width = scan.width;
    canvas.height = scan.height;
  }
  const ctx = canvas.getContext("2d");
  const strip = ctx.createImageData(scan.width, scan.count - scan.row);
  for (let i = 0, j = 0; i < scan.rgb.length; i += 3, j += 4) {
    strip.data[j] = scan.rgb[i];
    strip.data[j+1] = scan.rgb[i+1];
    strip.data[j+2] = scan.rgb[i+2];
    strip.data[j+3] = 255;
  }
  ctx.putImageData(strip, 0, scan.row);
}

export class Sstv {
  constructor(history, invoke, run) {
    history.sstv = this;
    this.invoke = invoke;
    this.tab = document.createElement("button");
    this.tab.textContent = "SSTV";
    this.tab.onclick = () => history.activate("sstv");
    document.getElementById("mode-tabs").append(this.tab);
    for (const action of ["apply", "solo", "remove"]) {
      el(action).onclick = () => run("configure_sstv", {
        expectedRevision: this.state.configRevision, solo: action === "solo" || this.retune,
        dialHz: action === "remove" ? null : Number(el("dial").value), decoder: el("format").value
      });
    }
    el("return").onclick = () => { this.opening = null; this.display(null); };
  }

  activate(show) {
    this.tab.setAttribute("aria-pressed", String(show));
    document.getElementById("sstv").hidden = !show;
    document.body.classList.toggle("show-sstv", show);
    clearInterval(this.timer);
    if (!show) return;
    this.gallery();
    this.poll();
    this.timer = setInterval(() => this.poll(), 200);
  }

  update(state) {
    const plan = active(state) ? configuredSlices(state) : state.requested?.slices;
    const slice = plan?.find(s => s.mode === "SSTV");
    if (state.sessionId !== this.state?.sessionId) {
      this.scan = null;
      if (!this.opened) this.display(null);
    }
    if (slice && state.configRevision !== this.state?.configRevision) {
      const dial = el("dial");
      if (![...dial.options].some(o => Number(o.value) === slice.dialHz)) {
        dial.add(new Option(mhz(slice.dialHz), slice.dialHz));
      }
      dial.value = slice.dialHz;
      el("format").value = slice.decoder.toLowerCase();
    }
    this.state = state;
    const locked = active(state) || !state.requested;
    for (const id of ["dial", "format", "apply", "solo", "remove"]) el(id).disabled = locked;
    el("apply").textContent = slice ? "Update slice" : "Add slice";
    el("remove").hidden = !slice || state.requested?.slices.length < 2;
    this.retune = !!slice && state.requested?.slices.length === 1 && state.requested.live && !slice.offsetHz;
    el("solo").hidden = this.retune || (!!slice && !state.requested?.live && state.requested?.slices.length === 1);
    el("empty").textContent = !state.requested ? "Select a receiver first." :
      !slice ? active(state) ? "Stop receive to add an SSTV slice." : "Choose a frequency and add a slice before starting receive." :
      active(state) ? "Waiting for SSTV sync…" : "Start receive to listen for a picture.";
    const receiving = state.phase === "running" && slice?.phase === "capturing" && !state.decodingPaused;
    el("status").textContent = slice ? mhz(slice.dialHz) + (receiving ? " · Receiving" : " · RX only") : "No SSTV slice";
  }

  async poll() {
    if (this.pending || !this.state) return;
    this.pending = true;
    const session = this.state.sessionId;
    try {
      const scan = await this.invoke("sstv_preview", {id:this.scan?.id ?? 0, row:this.scan?.count ?? 0});
      if (!scan || session !== this.state.sessionId) return;
      paintScan(el("live"), scan);
      delete scan.rgb;
      this.scan = scan;
      if (!this.opened) this.display(null);
      if (scan.saved) await this.gallery();
      if (scan.error) el("error").textContent = scan.error;
    } catch (e) { el("error").textContent = String(e); }
    finally { this.pending = false; }
  }

  display(name) {
    this.opened = name;
    const data = name ? pictureInfo(name) : this.scan;
    el("return").hidden = el("opened").hidden = !name;
    el("live").hidden = !!name || !this.scan;
    el("empty").hidden = !!data;
    el("mode").textContent = data?.mode ?? "Reception";
    el("utc").textContent = data ? utc(data.utc) : "—";
    el("hz").textContent = data ? mhz(data.dial) : "—";
    el("snr").textContent = data?.snr == null ? "—" : data.snr + " dB";
    el("lines").textContent = data?.count ? data.count + " / " + data.height : name ? "Saved" : "—";
    for (const b of el("list").querySelectorAll("[data-name]")) b.setAttribute("aria-pressed", String(b.dataset.name === name));
  }

  async open(name) {
    this.opening = name;
    try {
      const png = await this.invoke("sstv_open", {name});
      const reader = new FileReader();
      reader.onload = () => {
        if (this.opening !== name) return;
        el("opened").src = reader.result;
        this.display(name);
      };
      reader.readAsDataURL(new Blob([png], {type:"image/png"}));
    } catch (e) { el("error").textContent = String(e); }
  }

  async remove(name) {
    if (!window.confirm("Delete this saved SSTV picture?")) return;
    try {
      await this.invoke("sstv_delete", {name});
      if (this.opening === name) this.opening = null;
      if (this.opened === name) this.display(null);
      await this.gallery();
    } catch (e) { el("error").textContent = String(e); }
  }

  async gallery() {
    try {
      const names = await this.invoke("sstv_gallery");
      el("count").textContent = names.length;
      el("list").replaceChildren();
      if (!names.length) el("list").textContent = "No saved pictures yet.";
      for (const name of names) {
        const item = pictureInfo(name);
        const row = document.createElement("div");
        const open = document.createElement("button");
        open.dataset.name = name;
        open.setAttribute("aria-pressed", String(this.opened === name));
        open.title = "Open " + name;
        open.onclick = () => this.open(name);
        open.textContent = item.mode + " · " + mhz(item.dial);
        const date = document.createElement("span");
        date.textContent = utc(item.utc) + " UTC";
        open.append(date);
        const remove = document.createElement("button");
        remove.textContent = "Delete";
        remove.onclick = () => this.remove(name);
        row.append(open, remove);
        el("list").append(row);
      }
    } catch (e) { el("error").textContent = String(e); }
  }
}
