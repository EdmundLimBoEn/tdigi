import assert from "node:assert/strict";
import { test } from "node:test";
import { HighlightReducer } from "../ui/highlights.js";
import { clockStatus, mhzToHz } from "../ui/preferences.js";
import { awardQuery } from "../ui/modes.js";

const rules = Object.fromEntries(["own_call","cq","new_grid","new_dxcc"].map(name => [name,{enabled:true,fg:"#ffffff",bg:"#234567"}]));
const decode = (ordinal, message, sender, grid, prefix, sessionId = 1) => ({
  ordinal, message, sessionId, mode: ordinal % 2 ? "FT8" : "FT4",
  parsedMessage: {sender, grid}, dxInfo: prefix ? {call: sender, prefix} : undefined
});

test("award lookups use the decode's own band and award state", () => {
  const bands = [{meters:20,lowHz:14000000,highHz:14350000},{meters:40,lowHz:7000000,highHz:7300000}];
  const record = {...decode(1,"CQ 9V1AA OJ11","9V1AA","OJ11","9V"),sequence:7,dialHz:7047000,dfHz:1200};
  assert.equal(awardQuery(record,bands).band,"40m");
  assert.equal(awardQuery({...record,band:"20m"},bands).band,"20m");
  const reducer = new HighlightReducer();
  reducer.ingest([record],1);
  const base = {entityWorked:true,entityConfirmed:true,bandWorked:true,modeWorked:true,bandModeWorked:true,bandModeConfirmed:false};
  for (const [status, expected] of [
    [{...base,entityWorked:false},"award_entity"],
    [{...base,bandWorked:false},"award_band"],
    [{...base,modeWorked:false},"award_mode"],
    [base,"award_unconfirmed"],
    [{...base,entityConfirmed:false,bandModeWorked:false},"award_unconfirmed"]
  ]) {
    reducer.setAwards(new Map([[7,{status}]]));
    assert.equal(reducer.classify(record,"",rules).rule,expected);
  }
  reducer.setAwards(new Map([[7,{status:{...base,bandModeConfirmed:true}}]]));
  assert.equal(reducer.classify(record,"",rules).rule,"cq");
  reducer.setAwards(new Map([[7,{status:{...base,bandModeConfirmed:true},extras:{wazPossible:true,wasUnconfirmedPossible:true}}]]));
  assert.deepEqual(reducer.classify(record,"",rules), {rule:"award_extra",label:"Possible new zone · Possible unconfirmed state"});
  assert.equal(awardQuery({...record,band:undefined,dialHz:50100000},bands).band,"6m");
  assert.equal(awardQuery(record,bands).grid,"OJ11");
});

test("award queries preserve ADIF bands beyond whole metres", () => {
  const record = {...decode(1, "CQ JA1ABC PM95", "JA1ABC", "PM95"), dialHz:432174000, dfHz:1000};
  for (const band of ["70cm", "23CM", "1.25m", "1.25cm", "2.5mm", "1mm", "submm"]) {
    assert.equal(awardQuery({...record, band}, []).band, band);
  }
  assert.equal(awardQuery({...record, band:"70cm-extra"}, []).band, "");
  assert.equal(awardQuery(record, []).band, "");
});

test("New DXCC follows the controller prefix for KG4 calls and portable exact matches", () => {
  const reducer = new HighlightReducer();
  const records = [
    ["W1AW", "K"], ["KG4ABC", "K"], ["KG4ZZ", "KG4"],
    ["OR4TN", "CE9"], ["OR4TN/P", "CE9"]
  ].map(([sender, prefix], i) => decode(i + 1, `K1ABC ${sender} -10`, sender, null, prefix));
  reducer.ingest(records, 1);
  assert.deepEqual(records.map(record => reducer.flagsFor(record, "").new_dxcc), [true, false, true, true, false]);
});

test("only a parsed sender with a resolved prefix consumes DXCC novelty", () => {
  const reducer = new HighlightReducer();
  const records = [
    decode(1, "K1ABC W1AW FN31", "W1AW", "FN31"),
    {...decode(2, "K1ABC W1AW -10", "W1AW"), dxInfo: {call: "W1AW"}},
    {ordinal: 3, sessionId: 1, mode: "JS8Call", message: "W1AW: @ALLCALL CQ",
      js8: {sender: "W1AW", cq: true}, dxInfo: {call: "W1AW", prefix: "K"}},
    {...decode(4, "K1ABC W1AW -10", "W1AW", null, "K"), parsedMessage: {}},
    decode(5, "K1ABC W1AW FN31", "W1AW", "FN31", "K")
  ];
  reducer.ingest(records, 1);
  assert.deepEqual(records.map(record => reducer.classify(record, "", rules)?.rule),
    ["new_grid", undefined, "cq", undefined, "new_dxcc"]);
});

test("novelty is consumed once, across slices, independent of current display rules", () => {
  const reducer = new HighlightReducer();
  const records = [
    decode(1, "CQ K1ABC FN42", "K1ABC", "FN42", "K"),
    decode(2, "K1ABC K2ABC FN42ab", "K2ABC", "FN42ab", "K"),
    decode(3, "K1ABC G2XYZ IO91", "G2XYZ", "IO91", "G"),
    decode(4, "K1ABC K3XYZ FN31", "K3XYZ", "FN31", "K")
  ];
  reducer.ingest(records,1);
  assert.equal(reducer.classify(records[0],"K1ABC",rules).rule,"own_call");
  assert.equal(reducer.classify(records[0],"K1AB",rules).rule,"cq"); // never substring
  assert.equal(reducer.classify(records[1],"",rules),null);
  assert.equal(reducer.classify(records[2],"",rules).rule,"new_dxcc");
  assert.equal(reducer.classify(records[3],"",rules).rule,"new_grid");
  const noCq = {...rules,cq:{enabled:false}};
  reducer.ingest(records,1);
  assert.equal(reducer.classify(records[0],"",noCq).rule,"new_dxcc");
  const noDxcc = {...noCq,new_dxcc:{enabled:false}};
  assert.equal(reducer.classify(records[0],"",noDxcc).rule,"new_grid");
  reducer.ingest([decode(1,"K2ABC K3XYZ FN31","K3XYZ","FN31","K",2)],2);
  assert.equal(reducer.classify({ordinal:1,message:"K2ABC K3XYZ FN31"},"",rules).rule,"new_dxcc");
});

test("frequency entry converts decimal MHz exactly and rejects fractional Hz", () => {
  assert.equal(mhzToHz("7.047500"),7047500);
  assert.equal(mhzToHz("14.080001"),14080001);
  for (const value of ["NaN","1e6","14.0800001","-14","0","Infinity",""]) assert.throws(() => mhzToHz(value));
});

test("clock sync observation expires instead of presenting stale synchronization", () => {
  const stamp = "2026-12-04T12:00:00.125Z";
  const now = Date.parse(stamp);
  const observed = {clockObservedUtc:stamp, clockSync:"synchronized"};
  assert.equal(clockStatus(observed,now+4000),"synchronized");
  assert.equal(clockStatus({...observed,clockObservedUtc:"2026-12-04T12:00:00.125074177Z"},now+4000),"synchronized");
  assert.equal(clockStatus(observed,now+11000),"unavailable");
  assert.equal(clockStatus(observed,now-2000),"unavailable");
  assert.equal(clockStatus({...observed,clockSync:"unsynchronized"},now),"unsynchronized");
  assert.equal(clockStatus({clockSync:"synchronized"},now),"unavailable");
});

test("resolved calls retain own-call and CQ highlights and identify the award sender", () => {
  const reducer = new HighlightReducer();
  const row = decode(1, "<K0EDL> <G4ABC/P> 580256 KP40HU", "G4ABC/P", "KP40hu", "G");
  assert.equal(reducer.classify(row, "K0EDL", rules).rule, "own_call");
  assert.equal(awardQuery({...row, dialHz:144174000}, []).call, "G4ABC/P");
  const cq = decode(2, "CQ DX <PJ4/K1ABC> FK52", "PJ4/K1ABC", "FK52", "PJ4");
  assert.equal(reducer.classify(cq, "K0EDL", rules).rule, "cq");
});
