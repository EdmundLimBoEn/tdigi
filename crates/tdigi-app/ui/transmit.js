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
  invalidPttAddress: "Invalid CAT address. Use a numeric IP and port.",
  invalidPttPort: "Invalid PTT serial port.",
});

export class TransmitControls {
  constructor(invoke, state, watchdog, buttons) {
    this.invoke = invoke;
    this.state = state;
    this.watchdog = watchdog;
    this.sequence = 0;
    this.stopping = false;
    this.stopError = false;
    for (const button of buttons) button.onclick = () => { void this.stop(); };
  }

  render(status) {
    this.requestEpoch = status.requestEpoch;
    this.armed = status.armed && !status.active;
    this.pollFast = Boolean(status.armed || status.active || status.watchdogArmed);
    const key = JSON.stringify([status, this.stopError]);
    if (key === this.renderKey) return;
    this.renderKey = key;
    if (typeof document !== "undefined") {
      for (const id of ["swl", "swl-dialog"]) {
        const banner = document.getElementById(id);
        if (banner) banner.hidden = Boolean(status.armed || status.active);
      }
      const openhpsdrSend = document.getElementById("openhpsdr-submit");
      if (openhpsdrSend) openhpsdrSend.disabled = !status.armed || !status.hotkeyReady || status.active || this.stopError || this.stopping;
      const send = document.getElementById("tci-send");
      if (send) send.disabled = !status.armed || !status.hotkeyReady || status.active;
      const arm = document.getElementById("tx-arm");
      if (arm) arm.disabled = typeof status.requestEpoch !== "string" || !status.hotkeyReady
        || status.active || status.armed;
    }
    this.state.textContent = this.stopError ? TX_TEXT.releaseUnconfirmed
      : !status.hotkeyReady && !status.active ? TX_TEXT.hotkeyUnavailable : status.armed ? TX_TEXT.armed : status.state;
    this.watchdog.textContent = status.watchdogArmed
      ? TX_TEXT.watchdogArmed : TX_TEXT.watchdogIdle;
  }

  async arm(expectedRevision, expectedSessionId, mode, confirm) {
    const expectedEpoch = this.requestEpoch;
    const current = () => expectedEpoch === this.requestEpoch && !this.stopping && !this.stopError;
    if (typeof expectedEpoch !== "string" || this.stopping || this.stopError) return;
    if (!Number.isSafeInteger(expectedSessionId) || expectedSessionId <= 0 || !confirm() || !current()) return;
    try {
      const status = await this.invoke("tx_arm", {expectedRevision, expectedSessionId, expectedEpoch, mode, licensed: true});
      if (current()) this.render(status);
    } catch (_) {
      // A lost response can trigger a second delivery after the first succeeded.
      if (current()) await this.refresh();
      if (current()) this.state.textContent = TX_TEXT.armRequired;
    }
  }

  async send(expectedRevision, expectedSessionId, mode, message) {
    if (!this.armed || !message || this.stopping || this.stopError || this.sending) return;
    this.sending = true;
    const sequence = ++this.sequence;
    try {
      const status = await this.invoke("tx_send", { expectedRevision, expectedSessionId,
        expectedEpoch: this.requestEpoch, mode, message });
      if (sequence === this.sequence) this.render(status);
    } catch (_) {
      if (sequence === this.sequence) {
        await this.refresh();
        if (sequence + 1 === this.sequence && this.armed) this.state.textContent = TX_TEXT.failed;
      }
    } finally {
      this.sending = false;
    }
  }

  async refresh() {
    if (this.stopping) return;
    const sequence = ++this.sequence;
    try {
      const status = await this.invoke("tx_status");
      if (sequence === this.sequence && !this.stopping) this.render(status);
    } catch (_) {
      if (sequence === this.sequence) this.state.textContent = TX_TEXT.statusUnavailable;
    }
  }

  async sendRequest(request, message) {
    if (!this.armed || this.stopping || this.stopError || request.expectedEpoch !== this.requestEpoch) return;
    const sequence = ++this.sequence;
    this.armed = false;
    try {
      const status = await this.invoke("tx_send", {...request, message});
      if (sequence === this.sequence) this.render(status);
    } catch (error) {
      if (sequence === this.sequence) this.state.textContent = String(error);
    }
  }

  async stop() {
    if (this.stopping) return;
    this.stopping = true;
    ++this.sequence;
    try {
      const status = await this.invoke("tx_stop");
      this.stopError = false;
      this.render(status);
    } catch (_) {
      this.stopError = true;
      this.state.textContent = TX_TEXT.releaseUnconfirmed;
    } finally {
      this.stopping = false;
    }
  }
}
