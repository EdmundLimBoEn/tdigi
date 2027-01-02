export function cwChoices(container, slices, change, disabled = false) {
  container.hidden = !slices.length;
  const controls = document.createDocumentFragment();
  for (const slice of slices) {
    const label = document.createElement("label");
    label.textContent = slice.name + " decoder ";
    const select = document.createElement("select");
    for (const engine of ["Native", "Vail"]) {
      const option = document.createElement("option");
      option.textContent = engine;
      option.value = engine.toLowerCase();
      select.append(option);
    }
    let current = slice.decoder === "vail" ? "vail" : "native";
    select.value = current;
    select.disabled = disabled;
    select.onchange = async () => {
      select.disabled = true;
      if (await change(slice.name, select.value)) current = select.value;
      else select.value = current;
      select.disabled = false;
    };
    label.append(select);
    controls.append(label);
  }
  const hint = document.createElement("span");
  hint.textContent = "Vail works better on weak or hand-sent CW and uses more CPU.";
  controls.append(hint);
  container.replaceChildren(controls);
}
