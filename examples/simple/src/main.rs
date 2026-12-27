// Copyright 2025 the UI Events Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Replay two input sources against one editor without opening a window.

use anyhow::{Context, Result, bail};
use ui_events::text::{TextInputEvent, TextTargetRange};
use ui_events_apple_common::text as apple;
use ui_events_web::text as web;

/// The editor owns the document and selection. Preedit is a temporary overlay.
struct Editor {
    document: String,
    selection: TextTargetRange,
    preedit: Option<String>,
}

impl Editor {
    fn new(selection: TextTargetRange) -> Self {
        Self {
            document: "a🙂b".into(),
            selection,
            preedit: None,
        }
    }

    fn apply(&mut self, event: TextInputEvent) -> Result<()> {
        match event {
            TextInputEvent::CompositionUpdate(state) => self.preedit = Some(state.text),
            TextInputEvent::CompositionEnd => self.preedit = None,
            TextInputEvent::Insert(insert) => {
                let range = insert
                    .replacement_range
                    .unwrap_or(self.selection)
                    .to_range_in(&self.document)
                    .context("invalid document range")?;
                let caret = u32::try_from(range.start + insert.text.len())?;
                self.document.replace_range(range, &insert.text);
                self.selection = TextTargetRange::utf8_bytes(caret, caret);
                self.preedit = None;
            }
            _ => bail!("this example handles only composition and insertion"),
        }
        Ok(())
    }
}

fn main() -> Result<()> {
    // The native replacement range counts UTF-16 code units. The emoji spans two.
    // It takes precedence over the editor's collapsed selection.
    let mut native = Editor::new(TextTargetRange::utf8_bytes(1, 1));
    for event in [
        apple::composition_update_event_with_utf16_selection("ni", Some(2), Some(0))
            .context("invalid preedit selection")?,
        apple::composition_end_event(),
        apple::text_insert_event_with_utf16_replacement("に", 1, 2)
            .context("invalid replacement")?,
    ] {
        native.apply(event)?;
    }

    // Here the host knows the selection. Only the input callback commits text.
    let mut browser = Editor::new(TextTargetRange::utf8_bytes(1, 5));
    for event in [
        web::text_event_from_composition_type("compositionupdate", Some("ni"))
            .context("missing preedit")?,
        web::text_event_from_composition_type("compositionend", Some("に"))
            .context("missing composition end")?,
        web::text_event_from_input_type("insertFromComposition", Some("に"), false)
            .context("missing commit")?,
    ] {
        browser.apply(event)?;
    }

    for (source, editor) in [("Apple", native), ("Web", browser)] {
        assert_eq!(
            editor.document, "aにb",
            "{source} should replace only the emoji"
        );
        assert_eq!(
            editor.selection,
            TextTargetRange::utf8_bytes(4, 4),
            "{source} should leave the caret after に"
        );
        assert_eq!(editor.preedit, None, "{source} should clear the overlay");
        println!("{source} committed {}", editor.document);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_sources_commit_once() -> Result<()> {
        main()
    }

    #[test]
    fn cancelling_preedit_preserves_the_document_and_selection() -> Result<()> {
        let mut editor = Editor::new(TextTargetRange::utf8_bytes(1, 5));
        editor.apply(TextInputEvent::composition("ni"))?;
        assert_eq!(editor.preedit.as_deref(), Some("ni"));
        editor.apply(TextInputEvent::CompositionEnd)?;
        assert_eq!(editor.preedit, None);
        assert_eq!(editor.document, "a🙂b");
        assert_eq!(editor.selection, TextTargetRange::utf8_bytes(1, 5));
        Ok(())
    }
}
