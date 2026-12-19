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
    this.sequence = 0;
    this.applied = 0;
    this.stopping = false;
    this.stopError = false;
    for (const button of buttons) button.onclick = () => { void this.stop(); };
  }

  render(status, error = null) {
    this.lastStatus = status;
    this.pollFast = Boolean(status.armed || status.active || status.watchdogArmed);
    const key = JSON.stringify([status, this.stopError, error]);
    if (key === this.renderKey) return;
    this.renderKey = key;
    if (typeof document !== "undefined") {
      const busy = Boolean(status.armed || status.active || this.stopError || status.releaseUnconfirmed);
      for (const id of ["swl", "swl-dialog"]) {
        const banner = document.getElementById(id);
        if (banner) banner.hidden = busy;
      }
      const arm = document.getElementById("tx-arm");
      if (arm) arm.disabled = busy || !status.hotkeyReady;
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
    if (this.stopError || this.lastStatus?.releaseUnconfirmed) return;
    return this.update("tx_arm", request, TX_TEXT.armRequired);
  }

  async update(command, args, error) {
    if (this.stopping) return;
    const sequence = ++this.sequence;
    try {
      const status = await this.invoke(command, args);
      // A failed overlapping request supplies no newer session state.
      if (sequence > this.applied) {
        this.applied = sequence;
        this.render(status);
      }
    } catch (_) {
      if (sequence === this.sequence) this.render(this.lastStatus ?? {}, error);
    }
  }

  async stop() {
    if (this.stopping) return;
    this.stopping = true;
    this.applied = ++this.sequence;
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
