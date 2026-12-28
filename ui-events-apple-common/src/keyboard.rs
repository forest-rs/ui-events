// Copyright 2026 the UI Events Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

use ui_events::keyboard::{Key, NamedKey};

/// Build an Apple logical key value from named and character information.
///
/// AppKit and UIKit report the produced text as a string, which may contain
/// multiple Unicode scalars. An empty produced string denotes a dead key.
/// `unmodified_characters` is used only when the platform did not provide a
/// produced string.
pub fn key_from_apple_strings(
    named: Option<NamedKey>,
    characters: Option<&str>,
    unmodified_characters: Option<&str>,
) -> Key {
    if let Some(named) = named.filter(|named| *named != NamedKey::Unidentified) {
        return Key::Named(named);
    }

    match characters {
        Some("") => Key::Named(NamedKey::Dead),
        Some(characters) => Key::Character(characters.into()),
        None => unmodified_characters
            .filter(|characters| !characters.is_empty())
            .map_or(Key::Named(NamedKey::Unidentified), |characters| {
                Key::Character(characters.into())
            }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn produced_strings_are_preserved_without_scalar_counting() {
        assert_eq!(
            key_from_apple_strings(None, Some("e\u{301}"), Some("e")),
            Key::Character("e\u{301}".into())
        );
    }

    #[test]
    fn empty_produced_string_is_a_dead_key() {
        assert_eq!(
            key_from_apple_strings(None, Some(""), Some("e")),
            Key::Named(NamedKey::Dead)
        );
    }

    #[test]
    fn named_keys_take_priority_over_character_data() {
        assert_eq!(
            key_from_apple_strings(Some(NamedKey::Enter), Some("\r"), None),
            Key::Named(NamedKey::Enter)
        );
    }

    #[test]
    fn unidentified_hid_usage_does_not_discard_produced_text() {
        assert_eq!(
            key_from_apple_strings(Some(NamedKey::Unidentified), Some("文"), None),
            Key::Character("文".into())
        );
    }
}
