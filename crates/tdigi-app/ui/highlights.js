import entities from "./cty-data.js";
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

const exact = new Map(), prefixes = new Map();
for (const [entity, tokens] of entities) {
  for (const token of tokens.split(",")) {
    const lookup = token.startsWith("=") ? exact : prefixes;
    const key = token.startsWith("=") ? token.slice(1) : token;
    if (!lookup.has(key)) lookup.set(key, entity);
  }
}

export function entityForCall(value) {
  const call = value.toUpperCase();
  if (/\/(MM|AM)$/.test(call)) return null;
  const eligible = entity => entity && !entity.startsWith("*") ? entity : null;
  if (exact.has(call)) return eligible(exact.get(call));
  const parts = call.split("/");
  if (parts.length > 3) return null;
  const suffix = /^(?:[0-9AMPQR]|QRP|F[DF]|[AM]M|L[HT]|LGT)$/;
  if (parts.length === 3) {
    // A recognized portable prefix with a known non-prefix suffix.
    if (!suffix.test(parts[2])) return null;
    parts.pop();
  }
  let prefix = parts[0];
  if (parts.length === 2 && !suffix.test(parts[1])) {
    const fullCall = part => /^[A-Z0-9]*[0-9][A-Z]+$/.test(part);
    const [first, second] = parts;
    if (prefixes.has(first) !== prefixes.has(second)) {
      const [operating, home] = prefixes.has(first) ? [first, second] : [second, first];
      if (fullCall(home)) return eligible(prefixes.get(operating));
    }
    // An operating prefix (VE3, EA8, F) is not a complete callsign.
    if (fullCall(first) && !fullCall(second)) prefix = second;
    else if (!fullCall(first) && fullCall(second)) prefix = first;
    else return null;
  }
  while (prefix) {
    if (prefixes.has(prefix)) return eligible(prefixes.get(prefix));
    prefix = prefix.slice(0,-1);
  }
  return null;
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
      const dxcc = parsed.sender && entityForCall(parsed.sender);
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
    return rule ? {rule,label:highlightLabels[rule],...rules?.[rule]} : null;
  }
}
