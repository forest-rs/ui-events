// Copyright 2026 the UI Events Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Support routines for converting text-input data from [`winit_core`].

extern crate alloc;
use alloc::{string::ToString, vec, vec::Vec};

use ui_events::text::{CompositionState, TextInputEvent, TextInsertEvent, TextRange};
use winit_core::event::Ime;

/// Convert a non-lifecycle [`winit_core::event::Ime`] payload to text input events.
///
/// This maps commit, preedit, and surrounding-delete payloads. Lifecycle
/// notifications such as [`Ime::Enabled`] and [`Ime::Disabled`] are left to the
/// caller.
pub fn from_winit_ime(ime: &Ime) -> Option<Vec<TextInputEvent>> {
    match ime {
        Ime::Preedit(text, selection) if !text.is_empty() => {
            let state = CompositionState::new(text.to_string());
            let state = match *selection {
                Some((start, end)) => state.try_with_selection(TextRange::new(
                    u32::try_from(start).ok()?,
                    u32::try_from(end).ok()?,
                ))?,
                None => state,
            };
            Some(vec![TextInputEvent::CompositionUpdate(state)])
        }
        Ime::Preedit(_, _) => Some(vec![TextInputEvent::CompositionEnd]),
        Ime::Commit(text) if !text.is_empty() => Some(vec![TextInputEvent::Insert(
            TextInsertEvent::new(text.to_string()),
        )]),
        Ime::DeleteSurrounding {
            before_bytes,
            after_bytes,
        } if *before_bytes > 0 || *after_bytes > 0 => {
            let before = u32::try_from(*before_bytes).ok()?;
            let after = u32::try_from(*after_bytes).ok()?;
            Some(vec![TextInputEvent::delete_surrounding_utf8(before, after)])
        }
        Ime::Commit(_) | Ime::DeleteSurrounding { .. } | Ime::Enabled | Ime::Disabled => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preedit_maps_to_composition_update() {
        assert_eq!(
            from_winit_ime(&Ime::Preedit("ni".into(), Some((2, 2)))),
            Some(vec![TextInputEvent::CompositionUpdate(
                CompositionState::new("ni").with_selection(TextRange::new(2, 2))
            )])
        );
    }

    #[test]
    fn empty_preedit_maps_to_composition_end() {
        assert_eq!(
            from_winit_ime(&Ime::Preedit("".into(), None)),
            Some(vec![TextInputEvent::CompositionEnd])
        );
    }

    #[test]
    fn preedit_rejects_invalid_selection_offsets() {
        assert_eq!(
            from_winit_ime(&Ime::Preedit("a🙂b".into(), Some((2, 5)))),
            None
        );
        assert_eq!(
            from_winit_ime(&Ime::Preedit("ni".into(), Some((0, usize::MAX)))),
            None
        );
    }

    #[test]
    fn commit_maps_to_insert() {
        assert_eq!(
            from_winit_ime(&Ime::Commit("é".into())),
            Some(vec![TextInputEvent::Insert(TextInsertEvent::new("é"))])
        );
    }

    #[test]
    fn delete_surrounding_maps_to_utf8_delete_surrounding() {
        assert_eq!(
            from_winit_ime(&Ime::DeleteSurrounding {
                before_bytes: 3,
                after_bytes: 2,
            }),
            Some(vec![TextInputEvent::delete_surrounding_utf8(3, 2)])
        );
        assert_eq!(
            from_winit_ime(&Ime::DeleteSurrounding {
                before_bytes: 0,
                after_bytes: 0,
            }),
            None
        );
    }
}
