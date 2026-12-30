const el = id => document.getElementById(id);
const invalidKey = "Invalid QRZ key. Check the key and try again.";
export const LOCATION_CONFLICT = "Duplicate contacts disagree on location. Check the logbook.";
const uncertainSync = new Set([
  "Keychain unavailable. Unlock it and try again.",
  "QRZ cache unavailable. Check storage permissions.",
]);
const errors = new Set([
  LOCATION_CONFLICT,
  ...uncertainSync,
  "QRZ connection failed. Check your network.", "QRZ denied access. Check your API key.", "QRZ service error. Try again later.",
  "Unexpected QRZ response. Try again later.", invalidKey,
  "Sync in progress. Try again shortly.", "QRZ request limit reached. Try again later.", "No key saved. Enter a QRZ API key.",
  "QRZ key changed during sync. Check the key and sync again.",
]);

const validKey = key => key.length >= 1 && key.length <= 256 && !/[^\x21-\x7e]/.test(key);

export class QrzSettings {
  constructor(invoke) {
    this.invoke = invoke;
    this.busy = false;
    const input = el("qrz-key");
    input.addEventListener("paste", event => {
      // Check the original text before the password field strips newlines or truncates it.
      const text = event.clipboardData?.getData("text/plain");
      const retained = input.value.length - (input.selectionEnd - input.selectionStart);
      if (text && retained + text.length <= 256 && validKey(text)) return;
      event.preventDefault();
      input.value = "";
      this.showError(invalidKey);
    });
    el("qrz-test").onclick = () => {
      const key = input.value || null;
      if (key && !validKey(key)) return this.showError(invalidKey);
      void this.run(() => this.invoke("test_qrz_key", { key }));
    };
    el("qrz-save").onclick = () => {
      const key = input.value;
      input.value = "";
      if (!validKey(key)) return this.showError(invalidKey);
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
      if (typeof status === "string") el("qrz-status").textContent = status;
      else this.show(status);
    } catch (error) {
      // A key change can clear the cached contacts before a later write fails.
      if (uncertainSync.has(error)) el("qrz-last-sync").textContent = "—";
      this.showError(error);
    } finally {
      this.busy = false;
      this.controls();
    }
  }

  showError(error) {
    el("qrz-error").textContent = errors.has(error) ? error : "QRZ unavailable. Try again later.";
    el("qrz-error").hidden = false;
    el("qrz-status").textContent = el("qrz-error").textContent;
  }

  controls() {
    for (const id of ["qrz-key", "qrz-test", "qrz-save", "qrz-delete", "qrz-sync"]) el(id).disabled = this.busy;
  }

  show(status) {
    el("qrz-status").textContent = status.fileKey ? "Key saved in private config file" : status.hasKey ? "Key saved" : "No key saved. Enter a QRZ API key.";
    el("qrz-last-sync").textContent = status.lastSync ?? "—";
  }

  open() { return this.run(() => this.invoke("qrz_status")); }
}
