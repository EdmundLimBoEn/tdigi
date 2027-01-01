import {groupedFreq} from "./modes.js";
import {rfViewport} from "./spectrum.js";

const el = id => document.getElementById(id);
const clamp = (value, min, max) => Math.min(max, Math.max(min, value));

export const modeSpecs = {
  AM: {edges: [-5000, 5000], extent: [2000, 8000], guard: 800, step: 1000, agc: true},
  NFM: {edges: [-6250, 6250], extent: [4000, 10000], guard: 1200, step: 2500, agc: false},
  WFM: {edges: [-90000, 90000], extent: [70000, 90000], guard: 17000, step: 50000, agc: false},
  USB: {edges: [300, 2700], guard: 100, step: 100, agc: true},
  LSB: {edges: [-2700, -300], guard: 100, step: 100, agc: true},
  CW: {edges: [-250, 250], extent: [50, 500], guard: 100, step: 10, agc: true}
};

export function parseMhz(value) {
  const match = /^(\d+)(?:\.(\d{1,6}))?$/.exec(value.trim());
  if (!match) return null;
  const hz = Number(match[1]) * 1e6 + Number((match[2] ?? "").padEnd(6, "0"));
  return Number.isSafeInteger(hz) && hz > 0 ? hz : null;
}

/** Wheel deltas in CSS pixels, whatever unit the device reports. */
export function wheelPixels(delta, deltaMode) {
  if (!Number.isFinite(delta)) return 0;
  // DOM_DELTA_LINE: 3 lines per mouse detent, matched to 100 px per detent.
  // DOM_DELTA_PAGE: one page per detent.
  return delta * (deltaMode === 1 ? 100 / 3 : deltaMode === 2 ? 100 : 1);
}

/** Largest zoom change one input event may apply (8x), so a fling cannot jump wildly. */
export const MAX_ZOOM_PIXELS = 300;
/** Trackpad pinch reports ctrl+wheel with small deltas; scale them up to feel direct. */
export const PINCH_GAIN = 2.5;

/**
 * Decide what a wheel event over the waterfall means.
 * - ctrl/meta + wheel is a trackpad pinch (or Ctrl+wheel): always zoom, with pinch gain.
 * - Shift + wheel, or a mostly horizontal two-finger swipe: pan.
 * - otherwise vertical scroll zooms.
 */
export function wheelIntent(event) {
  const mode = event.deltaMode ?? 0;
  const dx = wheelPixels(event.deltaX ?? 0, mode), dy = wheelPixels(event.deltaY ?? 0, mode);
  if (event.ctrlKey || event.metaKey) return {kind: "zoom", pixels: clamp(dy * PINCH_GAIN, -MAX_ZOOM_PIXELS, MAX_ZOOM_PIXELS), pinch: true};
  if (event.shiftKey) return {kind: "pan", pixels: dx !== 0 && dy === 0 ? dx : dy};
  if (Math.abs(dx) > Math.abs(dy)) return {kind: "pan", pixels: dx};
  return {kind: "zoom", pixels: clamp(dy, -MAX_ZOOM_PIXELS, MAX_ZOOM_PIXELS), pinch: false};
}

/** Continuous exponential zoom: 100 px (one detent) halves or doubles the span. */
export function zoomByPixels(view, source, fraction, pixels) {
  const spanHz = clamp(view.span * 2 ** (pixels / 100), Math.min(1000, source.rateHz), source.rateHz);
  const centerHz = view.low + fraction * view.span + (.5 - fraction) * spanHz;
  return clampView(centerHz, spanHz, source);
}

export function zoomViewport(view, source, fraction, deltaY, deltaMode) {
  const pixels = clamp(wheelPixels(deltaY, deltaMode), -MAX_ZOOM_PIXELS, MAX_ZOOM_PIXELS);
  return zoomByPixels(view, source, fraction, pixels);
}

/** Move the view by a horizontal pixel distance, keeping the span. */
export function panByPixels(view, source, pixels, widthPx) {
  const shift = pixels / Math.max(1, widthPx) * view.span;
  return clampView(view.low + view.span / 2 + shift, view.span, source);
}

export function clampView(centerHz, spanHz, {centerHz: sourceCenter, rateHz}) {
  const room = (rateHz - spanHz) / 2;
  return {centerHz: clamp(centerHz, sourceCenter - room, sourceCenter + room), spanHz};
}

export function frequencyAt(view, fraction) {
  return Math.min(Math.round(view.high) - 1, Math.round(view.low + clamp(fraction, 0, 1) * view.span));
}

export function adjustEdge(plan, which, hz) {
  const {extent} = modeSpecs[plan.mode];
  if (extent) {
    const width = clamp(Math.round(which === "low" ? -hz : hz), ...extent);
    return {...plan, lowHz: -width, highHz: width};
  }
  const [min, max] = plan.mode === "USB" ? [100, 3600] : [-3600, -100];
  return which === "low"
    ? {...plan, lowHz: clamp(Math.round(hz), min, plan.highHz - 300)}
    : {...plan, highHz: clamp(Math.round(hz), plan.lowHz + 300, max)};
}

function passbandLimits(mode, radio, centerHz = radio.centerHz) {
  const half = Math.min(900000, Math.floor(radio.rateHz * .45)), guard = modeSpecs[mode].guard;
  return [Math.max(1, centerHz - half) + guard, centerHz + half - guard];
}

function initialEdges(mode, radio, dialHz) {
  const {edges, extent} = modeSpecs[mode];
  if (!extent) return edges;
  // Fixed sources can move the dial inside the capture. A tuner can instead
  // move the capture, so keep the operator's requested dial.
  const fixed = radio.tuningCapability === "fixed";
  const [low, high] = passbandLimits(mode, radio, fixed ? radio.centerHz : dialHz);
  const room = fixed ? Math.floor((high - low) / 2) : Math.min(dialHz - low, high - dialHz);
  const width = clamp(room, extent[0], edges[1]);
  return [-width, width];
}

function bounds(plan, radio, centerHz) {
  const [low, high] = passbandLimits(plan.mode, radio, centerHz);
  return [Math.max(1, low - plan.lowHz), high - plan.highHz];
}

function withinSpan(plan, radio, centerHz) {
  const [low, high] = bounds(plan, radio, centerHz);
  return plan.dialHz >= low && plan.dialHz <= high;
}

function adjustEdgeWithinSpan(plan, which, hz, radio) {
  const changed = adjustEdge(plan, which, hz);
  const centerHz = radio.tuningCapability === "fixed" ? radio.centerHz : plan.dialHz;
  if (withinSpan(changed, radio, centerHz)) return changed;
  const [min, max] = passbandLimits(plan.mode, radio, centerHz);
  const low = min - plan.dialHz;
  const high = max - plan.dialHz;
  let bound;
  if (modeSpecs[plan.mode].extent) bound = Math.min(-low, high) * (which === "low" ? -1 : 1);
  else bound = which === "low" ? Math.max(low, hz) : Math.min(high, hz);
  const limited = adjustEdge(plan, which, bound);
  return withinSpan(limited, radio, centerHz) ? limited : plan;
}

function normalizeDial(plan, radio) {
  if (radio.tuningCapability !== "fixed") {
    return withinSpan(plan, radio, plan.dialHz) ? plan : null;
  }
  const limits = bounds(plan, radio);
  if (limits[0] > limits[1]) return null;
  return {...plan, dialHz: clamp(plan.dialHz, ...limits)};
}

/**
 * One in-flight command per family. Keep only the latest pending value; every
 * dispatch reads the latest acknowledged revision from the current snapshot.
 */
export class LatestCommand {
  constructor(dispatch, settled) {
    this.dispatch = dispatch;
    this.settled = settled;
    this.busy = false;
  }
  submit(value) {
    this.pending = value;
    if (!this.busy) this.flush();
  }
  async flush() {
    this.busy = true;
    try {
      while (this.pending) {
        const value = this.pending;
        this.pending = null;
        await this.dispatch(value);
      }
    } finally {
      this.busy = false;
      this.settled?.();
    }
  }
  clear() { this.pending = null; }
}

export class ListenControls {
  constructor(scope, invoke, getState, render) {
    this.scope = scope;
    this.invoke = invoke;
    this.getState = getState;
    this.render = render;
    this.plot = document.querySelector(".scope-plot");
    this.viewCommands = new LatestCommand(change => this.sendView(change), () => {
      this.viewTarget = null;
      this.settlePreview();
    });
    this.listenCommands = new LatestCommand(change => this.sendListen(change), () => {
      this.listenTarget = null;
      this.update(this.getState());
    });
    scope.onDraw = () => {
      this.overlay();
      this.showCursor();
    };
    this.plot.addEventListener("pointermove", event => {
      this.cursor = this.drag ? null : this.fraction(event);
      this.showCursor();
    });
    this.plot.addEventListener("pointerleave", () => {
      this.cursor = null;
      this.showCursor();
    });
    this.surface = document.querySelector(".scope");
    this.surface.addEventListener("wheel", event => this.wheel(event), {passive: false});
    // Trackpad pinch must never zoom the whole app, even outside the waterfall.
    for (const [phase, type] of ["gesturestart", "gesturechange", "gestureend"].entries()) {
      document.addEventListener(type, event => {
        event.preventDefault();
        this.nativePinch(phase, event.scale, event.clientX, event.clientY);
      }, {passive: false});
    }
    document.addEventListener("wheel", event => {
      if (event.ctrlKey || event.metaKey) event.preventDefault();
    }, {passive: false});
    // Linux WebKitGTK delivers touchpad pinch as native GTK events, which never
    // reach page script; the desktop shell forwards them here (see main.rs).
    globalThis.__tdigiNativePinch = (phase, scale, x, y) => this.nativePinch(phase, scale, x, y);
    this.plot.addEventListener("pointerdown", event => this.down(event));
    this.plot.addEventListener("pointermove", event => this.move(event));
    this.plot.addEventListener("pointerup", event => this.up(event));
    this.plot.addEventListener("pointercancel", () => this.cancel());
    this.plot.addEventListener("lostpointercapture", () => { if (this.drag) this.cancel(); });

    for (const [id, pixels] of [["zoom-in", -100], ["zoom-out", 100]]) {
      el(id).onclick = () => {
        const source = this.scope.sourceGeometry();
        if (this.live && source) this.setView(zoomByPixels(this.currentView(source), source, .5, pixels), source);
      };
    }
    el("span").onclick = el("scope-full").onclick = () => {
      const frame = this.scope.frame;
      if (frame && this.live) this.setView({centerHz: frame.centerHz, spanHz: frame.rateHz});
    };
    el("listen-toggle").onclick = () => this.change({}, !this.target?.enabled);
    el("listen-settings").onclick = () => {
      el("listen-controls").hidden = !el("listen-controls").hidden;
      el("listen-settings").setAttribute("aria-expanded", String(!el("listen-controls").hidden));
    };
    el("dial").onclick = () => {
      if (el("listen-controls").hidden) el("listen-settings").click();
      el("listen-frequency").focus();
      el("listen-frequency").select();
    };
    el("listen-mode").onchange = event => {
      if (!this.live || !this.target?.plan) return;
      const mode = event.target.value;
      const [lowHz, highHz] = initialEdges(mode, this.radio, this.target.plan.dialHz);
      this.change({mode, lowHz, highHz, agc: modeSpecs[mode].agc});
    };
    el("listen-frequency").onkeydown = event => {
      if (event.key === "ArrowUp" || event.key === "ArrowDown") {
        event.preventDefault();
        if (!this.plan) return;
        this.step(event.key === "ArrowUp" ? 1 : -1);
        event.currentTarget.setCustomValidity("");
        event.currentTarget.value = (this.plan.dialHz / 1e6).toFixed(6);
      } else if (event.key === "Escape") {
        event.preventDefault();
        event.currentTarget.setCustomValidity("");
        el("dial").focus();
        this.writeControls();
      } else if (event.key === "Enter") {
        event.preventDefault();
        const dialHz = parseMhz(event.currentTarget.value);
        if (dialHz == null) {
          event.currentTarget.setCustomValidity("Enter MHz with up to six decimal places");
          event.currentTarget.reportValidity();
        } else {
          el("dial").focus();
          this.change({dialHz}, undefined, null);
        }
      }
    };
    el("listen-frequency").oninput = event => event.currentTarget.setCustomValidity("");
    el("listen-down").onclick = () => this.step(-1);
    el("listen-up").onclick = () => this.step(1);
    el("listen-volume").oninput = event => this.change({volume: Number(event.target.value)});
    el("listen-agc").onchange = event => this.change({agc: event.target.checked});
    el("listen-squelch").onchange = event => this.change({squelchDb: event.target.value === "" ? null : Number(event.target.value)});
    el("listen-bfo").onchange = event => this.change({bfoHz: Number(event.target.value)});
    el("listen-deemphasis").onchange = event => this.change({deemphasisUs: Number(event.target.value)});
    for (const edge of ["low", "high"]) {
      el("listen-" + edge).onchange = event => this.edge(edge, Number(event.target.value));
      el("listen-" + edge + "-handle").onkeydown = event => {
        if (!this.target || !["ArrowLeft", "ArrowRight"].includes(event.key)) return;
        event.preventDefault();
        const hz = this.target.plan[edge + "Hz"] + (event.key === "ArrowLeft" ? -10 : 10);
        this.edge(edge, hz);
      };
    }
    el("listen-marker").onkeydown = event => {
      if (!["ArrowLeft", "ArrowRight"].includes(event.key)) return;
      event.preventDefault();
      this.step(event.key === "ArrowLeft" ? -1 : 1);
    };
  }

  get radio() { return this.getState()?.listen; }
  get live() { const state = this.getState(); return state?.phase === "running" && !state.retuning && state.sessionRequested?.source !== "ic7760" && !!this.radio; }
  get target() { return this.listenTarget ?? this.radio; }
  get plan() { return this.preview ?? this.target?.plan; }

  update(state) {
    if (!state) return;
    const receiverChanged = this.receiverId !== state.listen?.receiverId || this.sessionId !== state.sessionId
      || this.vfoId !== state.listen?.vfoId;
    if (receiverChanged) this.requestId = 0;
    const superseded = receiverChanged || state.listen?.sessionId !== state.sessionId || state.listenRequestId > this.requestId;
    const rfChanged = receiverChanged || this.radioEpoch !== state.listen?.rfEpoch;
    this.requestId = Math.max(this.requestId ?? 0, state.listenRequestId ?? 0);
    if (superseded || state.phase !== "running" || state.sessionRequested?.source === "ic7760") this.pendingSilence = null;
    if (superseded || rfChanged || !this.live) {
      this.listenTarget = null;
      this.listenCommands.clear();
    }
    if (rfChanged) {
      this.receiverId = state.listen?.receiverId;
      this.sessionId = state.sessionId;
      this.vfoId = state.listen?.vfoId;
      this.radioEpoch = state.listen?.rfEpoch;
      this.drag = null;
      this.preview = null;
      this.viewTarget = null;
      this.pinch = null;
      this.scope.previewView?.(null);
      this.viewCommands.clear();
      this.commandError = null;
    }
    for (const id of ["scope-full", "span", "dial", "zoom-in", "zoom-out", "listen-toggle", "listen-settings"]) el(id).disabled = !this.live;
    for (const node of el("listen-controls").querySelectorAll("input, button, select")) node.disabled = !this.live;
    if (!this.live) {
      this.pinch = null;
      if (this.drag) this.cancel();
      this.viewCommands.clear();
      el("listen-controls").hidden = true;
      el("listen-settings").setAttribute("aria-expanded", "false");
    } else if (this.pendingSilence && !this.listenTarget && this.radio.plan) {
      if (this.listenCommands.busy) this.listenTarget = this.silenceTarget();
      else this.resumeSilence();
    }
    this.writeControls();
    this.overlay();
  }

  writeControls() {
    const current = this.target;
    if (!current?.plan) {
      el("listen-status").textContent = "";
      el("listen-status").title = "";
      el("listen-toggle").setAttribute("aria-pressed", "false");
      el("listen-settings").textContent = "Audio ▾";
      return;
    }
    const p = this.plan;
    el("listen-toggle").setAttribute("aria-pressed", String(current.enabled));
    if (this.radio) {
      const rate = this.radio.rateHz;
      for (const option of el("listen-mode").options) {
        const min = {WFM: 240000, NFM: 15000, AM: 12000}[option.value] ?? 12000;
        option.disabled = rate < min;
      }
    }
    el("listen-mode").value = p.mode;
    const frequency = el("listen-frequency");
    if (document.activeElement !== frequency) frequency.value = (p.dialHz / 1e6).toFixed(6);
    el("listen-volume").value = p.volume;
    el("listen-agc").checked = p.agc;
    for (const [id, value] of [["listen-squelch", p.squelchDb ?? ""], ["listen-low", p.lowHz],
      ["listen-high", p.highHz], ["listen-bfo", p.bfoHz]]) {
      if (document.activeElement !== el(id)) el(id).value = value;
    }
    el("listen-bfo-label").hidden = p.mode !== "CW";
    el("listen-deemphasis-label").hidden = p.mode !== "WFM";
    el("listen-deemphasis").value = p.deemphasisUs;
    const radio = this.radio;
    const phaseLabels = {tuning: "Tuning", listening: "Listening", settling: "Settling",
      audioUnavailable: "Audio unavailable", disabled: ""};
    const error = radio?.error?.message ?? radio?.error;
    let status = "";
    if (this.live) {
      status = this.commandError ?? error
        ?? (radio?.requestedCenterHz != null && !radio.centreVerified ? "Centre unverified" : phaseLabels[radio?.phase] ?? "");
      if (!this.commandError && radio?.phase === "audioUnavailable" && radio.audioStats?.deviceError) {
        status += " · Turn Listen off and on to retry";
      }
    } else if (this.getState()?.phase === "finished" && radio?.phase === "audioUnavailable") {
      status = error ?? phaseLabels.audioUnavailable;
    }
    el("listen-status").textContent = status;
    el("listen-status").title = status;
    el("listen-settings").textContent = p.mode + " · " + (p.dialHz / 1e6).toFixed(6) + " ▾";
    if (radio?.tuningCapability === "fixed") {
      const [low, high] = bounds(p, radio);
      const available = low <= high;
      frequency.title = available ? `${(low / 1e6).toFixed(6)}–${(high / 1e6).toFixed(6)} MHz` : "";
      const hop = this.stepSize(p);
      el("listen-down").disabled = !this.live || !available || p.dialHz - hop < low;
      el("listen-up").disabled = !this.live || !available || p.dialHz + hop > high;
    } else {
      frequency.title = "";
      el("listen-down").disabled = el("listen-up").disabled = !this.live;
    }
  }

  stepSize(plan) { return el("listen-fine").checked ? Math.max(1, modeSpecs[plan.mode].step / 10) : modeSpecs[plan.mode].step; }
  step(direction) {
    if (!this.target?.plan) return;
    this.change({dialHz: this.target.plan.dialHz + direction * this.stepSize(this.target.plan)});
  }
  edge(name, hz) {
    if (!this.target || !Number.isFinite(hz)) return;
    this.changeTuning(adjustEdgeWithinSpan(this.target.plan, name, hz, this.radio));
  }
  changeTuning({dialHz, lowHz, highHz}, viewRevision) {
    this.change({dialHz, lowHz, highHz}, undefined, viewRevision);
  }

  showError(error) {
    this.commandError = error?.message ?? String(error);
    this.writeControls();
  }

  async recoverCommand(error, queue, change) {
    if (String(error?.code).startsWith("Stale")) {
      queue.clear();
      if (change) this.listenTarget = this.pendingSilence && this.live ? this.silenceTarget() : null;
      try {
        this.render(await this.invoke("get_state"));
      } catch {
        // Keep the original command error visible if recovery also fails.
      }
    }
    if (!change || (this.sameListener(change) && !queue.pending)) this.showError(error);
  }

  sameListener(change) {
    const radio = this.radio;
    return radio && radio.receiverId === change.receiverId && radio.sessionId === change.sessionId
      && radio.sessionId === this.getState().sessionId && radio.vfoId === change.vfoId;
  }

  // A reset can discard a tune and its queued edits. Only explicit Off and
  // zero volume survive, and neither may undo silence already in effect.
  silenceTarget() {
    const {off, mute} = this.pendingSilence, radio = this.radio;
    return {...radio, enabled: radio.enabled && !off, plan: mute ? {...radio.plan, volume: 0} : radio.plan};
  }

  resumeSilence() {
    const {failed} = this.pendingSilence, radio = this.radio;
    const target = this.silenceTarget();
    if (target.enabled === radio.enabled && target.plan.volume === radio.plan.volume) {
      this.pendingSilence = null;
      return;
    }
    if (failed?.code === "StaleRevision" && failed.rfEpoch === radio.rfEpoch && failed.revision === radio.revision
        && (failed.viewRevision == null || failed.viewRevision === this.getState().scopeView?.revision)) return;
    this.listenTarget = target;
    this.commandError = null;
    this.listenCommands.submit({...target, viewRevision: null});
  }

  // Cluster selection is confined to the current capture, even on tunable radios.
  tuneSpot(dialHz) {
    if (!this.live || !this.target?.plan) return "Start receive to tune Listen.";
    if (!withinSpan({...this.target.plan, dialHz}, this.radio, this.radio.centerHz))
      return "Outside the current receive span.";
    this.change({dialHz}, undefined, null);
    return null;
  }

  // Keep the view guard of an unsent click unless a new absolute dial replaces it.
  change(patch, enabled, viewRevision = this.listenCommands.pending?.viewRevision ?? null) {
    if (!this.live || !this.target?.plan) return;
    const target = this.listenTarget ?? (this.pendingSilence ? this.silenceTarget() : this.radio);
    const plan = normalizeDial({...target.plan, ...patch}, this.radio);
    if (!plan) return this.showError(this.radio.tuningCapability === "fixed"
      ? "Fixed source: frequency outside usable RF span" : "VFO passband outside usable RF span");
    this.listenTarget = {...target, enabled: enabled ?? target.enabled, plan};
    this.commandError = null;
    this.overlay();
    this.writeControls();
    const off = enabled == null ? this.pendingSilence?.off : !enabled;
    const mute = patch.volume == null ? this.pendingSilence?.mute : patch.volume === 0;
    // An older reply may retire only the intent it actually sent.
    this.pendingSilence = off || mute ? {off, mute} : null;
    this.listenCommands.submit({...this.listenTarget, rfEpoch: this.radio.rfEpoch, viewRevision,
      combined: !!this.listenCommands.pending});
  }

  async sendListen(change) {
    const radio = this.radio;
    if (!this.live || !this.sameListener(change) || radio.rfEpoch !== change.rfEpoch) return;
    const {rfEpoch, revision} = radio, silence = this.pendingSilence;
    if (silence && change.viewRevision != null && change.viewRevision !== this.getState().scopeView?.revision) return;
    try {
      const snapshot = await this.invoke("set_listen", {request: {receiverId: radio.receiverId, sessionId: radio.sessionId,
        vfoId: radio.vfoId, baseVfoRevision: revision, rfEpoch, baseViewRevision: change.viewRevision,
        requestId: ++this.requestId, enabled: change.enabled, plan: change.plan}});
      if (this.pendingSilence === silence) this.pendingSilence = null;
      this.render(snapshot);
    } catch (error) {
      if (!this.sameListener(change)) return;
      const code = error?.code;
      if (rfEpoch === this.radio.rfEpoch) {
        if (code === "Listen" && this.pendingSilence) this.listenCommands.clear();
        await this.recoverCommand(error, this.listenCommands, change);
      }
      if (silence && this.pendingSilence === silence) {
        // A rejected band change can end StaleSession without changing the RF epoch.
        if (!silence.failed && (code === "StaleRevision" || code === "StaleSession" || (code === "Listen" && change.combined))) {
          silence.failed = {code, rfEpoch, revision, viewRevision: change.viewRevision};
        } else this.pendingSilence = null;
      }
    }
  }

  /** The viewport the user is working from: latest local request, else what is shown. */
  currentView(source) {
    if (this.viewTarget) return {low: this.viewTarget.centerHz - this.viewTarget.spanHz / 2, span: this.viewTarget.spanHz};
    if (this.scope.preview) return {...this.scope.preview};
    const requested = this.getState().scopeView;
    if (requested) return {low: requested.centerHz - requested.spanHz / 2, span: requested.spanHz};
    const rendered = rfViewport(source);
    return rendered ? {low: rendered.low, span: rendered.span} : null;
  }

  settlePreview() {
    // Once the backend has applied the last request, frames carry the new range.
    // Keep the preview until such a frame is drawn so nothing snaps back.
    const deadline = performance.now() + 3000;
    const check = () => {
      const frame = this.scope.frame, state = this.getState();
      if (this.viewTarget || this.viewCommands.busy) return;
      if (!frame || (frame.viewRevision ?? 0) >= (state?.scopeView?.revision ?? 0)) {
        this.scope.previewView?.(null);
      } else if (performance.now() < deadline) {
        requestAnimationFrame(check);
      } else {
        this.scope.previewView?.(null);
      }
    };
    requestAnimationFrame(check);
  }

  setView(view, source = this.scope.sourceGeometry?.() ?? this.scope.frame) {
    if (!source || !this.live) return;
    const rfEpoch = source.rfEpoch ?? source.epoch;
    if (rfEpoch !== this.radio.rfEpoch || source.sessionId !== this.radio.sessionId
        || (source.receiverId != null && source.receiverId !== this.radio.receiverId)) return;
    this.viewTarget = view;
    this.scope.previewView?.(view);
    this.viewCommands.submit({...view, receiverId: this.radio.receiverId, sessionId: this.radio.sessionId, rfEpoch});
  }

  async sendView(change) {
    const state = this.getState(), radio = state?.listen;
    if (!this.live || radio.receiverId !== change.receiverId || radio.sessionId !== change.sessionId || radio.rfEpoch !== change.rfEpoch) return;
    try {
      this.render(await this.invoke("set_scope_view", {receiverId: radio.receiverId,
        sessionId: radio.sessionId, rfEpoch: change.rfEpoch, baseViewRevision: state.scopeView?.revision ?? 0,
        centerHz: change.centerHz, spanHz: change.spanHz}));
    } catch (error) { await this.recoverCommand(error, this.viewCommands); }
  }

  overlay() {
    const shown = this.scope.preview;
    const base = rfViewport(this.scope.frame ?? this.scope.plan);
    const view = shown && base ? {...base, low: shown.low, high: shown.low + shown.span, span: shown.span} : base, plan = this.plan;
    const overlay = el("listen-overlay");
    overlay.hidden = !this.live || !view || !plan;
    if (overlay.hidden) return;
    overlay.dataset.dialHz = plan.dialHz;
    overlay.dataset.lowHz = plan.lowHz;
    overlay.dataset.highHz = plan.highHz;
    overlay.dataset.revision = this.radio.revision;
    const percentage = hz => (hz - view.low) / view.span * 100;
    const dial = percentage(plan.dialHz);
    const low = percentage(plan.dialHz + plan.lowHz);
    const high = percentage(plan.dialHz + plan.highHz);
    const passband = el("listen-passband");
    passband.style.left = clamp(low, 0, 100) + "%";
    passband.style.width = Math.max(0, clamp(high, 0, 100) - clamp(low, 0, 100)) + "%";
    for (const [id, position] of [["marker", dial], ["low-handle", low], ["high-handle", high]]) {
      const node = el("listen-" + id);
      node.hidden = position < 0 || position > 100;
      node.style.left = position + "%";
    }
  }

  showCursor() {
    const cursor = el("cursor");
    const view = this.scope.shownView();
    cursor.hidden = this.cursor == null || !view;
    if (cursor.hidden) return;
    cursor.textContent = groupedFreq(view.low + this.cursor * view.span) + " Hz";
    cursor.style.left = clamp(this.cursor * this.plot.clientWidth, 64, this.plot.clientWidth - 64) + "px";
  }

  fraction(event) {
    const bounds = this.plot.getBoundingClientRect();
    return clamp((event.clientX - bounds.left) / bounds.width, 0, 1);
  }

  scopeHit(x, y) {
    // WebKit can keep sending wheel events to the first target in a scroll sequence.
    const hit = document.elementFromPoint(x, y);
    return hit?.closest(".scope-plot, #axis, #bandmap") ? hit : null;
  }

  wheel(event) {
    const hit = this.scopeHit(event.clientX, event.clientY);
    if (!hit) return;
    event.preventDefault();
    const source = this.scope.sourceGeometry?.() ?? this.scope.frame;
    if (!this.live || !source) return;
    const view = this.currentView(source);
    if (!view) return;
    const intent = wheelIntent(event);
    if (!intent.pixels) return;
    if (intent.kind === "zoom" && !intent.pinch && hit.matches("#axis > span")) {
      this.step(-Math.sign(intent.pixels));
      return;
    }
    if (intent.kind === "pan") {
      this.setView(panByPixels(view, source, intent.pixels, this.plot.getBoundingClientRect().width), source);
    } else {
      this.setView(zoomByPixels(view, source, this.fraction(event), intent.pixels), source);
    }
  }

  /**
   * Touchpad pinch forwarded by the Linux shell. `scale` is relative to the
   * gesture start; the waterfall zooms around the frequency under the pointer.
   * phase: 0 begin, 1 update, 2 end, 3 cancel.
   */
  nativePinch(phase, scale, x, y) {
    const source = this.scope.sourceGeometry?.() ?? this.scope.frame;
    if (phase === 0) {
      if (!this.live || !source || !this.scopeHit(x, y)) { this.pinch = null; return; }
      const view = this.currentView(source);
      if (!view) { this.pinch = null; return; }
      this.pinch = {view, source, fraction: this.fraction({clientX: x})};
      return;
    }
    const pinch = this.pinch;
    if (!pinch) return;
    if (phase === 1 && scale > 0 && Number.isFinite(scale)) {
      const spanHz = clamp(pinch.view.span / scale, Math.min(1000, pinch.source.rateHz), pinch.source.rateHz);
      const centerHz = pinch.view.low + pinch.fraction * pinch.view.span + (.5 - pinch.fraction) * spanHz;
      this.setView(clampView(centerHz, spanHz, pinch.source), pinch.source);
    } else if (phase >= 2) {
      this.pinch = null;
    }
  }

  down(event) {
    const frame = this.scope.frame;
    if (!this.live || !frame || !this.plan || event.button !== 0) return;
    const rfEpoch = frame.rfEpoch ?? frame.epoch;
    if (rfEpoch !== this.radio.rfEpoch) return;
    const id = event.target.id;
    const kind = id === "listen-marker" ? "dial" : id === "listen-low-handle" ? "low"
      : id === "listen-high-handle" ? "high" : "pan";
    event.preventDefault();
    if (kind !== "pan") event.target.focus();
    this.drag = {kind, id: event.pointerId, clientX: event.clientX, clientY: event.clientY, rfEpoch,
      viewRevision: frame.viewRevision ?? 0, plan: {...this.plan}, view: rfViewport(frame), moved: false,
      source: {centerHz: frame.centerHz, rateHz: frame.rateHz, sessionId: frame.sessionId,
        receiverId: frame.receiverId, rfEpoch}, lastSent: 0};
    if (event.isTrusted) this.plot.setPointerCapture(event.pointerId);
  }

  move(event) {
    const drag = this.drag;
    if (!this.live || !drag || drag.id !== event.pointerId || drag.rfEpoch !== this.radio?.rfEpoch) return;
    const deltaX = event.clientX - drag.clientX;
    if (!drag.moved && Math.hypot(deltaX, event.clientY - drag.clientY || 0) < 4) return;
    drag.moved = true;
    const delta = deltaX / this.plot.getBoundingClientRect().width * drag.view.span;
    if (drag.kind === "pan") {
      drag.finalView = clampView((drag.view.low + drag.view.high) / 2 - delta, drag.view.span, drag.source);
    } else if (drag.kind === "dial") {
      this.preview = normalizeDial({...drag.plan, dialHz: Math.round(drag.plan.dialHz + delta)}, this.radio);
    } else {
      this.preview = adjustEdgeWithinSpan(drag.plan, drag.kind, drag.plan[drag.kind + "Hz"] + delta, this.radio);
    }
    if (drag.kind !== "pan") this.overlay();
    const now = performance.now();
    if (now - drag.lastSent >= 50) {
      drag.lastSent = now;
      if (drag.finalView) this.setView(drag.finalView, drag.source);
      else if (this.preview && withinSpan(this.preview, this.radio)) this.changeTuning(this.preview, drag.viewRevision);
    }
  }

  up(event) {
    const drag = this.drag;
    if (!drag || drag.id !== event.pointerId) return;
    if (!this.live || drag.rfEpoch !== this.radio?.rfEpoch) { this.cancel(); return; }
    if (drag.moved || Math.hypot(event.clientX - drag.clientX, event.clientY - drag.clientY || 0) >= 4) this.move(event);
    const preview = this.preview;
    this.drag = null;
    this.preview = null;
    if (this.plot.hasPointerCapture(event.pointerId)) this.plot.releasePointerCapture(event.pointerId);
    if (drag.moved && drag.kind === "pan" && drag.finalView) this.setView(drag.finalView, drag.source);
    else if (drag.moved && preview) this.changeTuning(preview, drag.viewRevision);
    else if (!drag.moved && drag.kind === "pan") {
      // A click from an obsolete viewport must not select an unrelated RF bin.
      if ((this.scope.frame?.viewRevision ?? 0) !== drag.viewRevision) return;
      this.change({dialHz: frequencyAt(drag.view, this.fraction(event))}, undefined, drag.viewRevision);
    }
    this.overlay();
  }

  cancel() {
    this.drag = null;
    this.preview = null;
    this.overlay();
  }
}
