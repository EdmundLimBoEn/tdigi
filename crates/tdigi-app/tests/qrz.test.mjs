import assert from "node:assert/strict";
import test from "node:test";
import { QrzSettings } from "../ui/qrz.js";

test("key input is cleared before a failed save and server errors are not shown", async () => {
  const elements = new Map();
  const element = id => {
    if (!elements.has(id)) elements.set(id, { value: "", hidden: false, addEventListener() {} });
    return elements.get(id);
  };
  globalThis.document = { getElementById: element };
  try {
    let reject;
    const settings = new QrzSettings(() => new Promise((_, fail) => { reject = fail; }));
    element("qrz-key").value = "fixture-secret";
    element("qrz-save").onclick();
    assert.equal(element("qrz-key").value, "");
    assert.equal(element("qrz-sync").disabled, true);
    reject("private test value from remote");
    await new Promise(resolve => setImmediate(resolve));
    assert.match(element("qrz-error").textContent, /QRZ/);
    assert.doesNotMatch(element("qrz-error").textContent, /private test value|fixture-secret/);
    assert.equal(element("qrz-sync").disabled, false);
    assert.equal(settings.busy, false);

    const changed = "QRZ key changed during sync. Check the key and sync again.";
    await settings.run(() => Promise.reject(changed));
    assert.equal(element("qrz-error").textContent, changed);
    await settings.run(() => Promise.reject(changed + " fixture-secret"));
    assert.doesNotMatch(element("qrz-error").textContent, /fixture-secret/);
    const conflict = "Duplicate contacts disagree on location. Check the logbook.";
    await settings.run(() => Promise.reject(conflict));
    assert.equal(element("qrz-status").textContent, conflict);
    await settings.run(() => Promise.reject(conflict + " fixture-secret"));
    assert.equal(element("qrz-status").textContent, "QRZ unavailable. Try again later.");
  } finally {
    delete globalThis.document;
  }
});
