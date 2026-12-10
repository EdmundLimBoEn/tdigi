const el = id => document.getElementById(id);
const errors = new Set([
  "pending:qrz.network_error", "pending:qrz.auth_error", "pending:qrz.service_error",
  "pending:qrz.invalid_response", "pending:qrz.keychain_unavailable", "pending:qrz.invalid_key",
  "pending:qrz.cache_error", "pending:qrz.busy", "pending:qrz.rate_limited", "pending:qrz.no_key",
]);

export class QrzSettings {
  constructor(invoke) {
    this.invoke = invoke;
    this.busy = false;
    el("qrz-save").onclick = () => {
      const key = el("qrz-key").value;
      el("qrz-key").value = "";
      void this.run(() => this.invoke("save_qrz_key", { key }));
    };
    el("qrz-delete").onclick = () => void this.run(() => this.invoke("delete_qrz_key"));
    el("qrz-sync").onclick = () => void this.run(() => this.invoke("sync_qrz"));
    el("drawer").addEventListener("close", () => { el("qrz-key").value = ""; });
  }

  async run(action) {
    if (this.busy) return;
    this.busy = true;
    this.controls();
    el("qrz-error").hidden = true;
    try {
      const status = await action();
      this.show(status);
    } catch (error) {
      el("qrz-error").textContent = errors.has(error) ? error : "pending:qrz.unavailable";
      el("qrz-error").hidden = false;
      el("qrz-status").textContent = el("qrz-error").textContent;
    } finally {
      this.busy = false;
      this.controls();
    }
  }

  controls() {
    for (const id of ["qrz-key", "qrz-save", "qrz-delete", "qrz-sync"]) el(id).disabled = this.busy;
  }

  show(status) {
    el("qrz-status").textContent = status.hasKey ? "pending:qrz.key_saved" : "pending:qrz.no_key";
    el("qrz-last-sync").textContent = status.lastSync ?? "—";
  }

  open() { return this.run(() => this.invoke("qrz_status")); }
}
