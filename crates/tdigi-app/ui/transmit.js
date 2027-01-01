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
  senderMismatch: "The sending callsign must match My Call in Station Details.",
  preparing: "Preparing transmission",
  failed: "Transmission failed.",
  scheduled: "Waiting for the next slot",
  complete: "Transmission complete",
  bandUnavailable: "Transmit is not allowed on this frequency.",
  invalidSettings: "Invalid transmit settings. Check level, offset, watchdog and device.",
  invalidPttAddress: "Invalid CAT address. Use a numeric IP and port.",
  invalidPttPort: "Invalid PTT serial port.",
});

const stopWarning = value => value === TX_TEXT.releaseUnconfirmed || value === TX_TEXT.audioStopUnconfirmed;

export class TransmitControls {
  constructor(invoke, state, watchdog, buttons) {
    this.invoke = invoke;
    this.state = state;
    this.watchdog = watchdog;
    this.request = 0;
    this.lastStop = 0;
    this.stopping = false;
    this.stopError = null;
    this.lostStop = false;
    this.setArmEnabled(false);
    for (const button of buttons) button.onclick = () => { void this.stop(); };
  }

  setArmEnabled(enabled) {
    this.canArm = Boolean(enabled);
    const arm = globalThis.document?.getElementById("tx-arm");
    if (arm) arm.disabled = !this.canArm;
  }

  suspendArm() {
    this.setArmEnabled(false);
    this.renderKey = null;
  }

  render(status, error = null) {
    // Session snapshots can arrive in a different order than the requests.
    if ((status.sequence ?? 0) < (this.lastStatus?.sequence ?? 0)) return;
    this.lastStatus = status;
    this.requestEpoch = status.requestEpoch;
    // A hotkey retry can update a device warning. Only a successful Stop
    // reply can clear a missing response to the Stop button.
    if (!this.lostStop) {
      if (status.releaseUnconfirmed) this.stopError = status.state;
      else if (!status.active && !status.armed) this.stopError = null;
    }
    this.paint(status, error);
  }

  paint(status, error = null) {
    const {sequence, ...display} = status;
    this.armed = status.armed && !status.active && !status.releaseUnconfirmed && !this.stopError && !error;
    this.pollFast = Boolean(status.armed || status.active || status.watchdogArmed);
    const key = JSON.stringify([display, this.stopError, error]);
    if (key === this.renderKey) return;
    this.renderKey = key;
    const busy = Boolean(status.armed || status.active || this.stopError || status.releaseUnconfirmed);
    this.setArmEnabled(!busy && !error && status.hotkeyReady && typeof status.requestEpoch === "string");
    if (typeof document !== "undefined") {
      for (const id of ["swl", "swl-dialog"]) {
        const banner = document.getElementById(id);
        if (banner) banner.hidden = busy;
      }
      for (const id of ["openhpsdr-submit", "tci-send"]) {
        const send = document.getElementById(id);
        if (send) send.disabled = !this.armed || !status.hotkeyReady || this.stopping;
      }
    }
    const warning = globalThis.document?.getElementById("tx-stop-warning");
    if (warning) warning.textContent = this.stopError ?? "";
    this.state.textContent = this.stopError ?? error ?? (!status.hotkeyReady && !status.active
      ? TX_TEXT.hotkeyUnavailable : status.armed ? TX_TEXT.armed : status.state);
    this.state.title = this.state.textContent;
    this.watchdog.textContent = status.watchdogArmed
      ? TX_TEXT.watchdogArmed : TX_TEXT.watchdogIdle;
  }

  async arm(expectedRevision, expectedSessionId, mode, confirm) {
    if (!this.canArm || !Number.isSafeInteger(expectedSessionId) || expectedSessionId <= 0) return;
    const expectedEpoch = this.lastStatus.requestEpoch;
    if (!confirm() || !this.canArm || expectedEpoch !== this.lastStatus.requestEpoch) return;
    const request = ++this.request;
    try {
      const status = await this.invoke("tx_arm", {expectedRevision, expectedSessionId, expectedEpoch, mode, licensed: true});
      if (request > this.lastStop) this.render(status);
    } catch (_) {
      // A lost reply can leave the session armed. Check before reporting failure.
      if (request > this.lastStop && expectedEpoch === this.lastStatus.requestEpoch) {
        this.suspendArm();
        await this.refresh(expectedEpoch);
      }
    }
  }

  async send(expectedRevision, expectedSessionId, mode, message, cqPeriod) {
    if (!this.armed || !message || this.stopping || this.stopError || this.sending) return;
    this.sending = true;
    const pending = ++this.request;
    try {
      const status = await this.invoke("tx_send", { expectedRevision, expectedSessionId,
        expectedEpoch: this.requestEpoch, mode, message, ...(cqPeriod && {cqPeriod}) });
      if (pending > this.lastStop) this.render(status);
    } catch (error) {
      if (pending === this.request) {
        await this.refresh();
        if (pending + 1 === this.request && this.armed) {
          this.state.textContent = error === TX_TEXT.senderMismatch ? TX_TEXT.senderMismatch : TX_TEXT.failed;
        }
      }
    } finally {
      this.sending = false;
    }
  }

  async refresh(failedArmEpoch) {
    if (this.stopping) return;
    const request = ++this.request;
    try {
      const status = await this.invoke("tx_status");
      if (request <= this.lastStop) return;
      const armFailed = failedArmEpoch !== undefined && failedArmEpoch === status.requestEpoch
        && !status.active && !status.armed && status.hotkeyReady;
      this.render(status, armFailed ? TX_TEXT.armRequired : null);
    } catch (_) {
      if (request === this.request) this.paint(this.lastStatus ?? {}, TX_TEXT.statusUnavailable);
    }
  }

  async sendRequest(request, message) {
    if (!this.armed || this.stopping || this.stopError || request.expectedEpoch !== this.requestEpoch) return;
    const pending = ++this.request;
    this.armed = false;
    try {
      const status = await this.invoke("tx_send", {...request, message});
      if (pending > this.lastStop) this.render(status);
    } catch (error) {
      if (pending === this.request) this.state.textContent = String(error);
    }
  }

  async stop() {
    if (this.stopping) return;
    this.stopping = true;
    this.lastStop = ++this.request;
    this.suspendArm();
    try {
      const status = await this.invoke("tx_stop");
      this.stopError = null;
      this.lostStop = false;
      this.render(status);
    } catch (error) {
      this.lostStop = !stopWarning(error);
      this.stopError = this.lostStop ? TX_TEXT.releaseUnconfirmed : error;
      this.paint(this.lastStatus ?? {});
    } finally {
      this.stopping = false;
    }
  }
}
