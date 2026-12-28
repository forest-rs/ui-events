// Copyright 2026 the UI Events Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Shared editing behavior for native text examples and headless adapter replays.
//!
//! This editor keeps the marked text in the displayed UTF-8 string. The first
//! composition update snapshots the original document and directional selection
//! for cancellation. A commit replaces the mark once. Hosts that accept marked
//! text on unmark use [`Editor::apply_marked_text_event`].
//!
//! This example copies the document for rollback and navigates by Unicode
//! scalar. A toolkit can use an undo transaction and its own layout and
//! grapheme navigation while implementing the same host queries.

use std::ops::Range;

use ui_events::edit::EditCommandEvent;
use ui_events::text::{
    CompositionState, TextCursorAnchor, TextCursorPlacement, TextDeleteSurroundingEvent,
    TextInputEvent, TextRange, TextRangeEncoding, TextTargetRange,
};
use ui_text_input::{
    CompositionSnapshot, SurroundingTextProvider, SurroundingTextRequest, SurroundingTextSnapshot,
    TextInputHost, TextInputSnapshot, TextRangeConverter, TextRangeProvider, TextRangeSlice,
    TextSelection, next_utf8_boundary, previous_utf8_boundary, utf8_offset_in_encoding,
    utf8_range_to_target_range,
};

/// A small UTF-8 editor. Hosts own key interpretation, layout and focus.
#[derive(Debug)]
pub struct Editor {
    text: String,
    anchor: usize,
    active: usize,
    preedit: Option<Preedit>,
    revision: u64,
}

// Keep a copy for rollback. Real editors can use an undo transaction instead.
#[derive(Debug)]
struct Preedit {
    marked: Range<usize>,
    original: String,
    anchor: usize,
    active: usize,
}

fn units(text: &str, byte: usize, encoding: TextRangeEncoding) -> Option<u32> {
    utf8_offset_in_encoding(text, u32::try_from(byte).ok()?, encoding)
}

fn boundary(text: &str, offset: u32, encoding: TextRangeEncoding) -> Option<usize> {
    TextTargetRange {
        range: TextRange::new(offset, offset),
        encoding,
    }
    .to_range_in(text)
    .map(|r| r.start)
}

impl Default for Editor {
    fn default() -> Self {
        Self::new("Try Japanese, Chinese, Korean, emoji, or dead keys: ")
    }
}

impl Editor {
    /// Start with a document and a collapsed selection at its end.
    pub fn new(text: impl Into<String>) -> Self {
        let text = text.into();
        let caret = text.len();
        Self {
            text,
            anchor: caret,
            active: caret,
            preedit: None,
            revision: 0,
        }
    }

    fn selection_range(&self) -> Range<usize> {
        self.anchor.min(self.active)..self.anchor.max(self.active)
    }

    fn replace(&mut self, range: Range<usize>, replacement: &str) {
        let start = range.start;
        self.text.replace_range(range, replacement);
        let end = start + replacement.len();
        self.anchor = end;
        self.active = end;
        self.revision = self.revision.wrapping_add(1);
    }

    /// Document displayed by the host, including marked text.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Fixed end of the displayed selection, in UTF-8 bytes.
    pub fn anchor(&self) -> usize {
        self.anchor
    }

    /// Moving end of the displayed selection, in UTF-8 bytes.
    pub fn active(&self) -> usize {
        self.active
    }

    /// Current marked range in the displayed document.
    pub fn composition(&self) -> Option<Range<usize>> {
        self.preedit.as_ref().map(|p| p.marked.clone())
    }

    /// Token for detecting changes to text, selection or marked state.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Return committed text and its anchor and cursor before any preedit.
    pub fn committed(&self) -> (&str, usize, usize) {
        match &self.preedit {
            Some(p) => (&p.original, p.anchor, p.active),
            None => (&self.text, self.anchor, self.active),
        }
    }

    fn target(&self, explicit: Option<TextTargetRange>) -> Option<Range<usize>> {
        match explicit {
            Some(range) => range.to_range_in(&self.text),
            None => Some(self.composition().unwrap_or_else(|| self.selection_range())),
        }
    }

    /// Accept the displayed text without inserting it again (AppKit unmarkText).
    fn accept_marked_text(&mut self) {
        if self.preedit.take().is_some() {
            self.revision = self.revision.wrapping_add(1);
        }
    }

    fn cancel(&mut self) {
        if let Some(p) = self.preedit.take() {
            self.text = p.original;
            self.anchor = p.anchor;
            self.active = p.active;
            self.revision = self.revision.wrapping_add(1);
        }
    }

    /// Set the selection without losing direction or cancelling marked text.
    /// Reject the entire request if either endpoint splits a character.
    pub fn set_selection(&mut self, selection: TextSelection) -> bool {
        let Some(range) = selection.ordered_range().to_range_in(&self.text) else {
            return false;
        };
        (self.anchor, self.active) = if selection.anchor() > selection.active() {
            (range.end, range.start)
        } else {
            (range.start, range.end)
        };
        self.revision = self.revision.wrapping_add(1);
        true
    }

    // Android positions the caret relative to either side of the inserted
    // text. Clip to the document. A split scalar leaves the caret at the end.
    fn place_cursor(&mut self, start: usize, placement: TextCursorPlacement) {
        let TextCursorPlacement::Offset(offset) = placement else {
            return;
        };
        let base = match offset.relative_to {
            TextCursorAnchor::InsertedTextStart => start,
            TextCursorAnchor::InsertedTextEnd => self.active,
            _ => return,
        };
        let Some(pos) = units(&self.text, base, offset.encoding) else {
            return;
        };
        let Some(limit) = units(&self.text, self.text.len(), offset.encoding) else {
            return;
        };
        let pos = pos.saturating_add_signed(offset.value).min(limit);
        if let Some(caret) = boundary(&self.text, pos, offset.encoding) {
            self.anchor = caret;
            self.active = caret;
        }
    }

    /// Apply input from an editor where ending composition accepts the preview.
    ///
    /// Use for Apple `unmarkText` and Android `finishComposingText`. A separate
    /// cancel command still restores the original text and selection.
    pub fn apply_marked_text_event(&mut self, event: TextInputEvent) {
        match event {
            TextInputEvent::CompositionEnd => self.accept_marked_text(),
            _ => self.apply_text_event(event),
        }
    }

    /// Apply a text operation. The host handles semantic editor actions.
    /// A composition end discards provisional text. Hosts that accept the
    /// preview on unmark should use [`Self::apply_marked_text_event`] instead.
    pub fn apply_text_event(&mut self, event: TextInputEvent) {
        match event {
            TextInputEvent::Insert(insert) => {
                if let Some(range) = self.target(insert.replacement_range) {
                    let start = range.start;
                    self.replace(range, &insert.text);
                    self.preedit = None;
                    self.place_cursor(start, insert.cursor_placement);
                }
            }
            TextInputEvent::CompositionUpdate(composition) => self.apply_composition(composition),
            TextInputEvent::CompositionEnd => self.cancel(),
            TextInputEvent::SetSelection(target) => {
                self.set_selection(TextSelection::new(
                    target.range.start,
                    target.range.end,
                    target.encoding,
                ));
            }
            TextInputEvent::SetComposingRegion(target) => {
                let Some(marked) = target.to_range_in(&self.text) else {
                    return;
                };
                // Mark existing text without moving the selection.
                self.preedit = (!marked.is_empty()).then(|| Preedit {
                    marked,
                    original: self.text.clone(),
                    anchor: self.anchor,
                    active: self.active,
                });
                self.revision = self.revision.wrapping_add(1);
            }
            TextInputEvent::DeleteSurrounding(delete) => self.delete_surrounding(delete),
            TextInputEvent::DeleteBackward => self.delete_backward(),
            TextInputEvent::DeleteForward => self.delete_forward(),
            _ => {}
        }
    }

    // Validate both sides against the committed document before changing
    // either copy. A split surrogate must not cause a partial deletion.
    fn delete_surrounding(&mut self, delete: TextDeleteSurroundingEvent) {
        let (text, anchor, active) = self.committed();
        let selection = anchor.min(active)..anchor.max(active);
        let encoding = delete.encoding;
        let Some(start) = units(text, selection.start, encoding)
            .and_then(|n| n.checked_sub(delete.before_length))
            .and_then(|n| boundary(text, n, encoding))
        else {
            return;
        };
        let Some(end) = units(text, selection.end, encoding)
            .and_then(|n| n.checked_add(delete.after_length))
            .and_then(|n| boundary(text, n, encoding))
        else {
            return;
        };
        let before = selection.start - start;
        let after = end - selection.end;

        if let Some(p) = &mut self.preedit {
            // This example can map deletion through a preedit that replaces
            // the selection. Decline unrelated explicit replacement ranges.
            if self.anchor.min(self.active) < p.marked.start
                || self.anchor.max(self.active) > p.marked.end
            {
                return;
            }
            if self.text[..p.marked.start] != p.original[..selection.start]
                || self.text[p.marked.end..] != p.original[selection.end..]
            {
                return;
            }
            p.original.replace_range(selection.end..end, "");
            p.original.replace_range(start..selection.start, "");
            p.anchor -= before;
            p.active -= before;
            self.text
                .replace_range(p.marked.end..p.marked.end + after, "");
            self.text.replace_range(start..p.marked.start, "");
            p.marked.start -= before;
            p.marked.end -= before;
        } else {
            self.text.replace_range(selection.end..end, "");
            self.text.replace_range(start..selection.start, "");
        }
        self.anchor -= before;
        self.active -= before;
        self.revision = self.revision.wrapping_add(1);
    }

    fn apply_composition(&mut self, composition: CompositionState) {
        if let Some(s) = composition.selection {
            if TextTargetRange::utf8_bytes(s.start, s.end)
                .to_range_in(&composition.text)
                .is_none()
            {
                return;
            }
        }
        let Some(range) = self.target(composition.replacement_range) else {
            return;
        };
        let start = range.start;
        let marked = start..start + composition.text.len();
        if let Some(p) = &mut self.preedit {
            p.marked = marked;
        } else {
            self.preedit = Some(Preedit {
                marked,
                original: self.text.clone(),
                anchor: self.anchor,
                active: self.active,
            });
        }
        self.replace(range, &composition.text);
        if let Some(selection) = composition.selection {
            self.anchor = start + selection.start as usize;
            self.active = start + selection.end as usize;
        } else {
            self.place_cursor(start, composition.cursor_placement);
        }
    }

    /// Apply a supported editing command, returning whether it was handled.
    pub fn apply_edit_command(&mut self, command: EditCommandEvent) -> bool {
        match command {
            EditCommandEvent::DeleteBackward
            | EditCommandEvent::DeleteBackwardByDecomposingPreviousCharacter => {
                self.delete_backward();
            }
            EditCommandEvent::DeleteForward => self.delete_forward(),
            EditCommandEvent::MoveBackward | EditCommandEvent::MoveLeft => {
                self.move_backward(false);
            }
            EditCommandEvent::MoveForward | EditCommandEvent::MoveRight => {
                self.move_forward(false);
            }
            EditCommandEvent::MoveBackwardAndModifySelection
            | EditCommandEvent::MoveLeftAndModifySelection => self.move_backward(true),
            EditCommandEvent::MoveForwardAndModifySelection
            | EditCommandEvent::MoveRightAndModifySelection => self.move_forward(true),
            EditCommandEvent::MoveToBeginningOfLine => self.move_to(self.line_start(), false),
            EditCommandEvent::MoveToEndOfLine => self.move_to(self.line_end(), false),
            EditCommandEvent::MoveToBeginningOfLineAndModifySelection => {
                self.move_to(self.line_start(), true);
            }
            EditCommandEvent::MoveToEndOfLineAndModifySelection => {
                self.move_to(self.line_end(), true);
            }
            EditCommandEvent::MoveToBeginningOfDocument => self.move_to(0, false),
            EditCommandEvent::MoveToEndOfDocument => self.move_to(self.text.len(), false),
            EditCommandEvent::MoveToBeginningOfDocumentAndModifySelection => self.move_to(0, true),
            EditCommandEvent::MoveToEndOfDocumentAndModifySelection => {
                self.move_to(self.text.len(), true);
            }
            EditCommandEvent::SelectAll => {
                self.anchor = 0;
                self.active = self.text.len();
                self.finish_navigation();
            }
            EditCommandEvent::InsertNewline
            | EditCommandEvent::InsertLineBreak
            | EditCommandEvent::InsertParagraphSeparator => self.insert_literal("\n"),
            EditCommandEvent::InsertTab => self.insert_literal("\t"),
            EditCommandEvent::InsertBacktab => self.insert_literal("    "),
            EditCommandEvent::InsertDoubleQuoteIgnoringSubstitution => {
                self.insert_literal("\"");
            }
            EditCommandEvent::InsertSingleQuoteIgnoringSubstitution => {
                self.insert_literal("'");
            }
            EditCommandEvent::CancelOperation if self.preedit.is_some() => self.cancel(),
            _ => return false,
        }
        true
    }

    fn insert_literal(&mut self, text: &str) {
        let range = self.composition().unwrap_or_else(|| self.selection_range());
        self.replace(range, text);
        self.preedit = None;
    }

    fn delete_backward(&mut self) {
        let selection = self.selection_range();
        let range = if selection.is_empty() {
            let Some(start) = previous_utf8_boundary(
                &self.text,
                u32::try_from(selection.start).unwrap_or(u32::MAX),
            ) else {
                return;
            };
            start as usize..selection.end
        } else {
            selection
        };
        self.replace(range, "");
        self.preedit = None;
    }

    fn delete_forward(&mut self) {
        let selection = self.selection_range();
        let range = if selection.is_empty() {
            let Some(end) =
                next_utf8_boundary(&self.text, u32::try_from(selection.end).unwrap_or(u32::MAX))
            else {
                return;
            };
            selection.start..end as usize
        } else {
            selection
        };
        self.replace(range, "");
        self.preedit = None;
    }

    fn move_backward(&mut self, extend: bool) {
        let selection = self.selection_range();
        let next = if !extend && !selection.is_empty() {
            selection.start
        } else {
            previous_utf8_boundary(&self.text, u32::try_from(self.active).unwrap_or(u32::MAX))
                .map_or(self.active, |offset| offset as usize)
        };
        self.move_to(next, extend);
    }

    fn move_forward(&mut self, extend: bool) {
        let selection = self.selection_range();
        let next = if !extend && !selection.is_empty() {
            selection.end
        } else {
            next_utf8_boundary(&self.text, u32::try_from(self.active).unwrap_or(u32::MAX))
                .map_or(self.active, |offset| offset as usize)
        };
        self.move_to(next, extend);
    }

    fn line_start(&self) -> usize {
        self.text[..self.active].rfind('\n').map_or(0, |i| i + 1)
    }

    fn line_end(&self) -> usize {
        self.text[self.active..]
            .find('\n')
            .map_or(self.text.len(), |i| self.active + i)
    }

    fn move_to(&mut self, offset: usize, extend: bool) {
        if !extend {
            self.anchor = offset;
        }
        self.active = offset;
        self.finish_navigation();
    }

    fn finish_navigation(&mut self) {
        self.preedit = None;
        self.revision = self.revision.wrapping_add(1);
    }
}

impl TextInputHost for Editor {
    fn text_input_snapshot(&self) -> TextInputSnapshot {
        let mut snapshot = TextInputSnapshot::new()
            .with_revision(self.revision())
            .with_document_range(TextTargetRange::utf8_bytes(
                0,
                u32::try_from(self.text().len()).unwrap_or(u32::MAX),
            ))
            .with_selection(TextSelection::utf8_bytes(
                u32::try_from(self.anchor()).unwrap_or(u32::MAX),
                u32::try_from(self.active()).unwrap_or(u32::MAX),
            ));
        if let Some(range) = &self.composition() {
            let target = TextTargetRange::utf8_bytes(
                u32::try_from(range.start).unwrap_or(u32::MAX),
                u32::try_from(range.end).unwrap_or(u32::MAX),
            );
            let composition = CompositionSnapshot::new(target)
                .try_with_text(&self.text()[range.clone()])
                .expect("the editor keeps composition ranges valid");
            snapshot = snapshot.with_composition(composition);
        }
        snapshot
    }
}

impl SurroundingTextProvider for Editor {
    fn surrounding_text(&self, request: SurroundingTextRequest) -> Option<SurroundingTextSnapshot> {
        let encoding = request.encoding;
        let selection = self.selection_range();
        // Keep the entire selection, then expand by whole scalars only.
        let mut bytes = (request.max_utf8_bytes as usize).checked_sub(selection.len())?;
        let mut take = |chars: &mut dyn Iterator<Item = char>, limit: u32| {
            let mut remaining = limit as usize;
            let mut used = 0;
            for ch in chars {
                let width = match encoding {
                    TextRangeEncoding::Utf8Bytes => ch.len_utf8(),
                    TextRangeEncoding::Utf16CodeUnits => ch.len_utf16(),
                    TextRangeEncoding::UnicodeCodePoints => 1,
                };
                if width > remaining || ch.len_utf8() > bytes {
                    break;
                }
                remaining -= width;
                bytes -= ch.len_utf8();
                used += ch.len_utf8();
            }
            used
        };
        let start = selection.start
            - take(
                &mut self.text[..selection.start].chars().rev(),
                request.before_length,
            );
        let end = selection.end
            + take(
                &mut self.text[selection.end..].chars(),
                request.after_length,
            );
        let offset = |byte| units(&self.text, byte, encoding);
        let range = TextTargetRange {
            range: TextRange::new(offset(start)?, offset(end)?),
            encoding,
        };
        SurroundingTextSnapshot::new(
            self.revision,
            TextRangeSlice::new(&self.text[start..end], range)?,
            TextSelection::new(offset(self.anchor)?, offset(self.active)?, encoding),
        )
    }
}

impl TextRangeProvider for Editor {
    fn text_for_range(&self, proposed_range: TextTargetRange) -> Option<TextRangeSlice> {
        let range = proposed_range.to_range_in(self.text())?;
        TextRangeSlice::new(&self.text()[range], proposed_range)
    }
}

impl TextRangeConverter for Editor {
    fn convert_range(
        &self,
        range: TextTargetRange,
        encoding: TextRangeEncoding,
    ) -> Option<TextTargetRange> {
        let utf8 = range.to_utf8_range_in(self.text())?;
        utf8_range_to_target_range(self.text(), utf8, encoding)
    }
}

#[cfg(test)]
mod tests {
    use super::Editor;
    use ui_events::edit::EditCommandEvent;
    use ui_events::text::{CompositionState, TextInputEvent, TextRange};

    fn editor_with_caret(text: &str, caret: usize) -> Editor {
        Editor {
            text: text.into(),
            anchor: caret,
            active: caret,
            preedit: None,
            revision: 0,
        }
    }

    #[test]
    fn cancel_restores_reversed_selection_and_document() {
        let mut editor = editor_with_caret("a🙂b", 1);
        editor.anchor = 5;
        editor.apply_text_event(TextInputEvent::composition("n"));
        editor.apply_text_event(TextInputEvent::composition("ni"));
        assert!(editor.apply_edit_command(EditCommandEvent::CancelOperation));
        assert_eq!(editor.text, "a🙂b");
        assert_eq!((editor.anchor, editor.active), (5, 1));
        assert_eq!(editor.composition(), None);
    }

    #[test]
    fn clear_before_commit_replaces_the_original_selection_once() {
        let mut editor = editor_with_caret("ab", 1);
        editor.apply_text_event(TextInputEvent::composition("ni"));
        editor.apply_text_event(TextInputEvent::CompositionEnd);
        editor.apply_text_event(TextInputEvent::insert("に"));
        assert_eq!(editor.text, "aにb");
    }

    #[test]
    fn composition_snapshots_replace_the_previous_marked_text() {
        let mut editor = editor_with_caret("ab", 1);
        editor.apply_text_event(TextInputEvent::CompositionUpdate(
            CompositionState::new("🙂").with_selection(TextRange::new(4, 4)),
        ));
        assert_eq!(editor.text, "a🙂b");
        assert_eq!(editor.composition(), Some(1..5));
        assert_eq!((editor.anchor, editor.active), (5, 5));

        editor.apply_text_event(TextInputEvent::composition("日本"));
        assert_eq!(editor.text, "a日本b");
        assert_eq!(editor.composition(), Some(1..7));
    }

    #[test]
    fn committed_text_replaces_the_active_composition() {
        let mut editor = editor_with_caret("ab", 1);
        editor.apply_text_event(TextInputEvent::composition("に"));
        editor.apply_text_event(TextInputEvent::insert("日"));
        assert_eq!(editor.text, "a日b");
        assert_eq!(editor.composition(), None);
        assert_eq!((editor.anchor, editor.active), (4, 4));
    }

    #[test]
    fn line_commands_preserve_the_anchor_and_stay_on_the_active_line() {
        let mut editor = editor_with_caret("x\n🙂ab\ny", 6);
        assert!(editor.apply_edit_command(EditCommandEvent::MoveToEndOfLineAndModifySelection));
        assert_eq!((editor.anchor(), editor.active()), (6, 8));
        assert!(
            editor.apply_edit_command(EditCommandEvent::MoveToBeginningOfLineAndModifySelection)
        );
        assert_eq!((editor.anchor(), editor.active()), (6, 2));
        assert!(editor.apply_edit_command(EditCommandEvent::MoveToEndOfLine));
        assert_eq!((editor.anchor(), editor.active()), (8, 8));
        assert!(editor.apply_edit_command(EditCommandEvent::MoveToBeginningOfLine));
        assert_eq!((editor.anchor(), editor.active()), (2, 2));
    }

    #[test]
    fn navigation_and_deletion_respect_utf8_boundaries() {
        let mut editor = editor_with_caret("a🙂b", 5);
        assert!(editor.apply_edit_command(EditCommandEvent::MoveBackward));
        assert_eq!((editor.anchor, editor.active), (1, 1));
        assert!(editor.apply_edit_command(EditCommandEvent::DeleteForward));
        assert_eq!(editor.text, "ab");
        assert_eq!((editor.anchor, editor.active), (1, 1));
    }

    #[test]
    fn unmark_accepts_once_and_cancel_afterwards_does_nothing() {
        let mut editor = editor_with_caret("ab", 1);
        editor.apply_text_event(TextInputEvent::composition("に"));
        editor.apply_marked_text_event(TextInputEvent::CompositionEnd);
        let revision = editor.revision();
        editor.apply_marked_text_event(TextInputEvent::CompositionEnd);
        assert!(!editor.apply_edit_command(EditCommandEvent::CancelOperation));
        assert_eq!(editor.revision(), revision);
        assert_eq!(editor.committed(), ("aにb", 4, 4));
    }

    #[test]
    fn invalid_ranges_do_not_fall_back_to_editing_the_selection() {
        use ui_events::text::TextTargetRange;
        let mut editor = editor_with_caret("a🙂b", 5);
        let split = TextTargetRange::utf16_code_units(1, 2);
        editor.apply_text_event(TextInputEvent::replace("x", split));
        editor.apply_text_event(TextInputEvent::CompositionUpdate(
            CompositionState::new("x").with_replacement_range(split),
        ));
        let mut invalid = CompositionState::new("に");
        invalid.selection = Some(TextRange::new(1, 1));
        editor.apply_text_event(TextInputEvent::CompositionUpdate(invalid));
        assert_eq!(editor.revision(), 0);
        assert_eq!(editor.text(), "a🙂b");
    }

    #[test]
    fn surrounding_delete_updates_the_rollback_and_preserves_the_marked_selection() {
        let mut editor = editor_with_caret("A🙂xy字B", 5);
        editor.anchor = 7;
        editor.apply_text_event(TextInputEvent::CompositionUpdate(
            CompositionState::new("日本").with_selection(TextRange::new(0, 3)),
        ));
        let revision = editor.revision();
        editor.apply_text_event(TextInputEvent::delete_surrounding_utf8(4, 1));
        assert_eq!(editor.revision(), revision);
        editor.apply_text_event(TextInputEvent::delete_surrounding_utf8(4, 3));
        assert_eq!(editor.text(), "A日本B");
        assert_eq!(editor.composition(), Some(1..7));
        assert_eq!((editor.anchor(), editor.active()), (1, 4));
        assert_eq!(editor.committed(), ("AxyB", 3, 1));
        editor.apply_text_event(TextInputEvent::CompositionEnd);
        assert_eq!(editor.text(), "AxyB");
        assert_eq!((editor.anchor(), editor.active()), (3, 1));
    }
}

#[cfg(test)]
mod replay;
