use crate::browser::Browser;
use std::{
    collections::VecDeque,
    fs,
    io::{self, BufRead, BufReader, Write},
    os::windows::process::CommandExt,
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::{
        mpsc::{self, Receiver},
        Arc, Condvar, Mutex, MutexGuard,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

const SHUTDOWN_TIMEOUT: Duration = Duration::from_millis(500);
const SHUTDOWN_POLL: Duration = Duration::from_millis(1);
const SIDE_RIGHT: u64 = 1;
const SIDE_BOTTOM: u64 = 2;

fn side_name(side: u64) -> &'static str {
    if side == SIDE_BOTTOM { "bottom" } else { "right" }
}

fn parse_side(text: &str) -> Option<u64> {
    match text.split_whitespace().next()? {
        "right" => Some(SIDE_RIGHT),
        "bottom" => Some(SIDE_BOTTOM),
        _ => None,
    }
}

fn settings_path() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("BloodDesktop/settings.json"))
}

fn load_side() -> u64 {
    settings_path()
        .and_then(|path| fs::read(path).ok())
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
        .and_then(|value| {
            value
                .get("devtoolsDock")
                .and_then(|side| side.as_str())
                .and_then(parse_side)
        })
        .unwrap_or(SIDE_RIGHT)
}

fn save_side(side: u64) {
    let Some(path) = settings_path() else { return };
    let mut value = fs::read(&path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
        .filter(|value| value.is_object())
        .unwrap_or_else(|| serde_json::json!({}));
    value["devtoolsDock"] = serde_json::Value::String(side_name(side).into());
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(bytes) = serde_json::to_vec_pretty(&value) {
        let _ = fs::write(path, bytes);
    }
}

struct Outgoing {
    state: Mutex<OutgoingState>,
    ready: Condvar,
}

struct OutgoingState {
    commands: VecDeque<String>,
    bounds: Option<String>,
    hover: Option<String>,
    closed: bool,
}

impl Outgoing {
    fn new() -> Self {
        Self {
            state: Mutex::new(OutgoingState {
                commands: VecDeque::new(),
                bounds: None,
                hover: None,
                closed: false,
            }),
            ready: Condvar::new(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, OutgoingState> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn send(&self, command: String) {
        let mut state = self.lock();
        if state.closed {
            return;
        }
        if command.starts_with("hover ") {
            // Keep only the latest pointer position; older hovers are already stale.
            state.hover = Some(command);
        } else if command.starts_with("bounds ") {
            // Only the newest pane geometry matters; coalesce intermediate layouts.
            state.bounds = Some(command);
        } else {
            // A real action supersedes any hover that has not been written yet.
            state.commands.push_back(command);
            state.hover = None;
        }
        self.ready.notify_one();
    }

    fn next(&self) -> Option<String> {
        let mut state = self.lock();
        loop {
            if state.closed {
                return None;
            }
            if let Some(command) = state.commands.pop_front() {
                return Some(command);
            }
            if let Some(bounds) = state.bounds.take() {
                return Some(bounds);
            }
            if let Some(hover) = state.hover.take() {
                return Some(hover);
            }
            state = self.ready.wait(state).unwrap_or_else(|e| e.into_inner());
        }
    }

    fn close(&self) {
        let mut state = self.lock();
        state.closed = true;
        state.commands.clear();
        state.bounds = None;
        state.hover = None;
        self.ready.notify_all();
    }
}

struct Callback {
    host: u64,
    wake: extern "C" fn(u64),
    active: Mutex<bool>,
}

impl Callback {
    fn new(host: u64, wake: extern "C" fn(u64)) -> Self {
        Self {
            host,
            wake,
            active: Mutex::new(true),
        }
    }

    fn wake(&self) {
        // Hold the lock across the callback so close() waits for any in-flight
        // wake and prevents every later one.
        let active = self.active.lock().unwrap_or_else(|e| e.into_inner());
        if *active {
            (self.wake)(self.host);
        }
    }

    fn close(&self) {
        *self.active.lock().unwrap_or_else(|e| e.into_inner()) = false;
    }
}

fn join_until(handle: JoinHandle<()>, deadline: Instant) {
    while !handle.is_finished() {
        if Instant::now() >= deadline {
            return;
        }
        thread::sleep(SHUTDOWN_POLL);
    }
    let _ = handle.join();
}

struct Window {
    target: String,
    child: Child,
    input: Arc<Outgoing>,
    output: Receiver<String>,
    reader: JoinHandle<()>,
    writer: JoinHandle<()>,
    callback: Arc<Callback>,
}

pub struct Tools {
    wake: extern "C" fn(u64),
    host: u64,
    window: Option<Window>,
    pub picking: bool,
    pub rect: Option<[f32; 4]>,
    side: u64,
    parent: u64,
    pane: [u64; 4],
    sent_bounds: Option<[u64; 4]>,
}

impl Tools {
    pub fn new(host: u64, wake: extern "C" fn(u64)) -> Self {
        Self {
            host,
            wake,
            window: None,
            picking: false,
            rect: None,
            side: load_side(),
            parent: 0,
            pane: [0; 4],
            sent_bounds: None,
        }
    }

    /// Whether the inspector process is attached to the active tab.
    fn visible(&self, b: &Browser) -> bool {
        let Some(window) = &self.window else {
            return false;
        };
        b.tab().is_some_and(|tab| tab.id == window.target)
    }

    /// The pane rectangle currently in effect. An inspector attached to a
    /// background tab stays alive but is hidden with a zero-size pane.
    fn effective_bounds(&self, b: &Browser) -> [u64; 4] {
        if self.visible(b) { self.pane } else { [0; 4] }
    }

    fn sync_bounds(&mut self, b: &Browser) {
        let Some(window) = &self.window else { return };
        let bounds = self.effective_bounds(b);
        if self.sent_bounds == Some(bounds) {
            return;
        }
        window.input.send(format!(
            "bounds {} {} {} {}",
            bounds[0], bounds[1], bounds[2], bounds[3]
        ));
        self.sent_bounds = Some(bounds);
    }

    /// Called by Blood before queued actions and on layout changes with the
    /// physical client rectangle reserved for the embedded inspector pane.
    pub fn dock(&mut self, b: &Browser, parent_hwnd: u64, bounds: [u64; 4]) {
        self.parent = parent_hwnd;
        self.pane = bounds;
        self.sync_bounds(b);
    }

    /// `shell_value(25)`: 0 when closed or hidden on another tab, otherwise
    /// the open side (1 right, 2 bottom).
    pub fn open_side(&self, b: &Browser) -> u64 {
        if self.visible(b) { self.side } else { 0 }
    }

    /// `shell_value(26)`: preferred side (1 right, 2 bottom), even when closed.
    pub fn preferred_side(&self) -> u64 {
        self.side
    }

    fn open(
        &mut self,
        b: &Browser,
        target: String,
        (port, token): &(u16, String),
    ) -> io::Result<()> {
        let exe = crate::engine::executable()
            .with_file_name("DevTools")
            .join("blood-devtools.exe");
        let mut child = Command::new(exe)
            .creation_flags(0x08000000)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let mut pipe = child.stdin.take().unwrap();
        let stream = child.stdout.take().unwrap();
        let input = Arc::new(Outgoing::new());
        let bounds = if b.tab().is_some_and(|tab| tab.id == target) {
            self.pane
        } else {
            [0; 4]
        };
        input.send(format!(
            "{port} {target} {token} {} {} {} {} {} {}",
            self.parent,
            bounds[0],
            bounds[1],
            bounds[2],
            bounds[3],
            side_name(self.side)
        ));
        let (events, output) = mpsc::channel();
        let callback = Arc::new(Callback::new(self.host, self.wake));
        let writer_input = input.clone();
        let writer = thread::spawn(move || {
            while let Some(command) = writer_input.next() {
                if writeln!(pipe, "{command}").is_err() {
                    break;
                }
            }
            writer_input.close();
        });
        let reader_callback = callback.clone();
        let reader = thread::spawn(move || {
            for line in BufReader::new(stream).lines().map_while(Result::ok) {
                if events.send(line).is_err() {
                    return;
                }
                reader_callback.wake();
            }
            drop(events);
            reader_callback.wake();
        });
        self.sent_bounds = Some(bounds);
        self.window = Some(Window {
            target,
            child,
            input,
            output,
            reader,
            writer,
            callback,
        });
        Ok(())
    }

    fn close(&mut self) {
        self.rect = None;
        self.picking = false;
        self.sent_bounds = None;
        if let Some(mut w) = self.window.take() {
            // Stop host wakeups and queued writes before tearing down the pipes.
            w.callback.close();
            w.input.close();
            let _ = w.child.kill();
            let deadline = Instant::now() + SHUTDOWN_TIMEOUT;
            while Instant::now() < deadline {
                match w.child.try_wait() {
                    Ok(Some(_)) | Err(_) => break,
                    Ok(None) => thread::sleep(SHUTDOWN_POLL),
                }
            }
            join_until(w.reader, deadline);
            join_until(w.writer, deadline);
            // Threads still blocked at the deadline are detached. Their callback
            // is inactive and their command queue is closed, so they can never
            // touch the host or accept new commands.
        }
    }

    pub fn send(&self, command: String) {
        if let Some(w) = &self.window {
            w.input.send(command);
        }
    }

    pub fn action(&mut self, b: &mut Browser, op: u64, x: f32, y: f32) {
        if op == 18 {
            self.picking = false;
            self.rect = None;
            self.send("cancel".into());
            return;
        }
        let Some(tab) = b.tab() else { return };
        let id = tab.id.clone();
        let same = self.window.as_ref().is_some_and(|w| w.target == id);
        if !same || op == 14 {
            self.close();
            if same {
                return;
            }
            let Some(endpoint) = b.engine.endpoint.get() else {
                return;
            };
            if let Err(e) = self.open(b, id, endpoint) {
                b.warn(&format!("Could not start DevTools: {e}"));
                return;
            }
        }
        self.send(match op {
            15 => "console".into(),
            16 => "pick".into(),
            17 => format!("inspect {} {}", x as i32, y as i32),
            _ => "show".into(),
        });
    }

    pub fn poll(&mut self, b: &Browser) -> bool {
        if self.window.is_none() {
            return false;
        }
        let attached = self
            .window
            .as_ref()
            .is_some_and(|w| b.tabs.iter().any(|t| t.id == w.target));
        if !attached {
            self.close();
            return true;
        }
        let old = (self.picking, self.rect, self.side, self.visible(b));
        let active = self.visible(b);
        loop {
            let line = {
                let Some(w) = &self.window else { break };
                match w.output.try_recv() {
                    Ok(line) => line,
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(_) => {
                        self.close();
                        return true;
                    }
                }
            };
            match line.as_str() {
                "!pick" => self.picking = true,
                "!off" => self.picking = false,
                "!hide" => self.rect = None,
                "!close" => {
                    self.close();
                    return true;
                }
                _ if line.starts_with("!dock ") => {
                    if let Some(side) = parse_side(&line[6..]) {
                        if self.side != side {
                            self.side = side;
                            save_side(side);
                        }
                    }
                }
                _ if active && line.starts_with("!box ") => {
                    let mut values = line[5..].split_whitespace().map(|n| n.parse::<f32>().ok());
                    self.rect = (|| {
                        let [x, y, r, d] = [
                            values.next()??,
                            values.next()??,
                            values.next()??,
                            values.next()??,
                        ];
                        let r = r.min(b.size[0] as f32);
                        let d = d.min(b.size[1] as f32);
                        let (x, y) = (x.max(0.), y.max(0.));
                        (r > x && d > y).then_some([x, y, r - x, d - y])
                    })();
                }
                _ => {}
            }
        }
        if !active {
            if self.picking {
                self.send("cancel".into());
            }
            self.picking = false;
            self.rect = None;
        }
        self.sync_bounds(b);
        old != (self.picking, self.rect, self.side, self.visible(b))
    }
}

impl Drop for Tools {
    fn drop(&mut self) {
        self.close();
    }
}
