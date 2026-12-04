const formatter = timeZone => new Intl.DateTimeFormat("en-GB", {
  timeZone, year: "numeric", month: "2-digit", day: "2-digit",
  hour: "2-digit", minute: "2-digit", second: "2-digit", hourCycle: "h23"
});
const utc = formatter("UTC"), sgt = formatter("Asia/Singapore");

export function cells(record) {
  const time = new Date(record.slotUtc);
  return [
    utc.format(time), sgt.format(time), record.mode,
    ((record.dialHz + record.dfHz) / 1e6).toFixed(6),
    String(record.dfHz), record.snrDb == null ? "—" : String(record.snrDb),
    record.dtS == null ? "—" : record.dtS.toFixed(2), record.message
  ];
}
const cq = record => /^CQ(?:\s|$)/.test(record.message);

export class Feed {
  constructor() {
    this.body = document.querySelector("#feed tbody");
    this.filter = document.getElementById("filter");
    this.filter.onchange = () => this.render(this.records ?? [], true);
  }
  render(records, force = false) {
    const key = records.length ? records.at(-1).sequence : null;
    if (!force && key === this.key) return;
    this.key = key;
    this.records = records;
    const visible = this.filter.value === "cq" ? records.filter(cq) : records;
    const fragment = document.createDocumentFragment();
    for (const record of [...visible].reverse()) {
      const row = document.createElement("tr");
      row.dataset.session = record.sessionId;
      if (cq(record)) row.className = "cq";
      for (const value of cells(record)) {
        const cell = document.createElement("td");
        cell.textContent = value;
        row.append(cell);
      }
      fragment.append(row);
    }
    this.body.replaceChildren(fragment);
    document.getElementById("feed-count").textContent = `${visible.length} shown · ${records.length} retained`;
    const empty = document.getElementById("feed-empty");
    empty.hidden = visible.length > 0;
    empty.textContent = records.length ? "No CQ messages in retained activity" : "No decoded messages yet.";
  }
  observe() {
    const viewport = this.body.closest(".feed-scroll").getBoundingClientRect();
    return [...this.body.rows].filter(row => {
      const bounds = row.getBoundingClientRect();
      return bounds.width > 0 && bounds.height > 0 && bounds.top >= viewport.top && bounds.bottom <= viewport.bottom;
    }).map(row => ({
      sessionId: Number(row.dataset.session),
      cells: [...row.cells].map(cell => cell.textContent)
    }));
  }
}
