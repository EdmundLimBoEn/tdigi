import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { QrzSettings } from "../ui/qrz.js";

function keyField() {
  const html = readFileSync(new URL("../ui/index.html", import.meta.url), "utf8");
  const limit = Number(html.match(/<input id="qrz-key"[^>]*maxlength="(\d+)"/)[1]);
  const nodes = new Map();
  const element = id => {
    if (!nodes.has(id)) nodes.set(id, { addEventListener(name, listener) { this["on" + name] = listener; } });
    return nodes.get(id);
  };
  globalThis.document = { getElementById: element };
  const saved = [];
  new QrzSettings(async (cmd, args) => {
    assert.equal(cmd, "save_qrz_key");
    saved.push(args.key);
    return { hasKey: true, lastSync: null };
  });
  const input = element("qrz-key");
  return {
    input, saved,
    paste(text, start = input.value.length, end = start) {
      input.selectionStart = start;
      input.selectionEnd = end;
      let cancelled = false;
      input.onpaste?.({
        clipboardData: { getData: () => text },
        preventDefault() { cancelled = true; },
      });
      if (!cancelled) {
        // WebKitGTK turns pasted line breaks into spaces before Save.
        const before = input.value.slice(0, start);
        const after = input.value.slice(end);
        input.value = before + text.replace(/\r\n?|\n/g, " ").slice(0, limit - before.length - after.length) + after;
      }
      return cancelled;
    },
    async save() {
      element("qrz-save").onclick();
      await new Promise(resolve => setImmediate(resolve));
    },
    error() { return element("qrz-error").textContent; },
    limit,
  };
}

test("an invalid QRZ paste cannot turn into a different valid key", async t => {
  t.after(() => { delete globalThis.document; });
  const field = keyField();
  for (const text of ["NEW\nKEY", "NEW\rKEY", "NEW\r\nKEY", "N E W", "N\tEW", "N\0EW", "A".repeat(257), "X".repeat(255)]) {
    field.input.value = "old";
    assert.equal(field.paste(text), true);
    assert.equal(field.input.value, "");
    assert.equal(field.error(), "Invalid QRZ key. Check the key and try again.");
    await field.save();
    assert.deepEqual(field.saved, []);
  }
});

test("QRZ rejects overlong typed keys but allows replacing a selection at the limit", async t => {
  t.after(() => { delete globalThis.document; });
  const field = keyField();
  field.input.value = "Z".repeat(257).slice(0, field.limit);
  await field.save();
  assert.deepEqual(field.saved, []);
  assert.equal(field.input.value, "");
  field.input.value = "A".repeat(256);
  assert.equal(field.paste("valid-string", 10, 22), false);
  await field.save();
  assert.deepEqual(field.saved, ["A".repeat(10) + "valid-string" + "A".repeat(234)]);
  assert.equal(field.input.value, "");
});
