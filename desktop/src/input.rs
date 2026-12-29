use crate::browser::Browser;
use eframe::egui::{self, Event, Key, Modifiers, MouseWheelUnit, PointerButton, Pos2, Rect};
use serde_json::json;

fn mods(m: Modifiers) -> u8 {
    m.alt as u8 | ((m.ctrl as u8) << 1) | ((m.mac_cmd as u8) << 2) | ((m.shift as u8) << 3)
}

fn key_name(k: Key, shift: bool) -> (String, String, u32) {
    let (name, vk) = match k {
        Key::Enter => ("Enter", 13),
        Key::Backspace => ("Backspace", 8),
        Key::Delete => ("Delete", 46),
        Key::ArrowUp => ("ArrowUp", 38),
        Key::ArrowDown => ("ArrowDown", 40),
        Key::ArrowLeft => ("ArrowLeft", 37),
        Key::ArrowRight => ("ArrowRight", 39),
        Key::Escape => ("Escape", 27),
        Key::Tab => ("Tab", 9),
        Key::Home => ("Home", 36),
        Key::End => ("End", 35),
        Key::PageUp => ("PageUp", 33),
        Key::PageDown => ("PageDown", 34),
        Key::Space => (" ", 32),
        _ => {
            let name = k.name();
            if name.len() == 1 {
                let c = name.as_bytes()[0];
                let code = if c.is_ascii_alphabetic() {
                    format!("Key{name}")
                } else {
                    format!("Digit{name}")
                };
                return (
                    if shift {
                        name.to_uppercase()
                    } else {
                        name.to_lowercase()
                    },
                    code,
                    c as u32,
                );
            }
            (name, 0)
        }
    };
    (
        name.into(),
        if k == Key::Space {
            "Space".into()
        } else {
            name.into()
        },
        vk,
    )
}

#[derive(Default)]
pub struct Input {
    buttons: u8,
    was_inside: bool,
    pub focused: bool,
}

impl Input {
    pub fn dispatch(
        &mut self,
        b: &mut Browser,
        r: Rect,
        hover: Option<Pos2>,
        events: &[Event],
        modifiers: Modifiers,
    ) {
        let [w, h] = b.size;
        let coords = |p: Pos2| {
            (
                (p.x - r.left()) * w as f32 / r.width().max(1.),
                (p.y - r.top()) * h as f32 / r.height().max(1.),
            )
        };
        for ev in events {
            match ev {
                Event::PointerMoved(pos) => {
                    let inside = r.contains(*pos);
                    if inside || self.buttons != 0 || self.was_inside {
                        let (x, y) = coords(*pos);
                        b.command("Input.dispatchMouseEvent",json!({"type":"mouseMoved","x":x,"y":y,"buttons":self.buttons,"modifiers":mods(modifiers)}));
                    }
                    self.was_inside = inside;
                }
                Event::PointerButton {
                    pos,
                    button,
                    pressed,
                    modifiers,
                } => {
                    if *pressed {
                        self.focused = r.contains(*pos);
                    }
                    let (name, bit) = match button {
                        PointerButton::Primary => ("left", 1),
                        PointerButton::Secondary => ("right", 2),
                        PointerButton::Middle => ("middle", 4),
                        PointerButton::Extra1 | PointerButton::Extra2 => {
                            if *pressed && self.focused {
                                b.history_move(if *button == PointerButton::Extra1 {
                                    -1
                                } else {
                                    1
                                });
                            }
                            continue;
                        }
                    };
                    if *pressed && !self.focused || !pressed && self.buttons & bit == 0 {
                        continue;
                    }
                    if *pressed {
                        self.buttons |= bit;
                    } else {
                        self.buttons &= !bit;
                    }
                    let (x, y) = coords(*pos);
                    if *pressed && *button == PointerButton::Secondary {
                        b.watch_context();
                    }
                    b.command("Input.dispatchMouseEvent",json!({"type":if *pressed{"mousePressed"}else{"mouseReleased"},
                        "x":x,"y":y,"buttons":self.buttons,"button":name,"clickCount":1,"modifiers":mods(*modifiers)}));
                    if !pressed && *button == PointerButton::Secondary {
                        b.finish_context();
                    }
                }
                Event::MouseWheel {
                    delta,
                    unit,
                    modifiers,
                } => {
                    let Some(pos) = hover.filter(|p| r.contains(*p)) else {
                        continue;
                    };
                    let (x, y) = coords(pos);
                    let scale = match unit {
                        MouseWheelUnit::Point => 1.,
                        MouseWheelUnit::Line => 40.,
                        MouseWheelUnit::Page => r.height(),
                    };
                    b.command(
                        "Input.dispatchMouseEvent",
                        json!({"type":"mouseWheel","x":x,"y":y,"deltaX":-delta.x*scale,
                        "deltaY":-delta.y*scale,"modifiers":mods(*modifiers)}),
                    );
                }
                Event::WindowFocused(false) => {
                    self.buttons = 0;
                }
                _ if !self.focused || b.editing => {}
                Event::Key {
                    key,
                    pressed,
                    repeat,
                    modifiers,
                    ..
                } => {
                    let (key, code, vk) = key_name(*key, modifiers.shift);
                    let text = if *pressed && vk == 13 { "\r" } else { "" };
                    b.command("Input.dispatchKeyEvent",json!({"type":if *pressed{"keyDown"}else{"keyUp"},
                        "key":key,"code":code,"text":text,"autoRepeat":repeat,"windowsVirtualKeyCode":vk,"modifiers":mods(*modifiers)}));
                }
                Event::Text(text)
                | Event::Paste(text)
                | Event::Ime(egui::ImeEvent::Commit(text)) => {
                    b.command("Input.insertText", json!({"text":text}));
                }
                Event::Copy => b.copy(),
                _ => {}
            }
        }
    }
}
