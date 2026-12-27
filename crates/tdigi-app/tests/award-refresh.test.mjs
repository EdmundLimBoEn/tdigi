import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { runInNewContext } from "node:vm";
import { HighlightReducer, createAwardRefresh } from "../ui/highlights.js";
import * as modes from "../ui/modes.js";

const ipc = readFileSync(new URL("../ui/ipc.js", import.meta.url), "utf8");

function receiver() {
  const highlights = new HighlightReducer();
  const requests = [];
  const renders = [];
  const context = {
    ...modes, createAwardRefresh, records: [], recordWatermark: 0, perfEndpoint: null, state: {sessionId: 1},
    bands: [{meters: 20, lowHz: 14000000, highHz: 14350000}],
    observe() {},
    feed: {
      render(records, state) { highlights.ingest(records, state.sessionId); },
      setAwards(matches) { highlights.setAwards(matches); renders.push(matches); },
    },
    invoke(name, {queries}) {
      assert.equal(name, "lookup_awards");
      return new Promise((resolve, reject) => requests.push({queries, resolve, reject}));
    }
  };
  // Exercise the desktop's actual delta and refresh handlers without starting Tauri.
  const handlers = runInNewContext([
    ipc.slice(ipc.indexOf("const awardRefresh"), ipc.indexOf('el("adif-import").onclick')),
    ipc.slice(ipc.indexOf("function decodeDelta"), ipc.indexOf("async function recoverHistory")),
    "({decodeDelta, ...awardRefresh})"
  ].join("\n"), context);
  let ordinal = 0;
  function send(mode, sender) {
    const sequence = ++ordinal * 2;
    const record = {
      mode, sequence, ordinal, sessionId: 1, dialHz: 14074000, dfHz: 1500,
      message: sender ? "CQ " + sender : "E",
      parsedMessage: sender ? {sender} : null
    };
    handlers.decodeDelta([record]);
    return record;
  }
  return {send, ...handlers, requests, renders, highlights};
}

test("text does not interrupt a pending award result or trigger another logbook scan", async () => {
  const {send, requests, renders, highlights, refresh} = receiver();
  const signal = send("FT8", "JA1ABC");
  await Promise.resolve();
  for (let i = 0; i < 100; i++) send(i % 2 ? "CW" : "RTTY");
  requests[0].resolve([{status: {entityWorked: false}}]);
  await new Promise(setImmediate);
  assert.equal(highlights.classify(signal, "", null).rule, "award_entity");
  assert.equal(requests.length, 1);
  assert.equal(renders.length, 1);

  // A logbook update can change the same row without a new signal.
  const imported = refresh();
  await Promise.resolve();
  requests[1].resolve([{status: {entityWorked: true, bandWorked: false}}]);
  await imported;
  assert.equal(highlights.classify(signal, "", null).rule, "award_band");
});

test("a superseded failure preserves existing highlights and still runs the newest lookup", async () => {
  const {send, requests, renders, highlights, refresh} = receiver();
  const first = send("FT8", "JA1ABC");
  await Promise.resolve();
  requests[0].resolve([{status: {entityWorked: false}}]);
  await new Promise(setImmediate);
  const stale = refresh();
  await Promise.resolve();
  const second = send("FT4", "K1ABC");
  const latest = refresh();
  requests[1].reject(new Error("late failure"));
  await stale;
  assert.equal(renders.length, 1);
  assert.equal(highlights.classify(first, "", null).rule, "award_entity");
  requests[2].resolve([
    {status: {entityWorked: true, bandWorked: false}},
    {status: {entityWorked: false}},
  ]);
  await latest;
  assert.equal(renders.length, 2);
  assert.equal(highlights.classify(first, "", null).rule, "award_band");
  assert.equal(highlights.classify(second, "", null).rule, "award_entity");
});

test("a logbook change supersedes the active result and shares the queued refresh", async () => {
  const {send, requests, renders, refresh, onDecode} = receiver();
  send("FT8", "JA1ABC");
  await Promise.resolve();
  const queued = onDecode();
  assert.equal(refresh(), queued);
  for (let i = 1; i < 100; i++) send("FT4", "K" + i + "A");
  assert.equal(onDecode(), queued);
  assert.equal(requests.length, 1);
  requests[0].resolve([{status: {entityWorked: false}}]);
  await new Promise(setImmediate);
  assert.equal(renders.length, 0);
  assert.equal(requests.length, 2);
  assert.equal(requests[1].queries.length, 100);
  assert.equal(requests[1].queries.at(-1).call, "K99A");
  requests[1].resolve(requests[1].queries.map(() => ({status: {entityWorked: true}})));
  await queued;
  assert.equal(renders.length, 1);
  assert.equal(renders[0].size, 100);
});

test("continuous decodes publish completed batches with at most one follow-up", async () => {
  const {send, requests, renders, onDecode} = receiver();
  send("FT8", "JA1ABC");
  let current = onDecode();
  await Promise.resolve();
  for (let i = 0; i < 10; i++) {
    send("FT4", "K" + i + "A");
    const next = onDecode();
    assert.equal(onDecode(), next);
    assert.equal(requests.length, i + 1);
    requests[i].resolve(requests[i].queries.map(() => ({status: {entityWorked: true}})));
    await current;
    assert.equal(renders.length, i + 1);
    assert.equal(renders[i].size, i + 1);
    current = next;
  }
  requests[10].resolve(requests[10].queries.map(() => ({status: {entityWorked: true}})));
  await current;
  assert.equal(renders.length, 11);
  assert.equal(renders.at(-1).size, 11);
  assert.equal(requests.length, 11);
});

test("a refresh requested while publishing a batch gets its own completed result", async () => {
  const rows = [{sequence: 8, call: "W1AW"}];
  const rendered = [];
  let latest, count = 0;
  const awards = createAwardRefresh(() => rows, async () => [++count], matches => {
    rendered.push(matches.get(8));
    if (count === 1) latest = awards.refresh();
  });
  const first = awards.onDecode();
  await first;
  assert.notEqual(latest, first);
  await latest;
  assert.deepEqual(rendered, [1, 2]);
});

test("a reset cancels old work and can reuse the pending slot for fresh records", async () => {
  const {send, requests, renders, reset, onDecode} = receiver();
  send("FT8", "JA1ABC");
  await Promise.resolve();
  const queued = onDecode();
  reset();
  requests[0].resolve([{status: {entityWorked: true}}]);
  await queued;
  assert.equal(requests.length, 1);
  assert.equal(renders.length, 0);
  const replaced = onDecode();
  reset();
  assert.equal(onDecode(), replaced);
  await Promise.resolve();
  requests[1].resolve([{status: {entityWorked: false}}]);
  await replaced;
  assert.equal(renders.length, 1);
});

test("empty history and evicted senders require no award redraw", async () => {
  const {send, requests, renders, refresh} = receiver();
  const empty = refresh();
  assert.equal(requests.length, 0);
  await empty;
  for (let i = 0; i < 25; i++) send("CW");
  assert.equal(requests.length, 0);
  send("FT4", "K1ABC");
  await Promise.resolve();
  for (let i = 0; i < 500; i++) send("PSK31");
  requests[0].resolve([{status: {entityWorked: false}}]);
  await new Promise(setImmediate);
  assert.equal(requests.length, 1);
  assert.equal(renders.length, 0);
});
