import { configuredSlices, freq, displayPlan } from "./modes.js";
const stops = [[4,6,9], [11,17,27], [26,56,89], [65,127,197], [154,206,255], [243,249,255]];
export const palette = Array.from({length:256}, (_, level) => {
  const position = level / 51;
  const i = Math.min(Math.floor(position), 4);
  return Uint8ClampedArray.from(stops[i], (channel, k) =>
    channel + (stops[i + 1][k] - channel) * (position - i));
});
const el = id => document.getElementById(id);
export function rfViewport(frame) {
  if (!frame) return null;
  const low = frame.viewLowHz ?? frame.centerHz - frame.rateHz / 2;
  const high = frame.viewHighHz ?? frame.centerHz + frame.rateHz / 2;
  return { low, high, span: high - low, binHz: frame.binHz ?? frame.rateHz / 2048,
    firstBinHz: frame.firstBinHz ?? low };
}

export function levelForPixel(bins, viewport, pixel, width) {
  if (viewport.firstBinHz === viewport.low && viewport.binHz * bins.length === viewport.span) {
    // Preserve the full-span plot's existing max-pooling convention.
    const start = Math.floor(pixel * bins.length / width);
    const end = Math.max(start + 1, Math.floor((pixel + 1) * bins.length / width));
    let level = 0;
    for (let i = start; i < end; i++) level = Math.max(level, bins[i]);
    return level;
  }
  const low = viewport.low + pixel / width * viewport.span;
  const high = viewport.low + (pixel + 1) / width * viewport.span;
  const start = Math.max(0, Math.floor((low - viewport.firstBinHz) / viewport.binHz + .5));
  const end = Math.min(bins.length, Math.ceil((high - viewport.firstBinHz) / viewport.binHz + .5));
  let level = 0;
  for (let i = start; i < end; i++) level = Math.max(level, bins[i]);
  return level;
}
export const waterfallStep = dpr => Math.max(1, Math.round(Math.min(2, dpr || 1)));
export class Scope {
  constructor() {
    this.canvas = el("waterfall");
    const key = el("power-key");
    if (key) {
      key.replaceChildren(...stops.map(rgb => {
        const swatch = document.createElement("span");
        swatch.style.backgroundColor = "rgb(" + rgb.join(",") + ")";
        return swatch;
      }));
    }
    this.trace = el("trace");
    this.context = this.canvas.getContext("2d");
    this.traceContext = this.trace.getContext("2d");
    this.rows = 0;
    this.rowTimes = [];
    this.lineHeight = 1;
    this.pendingFrames = [];
    new ResizeObserver(() => this.schedule()).observe(this.canvas);
    document.addEventListener("visibilitychange", () => {
      if (document.visibilityState === "visible") this.schedule();
    });
  }
  update(state) {
    if (this.sessionId !== state.sessionId || this.receiverId !== state.listen?.receiverId) {
      this.sessionId = state.sessionId;
      this.frame = null;
      this.geometry = null;
      this.preview = null;
      this.processedSequence = 0;
      this.pendingFrames = [];
      this.renderEpoch = null;
      this.delivered = 0;
      this.totalDrawn = 0;
      this.clear();
      this.schedule();
    }
    this.receiverId = state.listen?.receiverId;
    this.rfEpoch = state.listen?.rfEpoch;
    this.viewRevision = state.scopeView?.revision;
    this.radioScope = state.effective?.readback === "ic7760Scope";
    const center = displayPlan(state)?.centerHz;
    this.superseded = ["idle", "failed"].includes(state.phase) && state.sessionRevision !== (state.planRevision ?? state.configRevision);
    if (this.frame) this.keepGeometry(this.frame);
    const viewAhead = this.frame && (this.viewRevision ?? 0) > (this.frame.viewRevision ?? 0);
    if (this.frame && (this.superseded || (center != null && center !== (this.radioScope ? this.frame.dialHz : this.frame.centerHz))
        || (this.rfEpoch ?? 0) > (this.frame.rfEpoch ?? this.frame.epoch ?? 0))) {
      this.frame = null;
      this.geometry = null;
      this.pendingFrames = [];
      this.renderEpoch = null;
      this.clear();
      this.schedule();
    } else if (viewAhead) {
      // The backend accepted a new viewport. Old-viewport rows still in flight are
      // obsolete, but the painted history stays: it is reprojected when the first
      // frame of the new viewport arrives, and the local preview already shows it.
      this.pendingFrames = [];
    }
    if (this.superseded) {
      this.processedSequence = Math.max(this.processedSequence ?? 0, state.spectrumSequence);
    }
    this.center = center;
    this.slices = configuredSlices(state);
    const plan = this.frame ?? (this.radioScope ? null : displayPlan(state));
    if (this.plan?.centerHz !== plan?.centerHz || this.plan?.rateHz !== plan?.rateHz ||
        this.plan?.dialHz !== plan?.dialHz || this.plan?.viewRevision !== plan?.viewRevision) {
      this.plan = plan;
      this.schedule();
    }
    if (JSON.stringify(this.slices) !== this.sliceKey) {
      this.sliceKey = JSON.stringify(this.slices);
      this.schedule();
    }
  }
  radioTune(clientX) {
    // A newer row can arrive between paint and click without moving the axis.
    if (!this.radioScope || !this.frame || !this.paintedView || this.renderEpoch !== this.mappingKey(this.frame)) return null;
    const { left, width } = this.canvas.getBoundingClientRect();
    const fraction = (clientX - left) / width;
    if (!(fraction >= 0 && fraction <= 1)) return null;
    return {sessionId: this.sessionId, viewRevision: this.frame.viewRevision,
      hz: Math.round(this.paintedView.low + fraction * this.paintedView.span)};
  }
  receive(frames) {
    for (const frame of Array.isArray(frames) ? frames : [frames]) {
      const epoch = frame.rfEpoch ?? frame.epoch;
      if (frame.sessionId !== this.sessionId) continue;
      this.processedSequence = Math.max(this.processedSequence ?? 0, frame.sequence);
      if (this.superseded || (this.center != null && (this.radioScope ? frame.dialHz : frame.centerHz) !== this.center)
          || (frame.receiverId != null && this.receiverId != null && frame.receiverId !== this.receiverId)
          || (this.rfEpoch ?? 0) > epoch
          || (this.viewRevision ?? 0) > (frame.viewRevision ?? 0)
          || (this.frame && this.frame.sequence >= frame.sequence)) continue;
      const priorEpoch = this.frame?.rfEpoch ?? this.frame?.epoch;
      if (this.frame && (priorEpoch > epoch || (priorEpoch === epoch
          && (this.frame.viewRevision ?? 0) > (frame.viewRevision ?? 0)))) continue;
      if (this.frame && this.mappingKey(this.frame) !== this.mappingKey(frame)) this.pendingFrames = [];
      this.frame = frame;
      this.plan = frame;
      this.pendingFrames.push(frame);
      this.trimPending();
      if (frame.bins.length) this.delivered++;
    }
    this.schedule();
  }
  paintedCounts() {
    if (!this.frame?.bins.length || this.drawn !== this.frame.sequence) return null;
    // Status can arrive before or after its frame. Only nonempty frames count as produced.
    return { produced: this.frame.produced, delivered: this.delivered, drawn: this.totalDrawn };
  }
  needsRecovery(state) {
    return state.spectrumSequence > (this.processedSequence ?? 0);
  }
  trimPending() {
    const dpr = Math.min(2, devicePixelRatio || 1);
    const height = Math.max(1, Math.round(this.canvas.clientHeight * dpr));
    const capacity = Math.ceil(height / waterfallStep(dpr));
    if (this.pendingFrames.length > capacity) this.pendingFrames.splice(0, this.pendingFrames.length - capacity);
  }
  clear() {
    this.context.clearRect(0, 0, this.canvas.width, this.canvas.height);
    this.traceContext.clearRect(0, 0, this.trace.width, this.trace.height);
    this.rows = 0;
    this.rowTimes = [];
    this.drawn = null;
    this.paintedView = null;
    delete this.canvas.dataset.frameId;
  }
  keepGeometry(frame) {
    this.geometry = {centerHz: frame.centerHz, rateHz: frame.rateHz, sessionId: frame.sessionId,
      receiverId: frame.receiverId, rfEpoch: frame.rfEpoch ?? frame.epoch};
  }
  /** Source geometry for zoom math, available even while a viewport change is in flight. */
  sourceGeometry() {
    return this.frame ?? this.geometry ?? null;
  }
  differs(a, b) {
    return !a || !b || Math.abs(a.low - b.low) > 1e-6 || Math.abs(a.span - b.span) > 1e-6;
  }
  viewOf(frame) {
    const v = rfViewport(frame);
    return v ? {low: v.low, span: v.span} : null;
  }
  /**
   * Show a locally computed viewport immediately (before the backend answers), so
   * wheel and pinch zoom track the input instead of waiting for a round trip.
   */
  previewView(view) {
    this.preview = view ? {low: view.centerHz - view.spanHz / 2, span: view.spanHz} : null;
    this.schedule();
  }
  /** Frequency range the waterfall pixels and axis currently show. */
  shownView() {
    return this.preview ?? this.paintedView ?? this.viewOf(this.frame ?? this.plan);
  }
  /**
   * Move already painted history from one frequency range to another so old rows,
   * the axis and markers stay aligned. Zooming in stretches the overlapping part;
   * zooming out leaves the newly revealed edges empty until new rows arrive.
   */
  reproject(from, to) {
    if (!from || !to || !(from.span > 0) || !(to.span > 0) || !this.rows) return;
    if (Math.abs(from.low - to.low) < 1e-6 && Math.abs(from.span - to.span) < 1e-6) return;
    const {width, height} = this.canvas;
    const copy = document.createElement("canvas");
    copy.width = width; copy.height = height;
    copy.getContext("2d").drawImage(this.canvas, 0, 0);
    this.context.clearRect(0, 0, width, height);
    const x0 = (from.low - to.low) / to.span * width;
    const w = from.span / to.span * width;
    this.context.imageSmoothingEnabled = true;
    this.context.drawImage(copy, x0, 0, w, height);
    this.row = null;
  }
  schedule() {
    if (document.visibilityState === "hidden") return;
    if (this.pending) return;
    this.pending = requestAnimationFrame(() => {
      this.pending = null;
      this.draw();
    });
  }
  resize(canvas) {
    const dpr = Math.min(2, devicePixelRatio || 1);
    const width = Math.max(1, Math.round(canvas.clientWidth * dpr));
    const height = Math.max(1, Math.round(canvas.clientHeight * dpr));
    if (canvas.width === width && canvas.height === height) return false;
    let old;
    if (canvas === this.canvas && this.rows) {
      old = document.createElement("canvas");
      old.width = canvas.width;
      old.height = Math.min(this.rows, height);
      old.getContext("2d").drawImage(canvas, 0, 0);
    }
    canvas.width = width; canvas.height = height;
    if (old) {
      this.context.imageSmoothingEnabled = false;
      this.context.drawImage(old, 0, 0, width, old.height);
      this.rows = old.height;
    }
    return true;
  }
  renderScale() {
    const plan = this.plan;
    const width = el("bandmap").clientWidth;
    let viewport = rfViewport(plan);
    const shown = this.preview;
    if (viewport && shown) viewport = {...viewport, low: shown.low, high: shown.low + shown.span, span: shown.span};
    const key = JSON.stringify([this.radioScope, viewport, this.sliceKey, width, this.frame?.viewRevision, this.frame?.rfEpoch ?? this.frame?.epoch, !!shown]);
    if (this.axisKey === key) return;
    this.axisKey = key;
    el("axis").replaceChildren();
    const axis = el("axis");
    if (el("span")) el("span").textContent = viewport ? Number((viewport.span / 1000).toFixed(2)) + " kHz" : "";
    if (viewport) {
      axis.dataset.lowHz = viewport.low;
      axis.dataset.highHz = viewport.high;
      axis.dataset.binHz = viewport.binHz;
      axis.dataset.viewRevision = this.frame?.viewRevision ?? 0;
      axis.dataset.rfEpoch = this.frame?.rfEpoch ?? this.frame?.epoch ?? 0;
      const step = viewport.span / 10;
      let decimals = Math.min(6, Math.max(3, Math.ceil(Math.log10(1e6 / step)) + 1));
      if (this.radioScope) {
        // A VFO click can move a wide span by a single hertz.
        while (decimals < 6 && (viewport.low % 10 ** (6 - decimals) || step % 10 ** (6 - decimals))) decimals++;
      }
      const stride = this.radioScope && decimals === 6 && width < 1100 ? 2 : 1;
      for (let i = 0; i <= 10; i += stride) {
        const tick = document.createElement("span");
        tick.textContent = ((viewport.low + i / 10 * viewport.span) / 1e6).toFixed(decimals);
        tick.style.left = i * 10 + "%";
        el("axis").append(tick);
      }
      el("scope-info").textContent = `Relative dBFS / ${viewport.binHz.toFixed(1)} Hz bin · MHz`;
    } else {
      for (const k of ["lowHz", "highHz", "binHz", "viewRevision", "rfEpoch"]) delete axis.dataset[k];
      el("scope-info").textContent = "Relative dBFS / FFT bin";
    }
    if (this.radioScope) el("scope-info").textContent = "IC-7760 radio scope · no I/Q · MHz";
    const markers = el("markers"), bandmap = el("bandmap");
    markers.replaceChildren();
    bandmap.replaceChildren();
    if (plan) {
      const slices = [...(this.slices ?? [])].sort((a, b) => a.dialHz - b.dialHz);
      const profiles = new Map();
      const modeDial = slice => `${slice.mode} ${slice.dialHz}`;
      for (const slice of slices) {
        if (!slice.profile) continue;
        const key = modeDial(slice);
        if (!profiles.has(key)) profiles.set(key, new Set());
        profiles.get(key).add(slice.profile);
      }
      const labels = [];
      for (const slice of slices) {
        const dialHz = slice.dialHz;
        const fraction = (dialHz - viewport.low) / viewport.span;
        if (fraction < 0 || fraction > 1) continue;
        const marker = document.createElement("div");
        marker.className = "mk " + slice.key;
        marker.dataset.slice = slice.name;
        marker.dataset.mode = slice.mode;
        marker.dataset.dial = dialHz;
        marker.style.left = fraction * 100 + "%";
        markers.append(marker);
        const label = document.createElement("span");
        label.className = "bm " + slice.key;
        label.dataset.slice = slice.name;
        const mode = slice.profile && profiles.get(modeDial(slice)).size > 1
          ? `${slice.mode} ${slice.profile}` : slice.mode;
        label.textContent = mode + " " + freq(dialHz).replace(/(\.\d{3}\d*?)0+$/, "$1");
        bandmap.append(label);
        labels.push({ label, center: fraction * width });
      }
      // Reserve room for the remaining labels before resolving collisions from the left.
      const gap = 4;
      let right = width;
      for (let i = labels.length - 1; i >= 0; i--) {
        const item = labels[i];
        item.width = item.label.offsetWidth;
        item.maxLeft = right - item.width;
        right = item.maxLeft - gap;
      }
      let previousLabelEnd = 0;
      for (const item of labels) {
        const left = Math.max(previousLabelEnd, Math.min(item.maxLeft, item.center - item.width / 2));
        item.label.style.left = left + "px";
        previousLabelEnd = left + item.width + gap;
      }
    }
  }
  markSelection() {
    const marker = el("signal");
    if (!marker) return;
    const r = this.selection;
    const view = this.shownView();
    marker.hidden = true;
    if (!r || !view || !this.frame || r.sessionId !== this.sessionId ||
        (r.rfContext && (r.rfContext.receiverId !== this.frame?.receiverId ||
         r.rfContext.rfEpoch !== (this.frame.rfEpoch ?? this.frame.epoch)))) return;
    const fraction = (r.dialHz + (r.toneHz ?? r.dfHz) - view.low) / view.span;
    if (!(fraction >= 0 && fraction <= 1)) return;
    marker.hidden = false;
    marker.style.left = fraction * 100 + "%";
    marker.classList.toggle("flip", fraction > .8);
    marker.firstElementChild.textContent = r.dxInfo?.call ?? r.parsedMessage?.sender ?? r.call ?? r.mode;
  }
  // The median of the quantized dBFS FFT bins is a robust noise-floor
  // estimator: a few signals cannot pull it up. Render a 40 dB span, starting
  // about 2 dB below the median, rather than mapping the whole -110..0 range.
  range(bins) {
    if (this.radioScope) return {low: 0, high: 200};
    const counts = this.histogram ??= new Uint32Array(256);
    counts.fill(0);
    for (let i = 0; i < bins.length; i++) counts[bins[i]]++;
    let middle = bins.length >> 1;
    let median = 0;
    while (median < 255 && middle >= counts[median]) middle -= counts[median++];
    const low = Math.max(0, median - 5);
    return { low, high: Math.min(255, low + 93) };
  }
  levels(frame, width, viewport = rfViewport(frame)) {
    if (this.pixelLevels?.length !== width) this.pixelLevels = new Uint8Array(width);
    for (let x = 0; x < width; x++) {
      this.pixelLevels[x] = levelForPixel(frame.bins, viewport, x, width);
    }
    return this.pixelLevels;
  }
  scaled(level, range) {
    return Math.max(0, Math.min(255, Math.round(255 * (level - range.low) / (range.high - range.low))));
  }
  mappingKey(frame) {
    return `${frame.rfEpoch ?? frame.epoch}:${frame.viewRevision ?? 0}`;
  }
  paintFrame(frame) {
    const mappingKey = this.mappingKey(frame);
    const frameView = this.viewOf(frame);
    // While a newer local preview is shown, rows from an older viewport would be
    // painted at the wrong scale; drop them and keep the reprojected history.
    if (this.preview && frame.bins.length && this.differs(this.preview, frameView)) {
      this.drawn = frame.sequence;
      return;
    }
    if (this.renderEpoch !== mappingKey) {
      const epoch = mappingKey.split(":")[0];
      if (this.renderEpoch != null && this.renderEpoch.split(":")[0] === epoch && this.paintedView) {
        this.reproject(this.paintedView, frameView);
      } else {
        this.clear();
      }
      this.renderEpoch = mappingKey;
      this.paintedView = frameView;
    } else if (!this.paintedView) {
      this.paintedView = frameView;
    }
    if (!frame.bins.length) return;
    const {width, height} = this.canvas;
    const step = Math.min(height, this.lineHeight);
    if (!this.row || this.row.height !== step) this.row = this.context.createImageData(width, step);
    const range = this.range(frame.bins);
    const levels = this.levels(frame, width);
    for (let x = 0; x < width; x++) {
      const [r, g, b] = palette[this.scaled(levels[x], range)];
      const i = x * 4;
      this.row.data[i] = r; this.row.data[i + 1] = g;
      this.row.data[i + 2] = b; this.row.data[i + 3] = 255;
    }
    for (let y = 1; y < step; y++) {
      this.row.data.copyWithin(y * width * 4, 0, width * 4);
    }
    if (height > step) this.context.drawImage(this.canvas, 0, 0, width, height - step, 0, step, width, height - step);
    this.context.putImageData(this.row, 0, 0);
    this.drawn = frame.sequence;
    this.canvas.dataset.frameId = frame.sequence;
    this.rows = Math.min(this.rows + step, height);
    // Count source frames, not paints. A slow client may skip frames.
    const fullSpan = frameView.span === frame.rateHz;
    const seconds = Math.max(2048, Math.floor(frame.rateHz / 8)) / frame.rateHz;
    this.rowTimes.unshift(!this.radioScope && fullSpan && frame.produced != null ? frame.produced * seconds : null);
    this.rowTimes.length = Math.min(this.rowTimes.length, Math.ceil(this.rows / step));
    this.totalDrawn++;
  }
  renderRulers(range) {
    const power = el("power-scale");
    const elapsed = el("elapsed");
    if (!power || !elapsed) return;
    const tick = (label, percent) => {
      const span = document.createElement("span");
      span.textContent = label;
      span.style.top = percent + "%";
      return span;
    };
    const labels = [];
    if (range) {
      for (let i = 1; i <= 3; i++) {
        const value = range.high - i * (range.high - range.low) / 4;
        labels.push(tick(this.radioScope ? value : Math.round(value * 110 / 255 - 110), i * 25));
      }
    }
    power.replaceChildren(...labels);
    const ticks = [];
    // A different FFT stride or a view change invalidates the time origin.
    const latest = this.rowTimes[0];
    let target = 10;
    for (let i = 1; latest != null && i < this.rowTimes.length; i++) {
      const stamp = this.rowTimes[i];
      if (stamp == null) break;
      const age = latest - stamp;
      if (age < target) continue;
      const top = i * this.lineHeight / this.canvas.height;
      if (top > .96) break;
      if (age < target + .5) ticks.push(tick("−" + target + " s", top * 100));
      target = (Math.floor(age / 10) + 1) * 10;
    }
    elapsed.replaceChildren(...ticks);
  }

  draw() {
    if (document.visibilityState === "hidden") return;
    this.drawCalls = (this.drawCalls ?? 0) + 1;
    this.lineHeight = waterfallStep(devicePixelRatio);
    const resized = this.resize(this.canvas);
    this.resize(this.trace);
    if (resized) this.row = null;
    const frames = this.pendingFrames;
    this.pendingFrames = [];
    for (const frame of frames) this.paintFrame(frame);
    if (this.preview && this.paintedView) {
      this.reproject(this.paintedView, this.preview);
      this.paintedView = this.preview;
    } else if (!this.preview && this.paintedView && this.frame) {
      // Preview ended (backend caught up or was reset): settle on the frame's range.
      const target = this.viewOf(this.frame);
      if ((this.frame.viewRevision ?? 0) >= (this.viewRevision ?? 0)) {
        this.reproject(this.paintedView, target);
        this.paintedView = target;
      }
    }
    this.renderScale();
    this.markSelection();
    this.onDraw?.();
    this.drawSpots?.();
    this.trimPending();
    const bins = this.frame?.bins;
    if (!bins?.length) {
      this.renderRulers(null);
      el("scope-status").textContent = this.radioScope ? "Waiting for radio scope" : "Waiting for contiguous IQ";
      el("scale-floor").textContent = el("scale-ceiling").textContent = this.radioScope ? "—" : "— dBFS";
      return;
    }
    const range = this.range(bins);
    this.renderRulers(range);
    const db = level => this.radioScope ? String(level) : Math.round(level * 110 / 255 - 110) + " dBFS";
    el("scale-floor").textContent = db(range.low);
    el("scale-ceiling").textContent = db(range.high);
    const ctx = this.traceContext;
    ctx.clearRect(0, 0, this.trace.width, this.trace.height);
    ctx.strokeStyle = "#292b30";
    for (let i = 1; i < 4; i++) {
      ctx.beginPath();
      ctx.moveTo(0, i * this.trace.height / 4);
      ctx.lineTo(this.trace.width, i * this.trace.height / 4);
      ctx.stroke();
    }
    const view = rfViewport(this.frame);
    if (this.preview) Object.assign(view, this.preview);
    const levels = this.levels(this.frame, this.trace.width, view);
    const tracePath = () => {
      ctx.beginPath();
      for (let x = 0; x < levels.length; x++) {
        const y = (1 - this.scaled(levels[x], range) / 255) * (this.trace.height - 1);
        if (x === 0) ctx.moveTo(0, y); else ctx.lineTo(x, y);
      }
    };
    tracePath();
    ctx.lineTo(levels.length - 1, this.trace.height);
    ctx.lineTo(0, this.trace.height);
    ctx.closePath();
    ctx.fillStyle = "rgba(140,191,255,0.09)";
    ctx.fill();
    ctx.strokeStyle = "#8cbfff";
    tracePath();
    ctx.stroke();
    el("scope-status").textContent = this.radioScope ? "RX only · Click to tune VFO" : `${this.rows} drawn rows · ≤ 8 Hz`;
  }
  flatMutation() {
    // Smoke-only: use a detached real canvas and the production painter,
    // without changing the live canvas, frame, or displayed history.
    const saved = { canvas: this.canvas, context: this.context, row: this.row,
      rowTimes: this.rowTimes, paintedView: this.paintedView, rows: this.rows, drawn: this.drawn, totalDrawn: this.totalDrawn, renderEpoch: this.renderEpoch };
    const canvas = document.createElement("canvas");
    canvas.width = saved.canvas.width;
    canvas.height = saved.canvas.height;
    Object.assign(this, { canvas, context: canvas.getContext("2d", { willReadFrequently: true }),
      row: null, rowTimes: [], rows: 0, drawn: null, totalDrawn: 0, renderEpoch: this.mappingKey(this.frame) });
    try {
      const bins = new Array(this.frame.bins.length).fill(0);
      for (let i = 0; i < Math.ceil(saved.rows / this.lineHeight); i++) this.paintFrame({ ...this.frame, bins });
      return this.observe();
    } finally {
      Object.assign(this, saved);
    }
  }
  observe() {
    const bounds = this.canvas.getBoundingClientRect();
    const pixels = this.context.getImageData(0, 0, this.canvas.width, 1).data;
    const rowSamples = Array.from({length: Math.min(3, this.rows, this.canvas.height)}, (_, y) =>
      Array.from(this.context.getImageData(0, y, this.canvas.width, 1).data));
    const historySamples = Array.from({length: Math.min(8, this.rows)}, (_, i) => {
      const y = Math.floor(i * (this.rows - 1) / Math.max(1, Math.min(8, this.rows) - 1));
      return Array.from(this.context.getImageData(0, y, this.canvas.width, 1).data);
    });
    const all = this.context.getImageData(0, 0, this.canvas.width, this.canvas.height).data;
    let paintedRows = 0;
    for (let y = 0; y < this.canvas.height; y++) {
      const row = all.subarray(y * this.canvas.width * 4, (y + 1) * this.canvas.width * 4);
      if (row.some((alpha, i) => i % 4 === 3 && alpha &&
          (row[i - 3] !== palette[0][0] || row[i - 2] !== palette[0][1] || row[i - 1] !== palette[0][2]))) paintedRows++;
    }
    return { rowSamples, historySamples, paintedRows, sequence: this.drawn ?? null, rows: this.rows, width: Math.round(bounds.width),
      height: Math.round(bounds.height), pixelWidth: this.canvas.width, pixelHeight: this.canvas.height,
      delivered: this.delivered, drawn: this.totalDrawn, pixels: Array.from(pixels), nonempty: pixels.some((v, i) => i % 4 === 3 && v !== 0),
      axis: el("axis").textContent, dial: el("dial").textContent };
  }
}
