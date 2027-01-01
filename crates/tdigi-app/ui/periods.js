const periods = ["even", "odd"];

function node(tag, className, text) {
  const n = document.createElement(tag);
  n.className = className;
  if (text != null) n.textContent = text;
  return n;
}

export function summaryText(count, stats) {
  const parts = [count + (count === 1 ? " decode" : " decodes")];
  if (stats?.newDxcc != null) parts.push(stats.newDxcc + " new DXCC");
  if (stats?.rare != null) parts.push(stats.rare + " rare");
  if (stats?.medianKm != null) {
    parts.push("Median " + (stats.approximate ? "~" : "") + stats.medianKm.toLocaleString("en-US") + " km");
  }
  return parts.join("  ·  ");
}

export class PeriodControls {
  constructor(panel, refresh) {
    this.filter = node("select", "period-filter");
    this.filter.setAttribute("aria-label", panel.pane.dataset.mode + " period");
    for (const name of ["All", "Even", "Odd"]) {
      const option = node("option", "", name);
      option.value = name.toLowerCase();
      this.filter.append(option);
    }
    this.filter.value = "all";
    this.filter.onchange = () => {
      panel.rows.scrollTop = 0;
      refresh();
    };
    panel.engine.after(this.filter);
    const header = node("div", "period-stats");
    header.title = "New DXCC counts first appearances in this pane. Rare counts distinct entities in each period from the February 2026 CQ-PA top ten. Median uses known distances only.";
    for (const period of periods) {
      const group = node("span", "");
      this[period] = node("span", "");
      group.append(node("strong", "", period.toUpperCase()), this[period]);
      header.append(group);
    }
    panel.rows.before(header);
  }

  render(visible, invoke) {
    const samples = visible.filter(row => row.period).map(({period, dxInfo}) => ({
      period, prefix: dxInfo?.prefix, distanceKm: dxInfo?.distanceKm, approximate: !!dxInfo?.approximate
    }));
    const key = JSON.stringify(samples);
    if (key !== this.key) {
      this.key = key;
      const update = result => {
        if (this.key !== key) return;
        for (const period of periods) {
          const count = samples.filter(s => s.period === period).length;
          this[period].textContent = summaryText(count, result?.[period]);
        }
      };
      update();
      if (samples.length) void invoke("period_summary", {samples}).then(update, () => update());
    }
    const period = this.filter.value;
    return period === "all" ? visible : visible.filter(row => row.period === period);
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
