const el = id => document.getElementById(id);
const uncertainSync = new Set([
  "Keychain unavailable. Unlock it and try again.",
  "QRZ cache unavailable. Check storage permissions.",
]);
const errors = new Set([
  ...uncertainSync,
  "QRZ connection failed. Check your network.", "QRZ denied access. Check your API key.", "QRZ service error. Try again later.",
  "Unexpected QRZ response. Try again later.", "Invalid QRZ key. Check the key and try again.",
  "Sync in progress. Try again shortly.", "QRZ request limit reached. Try again later.", "No key saved. Enter a QRZ API key.",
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
      // A key change can clear the cached contacts before a later write fails.
      if (uncertainSync.has(error)) el("qrz-last-sync").textContent = "—";
      el("qrz-error").textContent = errors.has(error) ? error : "QRZ unavailable. Try again later.";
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
    el("qrz-status").textContent = status.hasKey ? "Key saved" : "No key saved. Enter a QRZ API key.";
    el("qrz-last-sync").textContent = status.lastSync ?? "—";
  }

  open() { return this.run(() => this.invoke("qrz_status")); }
}
