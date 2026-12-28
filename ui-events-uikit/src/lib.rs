// Copyright 2026 the UI Events Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! UIKit (iOS/tvOS) adapter using `objc2`.
//!
//! This crate provides lightweight helpers to convert UIKit events into
//! [`ui-events`] types, mirroring the style of the `ui-events-web` and
//! `ui-events-winit` adapters.
//!
//! For low-level integration, your `UIView` or responder can call these
//! helpers from the corresponding UIKit callbacks, or install
//! `UIKitInputResponder` as a reusable responder for touch, remote, and
//! keyboard input. For native text input, `UIKitTextInputView` provides a
//! hierarchy-backed `UIView` that hosts a caller-owned editor.
//!
//! Currently supported:
//!
//! - Pointer (touch/stylus/mouse) down/up/move/cancel
//! - Pencil hover enter/move/leave when UIKit reports region phases
//! - tvOS remote presses → keyboard
//! - Hardware keyboard via `UIPress` + `UIKey`
//! - Text-input mapping helpers for committed text, composition updates, and
//!   UTF-16 replacement ranges
//! - `UIKitInputResponder`, a reusable `UIResponder` for touch, remote, and
//!   keyboard input. Host callbacks return [`EventDisposition`] so unhandled
//!   inputs continue through UIKit's normal responder chain.
//! - `UIKitTextInputView`, a hierarchy-backed `UIView` implementing
//!   `UIKeyInput` and `UITextInput` for soft keyboards, marked text,
//!   autocorrection, multistage input, selection, and input geometry.
//!
//! ## Feature Policy
//!
//! - `std` is enabled by default and uses the platform math intrinsics.
//! - `libm` is required for `no_std` builds because stylus pressure normalization uses `sin`.
//! - The crate is `no_std` with `alloc` when default features are disabled.
//!   The `objc2*` crates are still compiled with their `std` feature enabled on
//!   Apple mobile targets to support Objective-C runtime integration.
//! - Defaults avoid pulling in unnecessary APIs by disabling default features
//!   for `objc2*` crates and enabling only the UIKit symbols this crate uses.
//!
//! ## Pointer Notes
//!
//! - Touch positions come from `UITouch::preciseLocationInView(None)`, scaled
//!   from points into physical pixels. The caller chooses the view coordinate
//!   space by passing the view to UIKit before using lower-level mappers.
//! - Touch timestamps use UIKit's monotonic seconds-since-boot timebase, not
//!   Unix epoch time.
//! - Touch pressure is derived from `UITouch.force/maximumPossibleForce` when available.
//! - Stylus (Apple Pencil) pressure is converted from force along the stylus axis to
//!   perpendicular-to-surface pressure using `sin(altitudeAngle)`.
//! - Stylus orientation is mapped from `altitudeAngle`/`azimuthAngleInView`.
//! - Pencil hover maps to enter/move/leave when UIKit reports `RegionEntered`,
//!   `RegionMoved`, and `RegionExited`.
//! - Finger touches use `button: None`, matching the DOM `TouchEvent` path in
//!   `ui-events-web`. Active stylus contacts use `PointerButton::Primary`.
//! - Indirect-pointer touches map to mouse input, while older indirect touches
//!   such as remote trackpads remain touch input.
//! - Pointer events created with a `UIEvent` preserve its keyboard modifiers.
//! - [`UIKitPointerState`] assigns primary identity to the first active contact
//!   of each pointer type. Both responders maintain this state. Use the pair
//!   of pointer type and ID to distinguish concurrent finger and Pencil input.
//!   Lifting a primary contact does not change the identity of remaining contacts.
//! - A custom view can pass a batch to `UIKitInputResponder::handle_touch_set`
//!   or `handle_press_set`. Forward only the returned subset to the matching
//!   superclass method, preserving the original event. Each item has already
//!   been dispatched to the host once.
//! - UIKit exposes stylus `rollAngle`, but `ui-events` currently has no roll field.
//! - UIKit exposes estimated-property update APIs, but `ui-events` currently has no sample-revision
//!   metadata for correcting previously emitted stylus samples.
//! - UIKit does not expose a tangential-pressure value on `UITouch`, so
//!   `PointerState::tangential_pressure` remains `0.0` for this adapter.
//!
//! ## Gestures
//!
//! - Pinch gesture recognizers map to `PointerGesture::Pinch`
//!   by differencing UIKit's cumulative `scale` against a caller-provided
//!   previous scale. Rotation gesture recognizers follow the same pattern with
//!   cumulative counterclockwise `rotation` values.
//! - Two-finger pan gesture recognizers can map to
//!   `PointerEvent::Scroll` by differencing UIKit's cumulative translation
//!   against a caller-provided previous translation.
//! - Gesture helpers accept a host-provided nanosecond timestamp because UIKit
//!   gesture recognizers do not expose their own event timestamp.
//!
//! ## Text Notes
//!
//! - [`text`] contains value-based helpers for translating UIKit UTF-16
//!   location/length pairs and text callbacks into [`TextInputEvent`] values.
//! - Native callback helpers accept UIKit's `NSString` and `NSRange` values
//!   without making the editor depend on UIKit.
//! - `text_host` maps synchronous UIKit range, text, geometry, exact hit-test,
//!   and closest-position queries onto [`ui_text_input`] capabilities.
//! - `UIKitInputResponder` remains a callback adapter and does not own a text
//!   input session. Use `UIKitTextInputView` when UIKit must make the adapter a
//!   first responder and drive the software keyboard.
//!
//! ## High-Level Helpers
//!
//! - `UIKitInputResponder`
//! - `UIKitTextInputView`
//! - `keyboard_event_from_uipress`
//! - `keyboard_event_from_uikey`
//! - `insert_text_event_from_nsstring`
//! - `delete_backward_text_event`
//! - `composition_update_event_from_nsstring_and_selected_range`
//! - `composition_end_event`
//! - `text::text_insert_event`
//! - `text::composition_update_event_with_utf16_ranges`
//! - `text_host::selected_text_range_from_host`
//! - `text_host::closest_offset_to_point_from_host`
//! - `pointer_event_from_touch_and_event`
//! - `pointer_event_from_touch` (uncommon convenience helper)
//! - `pointer_scroll_from_uipan` (feature: `gestures`)
//! - `pointer_gesture_from_uipinch` (feature: `gestures`)
//! - `pointer_gesture_from_uirotation` (feature: `gestures`)
//! - `mapping::pan_scroll_delta_from_cumulative_translation` (feature: `gestures`)
//! - `mapping::pinch_delta_from_cumulative_scale` (feature: `gestures`)
//! - `mapping::rotation_delta_from_cumulative_rotation` (feature: `gestures`)
//!
//! If you prefer, low-level mappers in [`mapping`] let you build events from
//! raw values (e.g. coordinates, button number, modifier booleans) without
//! pulling in UIKit types in your own code.
//!
//! [`ui-events`]: https://docs.rs/ui-events/
//! [`TextInputEvent`]: ui_events::text::TextInputEvent

#![allow(unsafe_code, reason = "We access platform libraries using ffi.")]
#![no_std]

extern crate alloc;

pub mod mapping;
pub use mapping::UIKitPointerState;
pub use ui_events_apple_common::EventDisposition;
pub use ui_events_apple_common::text;

#[cfg(any(target_os = "ios", target_os = "tvos"))]
pub mod input_responder;
#[cfg(any(target_os = "ios", target_os = "tvos"))]
pub mod text_host;
#[cfg(any(target_os = "ios", target_os = "tvos"))]
pub mod text_input_view;
#[cfg(any(target_os = "ios", target_os = "tvos"))]
pub mod uikit;

// Top-level re-exports for convenience.
#[cfg(any(target_os = "ios", target_os = "tvos"))]
pub use input_responder::{UIKitInputResponder, UIKitInputResponderHost};
#[cfg(any(target_os = "ios", target_os = "tvos"))]
pub use text_input_view::{UIKitSelectionRect, UIKitTextInputView, UIKitTextInputViewHost};
#[cfg(any(target_os = "ios", target_os = "tvos"))]
pub use uikit::{
    composition_end_event, composition_update_event_from_nsstring,
    composition_update_event_from_nsstring_and_selected_range, delete_backward_text_event,
    insert_text_event_from_nsstring,
};
#[cfg(any(target_os = "ios", target_os = "tvos"))]
pub use uikit::{keyboard_event_from_uikey, keyboard_event_from_uipress};
#[cfg(any(target_os = "ios", target_os = "tvos"))]
pub use uikit::{pointer_event_from_touch, pointer_event_from_touch_and_event};
#[cfg(all(any(target_os = "ios", target_os = "tvos"), feature = "gestures"))]
pub use uikit::{
    pointer_gesture_from_uipinch, pointer_gesture_from_uirotation, pointer_scroll_from_uipan,
};
