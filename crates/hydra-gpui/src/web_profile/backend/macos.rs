//! macOS: no embedded web view yet. `open` reports a failed load, so the
//! profile page shows its normal "could not load" state instead of the web
//! profile. Everything else is inert.
use gpui::{
    App, Bounds, CursorStyle, Keystroke, Modifiers, MouseButton, Pixels, ScrollDelta, Window,
};

pub fn prepare() {}

pub fn open(_url: &str, _script: &str, _cx: &mut App) {
    super::load_failed();
}

pub fn evaluate(_script: &str) {}

pub fn paint(_bounds: Bounds<Pixels>, _window: &mut Window) {}

pub fn cursor() -> CursorStyle {
    CursorStyle::Arrow
}

pub fn set_frame(_frame: Bounds<Pixels>, _window: &mut Window) {}

pub fn show(_cx: &mut App) {}

pub fn hide(_cx: &mut App) {}

pub fn mouse_move(_position: (f32, f32), _modifiers: &Modifiers) {}

pub fn leave() {}

pub fn mouse_button(_position: (f32, f32), _button: MouseButton, _down: bool, _modifiers: &Modifiers) {}

pub fn scroll(_position: (f32, f32), _delta: ScrollDelta, _modifiers: &Modifiers) {}

pub fn focus(_focused: bool) {}

pub fn key(_keystroke: &Keystroke, _down: bool) {}
