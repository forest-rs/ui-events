// Copyright 2025 the UI Events Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Exercise the same editor as the AppKit example and adapter replays without opening a window.

use anyhow::{Context, Result};
use example_text_editor::Editor;
use ui_events::edit::EditCommandEvent as Command;
use ui_events_apple_common::text as apple;
use ui_events_web::text as web;

fn main() -> Result<()> {
    // The native replacement range counts UTF-16 code units. The emoji spans
    // two. The editor's initial caret is at the end of the document.
    let mut native = Editor::new("a🙂b");
    native.apply_text_event(
        apple::composition_update_event_with_utf16_ranges("ni", Some(2), Some(0), Some(1), Some(2))
            .context("invalid native ranges")?,
    );
    assert_eq!(
        native.text(),
        "anib",
        "preedit should replace only the emoji"
    );
    native.apply_text_event(apple::text_insert_event("に"));

    // The browser host knows the selection. The composition ends before
    // the input callback commits the final text.
    let mut browser = Editor::new("a🙂b");
    browser.apply_edit_command(Command::MoveLeft);
    browser.apply_edit_command(Command::MoveLeftAndModifySelection);
    for event in [
        web::text_event_from_composition_type("compositionupdate", Some("ni"))
            .context("missing preedit")?,
        web::text_event_from_composition_type("compositionend", Some("に"))
            .context("missing composition end")?,
        web::text_event_from_input_type("insertFromComposition", Some("に"), false)
            .context("missing commit")?,
    ] {
        browser.apply_text_event(event);
    }

    for (source, editor) in [("Apple", native), ("Web", browser)] {
        assert_eq!(editor.committed(), ("aにb", 4, 4), "{source} edit");
        assert_eq!(editor.composition(), None, "{source} still has marked text");
        println!("{source} committed {}", editor.text());
    }
    Ok(())
}

#[test]
fn both_sources_replace_only_the_emoji() -> Result<()> {
    main()
}
