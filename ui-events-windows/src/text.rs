// Copyright 2026 the UI Events Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Support routines for converting text-input/IME data from the raw Win32 API.

use std::ptr::null_mut;

use dpi::{Position, Size};
use ui_events::text::{
    CompositionState, TextInputEvent, TextInsertEvent, TextRange, TextTargetRange,
};
use windows_sys::Win32::Foundation::{HWND, LPARAM, POINT, RECT};
use windows_sys::Win32::UI::Input::Ime::{
    ATTR_TARGET_CONVERTED, ATTR_TARGET_NOTCONVERTED, GCS_COMPATTR, GCS_COMPCLAUSE,
    GCS_COMPREADATTR, GCS_COMPREADCLAUSE, GCS_COMPREADSTR, GCS_COMPSTR, GCS_CURSORPOS,
    GCS_DELTASTART, GCS_RESULTCLAUSE, GCS_RESULTREADCLAUSE, GCS_RESULTREADSTR, GCS_RESULTSTR, HIMC,
    IACE_CHILDREN, IACE_DEFAULT, ImmAssociateContextEx, ImmGetCompositionStringW, ImmGetContext,
    ImmReleaseContext, ImmSetCandidateWindow, ImmSetCompositionWindow,
};
use windows_sys::Win32::UI::Input::Ime::{CANDIDATEFORM, CFS_EXCLUDE, CFS_POINT, COMPOSITIONFORM};

/// Incrementally decodes the UTF-16 code units delivered by `WM_CHAR`.
#[derive(Debug, Default)]
pub(crate) struct WmCharDecoder {
    pending_high_surrogate: Option<u16>,
}

impl WmCharDecoder {
    /// Decode one `WM_CHAR` UTF-16 code unit.
    pub(crate) fn push(&mut self, code_unit: u16) -> Option<String> {
        if (0xd800..=0xdbff).contains(&code_unit) {
            self.pending_high_surrogate = Some(code_unit);
            return None;
        }

        if (0xdc00..=0xdfff).contains(&code_unit) {
            let high = self.pending_high_surrogate.take()?;
            return String::from_utf16(&[high, code_unit]).ok();
        }

        self.pending_high_surrogate = None;
        char::from_u32(u32::from(code_unit)).map(|ch| ch.to_string())
    }
}

/// Translate one Unicode-window `WM_CHAR` code unit into committed text.
pub(crate) fn from_wm_char(decoder: &mut WmCharDecoder, code_unit: u16) -> Option<TextInputEvent> {
    let text = decoder.push(code_unit)?;
    text.chars()
        .all(|ch| !ch.is_control())
        .then(|| TextInputEvent::Insert(TextInsertEvent::new(text)))
}

/// A short-lived handle to a window's input context, used to read the in-progress
/// IME composition string.
struct ImeContext {
    hwnd: HWND,
    himc: HIMC,
}

impl ImeContext {
    /// # Safety
    ///
    /// `hwnd` must be a valid window handle for the window that received the `WM_IME_*` message
    /// currently being processed.
    unsafe fn current(hwnd: HWND) -> Option<Self> {
        // SAFETY: `hwnd` is a valid window handle.
        let himc = unsafe { ImmGetContext(hwnd) };
        if himc.is_null() {
            None
        } else {
            Some(Self { hwnd, himc })
        }
    }

    /// Get the in-progress (not yet committed) composition string, along with the byte-offset range
    /// of the "targeted" (currently being converted) clause, if any.
    fn get_composing_text_and_cursor(&self) -> Option<(String, Option<usize>, Option<usize>)> {
        let text = self.get_composition_string(GCS_COMPSTR)?;
        let attrs = self.get_composition_data(GCS_COMPATTR).unwrap_or_default();

        let mut first = None;
        let mut last = None;
        let mut boundary_before_char = 0;
        let mut attr_idx = 0;

        for ch in text.chars() {
            let Some(attr) = attrs.get(attr_idx).copied() else {
                break;
            };

            let char_is_targeted = matches!(
                attr as u32,
                ATTR_TARGET_CONVERTED | ATTR_TARGET_NOTCONVERTED
            );

            if first.is_none() && char_is_targeted {
                first = Some(boundary_before_char);
            } else if first.is_some() && last.is_none() && !char_is_targeted {
                last = Some(boundary_before_char);
            }

            boundary_before_char += ch.len_utf8();
            attr_idx += ch.len_utf16();
        }

        if first.is_some() && last.is_none() {
            last = Some(text.len());
        } else if first.is_none() {
            // The IME hasn't split words and selected any clause yet, so try to retrieve
            // the plain cursor position instead.
            let cursor = self.get_composition_cursor(&text);
            first = cursor;
            last = cursor;
        }

        Some((text, first, last))
    }

    /// Get the just-committed composition string.
    fn get_composed_text(&self) -> Option<String> {
        self.get_composition_string(GCS_RESULTSTR)
    }

    fn get_composition_cursor(&self, text: &str) -> Option<usize> {
        // SAFETY: `self.himc` is valid.
        let cursor = unsafe { ImmGetCompositionStringW(self.himc, GCS_CURSORPOS, null_mut(), 0) };
        composition_cursor_utf8_offset(text, cursor)
    }

    fn get_composition_string(&self, gcs_mode: u32) -> Option<String> {
        let data = self.get_composition_data(gcs_mode)?;
        // TODO: use this once MSRV is bumped to 1.88
        // let (data, tail) = data.as_chunks::<2>();
        // if !tail.is_empty() {
        //     return None;
        // }
        // let wchs = data.into_iter().map(u16::from_ne_bytes);

        if data.len() % 2 != 0 {
            return None;
        }
        let wchs = data
            .iter()
            .step_by(2)
            .zip(data.iter().skip(1).step_by(2))
            .map(|(a, b)| u16::from_ne_bytes([*a, *b]));

        char::decode_utf16(wchs).collect::<Result<String, _>>().ok()
    }

    fn get_composition_data(&self, gcs_mode: u32) -> Option<Vec<u8>> {
        // SAFETY: `self.himc` is valid.
        let size = match unsafe { ImmGetCompositionStringW(self.himc, gcs_mode, null_mut(), 0) } {
            0 => return Some(Vec::new()),
            size if size < 0 => return None,
            size => size,
        };

        let mut buf = vec![0; size as _];
        // SAFETY: `buf` has at least `size` bytes of spare capacity.
        let size = unsafe {
            ImmGetCompositionStringW(self.himc, gcs_mode, buf.as_mut_ptr().cast(), size as _)
        };

        (size >= 0).then(|| {
            buf.resize(size as _, 0);
            buf
        })
    }

    fn set_cursor_area(&self, position: Position, size: Size, scale_factor: f64) {
        let (composition, candidate) = ime_forms(position, size, scale_factor);
        // SAFETY: `self.himc` is valid and both forms live for the duration of their calls.
        unsafe {
            ImmSetCompositionWindow(self.himc, &composition);
            ImmSetCandidateWindow(self.himc, &candidate);
        }
    }
}

impl Drop for ImeContext {
    fn drop(&mut self) {
        // SAFETY: `self.himc` was obtained from a matching `ImmGetContext` call with `self.hwnd`.
        unsafe { ImmReleaseContext(self.hwnd, self.himc) };
    }
}

/// Associate or disassociate the window's default IMM32 input context.
///
/// # Safety
///
/// `hwnd` must be a valid window handle owned by the calling thread.
pub(crate) unsafe fn set_ime_allowed(hwnd: HWND, allowed: bool) -> bool {
    let flags = if allowed { IACE_DEFAULT } else { IACE_CHILDREN };
    // SAFETY: `hwnd` is valid. A null `HIMC` is required when restoring the default context and
    // disassociates the context when applying `IACE_CHILDREN`.
    unsafe { ImmAssociateContextEx(hwnd, null_mut(), flags) != 0 }
}

/// Set the client-space area used for IMM32 composition and candidate UI.
///
/// # Safety
///
/// `hwnd` must be a valid window handle owned by the calling thread.
pub(crate) unsafe fn set_ime_cursor_area(
    hwnd: HWND,
    position: Position,
    size: Size,
    scale_factor: f64,
) {
    // SAFETY: `hwnd` is valid.
    if let Some(ctx) = unsafe { ImeContext::current(hwnd) } {
        ctx.set_cursor_area(position, size, scale_factor);
    }
}

/// Read a committed string that remains available at the end of a composition.
///
/// # Safety
///
/// `hwnd` must be a valid handle to the window receiving `WM_IME_ENDCOMPOSITION`.
pub(crate) unsafe fn composed_text(hwnd: HWND) -> Option<String> {
    // SAFETY: `hwnd` is valid.
    unsafe { ImeContext::current(hwnd) }?.get_composed_text()
}

pub(crate) fn ime_forms(
    position: Position,
    size: Size,
    scale_factor: f64,
) -> (COMPOSITIONFORM, CANDIDATEFORM) {
    let position = position.to_physical::<i32>(scale_factor);
    let size = size.to_physical::<i32>(scale_factor);
    let right = position.x.saturating_add(size.width.max(0));
    let bottom = position.y.saturating_add(size.height.max(0));
    let area = RECT {
        left: position.x,
        top: position.y,
        right,
        bottom,
    };

    (
        COMPOSITIONFORM {
            dwStyle: CFS_POINT,
            ptCurrentPos: POINT {
                x: position.x,
                y: bottom,
            },
            rcArea: RECT::default(),
        },
        CANDIDATEFORM {
            dwIndex: 0,
            dwStyle: CFS_EXCLUDE,
            ptCurrentPos: POINT {
                x: position.x,
                y: position.y,
            },
            rcArea: area,
        },
    )
}

/// Convert a `WM_IME_COMPOSITION` message's composition data into text input events.
///
/// `lparam` is the bitmask of `GCS_*` flags describing which composition strings changed.
///
/// # Safety
///
/// `hwnd` must be a valid handle to the window that received this message.
#[expect(
    clippy::cast_possible_truncation,
    reason = "System provided value, should be no data loss."
)]
pub(crate) unsafe fn from_imm(hwnd: HWND, lparam: LPARAM) -> Option<Vec<TextInputEvent>> {
    let flags = lparam as u32;
    // With no GCS flags, Windows explicitly cancels the current preedit.
    // Cursor and attribute changes can arrive without a new GCS_COMPSTR.
    // https://learn.microsoft.com/en-us/windows/win32/intl/wm-ime-composition
    if flags & COMPOSITION_FLAGS == 0 {
        return Some(vec![TextInputEvent::CompositionEnd]);
    }
    // SAFETY: `hwnd` is a valid window handle.
    let ctx = unsafe { ImeContext::current(hwnd) }?;
    let result = if flags & GCS_RESULTSTR != 0 {
        ctx.get_composed_text()
    } else {
        None
    };
    let composition = if flags & PREEDIT_FLAGS != 0 {
        ctx.get_composing_text_and_cursor()
    } else {
        None
    };
    ime_events(flags, result, composition)
}

const PREEDIT_FLAGS: u32 = GCS_COMPSTR | GCS_COMPATTR | GCS_COMPCLAUSE | GCS_CURSORPOS;
const COMPOSITION_FLAGS: u32 = PREEDIT_FLAGS
    | GCS_COMPREADSTR
    | GCS_COMPREADATTR
    | GCS_COMPREADCLAUSE
    | GCS_DELTASTART
    | GCS_RESULTSTR
    | GCS_RESULTCLAUSE
    | GCS_RESULTREADSTR
    | GCS_RESULTREADCLAUSE;

/// Convert an IMM32 `GCS_CURSORPOS` UTF-16 code-unit offset into a UTF-8 byte offset.
fn composition_cursor_utf8_offset(text: &str, cursor_utf16: i32) -> Option<usize> {
    let cursor_utf16 = u32::try_from(cursor_utf16).ok()?;
    TextTargetRange::utf16_code_units(cursor_utf16, cursor_utf16)
        .to_range_in(text)
        .map(|range| range.start)
}

fn ime_events(
    flags: u32,
    result: Option<String>,
    composition: Option<(String, Option<usize>, Option<usize>)>,
) -> Option<Vec<TextInputEvent>> {
    if flags & COMPOSITION_FLAGS == 0 {
        return Some(vec![TextInputEvent::CompositionEnd]);
    }
    let mut events = Vec::with_capacity(2);
    if flags & GCS_RESULTSTR != 0 {
        if let Some(text) = result.filter(|text| !text.is_empty()) {
            events.push(TextInputEvent::Insert(TextInsertEvent::new(text)));
        }
    }
    if flags & PREEDIT_FLAGS != 0 {
        if let Some((text, first, last)) = composition {
            if text.is_empty() {
                events.push(TextInputEvent::CompositionEnd);
            } else {
                let mut state = CompositionState::new(text);
                if let Some((start, end)) = first.zip(last) {
                    let selection = u32::try_from(start)
                        .ok()
                        .zip(u32::try_from(end).ok())
                        .and_then(|(start, end)| {
                            state.clone().try_with_selection(TextRange::new(start, end))
                        });
                    if let Some(selected) = selection {
                        state = selected;
                    }
                }
                events.push(TextInputEvent::CompositionUpdate(state));
            }
        }
    }

    (!events.is_empty()).then_some(events)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ime_caret_and_attribute_changes_update_unchanged_preedit() {
        for flags in [GCS_CURSORPOS, GCS_COMPATTR, GCS_COMPCLAUSE] {
            let events = ime_events(flags, None, Some(("日本".into(), Some(3), Some(3))))
                .expect("a caret or attribute change must update the existing composition");
            assert!(
                matches!(events.as_slice(), [TextInputEvent::CompositionUpdate(state)]
                if state.text == "日本" && state.selection == Some(TextRange::new(3, 3)))
            );
        }
    }

    #[test]
    fn ime_zero_flags_cancel_preedit_without_reading_context() {
        assert_eq!(
            ime_events(0, None, None),
            Some(vec![TextInputEvent::CompositionEnd])
        );
        assert_eq!(ime_events(GCS_COMPREADSTR, None, None), None);
    }

    #[test]
    fn wm_char_decodes_surrogate_pairs() {
        let mut decoder = WmCharDecoder::default();

        assert_eq!(decoder.push(0xd83d), None);
        assert_eq!(decoder.push(0xde42).as_deref(), Some("🙂"));
    }

    #[test]
    fn wm_char_filters_editing_control_characters() {
        let mut decoder = WmCharDecoder::default();

        assert_eq!(from_wm_char(&mut decoder, u16::from(b'\x08')), None);
        assert_eq!(
            from_wm_char(&mut decoder, u16::from(b'a')),
            Some(TextInputEvent::Insert(TextInsertEvent::new("a")))
        );
    }

    #[test]
    fn composition_cursor_converts_utf16_code_units_to_utf8_bytes() {
        assert_eq!(composition_cursor_utf8_offset("", 0), Some(0));
        assert_eq!(composition_cursor_utf8_offset("", 1), None);

        assert_eq!(composition_cursor_utf8_offset("日本", 0), Some(0));
        assert_eq!(composition_cursor_utf8_offset("日本", 1), Some(3));
        assert_eq!(composition_cursor_utf8_offset("日本", 2), Some(6));

        // '🙂' is 2 UTF-16 code units (a surrogate pair) and 4 UTF-8 bytes.
        assert_eq!(composition_cursor_utf8_offset("a🙂b", 0), Some(0));
        assert_eq!(composition_cursor_utf8_offset("a🙂b", 1), Some(1));
        assert_eq!(composition_cursor_utf8_offset("a🙂b", 2), None);
        assert_eq!(composition_cursor_utf8_offset("a🙂b", 3), Some(5));
        assert_eq!(composition_cursor_utf8_offset("a🙂b", 4), Some(6));
        assert_eq!(composition_cursor_utf8_offset("a🙂b", 5), None);
        assert_eq!(composition_cursor_utf8_offset("a🙂b", -1), None);
    }
}
