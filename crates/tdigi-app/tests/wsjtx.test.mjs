import assert from "node:assert/strict";
import test from "node:test";
import { WSJTX_DEFAULTS, wsjtxCandidate, wsjtxErrorControl } from "../ui/preferences.js";

const form = overrides => ({ enabled: true, host: " 239.255.0.1 ", port: "2238", clientId: " Shack ", ttl: "4", ...overrides });

test("WSJT-X UDP form produces the saved settings shape", () => {
  assert.deepEqual(wsjtxCandidate(form({})), [
    { enabled: true, host: "239.255.0.1", port: 2238, client_id: "Shack", multicast_ttl: 4 }, null,
  ]);
  const [defaults] = wsjtxCandidate({ enabled: false, host: WSJTX_DEFAULTS.host, port: String(WSJTX_DEFAULTS.port),
    clientId: WSJTX_DEFAULTS.client_id, ttl: String(WSJTX_DEFAULTS.multicast_ttl) });
  assert.deepEqual(defaults, WSJTX_DEFAULTS);
});

test("WSJT-X UDP form rejects values the backend would refuse", () => {
  for (const [overrides, control] of [
    [{ host: "  " }, "wsjtx-host"],
    [{ port: "0" }, "wsjtx-port"],
    [{ port: "65536" }, "wsjtx-port"],
    [{ port: "22.5" }, "wsjtx-port"],
    [{ port: "" }, "wsjtx-port"],
    [{ clientId: "" }, "wsjtx-client-id"],
    [{ clientId: "x".repeat(33) }, "wsjtx-client-id"],
    [{ ttl: "0" }, "wsjtx-ttl"],
    [{ ttl: "256" }, "wsjtx-ttl"],
  ]) {
    const [settings, error] = wsjtxCandidate(form(overrides));
    assert.equal(settings, null, JSON.stringify(overrides));
    assert.equal(error[0], control, JSON.stringify(overrides));
  }
});

test("WSJT-X client IDs count Unicode characters after trimming", () => {
  for (const id of ["📻".repeat(32), "é".repeat(32), "e\u0301".repeat(16), "sh\uFEFFack", "rx\uFEFF"]) {
    const [settings, error] = wsjtxCandidate(form({ clientId: " \uFEFF\u0085\uFEFF " + id + "\u2003" }));
    assert.equal(error, null, id);
    assert.equal(settings.client_id, id);
  }
  for (const clientId of ["📻".repeat(33), "e\u0301".repeat(16) + "A", "\u0085", "\uFEFF", " \uFEFF\u2003", "a\u0085b", "a\0b", "\ud800", "\udc00"]) {
    const [settings, error] = wsjtxCandidate(form({ clientId }));
    assert.equal(settings, null, JSON.stringify(clientId));
    assert.equal(error[0], "wsjtx-client-id");
  }
});

test("backend WSJT-X UDP errors focus the matching control", () => {
  assert.equal(wsjtxErrorControl("WSJT-X UDP host: enter a numeric IP address"), "wsjtx-host");
  assert.equal(wsjtxErrorControl("WSJT-X UDP host: use a unicast address or an IPv4 multicast group"), "wsjtx-host");
  assert.equal(wsjtxErrorControl("WSJT-X UDP port: expected 1 to 65535"), "wsjtx-port");
  assert.equal(wsjtxErrorControl("WSJT-X UDP client ID: expected 1 to 32 characters"), "wsjtx-client-id");
  assert.equal(wsjtxErrorControl("WSJT-X UDP multicast TTL: expected 1 to 255"), "wsjtx-ttl");
});
