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
    this.state.textContent = this.stopError ? "pending:tx.release_unconfirmed"
      : !status.hotkeyReady && !status.active ? "pending:tx.hotkey_unavailable" : status.state;
    this.watchdog.textContent = status.watchdogArmed
      ? "pending:tx.watchdog_armed" : "pending:tx.watchdog_idle";
  }

  async refresh() {
    if (this.stopping) return;
    const sequence = ++this.sequence;
    try {
      const status = await this.invoke("tx_status");
      if (sequence === this.sequence && !this.stopping) this.render(status);
    } catch (_) {
      if (sequence === this.sequence) this.state.textContent = "pending:tx.status_unavailable";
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
      this.state.textContent = "pending:tx.release_unconfirmed";
    } finally {
      this.stopping = false;
    }
  }
}
