import assert from "node:assert/strict";
import { cells } from "../ui/feed.js";

const record = {
  slotUtc: "2026-12-04T16:00:15Z", mode: "FT8", dialHz: 14074000,
  dfHz: 1200, snrDb: -12, dtS: -0.2, message: "CQ K1ABC FN42"
};
assert.deepEqual(cells(record), [
  "04/12/2026, 16:00:15", "05/12/2026, 00:00:15", "FT8",
  "14.075200", "1200", "-12", "-0.20", "CQ K1ABC FN42"
]);
