import test from "node:test";
import assert from "node:assert/strict";
import {install, optionsFor} from "../ui/grind.js";

function fixture() {
  const elements = new Map();
  const get = id => {
    if (!elements.has(id)) elements.set(id, {});
    return elements.get(id);
  };
  const values = {maxQsos:5, seconds:900, repeats:3, slots:6, cooldownMinutes:10};
  const fields = get("grind-form").elements = {
    experimental:{checked:false}, source:{value:"sim"}, modes:{value:"both"}, activity:{value:"hunt"}, cq:{value:"off"},
    ...Object.fromEntries(Object.entries(values).map(([name,n])=>[name,{valueAsNumber:n}]))
  };
  get("grind").showModal = () => {};
  return {get, fields};
}

const idle = {running:false, stats:{qsos:2,perHour:60,attempts:3,successPercent:66.67}, feed:["Gave up: not copying us"]};

test("Grind opens idle, keeps simulator settings separate and leaves idle CQ off",async () => {
  const {get, fields} = fixture();
  const calls=[];
  install(async (command,args) => {
    calls.push([command,args]);
    if(command==="grind_status") return idle;
  },get);
  get("grind-open").onclick();
  await new Promise(resolve=>setImmediate(resolve));
  assert.deepEqual(calls.map(c=>c[0]),["grind_initial","grind_status"]);
  await get("grind-form").onsubmit({preventDefault(){}});
  assert.equal(calls.length,2);
  assert.equal(get("grind-start").disabled,true);
  fields.experimental.checked = true;
  fields.experimental.onchange();
  assert.equal(get("grind-start").disabled,false);
  fields.source.value = "live";
  fields.source.onchange();
  assert.equal(fields.experimental.checked,false);
  fields.source.value = "sim";
  fields.source.onchange();
  fields.experimental.checked = true;
  fields.experimental.onchange();
  await get("grind-form").onsubmit({preventDefault(){}});
  assert.equal(fields.experimental.checked,false);
  assert.deepEqual(calls[2],["grind_start",{experimental:true,simulate:true,receiver:0,revision:0,options:{
    ft8:true,ft4:true,autoReply:false,idleCq:false,cqOdd:null,maxQsos:5,seconds:900,repeats:3,slots:6,cooldownMinutes:10
  }}]);
  assert.match(get("grind-totals").textContent,/2 QSOs · 60.0\/h · 3 attempts · 67%/);
  assert.equal(get("grind-feed").textContent,"Gave up: not copying us");
  fields.cq.value="odd";
  fields.activity.value="reply";
  fields.modes.value="FT4";
  assert.deepEqual(optionsFor(fields),{ft8:false,ft4:true,autoReply:true,idleCq:true,cqOdd:true,maxQsos:5,
    seconds:900,repeats:3,slots:6,cooldownMinutes:10});
});

test("STOP while a live receiver snapshot is pending never starts or arms",async () => {
  const {get, fields}=fixture();
  const calls=[];
  let ready;
  install(async command=>{
    calls.push(command);
    if(command==="get_state") return new Promise(resolve=>{ready=resolve;});
    if(command==="grind_status") return idle;
  },get);
  fields.source.value="live";
  fields.experimental.checked = true;
  fields.experimental.onchange();
  const start=get("grind-form").onsubmit({preventDefault(){}});
  assert.equal(get("grind-stop").disabled,false);
  await get("grind-stop").onclick();
  ready({sessionId:4,configRevision:3});
  await start;
  assert.deepEqual(calls,["grind_initial","get_state","grind_stop","grind_status"]);
});
