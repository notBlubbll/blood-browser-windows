(() => {
  const key = Symbol.for("blood.desktop.context");
  const record = {};
  window[key] = record;
  window.addEventListener("contextmenu", event => {
    if (event.isTrusted && event.button === 2) {
      record.event = event;
      record.link = event.target?.closest?.("a[href],area[href]")?.href;
    }
  }, {capture: true, once: true});
})()
