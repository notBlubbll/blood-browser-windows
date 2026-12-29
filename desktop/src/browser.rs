use crate::{
    engine::Engine,
    surface::{self, Surface},
};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde_json::{json, Value};
use std::{collections::HashMap, env, fs, path::PathBuf};

pub fn data_url(html: &str) -> String {
    format!(
        "data:text/html;charset=utf-8;base64,{}",
        STANDARD.encode(html)
    )
}
pub fn home() -> String {
    data_url(include_str!("home.html"))
}

pub fn destination(text: &str) -> Option<String> {
    let s = text.trim();
    if s.is_empty() || s == "blood://newtab" {
        return Some(home());
    }
    if s == "about:blank" {
        return Some(s.into());
    }
    if let Some((scheme, rest)) = s.split_once(':') {
        let host_port = (scheme.contains('.') || scheme.eq_ignore_ascii_case("localhost"))
            && rest.split('/').next()?.parse::<u16>().is_ok();
        if !host_port
            && !scheme.contains(char::is_whitespace)
            && !scheme.starts_with('[')
            && !matches!(scheme.to_ascii_lowercase().as_str(), "http" | "https")
        {
            return None;
        }
    }
    let candidate = if s.contains("://") {
        s.to_owned()
    } else if s.contains('@') {
        return None;
    } else if !s.contains(char::is_whitespace)
        && (s.starts_with("localhost") || s.starts_with('[') || s.contains('.'))
    {
        format!("https://{s}")
    } else {
        let mut u = url::Url::parse("https://duckduckgo.com/").unwrap();
        u.query_pairs_mut().append_pair("q", s);
        return Some(u.into());
    };
    let u = url::Url::parse(&candidate).ok()?;
    (matches!(u.scheme(), "http" | "https")
        && u.has_host()
        && u.username().is_empty()
        && u.password().is_none())
    .then(|| u.into())
}

#[derive(Default)]
pub struct Tab {
    pub id: String,
    pub sid: String,
    pub url: String,
    pub title: String,
    pub loading: bool,
    pub can_back: bool,
    pub can_forward: bool,
    pub error: String,
}

enum Request {
    Attach(String),
    Foreground,
    Context(String, u64),
    History(String, i64),
    NavigationState(String),
    Copy,
    Check,
}

pub struct Browser {
    pub engine: Engine,
    pub tabs: Vec<Tab>,
    pub active: usize,
    pub address: String,
    pub editing: bool,
    pub size: [usize; 2],
    pub dpi: u32,
    resize_in_flight: Option<(u64, [usize; 2], u32)>,
    pub pixels: Option<surface::Bitmap>,
    pub damage: Option<[i64; 3]>,
    // Only the Blood UI host requests desktop gutters and scroll events.
    pub bar_metrics: Option<(u32, u32, bool)>,
    pub scrollbars: Option<Value>,
    last_shared: Option<u64>,
    incremental: bool,
    pub clipboard: Option<String>,
    pub context_link: Option<String>,
    context_generation: u64,
    foreground: Option<String>,
    pub closed: bool,
    pub direct: bool,
    pub frames: u64,
    pub fatal: String,
    pub history: Vec<String>,
    pub bookmarks: Vec<String>,
    pub check: Value,
    start: String,
    pending: HashMap<u64, Request>,
    surface: Option<Surface>,
}

fn store() -> Option<PathBuf> {
    Some(PathBuf::from(env::var_os("LOCALAPPDATA")?).join("BloodDesktop/bookmarks.json"))
}

impl Browser {
    pub fn new(start: String, wake: impl Fn() + Send + 'static) -> Self {
        let bookmarks = store()
            .and_then(|p| fs::read(p).ok())
            .and_then(|v| serde_json::from_slice(&v).ok())
            .unwrap_or_default();
        Self {
            engine: Engine::launch(wake),
            tabs: vec![],
            active: 0,
            address: String::new(),
            editing: false,
            size: [1080, 640],
            dpi: 96,
            resize_in_flight: None,
            pixels: None,
            damage: None,
            bar_metrics: None,
            scrollbars: None,
            last_shared: None,
            incremental: env::var_os("BLOOD_DESKTOP_FULL_FRAMES").is_none(),
            clipboard: None,
            context_link: None,
            context_generation: 0,
            foreground: None,
            closed: false,
            direct: false,
            frames: 0,
            fatal: String::new(),
            history: vec![],
            bookmarks,
            check: Value::Null,
            start,
            pending: HashMap::new(),
            surface: None,
        }
    }
    pub fn tab(&self) -> Option<&Tab> {
        self.tabs.get(self.active)
    }
    pub fn current(&self) -> String {
        self.tab().map(|t| t.url.clone()).unwrap_or_default()
    }
    pub fn command(&mut self, method: &str, params: Value) -> u64 {
        let Some(t) = self.tabs.get(self.active) else {
            return 0;
        };
        if t.sid.is_empty() {
            return 0;
        }
        self.engine.send(&t.sid, method, params)
    }
    pub fn new_tab(&mut self, url: &str) {
        let id = self
            .engine
            .send("", "Target.createTarget", json!({"url":url}));
        self.pending.insert(id, Request::Foreground);
    }
    pub fn background_tab(&mut self, url: &str) {
        if let Some(url) = web_link(url) {
            self.engine.send(
                "",
                "Target.createTarget",
                json!({"url":url,"background":true}),
            );
        }
    }
    // Blood dispatches contextmenu on right down. Observe that actual event
    // through release so preventDefault in a later page handler is respected.
    pub fn watch_context(&mut self) {
        self.cancel_context();
        self.command(
            "Runtime.evaluate",
            json!({"expression":include_str!("context-down.js")}),
        );
    }
    pub fn finish_context(&mut self) {
        let Some(t) = self.tab() else { return };
        let session = t.sid.clone();
        let id = self.command(
            "Runtime.evaluate",
            json!({
                "expression":include_str!("context-up.js"), "returnByValue":true
            }),
        );
        if id != 0 {
            self.pending
                .insert(id, Request::Context(session, self.context_generation));
        }
    }
    pub fn cancel_context(&mut self) {
        self.context_generation = self.context_generation.wrapping_add(1);
        self.context_link = None;
    }
    pub fn close(&mut self, index: usize) {
        if let Some(t) = self.tabs.get(index) {
            self.engine
                .send("", "Target.closeTarget", json!({"targetId":t.id}));
        }
    }
    pub fn go(&mut self, url: &str) {
        self.cancel_context();
        self.editing = false;
        if let Some(t) = self.tabs.get_mut(self.active) {
            t.error.clear();
            t.loading = true;
        }
        self.command("Page.navigate", json!({"url":url}));
    }
    pub fn history_move(&mut self, delta: i64) {
        let id = self.command("Page.getNavigationHistory", json!({}));
        if id != 0 {
            self.pending.insert(
                id,
                Request::History(self.tabs[self.active].sid.clone(), delta),
            );
        }
    }
    fn refresh_navigation(&mut self, session: &str) {
        let id = self
            .engine
            .send(session, "Page.getNavigationHistory", json!({}));
        self.pending
            .insert(id, Request::NavigationState(session.into()));
    }
    pub fn copy(&mut self) {
        let id=self.command("Runtime.evaluate",json!({"expression":"(()=>{const e=document.activeElement;return e && typeof e.selectionStart==='number' ? e.value.slice(e.selectionStart,e.selectionEnd) : String(getSelection())})()","returnByValue":true}));
        if id != 0 {
            self.pending.insert(id, Request::Copy);
        }
    }
    pub fn evaluate_check(&mut self, expr: &str) {
        let id = self.command(
            "Runtime.evaluate",
            json!({"expression":expr,"returnByValue":true}),
        );
        if id != 0 {
            self.pending.insert(id, Request::Check);
        }
    }
    pub fn star(&mut self) {
        let u = self.current();
        if !is_web(&u) {
            return;
        }
        if let Some(i) = self.bookmarks.iter().position(|v| v == &u) {
            self.bookmarks.remove(i);
        } else {
            self.bookmarks.insert(0, u);
        }
        if let Some(path) = store() {
            let save = fs::create_dir_all(path.parent().unwrap())
                .and_then(|_| fs::write(path, serde_json::to_vec_pretty(&self.bookmarks)?));
            if let Err(e) = save {
                self.warn(&format!("Could not save bookmarks: {e}"))
            }
        }
    }
    pub fn resize(&mut self, size: [usize; 2], dpi: u32) {
        let dpi = render_dpi(size, dpi);
        if self.size != size || self.dpi != dpi {
            self.size = size;
            self.dpi = dpi;
            // A busy renderer may still be laying out the previous viewport.
            // Keep only the newest target so frame ACKs don't queue behind
            // the entire mouse trail.
            if self.resize_in_flight.is_none() {
                self.apply_size();
            }
        }
    }
    fn apply_size(&mut self) {
        let [width, height] = self.size;
        let mut metrics = json!({"width":width,"height":height,
            "deviceScaleFactor":self.dpi as f64 / 96.0,"mobile":false});
        if let Some((normal, thin, overlay)) = self.bar_metrics {
            metrics["bloodScrollbarWidth"] = json!(normal);
            metrics["bloodScrollbarThin"] = json!(thin);
            metrics["bloodOverlay"] = json!(overlay);
        }
        let id = self.command("Emulation.setDeviceMetricsOverride", metrics);
        self.resize_in_flight = (id != 0).then_some((id, self.size, self.dpi));
    }
    pub fn activate(&mut self, i: usize) {
        if i >= self.tabs.len() {
            return;
        }
        self.cancel_context();
        if self.tab().is_some_and(|t| !t.sid.is_empty()) {
            self.command("Page.stopScreencast", json!({}));
        }
        self.active = i;
        // A late reply from the previous activation must not drive this tab.
        self.resize_in_flight = None;
        self.editing = false;
        self.address = self.current();
        self.pixels = None;
        self.damage = None;
        self.last_shared = None;
        self.scrollbars = Some(Value::Null);
        self.surface = None;
        self.direct = false;
        if self.tabs[i].sid.is_empty() {
            return;
        }
        self.engine.send(
            "",
            "Target.activateTarget",
            json!({"targetId":self.tabs[i].id}),
        );
        self.apply_size();
        self.surface = Surface::new();
        let key = self
            .surface
            .as_ref()
            .map(|s| s.key.clone())
            .unwrap_or_default();
        self.command(
            "Page.startScreencast",
            json!({"format":"png","maxFramesInFlight":1,"bloodSurface":key,
                   "bloodIncremental":self.incremental,"bloodSnapScroll":true,
                   "bloodScrollbars":self.bar_metrics.is_some()}),
        );
    }
    pub fn warn(&mut self, msg: &str) {
        if let Some(t) = self.tabs.get_mut(self.active) {
            t.error = msg.into();
            t.loading = false;
        } else {
            self.fatal = msg.into();
        }
    }
    fn location(&mut self, i: usize, u: &str) {
        if u.is_empty() {
            return;
        }
        let url = if u.starts_with("data:") && u == home() {
            "blood://newtab"
        } else {
            u
        };
        let tab = &mut self.tabs[i];
        if tab.url != url {
            tab.url = url.into();
            if is_web(url) {
                self.history.retain(|v| v != url);
                self.history.insert(0, url.into());
                self.history.truncate(200);
            }
        }
        if i == self.active && !self.editing {
            self.address = url.into();
        }
    }
    fn event(&mut self, mut v: Value) {
        let p = &v["params"];
        let sid = v["sessionId"].as_str().unwrap_or("");
        let tab = self
            .tabs
            .iter()
            .position(|t| !sid.is_empty() && t.sid == sid);
        let method = v["method"].as_str().unwrap_or("");
        if let Some(id) = v["id"].as_u64() {
            if let Some((request, sent, dpi)) = self.resize_in_flight {
                if request == id {
                    self.resize_in_flight = None;
                    if sent != self.size || dpi != self.dpi {
                        self.apply_size();
                    }
                }
            }
            let reply = &v["result"];
            let pending = self.pending.remove(&id);
            if let Some(msg) = v["error"]["message"]
                .as_str()
                .or_else(|| reply["errorText"].as_str())
                .filter(|s| !s.is_empty())
            {
                if sid.is_empty() || tab == Some(self.active) {
                    self.warn(msg)
                }
                return;
            }
            match pending {
                Some(Request::Foreground) => {
                    if let Some(id) = reply["targetId"].as_str() {
                        if let Some(i) = self.tabs.iter().position(|t| t.id == id) {
                            if self.active != i {
                                self.activate(i);
                            }
                        } else {
                            self.foreground = Some(id.to_owned());
                        }
                    }
                }
                Some(Request::Context(session, generation)) => {
                    if generation == self.context_generation
                        && self.tab().is_some_and(|t| t.sid == session)
                    {
                        if let Some(value) = reply["result"]["value"].as_str() {
                            self.context_link = Some(web_link(value).unwrap_or_default());
                        }
                    }
                }
                Some(Request::Attach(target)) => {
                    if let Some(i) = self.tabs.iter().position(|t| t.id == target) {
                        let Some(session) = reply["sessionId"].as_str() else {
                            return;
                        };
                        self.tabs[i].sid = session.into();
                        self.engine.send(session, "Page.enable", json!({}));
                        self.refresh_navigation(session);
                        if self.active == i {
                            self.activate(i);
                        }
                    }
                }
                Some(Request::NavigationState(session)) => {
                    if let Some(t) = self.tabs.iter_mut().find(|t| t.sid == session) {
                        let at = reply["currentIndex"].as_u64().unwrap_or(0) as usize;
                        t.can_back = at > 0;
                        t.can_forward = reply["entries"].get(at.saturating_add(1)).is_some();
                    }
                }
                Some(Request::History(session, delta)) => {
                    let at = reply["currentIndex"].as_i64().unwrap_or(0) + delta;
                    if let Some(entry) = reply["entries"].get(at as usize) {
                        self.engine.send(
                            &session,
                            "Page.navigateToHistoryEntry",
                            json!({"entryId":entry["id"]}),
                        );
                    }
                }
                Some(Request::Copy) => {
                    if let Some(text) = reply["result"]["value"].as_str() {
                        self.clipboard = Some(text.to_owned());
                    }
                }
                Some(Request::Check) => self.check = reply["result"]["value"].clone(),
                None => {}
            }
            return;
        }
        match method {
            "Desktop.ready" => {
                self.engine.send(
                    "",
                    "Target.setDiscoverTargets",
                    json!({"discover":true,"filter":[{"type":"page"}]}),
                );
                self.new_tab(&self.start.clone());
            }
            "Desktop.error" => {
                self.fatal = v["message"].as_str().unwrap_or("Engine stopped").into()
            }
            "Target.targetCreated" | "Target.targetInfoChanged" => {
                let info = &p["targetInfo"];
                if info["type"] != "page" {
                    return;
                }
                let Some(id) = info["targetId"].as_str() else {
                    return;
                };
                let i = if let Some(i) = self.tabs.iter().position(|t| t.id == id) {
                    i
                } else {
                    if method != "Target.targetCreated" {
                        return;
                    }
                    let request = self.engine.send(
                        "",
                        "Target.attachToTarget",
                        json!({"targetId":id,"flatten":true}),
                    );
                    self.pending.insert(request, Request::Attach(id.to_owned()));
                    let i = self.tabs.len();
                    self.tabs.push(Tab {
                        id: id.into(),
                        ..Tab::default()
                    });
                    // Detached pages (including engine middle-click popups)
                    // stay in the background. Explicit new-tab requests select
                    // their target by ID regardless of reply/event ordering.
                    if self.foreground.as_deref() == Some(id) {
                        self.foreground = None;
                        self.activate(i);
                    } else if i == 0 || info["openerId"].is_string() {
                        self.activate(i);
                    }
                    i
                };
                self.location(i, info["url"].as_str().unwrap_or(""));
                self.tabs[i].title = info["title"]
                    .as_str()
                    .unwrap_or("")
                    .chars()
                    .take(128)
                    .collect();
            }
            "Target.targetDestroyed" => {
                if let Some(i) = self.tabs.iter().position(|t| t.id == p["targetId"]) {
                    self.tabs.remove(i);
                    if self.tabs.is_empty() {
                        self.closed = true;
                    } else if self.active == i {
                        self.surface = None;
                        self.activate(i.min(self.tabs.len() - 1));
                    } else if self.active > i {
                        self.active -= 1;
                    }
                }
            }
            "Blood.scrollbars" if tab == Some(self.active) => {
                self.scrollbars = Some(v["params"].take());
            }
            "Blood.frame" | "Page.screencastFrame" => {
                if tab == Some(self.active) {
                    let raw = method == "Blood.frame";
                    if raw
                        && self.surface.as_ref().map(|s| s.key.as_str())
                            != p["bloodSurface"].as_str()
                    {
                        return;
                    }
                    let image = if raw {
                        self.surface.as_ref().and_then(|s| s.image(p))
                    } else {
                        surface::png_frame(p)
                    };
                    if let Some(image) = image {
                        // Never carry GPU content across a surface activation,
                        // a PNG fallback, or a discontinuity in frame delivery.
                        let number = raw.then(|| p["sessionId"].as_u64()).flatten();
                        let next = self.last_shared.and_then(|id| id.checked_add(1));
                        self.last_shared = number;
                        self.damage = if self.incremental && raw && number == next {
                            match (
                                p["firstRow"].as_i64(),
                                p["rowCount"].as_i64(),
                                p["scrollRows"].as_i64(),
                            ) {
                                (Some(y), Some(n), Some(d)) => Some([y, n, d]),
                                _ => None,
                            }
                        } else {
                            None
                        };
                        self.pixels = Some(image);
                        self.direct = raw;
                        self.frames += 1;
                        if raw {
                            // Keep the shared pixels stable until read_frame.
                            return;
                        }
                    } else {
                        self.warn("Invalid browser frame");
                    }
                }
                self.engine.send(
                    sid,
                    "Page.screencastFrameAck",
                    json!({"sessionId":p["sessionId"]}),
                );
            }
            _ => {
                if let Some(i) = tab {
                    match method {
                        "Page.frameNavigated" if p["frame"]["parentId"].is_null() => {
                            self.location(i, p["frame"]["url"].as_str().unwrap_or(""));
                            self.refresh_navigation(sid);
                        }
                        "Page.navigatedWithinDocument" => self.refresh_navigation(sid),
                        "Page.frameStartedLoading" => self.tabs[i].loading = true,
                        "Page.frameStoppedLoading" | "Page.loadEventFired" => {
                            self.tabs[i].loading = false
                        }
                        "Inspector.targetCrashed" => {
                            self.tabs[i].error =
                                "Page process stopped. Close this tab and open a new one.".into()
                        }
                        "Page.javascriptDialogOpening" => {
                            self.engine.send(
                                sid,
                                "Page.handleJavaScriptDialog",
                                json!({"accept":false}),
                            );
                        }
                        _ => {}
                    }
                }
            }
        }
    }
    /// Copy exactly once into the shell's staging buffer. Activation drops
    /// both the mapping and its pending frame when it stops the old cast.
    pub fn read_frame<T>(&mut self, copy: impl FnOnce([usize; 2], &[u8]) -> T) -> Option<T> {
        let frame = self.pixels.as_mut()?;
        let size = frame.size;
        match frame.pixels.take()? {
            surface::Pixels::Png(bytes) => Some(copy(size, &bytes)),
            surface::Pixels::Shared { session_id } => {
                let result = self
                    .surface
                    .as_ref()?
                    .read(size[0] * size[1] * 4, |bytes| copy(size, bytes));
                self.command("Page.screencastFrameAck", json!({"sessionId":session_id}));
                Some(result)
            }
        }
    }
    pub fn drain(&mut self) -> bool {
        let mut changed = false;
        for _ in 0..256 {
            let Ok(v) = self.engine.events.try_recv() else {
                break;
            };
            // Mouse movement, screencast ACKs and viewport changes return
            // empty replies. Process them without rebuilding the entire UI.
            changed |= v.get("method").is_some_and(|m| m != "Page.frameResized")
                || v.get("error").is_some()
                || v["result"].get("errorText").is_some()
                || v["id"]
                    .as_u64()
                    .is_some_and(|id| self.pending.contains_key(&id));
            self.event(v);
        }
        changed
    }
}

// Keep CSS coordinates stable. Only lower the raster scale when the requested
// physical bitmap would exceed the shared surface's per-axis limit.
fn render_dpi([w, h]: [usize; 2], dpi: u32) -> u32 {
    dpi.max(96)
        .min((surface::LIMIT * 96 / w.max(h).max(1)) as u32)
}

pub fn is_web(u: &str) -> bool {
    u.starts_with("http://") || u.starts_with("https://")
}

fn web_link(url: &str) -> Option<String> {
    if url.len() > 16384 || !is_web(url) {
        return None;
    }
    destination(url).filter(|url| is_web(url))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn monitor_scale_fits_the_surface() {
        assert_eq!(render_dpi([1120, 674], 101), 101);
        assert_eq!(render_dpi([1920, 1080], 192), 192);
        assert_eq!(render_dpi([3200, 1800], 144), 122);
        assert_eq!(render_dpi([1200, 4096], 192), 96);
    }
    #[test]
    fn addresses_and_queries() {
        assert_eq!(
            destination("example.org").as_deref(),
            Some("https://example.org/")
        );
        assert_eq!(
            destination("http://example.org:8080/a").as_deref(),
            Some("http://example.org:8080/a")
        );
        assert_eq!(
            destination("rust & blood").as_deref(),
            Some("https://duckduckgo.com/?q=rust+%26+blood")
        );
        assert_eq!(destination("blood://newtab"), Some(home()));
    }
    #[test]
    fn refuse_credentials_and_unsupported_addresses() {
        for s in [
            "https://user:pass@example.org",
            "file:///test",
            "javascript:void(0)",
            "Data:text/plain,hello",
            "mailto:person@example.com",
            "user:pass@localhost",
            "ftp://example.org",
        ] {
            assert!(destination(s).is_none());
        }
    }
}
