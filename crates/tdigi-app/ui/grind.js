import { TX_TEXT } from "./transmit.js";

export function optionsFor(fields) {
  const period = fields.cq.value;
  return {
    ft8: fields.modes.value !== "FT4", ft4: fields.modes.value !== "FT8",
    autoReply: fields.activity.value === "reply", idleCq: period !== "off",
    cqOdd: ["odd", "even"].includes(period) ? period === "odd" : null,
    ...Object.fromEntries(["maxQsos", "seconds", "repeats", "slots", "cooldownMinutes"]
      .map(name => [name, fields[name].valueAsNumber]))
  };
}

export function install(invoke, get) {
  const panel = get("grind"), form = get("grind-form"), fields = form.elements;
  const stop = get("grind-stop"), close = get("grind-close"), arm = get("grind-arm");
  const presence = get("grind-presence"), retry = get("grind-retry"), feed = get("grind-feed");
  const error = message => { get("grind-error").textContent = String(message); };
  const sim = () => fields.source.value === "sim";
  let timer, starting = false, stopping = false, pending = false, current;
  function describe() {
    get("grind-info").textContent = sim()
      ? "20 m FT8 and 40 m FT4 · Accelerated slots. Zero removes a limit. SIM contacts stay in this session."
      : "Primary dial only. Confirm every send and check in every 3 minutes. Up to 50 QSOs, 3600 seconds and 30 seconds of TX per minute. Uses your normal logging settings.";
    get("grind-start").textContent = sim() ? "Start simulator" : "Start supervised session";
  }
  function resetOptIn() {
    fields.experimental.checked = false;
    get("grind-start").disabled = true;
  }
  resetOptIn();
  fields.experimental.onchange = () => { get("grind-start").disabled = !fields.experimental.checked; };
  fields.source.onchange = () => { resetOptIn(); describe(); };
  function controls(running) {
    close.disabled = running;
    stop.disabled = !running;
    get("grind-options").disabled = running;
    form.hidden = running;
    get("grind-state").textContent = running ? (sim() ? "SIM · Running" : "LIVE · Supervised") : "Off";
  }
  function render(status) {
    current = status;
    controls(status.running);
    const {qsos, attempts, perHour, successPercent} = status.stats;
    get("grind-totals").textContent = `${qsos} QSOs · ${perHour.toFixed(1)}/h · ${attempts} attempts · ${successPercent.toFixed(0)}%`;
    const plan = status.proposal;
    presence.hidden = !status.presence;
    retry.hidden = !status.retry;
    retry.textContent = `Clear cooldown · ${status.retry}`;
    arm.hidden = !plan;
    arm.disabled = pending || stopping || status.presence;
    if (plan) arm.textContent = `${plan.message}\n${plan.slice.mode} · ${plan.slice.dialHz} Hz + ${plan.hz} Hz · ${plan.odd ? "Odd" : "Even"}\nArm and send once`;
    const lines = status.feed.join("\n");
    if (feed.textContent !== lines) {
      feed.textContent = lines;
      feed.scrollTop = feed.scrollHeight;
    }
  }
  async function halt() {
    stopping = true;
    arm.disabled = true;
    try {
      await invoke("grind_stop");
    } catch (e) {
      error(e);
      if (!sim()) await invoke("tx_stop").catch(error);
    }
  }
  async function poll() {
    clearTimeout(timer);
    try {
      const status = await invoke("grind_status");
      render(status);
      if (!status.running) return;
    } catch (e) {
      error(e);
      await halt();
    }
    timer = setTimeout(poll, 250);
  }
  async function confirm(action) {
    if (pending || stopping || !current?.running) return;
    const {id, ticket} = current;
    if (action === "arm" && !window.confirm(TX_TEXT.licenceConfirmation)) return;
    pending = true;
    arm.disabled = true;
    error("");
    try {
      await invoke("grind_confirm", {id, ticket, action, licensed: action === "arm"});
    } catch (e) { error(e); }
    finally { pending = false; }
  }
  arm.onclick = () => confirm("arm");
  presence.onclick = () => confirm("present");
  retry.onclick = () => confirm("retry");
  form.onsubmit = async event => {
    event.preventDefault();
    if (starting || current?.running || !fields.experimental.checked) return;
    const experimental = fields.experimental.checked;
    resetOptIn();
    starting = true;
    stopping = false;
    error("");
    controls(true);
    try {
      const state = sim() ? {} : await invoke("get_state");
      if (!stopping) {
        await invoke("grind_start", {experimental, simulate: sim(), options: optionsFor(fields),
          revision: state.configRevision ?? 0, receiver: state.sessionId ?? 0});
        if (stopping) await halt();
      }
    } catch (e) { error(e); }
    finally { starting = false; await poll(); }
  };
  stop.onclick = halt;
  panel.oncancel = event => {
    if (close.disabled) { event.preventDefault(); void halt(); }
  };
  close.onclick = () => panel.close();
  get("grind-open").onclick = () => {
    resetOptIn();
    describe();
    panel.showModal();
    void poll();
  };
  invoke("grind_initial").then(initial => {
    if (!initial) return;
    fields.source.value = "live";
    fields.modes.value = initial.ft4 && initial.ft8 ? "both" : initial.ft4 ? "FT4" : "FT8";
    fields.activity.value = initial.autoReply ? "reply" : "hunt";
    fields.cq.value = !initial.idleCq ? "off" : initial.cqOdd == null ? "auto" : initial.cqOdd ? "odd" : "even";
    for (const name of ["maxQsos","seconds","repeats","slots","cooldownMinutes"]) fields[name].value = initial[name];
    get("grind-open").onclick();
  }).catch(error);
}

if (globalThis.window?.__TAURI__) install(window.__TAURI__.core.invoke, id => document.getElementById(id));
