//! In-process adapter for the Blood UI host. Only the window thread calls this
//! ABI. No windowing, rendering or input polling happens on the Rust side.
mod browser;
mod compositor;
mod devtools;
mod engine;
mod icons;
mod presentation;
mod refresh;
mod scrollbars;
mod surface;

use browser::{destination, home, Browser};
use presentation::Presentation;
use serde_json::json;
use std::{cell::RefCell, fs::File, io::Write};

struct Controller {
    tools: devtools::Tools,
    browser: Browser,
    buttons: u8,
    dirty: bool,
    cursor: u64,
    test: bool,
    plan: compositor::Plan,
    bars: scrollbars::Scrollbars,
    background: u32,
    presentation: Presentation,
    trace: Option<File>,
}

thread_local! {
    static HOST: RefCell<Option<Controller>> = const { RefCell::new(None) };
}

/// Whether an action can synchronously change state the Blood UI reads.
/// Fire-and-forget CDP requests (new/close/duplicate/background tab, stop)
/// and no-op actions become visible through the resulting events, frames or
/// command replies instead, so they must not force an extra whole-scene
/// repaint of their own.
fn action_repaints(op: u64) -> bool {
    matches!(op, 2 | 4..=9 | 11 | 14..=19)
}

/// Keep the controller's copy of the effective UI cursor in step with the
/// browser/picker and request a repaint only when it actually changed.
fn sync_cursor(c: &mut Controller) {
    let cursor = if c.tools.picking { 5 } else { c.browser.page_cursor() as u64 };
    if cursor != c.cursor {
        c.cursor = cursor;
        c.dirty = true;
    }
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
    let host_id = host;
    HOST.with(|host| {
        *host.borrow_mut() = Some(Controller {
            tools: devtools::Tools::new(host_id, wake),
            browser,
            test,
            buttons: 0,
            dirty: true,
            cursor: 0,
            plan: compositor::Plan::default(),
            bars: scrollbars::Scrollbars::new(metrics.2),
            background: 0xffffff,
            presentation: Presentation::default(),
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

/// Receives the parent window handle and the physical client rectangle reserved
/// for the embedded DevTools pane. Blood calls this before queued actions and
/// whenever the layout changes; zero dimensions hide the pane.
#[no_mangle]
pub extern "C" fn shell_dock(parent_hwnd: u64, x: u64, y: u64, w: u64, h: u64) {
    HOST.with(|host| {
        let mut slot = host.borrow_mut();
        let Some(c) = slot.as_mut() else { return };
        // `parent_hwnd` is Controller.hwnd(), the real Blood UI frame window
        // (not the embedded DevTools child). Re-read the monitor rate each UI
        // turn so moving to another monitor or a display-mode change is
        // noticed; Presentation reports only genuine changes.
        if let Some(rate) = c
            .presentation
            .observe(parent_hwnd as isize, crate::refresh::monitor_millihz)
        {
            if c.browser.set_refresh_millihz(rate) {
                c.dirty = true;
            }
        }
        c.tools.dock(&c.browser, parent_hwnd, [x, y, w, h]);
    });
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
        // Drain in event order with no artificial presentation delay: an
        // immediately available certified preview is applied below when no
        // newer authoritative frame is queued, while a queued frame is
        // processed right away and supersedes any preview.
        let events = c.browser.drain();
        if c.browser.closed {
            return 2;
        }
        if std::mem::take(&mut c.browser.reset_compositor) {
            c.plan.invalidate();
        }
        if let Some(bitmap) = &c.browser.pixels {
            // A capped raster is scaled as a single texture to avoid seams
            // between independently filtered strips.
            let damage = if dpi == u64::from(c.browser.dpi) {
                c.browser.damage
            } else {
                None
            };
            c.plan.update_certified(
                c.browser.frames,
                c.browser.frame_id,
                bitmap.size,
                damage,
                c.browser.scroll,
            );
        }
        if let Some(update) = c.browser.scroll_preview.take() {
            match update {
                surface::PreviewUpdate::Apply(p) if dpi == u64::from(c.browser.dpi) => {
                    c.plan.preview(
                        p.base_frame_id,
                        p.scroll_rows,
                        p.top_rows,
                        p.bottom_rows,
                    );
                }
                _ => {
                    c.plan.cancel_preview();
                }
            }
        }
        let bars = c.bars.poll(&mut c.browser);
        let picking = c.tools.picking;
        c.dirty |= c.tools.poll(&c.browser);
        if c.tools.picking != picking {
            c.browser.cursor_leave();
        }
        sync_cursor(c);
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
            21 => c.tools.picking as u64,
            22..=23 => c.tools.rect.map_or(0, |rect| {
                let i = (key as usize - 22) * 2;
                u64::from(rect[i].to_bits()) | (u64::from(rect[i+1].to_bits()) << 32)
            }),
            24 => if c.tools.picking { 5 } else { b.page_cursor() as u64 },
            25 => c.tools.open_side(b),
            26 => c.tools.preferred_side(),
            // Band revision changes for both authoritative frames and
            // previews; upload_pending distinguishes the two.
            27 => c.plan.revision,
            28 => u64::from(c.plan.upload_pending()),
            29 => u64::from(c.plan.previewing()),
            // Controller.value(30): current display refresh rate in millihertz.
            presentation::REFRESH_VALUE_KEY => c.presentation.refresh_millihz() as u64,
            10000.. => b
                .tabs
                .get((key - 10000) as usize)
                .map_or(0, |t| t.loading_phase()),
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
                let len = b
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
                if len > 0 {
                    c.plan.uploaded();
                }
                return len;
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
        c.dirty |= action_repaints(op);
        if c.tools.picking && c.buttons == 0 {
            match op {
                20 => { c.tools.action(b, 17, x, y); c.dirty = true; return; }
                22 => { c.tools.send(format!("hover {} {}", x as i32, y as i32)); return; }
                31 => c.tools.send("hide".into()),
                25 if arg == 27 => { c.tools.action(b, 18, x, y); b.cursor_leave(); c.cursor = 0; c.dirty = true; return; }
                _ => {}
            }
        }
        match op {
            14..=19 => {
                let picking = c.tools.picking;
                c.tools.action(b, op, x, y);
                if c.tools.picking != picking {
                    b.cursor_leave();
                }
            }
            1=>b.new_tab(&home()),
            2=>b.activate(arg as usize),
            3=>b.close(arg as usize),
            4=>b.history_move(-1),
            5=>b.history_move(1),
            6=>b.reload(),
            7=>if let Some(url)=destination(text){b.go(&url)}else{b.warn("Enter an HTTP or HTTPS address without credentials.")},
            8=>b.star(),
            9=>b.go(&home()),
            10 => b.background_tab(text),
            11 => b.cancel_context(),
            13 => b.stop_loading(),
            12 => if let Some(t) = b.tabs.get(arg as usize) {
                let url = t.url.clone();
                if url == "blood://newtab" { b.new_tab(&home()); }
                else if let Some(url) = destination(&url) { b.new_tab(&url); }
            },
            20..=23 => {
                if op != 23 && c.buttons == 0 && c.bars.pointer(
                    if arg == 2 || arg == 4 { 22 } else { op }, [x, y], mods & 8 != 0
                ) {
                    b.cursor_leave();
                    sync_cursor(c);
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
                    b.cursor_capture();
                } else if op == 21 {
                    if c.buttons & bit == 0 { return; }
                    c.buttons &= !bit;
                }
                let kind = ["mousePressed","mouseReleased","mouseMoved","mouseWheel"][(op-20) as usize];
                let sent = b.command("Input.dispatchMouseEvent",json!({"type":kind,"x":x,"y":y,"deltaX":dx,"deltaY":dy,
                    "button":button,"buttons":c.buttons,
                    "clickCount":if bit == 0 {0} else {(arg >> 8).max(1)},"modifiers":mods}));
                if op == 22 {
                    if c.tools.picking {
                        b.cursor_leave();
                    } else {
                        // Re-arm capture if a leave event cleared it while a
                        // button is still held over the page.
                        if c.buttons != 0 {
                            b.cursor_capture();
                        }
                        b.cursor_move(x, y);
                    }
                } else if op == 23 && sent != 0 && !c.tools.picking {
                    // Coalesce stationary cursor refreshes for the whole
                    // scroll burst (including full-repaint scrolls).
                    b.cursor_scrolled(x, y);
                } else if op == 21 && c.buttons == 0 && !c.tools.picking && x >= 0. && y >= 0. {
                    b.cursor_release(x, y);
                }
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
            31 | 32 => {
                b.cursor_leave();
                c.bars.pointer(op, [x, y], false);
            }
            33 => {
                b.move_tab((arg & 0xffff_ffff) as usize, (arg >> 32) as usize);
                c.dirty = true;
            }
            90 if c.test=>b.evaluate_check("document.body.style.background==='blue' && document.querySelector('input').value==='Blood' && scrollY>0"),
            _=>{}
        }
        sync_cursor(c);
    });
}

#[cfg(test)]
mod tests {
    use super::action_repaints;

    #[test]
    fn pure_page_input_and_async_actions_do_not_request_a_repaint() {
        // Actions that synchronously change state the Blood UI reads.
        for op in [2, 4, 5, 6, 7, 8, 9, 11, 14, 15, 16, 17, 18, 19] {
            assert!(action_repaints(op), "op {op} changes visible state");
        }
        // No-ops and fire-and-forget CDP requests; their events, frames,
        // replies (or explicit paths such as op 33) drive the next repaint.
        for op in [0, 1, 3, 10, 12, 13, 20, 21, 22, 23, 24, 25, 26, 27, 31, 32, 33, 90] {
            assert!(
                !action_repaints(op),
                "op {op} must not force an immediate repaint"
            );
        }
    }
}
