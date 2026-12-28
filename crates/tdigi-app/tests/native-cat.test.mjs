import assert from "node:assert/strict";
import test from "node:test";
import { ReceiverSettings } from "../ui/settings.js";
import { TransmitControls } from "../ui/transmit.js";

test("switching from rigctld to native CAT sends only the selected controller", async () => {
  const nodes = {};
  const element = id => nodes[id] ??= {
    value:"", checked:false, querySelectorAll:() => [], querySelector:() => ({}),
    addEventListener() {}, append() {}, focus() {},
    get valueAsNumber() { return Number(this.value); },
  };
  globalThis.document = { getElementById:element, createElement:() => ({}) };
  try {
    const state = {configRevision:0, enabledSourceTypes:["usbAudio"]};
    const sent = [];
    const picker = new ReceiverSettings(async (command, args) => {
      assert.equal(command, "select_source");
      sent.push(args.selection);
      return state;
    }, () => state, () => {}, () => {}, () => {});
    picker.preferences.refresh = async () => {};
    element("kind").value = "usbAudio";
    element("usb-cat").value = "127.0.0.1:4532";
    picker.audioInputs["usb-device"] = new Set(["codec"]);
    element("usb-device").value = "codec";
    element("usb-channel").value = "iq";
    element("usb-radio").value = "ic705";
    element("usb-radio").onchange();
    element("native-port").value = "COM7";
    await picker.selectSource();
    assert.deepEqual(sent[0].settings, {device:"codec",channel:"mono",swap:false,
      native:{model:"ic705",address:164,baud:19200,port:"COM7"}});
    element("usb-radio").value = "kx3";
    element("usb-radio").onchange();
    element("usb-channel").value = "iq";
    element("usb-channel").onchange();
    element("usb-swap").checked = true;
    await picker.selectSource();
    assert.equal(sent[1].rateHz, 48000);
    assert.deepEqual(sent[1].settings, {device:"codec",channel:"iq",swap:true,
      native:{model:"kx3",address:null,baud:38400,port:"COM7"}});
  } finally { delete globalThis.document; }
});

test("USB channel and rate choices follow the selected radio preset", t => {
  const fields = {};
  const el = id => fields[id] ??= {
    value: "", checked: false, append() {}, addEventListener() {}, querySelectorAll: () => [],
  };
  globalThis.document = { getElementById: el, createElement: () => ({}) };
  t.after(() => { delete globalThis.document; });
  new ReceiverSettings(() => {}, () => {}, () => {}, () => {}, () => {});
  const choose = (id, value) => {
    el(id).value = value;
    el(id).onchange();
  };
  const rate = el("usb-rate");
  rate.value = "44100";
  choose("usb-radio", "ic705");
  assert.equal(el("usb-iq").disabled, true);
  assert.equal(rate.readOnly, false);

  choose("usb-radio", "kx3");
  assert.equal(el("usb-iq").disabled, false);
  choose("usb-channel", "iq");
  assert.equal(rate.readOnly, true);
  assert.equal(Number(rate.value), 48000);
  el("usb-swap").checked = true;
  choose("usb-radio", "ft710");
  assert.equal(el("usb-iq").disabled, true);
  assert.equal(el("usb-channel").value, "mono");
  assert.equal(el("usb-swap").checked, false);
  assert.equal(rate.readOnly, false);
  assert.equal(rate.value, "44100");

  choose("usb-radio", "");
  assert.equal(el("usb-iq").disabled, false);
  choose("usb-channel", "iq");
  assert.equal(rate.readOnly, false);
  assert.equal(rate.value, "44100");
});

test("Send once rejects an old arm and does not submit twice", async () => {
  const sent = [];
  const controls = new TransmitControls(async (command, args) => {
    sent.push([command,args]);
    return {requestEpoch:"6",active:true,armed:false};
  }, {}, {}, []);
  controls.render({requestEpoch:"5",armed:true,active:false});
  const request = {expectedRevision:3, expectedSessionId:4, expectedEpoch:"5", expectedDialHz:14074000,mode:"FT8"};
  await controls.sendRequest({...request,expectedEpoch:"4"}, "CQ K0EDL DM79");
  assert.equal(sent.length,0);
  await Promise.all([controls.sendRequest(request, "CQ K0EDL DM79"), controls.sendRequest(request, "CQ K0EDL DM79")]);
  assert.deepEqual(sent,[["tx_send",{...request,message:"CQ K0EDL DM79"}]]);
});
