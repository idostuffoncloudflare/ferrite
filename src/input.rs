//! winit → Servo input conversion.

use egui::CursorIcon;
use servo::{Code, Cursor, Key, KeyState, KeyboardEvent, Location, Modifiers, MouseButton, NamedKey};
use winit::event::{ElementState, KeyEvent};
use winit::keyboard::{KeyLocation, ModifiersState, NamedKey as WinitNamed, PhysicalKey};

pub fn modifiers(state: ModifiersState) -> Modifiers {
    let mut out = Modifiers::empty();
    out.set(Modifiers::CONTROL, state.control_key());
    out.set(Modifiers::SHIFT, state.shift_key());
    out.set(Modifiers::ALT, state.alt_key());
    out.set(Modifiers::META, state.super_key());
    out
}

/// Both crates name keys after the W3C spec, so names convert through their text form.
pub fn keyboard(event: &KeyEvent, mods: ModifiersState) -> KeyboardEvent {
    use winit::keyboard::Key as WinitKey;
    let key = match &event.logical_key {
        WinitKey::Named(WinitNamed::Space) => Key::Character(" ".into()),
        WinitKey::Named(WinitNamed::Super) => Key::Named(NamedKey::Meta),
        WinitKey::Named(named) => {
            Key::Named(format!("{named:?}").parse().unwrap_or(NamedKey::Unidentified))
        },
        WinitKey::Character(text) => {
            // `text` has dead keys already composed into it.
            let composed = event.text.as_ref().filter(|t| {
                !mods.control_key() && !t.is_empty() && !t.chars().any(char::is_control)
            });
            Key::Character(composed.unwrap_or(text).to_string())
        },
        WinitKey::Dead(_) => Key::Named(NamedKey::Dead),
        WinitKey::Unidentified(_) => Key::Named(NamedKey::Unidentified),
    };
    let code = match event.physical_key {
        PhysicalKey::Code(winit::keyboard::KeyCode::SuperLeft) => Code::MetaLeft,
        PhysicalKey::Code(winit::keyboard::KeyCode::SuperRight) => Code::MetaRight,
        PhysicalKey::Code(code) => format!("{code:?}").parse().unwrap_or(Code::Unidentified),
        PhysicalKey::Unidentified(_) => Code::Unidentified,
    };
    KeyboardEvent::new_without_event(
        match event.state {
            ElementState::Pressed => KeyState::Down,
            ElementState::Released => KeyState::Up,
        },
        key,
        code,
        match event.location {
            KeyLocation::Standard => Location::Standard,
            KeyLocation::Left => Location::Left,
            KeyLocation::Right => Location::Right,
            KeyLocation::Numpad => Location::Numpad,
        },
        modifiers(mods),
        event.repeat,
        false,
    )
}

pub fn mouse_button(button: winit::event::MouseButton) -> MouseButton {
    use winit::event::MouseButton as B;
    match button {
        B::Left => MouseButton::Primary,
        B::Right => MouseButton::Secondary,
        B::Middle => MouseButton::Auxiliary,
        B::Back => MouseButton::Back,
        B::Forward => MouseButton::Forward,
        B::Other(n) => MouseButton::Other(n),
    }
}

pub fn cursor(cursor: Cursor) -> CursorIcon {
    match cursor {
        Cursor::None => CursorIcon::None,
        Cursor::Pointer => CursorIcon::PointingHand,
        Cursor::ContextMenu => CursorIcon::ContextMenu,
        Cursor::Help => CursorIcon::Help,
        Cursor::Progress => CursorIcon::Progress,
        Cursor::Wait => CursorIcon::Wait,
        Cursor::Cell => CursorIcon::Cell,
        Cursor::Crosshair => CursorIcon::Crosshair,
        Cursor::Text => CursorIcon::Text,
        Cursor::VerticalText => CursorIcon::VerticalText,
        Cursor::Alias => CursorIcon::Alias,
        Cursor::Copy => CursorIcon::Copy,
        Cursor::Move => CursorIcon::Move,
        Cursor::NoDrop => CursorIcon::NoDrop,
        Cursor::NotAllowed => CursorIcon::NotAllowed,
        Cursor::Grab => CursorIcon::Grab,
        Cursor::Grabbing => CursorIcon::Grabbing,
        Cursor::EResize => CursorIcon::ResizeEast,
        Cursor::NResize => CursorIcon::ResizeNorth,
        Cursor::NeResize => CursorIcon::ResizeNorthEast,
        Cursor::NwResize => CursorIcon::ResizeNorthWest,
        Cursor::SResize => CursorIcon::ResizeSouth,
        Cursor::SeResize => CursorIcon::ResizeSouthEast,
        Cursor::SwResize => CursorIcon::ResizeSouthWest,
        Cursor::WResize => CursorIcon::ResizeWest,
        Cursor::EwResize => CursorIcon::ResizeHorizontal,
        Cursor::NsResize => CursorIcon::ResizeVertical,
        Cursor::NeswResize => CursorIcon::ResizeNeSw,
        Cursor::NwseResize => CursorIcon::ResizeNwSe,
        Cursor::ColResize => CursorIcon::ResizeColumn,
        Cursor::RowResize => CursorIcon::ResizeRow,
        Cursor::AllScroll => CursorIcon::AllScroll,
        Cursor::ZoomIn => CursorIcon::ZoomIn,
        Cursor::ZoomOut => CursorIcon::ZoomOut,
        _ => CursorIcon::Default,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use winit::keyboard::KeyCode;

    #[test]
    fn key_names_match_between_crates() {
        for named in [WinitNamed::Enter, WinitNamed::Backspace, WinitNamed::ArrowLeft,
            WinitNamed::Tab, WinitNamed::Escape, WinitNamed::PageDown, WinitNamed::F5,
            WinitNamed::Delete, WinitNamed::Home, WinitNamed::Shift, WinitNamed::Control] {
            assert!(format!("{named:?}").parse::<NamedKey>().is_ok(), "{named:?}");
        }
        for code in [KeyCode::KeyA, KeyCode::Digit1, KeyCode::Enter, KeyCode::Numpad5,
            KeyCode::Semicolon, KeyCode::ArrowUp, KeyCode::ShiftLeft] {
            assert!(format!("{code:?}").parse::<Code>().is_ok(), "{code:?}");
        }
    }
}
