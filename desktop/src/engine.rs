use serde_json::{json, Value};
use std::{
    env,
    io::{self, BufRead, BufReader},
    net::TcpStream,
    os::windows::{
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
        process::CommandExt,
    },
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::mpsc::{self, Receiver, Sender, TryRecvError},
    thread,
    time::Duration,
};
use tungstenite::{client::IntoClientRequest, Message};
use windows_sys::Win32::System::JobObjects::*;

pub fn nonce() -> String {
    let mut bytes = [0; 16];
    getrandom::fill(&mut bytes).expect("Windows random number source");
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn executable() -> PathBuf {
    const NAME: &str = "blood-browser-windows-x64.exe";
    env::current_exe().unwrap().with_file_name(NAME)
}

pub struct Engine {
    tx: Option<Sender<Value>>,
    pub events: Receiver<Value>,
    worker: Option<thread::JoinHandle<()>>,
    next: u64,
}

impl Engine {
    pub fn launch(wake: impl Fn() + Send + 'static) -> Self {
        let (tx, rx) = mpsc::channel();
        let (out, events) = mpsc::channel();
        let worker = thread::spawn(move || {
            let post = |event| {
                if out.send(event).is_ok() {
                    wake();
                }
            };
            if let Err(e) = run(rx, &post) {
                post(json!({"method":"Desktop.error","message":e.to_string()}));
            }
        });
        Self {
            tx: Some(tx),
            events,
            worker: Some(worker),
            next: 0,
        }
    }

    pub fn send(&mut self, sid: &str, method: &str, params: Value) -> u64 {
        self.next += 1;
        let mut v = json!({"id":self.next,"method":method,"params":params});
        if !sid.is_empty() {
            v["sessionId"] = sid.into();
        }
        let _ = self.tx.as_ref().unwrap().send(v);
        self.next
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.tx.take();
        if let Some(thread) = self.worker.take() {
            let _ = thread.join();
        }
    }
}

struct Guard(Child);
// Ensure a desktop crash also releases the CDP listener and all page workers.
fn supervise(child: &Child) -> io::Result<OwnedHandle> {
    // SAFETY: fresh owned job; all pointers remain valid through each synchronous call.
    unsafe {
        let raw = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if raw.is_null() {
            return Err(io::Error::last_os_error());
        }
        let job = OwnedHandle::from_raw_handle(raw);
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        if SetInformationJobObject(
            raw,
            JobObjectExtendedLimitInformation,
            std::ptr::addr_of!(info).cast(),
            std::mem::size_of_val(&info) as u32,
        ) == 0
            || AssignProcessToJobObject(raw, child.as_raw_handle()) == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(job)
    }
}
impl Drop for Guard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn run(rx: Receiver<Value>, post: &impl Fn(Value)) -> Result<(), Box<dyn std::error::Error>> {
    let token = nonce();
    let exe = executable();
    if !exe.is_file() {
        return Err(format!("Missing {}", exe.display()).into());
    }
    let mut command = Command::new(exe);
    command.args(["serve", "--cdp", "--port", "0", "--no-first-page"]);
    // Keep authenticated CDP's private network block unless explicitly
    // running trusted local development pages.
    if env::var("BLOOD_DESKTOP_ALLOW_PRIVATE").as_deref() == Ok("1") {
        command.arg("--allow-private-networks");
    }
    let mut child = Guard(
        command
            .env("BLOOD_BROWSER_TOKEN", &token)
            .creation_flags(0x08000000) // CREATE_NO_WINDOW
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()?,
    );
    let _job = supervise(&child.0)?;
    let stderr = child.0.stderr.take().unwrap();
    let (started, endpoint) = mpsc::sync_channel(1);
    thread::spawn(move || {
        for line in BufReader::new(stderr).lines().map_while(Result::ok) {
            if let Some(ws) = line.strip_prefix("DevTools listening on ws://127.0.0.1:") {
                if let Some((port, _)) = ws.split_once('/') {
                    if let Ok(port) = port.parse::<u16>() {
                        let _ = started.try_send(port);
                    }
                }
            }
        }
    });
    let port = endpoint
        .recv_timeout(Duration::from_secs(10))
        .map_err(|_| "Blood Browser did not announce a local CDP port")?;
    let stream = TcpStream::connect(("127.0.0.1", port))?;
    stream.set_nodelay(true)?;
    stream.set_write_timeout(Some(Duration::from_secs(2)))?;
    stream.set_read_timeout(Some(Duration::from_secs(3)))?;
    let mut req = format!("ws://127.0.0.1:{port}/devtools/browser").into_client_request()?;
    req.headers_mut()
        .insert("Authorization", format!("Bearer {token}").parse()?);
    let (mut socket, _) = tungstenite::client(req, stream)?;
    socket
        .get_mut()
        .set_read_timeout(Some(Duration::from_millis(6)))?;
    post(json!({"method":"Desktop.ready"}));
    loop {
        for _ in 0..64 {
            match rx.try_recv() {
                Ok(v) => socket.send(Message::Text(v.to_string().into()))?,
                Err(TryRecvError::Disconnected) => return Ok(()),
                Err(TryRecvError::Empty) => break,
            }
        }
        match socket.read() {
            Ok(Message::Text(s)) => post(serde_json::from_str(&s)?),
            Ok(Message::Close(_)) => return Err("Blood Browser closed the connection".into()),
            Ok(_) => {}
            Err(tungstenite::Error::Io(e))
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) => {}
            Err(e) => return Err(e.into()),
        }
    }
}
