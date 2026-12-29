//! Page scrollbar geometry in CSS pixels. Blood owns the scroll offsets and
//! sends a new snapshot even when scrolling a solid page changes no pixels.
use crate::browser::Browser;
use ab_glyph::{point, Font, FontVec};
use serde_json::{json, Value};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

// Chromium 159 references and Windows defaults: docs/chromium-frame.md.
const INITIAL_DELAY: Duration = Duration::from_millis(250);
const REPEAT: Duration = Duration::from_millis(50);
const FADE_DELAY: Duration = Duration::from_millis(750);
const FADE: Duration = Duration::from_millis(100);
const THINNING: Duration = Duration::from_millis(100);

// Each axis expands independently, even though both share one fade timer.
// Chromium clamps an interrupted animation to the current thickness until
// the new linear ramp catches up (SingleScrollbarAnimationControllerThinning).
#[derive(Clone, Copy, Default)]
struct Expansion {
    amount: f32,
    growing: bool,
    since: Option<Instant>,
}

impl Expansion {
    fn advance(&mut self, now: Instant, grow: bool, captured: bool) -> bool {
        if captured {
            let changed = self.amount != 1.;
            *self = Self {
                amount: 1.,
                growing: true,
                since: None,
            };
            return changed;
        }
        if grow != self.growing {
            self.growing = grow;
            self.since = Some(now);
        }
        let Some(start) = self.since else {
            return false;
        };
        let t =
            (now.saturating_duration_since(start).as_secs_f32() / THINNING.as_secs_f32()).min(1.);
        self.amount = if grow {
            self.amount.max(t)
        } else {
            self.amount.min(1. - t)
        };
        if t >= 1. {
            self.since = None;
        }
        true
    }
}

fn dynamic_scrollbars() -> bool {
    use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
    let mut value = 1u32;
    let mut size = 4;
    // SAFETY: both strings are terminated, and RRF_RT_REG_DWORD restricts the
    // output to the type and size of `value`. Missing setting means dynamic.
    let error = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            windows_sys::w!("Control Panel\\Accessibility"),
            windows_sys::w!("DynamicScrollbars"),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            (&mut value as *mut u32).cast(),
            &mut size,
        )
    };
    error != 0 || value != 0
}

pub fn metrics() -> (u32, u32, bool) {
    let overlay = match std::env::var("BLOOD_DESKTOP_SCROLLBARS").as_deref() {
        Ok("device") => dynamic_scrollbars(),
        Ok("overlay") => true,
        _ => false,
    };
    (15, 10, overlay)
}

fn opacity(color: u32, alpha: f32) -> u32 {
    (color & 0x00ff_ffff) | ((((color >> 24) as f32 * alpha).round() as u32) << 24)
}

#[derive(Clone, Copy)]
struct Contrast {
    foreground: u32,
    disabled: u32,
    background: u32,
    highlight: u32,
}

fn system_contrast() -> Option<Contrast> {
    use windows_sys::Win32::{
        Graphics::Gdi::{
            GetSysColor, COLOR_BTNFACE, COLOR_BTNTEXT, COLOR_GRAYTEXT, COLOR_HIGHLIGHT,
        },
        UI::{
            Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW},
            WindowsAndMessaging::{SystemParametersInfoW, SPI_GETHIGHCONTRAST},
        },
    };
    let mut hc = HIGHCONTRASTW {
        cbSize: std::mem::size_of::<HIGHCONTRASTW>() as u32,
        dwFlags: 0,
        lpszDefaultScheme: std::ptr::null_mut(),
    };
    // SAFETY: SPI_GETHIGHCONTRAST writes exactly the sized HIGHCONTRASTW.
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            hc.cbSize,
            (&mut hc as *mut HIGHCONTRASTW).cast(),
            0,
        )
    };
    if ok == 0 || hc.dwFlags & HCF_HIGHCONTRASTON == 0 {
        return None;
    }
    let rgb = |index| {
        // SAFETY: GetSysColor takes a predefined system color index.
        let [r, g, b, _] = unsafe { GetSysColor(index) }.to_le_bytes();
        u32::from_be_bytes([255, r, g, b])
    };
    Some(Contrast {
        foreground: rgb(COLOR_BTNTEXT),
        disabled: rgb(COLOR_GRAYTEXT),
        background: rgb(COLOR_BTNFACE),
        highlight: rgb(COLOR_HIGHLIGHT),
    })
}

// NativeThemeBase::GetContrastingColorForScrollbarPart does two passes:
// first distinguish the interaction state, then prioritize track contrast.
fn luminance(color: u32) -> f32 {
    let channel = |byte: u8| {
        let v = f32::from(byte) / 255.;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    let [_, r, g, b] = color.to_be_bytes();
    0.2126 * channel(r) + 0.7152 * channel(g) + 0.0722 * channel(b)
}

fn contrast_blend(fg: u32, bg: u32, ratio: f32) -> u32 {
    let l = luminance(bg);
    let target: u32 = if l < 0.21169204 {
        0xffffffff
    } else {
        0xff202124
    };
    let mut low = 0;
    let mut high = 256;
    let mut best = target;
    while low < high {
        let a = (low + high) / 2;
        let mut bytes = fg.to_be_bytes();
        bytes[0] = 255;
        for (c, t) in bytes[1..].iter_mut().zip(&target.to_be_bytes()[1..]) {
            *c = ((u32::from(*c) * (255 - a) + u32::from(*t) * a + 127) / 255) as u8;
        }
        let candidate = u32::from_be_bytes(bytes);
        let other = luminance(candidate);
        if (l.max(other) + 0.05) / (l.min(other) + 0.05) >= ratio {
            high = a;
            best = candidate;
        } else {
            low = a + 1;
        }
    }
    best
}

// Use the local Windows font only. The package does not redistribute glyphs.
fn fluent_icons() -> Option<&'static FontVec> {
    static FONT: OnceLock<Option<FontVec>> = OnceLock::new();
    FONT.get_or_init(|| {
        let path = std::path::PathBuf::from(std::env::var_os("SystemRoot")?)
            .join("Fonts")
            .join("SegoeIcons.ttf");
        FontVec::try_from_vec(std::fs::read(path).ok()?).ok()
    })
    .as_ref()
}

#[derive(Clone, Copy, PartialEq, Debug)]
struct Id {
    node: u32,
    vertical: bool,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Part {
    Back,
    Before,
    Thumb,
    After,
    Forward,
}

#[derive(Clone, Copy)]
struct Bar {
    id: Id,
    expansion: Expansion,
    start: f32,
    cross_start: f32,
    cross: f32,
    length: f32,
    thickness: f32,
    page: f32,
    range: f32,
    min: f32,
    offset: f32,
    thin: bool,
    dark: bool,
    colors: Option<(u32, u32)>,
    corner: f32,
}

impl Bar {
    fn button(self) -> f32 {
        (if self.thin { 12f32 } else { 18f32 }).min((self.length / 2.).floor())
    }

    fn minimum_thumb(self) -> f32 {
        if self.thin {
            11.
        } else {
            17.
        }
    }

    fn arrow(self, out: &mut Vec<Mark>, forward: bool, pressed: bool, color: u32, inset: f32) {
        let width = self.thickness - 2. * inset;
        let length = self.button() - inset;
        if width < 1. || length < 1. {
            return;
        }
        let start = if forward {
            self.length - self.button()
        } else {
            inset
        };
        let scale = length.max(width) / 18.;
        let shift = if forward {
            scale.round()
        } else {
            -scale.round()
        };
        let ch = match (self.id.vertical, forward) {
            (false, false) => '\u{edd9}',
            (false, true) => '\u{edda}',
            (true, false) => '\u{eddb}',
            (true, true) => '\u{eddc}',
        };
        if let Some(font) = fluent_icons() {
            let side = ((if pressed { 8. } else { 9. }) * scale)
                .ceil()
                .min(width)
                .min(length);
            let size = side * font.height_unscaled()
                / font.units_per_em().unwrap_or(font.height_unscaled());
            let glyph = font.glyph_id(ch);
            if glyph.0 != 0 {
                if let Some(shape) =
                    font.outline_glyph(glyph.with_scale_and_position(size, point(0., side)))
                {
                    let [x, y, _, _] = self.rect(
                        start + (length - side) / 2. + shift,
                        (self.thickness - side) / 2.,
                        side,
                        side,
                    );
                    let origin = shape.px_bounds().min;
                    shape.draw(|i, j, a| {
                        fill(
                            out,
                            [x + origin.x + i as f32, y + origin.y + j as f32, 1., 1.],
                            opacity(color, a),
                            0.,
                        )
                    });
                    return;
                }
            }
        }
        // NativeThemeBase::PathForArrow, rasterized into horizontal/vertical spans.
        let mut side = ((if pressed { 7. } else { 9. }) * scale).ceil();
        side += (length.min(width) - side) % 2.;
        side = side.min(length).min(width).floor();
        let depth = (side / 2.).floor() + 1.;
        let at = start + ((length - side) / 2.).floor() + shift;
        let base = if self.id.vertical {
            side - (depth / 2.).floor() + 1.
        } else {
            side - (depth / 2.).floor()
        };
        for i in 0..depth as i32 {
            let t = i as f32;
            let span = ((side * (t + 0.5) / depth - side) / 2.).round() * 2. + side;
            let pos = if forward {
                side - base + depth - 1. - t
            } else {
                base - depth + t
            };
            fill(
                out,
                self.rect(at + pos, (self.thickness - span) / 2., 1., span),
                color,
                0.,
            );
        }
    }

    fn paint(
        self,
        out: &mut Vec<Mark>,
        hover: Option<Part>,
        down: Option<Part>,
        overlay: bool,
        alpha: f32,
        system: Option<Contrast>,
    ) {
        if alpha <= 0. {
            return;
        }
        let (normal, active, track, idle) = if let Some(c) = system {
            (c.foreground, c.highlight, c.background, c.foreground)
        } else if self.dark {
            (0xff9f9f9f, 0xffd1d1d1, 0xff2c2c2c, 0x8bffffff)
        } else {
            (0xff8b8b8b, 0xff636363, 0xfffcfcfc, 0x72000000)
        };
        let expansion = if overlay { self.expansion.amount } else { 1. };
        let minimal = overlay && hover.is_none() && down.is_none();
        let colors = self.colors.filter(|_| system.is_none());
        let ink = |part| {
            let hot = hover == Some(part) || down == Some(part);
            let foreground = if let Some((fg, bg)) = colors {
                if hot && fg >> 24 != 0 {
                    contrast_blend(contrast_blend(fg, fg, 1.8), bg, 3.)
                } else {
                    fg
                }
            } else if hot {
                active
            } else if minimal && part == Part::Thumb {
                idle
            } else {
                normal
            };
            opacity(
                foreground,
                if part == Part::Thumb {
                    alpha
                } else {
                    alpha * expansion
                },
            )
        };
        if expansion > 0. {
            let inset = if overlay { 1. } else { 0. };
            let track_alpha = alpha * expansion;
            let bg = opacity(colors.map_or(track, |colors| colors.1), track_alpha);
            let width = self.thickness - 2. * inset;
            let border = if system.is_some() {
                fill(
                    out,
                    self.rect(inset, inset, self.length - 2. * inset, width),
                    opacity(normal, track_alpha),
                    if overlay { width / 2. } else { 0. },
                );
                1.
            } else {
                0.
            };
            fill(
                out,
                self.rect(
                    inset + border,
                    inset + border,
                    self.length - 2. * (inset + border),
                    width - 2. * border,
                ),
                bg,
                if overlay { width / 2. } else { 0. },
            );
            if !overlay {
                fill(out, self.rect(self.length, 0., self.corner, width), bg, 0.);
            }
            for part in [Part::Back, Part::Forward] {
                let forward = part == Part::Forward;
                let enabled = if forward {
                    self.offset < self.range
                } else {
                    self.offset > 0.
                };
                let color = if enabled {
                    ink(part)
                } else {
                    opacity(
                        system.map_or_else(|| colors.map_or(normal, |c| c.0), |c| c.disabled),
                        track_alpha,
                    )
                };
                self.arrow(out, forward, enabled && down == Some(part), color, inset);
            }
        }
        if self.range <= 0. {
            return;
        }
        let (at, len) = self.thumb();
        let full = self.thickness.min(if self.thin { 6. } else { 9. });
        let width = (full * (0.4 + 0.6 * expansion)).ceil().min(full);
        fill(
            out,
            self.rect(at, (self.thickness + full) / 2. - width, len, width),
            ink(Part::Thumb),
            width / 2.,
        );
    }

    // Work in (along the scroll axis, across the track) throughout. The
    // horizontal version is the transpose of the vertical one.
    fn rect(self, at: f32, inset: f32, length: f32, width: f32) -> [f32; 4] {
        let along = self.start + at;
        let cross = self.cross + inset;
        if self.id.vertical {
            [cross, along, width, length]
        } else {
            [along, cross, length, width]
        }
    }

    fn parse(v: &Value, vertical: bool) -> Option<Self> {
        let m = v["metrics"].as_array()?;
        if m.len() != 12 {
            return None;
        }
        let mut a = [0f32; 12];
        for (dst, src) in a.iter_mut().zip(m) {
            *dst = src.as_f64()? as f32;
            if !dst.is_finite() {
                return None;
            }
        }
        let i = usize::from(vertical);
        let j = 1 - i;
        let thickness = a[10 + j].min(a[2 + j]);
        let length = a[2 + i] - a[10 + i];
        let page = a[6 + i];
        if thickness <= 0. || length <= 0. || page <= 0. {
            return None;
        }
        let range = (a[4 + i] - page).max(0.);
        let min = if v["back"].as_u64()? & (1 << i) != 0 {
            -range
        } else {
            0.
        };
        Some(Self {
            expansion: Expansion::default(),
            id: Id {
                node: v["node"].as_u64()?.try_into().ok()?,
                vertical,
            },
            start: a[i],
            cross_start: a[j],
            cross: a[j] + a[j + 2] - thickness,
            length,
            thickness,
            page,
            range,
            min,
            offset: (a[8 + i] - min).clamp(0., range),
            thin: v["thin"].as_bool()?,
            dark: v["dark"].as_bool()?,
            colors: if v["colors"].as_bool()? {
                Some((v["thumb"].as_u64()? as u32, v["track"].as_u64()? as u32))
            } else {
                None
            },
            corner: if vertical { a[11] } else { 0. },
        })
    }

    fn along(self, xy: [f32; 2]) -> f32 {
        xy[self.id.vertical as usize] - self.start
    }

    // cc/input/scroll_utils.cc:CalculateScrollbarThumbLength
    fn thumb(self) -> (f32, f32) {
        let button = self.button();
        let track = self.length - 2. * button;
        let len = (track * self.page / (self.range + self.page))
            .round()
            .max(self.minimum_thumb())
            .min(track);
        let travel = track - len;
        let pos = if self.range > 0. {
            (travel * (self.offset / self.range)).floor()
        } else {
            0.
        };
        (button + pos, len)
    }

    fn hit(self, xy: [f32; 2]) -> Option<Part> {
        let across = xy[(!self.id.vertical) as usize] - self.cross;
        let at = self.along(xy);
        if !(0. ..self.thickness).contains(&across) || !(0. ..self.length).contains(&at) {
            return None;
        }
        let (start, len) = self.thumb();
        Some(if at < self.button() {
            Part::Back
        } else if at >= self.length - self.button() {
            Part::Forward
        } else if at < start {
            Part::Before
        } else if at >= start + len {
            Part::After
        } else {
            Part::Thumb
        })
    }

    fn drag(self, xy: [f32; 2], grab: f32) -> f32 {
        let travel = self.length - self.button() * 2. - self.thumb().1;
        if travel <= 0. {
            return self.offset;
        }
        ((self.along(xy) - self.button() - grab) / travel).clamp(0., 1.) * self.range
    }

    fn step(self, part: Part) -> f32 {
        let page = (self.page * 0.875).floor().max(1.);
        let delta = match part {
            Part::Back => -40.,
            Part::Forward => 40.,
            Part::Before => -page,
            Part::After => page,
            Part::Thumb => 0.,
        };
        (self.offset + delta).clamp(0., self.range)
    }
}

#[derive(Clone, Copy)]
struct Press {
    id: Id,
    part: Part,
    thumb_start: Option<f32>,
    grab: f32,
    origin: f32,
    repeat: Instant,
}

#[derive(Default)]
pub struct Scrollbars {
    overlay: bool,
    flashes: std::collections::HashMap<u32, Instant>,
    loader: String,
    bars: Vec<Bar>,
    pointer: Option<[f32; 2]>,
    press: Option<Press>,
    pending: Option<(Id, f32)>,
    redraw: bool,
    pub marks: Vec<Mark>,
}

impl Scrollbars {
    pub fn new(overlay: bool) -> Self {
        Self {
            overlay,
            ..Self::default()
        }
    }

    fn alpha(&self, node: u32, now: Instant) -> f32 {
        if !self.overlay {
            return 1.;
        }
        let Some(last) = self.flashes.get(&node) else {
            return 0.;
        };
        let elapsed = now
            .saturating_duration_since(*last)
            .saturating_sub(FADE_DELAY);
        (1. - elapsed.as_secs_f32() / FADE.as_secs_f32()).max(0.)
    }

    fn hit(&self, now: Instant) -> Option<(Id, Part)> {
        let xy = self.pointer?;
        self.bars
            .iter()
            .rev()
            .filter(|b| self.alpha(b.id.node, now) > 0.)
            .find_map(|b| b.hit(xy).map(|p| (b.id, p)))
    }

    fn update(&mut self, data: Value) {
        let loader = data["loader"].as_str().unwrap_or_default();
        if loader != self.loader || data.is_null() {
            self.press = None;
            self.pending = None;
            self.flashes.clear();
            self.bars.clear();
            self.loader = loader.into();
        }
        let previous = std::mem::take(&mut self.bars);
        if let Some(list) = data["bars"].as_array() {
            for entry in list.iter().take(64) {
                for vertical in [true, false] {
                    if let Some(mut b) = Bar::parse(entry, vertical) {
                        if self.overlay {
                            if b.range <= 0. {
                                continue;
                            }
                            if let Some(old) = previous.iter().find(|old| old.id == b.id) {
                                b.expansion = old.expansion;
                                // Compare real positions, independent of the RTL range.
                                if old.offset + old.min != b.offset + b.min || old.page != b.page {
                                    self.flashes.insert(b.id.node, Instant::now());
                                }
                            }
                        }
                        self.bars.push(b);
                    }
                }
            }
        }
        self.flashes
            .retain(|node, _| self.bars.iter().any(|b| b.id.node == *node));
        if let Some(press) = self.press {
            if !self.bars.iter().any(|b| b.id == press.id) {
                self.press = None;
            }
        }
        self.redraw = true;
    }

    fn set(&mut self, id: Id, offset: f32) {
        if let Some(b) = self.bars.iter_mut().find(|b| b.id == id) {
            if offset != b.offset {
                b.offset = offset;
                self.pending = Some((id, offset + b.min));
                self.redraw = true;
            }
        }
    }

    pub fn pointer(&mut self, op: u64, xy: [f32; 2], shift: bool) -> bool {
        let now = Instant::now();
        let previous = self.hit(now);
        self.pointer = (!matches!(op, 31 | 32)).then_some(xy);
        let hit = self.hit(now);
        self.redraw |= previous != hit;
        if self.overlay && op == 22 {
            // Mouse movement can defer a pending fade on a visible scrollport.
            // A hidden overlay never intercepts input or wakes on proximity.
            for b in &self.bars {
                let cross = xy[(!b.id.vertical) as usize];
                if (0. ..b.length + b.corner).contains(&b.along(xy))
                    && (b.cross_start..b.cross + b.thickness).contains(&cross)
                {
                    if let Some(last) = self.flashes.get_mut(&b.id.node) {
                        if now.saturating_duration_since(*last) < FADE_DELAY {
                            *last = now;
                        }
                    }
                }
            }
        }
        if let Some(press) = self.press {
            if op == 21 || op == 32 {
                self.press = None;
                self.redraw = true;
            }
            if matches!(op, 21 | 22) && press.part == Part::Thumb {
                if let Some(b) = self.bars.iter().find(|b| b.id == press.id) {
                    let cross = xy[(!b.id.vertical) as usize] - b.cross;
                    let slop = 8. * b.thickness.max(17.);
                    // A round trip through thumb geometry can change 24 to
                    // 23.999992 and dispatch a spurious DOM scroll event.
                    let pos = if press.thumb_start == Some(b.along(xy))
                        || cross < -slop
                        || cross >= b.thickness + slop
                    {
                        press.origin.min(b.range)
                    } else {
                        b.drag(xy, press.grab)
                    };
                    self.set(press.id, pos);
                }
            }
            return true;
        }
        let Some((id, mut part)) = hit else {
            // The intersection between two classic scrollbars belongs to the
            // window, even though neither track extends into it.
            return !self.overlay
                && self.pointer.is_some()
                && self.bars.iter().any(|b| {
                    b.corner > 0.
                        && (b.cross..b.cross + b.thickness).contains(&xy[0])
                        && (b.length..b.length + b.corner).contains(&b.along(xy))
                });
        };
        if op == 20 {
            let b = *self.bars.iter().find(|b| b.id == id).unwrap();
            if b.range == 0. {
                return true;
            }
            let (_, len) = b.thumb();
            let thumb_start = (part == Part::Thumb).then(|| b.along(xy));
            // Preserve the fractional part of the unrounded thumb origin.
            // Otherwise a click without movement can scroll a long document.
            let travel = b.length - b.button() * 2. - len;
            let mut grab = b.along(xy) - b.button() - travel * (b.offset / b.range);
            if shift && matches!(part, Part::Before | Part::After) {
                part = Part::Thumb;
                grab = len / 2.;
                self.set(id, b.drag(xy, grab));
            } else if part != Part::Thumb {
                self.set(id, b.step(part));
            }
            self.press = Some(Press {
                id,
                part,
                thumb_start,
                grab,
                origin: b.offset,
                repeat: Instant::now() + INITIAL_DELAY,
            });
            self.redraw = true;
        }
        true
    }

    pub fn poll(&mut self, browser: &mut Browser) -> bool {
        if let Some(data) = browser.scrollbars.take() {
            self.update(data);
        }
        let now = Instant::now();
        let hot = self.hit(now);
        if self.overlay {
            self.animate(now, hot);
        }
        if let Some(press) = &mut self.press {
            if press.part != Part::Thumb && now >= press.repeat {
                press.repeat = now + REPEAT;
                let (id, part) = (press.id, press.part);
                if hot == Some((id, part)) {
                    if let Some(b) = self.bars.iter().find(|b| b.id == id) {
                        self.set(id, b.step(part));
                    }
                }
            }
        }
        if let Some((id, offset)) = self.pending.take() {
            browser.command(
                "Blood.scrollTo",
                json!({"loader":self.loader,"node":id.node,
                "vertical":id.vertical,"offset":offset}),
            );
        }
        if !std::mem::take(&mut self.redraw) {
            return false;
        }
        self.marks.clear();
        let system = system_contrast();
        for b in &self.bars {
            let hovered = hot.filter(|h| h.0 == b.id).map(|h| h.1);
            let down = self.press.filter(|p| p.id == b.id).map(|p| p.part);
            let alpha = self.alpha(b.id.node, now);
            b.paint(&mut self.marks, hovered, down, self.overlay, alpha, system);
        }
        true
    }

    fn animate(&mut self, now: Instant, hot: Option<(Id, Part)>) {
        if let Some(id) = self.press.map(|p| p.id).or(hot.map(|p| p.0)) {
            self.flashes.insert(id.node, now);
        }
        self.flashes.retain(|_, last| {
            let elapsed = now.saturating_duration_since(*last);
            self.redraw |= elapsed >= FADE_DELAY;
            elapsed < FADE_DELAY + FADE
        });
        for b in &mut self.bars {
            if !self.flashes.contains_key(&b.id.node) {
                b.expansion = Expansion::default();
                continue;
            }
            let captured = self
                .press
                .is_some_and(|p| p.id == b.id && p.part == Part::Thumb);
            let hovered = hot.is_some_and(|h| h.0 == b.id);
            // Leaving the window with an expanded thumb goes directly
            // to the fade, without first shrinking the thumb.
            if self.pointer.is_some() || captured || b.expansion.since.is_some() {
                self.redraw |= b.expansion.advance(now, hovered, captured);
            }
        }
    }
}

pub struct Mark {
    rect: [f32; 4],
    color: u32,
    radius: f32,
}

impl Mark {
    pub fn word(&self, n: u64) -> u64 {
        let [x, y, w, h] = self.rect;
        let (lo, hi) = match n {
            0 => (x.to_bits(), y),
            1 => (w.to_bits(), h),
            _ => (self.color, self.radius),
        };
        u64::from(lo) | (u64::from(hi.to_bits()) << 32)
    }
}

fn fill(out: &mut Vec<Mark>, rect: [f32; 4], color: u32, radius: f32) {
    if color >> 24 != 0 && rect[2] > 0. && rect[3] > 0. {
        out.push(Mark {
            rect,
            color,
            radius,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Value {
        json!({"loader":"a","bars":[{"node":0,"back":0,"dark":false,"thin":false,
            "colors":false,"metrics":[0,0,800,600,1600,2400,785,585,0,0,15,15]}]})
    }

    #[test]
    fn proportional_thumb_and_cross_axis_corner() {
        let data = fixture();
        let v = Bar::parse(&data["bars"][0], true).unwrap();
        let h = Bar::parse(&data["bars"][0], false).unwrap();
        assert_eq!(v.length, 585.);
        assert_eq!(h.length, 785.);
        assert_eq!(v.hit([795., 592.]), None);
        assert_eq!(h.hit([795., 592.]), None);
        let (start, len) = v.thumb();
        assert_eq!(len, ((v.length - 2. * v.button()) * 585. / 2400.).round());
        assert_eq!(v.hit([795., start + len / 2.]), Some(Part::Thumb));
        assert_eq!(v.step(Part::After), 511.);
        assert_eq!(v.step(Part::Back), 0.);
    }

    #[test]
    fn stationary_thumb_click_preserves_exact_offset() {
        let mut s = Scrollbars::default();
        let mut data = fixture();
        data["bars"][0]["metrics"] = json!([0, 0, 1120, 674, 1120, 3000, 1120, 674, 0, 24, 15, 0]);
        s.update(data);
        assert!(s.pointer(20, [1115., 65.], false));
        assert!(s.pointer(21, [1115., 65.], false));
        assert_eq!(s.pending, None);
        assert_eq!(s.bars[0].offset, 24.);
    }

    #[test]
    fn drag_outside_and_drop_on_navigation() {
        let mut s = Scrollbars::default();
        s.update(fixture());
        let b = s.bars[0];
        let (start, len) = b.thumb();
        assert!(s.pointer(20, [795., start + len / 2.], false));
        assert!(s.pointer(22, [750., 680.], false));
        assert_eq!(s.pending, Some((b.id, b.range)));
        s.update(Value::Null);
        assert!(s.press.is_none() && s.pending.is_none());
        assert!(!s.pointer(20, [795., 500.], false));
    }

    #[test]
    fn negative_horizontal_offsets_map_to_right_edge() {
        let mut d = fixture();
        d["bars"][0]["back"] = json!(1);
        let b = Bar::parse(&d["bars"][0], false).unwrap();
        assert_eq!(b.offset, b.range);
        assert_eq!(b.drag([-100., 592.], 0.) + b.min, -815.);
        assert_eq!(b.drag([900., 592.], 0.) + b.min, 0.);
    }

    #[test]
    fn fluent_paint_and_minimal_overlay() {
        let mut b = Bar::parse(&fixture()["bars"][0], true).unwrap();
        let mut marks = vec![];
        b.paint(&mut marks, None, None, false, 1., None);
        assert_eq!(marks[0].rect, [785., 0., 15., 585.]);
        assert_eq!(marks[0].color, 0xfffcfcfc);
        assert_eq!(marks.last().unwrap().rect, [788., 18., 9., 134.]);
        assert_eq!(marks.last().unwrap().color, 0xff8b8b8b);
        assert_eq!(marks.last().unwrap().radius, 4.5);
        marks.clear();
        b.dark = true;
        b.paint(&mut marks, Some(Part::Thumb), None, false, 1., None);
        assert_eq!(marks[0].color, 0xff2c2c2c);
        assert_eq!(marks.last().unwrap().color, 0xffd1d1d1);
        marks.clear();
        b.paint(&mut marks, None, None, true, 1., None);
        assert_eq!(marks.len(), 1);
        assert_eq!(marks[0].rect, [793., 18., 4., 134.]);
        assert_eq!(marks[0].color, 0x8bffffff);
    }

    #[test]
    fn author_and_system_colors() {
        let mut b = Bar::parse(&fixture()["bars"][0], true).unwrap();
        let mut marks = vec![];
        b.colors = Some((0xff808080, 0xfffcfcfc));
        b.paint(&mut marks, None, None, false, 1., None);
        assert_eq!(marks.last().unwrap().color, 0xff808080);
        marks.clear();
        b.paint(&mut marks, Some(Part::Thumb), None, false, 1., None);
        let active = marks.last().unwrap().color;
        assert_ne!(active, 0xff808080);
        assert!((luminance(0xfffcfcfc) + 0.05) / (luminance(active) + 0.05) >= 3.);
        let system = Contrast {
            foreground: 0xffffffff,
            disabled: 0xff999999,
            background: 0xff000000,
            highlight: 0xffffff00,
        };
        marks.clear();
        b.paint(&mut marks, None, Some(Part::Thumb), false, 1., Some(system));
        assert_eq!(marks[0].color, system.foreground);
        assert_eq!(marks[1].color, system.background);
        assert_eq!(marks[1].rect, [786., 1., 13., 583.]);
        assert_eq!(marks.last().unwrap().color, system.highlight);
    }

    #[test]
    fn hover_expands_only_one_axis_and_defers_fade() {
        let mut s = Scrollbars::new(true);
        s.update(fixture());
        let mut data = fixture();
        data["bars"][0]["metrics"][9] = json!(40);
        s.update(data);
        assert!(s.pointer(22, [795., 60.], false));
        let start = Instant::now();
        for i in 0..=10 {
            let now = start + THINNING * i;
            s.animate(now, s.hit(now));
        }
        assert_eq!(s.bars[0].expansion.amount, 1.);
        assert_eq!(s.bars[1].expansion.amount, 0.);
        let leave = start + THINNING * 10;
        assert_eq!(s.alpha(0, leave), 1.);
        assert!(!s.pointer(31, [0., 0.], false));
        s.animate(leave, s.hit(leave));
        assert_eq!(s.bars[0].expansion.amount, 1.);
        let end = leave + FADE_DELAY + FADE;
        s.animate(end, s.hit(end));
        assert!(s.flashes.is_empty());
        assert_eq!(s.bars[0].expansion.amount, 0.);
    }

    #[test]
    fn overlay_expansion_and_track_opacity() {
        let mut b = Bar::parse(&fixture()["bars"][0], true).unwrap();
        let start = Instant::now();
        assert!(b.expansion.advance(start, true, false));
        assert!(b.expansion.advance(start + THINNING / 2, true, false));
        assert_eq!(b.expansion.amount, 0.5);
        let mut marks = vec![];
        b.paint(&mut marks, Some(Part::Thumb), None, true, 1., None);
        assert_eq!(marks[0].color, 0x80fcfcfc);
        assert_eq!(marks.last().unwrap().rect, [790., 18., 7., 134.]);
        b.expansion.advance(start + THINNING / 2, false, false);
        assert_eq!(b.expansion.amount, 0.5);
        b.expansion.advance(start + THINNING * 2, false, false);
        assert_eq!(b.expansion.amount, 0.);
        assert!(!b.expansion.advance(start + THINNING * 3, false, false));
    }

    #[test]
    fn invisible_overlay_passes_input_until_scroll() {
        let mut s = Scrollbars::new(true);
        s.update(fixture());
        assert!(s.flashes.is_empty());
        let mut resized = fixture();
        resized["bars"][0]["metrics"][5] = json!(4000);
        s.update(resized);
        assert!(s.flashes.is_empty());
        let mut port = fixture();
        port["bars"][0]["metrics"][7] = json!(565);
        s.update(port);
        let start = s.flashes[&0];
        assert_eq!(s.alpha(0, start + FADE_DELAY), 1.);
        assert_eq!(s.alpha(0, start + FADE_DELAY + FADE / 2), 0.5);
        assert_eq!(s.alpha(0, start + FADE_DELAY + FADE), 0.);
        s.flashes.clear();
        assert!(!s.pointer(22, [795., 60.], false));
        assert!(!s.pointer(20, [795., 60.], false));
        let mut data = fixture();
        data["bars"][0]["metrics"][7] = json!(565);
        data["bars"][0]["metrics"][9] = json!(50);
        s.update(data);
        assert!(s.pointer(20, [795., 60.], false));
        assert!(s.pointer(22, [795., 500.], false));
        assert!(s.pending.unwrap().1 > 1000.);
        assert!(s.pointer(22, [200., 500.], false));
        assert_eq!(s.pending.unwrap().1, 50.);
    }

    #[test]
    fn arrow_step_shift_click_and_corner() {
        let mut s = Scrollbars::default();
        s.update(fixture());
        assert!(s.pointer(20, [795., 592.], false));
        assert!(s.press.is_none());
        assert!(s.pointer(20, [795., 580.], false));
        assert_eq!(s.pending.unwrap().1, 40.);
        s.pointer(21, [795., 580.], false);
        assert!(s.pointer(20, [795., 292.5], true));
        assert_eq!(s.pending.unwrap().1, 907.5);
        assert_eq!(s.press.unwrap().part, Part::Thumb);
    }
}
