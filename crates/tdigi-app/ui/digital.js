const profiles = {
  js8: ["JS8Call", "A"], "js8-fast": ["JS8Fast", "B"],
  "js8-turbo": ["JS8Turbo", "C"], "js8-slow": ["JS8Slow", "E"],
  rtty: ["RTTY"], "olivia-8-250": ["OLIVIA8_250"], "olivia-8-500": ["OLIVIA"],
  "olivia-16-500": ["OLIVIA16"], "olivia-32-1000": ["OLIVIA32"],
};

export function observedSlot(records, profile, dial, message) {
  const speed = profiles[profile]?.[1];
  const to = message.trim().toUpperCase().split(/[>\s]+/)[0];
  if (!speed || !to || to === "CQ") return null;
  for (let i = records.length - 1; i >= 0; i--) {
    const record = records[i];
    const frame = record.js8?.frames.at(-1);
    if (record.provenance !== "replay" && !record.offAir && record.dialHz === dial && record.js8?.complete && record.js8.sender === to
        && frame?.speed === speed && !frame.lowConfidence && !record.lowConfidence) {
      return frame.slotUtc;
    }
  }
  return null;
}

export function digitalControls(invoke, tx, state, records) {
  const el = id => document.getElementById(id);
  const dialog = el("digital-dialog"), form = el("digital-form"), result = el("digital-result");
  const field = name => form.elements.namedItem(name);
  let armed = null, arming = false, busy = false;
  const reset = () => {
    armed = null;
    el("digital-radio").textContent = "Arm radio";
    el("digital-fields").disabled = false;
  };
  el("digital-open").onclick = () => {
    field("dial").value = state()?.effective?.dialHz ?? 14078000;
    result.textContent = "";
    dialog.showModal();
  };
  el("digital-close").onclick = () => dialog.close();
  dialog.onclose = () => {
    if (armed || arming) void tx.stop();
    reset();
  };
  el("digital-stop").onclick = async () => {
    reset();
    await tx.stop();
    result.textContent = tx.state.textContent;
  };
  form.oninput = () => {
    if (!busy) result.textContent = "";
  };
  form.onsubmit = async event => {
    event.preventDefault();
    if (busy || !state()) return;
    const action = event.submitter?.value;
    if (!["live", "simulate", "save"].includes(action)) return;
    const {configRevision: expectedRevision, sessionId: session, effective} = state();
    const profile = field("profile").value, dialHz = Number(field("dial").value);
    const message = field("message").value.trim();
    const request = {profile, dialHz, message, maxSeconds: Number(field("limit").value),
      replyToUtc: observedSlot(records(), profile, dialHz, message)};
    const epoch = tx.requestEpoch;
    let operation = {action}, sending = false;
    busy = true;
    try {
      if (action === "live") {
        if (!armed) {
          if (!["ic705","xiegu-g90"].includes(effective?.readback) || effective.dialHz !== dialHz || !tx.canArm) {
            throw new Error("Start the matching IC-705 or G90 receiver with CAT and check the dial.");
          }
          if (!window.confirm(`Confirm your licence covers ${profile} at ${dialHz} Hz. Arm the radio for this message?`)) return;
          arming = true;
          const status = await invoke("tx_arm", {expectedRevision, expectedSessionId: session,
            expectedEpoch: epoch, mode: profiles[profile][0], licensed: true});
          arming = false;
          tx.render(status);
          if (!dialog.open || !tx.armed || tx.requestEpoch !== status.requestEpoch) {
            await tx.stop();
            return;
          }
          armed = {request, expectedRevision, operation: {action, session, epoch: status.requestEpoch}};
          el("digital-fields").disabled = true;
          el("digital-radio").textContent = "Send on radio";
          result.textContent = request.replyToUtc ? `Reply opposite ${request.replyToUtc}` : "Armed for one message";
          return;
        }
        if (!tx.armed || armed.operation.epoch !== epoch) throw new Error("Arm expired. Press Stop TX and try again.");
      } else {
        if (armed) throw new Error("Press Stop TX before changing outputs.");
        if (action === "simulate") {
          if (!window.confirm("Confirm licence coverage and arm one loopback message? No radio or speaker is used.")) return;
          operation = {action, epoch, licensed: true};
        }
      }
      result.textContent = action === "simulate"
        ? "Checking and sending to loopback… Press Stop TX to cancel."
        : "Checking the waveform…";
      sending = Boolean(armed);
      const args = armed ?? {request, operation, expectedRevision};
      reset();
      result.textContent = await invoke("digital_tx", args);
      if (action === "live") dialog.close();
    } catch (error) {
      // A lost IPC acknowledgement may leave a live arm or a queued job.
      if (arming || sending) {
        arming = false;
        await tx.stop();
      }
      result.textContent = String(error);
    } finally {
      busy = false;
      await tx.refresh();
    }
  };
}
