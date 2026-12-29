(() => {
  const key = Symbol.for("blood.desktop.context");
  const record = window[key];
  delete window[key];
  if (!record?.event || record.event.defaultPrevented) return null;
  return typeof record.link === "string" ? record.link : "";
})()
