//! Opt-in end-to-end test. Uses local documents unless BB_SMOKE_WEB is set.
use crate::{
    browser::{data_url, home, Browser},
    input::Input,
};
use eframe::egui::*;
use std::{
    fs,
    time::{Duration, Instant},
};

pub fn fixture() -> String {
    data_url(
        r#"<!doctype html><title>Input check</title><body style="margin:0;height:3000px;background:#ffeedd"><button style="width:160px;height:60px" onclick="document.body.style.background='blue';document.querySelector('input').focus()">Click</button><input>"#,
    )
}

pub struct Test {
    phase: u8,
    start: Instant,
    frames: u64,
    mode: String,
}
impl Test {
    pub fn new() -> Self {
        Self {
            phase: 0,
            start: Instant::now(),
            frames: 0,
            mode: String::new(),
        }
    }
    pub fn step(&mut self, ctx: &Context, b: &mut Browser, input: &mut Input, r: Rect) {
        ctx.request_repaint_after(Duration::from_millis(40));
        if self.start.elapsed().as_secs() > 35 || !b.fatal.is_empty() {
            let reason = format!(
                "FAIL phase {}: {} {} frames={} tabs={} current={:?} state={}",
                self.phase,
                b.fatal,
                b.tab().map(|t| t.error.as_str()).unwrap_or(""),
                b.frames,
                b.tabs.len(),
                b.current().chars().take(55).collect::<String>(),
                b.check
            );
            let _ = fs::write("desktop-smoke.txt", reason);
            ctx.send_viewport_cmd(ViewportCommand::Close);
            return;
        }
        match self.phase {
            0 if b.pixels.is_some() && b.current() == fixture() => {
                self.mode = if b.direct { "shared RGBA" } else { "PNG" }.into();
                self.frames = b.frames;
                let pos = r.min + vec2(60., 30.);
                let modifiers = Modifiers::NONE;
                let button = |pressed| Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers,
                };
                input.dispatch(
                    b,
                    r,
                    Some(pos),
                    &[
                        Event::PointerMoved(pos),
                        button(true),
                        button(false),
                        Event::Text("Blood".into()),
                        Event::MouseWheel {
                            unit: MouseWheelUnit::Point,
                            delta: vec2(0., -180.),
                            modifiers,
                        },
                    ],
                    modifiers,
                );
                self.phase = 1;
            }
            1 if b.frames > self.frames => {
                b.evaluate_check("[document.body.style.background,document.querySelector('input').value,scrollY]");
                self.phase = 2;
            }
            2 if !b.check.is_null() => {
                if b.check[1] != "Blood"
                    || b.check[2].as_f64().unwrap_or(0.) <= 0.
                    || b.check[0] != "blue"
                {
                    return;
                }
                b.new_tab(&home());
                self.phase = 3;
            }
            3 if b.tabs.len() == 2 && b.active == 1 && b.pixels.is_some() => {
                self.frames = b.frames;
                b.activate(0);
                self.phase = 4;
            }
            4 if b.frames > self.frames && b.active == 0 && b.pixels.is_some() => {
                b.close(0);
                self.phase = 5;
            }
            5 if b.tabs.len() == 1 && b.pixels.is_some() && b.current() == "blood://newtab" => {
                b.go(&data_url(
                    "<title>History check</title><body>Second document",
                ));
                self.phase = 8;
            }
            8 if b.current() == data_url("<title>History check</title><body>Second document") => {
                b.history_move(-1);
                self.phase = 9;
            }
            9 if b.current() == "blood://newtab" && b.pixels.is_some() => {
                self.frames = b.frames;
                b.history_move(1);
                self.phase = 10;
            }
            10 if b.frames > self.frames
                && b.current() == data_url("<title>History check</title><body>Second document") =>
            {
                self.frames = b.frames;
                b.history_move(-1);
                self.phase = 11;
            }
            11 if b.frames > self.frames
                && b.current() == "blood://newtab"
                && !b.tab().unwrap().loading =>
            {
                ctx.send_viewport_cmd(ViewportCommand::Screenshot(Default::default()));
                self.phase = 6;
            }
            6 => {
                let image = ctx.input(|i| {
                    i.events.iter().find_map(|e| {
                        if let Event::Screenshot { image, .. } = e {
                            Some(image.clone())
                        } else {
                            None
                        }
                    })
                });
                if let Some(img) = image {
                    let mut enc = png::Encoder::new(
                        fs::File::create("desktop-smoke.png").unwrap(),
                        img.width() as u32,
                        img.height() as u32,
                    );
                    enc.set_color(png::ColorType::Rgba);
                    let bytes: Vec<_> = img.pixels.iter().flat_map(|p| p.to_array()).collect();
                    enc.write_header()
                        .unwrap()
                        .write_image_data(&bytes)
                        .unwrap();
                    // The new tab logo is white; the shortcut tiles are red.
                    // Require the themed page background as well as the tiles.
                    let brand = img
                        .pixels
                        .iter()
                        .filter(|c| c.r() > 160 && c.g() < 65 && c.b() < 100)
                        .count();
                    let frame = img
                        .pixels
                        .iter()
                        .filter(|c| {
                            c.r().abs_diff(87) < 6
                                && c.g().abs_diff(15) < 6
                                && c.b().abs_diff(19) < 6
                        })
                        .count();
                    if brand < 300 || frame < img.pixels.len() / 4 {
                        self.phase = 11;
                        self.frames = 0;
                        return;
                    }
                    if std::env::var_os("BB_SMOKE_WEB").is_some() {
                        b.check = serde_json::Value::Null;
                        b.go("https://example.com/");
                        self.phase = 12;
                    } else {
                        self.pass(ctx, b);
                    }
                }
            }
            12 if b.current() == "https://example.com/" && !b.tab().unwrap().loading => {
                b.evaluate_check("document.body.innerText.length > 10 && document.title");
                self.phase = 13;
            }
            13 if b.check == "Example Domain" => self.pass(ctx, b),
            _ => {}
        }
    }
    fn pass(&mut self, ctx: &Context, b: &Browser) {
        let report = format!(
            "PASS {}: click, typing, scroll, {} frames, tab creation, switching, close, history back/forward and themed new tab; final check {}",
            self.mode, b.frames, b.check
        );
        fs::write("desktop-smoke.txt", report).unwrap();
        self.phase = 7;
        ctx.send_viewport_cmd(ViewportCommand::Close);
    }
}
