const periods = ["even", "odd"];

function node(tag, className, text) {
  const n = document.createElement(tag);
  n.className = className;
  if (text != null) n.textContent = text;
  return n;
}

export function summaryText(count, stats) {
  const km = stats?.medianKm;
  const median = km == null ? "—" : (stats.approximate ? "~" : "") + km.toLocaleString("en-US") + " km";
  return [count + (count === 1 ? " decode" : " decodes"), (stats?.newDxcc ?? "—") + " new DXCC",
    (stats?.rare ?? "—") + " rare", "Median " + median].join("  ·  ");
}

function column(mode, period, columns) {
  const side = node("section", "period");
  side.dataset.period = period;
  const header = node("div", "period-heading");
  const stats = node("span", "period-stats");
  stats.title = "New DXCC counts first appearances in the displayed messages. Rarity is unavailable. Median uses known distances only.";
  header.append(node("strong", "", period.toUpperCase()), stats);
  const rows = node("div", "rows");
  rows.tabIndex = 0;
  const table = node("table", "decode-table");
  table.setAttribute("aria-label", mode + " · " + period.toUpperCase());
  const head = node("tr", "cols");
  const thead = node("thead", "");
  for (const [title, key] of columns) {
    const th = node("th", key, title);
    th.scope = "col";
    head.append(th);
  }
  thead.append(head);
  const body = node("tbody", "");
  const empty = node("p", "empty", "No messages in this period.");
  table.append(thead, body);
  rows.append(table, empty);
  side.append(header, rows);
  return {side, head, body, stats, empty};
}

export class PeriodLists {
  constructor(panel) {
    const order = ["utc", "db", "fr", "message", "distance", "entity", "dt", "sgt", "call", "prefix", "bearing"];
    this.columns = order.map(key => panel.columns.find(([, name]) => name === key));
    this.root = node("div", "period-lists");
    for (const period of periods) {
      this[period] = column(panel.pane.dataset.mode, period, this.columns);
      this.root.append(this[period].side);
    }
    const expand = node("button", "all-period-columns", "All columns");
    expand.type = "button";
    expand.setAttribute("aria-pressed", "false");
    expand.onclick = () => {
      expand.setAttribute("aria-pressed", String(this.root.classList.toggle("expanded")));
    };
    panel.engine.after(expand);
    panel.pane.append(this.root);
    panel.rows.hidden = true;
  }

  render(visible, rows, columns, invoke) {
    const samples = visible.map(({period, dxInfo}) => ({
      period, prefix: dxInfo?.prefix, distanceKm: dxInfo?.distanceKm, approximate: !!dxInfo?.approximate
    }));
    this.samples = samples;
    const update = result => {
      if (this.samples !== samples) return;
      for (const period of periods) {
        this[period].stats.textContent = summaryText(rows[period].length, result?.[period]);
      }
    };
    for (const period of periods) {
      const list = this[period];
      for (const th of list.head.children) th.hidden = columns[th.className] === false;
      list.body.replaceChildren(...rows[period]);
      list.empty.hidden = rows[period].length > 0;
    }
    update();
    if (samples.length) void invoke("period_summary", {samples}).then(update, () => update());
  }
}

export function manualTxMode(state, preferred) {
  const plan = state?.sessionRequested;
  const dial = state?.effective?.dialHz ?? plan?.dialHz;
  const slices = plan?.slices?.filter(slice => ["FT8", "FT4"].includes(slice.mode)
    && slice.dialHz === dial && (plan.source !== "openhpsdr" || slice.offsetHz === 0));
  return (slices?.find(slice => slice.mode === preferred) ?? slices?.[0])?.mode;
}

export function cqControl(input) {
  const label = node("label", "cq-period", "CQ period ");
  const select = node("select", "");
  for (const [value, title] of [["", "Auto · quieter"], ["even", "Even"], ["odd", "Odd"]]) {
    const option = node("option", "", title);
    option.value = value;
    select.append(option);
  }
  label.append(select);
  input.after(label);
  const refresh = () => {
    label.hidden = !/^CQ(?:\s|$)/i.test(input.value.trim());
    if (label.hidden) select.value = "";
  };
  input.addEventListener("input", refresh);
  refresh();
  return () => {
    refresh();
    return select.value || undefined;
  };
}
