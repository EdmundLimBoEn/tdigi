import assert from "node:assert/strict";
import { readFileSync, readdirSync } from "node:fs";
import { runInNewContext } from "node:vm";
import { waterfallStep } from "../ui/spectrum.js";
import { Feed } from "../ui/feed.js";
import { bandFor, canSelectBand, configuredSlices, displayPlan } from "../ui/modes.js";

const read = path => readFileSync(new URL(path, import.meta.url), "utf8");
const paletteTokens = source => Object.fromEntries(
  [...source.match(/:root\s*\{([^}]+)\}/)[1].matchAll(/--([\w-]+):\s*(#[\da-f]{6})\s*;/gi)].map(([, name, value]) => [name, value])
);
const mockup = read("../../../docs/mockups/tdigi-1-contest.html");
const monitor = read("../ui/monitor.css");
assert.deepEqual(paletteTokens(monitor), paletteTokens(mockup));
// Canonicalize equivalent spellings, including alpha and shorthand hex.
// Reject colour forms that this palette checker cannot canonicalize.
const namedColors = new Set(`aliceblue antiquewhite aqua aquamarine azure beige bisque black blanchedalmond blue blueviolet brown burlywood cadetblue chartreuse chocolate coral cornflowerblue cornsilk crimson cyan darkblue darkcyan darkgoldenrod darkgray darkgreen darkgrey darkkhaki darkmagenta darkolivegreen darkorange darkorchid darkred darksalmon darkseagreen darkslateblue darkslategray darkslategrey darkturquoise darkviolet deeppink deepskyblue dimgray dimgrey dodgerblue firebrick floralwhite forestgreen fuchsia gainsboro ghostwhite gold goldenrod gray green greenyellow grey honeydew hotpink indianred indigo ivory khaki lavender lavenderblush lawngreen lemonchiffon lightblue lightcoral lightcyan lightgoldenrodyellow lightgray lightgreen lightgrey lightpink lightsalmon lightseagreen lightskyblue lightslategray lightslategrey lightsteelblue lightyellow lime limegreen linen magenta maroon mediumaquamarine mediumblue mediumorchid mediumpurple mediumseagreen mediumslateblue mediumspringgreen mediumturquoise mediumvioletred midnightblue mintcream mistyrose moccasin navajowhite navy oldlace olive olivedrab orange orangered orchid palegoldenrod palegreen paleturquoise palevioletred papayawhip peachpuff peru pink plum powderblue purple rebeccapurple red rosybrown royalblue saddlebrown salmon sandybrown seagreen seashell sienna silver skyblue slateblue slategray slategrey snow springgreen steelblue tan teal thistle tomato turquoise violet wheat white whitesmoke yellow yellowgreen accentcolor accentcolortext activetext buttonborder buttonface buttontext canvas canvastext field fieldtext graytext highlight highlighttext linktext mark marktext selecteditem selecteditemtext visitedtext activeborder activecaption appworkspace background buttonhighlight buttonshadow captiontext inactiveborder inactivecaption inactivecaptiontext infobackground infotext menu menutext scrollbar threeddarkshadow threedface threedhighlight threedlightshadow threedshadow window windowframe windowtext`.split(" "));
const unsupportedColorFunction = /(?<![\w-])(?:hsla?|hwb|lab|lch|oklab|oklch|color|color-mix|light-dark|device-cmyk|contrast-color)\s*\(/i;
const checkColorSyntax = source => {
  assert(!unsupportedColorFunction.test(source), `Unsupported CSS colour function: ${source}`);
  for (const [word] of source.matchAll(/(?<![\w-#])[a-z][\w-]*/gi))
    assert(!namedColors.has(word.toLowerCase()), `Unsupported named CSS colour: ${word}`);
};
const colorPattern = /#[\da-f]{8}\b|#[\da-f]{6}\b|#[\da-f]{4}\b|#[\da-f]{3}\b|rgba?\([^)]*\)|\btransparent\b/gi;
const colors = source => {
  // Tune overlays use these two existing translucent warning-token mixes.
  source = source.replace(/color-mix\(in srgb,var\(--warn\) (?:14|50)%,transparent\)/g, "transparent");
  checkColorSyntax(source);
  return [...source.matchAll(colorPattern)].map(([literal]) => {
    if (literal.toLowerCase() === "transparent") return "0,0,0,0";
    if (literal.startsWith("#")) {
      let hex = literal.slice(1);
      if (hex.length <= 4) hex = [...hex].map(c => c + c).join("");
      const rgba = hex.match(/../g).map(c => parseInt(c, 16));
      return [...rgba.slice(0, 3), rgba.length === 4 ? rgba[3] / 255 : 1].join(",");
    }
    const rgba = literal.slice(literal.indexOf("(") + 1, -1).split(/[,/\s]+/).filter(Boolean).map(Number);
    assert(rgba.every(Number.isFinite) && (rgba.length === 3 || rgba.length === 4), `Unsupported colour: ${literal}`);
    return [...rgba.slice(0, 3), rgba[3] ?? 1].join(",");
  });
};
const styles = html => [
  ...[...html.matchAll(/<style[^>]*>([\s\S]*?)<\/style>/gi)].map(m => m[1]),
  ...[...html.matchAll(/\bstyle=(["'])([\s\S]*?)\1/gi)].map(m => m[2])
].join("\n");
const scripts = html => [...html.matchAll(/<script[^>]*>([\s\S]*?)<\/script>/gi)].map(m => m[1]).join("\n");
const declarations = css => [...css.matchAll(/(?:^|[;{])\s*[-\w]+\s*:\s*([^;{}]+)/gm)].map(m => m[1]).join("\n");
const jsColors = js => [...js.matchAll(/(["'`])((?:\\.|(?!\1)[^\\])*)\1/g)].flatMap(({ 2: value, index }) => {
  // Canvas and style colour assignments are not arbitrary UI strings (e.g. "gray" mode).
  const colorAssignment = /(?:fillStyle|strokeStyle|[Cc]olor|background|addColorStop)\s*(?:=|\([^,]*,)\s*$/.test(js.slice(0, index));
  const literal = /^(?:#[\da-f]{3,8}|rgba?\([^)]*\)|transparent)$/i.test(value.trim());
  return colors(colorAssignment || literal || unsupportedColorFunction.test(value) || /gradient\(/i.test(value) ?
    value : declarations(value));
});
for (const replacement of ["rebeccapurple", "hsl(270 50% 40%)", "color-mix(in srgb, #fff, #000)"]) {
  assert.throws(() => colors(declarations(`body { color: ${replacement}; }`)), /Unsupported/);
  assert.throws(() => jsColors(`ctx.fillStyle = "${replacement}";`), /Unsupported/);
}
const allowed = new Set(colors(declarations(styles(mockup))).concat(jsColors(scripts(mockup))));
const rgb = channels => [...Uint8ClampedArray.from(channels), 1].join(",");
const mockupCmap = mockup.match(/function cmap\(v\)\{[\s\S]*?\n  \}/)[0];
const appCmap = read("../ui/spectrum.js").match(/function classic\(v\) \{[\s\S]*?\n\}/)[0];
for (const mode of ["classic", "gray", "viridis"]) {
  const cmap = runInNewContext(`(${mockupCmap})`, { document: { body: { getAttribute: () => mode } } });
  const stops = [0, 1, ...[...mockupCmap.matchAll(/v\s*<\s*([\d.]+)/g)].map(m => Number(m[1]))];
  for (const stop of stops) allowed.add(rgb(cmap(stop)));
  if (mode === "classic") {
    const classic = runInNewContext(`(${appCmap})`);
    for (let i = 0; i < 256; i++) assert.equal(rgb(classic(i / 255)), rgb(cmap(i / 255)), `Waterfall colour at ${i}`);
  }
}
for (const file of readdirSync(new URL("../ui/", import.meta.url), { recursive: true })) {
  if (!/\.(?:css|js|html)$/.test(file)) continue;
  const source = read(`../ui/${file}`);
  const literals = file.endsWith(".css") ? colors(declarations(source)) :
    file.endsWith(".js") ? jsColors(source) :
    file.endsWith(".html") ? colors(declarations(styles(source))).concat(jsColors(scripts(source))) : [];
  for (const color of literals) assert(allowed.has(color), `Non-mockup colour in ${file}: ${color}`);
}

const record = {
  slotUtc: "2026-12-04T16:00:15Z", mode: "FT8", dialHz: 14074000,
  dfHz: 1200, snrDb: -12, dtS: -0.2, message: "CQ K1ABC FN42",
  sessionId: 1, sequence: 1
};
const makeNode = () => ({
  style: { setProperty(key, value) { this[key] = value; } },
  children: [], dataset: {}, classList: Object.assign(new Set(), { toggle() {} }),
  append(...nodes) { this.children.push(...nodes); },
  replaceChildren(node) { this.children = node.children; },
  setAttribute(name, value) { this[name] = value; }
});
const nodes = { filter: { value: "cq" }, panels: makeNode() };
globalThis.document = {
  getElementById: id => nodes[id],
  createDocumentFragment: makeNode,
  createElement: makeNode
};
const state = {
  phase: "running", sessionId: 1,
  sessionRequested: { centerHz: 14050000, stationCall: "K0EDL", slices: [
    { name: "ft8", mode: "FT8", offsetHz: 24000, dialHz: 14074000, decoder: "jt9", decoderAvailable: true },
    { name: "ft4", mode: "FT4", offsetHz: 30000, dialHz: 14080000, decoder: "jt9", decoderAvailable: true }
  ] },
  effective: { centerHz: 14050000, decoderPath: "/usr/bin/jt9" },
  sliceStates: { ft8: { phase: "capturing" }, ft4: { phase: "capturing" } }
};
const feed = new Feed();
feed.render([], state);
const ft8 = feed.panels.get("ft8"), ft4 = feed.panels.get("ft4");
assert.equal(ft8.empty.textContent, "No decoded messages yet.");
assert.equal(feed.panels.get("cw").pane.dataset.active, "false");
assert.equal(ft4.pane.dataset.active, "true");
feed.render([{ ...record, message: "K1ABC K2DEF -10" }], state);
assert.equal(ft8.empty.textContent, "No CQ messages in retained activity");
nodes.filter.value = "all";
nodes.filter.onchange();
assert.equal(ft8.body.children.length, 1);
assert.equal(ft8.body.children[0].children[0].title, "04/12/2026, 16:00:15");
assert.equal(ft8.body.children[0].children[1].title, "05/12/2026, 00:00:15");
assert.equal(ft8.body.children[0].children[4].title, "14.075200");
feed.render([record, { ...record, mode: "FT4", dialHz: 14080000, sequence: 2 }], state);
assert.equal(ft4.body.children[0].dataset.mode, "FT4");
assert.equal(ft8.body.children[0].dataset.mode, "FT8");
assert(ft8.body.children[0].classList.has("cq"));
feed.render([{ ...record, sequence: 3, message: "W9XYZ K0EDL R-06" }], state);
assert(ft8.body.children[0].classList.has("own"));
feed.render([{ ...record, sequence: 4, message: "K1ABC <W9XYZ> RR73; CQ TEST" }],
  { ...state, sessionRequested: { ...state.sessionRequested, stationCall: "W9XYZ" } });
assert(ft8.body.children[0].classList.has("own"));
assert.deepEqual(configuredSlices(state).map(slice => slice.dialHz), [14074000, 14080000]);
assert.equal(bandFor([{ meters: 20, lowHz: 14000000, highHz: 14350000 }], 14074000).meters, 20);

const fixedRadio = { phase: "running", requested: { source: "usbIq", live: true }, listen: { tuningCapability: "fixed" } };
assert.equal(canSelectBand(fixedRadio), false);
for (const phase of ["idle", "failed", "starting", "stopping"]) {
  assert.equal(canSelectBand({ ...fixedRadio, phase }), true);
}
for (const tuningCapability of ["verified", "requestedOnly"]) {
  assert.equal(canSelectBand({ ...fixedRadio, listen: { tuningCapability } }), true);
}
assert.equal(canSelectBand({ phase: "running", requested: { source: "webSdr" }, kiwiSlices: { 0: {} } }), false);
assert.equal(canSelectBand({ phase: "idle", requested: { source: "file" } }), false);
assert.equal(canSelectBand(null), false);
feed.render([], { ...state, sessionRequested: { ...state.sessionRequested, slices: state.sessionRequested.slices.slice(0, 1) } });
assert.equal(ft4.pane.dataset.slices, "");
assert.equal(ft4.pane.dataset.active, "false");

for (const [mode, key] of [["RTTY", "rtty"], ["PSK31", "psk"], ["Olivia", "oli"]]) {
  const slices = ["left", "right"].map(name => ({name, mode, dialHz: record.dialHz, decoderAvailable: true}));
  const receiving = { ...state, sessionRequested: { slices }, sliceStates: {
    left: { phase: "capturing" }, right: { phase: "capturing" }
  } };
  const fragments = [
    ["left", 0, "ONE"], ["right", 0, "O"], ["left", 1, "\r"], ["left", 2, "\n"],
    ["left", 3, "TW"], ["right", 1, "K"], ["left", 4, "O\r\r\nTHREE\nFO"], ["left", 5, "UR\r"]
  ].map(([slice, fragmentIndex, message], i) =>
    Object.freeze({ ...record, sequence: i + 1, mode, slice, fragmentIndex, message }));
  const panel = feed.panels.get(key);
  feed.render(fragments, receiving);
  assert.deepEqual(panel.body.children.map(row => row.children.at(-1).textContent),
    ["FOUR", "THREE", "TWO", "OK", "ONE"]);
  assert.match(panel.meta.textContent, /5 lines/);
  feed.render(fragments.slice(2, 4), receiving);
  assert.equal(panel.body.children.length, 0);
  assert.equal(panel.empty.textContent, "No decoded messages yet.");
}

const cwState = {
  phase: "running", sessionId: 2, sessionRequested: { centerHz: 14050000, slices: [
    { name: "cw", mode: "CW", offsetHz: 9300, dialHz: 14059300, decoder: "cw", decoderAvailable: true }
  ] }, effective: { centerHz: 14050000, decoderPath: "" },
  sliceStates: { cw: { phase: "capturing" } }
};
feed.render([{ ...record, sessionId: 2, mode: "CW", slice: "cw", dialHz: 14059300, dfHz: 700,
  snrDb: null, dtS: null, message: "CQ K0EDL", sequence: 4 }], cwState);
const cw = feed.panels.get("cw");
assert.equal(cw.pane.dataset.active, "true");
assert.equal(cw.body.children[0].children.length, 9);
assert.equal(cw.body.children[0].children[2].textContent, "14.060.000");
assert.equal(cw.body.children[0].children[8].textContent, "CQ K0EDL");
feed.render([], { ...cwState, sessionRequested: { ...cwState.sessionRequested,
  plannedSlices: [{ ...cwState.sessionRequested.slices[0], decoderAvailable: false }], slices: []
} });
assert.equal(cw.pane.dataset.active, "false");
assert.equal(cw.meta.textContent, "14.059.300 · Decoder unavailable");

const mixed = {
  ...cwState, sessionRequested: { ...cwState.sessionRequested, slices: [
    state.sessionRequested.slices[0], cwState.sessionRequested.slices[0]
  ] }, sliceStates: { ft8: { phase: "capturing" }, cw: { phase: "capturing" } }
};
const cwRecords = [..."CQ TEST"].map((message, i) => ({
  ...record, sessionId: 2, sequence: i + 11, slice: "cw", mode: "CW", dialHz: 14059300,
  dfHz: 700, toneHz: 700.1, wpm: 20, confidence: 0.9, snrDb: null, dtS: null, message
}));
feed.render([{ ...record, sessionId: 2, sequence: 10, confidence: 0.25 }, ...cwRecords], mixed);
assert(!ft8.body.children[0].classList.has("low-confidence"));
assert.equal(cw.body.children.length, 1);
assert.equal(cw.body.children[0].children.length, 9);
assert.equal(cw.body.children[0].children[8].textContent, "CQ TEST");
nodes.filter.value = "cq";
nodes.filter.onchange();
assert.equal(cw.body.children.length, 1);
assert.equal(cw.body.children[0].children[8].textContent, "CQ TEST");
assert.equal(cw.empty.hidden, true);
assert.equal(ft8.body.children[0].children[3].textContent, "-0.2");
const later = { ...cwRecords[0], slotUtc: "2026-12-04T16:00:25Z", sequence: 18, message: "TEST" };
const cwRows = () => cw.body.children.map(row => [row.children.at(-1).textContent, row.classList.has("low-confidence")]);
feed.render([...cwRecords, later], mixed);
assert.deepEqual(cwRows(), [["TEST", false], ["CQ TEST", false]]);
for (const [first, second, low] of [
  [0.9, 0.25, true], [0.25, 0.9, true], [0.5, 0.9, false],
  [undefined, 0.25, true], [null, 0.9, false], [0.9, null, false], [null, undefined, false]
]) {
  const pair = [first, second].map((confidence, i) => Object.freeze({ ...cwRecords[i], confidence }));
  feed.render([...pair, later], mixed, true);
  assert.deepEqual(cwRows(), [["TEST", false], ["CQ", low]]);
}
// A lost X in CXQR must not turn the remaining characters into a single CQR line.
feed.render([..."CQR"].map((message, i) => ({
  ...cwRecords[i], provenance: "live", message, segment: i === 0 ? 1 : 2
})), mixed);
assert.deepEqual(cw.body.children.map(row => row.children[8].textContent), ["QR", "C"]);
feed.render(cwRecords, { ...mixed, sliceStates: {} });
assert.equal(cw.pane.dataset.active, "false");

const pausedRecord = {...record, sessionId: 2, mode:"CW", slice:"cw", dialHz:14059300, dfHz:700,
  toneHz:700.2,wpm:20,confidence:.25,snrDb:null,dtS:null,message:"C",sequence:21};
feed.render([pausedRecord], {...cwState, effective: {centerHz:14000000,decoderPath:""}, sliceStates:{
  cw:{phase:"capturing",dialHz:14059300}
}});
assert.equal(cw.pane.dataset.active, "true");
assert(cw.meta.textContent.includes("~20 WPM"));
assert(cw.body.children[0].classList.has("low-confidence"));
assert.equal(cw.body.children[0].children[2].title,"14.060000");
feed.render([pausedRecord], {...cwState, effective: {centerHz:10000000,decoderPath:""}, sliceStates:{
  cw:{phase:"outsideUsableSpan",dialHz:14059300}
}});
assert.equal(cw.pane.dataset.active, "false");
assert(cw.meta.textContent.includes("Outside usable span"));
assert.equal(cw.body.children[0].children[8].textContent, "C");
assert.equal(configuredSlices({...cwState, effective:{centerHz:10000000}})[0].dialHz,14059300);

// A Kiwi retry can restart segment 1 before the CW silence timeout.
{
  const slice = "kiwi2-cw";
  const kiwi = { ...cwState, sessionRequested: { source: "webSdr", slices: [
    { ...cwState.sessionRequested.slices[0], name: slice, offsetHz: 0 }
  ] }, sliceStates: { [slice]: { phase: "capturing" } } };
  const first = { receiverId: "kiwi2", sessionId: 2, rfEpoch: 1, sliceId: slice };
  const retry = { ...first, rfEpoch: 2 };
  const records = [];
  const append = (message, rfContext, dfHz = 700) => {
    const i = records.length;
    const start = Date.parse(record.slotUtc) + (i ? 2000 : 0) + i * 1000;
    records.push({ ...cwRecords[0], slice, segment: 1, sequence: 30 + i, message, rfContext, dfHz, toneHz: dfHz,
      markStartUtc: new Date(start).toISOString(), slotUtc: new Date(start + 500).toISOString() });
    feed.render([...records], kiwi);
    return cw.body.children.map(row => row.children.at(-1).textContent);
  };
  assert.deepEqual(append("C", first), ["C"]);
  assert.deepEqual(append("Q", retry), ["Q", "C"]);
  assert(!cw.body.children.some(row => row.classList.has("cq")));
  assert.deepEqual(append(" ", { ...retry }), ["Q", "C"]);
  assert.deepEqual(append("T", { ...retry }), ["Q T", "C"]);
  assert.deepEqual(append("E", { ...retry }, 801), ["E", "Q T", "C"]);
  assert.deepEqual(append("S", undefined, 801), ["S", "E", "Q T", "C"]);
  assert.deepEqual(append("T", undefined, 801), ["ST", "E", "Q T", "C"]);
}

for (const [phase, slicePhase] of [["running", "gap"], ["running", "captureEnded"], ["failed", "capturing"], ["stopping", "capturing"], ["finished", "captureEnded"]]) {
  feed.render([record], {...state, phase, sliceStates: {ft8: {phase: slicePhase}}});
  assert.equal(ft8.pane.dataset.active, "false");
  assert.equal(ft8.body.children[0].children.at(-1).textContent, record.message);
}

{
  const primary = { ...state.sessionRequested.slices[0], name: "kiwi1-ft8" };
  const sibling = { ...state.sessionRequested.slices[1], name: "kiwi2-ft4" };
  const plan = { ...state.sessionRequested, source: "webSdr", slices: [primary, sibling] };
  const connected = { id: 0, phase: "connected", attempt: 1 };
  const capture = { slice: primary.name, dialHz: primary.dialHz, phase: "capturing",
    receiverId: "kiwi1", sessionId: state.sessionId, rfEpoch: 1 };
  const records = [{ ...record, slice: primary.name }];
  const renderKiwi = (status, live, active) => {
    feed.render(records, { ...state, sessionRequested: plan,
      kiwiSlices: { 0: status, 1: { ...connected, id: 1 } },
      sliceStates: { [primary.name]: live,
        [sibling.name]: { ...capture, slice: sibling.name, dialHz: sibling.dialHz, receiverId: "kiwi2" } }
    });
    assert.equal(ft8.pane.dataset.active, String(active));
    assert.equal(ft4.pane.dataset.active, "true");
    assert.equal(ft8.body.children[0].children.at(-1).textContent, record.message);
  };

  const reconnected = { ...connected, attempt: 2 };
  const fresh = { ...capture, rfEpoch: 2 };
  feed.render(records, { ...state, sessionRequested: plan, kiwiSlices: {}, sliceStates: { [primary.name]: capture } });
  assert.equal(ft8.pane.dataset.active, "false");
  renderKiwi(connected, capture, true);
  // The UI can miss Dropped and see only a new connection attempt on the same dial.
  renderKiwi(reconnected, capture, false);
  renderKiwi(reconnected, fresh, true);
  renderKiwi(reconnected, capture, false);
  renderKiwi(reconnected, fresh, true);
  renderKiwi({ ...reconnected, phase: "dropped" }, fresh, false);
  renderKiwi(undefined, fresh, false);
  renderKiwi({ ...connected, id: 1 }, capture, false);
  // Capture can also reach the UI before the matching connection status.
  renderKiwi(connected, fresh, false);
  renderKiwi(reconnected, fresh, true);
  renderKiwi(connected, { ...capture, sessionId: 0 }, false);
  renderKiwi(connected, { ...capture, receiverId: "default" }, false);
  renderKiwi(connected, { ...capture, receiverId: "kiwi2" }, false);
  renderKiwi(connected, { ...capture, slice: sibling.name }, false);
  renderKiwi(connected, { ...capture, dialHz: primary.dialHz + 1 }, false);

  for (const source of ["webSdr", "soapy"]) {
    feed.render(records, { ...state, sessionRequested: { ...plan, source, slices: [primary] },
      kiwiSlices: {}, sliceStates: { [primary.name]: { ...capture, receiverId: "default", sessionId: 0, rfEpoch: 0 } } });
    assert.equal(ft8.pane.dataset.active, "true");
  }
}

const js8 = feed.panels.get("js8");
assert.equal(js8.meta.textContent, "Not in this band plan");
for (const [inactiveReason, label] of [
  ["missingJs8Helpers", "JS8 decoder unavailable · Install js8 and tdigi-js8-text"],
  ["outsideUsableSpan", "Outside usable span"],
  ["disabled", "Disabled in Working Frequencies"]
]) {
  feed.render([], { ...state, sessionRequested: { ...state.sessionRequested,
    plannedSlices: [{ mode: "JS8Call", name: "js8", dialHz: 21078000, inactiveReason }] } });
  assert.equal(js8.meta.textContent, "21.078.000 · " + label);
  assert.equal(js8.pane.dataset.active, "false");
}
const js8State = { ...state, sliceStates: {js8: {phase: "capturing"}},
  sessionRequested: { ...state.sessionRequested, slices: [
    { name: "js8", mode: "JS8Call", dialHz: 14078000, decoder: "js8call", decoderAvailable: true }
  ]}};
const js8Records = [
  { ...record, mode: "JS8Call", sequence: 100, message: "K1ABC: @ALLCALL CQ DX FN42", js8: {cq: true, sender: "K1ABC", complete: true}, parsedMessage: {sender: "K1ABC", cq: true} },
  { ...record, mode: "JS8Call", sequence: 101, message: "OTHER TEXT", js8: {cq: false, complete: true} }
];
nodes.filter.value = "cq";
feed.render(js8Records, js8State);
assert.equal(js8.body.children.length, 1);
assert(js8.body.children[0].classList.has("cq"));
nodes.filter.value = "all";
nodes.filter.onchange();
assert.equal(js8.body.children.length, 2);
assert(js8.body.children[1].classList.has("cq"));
assert.equal(js8.body.children[1].children[4].textContent, "K1ABC");

feed.render([
  { ...record, mode: "JS8Call", sequence: 102, message: "K1ABC: K2ABC MSG", lowConfidence: true,
    js8: {sender: "K1ABC", complete: false} },
  { ...record, mode: "JS8Call", sequence: 103, message: "CQ K1ABC FN42", lowConfidence: true,
    js8: {sender: "K1ABC", complete: true} }
], js8State);
assert.deepEqual(js8.body.children.map(row => row.children[4].textContent), ["—", "—"]);
assert.equal(js8.body.children[1].dataset.partial, "true");
assert.equal(js8.body.children[1].children.at(-1).textContent, "K1ABC: K2ABC MSG");

for (const [mode, panel, plan] of [["FT8", ft8, state], ["FT4", ft4, state], ["JS8Call", js8, js8State]]) {
  const partial = mode === "JS8Call";
  const weak = { ...record, mode, sequence: 103, lowConfidence: true,
    js8: partial ? { cq: false, complete: false } : null,
    message: partial ? "PARTIAL" : record.message };
  feed.render([{ ...record, mode, sequence: 102, lowConfidence: false }, weak], plan, true);
  const [uncertain, normal] = panel.body.children.map(row => row.children.at(-1));
  assert.equal(uncertain.dataset.lowConfidence, "true");
  assert.equal(uncertain.textContent, weak.message);
  assert.match(uncertain.title, /^Low confidence · /);
  assert.match(uncertain.title, partial ? /Incomplete frame sequence/ : /CQ in message/);
  assert.equal(uncertain["aria-label"], uncertain.title);
  assert.equal(normal.dataset.lowConfidence, undefined);
  assert.doesNotMatch(normal.title, /Low confidence/);
}

assert.equal(waterfallStep(1), 1);
assert.equal(waterfallStep(1.5), 2);
assert.equal(waterfallStep(2), 2);

// An indefinitely paused RAF must retain only the newest drawable rows.
const { Scope } = await import("../ui/spectrum.js");
globalThis.devicePixelRatio = 2;
const callbacks = [];
globalThis.requestAnimationFrame = callback => (callbacks.push(callback), callbacks.length);
globalThis.ResizeObserver = class { observe() {} };
let visibilityChanged;
document.visibilityState = "visible";
document.addEventListener = (name, callback) => { if (name === "visibilitychange") visibilityChanged = callback; };
const noop = () => {};
const strokeStyles = [], gradientStops = [];
const ctx = {
  clearRect: noop, drawImage: noop, putImageData: noop, beginPath: noop,
  moveTo: noop, lineTo: noop, stroke() { strokeStyles.push(this.strokeStyle); }, closePath: noop, fill: noop,
  createImageData: (width, height) => ({ height, data: new Uint8ClampedArray(width * height * 4) }),
  createLinearGradient: () => ({ addColorStop: (...stop) => gradientStops.push(stop) })
};
for (const id of ["waterfall", "trace"]) {
  nodes[id] = { dataset: {}, clientWidth: 4, clientHeight: 3, width: 8, height: 6, getContext: () => ctx };
}
for (const id of ["scope-status", "scale-floor", "scale-ceiling"]) nodes[id] = {};
const scope = new Scope();
scope.sessionId = 1;
scope.delivered = scope.totalDrawn = 0;
scope.renderScale = noop;
const frame = (sequence, epoch, bins = [40, 60, 100, 50]) => ({ sessionId: 1, sequence, epoch, bins, rateHz: 2048, centerHz: 14050000, binHz: 512 });
scope.receive(Array.from({ length: 1000 }, (_, i) => frame(i + 1, 0)));
assert.equal(callbacks.length, 1);
assert.deepEqual(scope.pendingFrames.map(f => f.sequence), [998, 999, 1000]);
scope.receive([frame(1001, 1, []), frame(1002, 1), frame(1003, 0)]);
assert.deepEqual(scope.pendingFrames.map(f => f.sequence), [1001, 1002]);
scope.receive(Array.from({ length: 100 }, (_, i) => frame(1003 + i, 1)));
assert.equal(callbacks.length, 1);
assert.deepEqual(scope.pendingFrames.map(f => f.sequence), [1100, 1101, 1102]);
callbacks.shift()();
assert.equal(scope.drawn, 1102);
assert.equal(scope.rows, 6);
assert.equal(scope.totalDrawn, 3);
assert.equal(strokeStyles.at(-1), "rgba(167,243,208,0.85)");
assert.deepEqual(gradientStops, [[0, "rgba(110, 231, 183, 0.45)"], [1, "rgba(110, 231, 183, 0.02)"]]);
assert.equal(scope.pendingFrames.length, 0);
scope.receive(frame(1103, 2, []));
callbacks.shift()();
assert.equal(scope.rows, 0);
assert.equal(scope.drawn, null);
assert.equal(scope.paintedCounts(), null);
scope.receive({ ...frame(1104, 2), produced: 1102 });
assert.equal(scope.paintedCounts(), null);
callbacks.shift()();
assert.equal(scope.drawn, 1104);
assert.deepEqual(scope.paintedCounts(), { produced: 1102, delivered: 1102, drawn: 4 });
scope.receive(frame(1105, 2));
document.visibilityState = "hidden";
callbacks.shift()();
assert.equal(scope.drawn, 1104);
scope.receive(frame(1106, 2));
assert.equal(callbacks.length, 0);
document.visibilityState = "visible";
visibilityChanged();
assert.equal(callbacks.length, 1);
callbacks.shift()();
assert.equal(scope.drawn, 1106);

// A loaded replay source must never relabel retained live rows.
const livePlan = { ...state.sessionRequested, source: "soapy" };
const replayPlan = { ...livePlan, source: "file", centerHz: 7050000,
  slices: [{ ...livePlan.slices[0], dialHz: 7074000 }] };
feed.render([record], { ...state, phase: "running", sessionRequested: livePlan });
assert.equal(ft8.body.children.length, 1);
const idleState = { ...state, phase: "idle", requested: replayPlan, sessionRequested: livePlan,
  sessionRevision: 1, configRevision: 2, spectrumSequence: 1104 };
feed.render([record], idleState);
assert.equal(ft8.body.children.length, 0);
assert.equal(ft8.meta.textContent, "7.074.000 · Receiver stopped");
assert.equal(displayPlan({ ...idleState, phase: "failed" }), replayPlan);
scope.update(idleState);
assert.equal(scope.needsRecovery(idleState), false);
scope.receive({ ...frame(1104, 2), centerHz: 14050000 });
assert.equal(scope.needsRecovery(idleState), false);
assert.equal(scope.frame, null);


// A presentation-only edit after Stop leaves the same plan and retained rows.
const stopped = {...idleState, requested: livePlan, planRevision: 1, configRevision: 3};
feed.render([record], stopped);
assert.equal(ft8.body.children.length, 1);

// CAT changes only the session dial. Stopping must keep the last received band.
for (const [source, readback] of [["usbAudio", "rigctld"], ["usbIq", "flrig"], ["driver", "tci"]]) {
  const saved = { ...livePlan, source, live: true, centerHz: 14074000, slices: [{ ...livePlan.slices[0], dialHz: 14074000 }] };
  const tracked = { ...saved, centerHz: 7074000, slices: [{ ...saved.slices[0], dialHz: 7074000 }] };
  const last = { ...record, dialHz: 7074000, dfHz: -1200, sequence: 7, message: "CQ W9XYZ EN51" };
  const records = [record, last];
  const current = { ...stopped, sessionId: 1, requested: saved, sessionRequested: tracked, decodedRecords: 2 };
  for (const phase of ["idle", "failed"]) {
    const end = { ...current, phase, effective: phase === "failed" ? null : { readback, centerHz: 7074000 } };
    feed.render(records, { ...current, phase: "running" });
    assert.equal(ft8.body.children[0].children[4].title, "7.072800");
    feed.render([record], end);
    assert.equal(ft8.body.children.length, 0);
    feed.render(records, end);
    assert.equal(ft8.meta.textContent, "7.074.000 · Receiver stopped");
    assert.equal(ft8.body.children.length, 1);
    assert.equal(ft8.body.children[0].children.at(-1).textContent, last.message);
    assert.equal(displayPlan(end), saved);
    feed.render(records, { ...end, planRevision: 2 });
    assert.equal(ft8.body.children.length, 0);
    assert.equal(ft8.meta.textContent, "14.074.000 · Receiver stopped");
  }
}

feed.setPreferences({ revision: 1, settings: { station: { call: "K0EDL", grid: "OJ11" }, decode: {
  hidden_modes: ["JS8Call", "OLIVIA", "RTTY"], columns: { call: true, entity: true, prefix: false, distance: true, bearing: false }
} } });
feed.render([{ ...record, sessionId: 1, sequence: 99, parsedMessage: { sender: "JA1ABC", grid: "PM95" },
  dxInfo: { call: "JA1ABC", entity: "Japan", prefix: "JA", distanceKm: 5300, bearingDeg: 40, approximate: false } }], state, true);
assert.equal(feed.panels.get("js8").pane.hidden, true);
assert.equal(feed.panels.get("oli").pane.hidden, true);
assert.equal(feed.panels.get("rtty").pane.hidden, true);
assert.equal(feed.panels.get("rtty").meta.textContent, "Hidden in settings");
assert.equal(feed.panels.get("ft8").pane.hidden, false);
assert.equal(feed.panels.get("ft8").body.children[0].children.find(cell => cell.className === "entity").textContent, "Japan");
assert.equal(feed.panels.get("ft8").body.children[0].children.find(cell => cell.className === "prefix").hidden, true);
assert.equal(feed.panels.get("ft8").body.children[0].children.find(cell => cell.className === "distance").textContent, "5300");
feed.render([{ ...record, sessionId: 1, sequence: 100, dxInfo: { call: "JA1ABC", entity: "Japan", prefix: "JA",
  distanceKm: null, bearingDeg: null, approximate: true } }], state, true);
assert.equal(feed.panels.get("ft8").body.children[0].children.find(cell => cell.className === "distance").textContent, "");

for (const [revision, hidden_modes, columns, rows, span] of [
  [2, ["FT4", "JS8Call"], 2, 2, "auto"],
  [3, ["FT4"], 2, 3, "span 2"],
  [4, ["FT8", "FT4", "JS8Call", "OLIVIA", "RTTY", "PSK31"], 1, 1, "auto"],
  [5, [], 2, 3, "auto"],
]) {
  feed.setPreferences({ revision, settings: { station: {}, decode: { hidden_modes } } });
  assert.equal(ft4.pane.hidden, hidden_modes.includes("FT4"));
  assert.equal(feed.panels.get("js8").pane.hidden, hidden_modes.includes("JS8Call"));
  assert.equal(nodes.panels.style["--visible-columns"], columns);
  assert.equal(nodes.panels.style["--visible-rows"], rows);
  assert.equal(feed.panels.get("cw").pane.style["grid-column"], span);
}
