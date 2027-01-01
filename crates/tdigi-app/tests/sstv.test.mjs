import assert from "node:assert/strict";
import test from "node:test";
import { Sstv, paintScan, pictureInfo } from "../ui/sstv.js";

test("SSTV draws only new rows and preserves previous scan lines", () => {
  const draws = [];
  const ctx = {
    createImageData(w,h) { return { data: new Uint8ClampedArray(4*w*h) }; },
    putImageData(strip,x,y) { draws.push([x,y,...strip.data]); }
  };
  const canvas = {getContext: () => ctx};
  paintScan(canvas, {width:1, height:2, row:0, count:1, rgb:[7,8,9]});
  paintScan(canvas, {width:1, height:2, row:1, count:2, rgb:[10,11,12]});
  assert.deepEqual(draws, [[0,0,7,8,9,255],[0,1,10,11,12,255]]);
  assert.equal(canvas.height,2);
});

test("gallery names retain UTC, mode and dial for replayed pictures", () => {
  assert.deepEqual(pictureInfo("SSTV_2026-12-31T23-59-58.12Z_14230000_MartinM1_0001.png"),
    {utc:"2026-12-31T23:59:58.12Z",dial:"14230000",mode:"Martin M1"});
});

test("SSTV preview polls only while selected and opens the current session at row zero", async t => {
  const controls = new Map();
  globalThis.document = {
    body: {classList: {toggle() {}}},
    createElement: () => ({setAttribute() {}}),
    getElementById(id) {
      if (!controls.has(id)) controls.set(id, {append(){},replaceChildren(){},querySelectorAll(){return []},options:[{value:"14230000"}]});
      return controls.get(id);
    }
  };
  t.after(() => { delete globalThis.document; });
  const calls = [];
  const history = {};
  const pane = new Sstv(history, async (...args) => {
    calls.push(args);
    if (args[0] === "sstv_gallery") return [];
    return null;
  }, (...args) => calls.push(args));
  const plan = { live:true,slices:[{mode:"SSTV",dialHz:14230000,name:"rx",decoder:"sstv:robot36"}] };
  pane.update({sessionId:1,phase:"idle",requested:plan,configRevision:2});
  assert.equal(controls.get("sstv-format").value,"sstv:robot36");
  assert.equal(calls.length,0);
  pane.activate(true);
  pane.activate(false);
  assert.deepEqual(calls,[["sstv_gallery"],["sstv_preview",{id:0,row:0}]]);
  pane.update({sessionId:2,phase:"running",requested:plan,sessionRequested:plan,configRevision:2});
  assert.equal(controls.get("sstv-apply").disabled,true);
  pane.update({sessionId:2,phase:"finished",requested:{slices:[]},sessionRequested:plan,configRevision:3});
  assert.equal(controls.get("sstv-apply").textContent,"Add slice");
});
