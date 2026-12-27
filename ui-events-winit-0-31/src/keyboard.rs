// Copyright 2026 the UI Events Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Support routines for converting keyboard data from [`winit_core`].

extern crate alloc;
use alloc::string::ToString;

use ui_events::keyboard::{Code, Key, KeyState, KeyboardEvent, Location, Modifiers, NamedKey};
use winit_core::event::{ElementState, KeyEvent};
use winit_core::keyboard::{KeyLocation, ModifiersState, PhysicalKey};

/// Convert a [`winit_core::event::KeyEvent`] and [`winit_core::keyboard::ModifiersState`] to a [`KeyboardEvent`].
pub fn from_winit_keyboard_event(winit_event: KeyEvent, mods: ModifiersState) -> KeyboardEvent {
    KeyboardEvent {
        key: from_winit_key(winit_event.logical_key),
        code: from_winit_code(winit_event.physical_key),
        modifiers: from_winit_modifier_state(mods),
        location: from_winit_location(winit_event.location),
        is_composing: false,
        repeat: winit_event.repeat,
        state: match winit_event.state {
            ElementState::Pressed => KeyState::Down,
            ElementState::Released => KeyState::Up,
        },
    }
}

/// Convert a [`winit_core::keyboard::KeyLocation`] to a [`ui_events::keyboard::Location`].
///
/// In `winit-core` 0.31, [`KeyLocation`] is re-exported from `keyboard-types`
/// and is the same type as [`Location`].
pub const fn from_winit_location(winit_location: KeyLocation) -> Location {
    winit_location
}

/// Convert a [`winit_core::keyboard::ModifiersState`] to a [`ui_events::keyboard::Modifiers`].
pub fn from_winit_modifier_state(modifiers_state: ModifiersState) -> Modifiers {
    let mut modifiers = Modifiers::default();
    if modifiers_state.control_key() {
        modifiers.insert(Modifiers::CONTROL);
    }
    if modifiers_state.alt_key() {
        modifiers.insert(Modifiers::ALT);
    }
    if modifiers_state.shift_key() {
        modifiers.insert(Modifiers::SHIFT);
    }
    if modifiers_state.meta_key() {
        modifiers.insert(Modifiers::META);
    }
    modifiers
}

/// Convert a [`winit_core::keyboard::Key`] to a [`ui_events::keyboard::Key`].
pub fn from_winit_key(winit_key: winit_core::keyboard::Key) -> Key {
    use winit_core::keyboard::Key as WK;
    match winit_key {
        WK::Character(c) => Key::Character(c.to_string()),
        WK::Unidentified(_) => Key::Named(NamedKey::Unidentified),
        WK::Dead(_) => Key::Named(NamedKey::Dead),
        WK::Named(k) => Key::Named(k),
    }
}

/// Convert a [`winit_core::keyboard::PhysicalKey`] to a [`ui_events::keyboard::Code`].
///
/// In `winit-core` 0.31, [`winit_core::keyboard::KeyCode`] is re-exported from
/// `keyboard-types` and is the same type as [`Code`].
pub const fn from_winit_code(physical_key: PhysicalKey) -> Code {
    match physical_key {
        PhysicalKey::Unidentified(_) => Code::Unidentified,
        PhysicalKey::Code(key_code) => key_code,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use winit_core::keyboard::{Key as WinitKey, KeyCode, NativeKey, NativeKeyCode};

    #[test]
    fn modifier_state_maps_all_standard_modifiers() {
        let mods = ModifiersState::SHIFT
            | ModifiersState::CONTROL
            | ModifiersState::ALT
            | ModifiersState::META;
        assert_eq!(
            from_winit_modifier_state(mods),
            Modifiers::SHIFT | Modifiers::CONTROL | Modifiers::ALT | Modifiers::META
        );
    }

    #[test]
    fn physical_key_maps_meta_and_unidentified() {
        assert_eq!(
            from_winit_code(PhysicalKey::Code(KeyCode::MetaLeft)),
            Code::MetaLeft
        );
        assert_eq!(
            from_winit_code(PhysicalKey::Code(KeyCode::MetaRight)),
            Code::MetaRight
        );
        assert_eq!(
            from_winit_code(PhysicalKey::Unidentified(NativeKeyCode::Unidentified)),
            Code::Unidentified
        );
    }

    #[test]
    fn logical_key_maps_character_named_dead_and_unidentified() {
        assert_eq!(
            from_winit_key(WinitKey::Character("a".into())),
            Key::Character("a".into())
        );
        assert_eq!(
            from_winit_key(WinitKey::Named(NamedKey::Enter)),
            Key::Named(NamedKey::Enter)
        );
        assert_eq!(
            from_winit_key(WinitKey::Dead(Some('´'))),
            Key::Named(NamedKey::Dead)
        );
        assert_eq!(
            from_winit_key(WinitKey::Unidentified(NativeKey::Unidentified)),
            Key::Named(NamedKey::Unidentified)
        );
    }

    #[test]
    fn keyboard_event_preserves_fields() {
        let event = KeyEvent {
            physical_key: PhysicalKey::Code(KeyCode::KeyA),
            logical_key: WinitKey::Character("A".into()),
            text: Some("A".into()),
            location: KeyLocation::Standard,
            state: ElementState::Pressed,
            repeat: true,
            text_with_all_modifiers: Some("A".into()),
            key_without_modifiers: WinitKey::Character("a".into()),
        };

        let converted = from_winit_keyboard_event(event, ModifiersState::SHIFT);
        assert_eq!(converted.code, Code::KeyA);
        assert_eq!(converted.key, Key::Character("A".into()));
        assert_eq!(converted.modifiers, Modifiers::SHIFT);
        assert_eq!(converted.location, Location::Standard);
        assert_eq!(converted.state, KeyState::Down);
        assert!(converted.repeat);
        assert!(!converted.is_composing);
    }
}
