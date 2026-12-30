import assert from "node:assert/strict";
import test from "node:test";
import { filterSpots, markerGroups, sgt, Spots } from "../ui/spots.js";
import { ListenControls } from "../ui/listen.js";

const first = {call:"9A60CBM", frequency_hz:14074000, band:"20m", mode:"FT8", needed:true};
const second = {...first, call:"LU1EEP", needed:false};
const third = {...first, call:"ZL3BWE", frequency_hz:10138000, band:"30m"};
const fourth = {...first, call:"W1AW", frequency_hz:14080000, mode:"FT4"};

test("Singapore spot times wrap at midnight", () => {
  assert.equal(sgt("15:59Z"), "23:59");
  assert.equal(sgt("16:01Z"), "00:01");
});

test("band, comment mode and credit filters compose before grouping coincident spots", () => {
  const all = [first, second, third, fourth];
  assert.deepEqual(filterSpots(all, "20m", "FT8", true), [first]);
  assert.deepEqual(filterSpots(all, "", "", true), [first, third, fourth]);
  const markers = markerGroups(all, {low:14073000, span:8000});
  assert.deepEqual([...markers], [[0.125, [first, second]], [0.875, [fourth]]]);
  assert.deepEqual([...markerGroups(all, {low:14079000, span:2000})], [[0.5, [fourth]]]);
});

test("spot tuning leaves audio power alone and never requests a capture retune", () => {
  const calls = [];
  const controls = {
    live:true, target:{plan:{mode:"USB",lowHz:300,highHz:2700}},
    radio:{centerHz:14078000,rateHz:24000,tuningCapability:"tunable"},
    change(...args) { calls.push(args); }
  };
  const tune = ListenControls.prototype.tuneSpot.bind(controls);
  assert.equal(tune(first.frequency_hz), null);
  assert.match(tune(14088000), /span/);
  assert.match(tune(third.frequency_hz), /span/);
  controls.live = false;
  assert.match(tune(fourth.frequency_hz), /receive/);
  assert.deepEqual(calls, [[{dialHz:14074000}, undefined, null]]);
});

test("the inspector joins spots to local decodes by station and current session", () => {
  let selection;
  Spots.prototype.inspect.call({
    selected:{...first, credit:"new_band", entity:"Croatia"},
    history:{scope:{sessionId:17},select(record) { selection = record; }}
  });
  assert.equal(selection.sessionId, 17);
  assert.equal(selection.dxInfo.call, "9A60CBM");
  assert.equal(selection.dialHz, 14074000);
  assert.equal(selection.award, "New band");
});

test("marker clicks cycle stations on one dial without starting a plot drag", t => {
  const buttons = [];
  const layer = {clientWidth:900, replaceChildren() { buttons.length = 0; }, append(node) { buttons.push(node); }};
  globalThis.document = {
    getElementById: () => layer,
    createElement: () => ({dataset:{}, style:{setProperty(){}}})
  };
  t.after(() => { delete globalThis.document; });
  const panel = Object.create(Spots.prototype);
  const view = {low:14073000,span:3000};
  panel.history = {scope:{shownView:()=>view}, mode:"spots", inspector:{hidden:false}};
  panel.listener = {tuneSpot:hz => { assert.equal(hz, 14074000); }};
  panel.inspect = () => {};
  layer.querySelector = () => ({rows:[]});
  panel.visible = [first, second, third].map(s => ({...s, frequency_khz:s.frequency_hz / 1000}));
  panel.markers();
  assert.equal(buttons.length, 1);
  assert.equal(buttons[0].textContent,"9A60CBM +1");
  assert.match(buttons[0].title,/LU1EEP/);
  let stopped = false;
  buttons[0].onpointerdown({stopPropagation(){ stopped = true; }});
  assert.equal(stopped, true);
  buttons[0].onclick();
  assert.equal(panel.selected.call,"9A60CBM");
  buttons[0].onclick();
  assert.equal(panel.selected.call,"LU1EEP");
  view.low = 14075000;
  panel.markers();
  assert.equal(buttons.length, 0);
});
