import assert from "node:assert/strict";
import { test } from "node:test";
import { ChannelsView } from "../ui/channels.js";

function node() {
  return {
    children: [], value: "", hidden: false, textContent: "", classList: new Set(),
    append(...items) { this.children.push(...items.flatMap(item => item.fragment ? item.children : [item])); },
    replaceChildren(...items) { this.children = []; this.append(...items); },
    setAttribute() {}, addEventListener() {},
  };
}

test("merged feed filters channels, groups CW by receiver, and queries each decode's band", async () => {
  const names = ["channels-toggle", "channel-panel", "channel-feed", "panels", "channel-form", "channel-name", "channel-filter", "filter", "channel-limit", "channel-warning", "channel-error", "channel-add", "channel-source", "channel-list", "channel-records"];
  const nodes = Object.fromEntries(names.map(name => [name, node()]));
  nodes.filter.value = "all";
  nodes["channel-filter"].value = "all";
  nodes["channel-limit"].value = "4";
  globalThis.document = {
    getElementById: name => nodes[name],
    createElement: () => node(),
    createDocumentFragment: () => ({...node(), fragment: true}),
  };
  globalThis.Option = function(text, value) { return {...node(), textContent: text, value}; };
  globalThis.localStorage = { getItem: () => null, setItem() {} };
  const bands = [{meters:40,lowHz:7000000,highHz:7300000},{meters:20,lowHz:14000000,highHz:14350000}];
  const queries = [];
  const invoke = async (name, args) => {
    if (name === "lookup_awards") {
      queries.push(args.queries);
      return args.queries.map(query => ({status:{entityWorked:true,entityConfirmed:true,bandWorked:query.band === "20m",modeWorked:true,bandModeWorked:true,bandModeConfirmed:true}}));
    }
  };
  const view = new ChannelsView(invoke, () => ({phase:"idle"}), () => bands);
  const cw = (sequence, channelId, text) => ({sequence,channelId,radioId:"r",receiverId:channelId,slotUtc:`2026-12-04T12:00:0${sequence}Z`,slice:"cw",mode:"CW",dialHz:channelId === "a" ? 7059300 : 14059300,dfHz:700,wpm:20,message:text});
  const digital = (sequence, channelId, dialHz) => ({sequence,channelId,radioId:"r",receiverId:channelId,slotUtc:"2026-12-04T12:00:09Z",slice:"ft8",mode:"FT8",dialHz,dfHz:1200,snrDb:-8,dtS:0.1,message:"CQ 9V1AA OJ11",parsedMessage:{sender:"9V1AA"}});
  view.update({revision:1,channels:[],records:[cw(1,"a","C"),cw(2,"b","C"),cw(3,"a","Q"),cw(4,"b","Q"),digital(5,"a",7074000),digital(6,"b",14074000)]});
  await view.refreshAwards();
  assert.deepEqual(queries.at(-1).map(query => query.band), ["40m", "20m"]);
  let rows = nodes["channel-records"].children;
  assert.equal(rows.length, 4);
  assert(rows.find(row => row.children[1].textContent === "a · 40 m" && row.children[6].textContent === "CQ"));
  assert(rows.find(row => row.children[1].textContent === "b · 20 m" && row.children[6].textContent === "CQ"));
  assert(rows.find(row => row.children[1].textContent === "a · 40 m" && row.classList.has("award_band")));
  assert(!rows.find(row => row.children[1].textContent === "b · 20 m" && row.classList.has("award_band")));
  nodes["channel-filter"].value = "a";
  nodes["channel-filter"].onchange();
  rows = nodes["channel-records"].children;
  assert.equal(rows.length, 2);
  assert(rows.every(row => row.children[1].textContent === "a · 40 m"));
  const channels = [{id:"a",radioId:"r",receiverId:"left",dialHz:7059300,modes:["CW"],phase:"running"}];
  view.update({...view.snapshot, revision:2, channels});
  const entry = nodes["channel-list"].children[0];
  assert.equal(entry.children[3].disabled, true);
  assert.equal(entry.children[4].disabled, false);
  view.update({...view.snapshot, revision:3});
  assert.equal(nodes["channel-list"].children[0], entry, "decode updates must not replace focused channel controls");
  assert.equal(nodes["channel-filter"].value, "a");
  view.update({...view.snapshot, revision:4, channels:[{...channels[0],phase:"failed",error:"pending:channel.worker_failed"}]});
  const failed = nodes["channel-list"].children[0];
  assert.equal(failed.children[3].disabled, false);
  assert.equal(failed.children[4].disabled, true);
  assert.equal(failed.children[6].textContent, "pending:channel.worker_failed");
});
