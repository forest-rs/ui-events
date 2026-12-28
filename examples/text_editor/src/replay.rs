// Copyright 2026 the UI Events Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Replay translated native operations against the same editor and selection.

use super::*;
use ui_events_apple_common::text as apple;
use ui_events_wayland::text_input::WaylandTextInputBatch;
use ui_events_web::text as web;
use ui_events_windows::tsf;
use ui_events_winit::{WindowEventReducer, WindowEventTranslation};
use winit::event::{Ime, WindowEvent};

fn sample() -> Editor {
    let mut editor = Editor::new("a🙂b");
    editor.apply_edit_command(EditCommandEvent::MoveLeft);
    editor.apply_edit_command(EditCommandEvent::MoveLeftAndModifySelection);
    assert_eq!(editor.committed(), ("a🙂b", 5, 1));
    editor
}

#[test]
fn five_paths_replace_one_selection_once() {
    let mut winit = Vec::new();
    let mut reducer = WindowEventReducer::default();
    let preedit = Ime::Preedit("ni".into(), Some((2, 2)));
    for (time, ime) in [(1, preedit), (2, Ime::Commit("に".into()))] {
        let Some(WindowEventTranslation::Text(batch)) =
            reducer.reduce(1.0, &WindowEvent::Ime(ime), time)
        else {
            panic!("expected translated IME batch")
        };
        winit.extend(batch);
    }
    let mut start = WaylandTextInputBatch::default();
    start.set_preedit(Some("ni"), 2, 2).unwrap();
    let mut finish = WaylandTextInputBatch::default();
    finish.set_commit_string(Some("に"));
    let mut wayland = start.into_events(false);
    wayland.extend(finish.into_events(true));
    let native = vec![
        apple::composition_update_event_with_utf16_ranges("ni", Some(2), Some(0), Some(1), Some(2))
            .unwrap(),
        apple::text_insert_event("に"),
    ];
    let browser = vec![
        web::text_event_from_composition_type("compositionupdate", Some("ni")).unwrap(),
        web::text_event_from_composition_type("compositionend", Some("に")).unwrap(),
        web::text_event_from_input_type("insertFromComposition", Some("に"), false).unwrap(),
    ];
    let windows = vec![tsf::replace_utf16(1, 3, &[0x306B]).unwrap().into_parts().0];
    for (source, events) in [
        ("Apple", native),
        ("web", browser),
        ("Wayland", wayland),
        ("winit", winit),
        ("TSF", windows),
    ] {
        let mut editor = sample();
        for event in events {
            editor.apply_text_event(event);
        }
        assert_eq!(editor.committed(), ("aにb", 4, 4), "{source}");
        assert_eq!(editor.composition(), None, "{source}");
    }
}

#[test]
fn wayland_done_commits_and_restarts_preedit_atomically() {
    let mut editor = sample();
    editor.apply_text_event(TextInputEvent::composition("ni"));
    let mut batch = WaylandTextInputBatch::default();
    batch.set_delete_surrounding_text(1, 1);
    batch.set_commit_string(Some("に"));
    batch.set_preedit(Some("ho"), 2, 2).unwrap();
    for event in batch.into_events(true) {
        editor.apply_text_event(event);
    }
    assert_eq!(editor.committed(), ("に", 3, 3));
    assert_eq!(editor.text(), "にho");
    assert_eq!(editor.composition(), Some(3..5));
    editor.apply_text_event(TextInputEvent::CompositionEnd);
    assert_eq!(editor.text(), "に");
}

#[test]
fn moving_the_selection_inside_marked_text_preserves_it() {
    let mut editor = sample();
    editor.apply_text_event(TextInputEvent::composition("ni"));
    editor.apply_text_event(TextInputEvent::set_selection(
        TextTargetRange::utf16_code_units(2, 2),
    ));
    assert_eq!((editor.anchor(), editor.active()), (2, 2));
    assert_eq!(editor.composition(), Some(1..3));
    editor.apply_text_event(TextInputEvent::insert("に"));
    assert_eq!(editor.committed(), ("aにb", 4, 4));
}

#[test]
fn bounded_context_preserves_direction_and_whole_scalars() {
    let mut editor = sample();
    let request =
        |max_bytes| SurroundingTextRequest::new(1, 1, TextRangeEncoding::Utf16CodeUnits, max_bytes);
    assert!(editor.surrounding_text(request(3)).is_none());
    let selected = editor.surrounding_text(request(4)).unwrap();
    assert_eq!(selected.text().text(), "🙂");
    assert_eq!(
        selected.text().range(),
        TextTargetRange::utf16_code_units(1, 3)
    );
    assert_eq!(
        (selected.relative_anchor(), selected.relative_active()),
        (2, 0)
    );
    editor.apply_edit_command(EditCommandEvent::MoveRight);
    let clipped = editor.surrounding_text(request(8)).unwrap();
    assert_eq!(clipped.text().text(), "b");
    assert_eq!(
        clipped.text().range(),
        TextTargetRange::utf16_code_units(3, 4)
    );
}

#[test]
fn wayland_omits_marked_text_from_the_same_revision() {
    let mut editor = sample();
    editor.apply_text_event(TextInputEvent::composition("に"));
    let displayed = editor
        .surrounding_text(SurroundingTextRequest::new(
            10,
            10,
            TextRangeEncoding::Utf8Bytes,
            64,
        ))
        .unwrap();
    let committed =
        ui_events_wayland::text_input::surrounding_text_from_host(&editor, 10, 10).unwrap();
    assert_eq!(displayed.revision(), committed.revision());
    assert_eq!(
        (displayed.text().text(), displayed.relative_active()),
        ("aにb", 4)
    );
    assert_eq!((committed.text(), committed.cursor()), ("ab", 1));
}
