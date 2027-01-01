const labels = {
  CALL:"DX call", STATION_CALLSIGN:"Station callsign", MODE:"Mode", SUBMODE:"Submode",
  BAND:"Band", FREQ:"Frequency (MHz)", QSO_DATE:"Start date", TIME_ON:"Start time",
  QSO_DATE_OFF:"End date", TIME_OFF:"End time", RST_SENT:"Report sent", RST_RCVD:"Report received",
  GRIDSQUARE:"DX grid", MY_GRIDSQUARE:"My grid", OPERATOR:"Operator", COMMENT:"Comment",
  QSL_SENT:"QSL sent", QSL_RCVD:"QSL received"
};

export function changes(form, fields) {
  const patch = {};
  for (const name of Object.keys(labels)) {
    const value = form.elements[name].value;
    if (value !== (fields[name] ?? "")) patch[name] = value;
  }
  return patch;
}

export function summary({added, duplicates, skipped}, check) {
  return added + (check ? " new (check only)" : " added") + " · " + duplicates + (duplicates === 1 ? " duplicate · " : " duplicates · ") + skipped + " SWL";
}

export function installLogbook(invoke, history) {
  const el = id => document.getElementById(id);
  const log = el("qso-log"), editor = el("log-editor"), form = el("log-edit");
  const status = el("log-status"), error = el("log-error"), results = el("log-results");
  const request = (action, data = {}) => invoke("local_log", {request:{action, ...data}});
  let selected, pending = false, offset = 0, query = "";
  async function run(task) {
    if (pending) return;
    pending = true;
    status.textContent = error.textContent = "";
    const dialog = editor.open ? editor : log;
    dialog.setAttribute("inert", "");
    try { await task(); }
    catch (e) { (editor.open ? error : status).textContent = e.message || String(e); }
    finally {
      dialog.removeAttribute("inert");
      pending = false;
    }
  }

  function edit(row) {
    selected = row;
    error.textContent = "";
    el("log-fields").replaceChildren();
    for (const [name, title] of Object.entries(labels)) {
      const label = document.createElement("label");
      label.textContent = title;
      const input = document.createElement("input");
      input.name = name;
      input.value = row.fields[name] ?? "";
      if (name === "QSL_SENT") input.placeholder = "Y, N, R, Q or I";
      if (name === "QSL_RCVD") input.placeholder = "Y, N, R or I";
      label.append(input);
      el("log-fields").append(label);
    }
    const other = Object.entries(row.fields).filter(([name]) => !Object.hasOwn(labels, name));
    el("log-extra").textContent = other.map(([key,value]) => key + "  " + value).join("\n");
    el("log-extra").parentElement.hidden = !other.length;
    editor.showModal();
  }

  async function refresh() {
    const rows = await request("list", {query,offset});
    if (!rows.length && offset) { offset = 0; return refresh(); }
    results.replaceChildren();
    if (!rows.length) results.textContent = query ? "No matching contacts." : "No contacts yet.";
    for (const row of rows.slice(0,50)) {
      const f = row.fields, button = document.createElement("button");
      const date = f.QSO_DATE.replace(/(....)(..)(..)/, "$1-$2-$3");
      const time = f.TIME_ON.match(/../g).join(":");
      for (const text of [f.CALL, date + " " + time + " UTC", f.BAND, f.SUBMODE || f.MODE,
        (f.RST_SENT || "—") + " / " + (f.RST_RCVD || "—"), "QSL " + (f.QSL_RCVD || "—")]) {
        const span = document.createElement("span");
        span.textContent = text;
        button.append(span);
      }
      button.title = "Edit contact";
      button.onclick = () => edit(row);
      results.append(button);
    }
    el("log-page").textContent = rows.length ? (offset + 1) + "–" + (offset + Math.min(rows.length,50)) : "0";
    el("log-next").disabled = rows.length <= 50;
    el("log-prev").disabled = !offset;
  }

  el("open-log").onclick = () => { log.showModal(); void run(refresh); };
  el("log-close").onclick = () => log.close();
  el("log-new").onclick = () => history.openContact(null);
  el("log-contact").addEventListener("close", () => {
    if (log.open) void run(refresh);
  });
  el("log-search").onsubmit = event => {
    event.preventDefault();
    query = event.target.elements.query.value.trim();
    offset = 0;
    void run(refresh);
  };
  el("log-prev").onclick = () => run(() => { offset -= 50; return refresh(); });
  el("log-next").onclick = () => run(() => { offset += 50; return refresh(); });
  el("log-cancel").onclick = () => editor.close();
  form.onsubmit = event => {
    event.preventDefault();
    void run(async () => {
      const {id,revision,fields} = selected;
      const patch = changes(form, fields);
      if (Object.keys(patch).length) await request("edit", {id,revision,patch});
      editor.close();
      await refresh();
    });
  };
  el("log-delete").onclick = () => {
    const {id,revision,fields} = selected;
    if (!window.confirm("Delete " + fields.CALL + " on " + fields.QSO_DATE + " at " + fields.TIME_ON + " UTC from the local log?")) return;
    void run(async () => {
      await request("delete", {id,revision});
      editor.close();
      await refresh();
    });
  };
  for (const check of [true,false]) {
    el(check ? "log-check" : "log-import").onclick = () => run(async () => {
      const file = el("log-file").files[0];
      if (!file || file.size > 64 * 1024 * 1024) throw Error("Choose an ADIF file up to 64 MB.");
      let input;
      try {
        input = new TextDecoder("utf-8", {fatal:true}).decode(await file.arrayBuffer());
      } catch {
        throw Error("Could not read this file. Choose an accessible UTF-8 ADIF file.");
      }
      status.textContent = summary(await request("import", {input,check}), check);
      if (!check) {offset = 0; await refresh();}
    });
  }
  for (const action of ["export","backup"]) {
    el("log-" + action).onclick = () => run(async () => {
      const {path, substitutions} = await request(action);
      status.textContent = "Saved " + path + (substitutions ? " · Replaced non-ASCII text with ? in " + substitutions + " fields." : "");
    });
  }
}
