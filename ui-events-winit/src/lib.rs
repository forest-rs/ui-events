// Copyright 2025 the UI Events Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! This crate bridges [`winit`]'s native input events (mouse, touch, keyboard, IME, etc.)
//! into the [`ui-events`] model.
//!
//! The primary entry point is [`WindowEventReducer`].
//!
//! This adapter requires `std` through winit. For a toolkit that also runs on
//! targets without `std`, depend on `ui-events` with default features disabled
//! and keep this adapter in the window host.
//!
//! Call [`WindowEventReducer::reduce`] with nanoseconds in the host clock
//! domain so input, timers, frame sampling, submission timestamps, and
//! diagnostics can share one timeline.
//! The timestamp must be real monotonic nanoseconds, not milliseconds,
//! microseconds, frame counts, or a constant value; tap counting uses
//! nanosecond-duration thresholds.
//!
//! [`ui-events`]: https://docs.rs/ui-events/

// LINEBENDER LINT SET - lib.rs - v3
// See https://linebender.org/wiki/canonical-lints/
// These lints shouldn't apply to examples or tests.
#![cfg_attr(not(test), warn(unused_crate_dependencies))]
// These lints shouldn't apply to examples.
#![warn(clippy::print_stdout, clippy::print_stderr)]
// Targeting e.g. 32-bit means structs containing usize can give false positives for 64-bit.
#![cfg_attr(target_pointer_width = "64", warn(clippy::trivially_copy_pass_by_ref))]
// END LINEBENDER LINT SET
#![no_std]

pub mod keyboard;
pub mod pointer;
pub mod text;

extern crate alloc;
use alloc::{vec, vec::Vec};

use ui_events::{
    ScrollDelta,
    keyboard::KeyboardEvent,
    pointer::{
        PointerButton, PointerButtonEvent, PointerEvent, PointerGesture, PointerGestureEvent,
        PointerId, PointerInfo, PointerScrollEvent, PointerState, PointerType, PointerUpdate,
    },
    text::TextInputEvent,
};
use winit::{
    event::{ElementState, Force, Ime, MouseScrollDelta, Touch, TouchPhase, WindowEvent},
    keyboard::ModifiersState,
};

/// Manages stateful transformations of winit [`WindowEvent`].
///
/// Store a single instance of this per window, then call [`WindowEventReducer::reduce`]
/// on each [`WindowEvent`] for that window.
/// Use the [`WindowEventTranslation`] value to receive [`PointerEvent`],
/// [`KeyboardEvent`], and text-input event batches.
///
/// This handles:
///  - [`Focused`][`WindowEvent::Focused`] (reset pointer and modifier state on focus loss)
///  - [`ModifiersChanged`][`WindowEvent::ModifiersChanged`]
///  - [`KeyboardInput`][`WindowEvent::KeyboardInput`]
///  - [`Ime`][`WindowEvent::Ime`]
///  - [`Touch`][`WindowEvent::Touch`]
///  - [`MouseInput`][`WindowEvent::MouseInput`]
///  - [`MouseWheel`][`WindowEvent::MouseWheel`]
///  - [`CursorMoved`][`WindowEvent::CursorMoved`]
///  - [`CursorEntered`][`WindowEvent::CursorEntered`]
///  - [`CursorLeft`][`WindowEvent::CursorLeft`]
///  - [`PinchGesture`][`WindowEvent::PinchGesture`]
///  - [`RotationGesture`][`WindowEvent::RotationGesture`]
#[derive(Debug, Default)]
pub struct WindowEventReducer {
    /// State of modifiers.
    modifiers: ModifiersState,
    /// State of the primary mouse pointer.
    primary_state: PointerState,
    /// Click and tap counter.
    counter: TapCounter,
    /// Whether the window currently has a non-empty IME composition.
    ime_composing: bool,
    /// Last caller-provided timestamp seen by the reducer.
    last_seen_time: Option<u64>,
}

#[allow(
    clippy::cast_possible_truncation,
    reason = "There is no alternative to truncation here."
)]
impl WindowEventReducer {
    /// Process a [`WindowEvent`].
    ///
    /// `time` is monotonic nanoseconds in the consumer's event-stream clock
    /// domain. Every [`PointerState::time`] produced by this call uses this
    /// value. Passing the host/frame clock here lets a host keep input events,
    /// timers, frame samples, submission timestamps, and diagnostics on one
    /// timeline.
    ///
    /// The reducer does not interpret `time` as wall-clock or epoch time; it
    /// only preserves ordering and relative deltas within the caller's chosen
    /// clock domain. Tap detection depends on `time` being real monotonic
    /// nanoseconds because its timeout is measured in nanoseconds.
    ///
    /// Currently winit does not expose coalesced or predicted pointer samples
    /// through this reducer. If it does in the future, each sample should keep
    /// its own platform timestamp converted into this same clock domain rather
    /// than collapsing the batch to one instant.
    pub fn reduce(
        &mut self,
        scale_factor: f64,
        we: &WindowEvent,
        time: u64,
    ) -> Option<WindowEventTranslation> {
        const PRIMARY_MOUSE: PointerInfo = PointerInfo {
            pointer_id: Some(PointerId::PRIMARY),
            // TODO: Maybe transmute device.
            persistent_device_id: None,
            pointer_type: PointerType::Mouse,
        };

        self.check_time_monotonic(time);
        self.primary_state.time = time;
        self.primary_state.scale_factor = scale_factor;

        match we {
            WindowEvent::Focused(false) => {
                self.counter.taps.clear();
                self.modifiers = ModifiersState::default();
                self.primary_state.modifiers = Default::default();
                self.primary_state.buttons = Default::default();
                self.primary_state.pressure = 0.0;
                None
            }
            WindowEvent::ModifiersChanged(m) => {
                self.modifiers = m.state();
                self.primary_state.modifiers = keyboard::from_winit_modifier_state(self.modifiers);
                None
            }
            WindowEvent::KeyboardInput { event, .. } => Some(WindowEventTranslation::Keyboard(
                keyboard::from_winit_keyboard_event(event.clone(), self.modifiers),
            )),
            WindowEvent::Ime(Ime::Enabled) => None,
            WindowEvent::Ime(Ime::Disabled) => self.end_ime_composition(),
            WindowEvent::Ime(Ime::Preedit(text, _) | Ime::Commit(text)) if text.is_empty() => {
                self.end_ime_composition()
            }
            WindowEvent::Ime(ime) => {
                // A rejected preedit must leave the host's last composition intact.
                let mut events = text::from_winit_ime(ime)?;
                if self.ime_composing && matches!(ime, Ime::Commit(_)) {
                    events.insert(0, TextInputEvent::CompositionEnd);
                }
                self.ime_composing = matches!(ime, Ime::Preedit(..));
                Some(WindowEventTranslation::Text(events))
            }
            WindowEvent::CursorEntered { .. } => Some(WindowEventTranslation::Pointer(
                PointerEvent::Enter(PRIMARY_MOUSE),
            )),
            WindowEvent::CursorLeft { .. } => Some(WindowEventTranslation::Pointer(
                PointerEvent::Leave(PRIMARY_MOUSE),
            )),
            WindowEvent::CursorMoved { position, .. } => {
                self.primary_state.position = *position;

                Some(WindowEventTranslation::Pointer(self.counter.attach_count(
                    scale_factor,
                    PointerEvent::Move(PointerUpdate {
                        pointer: PRIMARY_MOUSE,
                        current: self.primary_state.clone(),
                        coalesced: vec![],
                        predicted: vec![],
                    }),
                )))
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button,
                ..
            } => {
                let button = pointer::try_from_winit_button(*button);
                if let Some(button) = button {
                    self.primary_state.buttons.insert(button);
                }

                self.primary_state.pressure = 0.5;
                Some(WindowEventTranslation::Pointer(self.counter.attach_count(
                    scale_factor,
                    PointerEvent::Down(PointerButtonEvent {
                        pointer: PRIMARY_MOUSE,
                        button,
                        state: self.primary_state.clone(),
                    }),
                )))
            }
            WindowEvent::MouseInput {
                state: ElementState::Released,
                button,
                ..
            } => {
                let button = pointer::try_from_winit_button(*button);
                if let Some(button) = button {
                    self.primary_state.buttons.remove(button);
                }

                if self.primary_state.buttons.is_empty() {
                    self.primary_state.pressure = 0.0;
                }
                Some(WindowEventTranslation::Pointer(self.counter.attach_count(
                    scale_factor,
                    PointerEvent::Up(PointerButtonEvent {
                        pointer: PRIMARY_MOUSE,
                        button,
                        state: self.primary_state.clone(),
                    }),
                )))
            }
            WindowEvent::MouseWheel { delta, .. } => Some(WindowEventTranslation::Pointer(
                PointerEvent::Scroll(PointerScrollEvent {
                    pointer: PRIMARY_MOUSE,
                    delta: match *delta {
                        MouseScrollDelta::LineDelta(x, y) => ScrollDelta::LineDelta(x, y),
                        MouseScrollDelta::PixelDelta(p) => ScrollDelta::PixelDelta(p),
                    },
                    state: self.primary_state.clone(),
                }),
            )),
            // Winit documentation says delta can be NaN; that is totally useless, so discard.
            WindowEvent::PinchGesture { delta, .. } if delta.is_finite() => Some(
                WindowEventTranslation::Pointer(PointerEvent::Gesture(PointerGestureEvent {
                    pointer: PRIMARY_MOUSE,
                    gesture: PointerGesture::Pinch(*delta as f32),
                    state: self.primary_state.clone(),
                })),
            ),
            // Winit documentation says delta can be NaN; that is totally useless, so discard.
            WindowEvent::RotationGesture { delta, .. } if delta.is_finite() => {
                Some(WindowEventTranslation::Pointer(PointerEvent::Gesture(
                    PointerGestureEvent {
                        pointer: PRIMARY_MOUSE,
                        // Winit gives this in counterclockwise degrees.
                        gesture: PointerGesture::Rotate((-*delta).to_radians()),
                        state: self.primary_state.clone(),
                    },
                )))
            }
            WindowEvent::Touch(Touch {
                phase,
                id,
                location,
                force,
                ..
            }) => {
                let pointer = PointerInfo {
                    pointer_id: PointerId::new(id.saturating_add(1)),
                    pointer_type: PointerType::Touch,
                    persistent_device_id: None,
                };

                use TouchPhase::*;

                let state = PointerState {
                    time,
                    position: *location,
                    modifiers: self.primary_state.modifiers,
                    pressure: if matches!(phase, Ended | Cancelled) {
                        0.0
                    } else {
                        match force {
                            Some(Force::Calibrated {
                                force,
                                max_possible_force,
                                altitude_angle,
                            }) if force.is_finite()
                                && max_possible_force.is_finite()
                                && *max_possible_force > 0.0 =>
                            {
                                // Match the UIKit adapter. A stylus reports force along
                                // its axis, so project it onto the surface normal.
                                let projection = altitude_angle
                                    .filter(|a| a.is_finite())
                                    .map_or(1.0, |angle| angle.sin().clamp(0.0, 1.0));
                                ((force / max_possible_force).clamp(0.0, 1.0) * projection) as f32
                            }
                            Some(Force::Normalized(q)) if q.is_finite() => q.clamp(0.0, 1.0) as f32,
                            _ => 0.5,
                        }
                    },
                    scale_factor,
                    ..Default::default()
                };

                Some(WindowEventTranslation::Pointer(self.counter.attach_count(
                    scale_factor,
                    match phase {
                        Started => PointerEvent::Down(PointerButtonEvent {
                            pointer,
                            button: None,
                            state,
                        }),
                        Moved => PointerEvent::Move(PointerUpdate {
                            pointer,
                            current: state,
                            coalesced: vec![],
                            predicted: vec![],
                        }),
                        Cancelled => PointerEvent::Cancel(pointer),
                        Ended => PointerEvent::Up(PointerButtonEvent {
                            pointer,
                            button: None,
                            state,
                        }),
                    },
                )))
            }
            _ => None,
        }
    }

    fn end_ime_composition(&mut self) -> Option<WindowEventTranslation> {
        if self.ime_composing {
            self.ime_composing = false;
            Some(WindowEventTranslation::Text(vec![
                TextInputEvent::CompositionEnd,
            ]))
        } else {
            None
        }
    }

    fn check_time_monotonic(&mut self, time: u64) {
        if let Some(previous) = self.last_seen_time {
            debug_assert!(
                time >= previous,
                "WindowEventReducer::reduce timestamps must be monotonic nanoseconds"
            );
        }
        self.last_seen_time = Some(time);
    }
}

/// Result of [`WindowEventReducer::reduce`].
#[derive(Debug)]
pub enum WindowEventTranslation {
    /// Resulting [`KeyboardEvent`].
    Keyboard(KeyboardEvent),
    /// Resulting [`PointerEvent`].
    Pointer(PointerEvent),
    /// Resulting [`TextInputEvent`] values.
    ///
    /// This is a batch because one platform event can map to more than one
    /// normalized text event. For example, committing an active IME
    /// composition emits [`TextInputEvent::CompositionEnd`] followed by the
    /// committed [`TextInputEvent::Insert`].
    Text(Vec<TextInputEvent>),
}

#[derive(Clone, Debug)]
struct TapState {
    pointer: PointerInfo,
    button: Option<PointerButton>,
    /// Release time in nanoseconds. A held button or contact has no release yet.
    up_time: Option<u64>,
    count: u8,
    x: f64,
    y: f64,
}

#[derive(Debug, Default)]
struct TapCounter {
    taps: Vec<TapState>,
}

impl TapCounter {
    /// Enhance a pointer event with its click or tap count.
    fn attach_count(&mut self, scale_factor: f64, mut event: PointerEvent) -> PointerEvent {
        match &mut event {
            PointerEvent::Down(e) => {
                let time = e.state.time;
                let position = e.state.position;
                let slop = match e.pointer.pointer_type {
                    PointerType::Touch => 12.0,
                    PointerType::Pen => 6.0,
                    _ => 2.0,
                } * core::f64::consts::SQRT_2
                    * scale_factor;

                self.taps.retain(|tap| {
                    tap.up_time
                        .is_none_or(|up| time.saturating_sub(up) < 500_000_000)
                });
                // A new touch can have a fresh contact ID on the same device.
                // Only a completed tap can start a multi-tap sequence.
                let previous = self.taps.iter().rposition(|tap| {
                    tap.up_time.is_some()
                        && tap.button == e.button
                        && tap.pointer.pointer_type == e.pointer.pointer_type
                        && tap.pointer.persistent_device_id == e.pointer.persistent_device_id
                        && (tap.pointer.pointer_id == e.pointer.pointer_id
                            || e.pointer.pointer_type == PointerType::Touch)
                        && (tap.x - position.x).hypot(tap.y - position.y) < slop
                });
                let count = previous.map_or(1, |i| self.taps.remove(i).count.saturating_add(1));
                self.taps
                    .retain(|tap| tap.pointer != e.pointer || tap.button != e.button);
                self.taps.push(TapState {
                    pointer: e.pointer,
                    button: e.button,
                    up_time: None,
                    count,
                    x: position.x,
                    y: position.y,
                });
                e.state.count = count;
            }
            PointerEvent::Up(e) => {
                if let Some(tap) = self.taps.iter_mut().find(|tap| {
                    tap.pointer == e.pointer && tap.button == e.button && tap.up_time.is_none()
                }) {
                    tap.up_time = Some(e.state.time);
                    e.state.count = tap.count;
                }
            }
            PointerEvent::Move(update) => {
                if let Some(tap) = self
                    .taps
                    .iter()
                    .rev()
                    .find(|tap| tap.pointer == update.pointer && tap.up_time.is_none())
                {
                    update.current.count = tap.count;
                    for sample in update.coalesced.iter_mut().chain(&mut update.predicted) {
                        sample.count = tap.count;
                    }
                }
            }
            PointerEvent::Cancel(p) => self.taps.retain(|tap| tap.pointer != *p),
            PointerEvent::Leave(p) => {
                // Touch normally leaves after release. Preserve a completed tap
                // for the next contact while dropping any interrupted one.
                self.taps.retain(|tap| {
                    tap.pointer != *p
                        || (p.pointer_type == PointerType::Touch && tap.up_time.is_some())
                });
            }
            _ => {}
        }
        event
    }
}

#[cfg(test)]
mod tests {
    use ui_events::pointer::{PointerButton, PointerEvent};
    use winit::dpi::PhysicalPosition;
    use winit::event::{DeviceId, MouseButton};

    use super::*;

    #[test]
    fn ime_commit_maps_to_text_insert() {
        let mut reducer = WindowEventReducer::default();
        assert!(matches!(
            reducer.reduce(1.0, &WindowEvent::Ime(Ime::Commit("é".into())), 1),
            Some(WindowEventTranslation::Text(events))
                if matches!(events.as_slice(), [TextInputEvent::Insert(text)] if text.text == "é")
        ));
    }

    #[test]
    fn ime_commit_ends_active_composition_before_insert() {
        let mut reducer = WindowEventReducer::default();
        reducer.reduce(
            1.0,
            &WindowEvent::Ime(Ime::Preedit("ni".into(), Some((2, 2)))),
            1,
        );
        assert!(matches!(
            reducer.reduce(1.0, &WindowEvent::Ime(Ime::Commit("に".into())), 2),
            Some(WindowEventTranslation::Text(events))
                if matches!(
                    events.as_slice(),
                    [
                        TextInputEvent::CompositionEnd,
                        TextInputEvent::Insert(text),
                    ] if text.text == "に"
                )
        ));
    }

    #[test]
    fn ime_preedit_maps_to_composition_update() {
        let mut reducer = WindowEventReducer::default();
        assert!(matches!(
            reducer.reduce(
                1.0,
                &WindowEvent::Ime(Ime::Preedit("ni".into(), Some((2, 2)))),
                1,
            ),
            Some(WindowEventTranslation::Text(events))
                if matches!(
                    events.as_slice(),
                    [TextInputEvent::CompositionUpdate(state)]
                        if state.text == "ni"
                            && state.selection == Some(ui_events::text::TextRange::new(2, 2))
                )
        ));
    }

    #[test]
    fn ime_rejected_preedit_does_not_start_composition() {
        let mut reducer = WindowEventReducer::default();
        let invalid = WindowEvent::Ime(Ime::Preedit("🙂".into(), Some((1, 1))));
        assert!(reducer.reduce(1.0, &invalid, 1).is_none());
        assert!(
            reducer
                .reduce(1.0, &WindowEvent::Ime(Ime::Disabled), 2)
                .is_none()
        );
    }

    #[test]
    fn ime_empty_commit_clears_only_an_active_composition() {
        let mut reducer = WindowEventReducer::default();
        let preedit = WindowEvent::Ime(Ime::Preedit("ni".into(), None));
        let empty_commit = WindowEvent::Ime(Ime::Commit("".into()));
        reducer.reduce(1.0, &preedit, 1);
        assert!(matches!(
            reducer.reduce(1.0, &empty_commit, 2),
            Some(WindowEventTranslation::Text(events))
                if events == [TextInputEvent::CompositionEnd]
        ));
        assert!(reducer.reduce(1.0, &empty_commit, 3).is_none());
        assert!(
            reducer
                .reduce(1.0, &WindowEvent::Ime(Ime::Disabled), 4)
                .is_none()
        );
    }

    #[test]
    fn ime_clear_before_commit_ends_composition_only_once() {
        let mut reducer = WindowEventReducer::default();
        reducer.reduce(1.0, &WindowEvent::Ime(Ime::Preedit("ni".into(), None)), 1);
        assert!(matches!(
            reducer.reduce(1.0, &WindowEvent::Ime(Ime::Preedit("".into(), None)), 2),
            Some(WindowEventTranslation::Text(events))
                if events == [TextInputEvent::CompositionEnd]
        ));
        assert!(matches!(
            reducer.reduce(1.0, &WindowEvent::Ime(Ime::Commit("に".into())), 3),
            Some(WindowEventTranslation::Text(events))
                if events == [TextInputEvent::insert("に")]
        ));
    }

    #[test]
    fn ime_disabled_ends_active_composition_once() {
        let mut reducer = WindowEventReducer::default();
        reducer.reduce(
            1.0,
            &WindowEvent::Ime(Ime::Preedit("ni".into(), Some((2, 2)))),
            1,
        );
        assert!(matches!(
            reducer.reduce(1.0, &WindowEvent::Ime(Ime::Disabled), 2),
            Some(WindowEventTranslation::Text(events))
                if matches!(events.as_slice(), [TextInputEvent::CompositionEnd])
        ));
        assert!(
            reducer
                .reduce(1.0, &WindowEvent::Ime(Ime::Disabled), 3)
                .is_none()
        );
    }

    fn device_id() -> DeviceId {
        DeviceId::dummy()
    }

    fn cursor_moved(x: f64, y: f64) -> WindowEvent {
        WindowEvent::CursorMoved {
            device_id: device_id(),
            position: PhysicalPosition::new(x, y),
        }
    }

    fn mouse_input(state: ElementState, button: MouseButton) -> WindowEvent {
        WindowEvent::MouseInput {
            device_id: device_id(),
            state,
            button,
        }
    }

    #[test]
    fn reduce_uses_caller_pointer_time() {
        let mut reducer = WindowEventReducer::default();

        let event = reducer
            .reduce(2.0, &cursor_moved(12.0, 24.0), 42)
            .expect("cursor move should translate");

        let WindowEventTranslation::Pointer(PointerEvent::Move(update)) = event else {
            panic!("expected pointer move");
        };
        assert_eq!(update.current.time, 42);
        assert_eq!(update.current.scale_factor, 2.0);
        assert_eq!(update.current.position, PhysicalPosition::new(12.0, 24.0));
    }

    #[test]
    fn reduce_uses_one_clock_for_tap_counting() {
        let mut reducer = WindowEventReducer::default();

        let down = reducer
            .reduce(
                1.0,
                &mouse_input(ElementState::Pressed, MouseButton::Left),
                1_000,
            )
            .expect("mouse down should translate");
        let up = reducer
            .reduce(
                1.0,
                &mouse_input(ElementState::Released, MouseButton::Left),
                2_000,
            )
            .expect("mouse up should translate");
        let second_down = reducer
            .reduce(
                1.0,
                &mouse_input(ElementState::Pressed, MouseButton::Left),
                3_000,
            )
            .expect("second mouse down should translate");

        let WindowEventTranslation::Pointer(PointerEvent::Down(first)) = down else {
            panic!("expected first pointer down");
        };
        let WindowEventTranslation::Pointer(PointerEvent::Up(up)) = up else {
            panic!("expected pointer up");
        };
        let WindowEventTranslation::Pointer(PointerEvent::Down(second)) = second_down else {
            panic!("expected second pointer down");
        };

        assert_eq!(first.state.pressure, 0.5);
        assert_eq!(up.state.pressure, 0.0);
        assert_eq!(first.state.time, 1_000);
        assert_eq!(first.state.count, 1);
        assert_eq!(up.state.time, 2_000);
        assert_eq!(up.state.count, 1);
        assert_eq!(second.state.time, 3_000);
        assert_eq!(second.state.count, 2);
        assert!(second.state.buttons.contains(PointerButton::Primary));
    }

    #[test]
    #[should_panic(expected = "timestamps must be monotonic nanoseconds")]
    fn reduce_debug_asserts_non_monotonic_time() {
        let mut reducer = WindowEventReducer::default();

        let _ = reducer.reduce(1.0, &cursor_moved(1.0, 1.0), 2_000);
        let _ = reducer.reduce(1.0, &cursor_moved(2.0, 2.0), 1_000);
    }

    #[test]
    fn touch_pressure_is_normalized_and_clears_on_release() {
        let mut reducer = WindowEventReducer::default();
        let mut pressure = |phase, force| {
            let touch = WindowEvent::Touch(Touch {
                device_id: device_id(),
                phase,
                location: PhysicalPosition::new(3.0, 4.0),
                force: Some(force),
                id: 7,
            });
            match reducer.reduce(1.0, &touch, 1) {
                Some(WindowEventTranslation::Pointer(
                    PointerEvent::Down(e) | PointerEvent::Up(e),
                )) => e.state.pressure,
                Some(WindowEventTranslation::Pointer(PointerEvent::Move(e))) => e.current.pressure,
                _ => panic!("expected touch event"),
            }
        };
        let calibrated = |max_possible_force, altitude_angle| Force::Calibrated {
            force: 4.0,
            max_possible_force,
            altitude_angle,
        };
        use TouchPhase::*;
        assert_eq!(pressure(Started, calibrated(8.0, None)), 0.5);
        assert_eq!(
            pressure(Moved, calibrated(8.0, Some(core::f64::consts::FRAC_PI_6))),
            0.25
        );
        assert_eq!(pressure(Moved, calibrated(0.0, None)), 0.5);
        assert_eq!(pressure(Moved, Force::Normalized(f64::NAN)), 0.5);
        assert_eq!(pressure(Moved, Force::Normalized(-1.0)), 0.0);
        assert_eq!(pressure(Moved, Force::Normalized(1.8)), 1.0);
        assert_eq!(pressure(Ended, calibrated(8.0, None)), 0.0);
    }

    #[test]
    fn focus_loss_clears_held_mouse_buttons_and_tap_history() {
        let mut reducer = WindowEventReducer::default();
        let down = mouse_input(ElementState::Pressed, MouseButton::Left);
        reducer.reduce(1.0, &down, 1);
        reducer.reduce(1.0, &WindowEvent::Focused(false), 2);
        let Some(WindowEventTranslation::Pointer(PointerEvent::Move(update))) =
            reducer.reduce(1.0, &cursor_moved(0.0, 0.0), 3)
        else {
            panic!("expected move")
        };
        assert!(update.current.buttons.is_empty());
        assert_eq!(update.current.count, 0);
        assert!(reducer.counter.taps.is_empty());
    }

    #[test]
    fn reduce_stamps_touch_state() {
        let mut reducer = WindowEventReducer::default();
        let touch = WindowEvent::Touch(Touch {
            device_id: device_id(),
            phase: TouchPhase::Started,
            location: PhysicalPosition::new(3.0, 4.0),
            force: Some(Force::Normalized(0.75)),
            id: 7,
        });

        let event = reducer
            .reduce(1.5, &touch, 99)
            .expect("touch should translate");

        let WindowEventTranslation::Pointer(PointerEvent::Down(down)) = event else {
            panic!("expected touch down");
        };
        assert_eq!(down.state.time, 99);
        assert_eq!(down.state.scale_factor, 1.5);
        assert_eq!(down.state.position, PhysicalPosition::new(3.0, 4.0));
        assert_eq!(down.state.pressure, 0.75);
    }
}

#[cfg(test)]
mod tap_regression {
    use super::TapCounter;
    use ui_events::pointer::{
        PointerButton, PointerButtonEvent, PointerEvent, PointerId, PointerInfo, PointerState,
        PointerType,
    };

    fn edge(
        c: &mut TapCounter,
        id: u64,
        button: Option<PointerButton>,
        time: u64,
        down: bool,
    ) -> u8 {
        let e = PointerButtonEvent {
            pointer: PointerInfo {
                pointer_id: PointerId::new(id),
                persistent_device_id: None,
                pointer_type: if button.is_some() {
                    PointerType::Mouse
                } else {
                    PointerType::Touch
                },
            },
            button,
            state: PointerState {
                time,
                ..Default::default()
            },
        };
        let e = if down {
            PointerEvent::Down(e)
        } else {
            PointerEvent::Up(e)
        };
        match c.attach_count(1.0, e) {
            PointerEvent::Down(e) | PointerEvent::Up(e) => e.state.count,
            _ => unreachable!(),
        }
    }

    #[test]
    fn simultaneous_contacts_are_independent() {
        let c = &mut TapCounter::default();
        assert_eq!(edge(c, 2, None, 1, true), 1);
        assert_eq!(edge(c, 3, None, 2, true), 1);
        assert_eq!(edge(c, 2, None, 3, false), 1);
        assert_eq!(edge(c, 3, None, 4, false), 1);
    }

    #[test]
    fn separate_buttons_do_not_form_a_double_click() {
        let c = &mut TapCounter::default();
        edge(c, 1, Some(PointerButton::Primary), 1, true);
        edge(c, 1, Some(PointerButton::Primary), 2, false);
        assert_eq!(edge(c, 1, Some(PointerButton::Secondary), 3, true), 1);
    }

    #[test]
    fn released_mouse_and_new_touch_are_distinct() {
        let c = &mut TapCounter::default();
        edge(c, 1, Some(PointerButton::Primary), 1, true);
        edge(c, 1, Some(PointerButton::Primary), 2, false);
        assert_eq!(edge(c, 2, None, 3, true), 1);
    }

    #[test]
    fn repeated_taps_saturate() {
        let c = &mut TapCounter::default();
        for i in 0..256 {
            let count = edge(c, 2, None, 2 * i, true);
            assert_eq!(count, (i + 1).min(255) as u8);
            edge(c, 2, None, 2 * i + 1, false);
        }
    }
    #[test]
    fn touch_leave_preserves_a_completed_tap_across_ids() {
        let c = &mut TapCounter::default();
        edge(c, 2, None, 1, true);
        edge(c, 2, None, 1, false);
        let pointer = c.taps[0].pointer;
        c.attach_count(1.0, PointerEvent::Leave(pointer));
        assert_eq!(edge(c, 3, None, 2, true), 2);
        let pointer = c.taps[0].pointer;
        c.attach_count(1.0, PointerEvent::Cancel(pointer));
        assert_eq!(edge(c, 4, None, 3, true), 1);
    }

    #[test]
    fn timeout_near_clock_limit_does_not_overflow() {
        let c = &mut TapCounter::default();
        edge(c, 2, None, u64::MAX - 500_000_000, true);
        edge(c, 2, None, u64::MAX - 500_000_000, false);
        assert_eq!(edge(c, 2, None, u64::MAX, true), 1);
    }
}
