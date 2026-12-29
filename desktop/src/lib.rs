//! In-process adapter for the Blood UI host. Only the window thread calls this
//! ABI. No windowing, rendering or input polling happens on the Rust side.
mod browser;
mod compositor;
mod engine;
mod icons;
mod scrollbars;
mod surface;

use browser::{destination, home, Browser};
use serde_json::json;
use std::{cell::RefCell, fs::File, io::Write};

struct Controller {
    browser: Browser,
    buttons: u8,
    dirty: bool,
    test: bool,
    plan: compositor::Plan,
    bars: scrollbars::Scrollbars,
    background: u32,
    trace: Option<File>,
}

thread_local! {
    static HOST: RefCell<Option<Controller>> = const { RefCell::new(None) };
}

#[no_mangle]
pub extern "C" fn shell_start_host(host: u64, wake: extern "C" fn(u64)) -> u64 {
    let arg = std::env::args().nth(1);
    let test = arg.as_deref() == Some("--smoke");
    let url = if test {
        browser::data_url(
            r#"<!doctype html><title>Input check</title><body style="margin:0;height:3000px;background:#ffeedd"><button style="width:160px;height:60px" onclick="document.body.style.background='blue';document.querySelector('input').focus()">Click</button><input>"#,
        )
    } else {
        arg.as_deref().and_then(destination).unwrap_or_else(home)
    };
    // The host's thread-safe event queue wakes a blocked UI poll. The worker
    // is joined by shell_stop before the window handle can be released.
    let mut browser = Browser::new(url, move || wake(host));
    let metrics = scrollbars::metrics();
    browser.bar_metrics = Some(metrics);
    HOST.with(|host| {
        *host.borrow_mut() = Some(Controller {
            browser,
            test,
            buttons: 0,
            dirty: true,
            plan: compositor::Plan::default(),
            bars: scrollbars::Scrollbars::new(metrics.2),
            background: 0xffffff,
            trace: std::env::var_os("BLOOD_DESKTOP_TRACE_FRAMES")
                .and_then(|path| File::create_new(path).ok()),
        })
    });
    test as u64
}

#[no_mangle]
pub extern "C" fn shell_stop() {
    HOST.with(|host| drop(host.borrow_mut().take()));
}

#[no_mangle]
pub extern "C" fn shell_poll(w: u64, h: u64, dpi: u64) -> u64 {
    HOST.with(|host| {
        let mut slot = host.borrow_mut();
        let Some(c) = slot.as_mut() else { return 2 };
        c.browser.resize(
            [w.clamp(1, 4096) as usize, h.clamp(1, 4096) as usize],
            dpi as u32,
        );
        let events = c.browser.drain();
        if c.browser.closed {
            return 2;
        }
        if let Some(bitmap) = &c.browser.pixels {
            // A capped raster is scaled as a single texture to avoid seams
            // between independently filtered strips.
            let damage = if dpi == u64::from(c.browser.dpi) {
                c.browser.damage
            } else {
                None
            };
            c.plan.update(c.browser.frames, bitmap.size, damage);
        }
        let bars = c.bars.poll(&mut c.browser);
        (std::mem::take(&mut c.dirty) || events || bars) as u64
    })
}

#[no_mangle]
pub extern "C" fn shell_value(key: u64) -> u64 {
    HOST.with(|host| {
        let slot = host.borrow();
        let Some(c) = slot.as_ref() else { return 0 };
        let b = &c.browser;
        match key {
            0 => b.tabs.len() as u64,
            1 => b.active as u64,
            2 => b.frames,
            3 => b.pixels.as_ref().map_or(0, |p| p.size[0] as u64),
            4 => b.pixels.as_ref().map_or(0, |p| p.size[1] as u64),
            5 => b.bookmarks.contains(&b.current()) as u64,
            6 => b.bookmarks.len() as u64,
            7 => b.history.len() as u64,
            8 => u64::from(b.check == true),
            9 => u64::from(b.direct),
            10 => u64::from(b.clipboard.is_some()),
            11 => u64::from(b.context_link.is_some()),
            12 => u64::from(b.tab().is_some_and(|t| t.can_back)),
            13 => u64::from(b.tab().is_some_and(|t| t.can_forward)),
            14 => u64::from(b.tab().is_some_and(|t| t.loading)),
            15 => u64::from(b.dpi),
            16 => c.plan.upload.pack(),
            17 => c.plan.bands.len() as u64,
            18 => c.plan.release,
            19 => u64::from(c.background),
            20 => c.bars.marks.len() as u64,
            200.. => c
                .bars
                .marks
                .get(((key - 200) / 3) as usize)
                .map_or(0, |m| m.word((key - 200) % 3)),
            100..=131 => c
                .plan
                .bands
                .get((key - 100) as usize)
                .map_or(0, |b| b.pack()),
            _ => 0,
        }
    })
}

/// # Safety
/// `dst` is the mutable byte slice passed by Blood, valid for `cap` bytes.
#[no_mangle]
pub unsafe extern "C" fn shell_read(key: u64, index: usize, dst: *mut u8, cap: usize) -> usize {
    if dst.is_null() || cap == 0 {
        return 0;
    }
    HOST.with(|host| {
        let mut slot = host.borrow_mut();
        let Some(c) = slot.as_mut() else { return 0 };
        let b = &mut c.browser;
        let text = match key {
            0 => b.current(),
            1 => b
                .tabs
                .get(index)
                .map(|t| {
                    if t.url == "blood://newtab" {
                        "New tab".into()
                    } else if t.title.is_empty() {
                        t.url.clone()
                    } else {
                        t.title.clone()
                    }
                })
                .unwrap_or_default(),
            2 => {
                if !b.fatal.is_empty() {
                    b.fatal.clone()
                } else if let Some(t) = b.tab().filter(|t| !t.error.is_empty()) {
                    t.error.clone()
                } else if b.tab().is_some_and(|t| t.loading) {
                    "Loading...".into()
                } else if b.direct {
                    "Shared RGBA".into()
                } else if b.pixels.is_some() {
                    "PNG".into()
                } else {
                    "Starting...".into()
                }
            }
            3 => b.bookmarks.get(index).cloned().unwrap_or_default(),
            4 => b.history.get(index).cloned().unwrap_or_default(),
            5 => {
                let upload = c.plan.upload;
                let damage = b.damage;
                return b
                    .read_frame(|[w, h], frame| {
                        let start = upload.y * w * 4;
                        let len = upload.rows * w * 4;
                        if len > cap || start + len > frame.len() || frame.len() < 4 {
                            return 0;
                        }
                        c.background = u32::from_be_bytes([0, frame[0], frame[1], frame[2]]);
                        unsafe {
                            std::ptr::copy_nonoverlapping(frame.as_ptr().add(start), dst, len);
                        }
                        if let Some(trace) = &mut c.trace {
                            let [_, changed, shift] = damage.unwrap_or([0, h as i64, 0]);
                            let _ = writeln!(
                                trace,
                                "{w},{h},{changed},{shift},{},{}",
                                upload.rows,
                                c.plan.bands.len()
                            );
                        }
                        len
                    })
                    .unwrap_or(0);
            }
            6 => b
                .clipboard
                .take()
                .filter(|s| s.len() <= cap)
                .unwrap_or_default(),
            7 => b.context_link.take().unwrap_or_default(),
            _ => return 0,
        };
        let mut n = cap.min(text.len());
        while !text.is_char_boundary(n) {
            n -= 1;
        }
        unsafe {
            std::ptr::copy_nonoverlapping(text.as_ptr(), dst, n);
        }
        n
    })
}

/// # Safety
/// `ptr` is Blood's UTF-8 argument, valid for `len` bytes during this call.
#[no_mangle]
pub unsafe extern "C" fn shell_action(
    op: u64,
    arg: u64,
    x: f32,
    y: f32,
    dx: f32,
    dy: f32,
    mods: u64,
    ptr: *const u8,
    len: usize,
) {
    let text = if len == 0 {
        ""
    } else {
        if ptr.is_null() {
            return;
        }
        let Ok(t) = std::str::from_utf8(unsafe { std::slice::from_raw_parts(ptr, len) }) else {
            return;
        };
        t
    };
    HOST.with(|host| {
        let mut slot=host.borrow_mut();
        let Some(c)=slot.as_mut() else {return};
        let b=&mut c.browser;
        c.dirty |= op<20;
        match op {
            1=>b.new_tab(&home()),
            2=>b.activate(arg as usize),
            3=>b.close(arg as usize),
            4=>b.history_move(-1),
            5=>b.history_move(1),
            6=>{b.command("Page.reload",json!({}));},
            7=>if let Some(url)=destination(text){b.go(&url)}else{b.warn("Enter an HTTP or HTTPS address without credentials.")},
            8=>b.star(),
            9=>b.go(&home()),
            10 => b.background_tab(text),
            11 => b.cancel_context(),
            13 => { b.command("Page.stopLoading", json!({})); },
            12 => if let Some(t) = b.tabs.get(arg as usize) {
                let url = t.url.clone();
                if url == "blood://newtab" { b.new_tab(&home()); }
                else if let Some(url) = destination(&url) { b.new_tab(&url); }
            },
            20..=23 => {
                if op != 23 && c.buttons == 0 && c.bars.pointer(
                    if arg == 2 || arg == 4 { 22 } else { op }, [x, y], mods & 8 != 0
                ) {
                    return;
                }
                let (button, bit) = match op {
                    22 | 23 => ("none", 0),
                    _ if arg == 2 => ("right", 2),
                    _ if arg == 4 => ("middle", 4),
                    _ => ("left", 1),
                };
                if op == 20 {
                    if bit == 2 { b.watch_context(); } else { b.cancel_context(); }
                    c.buttons |= bit;
                } else if op == 21 {
                    if c.buttons & bit == 0 { return; }
                    c.buttons &= !bit;
                }
                let kind = ["mousePressed","mouseReleased","mouseMoved","mouseWheel"][(op-20) as usize];
                b.command("Input.dispatchMouseEvent",json!({"type":kind,"x":x,"y":y,"deltaX":dx,"deltaY":dy,
                    "button":button,"buttons":c.buttons,
                    "clickCount":if bit == 0 {0} else {(arg >> 8).max(1)},"modifiers":mods}));
                if op == 21 && bit == 2 {
                    if x >= 0. && y >= 0. { b.finish_context(); } else { b.cancel_context(); }
                }
            }
            24=>{b.command("Input.insertText",json!({"text":text}));}
            25|26=>{
                let code=if text==" " {"Space".to_owned()}else if text.len()==1 && text.as_bytes()[0].is_ascii_alphabetic(){
                    format!("Key{}",text.to_ascii_uppercase())
                }else{text.to_owned()};
                b.command("Input.dispatchKeyEvent",json!({"type":if op==25{"keyDown"}else{"keyUp"},
                    "key":text,"code":code,"windowsVirtualKeyCode":arg,"modifiers":mods,
                    "text":if op==25 && arg==13 {"\r"}else{""}}));
            }
            27=>b.copy(),
            31 | 32 => { c.bars.pointer(op, [x, y], false); }
            90 if c.test=>b.evaluate_check("document.body.style.background==='blue' && document.querySelector('input').value==='Blood' && scrollY>0"),
            _=>{}
        }
    });
}
