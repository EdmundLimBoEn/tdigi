export const TX_TEXT = Object.freeze({
  idle: "Not transmitting",
  watchdogIdle: "Watchdog off",
  watchdogArmed: "Watchdog on",
  arm: "Arm TX",
  armed: "Armed for one transmission",
  stop: "Stop TX",
  stopHotkey: "Stop transmitting (Ctrl+Alt+Shift+T). Not available on Linux Wayland.",
  licenceConfirmation: "Confirm you hold an amateur licence that covers this band and mode. Arm one transmission?",
  armRequired: "Arm TX before sending.",
  statusUnavailable: "Transmit status unavailable.",
  hotkeyUnavailable: "Transmit unavailable: the stop shortcut could not be registered.",
  releaseUnconfirmed: "PTT release not confirmed. Press Stop again.",
  transmitting: "Transmitting",
  stopped: "Stopped",
  busy: "A transmission is already active.",
  notEnabledOrNoCall: "Transmit is off or no callsign is set.",
  noOutput: "Choose a transmit audio output.",
  receiverUnavailable: "Receiver unavailable. Start receiving and try again.",
  pttUnavailable: "PTT unavailable. Check the PTT settings.",
  unsupportedMode: "This mode cannot transmit.",
  invalidMessage: "This message cannot be sent in this mode.",
  preparing: "Preparing transmission",
  failed: "Transmission failed.",
  scheduled: "Waiting for the next slot",
  complete: "Transmission complete",
  bandUnavailable: "Transmit is not allowed on this frequency.",
  invalidSettings: "Invalid transmit settings. Check level, offset, watchdog and device.",
  invalidPttAddress: "Invalid rigctld address. Use a numeric IP and port.",
  invalidPttPort: "Invalid PTT serial port.",
});

export class TransmitControls {
  constructor(invoke, state, watchdog, buttons) {
    this.invoke = invoke;
    this.state = state;
    this.watchdog = watchdog;
    this.request = 0;
    this.lastStop = 0;
    this.stopping = false;
    this.stopError = false;
    this.setArmEnabled(false);
    for (const button of buttons) button.onclick = () => { void this.stop(); };
  }

  setArmEnabled(enabled) {
    this.canArm = Boolean(enabled);
    const arm = globalThis.document?.getElementById("tx-arm");
    if (arm) arm.disabled = !this.canArm;
  }

  render(status, error = null) {
    this.lastStatus = status;
    this.pollFast = Boolean(status.armed || status.active || status.watchdogArmed);
    const {sequence, ...display} = status;
    const key = JSON.stringify([display, this.stopError, error]);
    if (key === this.renderKey) return;
    this.renderKey = key;
    const busy = Boolean(status.armed || status.active || this.stopError || status.releaseUnconfirmed);
    this.setArmEnabled(!busy && !error && status.hotkeyReady);
    if (typeof document !== "undefined") {
      for (const id of ["swl", "swl-dialog"]) {
        const banner = document.getElementById(id);
        if (banner) banner.hidden = busy;
      }
    }
    const warning = this.stopError ? TX_TEXT.releaseUnconfirmed : status.releaseUnconfirmed ? status.state : error;
    this.state.textContent = warning ?? (!status.hotkeyReady && !status.active
      ? TX_TEXT.hotkeyUnavailable : status.armed ? TX_TEXT.armed : status.state);
    this.watchdog.textContent = status.watchdogArmed
      ? TX_TEXT.watchdogArmed : TX_TEXT.watchdogIdle;
  }

  refresh() {
    return this.update("tx_status", undefined, TX_TEXT.statusUnavailable);
  }

  arm(request) {
    if (!this.canArm) return;
    return this.update("tx_arm", request, TX_TEXT.armRequired);
  }

  async update(command, args, error) {
    if (this.stopping) return;
    const request = ++this.request;
    try {
      const status = await this.invoke(command, args);
      // Stop invalidates older requests even if its reply was lost. Otherwise
      // the session lock determines which snapshot is newer.
      if (request <= this.lastStop) return;
      if ((status.sequence ?? 0) < (this.lastStatus?.sequence ?? 0)) return;
      this.render(status);
    } catch (_) {
      if (request === this.request) this.render(this.lastStatus ?? {}, error);
    }
  }

  async stop() {
    if (this.stopping) return;
    this.stopping = true;
    this.lastStop = ++this.request;
    this.setArmEnabled(false);
    this.renderKey = null;
    try {
      const status = await this.invoke("tx_stop");
      this.stopError = false;
      this.render(status);
    } catch (_) {
      this.stopError = true;
      this.render(this.lastStatus ?? {});
    } finally {
      this.stopping = false;
    }
  }
}
