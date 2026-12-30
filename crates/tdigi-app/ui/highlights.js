// Settings saved with the original desktop palette use these pairs. Leave
// user-picked pairs alone, including a single changed channel.
const pairs = {
  cq: ["#86efac", "#123326", "#cde2ff", "#181c21"],
  own_call: ["#fda4af", "#3f1320", "#8cbfff", "#172433"],
  new_grid: ["#fdba74", "#3a2710", "#cde2ff", "#1a2533"],
  new_dxcc: ["#fdba74", "#3a2710", "#cde2ff", "#1a2533"]
};

export function desktopColors(name, value) {
  const [oldFg, oldBg, fg, bg] = pairs[name];
  if (value.fg?.toLowerCase() === oldFg && value.bg?.toLowerCase() === oldBg)
    return {...value, fg, bg};
  return value;
}

export function customColors({rule, fg, bg}) {
  const pair = pairs[rule];
  return fg.toLowerCase() !== pair[2] || bg.toLowerCase() !== pair[3];
}

import { highlightLabels } from "./preferences.js";

const awardLabels = {
  "mode": "New mode",
  "wasUnconfirmedPossible": "Possible unconfirmed state",
  "wazPossible": "Possible new zone",
  "wazUnconfirmedPossible": "Possible unconfirmed zone",
  "vuccGridNeeded": "New grid",
  "vuccGridUnconfirmed": "Unconfirmed grid",
  "entity": "New entity",
  "band": "New band",
  "unconfirmed": "Unconfirmed",
  "band_mode": "New band and mode"
};

// Appended decodes keep earlier sequence-keyed matches valid. Replacing
// history, changing the logbook or switching sessions invalidates them.
export function createAwardRefresh(getRecords, lookup, apply) {
  let active = Promise.resolve(), revision = 0, queued = null;
  const run = async () => {
    const batch = queued;
    queued = null;
    if (batch !== revision) return;
    const eligible = getRecords().filter(record => record.parsedMessage?.sender || record.call);
    if (!eligible.length) return;
    const newest = eligible.at(-1).sequence;
    const current = () => batch === revision && getRecords()[0]?.sequence <= newest;
    let matches;
    try { matches = await lookup(eligible); }
    catch (_) {
      if (current() && queued === null) apply(new Map());
      return;
    }
    if (current()) apply(new Map(eligible.map((record, i) => [record.sequence, matches[i]])));
  };
  const schedule = () => {
    if (queued === null) active = active.then(run, run);
    queued = revision;
    return active;
  };
  return {
    onDecode: schedule,
    refresh() { revision++; return schedule(); },
    reset() { revision++; }
  };
}

export class HighlightReducer {
  constructor() { this.reset(null); }

  reset(session) {
    this.session = session;
    this.lastOrdinal = 0;
    this.grids = new Set();
    this.entities = new Set();
    this.flags = new Map();
    this.awards = new Map();
  }

  setAwards(matches) { this.awards = matches; }

  ingest(records, session) {
    if (session !== this.session) this.reset(session);
    for (const record of records) {
      if (record.sessionId !== session || !Number.isInteger(record.ordinal) || record.ordinal <= this.lastOrdinal) continue;
      this.lastOrdinal = record.ordinal;
      const parsed = record.parsedMessage;
      if (!parsed) continue;
      const grid = parsed.grid?.slice(0,4).toUpperCase();
      const dxcc = parsed.sender && record.dxInfo?.prefix;
      this.flags.set(record.ordinal, { new_grid: Boolean(grid && !this.grids.has(grid)), new_dxcc: Boolean(dxcc && !this.entities.has(dxcc)) });
      if (grid) this.grids.add(grid);
      if (dxcc) this.entities.add(dxcc);
    }
    const oldest = records[0]?.ordinal;
    if (oldest != null) for (const ordinal of this.flags.keys()) if (ordinal < oldest) this.flags.delete(ordinal);
  }

  flagsFor(record, call) {
    return {
      ...this.flags.get(record.ordinal),
      cq: record.js8?.cq ?? /^CQ(?:\s|$)/.test(record.message),
      own_call: Boolean(call && record.message.split(/\s+/).some(token => token.replace(/^<([^<>]+)>$/, "$1").toUpperCase() === call.toUpperCase())),
    };
  }

  classify(record, call, rules) {
    const flags = this.flagsFor(record,call);
    const match = this.awards.get(record.sequence);
    const award = match?.status;
    const needed = award && (!award.entityWorked ? "entity" : !award.bandWorked ? "band" : !award.modeWorked ? "mode" : !award.entityConfirmed ? "unconfirmed" : !award.bandModeWorked ? "band_mode" : !award.bandModeConfirmed ? "unconfirmed" : null);
    const extra = match?.extras;
    const extras = ["wazPossible","wazUnconfirmedPossible","vuccGridNeeded","vuccGridUnconfirmed","wasUnconfirmedPossible"].filter(key => extra?.[key]);
    const labels = [...(needed ? [awardLabels[needed]] : []), ...extras.map(key => awardLabels[key])];
    if (!(flags.own_call && (rules ? rules.own_call?.enabled : true)) && labels.length) return {rule:needed ? "award_" + needed : "award_extra",label:labels.join(" · ")};
    const rule = ["own_call","cq","new_dxcc","new_grid"].find(rule => flags[rule] && (rules ? rules[rule]?.enabled : ["own_call","cq"].includes(rule)));
    if (!rule) return null;
    const colors = rules?.[rule];
    return {rule, label:highlightLabels[rule], ...(colors && desktopColors(rule, colors))};
  }
}
