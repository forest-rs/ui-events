// Copyright 2026 the UI Events Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! UIKit (iOS/tvOS) shims that extract fields from `objc2_ui_kit` and forward
//! to platform-neutral mappers.

// cfg is handled at the module declaration in lib.rs

use alloc::string::ToString;
use alloc::vec::Vec;
#[cfg(feature = "gestures")]
use objc2_core_foundation::CGPoint;
use objc2_foundation::{NSArray, NSRange, NSString};
use objc2_ui_kit::{UIEvent, UITouch, UITouchPhase, UITouchType};
#[cfg(feature = "gestures")]
use objc2_ui_kit::{
    UIGestureRecognizerState, UIPanGestureRecognizer, UIPinchGestureRecognizer,
    UIRotationGestureRecognizer,
};
use objc2_ui_kit::{UIKey, UIPress, UIPressPhase, UIPressType};

use crate::mapping as map;
use crate::mapping::UIKitPointerState;
#[cfg(feature = "gestures")]
use ui_events::ScrollDelta;
use ui_events::keyboard::Modifiers;
use ui_events::keyboard::{Code, Key, KeyState, KeyboardEvent, Location, NamedKey};
use ui_events::pointer::{PointerEvent, PointerState, PointerType};
#[cfg(feature = "gestures")]
use ui_events::pointer::{PointerGesture, PointerGestureEvent, PointerScrollEvent};
use ui_events::pointer::{PointerInfo, PointerUpdate};
use ui_events::text::TextInputEvent;

fn pointer_type_from_touch(touch: &UITouch) -> PointerType {
    match touch.r#type() {
        UITouchType::Pencil => PointerType::Pen,
        UITouchType::IndirectPointer => PointerType::Mouse,
        _ => PointerType::Touch,
    }
}

fn pointer_state_from_touch(
    touch: &UITouch,
    scale_factor: f64,
    pointer_type: PointerType,
    event_buttons_mask: u64,
    event_modifier_bits: u64,
) -> PointerState {
    let loc = touch.preciseLocationInView(None);
    let ts = touch.timestamp();
    let phase = touch.phase();

    let active = matches!(
        phase,
        UITouchPhase::Began | UITouchPhase::Moved | UITouchPhase::Stationary
    );
    let buttons_mask =
        map::contact_buttons_mask_for_uikit_pointer(pointer_type, active, event_buttons_mask);

    let force_along_axis = touch.force();
    let max_force = touch.maximumPossibleForce();
    let tap_count = i64::try_from(touch.tapCount()).unwrap_or(i64::MAX);
    let contact_diameter = Some(touch.majorRadius() * 2.0);

    let (altitude, azimuth) = if matches!(pointer_type, PointerType::Pen) {
        let altitude = touch.altitudeAngle();
        let azimuth = touch.azimuthAngleInView(None);
        (Some(altitude), Some(azimuth))
    } else {
        (None, None)
    };

    let pressure = map::pressure_from_force(
        active,
        Some(force_along_axis),
        Some(max_force),
        altitude,
        matches!(pointer_type, PointerType::Pen),
    );

    let mut state = map::pointer_state_from_raw(
        loc.x,
        loc.y,
        scale_factor,
        buttons_mask,
        false,
        false,
        false,
        false,
        Some(pressure),
        // UIKit exposes stylus rollAngle, not tangential pressure.
        None,
        contact_diameter,
        contact_diameter,
        ts,
        tap_count,
    );
    state.modifiers = map::modifiers_from_uikit_modifier_bits(event_modifier_bits);

    #[allow(
        clippy::cast_possible_truncation,
        reason = "UIKit provides f64 radians; ui-events stores orientation as f32"
    )]
    if let (Some(alt), Some(azi)) = (altitude, azimuth) {
        ui_events::pointer::PointerState {
            orientation: ui_events::pointer::PointerOrientation {
                altitude: alt as f32,
                azimuth: azi as f32,
            },
            ..state
        }
    } else {
        state
    }
}

fn event_buttons_mask(event: Option<&UIEvent>) -> u64 {
    event
        .and_then(|event| u64::try_from(event.buttonMask().bits()).ok())
        .unwrap_or_default()
}

fn event_modifier_bits(event: Option<&UIEvent>) -> u64 {
    event
        .and_then(|event| u64::try_from(event.modifierFlags().bits()).ok())
        .unwrap_or_default()
}

impl UIKitPointerState {
    /// Translate one touch, retaining its identity across callbacks.
    ///
    /// Pass the original event when available to preserve modifier keys,
    /// buttons, coalesced samples and predictions. Use one tracker per view
    /// and call [`Self::clear`] if the view may have missed cancellations.
    pub fn event_from_touch(
        &mut self,
        touch: &UITouch,
        event: Option<&UIEvent>,
        scale_factor: f64,
    ) -> Option<PointerEvent> {
        pointer_event_from_touch_impl(touch, event, scale_factor, Some(self))
    }
}

/// Convert a `UITouch` + `UIEvent` into a `PointerEvent`.
///
/// This stateless helper uses the UIKit contact token for identity. Use
/// [`UIKitPointerState::event_from_touch`] to track primary contacts.
///
/// The original event supplies coalesced and predicted touch samples.
///
///
/// Positions come from `UITouch::preciseLocationInView(None)`, so they use
/// UIKit's coordinate conventions for the touch's window. This helper only
/// scales point values into physical pixels; hosts that need another view's
/// coordinate space should convert before or after calling it.
///
/// Touch timestamps are UIKit's monotonic seconds-since-boot timebase, not Unix
/// epoch time.
///
/// Pencil hover is also handled here when UIKit reports `RegionEntered`, `RegionMoved`,
/// and `RegionExited` touch phases.
pub fn pointer_event_from_touch_and_event(
    touch: &UITouch,
    event: &UIEvent,
    scale_factor: f64,
) -> Option<PointerEvent> {
    pointer_event_from_touch_impl(touch, Some(event), scale_factor, None)
}

/// Convert a `UITouch` into a `PointerEvent`.
///
/// This is an uncommon convenience entry point for situations where you do not have
/// access to the associated `UIEvent`. Without `UIEvent`, UIKit does not expose
/// coalesced or predicted touch samples, so `PointerUpdate.coalesced/predicted` will be empty.
///
/// Coordinates and timestamps follow the same conventions as
/// [`pointer_event_from_touch_and_event`].
///
/// Pencil hover is also handled here when UIKit reports `RegionEntered`, `RegionMoved`,
/// and `RegionExited` touch phases.
pub fn pointer_event_from_touch(touch: &UITouch, scale_factor: f64) -> Option<PointerEvent> {
    pointer_event_from_touch_impl(touch, None, scale_factor, None)
}

fn pointer_event_from_touch_impl(
    touch: &UITouch,
    event: Option<&UIEvent>,
    scale_factor: f64,
    tracker: Option<&mut UIKitPointerState>,
) -> Option<PointerEvent> {
    let phase = touch.phase();
    let pointer_type = pointer_type_from_touch(touch);
    // Ignore unsupported phases before changing the set of active contacts.
    let transition = match phase {
        UITouchPhase::Began => map::ContactPhase::Start,
        UITouchPhase::Moved | UITouchPhase::Stationary => map::ContactPhase::Update,
        UITouchPhase::Ended | UITouchPhase::Cancelled => map::ContactPhase::End,
        UITouchPhase::RegionEntered if pointer_type == PointerType::Pen => map::ContactPhase::Start,
        UITouchPhase::RegionMoved if pointer_type == PointerType::Pen => map::ContactPhase::Update,
        UITouchPhase::RegionExited if pointer_type == PointerType::Pen => map::ContactPhase::End,
        _ => return None,
    };
    let token = u64::try_from(touch as *const UITouch as usize)
        .expect("object pointers always fit into u64");
    let pointer = match tracker {
        Some(tracker) => tracker.pointer_info(pointer_type, token, transition),
        None => map::pointer_info_from_platform_pointer_id(pointer_type, token),
    };
    let buttons = event_buttons_mask(event);
    let modifiers = event_modifier_bits(event);
    let state = |sample: &UITouch| {
        pointer_state_from_touch(sample, scale_factor, pointer_type, buttons, modifiers)
    };
    let button = map::contact_button_for_uikit_pointer(pointer_type);
    Some(match phase {
        UITouchPhase::Began => PointerEvent::Down(ui_events::pointer::PointerButtonEvent {
            button,
            pointer,
            state: state(touch),
        }),
        UITouchPhase::Ended => PointerEvent::Up(ui_events::pointer::PointerButtonEvent {
            button,
            pointer,
            state: state(touch),
        }),
        UITouchPhase::RegionEntered => PointerEvent::Enter(pointer),
        UITouchPhase::RegionExited => PointerEvent::Leave(pointer),
        UITouchPhase::Cancelled => PointerEvent::Cancel(pointer),
        UITouchPhase::Moved | UITouchPhase::Stationary | UITouchPhase::RegionMoved => {
            let mut coalesced = Vec::new();
            let mut predicted = Vec::new();
            if let Some(event) = event.filter(|_| phase != UITouchPhase::RegionMoved) {
                let samples =
                    |arr: &NSArray<UITouch>| arr.iter().map(|sample| state(&sample)).collect();
                if let Some(arr) = event.coalescedTouchesForTouch(touch) {
                    coalesced = samples(&arr);
                }
                if let Some(arr) = event.predictedTouchesForTouch(touch) {
                    predicted = samples(&arr);
                }
            }
            PointerEvent::Move(touch_update(pointer, coalesced, predicted, || state(touch)))
        }
        _ => return None,
    })
}

fn touch_update(
    pointer: PointerInfo,
    mut coalesced: Vec<PointerState>,
    predicted: Vec<PointerState>,
    fallback: impl FnOnce() -> PointerState,
) -> PointerUpdate {
    // UIKit includes the current sample at the end of the coalesced array.
    let current = coalesced.pop().unwrap_or_else(fallback);
    PointerUpdate {
        pointer,
        current,
        coalesced,
        predicted,
    }
}

#[cfg(feature = "gestures")]
fn gesture_state(loc: CGPoint, scale_factor: f64, time_ns: u64) -> PointerState {
    let mut state = map::pointer_state_from_raw(
        loc.x,
        loc.y,
        scale_factor,
        0,
        false,
        false,
        false,
        false,
        None,
        None,
        None,
        None,
        0.0,
        0,
    );
    state.time = time_ns;
    state
}

/// Convert a `UIPinchGestureRecognizer` into a `PointerEvent::Gesture`.
///
/// This is a lightweight convenience helper intended to be called from a
/// `UIPinchGestureRecognizer` callback.
///
/// Notes:
/// - Returns `None` unless the recognizer is in `Began` or `Changed` state.
/// - `previous_scale` must be the previous cumulative `gesture.scale()` value,
///   or `1.0` for the first update in a gesture.
/// - UIKit reports `scale` as a cumulative multiplicative factor; this helper
///   differences it against `previous_scale` so the returned
///   [`PointerGesture::Pinch`] satisfies the `ui-events` per-update delta
///   contract.
/// - `time_ns` is written directly to [`PointerState::time`], allowing the host
///   to keep gesture events in its input clock domain.
#[cfg(feature = "gestures")]
pub fn pointer_gesture_from_uipinch(
    gesture: &UIPinchGestureRecognizer,
    scale_factor: f64,
    previous_scale: f64,
    time_ns: u64,
) -> Option<PointerEvent> {
    let gr_state: UIGestureRecognizerState = gesture.state();
    if !(gr_state == UIGestureRecognizerState::Began
        || gr_state == UIGestureRecognizerState::Changed)
    {
        return None;
    }
    let loc = gesture.locationInView(None);
    let scale = gesture.scale();
    let pinch = map::pinch_delta_from_cumulative_scale(previous_scale, scale)?;
    let state = gesture_state(loc, scale_factor, time_ns);
    Some(PointerEvent::Gesture(PointerGestureEvent {
        pointer: map::pointer_info_primary_for_type(PointerType::Touch),
        gesture: PointerGesture::Pinch(pinch),
        state,
    }))
}

/// Convert a `UIRotationGestureRecognizer` into a `PointerEvent::Gesture`.
///
/// This is a lightweight convenience helper intended to be called from a
/// `UIRotationGestureRecognizer` callback.
///
/// Notes:
/// - Returns `None` unless the recognizer is in `Began` or `Changed` state.
/// - `previous_rotation_ccw` must be the previous cumulative
///   `gesture.rotation()` value, or `0.0` for the first update in a gesture.
/// - UIKit reports rotation as cumulative counterclockwise radians; this helper
///   differences it against `previous_rotation_ccw` and flips the sign so the
///   returned [`PointerGesture::Rotate`] satisfies the `ui-events`
///   clockwise-per-update delta contract.
/// - `time_ns` is written directly to [`PointerState::time`], allowing the host
///   to keep gesture events in its input clock domain.
#[cfg(feature = "gestures")]
pub fn pointer_gesture_from_uirotation(
    gesture: &UIRotationGestureRecognizer,
    scale_factor: f64,
    previous_rotation_ccw: f64,
    time_ns: u64,
) -> Option<PointerEvent> {
    let gr_state: UIGestureRecognizerState = gesture.state();
    if !(gr_state == UIGestureRecognizerState::Began
        || gr_state == UIGestureRecognizerState::Changed)
    {
        return None;
    }
    let loc = gesture.locationInView(None);
    let rotation_ccw = gesture.rotation();
    let rotation_cw =
        map::rotation_delta_from_cumulative_rotation(previous_rotation_ccw, rotation_ccw)?;
    let state = gesture_state(loc, scale_factor, time_ns);
    Some(PointerEvent::Gesture(PointerGestureEvent {
        pointer: map::pointer_info_primary_for_type(PointerType::Touch),
        gesture: PointerGesture::Rotate(rotation_cw),
        state,
    }))
}

/// Convert a two-finger `UIPanGestureRecognizer` into a `PointerEvent::Scroll`.
///
/// This is a lightweight convenience helper intended to be called from a
/// `UIPanGestureRecognizer` callback installed by the host view.
///
/// Notes:
/// - Returns `None` unless the recognizer is in `Changed` or `Ended` state and
///   the finite pan delta is non-zero.
/// - `previous_translation` must come from the same coordinate space as this
///   helper uses: either the `CGPoint` returned by the previous
///   `pointer_scroll_from_uipan` call, or a value read from
///   `gesture.translationInView(None)`. Do not mix it with a
///   `translationInView(Some(view))` value. Hosts should reset their stored
///   translation when the recognizer enters `Began`, `Cancelled`, or `Failed`.
/// - UIKit reports pan translation as cumulative point movement since the
///   recognizer began; this helper differences it against `previous_translation`
///   and scales the result into physical pixels.
/// - `time_ns` is written directly to [`PointerState::time`], so callers can
///   keep recognizer-derived scroll events in their host clock domain.
///
/// The returned `CGPoint` is the current cumulative translation and should be
/// retained by the host as the next `previous_translation`.
#[cfg(feature = "gestures")]
pub fn pointer_scroll_from_uipan(
    gesture: &UIPanGestureRecognizer,
    previous_translation: CGPoint,
    scale_factor: f64,
    time_ns: u64,
) -> Option<(PointerEvent, CGPoint)> {
    let gr_state: UIGestureRecognizerState = gesture.state();
    if !(gr_state == UIGestureRecognizerState::Changed
        || gr_state == UIGestureRecognizerState::Ended)
    {
        return None;
    }
    let translation = gesture.translationInView(None);
    let delta = map::pan_scroll_delta_from_cumulative_translation(
        previous_translation.x,
        previous_translation.y,
        translation.x,
        translation.y,
        scale_factor,
    )?;
    let loc = gesture.locationInView(None);
    let state = gesture_state(loc, scale_factor, time_ns);

    Some((
        PointerEvent::Scroll(PointerScrollEvent {
            pointer: map::pointer_info_primary_for_type(PointerType::Touch),
            delta: ScrollDelta::PixelDelta(delta),
            state,
        }),
        translation,
    ))
}

/// Convert a `UIPress` (tvOS/Apple TV remote) into a `KeyboardEvent`.
pub fn keyboard_event_from_uipress(press: &UIPress) -> Option<KeyboardEvent> {
    let state = match press.phase() {
        UIPressPhase::Began => KeyState::Down,
        UIPressPhase::Ended | UIPressPhase::Cancelled => KeyState::Up,
        _ => return None,
    };
    let key = match press.r#type() {
        UIPressType::UpArrow => Key::Named(NamedKey::ArrowUp),
        UIPressType::DownArrow => Key::Named(NamedKey::ArrowDown),
        UIPressType::LeftArrow => Key::Named(NamedKey::ArrowLeft),
        UIPressType::RightArrow => Key::Named(NamedKey::ArrowRight),
        UIPressType::Select => Key::Named(NamedKey::Select),
        UIPressType::Menu => Key::Named(NamedKey::Escape),
        UIPressType::PlayPause => Key::Named(NamedKey::MediaPlayPause),
        _ => Key::Named(NamedKey::Unidentified),
    };
    Some(KeyboardEvent {
        state,
        key,
        code: Code::Unidentified,
        location: Location::Standard,
        modifiers: Modifiers::default(),
        is_composing: false,
        repeat: false,
    })
}

/// Convert a `UIPress` that carries a `UIKey` (hardware keyboard) into a `KeyboardEvent`.
pub fn keyboard_event_from_uikey(press: &UIPress, key: &UIKey) -> Option<KeyboardEvent> {
    let state = match press.phase() {
        UIPressPhase::Began => KeyState::Down,
        UIPressPhase::Ended | UIPressPhase::Cancelled => KeyState::Up,
        _ => return None,
    };

    let usage = u16::try_from(key.keyCode().0).ok();
    let (code, named, location) = usage.map(map::hid_usage_to_code_named_location).unwrap_or((
        Code::Unidentified,
        Some(NamedKey::Unidentified),
        Location::Standard,
    ));
    let modifier_bits = u64::try_from(key.modifierFlags().bits()).unwrap_or_default();
    let modifiers = map::modifiers_from_uikit_modifier_bits(modifier_bits);

    let characters = key.characters().to_string();
    let key_value = if let Some(named) = named {
        Key::Named(named)
    } else if characters.chars().count() == 1 {
        Key::Character(characters)
    } else {
        let unmodified = key.charactersIgnoringModifiers().to_string();
        if unmodified.chars().count() == 1 {
            Key::Character(unmodified)
        } else {
            Key::Named(NamedKey::Unidentified)
        }
    };

    Some(KeyboardEvent {
        state,
        key: key_value,
        code,
        location,
        modifiers,
        is_composing: false,
        repeat: false,
    })
}

/// Convert committed text from UIKit responder callbacks into a
/// [`TextInputEvent`].
///
/// This is intended for `UIKeyInput::insertText:` or similar text-entry paths
/// that yield an [`NSString`] rather than a [`UIPress`]/[`UIKey`].
pub fn insert_text_event_from_nsstring(text: &NSString) -> TextInputEvent {
    ui_events_apple_common::text::text_insert_event(text.to_string())
}

/// Build a delete-backward event for UIKit soft-keyboard responder callbacks.
///
/// This is intended for `UIKeyInput::deleteBackward`.
pub const fn delete_backward_text_event() -> TextInputEvent {
    ui_events_apple_common::text::delete_backward_event()
}

/// Convert the current marked text snapshot into a composition update event.
///
/// This is intended for `UITextInput` implementations that receive marked-text
/// updates.
pub fn composition_update_event_from_nsstring(text: &NSString) -> TextInputEvent {
    ui_events_apple_common::text::composition_update_event_with_utf16_selection(
        text.to_string(),
        None,
        None,
    )
    .expect("composition without a selection is always valid")
}

/// Convert the current marked text snapshot plus its selection into a
/// composition update event.
///
/// This is intended for `UITextInput::setMarkedText:selectedRange:`.
/// Only Foundation’s `NSNotFound` omits the selection. Invalid ranges reject the update.
pub fn composition_update_event_from_nsstring_and_selected_range(
    text: &NSString,
    selected_range: NSRange,
) -> Option<TextInputEvent> {
    if selected_range.location == objc2_foundation::NSNotFound as usize {
        return Some(composition_update_event_from_nsstring(text));
    }
    ui_events_apple_common::text::composition_update_event_with_utf16_selection(
        text.to_string(),
        Some(u32::try_from(selected_range.location).ok()?),
        Some(u32::try_from(selected_range.length).ok()?),
    )
}

/// Build a composition-end event for UIKit text-input callbacks.
pub const fn composition_end_event() -> TextInputEvent {
    ui_events_apple_common::text::composition_end_event()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn last_real_sample_is_current_and_predictions_stay_separate() {
        let pointer = map::pointer_info_primary_for_type(PointerType::Pen);
        let sample = |time| PointerState {
            time,
            ..PointerState::default()
        };
        let update = touch_update(
            pointer,
            alloc::vec![sample(1), sample(2)],
            alloc::vec![sample(3)],
            || panic!(),
        );
        assert_eq!(update.coalesced, [sample(1)]);
        assert_eq!(update.current, sample(2));
        assert_eq!(update.predicted, [sample(3)]);

        let single = touch_update(pointer, Vec::new(), alloc::vec![sample(4)], || sample(3));
        assert!(single.coalesced.is_empty());
        assert_eq!(single.current, sample(3));
        assert_eq!(single.predicted, [sample(4)]);
    }

    #[test]
    #[cfg(feature = "gestures")]
    fn gestures_preserve_the_host_clock_without_rounding() {
        let state = gesture_state(CGPoint::new(1.0, 2.0), 2.0, (1 << 54) + 1);
        assert_eq!(state.time, (1 << 54) + 1);
    }

    #[test]
    fn only_foundation_not_found_omits_the_selection() {
        let text = NSString::from_str("に");
        let update = |location| {
            composition_update_event_from_nsstring_and_selected_range(
                &text,
                NSRange::new(location, 0),
            )
        };
        assert_eq!(
            update(objc2_foundation::NSNotFound as usize),
            Some(composition_update_event_from_nsstring(&text))
        );
        assert_eq!(update(usize::MAX), None);
        assert_eq!(update(2), None);
    }
}
