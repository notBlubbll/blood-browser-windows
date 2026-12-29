#![windows_subsystem = "windows"]
mod browser;
mod engine;
mod input;
mod smoke;
mod surface;
use browser::{destination, home, Browser};
use eframe::egui::*;
use serde_json::json;

const BAR: Color32 = Color32::from_rgb(111, 22, 28);
const DARK: Color32 = Color32::from_rgb(87, 15, 19);
const ACCENT: Color32 = Color32::from_rgb(255, 195, 199);

fn main() -> eframe::Result {
    let test = std::env::args().nth(1).as_deref() == Some("--smoke");
    let start = if test {
        smoke::fixture()
    } else {
        std::env::args()
            .nth(1)
            .and_then(|s| destination(&s))
            .unwrap_or_else(home)
    };
    let opts = eframe::NativeOptions {
        viewport: ViewportBuilder::default()
            .with_inner_size([1120., 760.])
            .with_min_inner_size([580., 360.])
            .with_icon(icon()),
        ..Default::default()
    };
    eframe::run_native(
        "Blood Desktop",
        opts,
        Box::new(move |cc| {
            let ctx = &cc.egui_ctx;
            ctx.set_visuals(Visuals::dark());
            ctx.style_mut(|s| {
                s.visuals.selection.bg_fill = Color32::from_rgb(153, 55, 62);
                s.visuals.widgets.hovered.bg_stroke = Stroke::NONE;
                s.visuals.widgets.inactive.bg_stroke = Stroke::NONE;
                s.visuals.override_text_color = Some(Color32::WHITE);
                s.spacing.item_spacing = vec2(5., 4.);
            });
            let wake = ctx.clone();
            Ok(Box::new(Desktop {
                browser: Browser::new(start, move || wake.request_repaint()),
                texture: None,
                rendered: 0,
                input: Default::default(),
                focus: false,
                panel: None,
                test: test.then(smoke::Test::new),
            }))
        }),
    )
}

fn icon() -> IconData {
    let mut rgba = Vec::new();
    for y in 0..64 {
        for x in 0..64 {
            let dx = (x as f32 - 31.5).abs();
            let fill = if y < 28 {
                dx < y as f32 * 0.73
            } else {
                dx * dx + (y as f32 - 38.).powi(2) < 23. * 23.
            };
            rgba.extend_from_slice(if fill {
                &[207, 36, 72, 255]
            } else {
                &[0, 0, 0, 0]
            });
        }
    }
    IconData {
        rgba,
        width: 64,
        height: 64,
    }
}

struct Desktop {
    browser: Browser,
    texture: Option<TextureHandle>,
    rendered: u64,
    input: input::Input,
    focus: bool,
    panel: Option<bool>,
    test: Option<smoke::Test>,
}

fn tool(ui: &mut Ui, glyph: &str, label: &str) -> bool {
    let (r, response) = ui.allocate_exact_size(vec2(32., 32.), Sense::click());
    let p = ui.painter();
    let c = r.center();
    let color = if glyph == "★" {
        ACCENT
    } else {
        Color32::from_rgb(225, 224, 233)
    };
    let stroke = Stroke::new(1.7_f32, color);
    if response.hovered() {
        p.rect_filled(r, 8., Color32::from_white_alpha(26));
    }
    let line = |coords: &[(f32, f32)]| {
        p.add(Shape::line(
            coords.iter().map(|&(x, y)| c + vec2(x, y)).collect(),
            stroke,
        ));
    };
    match glyph {
        "←" | "→" => {
            let d = if glyph == "←" { 1. } else { -1. };
            line(&[(7. * d, 0.), (-7. * d, 0.)]);
            line(&[(-d, -6.), (-7. * d, 0.), (-d, 6.)]);
        }
        "↻" => {
            p.add(Shape::line(
                (0..=24)
                    .map(|i| c + Vec2::angled(0.35 + i as f32 * 0.215) * 7.)
                    .collect(),
                stroke,
            ));
            line(&[(5., -10.), (5., -5.), (0., -5.)]);
        }
        "⌂" => {
            line(&[(-9., 0.), (0., -8.), (9., 0.)]);
            line(&[
                (-6., -2.),
                (-6., 7.),
                (-2., 7.),
                (-2., 2.),
                (2., 2.),
                (2., 7.),
                (6., 7.),
                (6., -2.),
            ]);
        }
        "☰" => line(&[
            (-6., -8.),
            (6., -8.),
            (6., 8.),
            (0., 4.),
            (-6., 8.),
            (-6., -8.),
        ]),
        "◷" => {
            p.circle_stroke(c, 8., stroke);
            line(&[(0., -5.), (0., 0.), (4., 2.)]);
        }
        "★" | "☆" => {
            let points = (0..10)
                .map(|i| {
                    c + Vec2::angled(
                        -std::f32::consts::FRAC_PI_2 + i as f32 * std::f32::consts::PI / 5.,
                    ) * if i % 2 == 0 { 9. } else { 4.5 }
                })
                .collect();
            p.add(Shape::closed_line(points, stroke));
        }
        "+" => {
            line(&[(-6., 0.), (6., 0.)]);
            line(&[(0., -6.), (0., 6.)]);
        }
        _ => {
            line(&[(-5., -5.), (5., 5.)]);
            line(&[(-5., 5.), (5., -5.)]);
        }
    }
    response.on_hover_text(label).clicked()
}

impl Desktop {
    fn shortcuts(&mut self, ctx: &Context) {
        let hit = |m, k| ctx.input_mut(|i| i.consume_key(m, k));
        let b = &mut self.browser;
        if hit(Modifiers::CTRL, Key::L) || hit(Modifiers::NONE, Key::F6) {
            self.focus = true;
        }
        if hit(Modifiers::CTRL, Key::T) {
            b.new_tab(&home());
            self.focus = true;
        }
        if hit(Modifiers::CTRL, Key::W) {
            b.close(b.active);
        }
        if hit(Modifiers::CTRL, Key::D) {
            b.star();
        }
        if hit(Modifiers::CTRL, Key::H) {
            self.panel = Some(false);
        }
        if hit(Modifiers::CTRL, Key::Tab) && !b.tabs.is_empty() {
            b.activate((b.active + 1) % b.tabs.len());
        }
        if hit(Modifiers::CTRL, Key::R) || hit(Modifiers::NONE, Key::F5) {
            b.command("Page.reload", json!({}));
        }
        if hit(Modifiers::ALT, Key::ArrowLeft) {
            b.history_move(-1);
        }
        if hit(Modifiers::ALT, Key::ArrowRight) {
            b.history_move(1);
        }
    }

    fn tabs(&mut self, ui: &mut Ui) {
        let b = &mut self.browser;
        ui.horizontal_centered(|ui| {
            let (r, _) = ui.allocate_exact_size(vec2(29., 26.), Sense::hover());
            let c = r.center() + vec2(0., 3.);
            ui.painter().circle_filled(c, 7., ACCENT);
            ui.painter().add(Shape::convex_polygon(
                vec![c + vec2(-6., -3.), c + vec2(0., -13.), c + vec2(6., -3.)],
                ACCENT,
                Stroke::NONE,
            ));
            let w =
                ((ui.available_width() - 50.) / b.tabs.len().max(1) as f32 - 6.).clamp(92., 224.);
            ScrollArea::horizontal()
                .id_salt("tabs")
                .max_width(ui.available_width() - 42.)
                .auto_shrink([true, false])
                .scroll_bar_visibility(scroll_area::ScrollBarVisibility::AlwaysHidden)
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        for i in 0..b.tabs.len() {
                            let tab = &b.tabs[i];
                            let title = if tab.url == "blood://newtab" {
                                "New tab"
                            } else if tab.title.is_empty() {
                                &tab.url
                            } else {
                                &tab.title
                            };
                            let title = title.to_owned();
                            let active = i == b.active;
                            let (r, _) = ui.allocate_exact_size(vec2(w, 33.), Sense::hover());
                            let area = ui.interact(
                                r.shrink2(vec2(15., 0.)).translate(vec2(-15., 0.)),
                                ui.id().with(("select", i)),
                                Sense::click(),
                            );
                            let close = ui.interact(
                                Rect::from_center_size(
                                    r.right_center() - vec2(15., 0.),
                                    vec2(24., 24.),
                                ),
                                ui.id().with(("close", i)),
                                Sense::click(),
                            );
                            let paint = ui.painter();
                            paint.rect_filled(
                                r,
                                8.,
                                if active {
                                    BAR
                                } else if area.hovered() {
                                    Color32::from_gray(52)
                                } else {
                                    DARK
                                },
                            );
                            if active {
                                paint.rect_filled(
                                    Rect::from_min_size(r.min + vec2(11., 14.), vec2(5., 5.)),
                                    3.,
                                    ACCENT,
                                );
                            }
                            paint
                                .with_clip_rect(
                                    r.shrink2(vec2(14., 0.))
                                        .intersect(ui.clip_rect())
                                        .intersect(Rect::from_min_max(
                                            r.min,
                                            r.max - vec2(30., 0.),
                                        )),
                                )
                                .text(
                                    r.left_center() + vec2(21., 0.),
                                    Align2::LEFT_CENTER,
                                    title,
                                    FontId::proportional(14.),
                                    if active {
                                        Color32::WHITE
                                    } else {
                                        Color32::LIGHT_GRAY
                                    },
                                );
                            if close.hovered() {
                                paint.circle_filled(
                                    close.rect.center(),
                                    10.,
                                    Color32::from_gray(80),
                                );
                            }
                            paint.text(
                                close.rect.center(),
                                Align2::CENTER_CENTER,
                                "×",
                                FontId::proportional(17.),
                                Color32::LIGHT_GRAY,
                            );
                            if area.clicked() {
                                b.activate(i);
                            }
                            if close.clicked() || area.middle_clicked() {
                                b.close(i);
                            }
                        }
                    });
                });
            if tool(ui, "+", "New tab  Ctrl+T") {
                b.new_tab(&home());
                self.focus = true;
            }
        });
    }

    fn toolbar(&mut self, ui: &mut Ui) {
        let b = &mut self.browser;
        ui.horizontal_centered(|ui| {
            if tool(ui, "←", "Back  Alt+Left") {
                b.history_move(-1);
            }
            if tool(ui, "→", "Forward  Alt+Right") {
                b.history_move(1);
            }
            if tool(ui, "↻", "Reload  Ctrl+R") {
                b.command("Page.reload", json!({}));
            }
            if tool(ui, "⌂", "Home") {
                b.go(&home());
            }
            let w = ui.available_width() - 120.;
            let mut field = TextEdit::singleline(&mut b.address)
                .id_salt("address")
                .hint_text("Search DuckDuckGo or enter a URL")
                .font(FontId::proportional(15.))
                .desired_width(w - 26.)
                .margin(Margin::symmetric(12, 7))
                .background_color(Color32::from_rgb(60, 29, 33))
                .show(ui);
            if self.focus || field.response.gained_focus() {
                self.focus = false;
                self.input.focused = false;
                field.response.request_focus();
                let end = text::CCursor::new(b.address.chars().count());
                field
                    .state
                    .cursor
                    .set_char_range(Some(text::CCursorRange::two(text::CCursor::new(0), end)));
                field.state.store(ui.ctx(), field.response.id);
            }
            b.editing = field.response.has_focus();
            if field.response.lost_focus() {
                if ui.input(|i| i.key_pressed(Key::Enter)) {
                    if let Some(url) = destination(&b.address) {
                        b.go(&url);
                    } else {
                        b.warn("Enter an HTTP or HTTPS address without credentials.");
                    }
                } else {
                    b.address = b.current();
                }
            }
            let star = if b.bookmarks.contains(&b.current()) {
                "★"
            } else {
                "☆"
            };
            if tool(ui, star, "Bookmark  Ctrl+D") {
                b.star();
            }
            if tool(ui, "☰", "Bookmarks") {
                self.panel = if self.panel == Some(true) {
                    None
                } else {
                    Some(true)
                };
            }
            if tool(ui, "◷", "Session history  Ctrl+H") {
                self.panel = if self.panel == Some(false) {
                    None
                } else {
                    Some(false)
                };
            }
        });
    }
}

impl eframe::App for Desktop {
    fn update(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        if self.browser.drain() {
            ctx.request_repaint();
        }
        if self.browser.closed {
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
        if let Some(text) = self.browser.clipboard.take() {
            ctx.copy_text(text);
        }
        if let Some(p) = &self.browser.pixels {
            if self.rendered != self.browser.frames {
                let image = ColorImage::from_rgba_premultiplied(p.size, &p.rgba);
                if let Some(tex) = &mut self.texture {
                    tex.set(image, TextureOptions::LINEAR);
                } else {
                    self.texture =
                        Some(ctx.load_texture("viewport", image, TextureOptions::LINEAR));
                }
                self.rendered = self.browser.frames;
            }
        } else {
            self.texture = None;
        }
        self.shortcuts(ctx);
        TopBottomPanel::top("tabs")
            .exact_height(42.)
            .frame(
                Frame::new()
                    .fill(DARK)
                    .inner_margin(Margin::symmetric(9, 4)),
            )
            .show(ctx, |ui| self.tabs(ui));
        TopBottomPanel::top("navigation")
            .exact_height(48.)
            .frame(
                Frame::new()
                    .fill(BAR)
                    .inner_margin(Margin::symmetric(10, 6)),
            )
            .show(ctx, |ui| self.toolbar(ui));
        let b = &mut self.browser;
        if let Some(saved) = self.panel {
            SidePanel::right("library")
                .default_width(260.)
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        ui.heading(if saved {
                            "Bookmarks"
                        } else {
                            "Session history"
                        });
                        if tool(ui, "×", "Close") {
                            self.panel = None;
                        }
                    });
                    ui.separator();
                    ScrollArea::vertical().show(ui, |ui| {
                        let entries = if saved { &b.bookmarks } else { &b.history };
                        let mut go = None;
                        if entries.is_empty() {
                            ui.label(if saved {
                                "Use Ctrl+D to save this page."
                            } else {
                                "No pages visited yet."
                            });
                        }
                        for url in entries {
                            if ui
                                .add_sized([ui.available_width(), 30.], Button::new(url).truncate())
                                .on_hover_text(url)
                                .clicked()
                            {
                                go = Some(url.clone());
                            }
                        }
                        if let Some(url) = go.and_then(|u| destination(&u)) {
                            b.go(&url);
                            self.panel = None;
                        }
                    });
                });
        }
        TopBottomPanel::bottom("status")
            .exact_height(24.)
            .frame(
                Frame::new()
                    .fill(BAR)
                    .inner_margin(Margin::symmetric(12, 3)),
            )
            .show(ctx, |ui| {
                ui.horizontal_centered(|ui| {
                    if b.tab().is_some_and(|t| t.loading) {
                        ui.spinner();
                        ui.small("Loading");
                    } else {
                        ui.small(if b.pixels.is_none() {
                            "Blood Desktop"
                        } else if b.direct {
                            "Blood  ·  Shared RGBA"
                        } else {
                            "Blood  ·  PNG"
                        });
                    }
                    if let Some(t) = b.tab().filter(|t| !t.error.is_empty()) {
                        ui.colored_label(ACCENT, &t.error);
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.small("Experimental  /  No sandbox");
                    });
                });
            });
        CentralPanel::default()
            .frame(Frame::new().fill(DARK))
            .show(ctx, |ui| {
                let r = ui.max_rect();
                let limit = surface::LIMIT;
                let size = [
                    (r.width().round() as usize).clamp(1, limit),
                    (r.height().round() as usize).clamp(1, limit),
                ];
                b.resize(size, (ctx.pixels_per_point() * 96.0).round() as u32);
                if !b.fatal.is_empty() {
                    ui.centered_and_justified(|ui| ui.colored_label(ACCENT, &b.fatal));
                } else if let Some(tex) = self.texture.as_ref().filter(|_| b.pixels.is_some()) {
                    ui.painter().image(
                        tex.id(),
                        r,
                        Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
                        Color32::WHITE,
                    );
                    let (events, hover, mods) =
                        ctx.input(|i| (i.events.clone(), i.pointer.hover_pos(), i.modifiers));
                    if let Some(url) = b.context_link.clone() {
                        let popup = Area::new(Id::new("context-menu"))
                            .order(Order::Foreground)
                            .default_pos(hover.unwrap_or(r.center()))
                            .movable(false)
                            .show(ctx, |ui| {
                                Frame::popup(ui.style()).show(ui, |ui| {
                                    if !url.is_empty()
                                        && ui.button("Open link in new tab").clicked()
                                    {
                                        b.background_tab(&url);
                                        b.cancel_context();
                                    }
                                    if ui.button("Back").clicked() {
                                        b.history_move(-1);
                                        b.cancel_context();
                                    }
                                    if ui.button("Reload").clicked() {
                                        b.command("Page.reload", json!({}));
                                        b.cancel_context();
                                    }
                                    if ui.button("Copy selection").clicked() {
                                        b.copy();
                                        b.cancel_context();
                                    }
                                })
                            });
                        if popup.response.clicked_elsewhere()
                            || ctx.input(|i| i.key_pressed(Key::Escape))
                        {
                            b.cancel_context();
                        }
                    } else {
                        self.input.dispatch(b, r, hover, &events, mods);
                    }
                } else {
                    ui.centered_and_justified(|ui| ui.spinner());
                }
                if let Some(test) = &mut self.test {
                    test.step(ctx, b, &mut self.input, r);
                }
            });
    }
}
