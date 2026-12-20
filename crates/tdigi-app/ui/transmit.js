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
  audioStopUnconfirmed: "Audio stop not confirmed. Transmit remains blocked.",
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

const stopWarning = value => value === TX_TEXT.releaseUnconfirmed || value === TX_TEXT.audioStopUnconfirmed;

export class TransmitControls {
  constructor(invoke, state, watchdog, buttons) {
    this.invoke = invoke;
    this.state = state;
    this.watchdog = watchdog;
    this.sequence = 0;
    this.stopping = false;
    this.stopError = null;
    this.lostStop = false;
    for (const button of buttons) button.onclick = () => { void this.stop(); };
  }

  showState(message, status) {
    this.state.textContent = message;
    this.state.title = message;
    const warning = globalThis.document?.getElementById("tx-stop-warning");
    if (warning) warning.textContent = this.stopError ?? "";
    const busy = Boolean(status?.armed || status?.active || this.stopError);
    const arm = globalThis.document?.getElementById("tx-arm");
    if (arm) arm.disabled = busy || !status?.hotkeyReady;
    if (status || this.stopError) {
      for (const id of ["swl", "swl-dialog"]) {
        const banner = globalThis.document?.getElementById(id);
        if (banner) banner.hidden = busy;
      }
    }
  }

  render(status) {
    this.pollFast = Boolean(status.armed || status.active || status.watchdogArmed);
    // Only a successful Stop can clear a missing Stop response. A known
    // device warning can change on a retry through the global hotkey.
    if (!this.lostStop) {
      if (status.releaseUnconfirmed) this.stopError = status.state;
      else if (!status.active && !status.armed) this.stopError = null;
    }
    const key = JSON.stringify([status, this.stopError]);
    if (key === this.renderKey) return;
    this.renderKey = key;
    const message = !status.hotkeyReady && !status.active
      ? TX_TEXT.hotkeyUnavailable : status.armed ? TX_TEXT.armed : status.state;
    this.showState(this.stopError ?? message, status);
    this.watchdog.textContent = status.watchdogArmed
      ? TX_TEXT.watchdogArmed : TX_TEXT.watchdogIdle;
  }

  async refresh() {
    if (this.stopping) return;
    const sequence = ++this.sequence;
    try {
      const status = await this.invoke("tx_status");
      if (sequence === this.sequence && !this.stopping) this.render(status);
    } catch (_) {
      if (sequence !== this.sequence) return;
      this.renderKey = null;
      this.showState(this.stopError ?? TX_TEXT.statusUnavailable);
    }
  }

  async stop() {
    if (this.stopping) return;
    this.stopping = true;
    ++this.sequence;
    try {
      const status = await this.invoke("tx_stop");
      this.stopError = null;
      this.lostStop = false;
      this.render(status);
    } catch (error) {
      this.renderKey = null;
      this.lostStop = !stopWarning(error);
      this.stopError = this.lostStop ? TX_TEXT.releaseUnconfirmed : error;
      this.showState(this.stopError);
    } finally {
      this.stopping = false;
    }
  }
}
