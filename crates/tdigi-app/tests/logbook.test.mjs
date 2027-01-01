import assert from "node:assert/strict";
import test from "node:test";
import { changes, summary } from "../ui/logbook.js";
import { History } from "../ui/history.js";

test("edits distinguish clearing a value from leaving an imported field alone", () => {
  const fields = {CALL:"K1ABC", COMMENT:"73", QSL_RCVD:"V", APP_OTHER_ID:"14"};
  const values = {...fields, COMMENT:"", QSL_SENT:"Q"};
  const elements = new Proxy({}, {get:(_,key) => ({value: values[key] ?? ""})});
  assert.deepEqual(changes({elements},fields),{COMMENT:"",QSL_SENT:"Q"});
  assert.equal(summary({added:2,duplicates:1,skipped:1},true),"2 new (check only) · 1 duplicate · 1 SWL");
});

test("manual entry sends the selected station, operator, UTC times and QSL status with no upload override", async t => {
  globalThis.document = {getElementById: () => ({})};
  t.after(() => {delete globalThis.document;});
  const elements = Object.fromEntries(Object.entries({
    call:" W1AW ",mode:"JS8",start:"2024-02-29T23:59",end:"2024-03-01T00:01",
    hz:"7078100",grid:"FN31",sent:"-12",received:"+04",station:"K1XYZ",mygrid:"FN42",
    operator:"K2ABC",comment:"CQ <eor>",qslSent:"Q",qslReceived:"N"
  }).map(([key,value]) => [key,{value}]));
  const calls = [];
  const history = Object.assign(Object.create(History.prototype), {
    invoke:async (cmd,args) => calls.push([cmd,args]),
    target:null,contact:{close(){}},refreshUploads(){},
  });
  await history.log({target:{elements},submitter:{value:""},preventDefault(){}});
  assert.deepEqual(calls,[["wsjtx_log_qso",{manual:false,qso:{
    dxCall:"W1AW",mode:"JS8",dxGrid:"FN31",txFrequencyHz:7078100,
    timeOn:"2024-02-29T23:59:00.000Z",timeOff:"2024-03-01T00:01:00.000Z",
    reportSent:"-12",reportReceived:"+04",myCall:"K1XYZ",myGrid:"FN42",
    operatorCall:"K2ABC",comments:"CQ <eor>",qslSent:"Q",qslReceived:"N"
  }}]]);
});
