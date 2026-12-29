// Embedder bindings for the pinned devtools_app entrypoint. This module runs
// only in the inspector, never in the inspected page.
const channel = window.chrome.webview;
const send = message => channel.postMessage(message);
const dispatch = message => globalThis.InspectorFrontendAPI.dispatchMessage(message);
const requests = new Map();
let sequence = 1000000000;
let highlightGeneration = 0;
let selectionGeneration = 0;
let ready = false;
const deferred = [];
const deferredCommands = new Set(['!console', '!pick', '!inspect', '!hover', '!cancel', '!side']);
const DOCK_SIDES = new Set(['right', 'bottom']);
let dockController = null;
let pendingHostSide = null;
let applyingSide = false;
let initializingDock = false;
let userChosenSide = null;
let userSideSent = false;
let dockHandshakeComplete = false;
function request(method, params) {
  const id = ++sequence;
  return new Promise(resolve => {
    requests.set(id, resolve);
    send(JSON.stringify({id, method, params}));
  });
}

function hide() {
  highlightGeneration++;
  send('!hide');
}

async function highlight(params, revision = ++highlightGeneration) {
  const {nodeId, backendNodeId, objectId} = params;
  const box = await request('DOM.getBoxModel', {nodeId, backendNodeId, objectId});
  if (revision !== highlightGeneration) return;
  const quad = box?.model?.border;
  if (quad?.length !== 8 || !quad.every(Number.isFinite)) return hide();
  send(`!box ${quad[0]} ${quad[1]} ${quad[4]} ${quad[5]}`);
}

async function locate(x, y, select) {
  if (select) {
    // Explicit picker clicks have their own generation: hover, highlight and
    // hide only invalidate highlights, not a pending selection.
    const revision = ++selectionGeneration;
    hide();
    const hit = await request('DOM.getNodeForLocation', {x, y});
    if (revision !== selectionGeneration) return;
    hide();
    send('!off');
    if (hit?.backendNodeId) {
      globalThis.InspectorFrontendAPI.showPanel('elements');
      dispatch({method: 'Overlay.inspectNodeRequested', params: {backendNodeId: hit.backendNodeId}});
    } else {
      dispatch({method: 'Overlay.inspectModeCanceled', params: {}});
    }
    return;
  }
  const revision = ++highlightGeneration;
  const hit = await request('DOM.getNodeForLocation', {x, y});
  if (revision !== highlightGeneration) return;
  if (hit?.nodeId) {
    await highlight({nodeId: hit.nodeId}, revision);
  } else {
    hide();
  }
}

function backend(raw) {
  const {id, method, params = {}, sessionId} = JSON.parse(raw);
  if (!sessionId) {
    switch (method) {
      case 'Overlay.setInspectMode':
        if (params.mode === 'none') selectionGeneration++;
        hide();
        send(params.mode === 'none' ? '!off' : '!pick');
        break;
      case 'Overlay.highlightNode':
        void highlight(params);
        break;
      case 'Overlay.hideHighlight':
        hide();
        break;
      // Device mode is disabled; never let a stray request resize the page.
      case 'Emulation.setDeviceMetricsOverride':
        break;
      default:
        return send(raw);
    }
    queueMicrotask(() => dispatch({id, result: {}}));
  } else send(raw);
}

function currentDockSide() {
  if (dockController) {
    const side = dockController.dockSide();
    if (DOCK_SIDES.has(side)) return side;
  }
  return document.body.classList.contains('bottom') ? 'bottom' : 'right';
}

function applyDockSide(side) {
  if (!DOCK_SIDES.has(side)) return false;
  if (!dockController) {
    pendingHostSide = side;
    return false;
  }
  applyingSide = true;
  try {
    // Use the native DockController so its body class, settings, events and
    // toolbar close button stay in step with the selected side.
    dockController.setDockSide(side);
  } finally {
    applyingSide = false;
  }
  return true;
}

function markDockReady() {
  if (dockHandshakeComplete) return;
  dockHandshakeComplete = true;
  document.documentElement.dataset.bloodDockReady = 'true';
}

function receiveHostSide(side) {
  if (!DOCK_SIDES.has(side)) return;
  if (userChosenSide) {
    // An actual pre-ready (or pre-handshake) user choice wins over the host's
    // initial side; send it now instead of quietly reverting to the host side.
    const chosen = userChosenSide;
    if (!userSideSent) {
      send(`!dock ${chosen}`);
      userSideSent = true;
    }
    if (dockController && dockController.dockSide() !== chosen) {
      applyDockSide(chosen);
    }
    userChosenSide = null;
    userSideSent = false;
    markDockReady();
    return;
  }
  if (!applyDockSide(side)) return;
  markDockReady();
}

function filterDockMenu(menu) {
  for (const button of menu.querySelectorAll('devtools-button')) {
    const jslog = button.getAttribute('jslog') || '';
    const label = button.getAttribute('aria-label') || button.getAttribute('title') || '';
    if (jslog.includes('current-dock-state-undock') ||
        jslog.includes('current-dock-state-left') ||
        button.iconName === 'dock-window' || button.iconName === 'dock-left' ||
        label === 'Undock into separate window' || label === 'Dock to left') {
      // Upstream renders four choices; this host only has right and bottom.
      button.remove();
    }
  }
}

function installDockMenuFilter(UI) {
  // The menu lives in a Widget shadow root, so document selectors and a
  // document MutationObserver never see it. Intercept the upstream menu's
  // show() and filter only the freshly built context menu element.
  const {SoftContextMenu} = UI.SoftContextMenu;
  const originalShow = SoftContextMenu.prototype.show;
  SoftContextMenu.prototype.show = function (...args) {
    const result = originalShow.apply(this, args);
    const element = this.contextMenuElement;
    if (element) {
      for (const menu of element.querySelectorAll('.location-menu')) filterDockMenu(menu);
    }
    return result;
  };
}

async function installElementsSelectionGuard() {
  const Elements = await import('./panels/elements/elements.js');
  const {DOMTreeWidget} = Elements.DOMTreeWidget;
  const originalPerformUpdate = DOMTreeWidget.prototype.performUpdate;
  const migrating = new WeakSet();
  DOMTreeWidget.prototype.performUpdate = function () {
    if (!migrating.has(this)) {
      const selected = this.selectedDOMNode();
      const model = selected && selected.domModel ? selected.domModel() : null;
      // A DOM.getDocument refresh can replace DOMModel's node objects while the
      // tree still holds the previous instance. Rebinding it by node id keeps
      // the selected element instead of letting #ne() fall back to <body>.
      const current = model && model.nodeForId ? model.nodeForId(selected.id) : null;
      if (current && current !== selected) {
        migrating.add(this);
        try {
          this.selectDOMNode(current, false);
          const ancestors = [];
          for (let node = current.parentNode; node; node = node.parentNode) ancestors.push(node);
          for (const ancestor of ancestors.reverse()) this.setNodeExpanded(ancestor, true);
        } finally {
          migrating.delete(this);
        }
        return;
      }
    }
    return originalPerformUpdate.call(this);
  };
}

async function installDock() {
  const Root = await import('./core/root/root.js');
  // The URL keeps can_dock=true so MainImpl enables DockController.canDock(),
  // the dock-side menu and the toolbar close button. This separate condition
  // also enables the AdvancedApp device-mode view, which splits the pane with
  // an inspected-page placeholder; keep the single tools view instead.
  Root.Runtime.conditions.canDock = () => false;
  const UI = await import('./ui/legacy/legacy.js');
  const {DockController, DockState} = UI.DockController;
  const originalSetDockSide = DockController.prototype.setDockSide;
  DockController.prototype.setDockSide = function (side) {
    // Left and undocked are not supported by the host; adapt them to the
    // permitted right and bottom choices.
    if (side !== DockState.BOTTOM) side = DockState.RIGHT;
    const result = originalSetDockSide.call(this, side);
    const last = this.lastDockStateSetting;
    if (last && !DOCK_SIDES.has(last.get())) {
      last.set(side === DockState.BOTTOM ? DockState.RIGHT : DockState.BOTTOM);
    }
    return result;
  };
  DockController.prototype.toggleDockSide = function () {
    this.setDockSide(this.dockSide() === DockState.RIGHT ? DockState.BOTTOM : DockState.RIGHT);
  };
  const originalInitialize = DockController.prototype.initialize;
  DockController.prototype.initialize = function () {
    // The initial setDockSide() from initialize() is the startup default, not a
    // user choice; the host's !side preference must be allowed to supersede it.
    initializingDock = true;
    try {
      return originalInitialize.call(this);
    } finally {
      initializingDock = false;
    }
  };
  const originalInstance = DockController.instance;
  DockController.instance = function (options) {
    const instance = originalInstance.call(this, options);
    if (instance !== dockController) {
      dockController = instance;
      if (pendingHostSide) {
        const side = pendingHostSide;
        pendingHostSide = null;
        receiveHostSide(side);
      }
    }
    return instance;
  };
  installDockMenuFilter(UI);
  await installElementsSelectionGuard();
}

function command(data) {
  const [action, x, y] = data.split(' ');
  switch (action) {
    case '!console':
      hide();
      globalThis.InspectorFrontendAPI.showPanel('console');
      break;
    case '!pick':
      hide();
      globalThis.InspectorFrontendAPI.enterInspectElementMode();
      break;
    case '!inspect': case '!hover':
      void locate(+x, +y, action === '!inspect');
      break;
    case '!cancel':
      selectionGeneration++;
      hide();
      send('!off');
      dispatch({method: 'Overlay.inspectModeCanceled', params: {}});
      break;
    case '!hide': hide(); break;
    case '!side':
      receiveHostSide(x);
      break;
  }
}

function receive({data}) {
  if (data.startsWith('!')) {
    if (!ready && deferredCommands.has(data.split(' ', 1)[0])) {
      deferred.push(data);
      return;
    }
    command(data);
    return;
  }
  const message = JSON.parse(data);
  const resolve = requests.get(message.id);
  if (resolve) {
    requests.delete(message.id);
    resolve(message.result);
    return;
  }
  if (message.method === 'DOM.documentUpdated' || message.method === 'Page.frameNavigated') {
    selectionGeneration++;
    hide();
  }
  dispatch(message);
}

async function boot() {
  const Host = await import('./core/host/host.js');
  const host = Host.InspectorFrontendHost.InspectorFrontendHostInstance;
  // Keep the upstream implementation of preferences, platform and UI
  // services. Select SDK.MainConnection instead of the hosted stub transport.
  host.isHostedMode = () => false;
  host.sendMessageToBackend = backend;
  host.connectionReady = () => {};
  // DockController reports only a boolean through setIsDocked; the side is the
  // controller's already-updated current state. Initial host preference (!side)
  // is applied quietly so it cannot echo back and restart the boot cycle.
  host.setIsDocked = (isDocked, callback) => {
    const side = currentDockSide();
    if (!applyingSide && DOCK_SIDES.has(side)) {
      if (initializingDock) {
        // Startup default from DockController.initialize(); wait for host !side.
      } else if (!dockHandshakeComplete) {
        // A real user choice before the handshake: remember and send it as soon
        // as the frontend is ready (or prefer it over the host's initial side).
        userChosenSide = side;
        if (ready) {
          send(`!dock ${side}`);
          userSideSent = true;
        } else {
          userSideSent = false;
        }
      } else if (ready && isDocked) {
        send(`!dock ${side}`);
      }
    }
    setTimeout(() => {
      if (typeof callback === 'function') callback();
    }, 0);
  };
  // MainImpl._initializeTarget calls readyForTest after early initialization
  // creates the main target, awaits primaryPageTarget and sets up the UI.
  host.readyForTest = () => {
    if (ready) return;
    ready = true;
    send('!ready');
    for (const data of deferred.splice(0)) command(data);
  };
  host.closeWindow = () => send('!close');
  host.inspectedURLChanged = url => send('!title ' + (url.startsWith('data:') ?
    'Blood Browser' : url.slice(0, 180).replace(/[\r\n]/g, '')));
  channel.addEventListener('message', receive);
  addEventListener('keydown', event => {
    if (event.key === 'F12' || (event.ctrlKey && event.shiftKey && event.code === 'KeyI')) {
      event.preventDefault();
      event.stopImmediatePropagation();
      send('!close');
    }
  }, true);
  await installDock();
  await import('./entrypoints/devtools_app/devtools_app.js');
}
boot().catch(error => send('!error ' + String(error)));
