use crate::{
    engine::Engine,
    surface::{self, PreviewUpdate, Scroll, ScrollPreview, Surface},
};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    env, fs,
    path::PathBuf,
    time::{Duration, Instant},
};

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

/// Chromium drives tab throbbers from `BrowserView::UpdateLoadingAnimations`
/// with a repeating timer of `kAnimationUpdateInterval = 30 ms`. Quantizing
/// the packed phase clock to the same steps makes the Blood UI repaint the
/// spinner on Chromium's cadence instead of on every poll.
const LOADING_ANIMATION_INTERVAL_MS: u64 = 30;

/// Floor an elapsed millisecond count to the throbber's 30 ms cadence, clamped
/// to the range that fits beside the two low phase bits.
fn quantize_loading_elapsed(elapsed_ms: u128) -> u64 {
    let max = u64::MAX >> 2;
    let elapsed = elapsed_ms.min(u128::from(max)) as u64;
    elapsed - elapsed % LOADING_ANIMATION_INTERVAL_MS
}

/// Per-tab navigation phase. It occupies the low two bits of
/// [`Tab::loading_phase`].
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum LoadingPhase {
    #[default]
    Idle = 0,
    /// A navigation was requested or started (`Page.frameStartedLoading`) but
    /// no top-level document has committed yet.
    Waiting = 1,
    /// The top-level document committed (`Page.frameNavigated`) and has not
    /// fired `Page.frameStoppedLoading`/`Page.loadEventFired` yet.
    Loading = 2,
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
    /// Navigation phase. `loading` always mirrors `phase != Idle`; the toolbar
    /// and status text keep reading `loading`, while per-tab indicators read
    /// `loading_phase`.
    phase: LoadingPhase,
    /// Monotonic time the current phase began (packed into `loading_phase`).
    phase_started: Option<Instant>,
    /// Monotonic time the current navigation began. Kept across Waiting ->
    /// Loading so elapsed time never goes backwards within one navigation.
    navigation_started: Option<Instant>,
    /// Identifies the current navigation request so a late reply from a
    /// superseded one cannot disturb the newer navigation.
    navigation: u64,
    /// Top-level frame id, learned from `Page.getFrameTree` and
    /// `Page.frameNavigated`. Subframe loading events are ignored.
    main_frame: Option<String>,
    /// Whether the current navigation has produced a top-level loading event;
    /// used to tell an accepted navigation from a no-op one.
    loading_started: bool,
    /// Set while a `Page.stopLoading` request is outstanding.
    stop_requested: bool,
}

impl Tab {
    /// Packed loading state: bits 0-1 are 0 idle, 1 waiting, 2 loading; the
    /// remaining bits are elapsed milliseconds in the current phase, quantized
    /// to Chromium's 30 ms throbber cadence. Elapsed time comes from
    /// `std::time::Instant`, so it is monotonic and never jumps backwards;
    /// idle is always exactly 0.
    pub fn loading_phase(&self) -> u64 {
        if self.phase == LoadingPhase::Idle {
            return 0;
        }
        let elapsed = self
            .phase_started
            .or(self.navigation_started)
            .map(|start| start.elapsed().as_millis())
            .unwrap_or(0);
        (quantize_loading_elapsed(elapsed) << 2) | self.phase as u64
    }

    /// A navigation was requested (`Page.navigate`, `Page.reload` or a history
    /// entry). Returns the new navigation generation.
    fn begin_navigation(&mut self) -> u64 {
        let now = Instant::now();
        self.navigation = self.navigation.wrapping_add(1);
        self.navigation_started = Some(now);
        self.phase = LoadingPhase::Waiting;
        self.phase_started = Some(now);
        self.loading = true;
        self.loading_started = false;
        self.stop_requested = false;
        self.error.clear();
        self.navigation
    }

    fn finish_loading(&mut self) {
        self.phase = LoadingPhase::Idle;
        self.phase_started = None;
        self.navigation_started = None;
        self.loading = false;
        self.loading_started = false;
    }

    /// Whether `frame_id` belongs to the top-level document.
    fn is_main_frame(&self, frame_id: Option<&str>) -> bool {
        match (self.main_frame.as_deref(), frame_id) {
            (Some(main), Some(id)) => main == id,
            // Until the top frame id is known, accept what arrives.
            _ => true,
        }
    }

    /// Top-level `Page.frameStartedLoading`: the request is provisional and
    /// waiting for a response/commit. Repeating it for the same navigation
    /// keeps the monotonic phase clock.
    fn frame_started_loading(&mut self, frame_id: Option<&str>) {
        if !self.is_main_frame(frame_id) {
            return;
        }
        self.loading_started = true;
        if self.phase == LoadingPhase::Waiting {
            return;
        }
        let now = Instant::now();
        self.navigation_started = Some(now);
        self.phase = LoadingPhase::Waiting;
        self.phase_started = Some(now);
        self.loading = true;
    }

    fn frame_stopped_loading(&mut self, frame_id: Option<&str>) {
        if self.is_main_frame(frame_id) && self.phase != LoadingPhase::Idle {
            self.finish_loading();
        }
    }

    /// Top-level `Page.frameNavigated`: the document committed, so loading
    /// moves to phase 2. It also proves loading began when
    /// `frameStartedLoading` was missed (for example after an attach).
    fn frame_navigated(&mut self, frame_id: Option<&str>) {
        if let Some(id) = frame_id {
            self.main_frame = Some(id.to_owned());
        }
        self.loading_started = true;
        if self.phase != LoadingPhase::Loading {
            let now = Instant::now();
            if self.navigation_started.is_none() {
                self.navigation_started = Some(now);
            }
            self.phase = LoadingPhase::Loading;
            self.phase_started = Some(now);
        }
        self.loading = true;
        self.error.clear();
    }

    /// Same-document navigations emit no frame loading events. They complete a
    /// waiting request immediately, but do not end a real document load.
    fn navigated_within_document(&mut self) {
        if self.phase == LoadingPhase::Waiting {
            self.finish_loading();
        }
    }

    /// The navigation command was accepted without ever emitting a loading
    /// event (for example a reload blocked by `beforeunload`, or a no-op
    /// history traversal). Clear only the optimistic waiting state.
    fn abandon_waiting(&mut self) {
        if self.phase == LoadingPhase::Waiting && !self.loading_started {
            self.finish_loading();
        }
    }

    fn load_event_fired(&mut self) {
        if self.phase != LoadingPhase::Idle {
            self.finish_loading();
        }
    }

    /// A failed navigation or crashed page ends loading and records the error.
    fn failed(&mut self, message: &str) {
        self.error = message.to_owned();
        self.finish_loading();
    }

    /// `Page.stopLoading` was requested. It is consumed by the stop reply and
    /// by an aborted navigation reply so a user cancellation never shows
    /// `net::ERR_ABORTED` as an error.
    fn request_stop(&mut self) {
        self.stop_requested = true;
    }

    fn stopped(&mut self) {
        self.stop_requested = false;
        if self.phase != LoadingPhase::Idle {
            self.finish_loading();
        }
    }

    fn set_main_frame(&mut self, frame_id: &str) {
        if !frame_id.is_empty() {
            self.main_frame = Some(frame_id.to_owned());
        }
    }
}

enum Request {
    Attach(String),
    Foreground,
    Context(String, u64),
    History(String, i64),
    NavigationState(String),
    FrameTree(String),
    /// An explicit navigation command, tagged with the tab's navigation generation.
    Navigate(u64),
    /// `Page.stopLoading`, tagged with the tab's navigation generation.
    Stop(u64),
    Copy,
    Check,
    /// Page cursor query tagged with its tab session and cursor generation.
    Cursor(String, u64),
    /// Advisory `Blood.setRefreshRate` command. Its reply does not change page
    /// state and its failure does not surface as a page error.
    RefreshRate,
}

/// Route a failed command reply to the tab that owns it. Returns true when
/// the error belongs to the active tab and should go through `Browser::warn`.
///
/// A navigation error can arrive after the user switched tabs: it must finish
/// that tab's Waiting/Loading phase even while another tab is active, and a
/// reply from a superseded navigation must leave the newer one alone.
fn apply_reply_error(
    tabs: &mut [Tab],
    active: usize,
    tab: Option<usize>,
    pending: &Option<Request>,
    message: &str,
    browser_level: bool,
) -> bool {
    if let Some(Request::Navigate(generation)) | Some(Request::Stop(generation)) = pending {
        if tab.is_some_and(|i| tabs[i].navigation != *generation) {
            return false;
        }
    }
    let Some(i) = tab else {
        return browser_level;
    };
    match pending {
        Some(Request::Navigate(_)) => {
            // Stopping a pending navigation makes Blood answer Page.navigate
            // with net::ERR_ABORTED. That is a user cancellation, not an error.
            if message == "net::ERR_ABORTED" && tabs[i].stop_requested {
                tabs[i].stopped();
            } else {
                tabs[i].failed(message);
            }
            false
        }
        Some(Request::Stop(_)) => {
            tabs[i].failed(message);
            false
        }
        _ if i == active => true,
        _ => false,
    }
}

// Cap page cursor queries to 50 Hz (within the 30-60 Hz UI budget).
const CURSOR_INTERVAL: Duration = Duration::from_millis(20);
// Scrolling can change the element under a stationary pointer. Wait for this
// much wheel idle time before re-sampling once, instead of querying per frame.
const CURSOR_REFRESH_DELAY: Duration = Duration::from_millis(80);

/// Page cursor state for the active tab. At most one Runtime.evaluate is in
/// flight; rapid pointer moves overwrite a single latest pending position.
#[derive(Default)]
struct CursorState {
    code: u64,
    generation: u64,
    in_flight: Option<u64>,
    pending: Option<(f32, f32)>,
    last_requested: Option<(f32, f32)>,
    last_sent: Option<Instant>,
    last_position: Option<(f32, f32)>,
    /// A page mouse button is held. Chromium freezes the cursor for the
    /// duration of a drag capture, so no cursor JavaScript is queried until
    /// the final button is released.
    captured: bool,
    /// Trailing-edge deadline for a stationary cursor refresh after scrolling.
    /// Reset by each wheel event so a scroll burst produces one lookup.
    refresh_due: Option<Instant>,
}

impl CursorState {
    /// Latest position that may be queried now, or None while a request is in
    /// flight, a drag is captured, the position was already requested, or the
    /// rate limit applies.
    fn ready(&self, now: Instant) -> Option<(f32, f32)> {
        if self.captured || self.in_flight.is_some() {
            return None;
        }
        let pos = self.pending?;
        if self.last_requested == Some(pos) {
            return None;
        }
        if self
            .last_sent
            .is_some_and(|last| now.saturating_duration_since(last) < CURSOR_INTERVAL)
        {
            return None;
        }
        Some(pos)
    }

    /// Record a hover move. Repeating the same point is not a new sample, and
    /// moves during a drag capture only update the remembered position. A real
    /// move cancels a deferred scroll refresh and may query immediately.
    fn moved(&mut self, x: f32, y: f32) {
        let pos = (x, y);
        let same = self.last_position == Some(pos);
        self.last_position = Some(pos);
        if self.captured {
            return;
        }
        if !same {
            self.refresh_due = None;
        }
        if same && (self.pending == Some(pos) || self.last_requested == Some(pos)) {
            return;
        }
        self.pending = Some(pos);
    }

    /// Start a drag capture: drop any queued hover sample and suppress new
    /// cursor queries until release. Any reply still in flight belongs to the
    /// hover before the capture and is ignored.
    fn capture(&mut self) {
        if self.captured {
            return;
        }
        self.captured = true;
        self.pending = None;
        self.refresh_due = None;
        self.generation = self.generation.wrapping_add(1);
        self.in_flight = None;
    }

    /// Finish a drag capture at (x, y). The release point is queried once even
    /// if it equals the last hover sample, because the page may have changed
    /// while the button was held. Returns whether capture was active.
    fn release(&mut self, x: f32, y: f32) -> bool {
        if !self.captured {
            return false;
        }
        self.captured = false;
        self.last_position = Some((x, y));
        self.pending = Some((x, y));
        self.refresh_due = None;
        // Drop any reply that was issued before the capture ended.
        self.generation = self.generation.wrapping_add(1);
        self.in_flight = None;
        self.last_requested = None;
        true
    }

    fn sent(&mut self, id: u64, pos: (f32, f32), now: Instant) {
        self.in_flight = Some(id);
        self.pending = None;
        self.last_requested = Some(pos);
        self.last_sent = Some(now);
    }

    /// Finish the in-flight request. Replies for anything else are ignored so
    /// a late answer from an older position, tab or navigation cannot apply.
    fn finish(&mut self, id: u64, code: u64) {
        if self.in_flight == Some(id) {
            self.in_flight = None;
            self.code = code;
            if self.pending == self.last_requested {
                self.pending = None;
            }
        }
    }

    fn failed(&mut self, id: u64) {
        if self.in_flight == Some(id) {
            self.in_flight = None;
            self.code = 0;
            if self.pending == self.last_requested {
                self.pending = None;
            }
        }
    }

    fn leave(&mut self) {
        self.code = 0;
        self.generation = self.generation.wrapping_add(1);
        self.in_flight = None;
        self.pending = None;
        self.last_requested = None;
        self.last_sent = None;
        self.last_position = None;
        self.captured = false;
        self.refresh_due = None;
    }

    /// Drop the current sample and any in-flight reply but keep the last
    /// pointer position so a navigation/load event can re-query it.
    fn invalidate(&mut self) {
        self.code = 0;
        self.generation = self.generation.wrapping_add(1);
        self.in_flight = None;
        self.pending = None;
        self.last_requested = None;
        self.last_sent = None;
        self.refresh_due = None;
    }

    /// A document navigation invalidates the old page's cursor and reply, then
    /// re-queries the same pointer position only if it was still over the page.
    fn navigate(&mut self) {
        self.invalidate();
        self.pending = self.last_position;
    }

    /// Scrolling moved the page under the pointer. Reset a trailing-edge
    /// refresh deadline instead of querying per frame; a real pointer move
    /// cancels the deadline and queries immediately.
    fn scrolled(&mut self, x: f32, y: f32, now: Instant) {
        if self.captured {
            return;
        }
        self.last_position = Some((x, y));
        self.pending = None;
        self.refresh_due = Some(now + CURSOR_REFRESH_DELAY);
    }

    /// Promote a settled scroll refresh to a pending sample. Wait for any
    /// actual in-flight lookup to finish so continuous scrolling never raises
    /// the number of outstanding cursor evaluations above one.
    fn tick(&mut self, now: Instant) {
        let Some(due) = self.refresh_due else {
            return;
        };
        if self.captured || now < due || self.in_flight.is_some() {
            return;
        }
        self.refresh_due = None;
        let Some(pos) = self.last_position else {
            return;
        };
        // The page moved since the last sample, so the same coordinates must
        // be queried again even though they deduplicate normal mouse moves.
        self.last_requested = None;
        self.pending = Some(pos);
    }
}

/// Last top-level CSS cursor keyword, skipping any `url(...)` entries. CSS
/// custom cursors use the trailing keyword as their fallback; without one the
/// result is empty and renders as the default arrow.
fn cursor_keyword(value: &str) -> String {
    let mut segments = Vec::new();
    let mut start = 0usize;
    let mut depth = 0usize;
    let mut quote: Option<u8> = None;
    let mut escaped = false;
    for (i, &byte) in value.as_bytes().iter().enumerate() {
        if let Some(q) = quote {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == q {
                quote = None;
            }
            continue;
        }
        match byte {
            b'\'' | b'"' => quote = Some(byte),
            b'(' => depth += 1,
            b')' => depth = depth.saturating_sub(1),
            b',' if depth == 0 => {
                segments.push(&value[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    segments.push(&value[start..]);
    for segment in segments.iter().rev() {
        let keyword = segment.trim().to_ascii_lowercase();
        if keyword.is_empty() || keyword.starts_with("url(") {
            continue;
        }
        return keyword;
    }
    String::new()
}

/// Map a CSS cursor keyword (or an image cursor's keyword fallback) to the
/// shell's Chromium-style cursor code. Unsupported keywords are the arrow.
fn cursor_code(value: &str) -> u64 {
    match cursor_keyword(value).as_str() {
        "text" | "vertical-text" => 1,
        "pointer" => 2,
        "ew-resize" | "e-resize" | "w-resize" | "col-resize" => 3,
        "ns-resize" | "n-resize" | "s-resize" | "row-resize" => 4,
        "crosshair" => 5,
        "wait" => 6,
        "not-allowed" | "no-drop" => 7,
        "move" | "all-scroll" => 8,
        "nwse-resize" | "nw-resize" | "se-resize" => 9,
        "nesw-resize" | "ne-resize" | "sw-resize" => 10,
        "help" => 11,
        "progress" => 12,
        // auto, default, none, unknown keywords and empty values.
        _ => 0,
    }
}

/// The page is only read, never modified: no script is installed. The
/// try/catch keeps a missing DOM helper or a detached document from raising a
/// page exception; the result is then the default arrow.
fn cursor_expression(x: f32, y: f32) -> String {
    let x = if x.is_finite() {
        x.clamp(-100000.0, 100000.0)
    } else {
        0.0
    };
    let y = if y.is_finite() {
        y.clamp(-100000.0, 100000.0)
    } else {
        0.0
    };
    format!(
        "(()=>{{try{{const e=document.elementFromPoint({x:.2},{y:.2});return e?getComputedStyle(e).cursor:''}}catch(_){{return ''}}}})()"
    )
}

/// Parse optional `scrollTopRows`/`scrollBottomRows`. Missing fields default
/// to 0; malformed values reject the metadata so the frame falls back to a
/// complete read from the shared mapping.
pub fn parse_scroll(params: &Value) -> Option<Scroll> {
    let top_rows = optional_rows(params, "scrollTopRows")?;
    let bottom_rows = optional_rows(params, "scrollBottomRows")?;
    Some(Scroll {
        top_rows,
        bottom_rows,
    })
}

fn optional_rows(params: &Value, key: &str) -> Option<usize> {
    match params.get(key) {
        None | Some(Value::Null) => Some(0),
        Some(v) => v
            .as_u64()
            .filter(|n| *n <= surface::LIMIT as u64)
            .and_then(|n| usize::try_from(n).ok()),
    }
}

/// Damage metadata for a raw `Blood.frame`. Anything malformed or
/// non-consecutive returns `None`, which makes the compositor read the whole
/// authoritative frame from shared memory.
pub fn frame_damage(
    params: &Value,
    incremental: bool,
    raw: bool,
    last_shared: Option<u64>,
    frame_id: Option<u64>,
) -> Option<([i64; 3], Scroll)> {
    if !incremental || !raw {
        return None;
    }
    if frame_id != last_shared.and_then(|id| id.checked_add(1)) {
        return None;
    }
    let first = params["firstRow"].as_i64()?;
    let count = params["rowCount"].as_i64()?;
    let shift = params["scrollRows"].as_i64()?;
    let scroll = parse_scroll(params)?;
    Some(([first, count, shift], scroll))
}

/// Parse `Blood.scrollPreview` relative to the current authoritative frame.
/// Rejected previews return `PreviewUpdate::Clear` so any earlier preview is
/// withdrawn instead of left on screen.
pub fn parse_preview(
    params: &Value,
    base_frame_id: u64,
    surface_key: Option<&str>,
    allowed: bool,
) -> PreviewUpdate {
    if !allowed
        || base_frame_id == 0
        || params["baseFrameId"].as_u64() != Some(base_frame_id)
    {
        return PreviewUpdate::Clear;
    }
    if let Some(surface) = params.get("bloodSurface").filter(|v| !v.is_null()) {
        if surface.as_str() != surface_key {
            return PreviewUpdate::Clear;
        }
    }
    let Some(scroll_rows) = params["scrollRows"].as_i64() else {
        return PreviewUpdate::Clear;
    };
    if scroll_rows == 0 {
        return PreviewUpdate::Clear;
    }
    let Some(top_rows) = optional_rows(params, "scrollTopRows") else {
        return PreviewUpdate::Clear;
    };
    let Some(bottom_rows) = optional_rows(params, "scrollBottomRows") else {
        return PreviewUpdate::Clear;
    };
    PreviewUpdate::Apply(ScrollPreview {
        base_frame_id,
        scroll_rows,
        top_rows,
        bottom_rows,
    })
}

/// The next positive display refresh rate in millihertz, or `None` when the
/// observation is unknown (0) or unchanged.
fn next_refresh_millihz(current: u32, observed: u32) -> Option<u32> {
    (observed != 0 && observed != current).then_some(observed)
}

fn refresh_rate_params(millihz: u32) -> Value {
    json!({"bloodRefreshMilliHz": millihz})
}

/// `Page.startScreencast` parameters. `bloodRefreshMilliHz` is optional and
/// only carried once the shell has reported a real monitor rate.
fn screencast_params(
    refresh_millihz: u32,
    surface: &str,
    incremental: bool,
    scrollbars: bool,
) -> Value {
    let mut params = json!({
        "format": "png",
        "maxFramesInFlight": 1,
        "bloodSurface": surface,
        "bloodIncremental": incremental,
        "bloodSnapScroll": true,
        "bloodScrollbars": scrollbars,
    });
    if refresh_millihz != 0 {
        params["bloodRefreshMilliHz"] = json!(refresh_millihz);
    }
    params
}

/// Replies that are advisory: neither their success nor their failure may
/// force a Blood UI repaint or surface as a page error.
fn advisory_request(request: Option<&Request>) -> bool {
    matches!(
        request,
        Some(Request::Cursor(..)) | Some(Request::RefreshRate)
    )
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
    /// Current display refresh rate in millihertz; 0 means not yet known, in
    /// which case `Page.startScreencast` omits the optional parameter.
    refresh_millihz: u32,
    pub pixels: Option<surface::Bitmap>,
    pub damage: Option<[i64; 3]>,
    /// Stationary rows certified by the current `Blood.frame`.
    pub scroll: Scroll,
    /// Latest `Blood.scrollPreview` that the compositor should apply/clear.
    pub scroll_preview: Option<PreviewUpdate>,
    /// Ask the controller to drop previews and force the next frame to be a
    /// complete authoritative upload.
    pub reset_compositor: bool,
    /// Engine `sessionId` of the current shared-memory frame.
    pub frame_id: u64,
    preview_blocked: bool,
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
    cursor: CursorState,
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
            refresh_millihz: 0,
            pixels: None,
            damage: None,
            scroll: Scroll::default(),
            scroll_preview: None,
            reset_compositor: false,
            frame_id: 0,
            preview_blocked: false,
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
            cursor: CursorState::default(),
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
        let sid = t.sid.clone();
        let id = self.engine.send(&sid, method, params);
        if id == 0 {
            return 0;
        }
        match method {
            "Page.navigate" | "Page.reload" => {
                self.cursor.invalidate();
                self.block_preview();
                let generation = self.begin_navigation(self.active);
                self.pending.insert(id, Request::Navigate(generation));
            }
            "Page.stopLoading" => {
                // Blood only aborts a pending navigation here; once a document
                // has committed it emits no loading event at all. The command
                // reply is therefore the fallback that ends the UI loading
                // state (see Request::Stop handling).
                let generation = self.tabs[self.active].navigation;
                self.tabs[self.active].request_stop();
                self.pending.insert(id, Request::Stop(generation));
            }
            _ => {}
        }
        id
    }
    /// Drop any pending/live scroll preview and require the next frame to be
    /// a complete authoritative read. Used when the base frame stops being
    /// valid: navigation, tab activation or viewport change.
    fn block_preview(&mut self) {
        self.scroll_preview = None;
        self.preview_blocked = true;
        self.reset_compositor = true;
    }
    fn begin_navigation(&mut self, index: usize) -> u64 {
        let Some(t) = self.tabs.get_mut(index) else {
            return 0;
        };
        t.begin_navigation()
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
    /// Reorder tabs in this window without touching sessions, targets, or the
    /// active tab's surface/frame. `to` is the tab's final index (clamped).
    /// Target events stay addressed by target ID/session, so events arriving
    /// after the move still resolve to the moved tab at its new index.
    pub fn move_tab(&mut self, from: usize, to: usize) {
        reorder_tabs(&mut self.tabs, &mut self.active, from, to);
    }
    pub fn go(&mut self, url: &str) {
        self.cancel_context();
        self.cursor.invalidate();
        self.editing = false;
        // `command` marks the tab Waiting once Page.navigate is actually sent,
        // so a tab without a session cannot get stuck loading.
        self.command("Page.navigate", json!({"url":url}));
    }
    /// Reload the active tab. `command` tracks the Page.reload request so the
    /// tab enters Waiting until the top-level frame commits or fails.
    pub fn reload(&mut self) {
        self.command("Page.reload", json!({}));
    }
    /// Stop loading the active tab. Blood cancels a pending navigation with
    /// Page.stopLoading; if the document already committed, the command reply
    /// still returns the tab to idle.
    pub fn stop_loading(&mut self) {
        self.command("Page.stopLoading", json!({}));
    }
    pub fn history_move(&mut self, delta: i64) {
        self.cursor.invalidate();
        self.block_preview();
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
    fn refresh_frame_tree(&mut self, session: &str) {
        let id = self.engine.send(session, "Page.getFrameTree", json!({}));
        self.pending.insert(id, Request::FrameTree(session.into()));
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
    /// Pointer moved to (x, y) in page CSS pixels. The CSS cursor at that
    /// point is queried over CDP Runtime.evaluate, coalescing rapid moves to
    /// one request in flight plus the latest position at up to 50 Hz.
    /// Repeating the same position or moving during a drag capture does not
    /// schedule another query.
    pub fn cursor_move(&mut self, x: f32, y: f32) {
        if !x.is_finite() || !y.is_finite() {
            return;
        }
        self.cursor.moved(x, y);
        self.pump_cursor(Instant::now());
    }
    /// A page mouse button was pressed. Keep tracking the pointer position
    /// without querying the page until [`Browser::cursor_release`].
    pub fn cursor_capture(&mut self) {
        self.cursor.capture();
    }
    /// The last page mouse button was released at (x, y). Query that point
    /// once so the cursor reflects the element under the release, even if it
    /// equals the last hover position.
    pub fn cursor_release(&mut self, x: f32, y: f32) {
        if !x.is_finite() || !y.is_finite() {
            return;
        }
        if self.cursor.release(x, y) {
            self.pump_cursor(Instant::now());
        }
    }
    /// Pointer left the page. Restore the arrow immediately and ignore any
    /// pending or in-flight cursor sample.
    pub fn cursor_leave(&mut self) {
        self.cursor.leave();
    }
    /// A wheel event scrolled the page by (x, y). Schedule one trailing-edge
    /// cursor lookup after the scroll burst settles; full repaints scroll the
    /// same way, so this does not depend on damage metadata.
    pub fn cursor_scrolled(&mut self, x: f32, y: f32) {
        if !x.is_finite() || !y.is_finite() {
            return;
        }
        self.cursor.scrolled(x, y, Instant::now());
    }
    /// Current page cursor code:
    /// 0 arrow/default/auto, 1 text, 2 pointer, 3 WE, 4 NS, 5 cross, 6 wait,
    /// 7 not-allowed, 8 move, 9 NWSE, 10 NESW, 11 help, 12 progress.
    pub fn page_cursor(&self) -> u64 {
        self.cursor.code
    }
    /// Current display refresh rate in millihertz (0 while unknown).
    pub fn refresh_millihz(&self) -> u32 {
        self.refresh_millihz
    }
    /// Adopt a newly observed monitor refresh rate. The value is remembered
    /// for future `Page.startScreencast` calls on any tab and, when the active
    /// tab already has a session, the engine is told once with
    /// `Blood.setRefreshRate`. Unchanged or unknown (0) observations do
    /// nothing and request no repaint.
    pub fn set_refresh_millihz(&mut self, observed: u32) -> bool {
        let Some(rate) = next_refresh_millihz(self.refresh_millihz(), observed) else {
            return false;
        };
        self.refresh_millihz = rate;
        let id = self.command("Blood.setRefreshRate", refresh_rate_params(rate));
        if id != 0 {
            self.pending.insert(id, Request::RefreshRate);
        }
        true
    }
    fn pump_cursor(&mut self, now: Instant) {
        self.cursor.tick(now);
        let Some(pos) = self.cursor.ready(now) else { return };
        let Some(tab) = self.tabs.get(self.active) else { return };
        if tab.sid.is_empty() {
            return;
        }
        let session = tab.sid.clone();
        let generation = self.cursor.generation;
        let id = self.command(
            "Runtime.evaluate",
            json!({
                "expression": cursor_expression(pos.0, pos.1),
                "returnByValue": true,
            }),
        );
        if id != 0 {
            self.cursor.sent(id, pos, now);
            self.pending
                .insert(id, Request::Cursor(session, generation));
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
            self.block_preview();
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
        self.cursor.leave();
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
        self.frame_id = 0;
        self.scroll = Scroll::default();
        self.scroll_preview = None;
        self.preview_blocked = true;
        self.reset_compositor = true;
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
        // The current monitor rate travels with every new cast so it persists
        // across tab switches; later changes use Blood.setRefreshRate.
        self.command(
            "Page.startScreencast",
            screencast_params(
                self.refresh_millihz,
                &key,
                self.incremental,
                self.bar_metrics.is_some(),
            ),
        );
    }
    pub fn warn(&mut self, msg: &str) {
        if let Some(t) = self.tabs.get_mut(self.active) {
            t.failed(msg);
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
                if matches!(&pending, Some(Request::Cursor(..))) {
                    // The cursor is advisory: a destroyed execution context or
                    // navigation race must not surface as a page error.
                    self.cursor.failed(id);
                } else if matches!(&pending, Some(Request::RefreshRate)) {
                    // The refresh rate is advisory too: an engine that does not
                    // implement Blood.setRefreshRate must not show an error.
                } else if apply_reply_error(
                    &mut self.tabs,
                    self.active,
                    tab,
                    &pending,
                    msg,
                    sid.is_empty(),
                ) {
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
                        self.refresh_frame_tree(session);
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
                        let id = self.engine.send(
                            &session,
                            "Page.navigateToHistoryEntry",
                            json!({"entryId":entry["id"]}),
                        );
                        if id != 0 {
                            if let Some(i) = self.tabs.iter().position(|t| t.sid == session) {
                                let generation = self.begin_navigation(i);
                                self.pending.insert(id, Request::Navigate(generation));
                            }
                        }
                    }
                }
                Some(Request::FrameTree(session)) => {
                    if let Some(t) = self.tabs.iter_mut().find(|t| t.sid == session) {
                        if let Some(id) = reply["frameTree"]["frame"]["id"].as_str() {
                            t.set_main_frame(id);
                        }
                    }
                }
                Some(Request::Navigate(generation)) => {
                    // Accepted navigation: the Page loading events drive the
                    // rest. Never revive the phase here: a fast or cached page
                    // may already have emitted its final frameStoppedLoading.
                    // If the reply arrives while still optimistically waiting
                    // and no top-level loading event ever started, the request
                    // was a no-op (e.g. beforeunload blocked a reload).
                    if let Some(i) = tab {
                        if self.tabs[i].navigation == generation {
                            self.tabs[i].abandon_waiting();
                        }
                    }
                }
                Some(Request::Stop(generation)) => {
                    if let Some(i) = tab {
                        if self.tabs[i].navigation == generation {
                            self.tabs[i].stopped();
                        }
                    }
                }
                Some(Request::Copy) => {
                    if let Some(text) = reply["result"]["value"].as_str() {
                        self.clipboard = Some(text.to_owned());
                    }
                }
                Some(Request::Check) => self.check = reply["result"]["value"].clone(),
                Some(Request::Cursor(session, generation)) => {
                    if generation == self.cursor.generation
                        && self.tab().is_some_and(|t| t.sid == session)
                    {
                        let code =
                            cursor_code(reply["result"]["value"].as_str().unwrap_or(""));
                        self.cursor.finish(id, code);
                    } else if self.cursor.in_flight == Some(id) {
                        self.cursor.finish(id, 0);
                    }
                }
                Some(Request::RefreshRate) => {}
                None => {}
            }
            return;
        }
        if tab == Some(self.active) {
            match method {
                "Page.frameNavigated" if p["frame"]["parentId"].is_null() => {
                    self.cursor.navigate();
                    self.block_preview();
                }
                "Page.navigatedWithinDocument" => {
                    self.cursor.navigate();
                    self.block_preview();
                }
                "Page.loadEventFired" => self.cursor.navigate(),
                "Page.frameStartedLoading" => {
                    if self
                        .tab()
                        .is_some_and(|t| t.is_main_frame(p["frameId"].as_str()))
                    {
                        self.block_preview();
                    }
                }
                "Inspector.targetCrashed" => {
                    self.cursor.leave();
                    self.block_preview();
                }
                _ => {}
            }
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
            "Blood.scrollPreview" if tab == Some(self.active) => {
                // Authoritative offset from the engine before it paints the
                // next frame. Never derived from raw wheel events here.
                let allowed = self.incremental
                    && self.direct
                    && !self.preview_blocked
                    && self.frames > 0
                    && self.resize_in_flight.is_none()
                    && self.pixels.is_some();
                let update = {
                    let surface_key = self.surface.as_ref().map(|s| s.key.as_str());
                    parse_preview(p, self.frame_id, surface_key, allowed)
                };
                self.scroll_preview = Some(update);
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
                        let damage = frame_damage(
                            p,
                            self.incremental,
                            raw,
                            self.last_shared,
                            number,
                        );
                        self.last_shared = number;
                        self.frame_id = number.unwrap_or(0);
                        self.damage = damage.map(|(damage, scroll)| {
                            self.scroll = scroll;
                            damage
                        });
                        if damage.is_none() {
                            self.scroll = Scroll::default();
                        }
                        // A new authoritative frame always supersedes a preview.
                        self.scroll_preview = None;
                        self.preview_blocked = false;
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
                    // Blood emits frameStartedLoading/frameStoppedLoading for
                    // every frame in the page, with only a frameId (no
                    // loaderId), so Tab filters them to the top-level frame.
                    // There is no Page-domain navigation failure event: a
                    // browser-initiated failure arrives as Page.navigate's
                    // result.errorText (handled above via warn), and a
                    // renderer-initiated failure only emits
                    // Page.frameStoppedLoading (cdp_nav.blood nav_failed).
                    // Network.loadingFailed would need Network.enable, which
                    // this controller does not issue.
                    match method {
                        "Page.frameNavigated" if p["frame"]["parentId"].is_null() => {
                            self.tabs[i].frame_navigated(p["frame"]["id"].as_str());
                            self.location(i, p["frame"]["url"].as_str().unwrap_or(""));
                            self.refresh_navigation(sid);
                        }
                        "Page.navigatedWithinDocument" => {
                            self.tabs[i].navigated_within_document();
                            self.refresh_navigation(sid);
                        }
                        "Page.frameStartedLoading" => {
                            self.tabs[i].frame_started_loading(p["frameId"].as_str());
                        }
                        "Page.frameStoppedLoading" => {
                            self.tabs[i].frame_stopped_loading(p["frameId"].as_str());
                        }
                        "Page.loadEventFired" => self.tabs[i].load_event_fired(),
                        "Inspector.targetCrashed" => self.tabs[i].failed(
                            "Page process stopped. Close this tab and open a new one.",
                        ),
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
    /// Drain available engine events in order. A certified preview is left in
    /// `scroll_preview` when no newer frame is queued yet so the shell can
    /// present it immediately; when an authoritative frame is already queued,
    /// it is processed in the same batch and supersedes the preview. Raw
    /// shared frames are never acknowledged here: `read_frame` copies them
    /// first and then sends `Page.screencastFrameAck`, keeping shared-memory
    /// access valid.
    pub fn drain(&mut self) -> bool {
        let mut changed = false;
        for _ in 0..256 {
            let Ok(v) = self.engine.events.try_recv() else {
                break;
            };
            let pending = v["id"].as_u64().and_then(|id| self.pending.get(&id));
            let cursor_reply = matches!(pending, Some(Request::Cursor(..)));
            let advisory = advisory_request(pending);
            let before = self.cursor.code;
            let error = v.get("error").is_some() || v["result"].get("errorText").is_some();
            // Mouse movement, screencast ACKs, refresh-rate replies and
            // viewport changes return empty replies. Process them without
            // rebuilding the entire UI.
            changed |= v.get("method").is_some_and(|m| m != "Page.frameResized")
                || (!advisory && error)
                || v["id"].as_u64().is_some_and(|id| {
                    self.pending.contains_key(&id)
                        && !advisory_request(self.pending.get(&id))
                });
            self.event(v);
            if cursor_reply {
                // Cursor samples arrive at up to 50 Hz; only rebuild the UI
                // when the reported cursor code actually changed.
                changed |= self.cursor.code != before;
            }
        }
        self.pump_cursor(Instant::now());
        changed
    }
}

// Move a tab to its final index and keep the same tab active. Returns whether
// the order changed.
fn reorder_tabs<T>(tabs: &mut Vec<T>, active: &mut usize, from: usize, to: usize) -> bool {
    let len = tabs.len();
    if from >= len {
        return false;
    }
    let to = to.min(len - 1);
    if from == to {
        return false;
    }
    let tab = tabs.remove(from);
    tabs.insert(to, tab);
    *active = if *active == from {
        to
    } else if from < *active && *active <= to {
        *active - 1
    } else if to <= *active && *active < from {
        *active + 1
    } else {
        *active
    };
    true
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
    fn reorder_keeps_active_tab_identity() {
        // Moving the active tab follows it.
        let mut tabs = vec!["a", "b", "c", "d"];
        let mut active = 2;
        assert!(reorder_tabs(&mut tabs, &mut active, 2, 0));
        assert_eq!(tabs, ["c", "a", "b", "d"]);
        assert_eq!(tabs[active], "c");
        assert!(reorder_tabs(&mut tabs, &mut active, 0, 3));
        assert_eq!(tabs, ["a", "b", "d", "c"]);
        assert_eq!(tabs[active], "c");

        // Moving another tab across the active one shifts its index.
        let mut tabs = vec!["a", "b", "c", "d"];
        let mut active = 2;
        assert!(reorder_tabs(&mut tabs, &mut active, 0, 3));
        assert_eq!(tabs, ["b", "c", "d", "a"]);
        assert_eq!(tabs[active], "c");
        assert!(reorder_tabs(&mut tabs, &mut active, 3, 0));
        assert_eq!(tabs, ["a", "b", "c", "d"]);
        assert_eq!(tabs[active], "c");

        // Moving a non-active tab within the active tab's other side is a no-op
        // for the active index.
        let mut tabs = vec!["a", "b", "c", "d"];
        let mut active = 2;
        assert!(reorder_tabs(&mut tabs, &mut active, 0, 1));
        assert_eq!(tabs, ["b", "a", "c", "d"]);
        assert_eq!(tabs[active], "c");
        assert!(reorder_tabs(&mut tabs, &mut active, 3, 2));
        assert_eq!(tabs, ["b", "a", "d", "c"]);
        assert_eq!(tabs[active], "c");
    }

    #[test]
    fn reorder_clamps_and_ignores_invalid_moves() {
        let mut tabs = vec!["a", "b", "c"];
        let mut active = 0;
        // `to` past the end means "last".
        assert!(reorder_tabs(&mut tabs, &mut active, 0, 99));
        assert_eq!(tabs, ["b", "c", "a"]);
        assert_eq!(tabs[active], "a");
        // Same position or an invalid source leaves everything untouched.
        assert!(!reorder_tabs(&mut tabs, &mut active, 2, 2));
        assert!(!reorder_tabs(&mut tabs, &mut active, 3, 0));
        assert_eq!(tabs, ["b", "c", "a"]);
        assert_eq!(active, 2);

        let mut empty: Vec<&str> = vec![];
        let mut active = 0;
        assert!(!reorder_tabs(&mut empty, &mut active, 0, 0));
        assert!(empty.is_empty());
        assert_eq!(active, 0);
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

    fn ago(millis: u64) -> std::time::Instant {
        std::time::Instant::now() - std::time::Duration::from_millis(millis)
    }

    #[test]
    fn loading_phase_packs_phase_and_elapsed_milliseconds() {
        let mut tab = Tab::default();
        assert!(!tab.loading && tab.loading_phase() == 0);

        // The request enters Waiting immediately.
        assert_eq!(tab.begin_navigation(), 1);
        assert!(tab.loading);
        assert_eq!(tab.loading_phase() & 3, 1);
        tab.phase_started = Some(ago(50));
        let elapsed = tab.loading_phase() >> 2;
        assert!(elapsed >= LOADING_ANIMATION_INTERVAL_MS);
        assert_eq!(elapsed % LOADING_ANIMATION_INTERVAL_MS, 0);

        // frameStartedLoading stays in Waiting (provisional) and keeps the
        // monotonic clock of the navigation/phase.
        let navigation_start = tab.navigation_started.unwrap();
        let phase_start = tab.phase_started.unwrap();
        tab.frame_started_loading(Some("main"));
        assert!(tab.loading);
        assert_eq!(tab.loading_phase() & 3, 1);
        assert_eq!(tab.navigation_started, Some(navigation_start));
        assert_eq!(tab.phase_started, Some(phase_start));

        // The top-level commit moves to Loading and restarts that phase clock
        // while the navigation clock keeps running.
        tab.frame_navigated(Some("main"));
        assert!(tab.loading);
        assert_eq!(tab.loading_phase() & 3, 2);
        assert_eq!(tab.navigation_started, Some(navigation_start));
        tab.phase_started = Some(ago(40));
        let before = tab.loading_phase();
        // A repeated commit must not reset the monotonic phase clock.
        tab.frame_navigated(Some("main"));
        let after = tab.loading_phase();
        assert_eq!(after & 3, 2);
        assert!(after >> 2 >= before >> 2);
        assert!(before >> 2 >= LOADING_ANIMATION_INTERVAL_MS);
        assert_eq!((after >> 2) % LOADING_ANIMATION_INTERVAL_MS, 0);

        tab.load_event_fired();
        assert!(!tab.loading && tab.loading_phase() == 0);

        // A new navigation gets its own generation and fresh clock.
        assert_eq!(tab.begin_navigation(), 2);
        assert_eq!(tab.loading_phase() & 3, 1);
        assert!(tab.navigation_started.unwrap() >= navigation_start);
        assert!(tab.phase_started.unwrap() > phase_start);
    }

    #[test]
    fn loading_phase_quantizes_to_chromium_30ms_cadence() {
        assert_eq!(LOADING_ANIMATION_INTERVAL_MS, 30);
        let max = u64::MAX >> 2;
        let clamped = max - max % LOADING_ANIMATION_INTERVAL_MS;
        for (elapsed, expected) in [
            (0u128, 0u64),
            (1, 0),
            (29, 0),
            (30, 30),
            (59, 30),
            (60, 60),
            (89, 60),
            (90, 90),
            (1000, 990),
            (u128::from(max), clamped),
            (u128::MAX, clamped),
        ] {
            assert_eq!(quantize_loading_elapsed(elapsed), expected, "{elapsed}");
        }
        // A freshly started navigation stays on tick 0 until the first
        // Chromium timer step, so consecutive polls within 30 ms are identical
        // and cannot invalidate the Blood UI scene.
        let mut tab = Tab::default();
        let _ = tab.begin_navigation();
        assert_eq!(tab.loading_phase() & 3, 1);
        assert_eq!(tab.loading_phase() >> 2, 0);
    }

    #[test]
    fn subframe_events_do_not_drive_the_tab() {
        let mut tab = Tab::default();
        tab.set_main_frame("top");
        // A subframe starting while idle must not show the tab as loading.
        tab.frame_started_loading(Some("child"));
        assert_eq!(tab.loading_phase(), 0);
        assert!(!tab.loading);

        tab.begin_navigation();
        tab.frame_started_loading(Some("child"));
        assert_eq!(tab.loading_phase() & 3, 1);
        tab.frame_started_loading(Some("top"));
        assert_eq!(tab.loading_phase() & 3, 1);
        tab.frame_navigated(Some("top"));
        assert_eq!(tab.loading_phase() & 3, 2);
        tab.frame_stopped_loading(Some("child"));
        assert_eq!(tab.loading_phase() & 3, 2);
        tab.frame_stopped_loading(Some("top"));
        assert_eq!(tab.loading_phase(), 0);
        assert!(!tab.loading);
    }

    #[test]
    fn failed_and_stopped_navigations_return_to_idle() {
        // A failure records the message and clears loading.
        let mut tab = Tab::default();
        tab.begin_navigation();
        tab.frame_started_loading(Some("top"));
        tab.failed("net::ERR_NAME_NOT_RESOLVED");
        assert_eq!(tab.error, "net::ERR_NAME_NOT_RESOLVED");
        assert!(!tab.loading && tab.loading_phase() == 0);

        // Stopping clears loading even without a frameStoppedLoading event,
        // both while waiting and after commit.
        let mut tab = Tab::default();
        tab.begin_navigation();
        tab.frame_started_loading(Some("top"));
        tab.request_stop();
        tab.stopped();
        assert!(tab.error.is_empty());
        assert!(!tab.loading && tab.loading_phase() == 0);
        tab.begin_navigation();
        tab.frame_navigated(Some("top"));
        assert_eq!(tab.loading_phase() & 3, 2);
        tab.request_stop();
        tab.stopped();
        assert!(tab.error.is_empty());
        assert!(!tab.loading && tab.loading_phase() == 0);

        // A same-document navigation completes a waiting request immediately,
        // but does not cut short a committed document load.
        let mut tab = Tab::default();
        tab.begin_navigation();
        tab.navigated_within_document();
        assert!(!tab.loading && tab.loading_phase() == 0);
        tab.begin_navigation();
        tab.abandon_waiting();
        assert!(!tab.loading && tab.loading_phase() == 0);
        tab.begin_navigation();
        tab.frame_started_loading(Some("top"));
        tab.abandon_waiting();
        assert_eq!(tab.loading_phase() & 3, 1);
        tab.frame_navigated(Some("top"));
        tab.navigated_within_document();
        assert!(tab.loading && tab.loading_phase() & 3 == 2);

        // A commit after an attach (frameStartedLoading missed) still shows
        // loading until the load/stop event arrives.
        let mut tab = Tab::default();
        tab.frame_navigated(Some("top"));
        assert!(tab.loading && tab.loading_phase() & 3 == 2);
        tab.frame_stopped_loading(Some("top"));
        assert!(!tab.loading && tab.loading_phase() == 0);
    }

    #[test]
    fn navigation_error_reply_updates_its_tab_after_tab_switch() {
        let mut tabs = vec![Tab::default(), Tab::default()];
        tabs[0].sid = "a".into();
        tabs[1].sid = "b".into();
        let generation = tabs[0].begin_navigation();
        tabs[0].frame_started_loading(Some("top"));
        assert_eq!(tabs[0].loading_phase() & 3, 1);
        // The user switches to tab 1 before tab 0's error reply arrives.
        let pending = Some(Request::Navigate(generation));
        let warn = apply_reply_error(
            &mut tabs,
            1,
            Some(0),
            &pending,
            "net::ERR_NAME_NOT_RESOLVED",
            false,
        );
        assert!(!warn);
        assert_eq!(tabs[0].error, "net::ERR_NAME_NOT_RESOLVED");
        assert!(!tabs[0].loading && tabs[0].loading_phase() == 0);
        assert!(tabs[1].error.is_empty());
        assert!(!tabs[1].loading && tabs[1].loading_phase() == 0);
    }

    #[test]
    fn stale_navigation_error_reply_does_not_clear_the_newer_navigation() {
        let mut tabs = vec![Tab::default()];
        tabs[0].sid = "a".into();
        let stale = tabs[0].begin_navigation();
        let current = tabs[0].begin_navigation();
        tabs[0].frame_started_loading(Some("top"));
        // Errors for a superseded navigation are ignored for both navigate and
        // stop replies.
        assert!(!apply_reply_error(
            &mut tabs,
            0,
            Some(0),
            &Some(Request::Navigate(stale)),
            "net::ERR_ABORTED",
            false,
        ));
        assert!(!apply_reply_error(
            &mut tabs,
            0,
            Some(0),
            &Some(Request::Stop(stale)),
            "net::ERR_ABORTED",
            false,
        ));
        assert!(tabs[0].error.is_empty());
        assert!(tabs[0].loading && tabs[0].loading_phase() & 3 == 1);
        // The current navigation still finishes and records its own error.
        assert!(!apply_reply_error(
            &mut tabs,
            0,
            Some(0),
            &Some(Request::Navigate(current)),
            "net::ERR_NAME_NOT_RESOLVED",
            false,
        ));
        assert_eq!(tabs[0].error, "net::ERR_NAME_NOT_RESOLVED");
        assert!(!tabs[0].loading && tabs[0].loading_phase() == 0);
    }

    #[test]
    fn stop_and_non_navigation_error_replies_keep_tab_routing() {
        let mut tabs = vec![Tab::default(), Tab::default()];
        // Stopping an inactive tab's pending navigation suppresses ERR_ABORTED.
        let generation = tabs[0].begin_navigation();
        tabs[0].frame_started_loading(Some("top"));
        tabs[0].request_stop();
        assert!(!apply_reply_error(
            &mut tabs,
            1,
            Some(0),
            &Some(Request::Navigate(generation)),
            "net::ERR_ABORTED",
            false,
        ));
        assert!(tabs[0].error.is_empty());
        assert!(!tabs[0].loading && tabs[0].loading_phase() == 0);
        // Non-navigation errors stay active-only; browser-level errors warn.
        tabs[0].failed("old");
        assert!(!apply_reply_error(
            &mut tabs,
            1,
            Some(0),
            &Some(Request::Copy),
            "boom",
            false,
        ));
        assert_eq!(tabs[0].error, "old");
        assert!(apply_reply_error(
            &mut tabs,
            1,
            Some(1),
            &Some(Request::Copy),
            "boom",
            false,
        ));
        assert!(apply_reply_error(
            &mut tabs,
            1,
            None,
            &None,
            "boom",
            true,
        ));
        assert!(!apply_reply_error(
            &mut tabs,
            1,
            None,
            &None,
            "boom",
            false,
        ));
    }

    #[test]
    fn cursor_keywords_map_to_shell_codes() {
        for (css, code) in [
            ("", 0),
            ("auto", 0),
            ("default", 0),
            ("none", 0),
            ("text", 1),
            ("vertical-text", 1),
            ("pointer", 2),
            ("ew-resize", 3),
            ("e-resize", 3),
            ("w-resize", 3),
            ("col-resize", 3),
            ("ns-resize", 4),
            ("n-resize", 4),
            ("s-resize", 4),
            ("row-resize", 4),
            ("crosshair", 5),
            ("wait", 6),
            ("not-allowed", 7),
            ("no-drop", 7),
            ("move", 8),
            ("all-scroll", 8),
            ("nwse-resize", 9),
            ("nw-resize", 9),
            ("se-resize", 9),
            ("nesw-resize", 10),
            ("ne-resize", 10),
            ("sw-resize", 10),
            ("help", 11),
            ("progress", 12),
            ("  Pointer  ", 2),
            ("grab", 0),
            ("zoom-in", 0),
            ("bogus", 0),
        ] {
            assert_eq!(cursor_code(css), code, "cursor {css:?}");
        }
    }

    #[test]
    fn cursor_images_fall_back_to_their_css_keyword() {
        // Custom image cursors are not drawn; only the trailing CSS keyword is.
        assert_eq!(cursor_code("url(foo.cur), pointer"), 2);
        assert_eq!(cursor_code("url(a.cur), url(b.cur) 4 4, ew-resize"), 3);
        assert_eq!(cursor_code("url(\"a,b.cur\"), text"), 1);
        assert_eq!(cursor_code("url('x),y.cur'), help"), 11);
        // A URL without a fallback keyword is the default arrow.
        assert_eq!(cursor_code("url(foo.cur)"), 0);
        assert_eq!(cursor_code("url(foo.cur) 2 2"), 0);
        assert_eq!(cursor_code("url(a.cur), url(b.cur)"), 0);
        // Invalid/unclosed parentheses still terminate safely.
        assert_eq!(cursor_code("url(foo.cur, pointer"), 0);
        assert_eq!(cursor_code("url(foo.cur), auto"), 0);
    }

    #[test]
    fn cursor_expression_reads_only_the_css_cursor() {
        assert_eq!(
            cursor_expression(120.0, 45.5),
            "(()=>{try{const e=document.elementFromPoint(120.00,45.50);return e?getComputedStyle(e).cursor:''}catch(_){return ''}})()"
        );
        // Non-finite coordinates cannot leak NaN/Infinity into the page script.
        assert_eq!(
            cursor_expression(f32::NAN, f32::INFINITY),
            "(()=>{try{const e=document.elementFromPoint(0.00,0.00);return e?getComputedStyle(e).cursor:''}catch(_){return ''}})()"
        );
        assert!(cursor_expression(-5.0, 2.25).contains("elementFromPoint(-5.00,2.25)"));
    }

    #[test]
    fn cursor_state_coalesces_and_rate_limits() {
        let t0 = Instant::now();
        let mut cursor = CursorState::default();
        assert_eq!(cursor.ready(t0), None);

        cursor.moved(10.0, 20.0);
        assert_eq!(cursor.ready(t0), Some((10.0, 20.0)));
        cursor.sent(1, (10.0, 20.0), t0);

        // While one request is in flight, rapid moves keep only the latest.
        cursor.moved(11.0, 20.0);
        cursor.moved(12.0, 20.0);
        assert_eq!(cursor.ready(t0), None);
        assert_eq!(cursor.ready(t0 + Duration::from_millis(50)), None);

        // The reply finishes request 1; the newest position is then rate
        // limited to 50 Hz from the last request.
        cursor.finish(1, 2);
        assert_eq!(cursor.code, 2);
        assert_eq!(cursor.ready(t0 + Duration::from_millis(19)), None);
        assert_eq!(
            cursor.ready(t0 + Duration::from_millis(20)),
            Some((12.0, 20.0))
        );
        let t1 = t0 + Duration::from_millis(20);
        cursor.sent(2, (12.0, 20.0), t1);
        cursor.finish(2, 2);

        // Returning to the already requested position does not re-query.
        cursor.moved(12.0, 20.0);
        assert_eq!(cursor.ready(t1 + Duration::from_millis(100)), None);

        // A new position after the interval does.
        cursor.moved(13.0, 20.0);
        assert_eq!(
            cursor.ready(t1 + Duration::from_millis(100)),
            Some((13.0, 20.0))
        );
    }

    #[test]
    fn cursor_state_skips_identical_moves_and_drag_capture() {
        let t0 = Instant::now();
        let mut cursor = CursorState::default();
        cursor.moved(10.0, 20.0);
        cursor.sent(1, (10.0, 20.0), t0);
        cursor.finish(1, 2);
        assert_eq!(cursor.code, 2);

        // A repeated move at the same point schedules nothing.
        cursor.moved(10.0, 20.0);
        assert_eq!(cursor.pending, None);
        assert_eq!(cursor.ready(t0 + Duration::from_millis(100)), None);

        // Drag capture suppresses queries while recording the live pointer;
        // wheel scrolls during the drag do not schedule queries either.
        cursor.capture();
        cursor.moved(30.0, 40.0);
        assert_eq!(cursor.last_position, Some((30.0, 40.0)));
        assert_eq!(cursor.pending, None);
        cursor.scrolled(30.0, 40.0, t0);
        assert_eq!(cursor.pending, None);
        assert_eq!(cursor.refresh_due, None);
        assert_eq!(cursor.ready(t0 + Duration::from_millis(100)), None);
        cursor.moved(35.0, 45.0);
        assert_eq!(cursor.last_position, Some((35.0, 45.0)));
        assert_eq!(cursor.pending, None);

        // Releasing queries once, even when the release point equals the last
        // requested hover point, because the page may have changed mid-drag.
        let t1 = t0 + Duration::from_millis(100);
        assert!(cursor.release(10.0, 20.0));
        assert_eq!(cursor.last_position, Some((10.0, 20.0)));
        assert_eq!(cursor.pending, Some((10.0, 20.0)));
        assert_eq!(cursor.last_requested, None);
        assert_eq!(cursor.ready(t1), Some((10.0, 20.0)));
        cursor.sent(2, (10.0, 20.0), t1);
        cursor.finish(2, 2);

        // Another release without capture is ignored.
        assert!(!cursor.release(50.0, 60.0));
        assert_eq!(cursor.pending, None);

        // After an invalidation the same coordinates are sampled again: the
        // deduplication must not survive a page change.
        cursor.invalidate();
        cursor.moved(10.0, 20.0);
        assert_eq!(
            cursor.ready(t1 + Duration::from_millis(100)),
            Some((10.0, 20.0))
        );
    }

    #[test]
    fn cursor_state_drag_release_drops_pre_capture_reply() {
        let t0 = Instant::now();
        let mut cursor = CursorState::default();
        cursor.moved(10.0, 20.0);
        cursor.sent(1, (10.0, 20.0), t0);
        cursor.finish(1, 2);
        cursor.moved(30.0, 40.0);
        cursor.sent(2, (30.0, 40.0), t0);
        cursor.capture();
        cursor.moved(35.0, 45.0);
        assert!(cursor.release(35.0, 45.0));
        // The reply from before the capture cannot override the release.
        cursor.finish(2, 5);
        assert_eq!(cursor.code, 2);
        assert_eq!(
            cursor.ready(t0 + Duration::from_millis(100)),
            Some((35.0, 45.0))
        );
    }

    #[test]
    fn cursor_wheel_refresh_coalesces_to_one_trailing_edge_lookup() {
        let t0 = Instant::now();
        let mut cursor = CursorState::default();
        cursor.moved(120.0, 45.0);
        cursor.sent(1, (120.0, 45.0), t0);
        cursor.finish(1, 2);
        assert_eq!(cursor.code, 2);

        // Without a change, the identical position stays deduplicated.
        cursor.moved(120.0, 45.0);
        assert_eq!(cursor.ready(t0 + Duration::from_millis(100)), None);

        // A burst of wheel events pushes the trailing deadline forward and
        // schedules nothing while the burst is active.
        let t1 = t0 + Duration::from_millis(100);
        cursor.scrolled(120.0, 45.0, t1);
        cursor.tick(t1 + Duration::from_millis(60));
        assert_eq!(cursor.pending, None);
        cursor.scrolled(120.0, 45.0, t1 + Duration::from_millis(40));
        cursor.tick(t1 + Duration::from_millis(110));
        assert_eq!(cursor.pending, None);

        // One lookup is due 80 ms after the last wheel event; it re-samples
        // the same coordinates because the page moved under the pointer.
        let due = t1 + Duration::from_millis(40) + CURSOR_REFRESH_DELAY;
        cursor.tick(due);
        assert_eq!(cursor.pending, Some((120.0, 45.0)));
        assert_eq!(cursor.last_requested, None);
        assert_eq!(cursor.ready(due), Some((120.0, 45.0)));
        cursor.sent(2, (120.0, 45.0), due);
        cursor.finish(2, 2);

        // A real mouse move cancels the deferred lookup and is queried at the
        // normal 50 Hz cadence instead.
        let t2 = due + Duration::from_millis(10);
        cursor.scrolled(120.0, 45.0, t2);
        assert_eq!(cursor.refresh_due, Some(t2 + CURSOR_REFRESH_DELAY));
        cursor.moved(200.0, 50.0);
        assert_eq!(cursor.refresh_due, None);
        assert_eq!(cursor.pending, Some((200.0, 50.0)));
        assert_eq!(
            cursor.ready(due + Duration::from_millis(20)),
            Some((200.0, 50.0))
        );
    }

    #[test]
    fn cursor_wheel_refresh_keeps_single_in_flight_lookup() {
        let t0 = Instant::now();
        let mut cursor = CursorState::default();
        cursor.moved(120.0, 45.0);
        cursor.sent(1, (120.0, 45.0), t0);
        let t1 = t0 + Duration::from_millis(10);
        cursor.scrolled(120.0, 45.0, t1);
        // Continuous scrolling neither clears the actual request in flight nor
        // queues another evaluation behind it.
        assert_eq!(cursor.in_flight, Some(1));
        for n in 1u64..=4 {
            let at = t1 + Duration::from_millis(n * 16);
            cursor.scrolled(120.0, 45.0, at);
            cursor.tick(at);
            assert_eq!(cursor.in_flight, Some(1));
            assert_eq!(cursor.pending, None);
            assert_eq!(cursor.ready(at), None);
        }
        // Only after the actual reply and the burst's trailing delay is one
        // replacement lookup scheduled, even at the same coordinates.
        let done = t1 + Duration::from_millis(200);
        cursor.finish(1, 2);
        cursor.tick(done);
        assert_eq!(cursor.pending, Some((120.0, 45.0)));
        assert_eq!(cursor.last_requested, None);
        assert_eq!(cursor.ready(done), Some((120.0, 45.0)));
    }

    #[test]
    fn cursor_state_ignores_stale_replies_after_leave_and_navigation() {
        let t0 = Instant::now();
        let mut cursor = CursorState::default();
        cursor.moved(5.0, 6.0);
        cursor.sent(1, (5.0, 6.0), t0);
        cursor.moved(7.0, 8.0);
        cursor.finish(1, 1);
        assert_eq!(cursor.code, 1);

        // Leaving clears the code immediately and rejects the old reply.
        cursor.moved(9.0, 9.0);
        cursor.sent(2, (9.0, 9.0), t0);
        cursor.leave();
        assert_eq!(cursor.code, 0);
        assert_eq!(cursor.in_flight, None);
        assert_eq!(cursor.ready(t0), None);
        cursor.finish(2, 2);
        assert_eq!(cursor.code, 0);

        // A new sample after leaving works, and an older reply for request 2
        // still cannot overwrite it.
        cursor.moved(3.0, 4.0);
        assert_eq!(cursor.ready(t0), Some((3.0, 4.0)));
        cursor.sent(3, (3.0, 4.0), t0);
        cursor.finish(2, 2);
        assert_eq!(cursor.code, 0);
        cursor.finish(3, 1);
        assert_eq!(cursor.code, 1);

        // Navigation resets to the arrow and re-queries the same position.
        cursor.moved(50.0, 60.0);
        cursor.sent(4, (50.0, 60.0), t0);
        cursor.navigate();
        assert_eq!(cursor.code, 0);
        assert_eq!(cursor.in_flight, None);
        cursor.finish(4, 2);
        assert_eq!(cursor.code, 0);
        assert_eq!(cursor.ready(t0), Some((50.0, 60.0)));

        // A load event also refreshes a still-hovering pointer, while a
        // leave followed by navigation has nothing to re-query.
        cursor.sent(5, (50.0, 60.0), t0);
        cursor.navigate();
        assert_eq!(cursor.ready(t0), Some((50.0, 60.0)));
        cursor.leave();
        cursor.navigate();
        assert_eq!(cursor.ready(t0), None);
    }

    #[test]
    fn cursor_state_handles_failed_evaluations() {
        let t0 = Instant::now();
        let mut cursor = CursorState::default();
        cursor.moved(1.0, 2.0);
        cursor.sent(7, (1.0, 2.0), t0);
        cursor.finish(7, 2);
        assert_eq!(cursor.code, 2);

        cursor.moved(3.0, 4.0);
        cursor.sent(8, (3.0, 4.0), t0);
        // A failure for another id is ignored; the matching one resets the
        // arrow and unblocks the next query.
        cursor.failed(99);
        assert_eq!(cursor.code, 2);
        assert_eq!(cursor.in_flight, Some(8));
        cursor.failed(8);
        assert_eq!(cursor.code, 0);
        assert_eq!(cursor.in_flight, None);
    }

    #[test]
    fn scroll_metadata_defaults_and_rejects_malformed_values() {
        assert_eq!(
            parse_scroll(&json!({})),
            Some(Scroll {
                top_rows: 0,
                bottom_rows: 0
            })
        );
        assert_eq!(
            parse_scroll(&json!({"scrollTopRows": 4, "scrollBottomRows": 6})),
            Some(Scroll {
                top_rows: 4,
                bottom_rows: 6
            })
        );
        for bad in [
            json!({"scrollTopRows": -1}),
            json!({"scrollBottomRows": 1.5}),
            json!({"scrollTopRows": "4"}),
            json!({"scrollTopRows": true}),
            json!({"scrollBottomRows": u64::MAX}),
        ] {
            assert_eq!(parse_scroll(&bad), None, "metadata {bad}");
        }
    }

    #[test]
    fn frame_damage_requires_a_consecutive_raw_frame_and_valid_scroll_meta() {
        let params = json!({"firstRow": 46, "rowCount": 8, "scrollRows": 8,
            "scrollTopRows": 4, "scrollBottomRows": 6});
        let expected = (
            [46, 8, 8],
            Scroll {
                top_rows: 4,
                bottom_rows: 6,
            },
        );
        assert_eq!(frame_damage(&params, true, true, Some(1), Some(2)), Some(expected));
        // First raw frame has no prior frame to continue.
        assert_eq!(frame_damage(&params, true, true, None, Some(1)), None);
        // A gap, a PNG frame or full-frame mode falls back to a full read.
        assert_eq!(frame_damage(&params, true, true, Some(1), Some(3)), None);
        assert_eq!(frame_damage(&params, true, false, Some(1), Some(2)), None);
        assert_eq!(frame_damage(&params, false, true, Some(1), Some(2)), None);
        // Missing stationary rows default to 0; malformed metadata rejects damage.
        let plain = json!({"firstRow": 52, "rowCount": 8, "scrollRows": 8});
        assert_eq!(
            frame_damage(&plain, true, true, Some(1), Some(2)),
            Some(([52, 8, 8], Scroll::default()))
        );
        let bad = json!({"firstRow": 52, "rowCount": 8, "scrollRows": 8,
            "scrollTopRows": -2});
        assert_eq!(frame_damage(&bad, true, true, Some(1), Some(2)), None);
        let missing = json!({"firstRow": 52, "rowCount": 8});
        assert_eq!(frame_damage(&missing, true, true, Some(1), Some(2)), None);
    }

    #[test]
    fn scroll_preview_requires_the_current_base_frame_and_valid_motion() {
        let params = json!({"baseFrameId": 7, "scrollRows": -8,
            "scrollTopRows": 4, "scrollBottomRows": 6});
        assert_eq!(
            parse_preview(&params, 7, Some("surface"), true),
            PreviewUpdate::Apply(ScrollPreview {
                base_frame_id: 7,
                scroll_rows: -8,
                top_rows: 4,
                bottom_rows: 6,
            })
        );
        // Missing stationary rows default to 0.
        let plain = json!({"baseFrameId": 7, "scrollRows": 8});
        assert_eq!(
            parse_preview(&plain, 7, Some("surface"), true),
            PreviewUpdate::Apply(ScrollPreview {
                base_frame_id: 7,
                scroll_rows: 8,
                top_rows: 0,
                bottom_rows: 0,
            })
        );
        // Stale base, forbidden state, zero motion, bad rows or wrong surface
        // all clear instead of exposing a wrong offset.
        assert_eq!(parse_preview(&params, 8, Some("surface"), true), PreviewUpdate::Clear);
        assert_eq!(parse_preview(&params, 0, Some("surface"), true), PreviewUpdate::Clear);
        assert_eq!(parse_preview(&params, 7, Some("surface"), false), PreviewUpdate::Clear);
        let wrong_surface = json!({"baseFrameId": 7, "scrollRows": 8,
            "bloodSurface": "other"});
        assert_eq!(parse_preview(&wrong_surface, 7, Some("surface"), true), PreviewUpdate::Clear);
        let matching_surface = json!({"baseFrameId": 7, "scrollRows": 8,
            "bloodSurface": "surface"});
        assert!(matches!(
            parse_preview(&matching_surface, 7, Some("surface"), true),
            PreviewUpdate::Apply(_)
        ));
        for bad in [
            json!({"baseFrameId": 7, "scrollRows": 0}),
            json!({"baseFrameId": 7}),
            json!({"baseFrameId": 7, "scrollRows": 8, "scrollTopRows": -1}),
            json!({"baseFrameId": 7, "scrollRows": 8, "scrollBottomRows": 1.5}),
            json!({"scrollRows": 8}),
        ] {
            assert_eq!(
                parse_preview(&bad, 7, Some("surface"), true),
                PreviewUpdate::Clear,
                "preview {bad}"
            );
        }
    }

    #[test]
    fn screencast_params_carry_an_optional_integer_refresh_rate() {
        let unknown = screencast_params(0, "key", true, true);
        assert!(unknown.get("bloodRefreshMilliHz").is_none());
        assert_eq!(unknown["format"], "png");
        assert_eq!(unknown["maxFramesInFlight"], 1);
        assert_eq!(unknown["bloodSurface"], "key");
        assert_eq!(unknown["bloodIncremental"], json!(true));
        assert_eq!(unknown["bloodSnapScroll"], json!(true));
        assert_eq!(unknown["bloodScrollbars"], json!(true));

        let known = screencast_params(60_000, "next", false, false);
        assert_eq!(known["bloodRefreshMilliHz"], json!(60_000));
        assert!(known["bloodRefreshMilliHz"].is_u64());
        assert_eq!(known["bloodSurface"], "next");
        assert_eq!(known["bloodIncremental"], json!(false));
        assert_eq!(known["bloodScrollbars"], json!(false));
    }

    #[test]
    fn refresh_rate_reports_only_real_changes() {
        assert_eq!(next_refresh_millihz(0, 0), None);
        assert_eq!(next_refresh_millihz(0, 60_000), Some(60_000));
        assert_eq!(next_refresh_millihz(60_000, 60_000), None);
        assert_eq!(next_refresh_millihz(60_000, 143_981), Some(143_981));
        // A failed monitor query must not reset the known rate.
        assert_eq!(next_refresh_millihz(60_000, 0), None);
        assert_eq!(
            refresh_rate_params(143_981),
            json!({"bloodRefreshMilliHz": 143_981})
        );
    }

    #[test]
    fn refresh_rate_reply_is_advisory() {
        assert!(advisory_request(Some(&Request::RefreshRate)));
        assert!(advisory_request(Some(&Request::Cursor("s".into(), 1))));
        assert!(!advisory_request(Some(&Request::Copy)));
        assert!(!advisory_request(Some(&Request::FrameTree("s".into()))));
        assert!(!advisory_request(None));
    }

}
