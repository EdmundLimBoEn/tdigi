import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { runInNewContext } from "node:vm";
import { HighlightReducer } from "../ui/highlights.js";
import * as modes from "../ui/modes.js";

const ipc = readFileSync(new URL("../ui/ipc.js", import.meta.url), "utf8");

function receiver() {
  const highlights = new HighlightReducer();
  const requests = [];
  const renders = [];
  const context = {
    ...modes, records: [], recordWatermark: 0, perfEndpoint: null, state: {sessionId: 1},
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
    ipc.slice(ipc.indexOf("let awardRequest"), ipc.indexOf('el("adif-import").onclick')),
    ipc.slice(ipc.indexOf("function decodeDelta"), ipc.indexOf("async function recoverHistory")),
    "({decodeDelta, refreshAwards})"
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
  return {send, refresh: handlers.refreshAwards, requests, renders, highlights};
}

test("text does not interrupt a pending award result or trigger another logbook scan", async () => {
  const {send, requests, renders, highlights, refresh} = receiver();
  const signal = send("FT8", "JA1ABC");
  for (let i = 0; i < 100; i++) send(i % 2 ? "CW" : "RTTY");
  requests[0].resolve([{status: {entityWorked: false}}]);
  await new Promise(setImmediate);
  assert.equal(highlights.classify(signal, "", null).rule, "award_entity");
  assert.equal(requests.length, 1);
  assert.equal(renders.length, 1);

  // A logbook update can change the same row without a new signal.
  const imported = refresh();
  requests[1].resolve([{status: {entityWorked: true, bandWorked: false}}]);
  await imported;
  assert.equal(highlights.classify(signal, "", null).rule, "award_band");
});

test("a late lookup failure cannot erase newer awards", async () => {
  const {send, requests, renders, highlights} = receiver();
  const first = send("FT8", "JA1ABC");
  const second = send("FT4", "K1ABC");
  requests[1].resolve([
    {status: {entityWorked: false}},
    {status: {entityWorked: true, bandWorked: false}},
  ]);
  await new Promise(setImmediate);
  requests[0].reject(new Error("late failure"));
  await new Promise(setImmediate);
  assert.equal(renders.length, 1);
  assert.equal(highlights.classify(first, "", null).rule, "award_entity");
  assert.equal(highlights.classify(second, "", null).rule, "award_band");
});

test("empty history and evicted senders require no award redraw", async () => {
  const {send, requests, renders, refresh} = receiver();
  const empty = refresh();
  assert.equal(requests.length, 0);
  await empty;
  for (let i = 0; i < 25; i++) send("CW");
  assert.equal(requests.length, 0);
  send("FT4", "K1ABC");
  for (let i = 0; i < 500; i++) send("PSK31");
  requests[0].resolve([{status: {entityWorked: false}}]);
  await new Promise(setImmediate);
  assert.equal(requests.length, 1);
  assert.equal(renders.length, 0);
});
