// Copyright 2026 the UI Events Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! This crate bridges [`winit`] 0.31's native input events (mouse, touch, tablet
//! tool, keyboard, IME, etc.) into the [`ui-events`] model via [`winit_core`].
//!
//! Depending on [`winit_core`] rather than the top-level `winit` facade means
//! this adapter works for both standard `winit` 0.31 applications (since
//! `winit` re-exports `winit-core`'s event types) and custom `winit-core`
//! backends without pulling in platform windowing dependencies.
//!
//! The primary entry point is [`WindowEventReducer`].
//!
//! Call [`WindowEventReducer::reduce`] with nanoseconds in the host clock
//! domain so input, timers, frame sampling, submission timestamps, and
//! diagnostics can share one timeline.
//! The timestamp must be real monotonic nanoseconds, not milliseconds,
//! microseconds, frame counts, or a constant value; tap counting uses
//! nanosecond-duration thresholds.
//!
//! [`ui-events`]: https://docs.rs/ui-events/
//! [`winit`]: https://docs.rs/winit/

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

use dpi::PhysicalPosition;
use ui_events::{
    ScrollDelta,
    keyboard::KeyboardEvent,
    pointer::{
        PointerButton, PointerButtonEvent, PointerEvent, PointerGesture, PointerGestureEvent,
        PointerId, PointerInfo, PointerScrollEvent, PointerState, PointerType, PointerUpdate,
    },
    text::TextInputEvent,
};
use winit_core::{
    event::{
        ButtonSource, DeviceId, ElementState, FingerId, Ime, MouseScrollDelta, PointerKind,
        PointerSource, TabletToolButton, TabletToolData, WindowEvent,
    },
    keyboard::ModifiersState,
};

/// Offset applied to raw platform pointer IDs so they never collide with
/// [`PointerId::PRIMARY`] (which has underlying value `1`).
const PLATFORM_POINTER_ID_OFFSET: u64 = 2;

/// Default pressure reported while a contact is active without force data.
const ACTIVE_PRESSURE: f32 = 0.5;

/// Pressure reported when a contact is lifted or inactive.
const RELEASED_PRESSURE: f32 = 0.0;

/// Per-finger tracked touch contact state.
#[derive(Clone, Debug)]
struct TouchContact {
    /// Winit finger identifier for this active touch.
    finger_id: FingerId,
    /// Stable `ui-events` pointer identity for the lifetime of this contact.
    pointer: PointerInfo,
    /// Whether this finger is currently pressed (between `Pressed` and `Released`).
    pressed: bool,
    /// Latest state of this touch contact.
    state: PointerState,
}

/// Manages stateful transformations of `winit-core` 0.31 [`WindowEvent`].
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
///  - [`PointerEntered`][`WindowEvent::PointerEntered`]
///  - [`PointerLeft`][`WindowEvent::PointerLeft`]
///  - [`PointerMoved`][`WindowEvent::PointerMoved`]
///  - [`PointerButton`][`WindowEvent::PointerButton`]
///  - [`MouseWheel`][`WindowEvent::MouseWheel`]
///  - [`PinchGesture`][`WindowEvent::PinchGesture`]
///  - [`RotationGesture`][`WindowEvent::RotationGesture`]
#[derive(Debug, Default)]
pub struct WindowEventReducer {
    /// State of modifiers.
    modifiers: ModifiersState,
    /// State of the primary mouse/unknown pointer.
    primary_state: PointerState,
    /// State of the active tablet tool pointer.
    tablet_state: PointerState,
    /// Active touch contacts, keyed by [`FingerId`].
    touches: Vec<TouchContact>,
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
        self.check_time_monotonic(time);
        self.primary_state.time = time;
        self.primary_state.scale_factor = scale_factor;
        self.tablet_state.time = time;
        self.tablet_state.scale_factor = scale_factor;

        match we {
            WindowEvent::Focused(false) => {
                self.counter.taps.clear();
                self.touches.clear();
                self.modifiers = ModifiersState::default();
                self.primary_state.modifiers = Default::default();
                self.primary_state.buttons = Default::default();
                self.primary_state.pressure = RELEASED_PRESSURE;
                self.reset_tablet_state(self.tablet_state.position, scale_factor, time);
                None
            }
            WindowEvent::ModifiersChanged(m) => {
                self.modifiers = m.state();
                let modifiers = keyboard::from_winit_modifier_state(self.modifiers);
                self.primary_state.modifiers = modifiers;
                self.tablet_state.modifiers = modifiers;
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
                // Change state only after validation. Surrounding deletion preserves preedit.
                let mut events = text::from_winit_ime(ime)?;
                match ime {
                    Ime::Preedit(..) => self.ime_composing = true,
                    Ime::Commit(_) => {
                        if self.ime_composing {
                            events.insert(0, TextInputEvent::CompositionEnd);
                        }
                        self.ime_composing = false;
                    }
                    Ime::DeleteSurrounding { .. } | Ime::Enabled | Ime::Disabled => {}
                }
                Some(WindowEventTranslation::Text(events))
            }
            WindowEvent::PointerEntered {
                device_id,
                position,
                primary,
                kind,
            } => match *kind {
                PointerKind::Touch(finger_id) => {
                    let pointer = self.ensure_touch_contact(
                        finger_id,
                        *device_id,
                        *primary,
                        *position,
                        scale_factor,
                        time,
                    );
                    Some(WindowEventTranslation::Pointer(PointerEvent::Enter(
                        pointer,
                    )))
                }
                PointerKind::TabletTool(tool) => {
                    self.reset_tablet_state(*position, scale_factor, time);
                    let pointer = Self::non_touch_pointer_info(
                        *device_id,
                        *primary,
                        pointer::pointer_type_from_tablet_tool_kind(tool),
                    );
                    Some(WindowEventTranslation::Pointer(PointerEvent::Enter(
                        pointer,
                    )))
                }
                PointerKind::Mouse => {
                    self.primary_state.position = *position;
                    let pointer = Self::mouse_pointer_info(*device_id);
                    Some(WindowEventTranslation::Pointer(PointerEvent::Enter(
                        pointer,
                    )))
                }
                _ => {
                    self.primary_state.position = *position;
                    let pointer = Self::non_touch_pointer_info(
                        *device_id,
                        *primary,
                        pointer::pointer_type_from_kind(*kind),
                    );
                    Some(WindowEventTranslation::Pointer(PointerEvent::Enter(
                        pointer,
                    )))
                }
            },
            WindowEvent::PointerLeft {
                device_id,
                position,
                primary,
                kind,
            } => match *kind {
                PointerKind::Touch(finger_id) => {
                    let (pointer, was_pressed) = if let Some(idx) = self
                        .touches
                        .iter()
                        .position(|contact| contact.finger_id == finger_id)
                    {
                        let contact = self.touches.swap_remove(idx);
                        (contact.pointer, contact.pressed)
                    } else {
                        (
                            self.new_touch_pointer_info(finger_id, *device_id, *primary),
                            false,
                        )
                    };

                    // Per `winit_core::event::PointerSource::Touch`, a `PointerLeft`
                    // without a prior `Released` button event signals touch cancellation.
                    let event = if was_pressed {
                        PointerEvent::Cancel(pointer)
                    } else {
                        PointerEvent::Leave(pointer)
                    };
                    Some(WindowEventTranslation::Pointer(
                        self.counter.attach_count(scale_factor, event),
                    ))
                }
                PointerKind::TabletTool(tool) => {
                    let pos = position.unwrap_or(self.tablet_state.position);
                    self.reset_tablet_state(pos, scale_factor, time);
                    let pointer = Self::non_touch_pointer_info(
                        *device_id,
                        *primary,
                        pointer::pointer_type_from_tablet_tool_kind(tool),
                    );
                    Some(WindowEventTranslation::Pointer(
                        self.counter
                            .attach_count(scale_factor, PointerEvent::Leave(pointer)),
                    ))
                }
                PointerKind::Mouse => {
                    if let Some(pos) = *position {
                        self.primary_state.position = pos;
                    }
                    let pointer = Self::mouse_pointer_info(*device_id);
                    Some(WindowEventTranslation::Pointer(
                        self.counter
                            .attach_count(scale_factor, PointerEvent::Leave(pointer)),
                    ))
                }
                _ => {
                    if let Some(pos) = *position {
                        self.primary_state.position = pos;
                    }
                    let pointer = Self::non_touch_pointer_info(
                        *device_id,
                        *primary,
                        pointer::pointer_type_from_kind(*kind),
                    );
                    Some(WindowEventTranslation::Pointer(
                        self.counter
                            .attach_count(scale_factor, PointerEvent::Leave(pointer)),
                    ))
                }
            },
            WindowEvent::PointerMoved {
                device_id,
                position,
                primary,
                source,
            } => match source {
                PointerSource::Touch { finger_id, force } => {
                    let pointer = self.ensure_touch_contact(
                        *finger_id,
                        *device_id,
                        *primary,
                        *position,
                        scale_factor,
                        time,
                    );
                    let contact = self
                        .touches
                        .iter_mut()
                        .find(|contact| contact.finger_id == *finger_id)
                        .expect("touch contact was just ensured");
                    contact.state.time = time;
                    contact.state.scale_factor = scale_factor;
                    contact.state.position = *position;
                    contact.state.modifiers = self.primary_state.modifiers;
                    let default_pressure = if contact.pressed {
                        ACTIVE_PRESSURE
                    } else {
                        RELEASED_PRESSURE
                    };
                    contact.state.pressure =
                        pointer::pressure_from_winit_force(*force, None, default_pressure);
                    let current = contact.state.clone();

                    Some(WindowEventTranslation::Pointer(self.counter.attach_count(
                        scale_factor,
                        PointerEvent::Move(PointerUpdate {
                            pointer,
                            current,
                            coalesced: vec![],
                            predicted: vec![],
                        }),
                    )))
                }
                PointerSource::TabletTool { kind, data } => {
                    self.update_tablet_state(*position, data, None);
                    let pointer = Self::non_touch_pointer_info(
                        *device_id,
                        *primary,
                        pointer::pointer_type_from_tablet_tool_kind(*kind),
                    );

                    Some(WindowEventTranslation::Pointer(self.counter.attach_count(
                        scale_factor,
                        PointerEvent::Move(PointerUpdate {
                            pointer,
                            current: self.tablet_state.clone(),
                            coalesced: vec![],
                            predicted: vec![],
                        }),
                    )))
                }
                PointerSource::Mouse => {
                    self.primary_state.position = *position;
                    let pointer = Self::mouse_pointer_info(*device_id);

                    Some(WindowEventTranslation::Pointer(self.counter.attach_count(
                        scale_factor,
                        PointerEvent::Move(PointerUpdate {
                            pointer,
                            current: self.primary_state.clone(),
                            coalesced: vec![],
                            predicted: vec![],
                        }),
                    )))
                }
                _ => {
                    self.primary_state.position = *position;
                    let pointer =
                        Self::non_touch_pointer_info(*device_id, *primary, PointerType::Unknown);

                    Some(WindowEventTranslation::Pointer(self.counter.attach_count(
                        scale_factor,
                        PointerEvent::Move(PointerUpdate {
                            pointer,
                            current: self.primary_state.clone(),
                            coalesced: vec![],
                            predicted: vec![],
                        }),
                    )))
                }
            },
            WindowEvent::PointerButton {
                device_id,
                state,
                position,
                primary,
                button,
                ..
            } => match button {
                ButtonSource::Mouse(mouse_button) => {
                    self.primary_state.position = *position;
                    let button = pointer::try_from_winit_button(*mouse_button);
                    if let Some(button) = button {
                        match state {
                            ElementState::Pressed => self.primary_state.buttons.insert(button),
                            ElementState::Released => self.primary_state.buttons.remove(button),
                        }
                    }
                    self.primary_state.pressure = if *state == ElementState::Pressed
                        || !self.primary_state.buttons.is_empty()
                    {
                        ACTIVE_PRESSURE
                    } else {
                        RELEASED_PRESSURE
                    };
                    let pointer = Self::mouse_pointer_info(*device_id);
                    let event = PointerButtonEvent {
                        pointer,
                        button,
                        state: self.primary_state.clone(),
                    };
                    let event = match state {
                        ElementState::Pressed => PointerEvent::Down(event),
                        ElementState::Released => PointerEvent::Up(event),
                    };

                    Some(WindowEventTranslation::Pointer(
                        self.counter.attach_count(scale_factor, event),
                    ))
                }
                ButtonSource::Touch { finger_id, force } => {
                    let pointer = self.ensure_touch_contact(
                        *finger_id,
                        *device_id,
                        *primary,
                        *position,
                        scale_factor,
                        time,
                    );
                    let contact = self
                        .touches
                        .iter_mut()
                        .find(|contact| contact.finger_id == *finger_id)
                        .expect("touch contact was just ensured");
                    contact.state.time = time;
                    contact.state.scale_factor = scale_factor;
                    contact.state.position = *position;
                    contact.state.modifiers = self.primary_state.modifiers;

                    let event = match state {
                        ElementState::Pressed => {
                            contact.pressed = true;
                            contact.state.pressure =
                                pointer::pressure_from_winit_force(*force, None, ACTIVE_PRESSURE);
                            PointerEvent::Down(PointerButtonEvent {
                                pointer,
                                button: None,
                                state: contact.state.clone(),
                            })
                        }
                        ElementState::Released => {
                            contact.pressed = false;
                            contact.state.pressure = RELEASED_PRESSURE;
                            PointerEvent::Up(PointerButtonEvent {
                                pointer,
                                button: None,
                                state: contact.state.clone(),
                            })
                        }
                    };

                    Some(WindowEventTranslation::Pointer(
                        self.counter.attach_count(scale_factor, event),
                    ))
                }
                ButtonSource::TabletTool {
                    kind,
                    button: tool_button,
                    data,
                } => {
                    let mapped_button =
                        pointer::try_from_winit_tablet_tool_button(*kind, *tool_button);
                    if let Some(mapped_button) = mapped_button {
                        match state {
                            ElementState::Pressed => {
                                self.tablet_state.buttons.insert(mapped_button);
                            }
                            ElementState::Released => {
                                self.tablet_state.buttons.remove(mapped_button);
                            }
                        }
                    }
                    let contact_override = match (*tool_button, *state) {
                        (TabletToolButton::Contact, ElementState::Pressed) => Some(true),
                        (TabletToolButton::Contact, ElementState::Released) => Some(false),
                        _ => None,
                    };
                    self.update_tablet_state(*position, data, contact_override);
                    let pointer = Self::non_touch_pointer_info(
                        *device_id,
                        *primary,
                        pointer::pointer_type_from_tablet_tool_kind(*kind),
                    );
                    let event = PointerButtonEvent {
                        pointer,
                        button: mapped_button,
                        state: self.tablet_state.clone(),
                    };
                    let event = match state {
                        ElementState::Pressed => PointerEvent::Down(event),
                        ElementState::Released => PointerEvent::Up(event),
                    };

                    Some(WindowEventTranslation::Pointer(
                        self.counter.attach_count(scale_factor, event),
                    ))
                }
                _ => {
                    self.primary_state.position = *position;
                    let pointer =
                        Self::non_touch_pointer_info(*device_id, *primary, PointerType::Unknown);
                    let event = PointerButtonEvent {
                        pointer,
                        button: None,
                        state: self.primary_state.clone(),
                    };
                    let event = match state {
                        ElementState::Pressed => PointerEvent::Down(event),
                        ElementState::Released => PointerEvent::Up(event),
                    };

                    Some(WindowEventTranslation::Pointer(
                        self.counter.attach_count(scale_factor, event),
                    ))
                }
            },
            WindowEvent::MouseWheel {
                device_id, delta, ..
            } => {
                // Convert content motion to viewport navigation on both axes.
                let delta = match *delta {
                    MouseScrollDelta::LineDelta(x, y) => ScrollDelta::LineDelta(-x, -y),
                    MouseScrollDelta::PixelDelta(p) => {
                        ScrollDelta::PixelDelta(PhysicalPosition::new(-p.x, -p.y))
                    }
                    _ => return None,
                };
                Some(WindowEventTranslation::Pointer(PointerEvent::Scroll(
                    PointerScrollEvent {
                        pointer: Self::mouse_pointer_info(*device_id),
                        delta,
                        state: self.primary_state.clone(),
                    },
                )))
            }
            // Winit documentation says delta can be NaN; that is totally useless, so discard.
            WindowEvent::PinchGesture {
                device_id, delta, ..
            } if delta.is_finite() => Some(WindowEventTranslation::Pointer(PointerEvent::Gesture(
                PointerGestureEvent {
                    pointer: Self::mouse_pointer_info(*device_id),
                    gesture: PointerGesture::Pinch(*delta as f32),
                    state: self.primary_state.clone(),
                },
            ))),
            // Winit documentation says delta can be NaN; that is totally useless, so discard.
            WindowEvent::RotationGesture {
                device_id, delta, ..
            } if delta.is_finite() => Some(WindowEventTranslation::Pointer(PointerEvent::Gesture(
                PointerGestureEvent {
                    pointer: Self::mouse_pointer_info(*device_id),
                    // Winit gives this in counterclockwise degrees.
                    gesture: PointerGesture::Rotate((-*delta).to_radians()),
                    state: self.primary_state.clone(),
                },
            ))),
            _ => None,
        }
    }

    fn mouse_pointer_info(device_id: Option<DeviceId>) -> PointerInfo {
        PointerInfo {
            pointer_id: Some(PointerId::PRIMARY),
            persistent_device_id: pointer::persistent_device_id_from_winit(device_id),
            pointer_type: PointerType::Mouse,
        }
    }

    fn non_touch_pointer_info(
        device_id: Option<DeviceId>,
        primary: bool,
        pointer_type: PointerType,
    ) -> PointerInfo {
        let persistent_device_id = pointer::persistent_device_id_from_winit(device_id);
        let pointer_id = if primary {
            Some(PointerId::PRIMARY)
        } else {
            device_id.and_then(|id| {
                let raw = u64::from_ne_bytes(id.into_raw().to_ne_bytes());
                PointerId::new(raw.wrapping_add(PLATFORM_POINTER_ID_OFFSET))
            })
        };
        PointerInfo {
            pointer_id,
            persistent_device_id,
            pointer_type,
        }
    }

    fn new_touch_pointer_info(
        &self,
        finger_id: FingerId,
        device_id: Option<DeviceId>,
        primary: bool,
    ) -> PointerInfo {
        let primary_already_claimed = self
            .touches
            .iter()
            .any(|contact| contact.pointer.is_primary_pointer());
        let pointer_id = if primary && !primary_already_claimed {
            Some(PointerId::PRIMARY)
        } else {
            PointerId::new((finger_id.into_raw() as u64).saturating_add(PLATFORM_POINTER_ID_OFFSET))
        };
        PointerInfo {
            pointer_id,
            persistent_device_id: pointer::persistent_device_id_from_winit(device_id),
            pointer_type: PointerType::Touch,
        }
    }

    fn ensure_touch_contact(
        &mut self,
        finger_id: FingerId,
        device_id: Option<DeviceId>,
        primary: bool,
        position: PhysicalPosition<f64>,
        scale_factor: f64,
        time: u64,
    ) -> PointerInfo {
        if let Some(contact) = self
            .touches
            .iter()
            .find(|contact| contact.finger_id == finger_id)
        {
            return contact.pointer;
        }
        let pointer = self.new_touch_pointer_info(finger_id, device_id, primary);
        let state = PointerState {
            time,
            position,
            modifiers: self.primary_state.modifiers,
            scale_factor,
            ..Default::default()
        };
        self.touches.push(TouchContact {
            finger_id,
            pointer,
            pressed: false,
            state,
        });
        pointer
    }

    fn reset_tablet_state(
        &mut self,
        position: PhysicalPosition<f64>,
        scale_factor: f64,
        time: u64,
    ) {
        self.tablet_state = PointerState {
            time,
            position,
            modifiers: self.primary_state.modifiers,
            scale_factor,
            ..Default::default()
        };
    }

    fn update_tablet_state(
        &mut self,
        position: PhysicalPosition<f64>,
        data: &TabletToolData,
        contact_override: Option<bool>,
    ) {
        self.tablet_state.position = position;
        self.tablet_state.modifiers = self.primary_state.modifiers;
        self.tablet_state.orientation = pointer::orientation_from_tablet_tool_data(data);
        self.tablet_state.tangential_pressure =
            pointer::tangential_pressure_from_tablet_tool_data(data);
        let angle = data.clone().angle();
        self.tablet_state.pressure = match contact_override {
            Some(false) => RELEASED_PRESSURE,
            Some(true) => pointer::pressure_from_winit_force(data.force, angle, ACTIVE_PRESSURE),
            None => {
                let default_pressure = if self.tablet_state.buttons.is_empty() {
                    RELEASED_PRESSURE
                } else {
                    ACTIVE_PRESSURE
                };
                pointer::pressure_from_winit_force(data.force, angle, default_pressure)
            }
        };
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
    use dpi::PhysicalPosition;
    use ui_events::pointer::{PointerButton, PointerEvent};
    use winit_core::event::{
        Force, MouseButton, ScrollSource, TabletToolKind, TabletToolTilt, TouchPhase,
    };

    use super::*;

    fn device_id() -> Option<DeviceId> {
        Some(DeviceId::from_raw(7))
    }

    fn pointer_moved_mouse(x: f64, y: f64) -> WindowEvent {
        WindowEvent::PointerMoved {
            device_id: device_id(),
            position: PhysicalPosition::new(x, y),
            primary: true,
            source: PointerSource::Mouse,
        }
    }

    fn pointer_button_mouse(
        state: ElementState,
        button: MouseButton,
        x: f64,
        y: f64,
    ) -> WindowEvent {
        WindowEvent::PointerButton {
            device_id: device_id(),
            state,
            position: PhysicalPosition::new(x, y),
            primary: true,
            button: ButtonSource::Mouse(button),
            is_macos_activation_click: false,
        }
    }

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
    fn ime_delete_surrounding_preserves_active_composition() {
        let mut reducer = WindowEventReducer::default();
        reducer.reduce(
            1.0,
            &WindowEvent::Ime(Ime::Preedit("ni".into(), Some((2, 2)))),
            1,
        );
        assert!(matches!(
            reducer.reduce(
                1.0,
                &WindowEvent::Ime(Ime::DeleteSurrounding {
                    before_bytes: 2,
                    after_bytes: 1,
                }),
                2,
            ),
            Some(WindowEventTranslation::Text(events))
                if events.as_slice() == [TextInputEvent::delete_surrounding_utf8(2, 1)]
        ));
        assert!(matches!(
            reducer.reduce(1.0, &WindowEvent::Ime(Ime::Disabled), 3),
            Some(WindowEventTranslation::Text(events))
                if events.as_slice() == [TextInputEvent::CompositionEnd]
        ));
    }

    #[test]
    fn reduce_uses_caller_pointer_time() {
        let mut reducer = WindowEventReducer::default();

        let event = reducer
            .reduce(2.0, &pointer_moved_mouse(12.0, 24.0), 42)
            .expect("pointer move should translate");

        let WindowEventTranslation::Pointer(PointerEvent::Move(update)) = event else {
            panic!("expected pointer move");
        };
        assert_eq!(update.current.time, 42);
        assert_eq!(update.current.scale_factor, 2.0);
        assert_eq!(update.current.position, PhysicalPosition::new(12.0, 24.0));
        assert!(update.pointer.is_primary_pointer());
        assert_eq!(update.pointer.pointer_type, PointerType::Mouse);
    }

    #[test]
    fn focus_loss_discards_held_pointer_state() {
        let mut reducer = WindowEventReducer::default();
        let down = pointer_button_mouse(ElementState::Pressed, MouseButton::Left, 1.0, 1.0);
        reducer.reduce(1.0, &down, 1);
        assert_eq!(reducer.primary_state.pressure, ACTIVE_PRESSURE);
        reducer.reduce(1.0, &WindowEvent::Focused(false), 2);
        assert!(reducer.primary_state.buttons.is_empty());
        assert_eq!(reducer.primary_state.pressure, RELEASED_PRESSURE);
        assert!(reducer.counter.taps.is_empty());
    }

    #[test]
    fn reduce_uses_one_clock_for_tap_counting() {
        let mut reducer = WindowEventReducer::default();

        let down = reducer
            .reduce(
                1.0,
                &pointer_button_mouse(ElementState::Pressed, MouseButton::Left, 10.0, 20.0),
                1_000,
            )
            .expect("mouse down should translate");
        let up = reducer
            .reduce(
                1.0,
                &pointer_button_mouse(ElementState::Released, MouseButton::Left, 10.0, 20.0),
                2_000,
            )
            .expect("mouse up should translate");
        let second_down = reducer
            .reduce(
                1.0,
                &pointer_button_mouse(ElementState::Pressed, MouseButton::Left, 10.0, 20.0),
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

        assert_eq!(first.state.time, 1_000);
        assert_eq!(first.state.count, 1);
        assert_eq!(first.state.position, PhysicalPosition::new(10.0, 20.0));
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

        let _ = reducer.reduce(1.0, &pointer_moved_mouse(1.0, 1.0), 2_000);
        let _ = reducer.reduce(1.0, &pointer_moved_mouse(2.0, 2.0), 1_000);
    }

    #[test]
    fn touch_lifecycle_handles_normal_lift_and_cancel() {
        let mut reducer = WindowEventReducer::default();
        let finger1 = FingerId::from_raw(0);
        let finger2 = FingerId::from_raw(1);

        let enter1 = reducer
            .reduce(
                1.5,
                &WindowEvent::PointerEntered {
                    device_id: device_id(),
                    position: PhysicalPosition::new(3.0, 4.0),
                    primary: true,
                    kind: PointerKind::Touch(finger1),
                },
                10,
            )
            .expect("touch enter should translate");
        let WindowEventTranslation::Pointer(PointerEvent::Enter(info1)) = enter1 else {
            panic!("expected touch enter");
        };
        assert!(info1.is_primary_pointer());
        assert_eq!(info1.pointer_type, PointerType::Touch);

        let down1 = reducer
            .reduce(
                1.5,
                &WindowEvent::PointerButton {
                    device_id: device_id(),
                    state: ElementState::Pressed,
                    position: PhysicalPosition::new(3.0, 4.0),
                    primary: true,
                    button: ButtonSource::Touch {
                        finger_id: finger1,
                        force: Some(Force::Normalized(0.75)),
                    },
                    is_macos_activation_click: false,
                },
                20,
            )
            .expect("touch down should translate");
        let WindowEventTranslation::Pointer(PointerEvent::Down(down1)) = down1 else {
            panic!("expected touch down");
        };
        assert_eq!(down1.pointer, info1);
        assert_eq!(down1.button, None);
        assert_eq!(down1.state.pressure, 0.75);
        assert_eq!(down1.state.scale_factor, 1.5);

        // Second finger touches down and gets canceled via PointerLeft without Released.
        let _ = reducer.reduce(
            1.5,
            &WindowEvent::PointerButton {
                device_id: device_id(),
                state: ElementState::Pressed,
                position: PhysicalPosition::new(30.0, 40.0),
                primary: false,
                button: ButtonSource::Touch {
                    finger_id: finger2,
                    force: None,
                },
                is_macos_activation_click: false,
            },
            30,
        );
        let cancel2 = reducer
            .reduce(
                1.5,
                &WindowEvent::PointerLeft {
                    device_id: device_id(),
                    position: Some(PhysicalPosition::new(30.0, 40.0)),
                    primary: false,
                    kind: PointerKind::Touch(finger2),
                },
                40,
            )
            .expect("canceled touch should translate");
        let WindowEventTranslation::Pointer(PointerEvent::Cancel(info2)) = cancel2 else {
            panic!("expected touch cancel");
        };
        assert!(!info2.is_primary_pointer());
        assert_eq!(info2.pointer_type, PointerType::Touch);

        // First finger releases normally, then leaves.
        let up1 = reducer
            .reduce(
                1.5,
                &WindowEvent::PointerButton {
                    device_id: device_id(),
                    state: ElementState::Released,
                    position: PhysicalPosition::new(3.0, 4.0),
                    primary: true,
                    button: ButtonSource::Touch {
                        finger_id: finger1,
                        force: None,
                    },
                    is_macos_activation_click: false,
                },
                50,
            )
            .expect("touch up should translate");
        let WindowEventTranslation::Pointer(PointerEvent::Up(up1)) = up1 else {
            panic!("expected touch up");
        };
        assert_eq!(up1.state.pressure, 0.0);

        let leave1 = reducer
            .reduce(
                1.5,
                &WindowEvent::PointerLeft {
                    device_id: device_id(),
                    position: Some(PhysicalPosition::new(3.0, 4.0)),
                    primary: true,
                    kind: PointerKind::Touch(finger1),
                },
                60,
            )
            .expect("touch leave should translate");
        assert!(matches!(
            leave1,
            WindowEventTranslation::Pointer(PointerEvent::Leave(p)) if p == info1
        ));
    }

    #[test]
    fn tablet_tool_translates_eraser_tilt_and_pressure() {
        let mut reducer = WindowEventReducer::default();
        let data = TabletToolData {
            force: Some(Force::Normalized(0.8)),
            tangential_force: Some(0.25),
            tilt: Some(TabletToolTilt { x: 45, y: 0 }),
            ..Default::default()
        };

        let down = reducer
            .reduce(
                1.0,
                &WindowEvent::PointerButton {
                    device_id: device_id(),
                    state: ElementState::Pressed,
                    position: PhysicalPosition::new(100.0, 200.0),
                    primary: true,
                    button: ButtonSource::TabletTool {
                        kind: TabletToolKind::Eraser,
                        button: TabletToolButton::Contact,
                        data,
                    },
                    is_macos_activation_click: false,
                },
                100,
            )
            .expect("tablet down should translate");

        let WindowEventTranslation::Pointer(PointerEvent::Down(down)) = down else {
            panic!("expected tablet down");
        };
        assert_eq!(down.pointer.pointer_type, PointerType::Pen);
        assert_eq!(down.button, Some(PointerButton::PenEraser));
        assert!(down.state.buttons.contains(PointerButton::PenEraser));
        assert_eq!(down.state.pressure, 0.8);
        assert_eq!(down.state.tangential_pressure, 0.25);
        assert!((down.state.orientation.altitude - core::f32::consts::FRAC_PI_4).abs() < 1e-4);
    }

    #[test]
    fn pixel_scroll_reports_navigation_in_physical_pixels() {
        let mut reducer = WindowEventReducer::default();
        let event = WindowEvent::MouseWheel {
            device_id: device_id(),
            delta: MouseScrollDelta::PixelDelta(PhysicalPosition::new(-4.0, 5.0)),
            phase: TouchPhase::Moved,
            source: ScrollSource::Finger,
        };
        let Some(WindowEventTranslation::Pointer(PointerEvent::Scroll(scroll))) =
            reducer.reduce(2.0, &event, 10)
        else {
            panic!("expected a scroll event");
        };
        assert_eq!(
            scroll.delta,
            ScrollDelta::PixelDelta(PhysicalPosition::new(4.0, -5.0))
        );
    }

    #[test]
    fn scroll_and_gestures_translate() {
        let mut reducer = WindowEventReducer::default();

        let scroll = reducer
            .reduce(
                1.0,
                &WindowEvent::MouseWheel {
                    device_id: device_id(),
                    delta: MouseScrollDelta::LineDelta(1.0, -2.0),
                    phase: TouchPhase::Moved,
                    source: ScrollSource::Wheel,
                },
                10,
            )
            .expect("scroll should translate");
        assert!(matches!(
            scroll,
            WindowEventTranslation::Pointer(PointerEvent::Scroll(PointerScrollEvent {
                delta: ScrollDelta::LineDelta(-1.0, 2.0),
                ..
            }))
        ));

        assert!(
            reducer
                .reduce(
                    1.0,
                    &WindowEvent::PinchGesture {
                        device_id: device_id(),
                        delta: f64::NAN,
                        phase: TouchPhase::Moved,
                    },
                    20,
                )
                .is_none()
        );

        let rotate = reducer
            .reduce(
                1.0,
                &WindowEvent::RotationGesture {
                    device_id: device_id(),
                    delta: 90.0,
                    phase: TouchPhase::Moved,
                },
                30,
            )
            .expect("rotation should translate");
        let WindowEventTranslation::Pointer(PointerEvent::Gesture(PointerGestureEvent {
            gesture: PointerGesture::Rotate(radians),
            ..
        })) = rotate
        else {
            panic!("expected rotation gesture");
        };
        assert!((radians + core::f32::consts::FRAC_PI_2).abs() < 1e-5);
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
