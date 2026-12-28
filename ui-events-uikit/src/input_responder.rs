// Copyright 2026 the UI Events Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Reusable UIKit responder for touch, remote, and keyboard input.

use alloc::{boxed::Box, vec::Vec};
use core::cell::RefCell;

use objc2::rc::Retained;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_foundation::NSSet;
use objc2_ui_kit::{UIEvent, UIKey, UIPress, UIPressesEvent, UIResponder, UITouch};
use ui_events::keyboard::KeyboardEvent;
use ui_events::pointer::PointerEvent;
use ui_events_apple_common::EventDisposition;

use crate::{UIKitPointerState, keyboard_event_from_uikey, keyboard_event_from_uipress};

/// Host-side event sink for [`UIKitInputResponder`].
pub trait UIKitInputResponderHost {
    /// Handle a translated UIKit keyboard or remote-button event and report
    /// whether native responder routing should stop.
    fn handle_keyboard_event(&self, event: KeyboardEvent) -> EventDisposition;

    /// Handle a translated UIKit touch or stylus pointer event and report
    /// whether native responder routing should stop.
    fn handle_pointer_event(&self, event: PointerEvent) -> EventDisposition;

    /// Return the scale factor used when converting UIKit pointer positions
    /// from logical points into physical pixels.
    fn pointer_scale_factor(&self) -> f64;
}

#[doc(hidden)]
pub struct InputResponderState {
    host: Box<dyn UIKitInputResponderHost>,
    pointers: RefCell<UIKitPointerState>,
}

impl core::fmt::Debug for InputResponderState {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("InputResponderState")
            .field("host", &"<dyn UIKitInputResponderHost>")
            .finish()
    }
}

define_class!(
    #[unsafe(super = UIResponder)]
    #[thread_kind = objc2::MainThreadOnly]
    #[name = "UIEventsUIKitInputResponder"]
    #[ivars = InputResponderState]
    #[doc = "Reusable UIKit responder for touch, remote, and keyboard input."]
    pub struct UIKitInputResponder;

    impl UIKitInputResponder {
        #[unsafe(method(canBecomeFirstResponder))]
        fn can_become_first_responder(&self) -> bool {
            true
        }

        #[unsafe(method(touchesBegan:withEvent:))]
        fn touches_began(&self, touches: &NSSet<UITouch>, event: Option<&UIEvent>) {
            if let Some(unhandled) = self.handle_touch_set(touches, event) {
                // SAFETY: This invokes the overridden method on `UIResponder`.
                unsafe { msg_send![super(self), touchesBegan: &*unhandled, withEvent: event] }
            }
        }

        #[unsafe(method(touchesMoved:withEvent:))]
        fn touches_moved(&self, touches: &NSSet<UITouch>, event: Option<&UIEvent>) {
            if let Some(unhandled) = self.handle_touch_set(touches, event) {
                // SAFETY: This invokes the overridden method on `UIResponder`.
                unsafe { msg_send![super(self), touchesMoved: &*unhandled, withEvent: event] }
            }
        }

        #[unsafe(method(touchesEnded:withEvent:))]
        fn touches_ended(&self, touches: &NSSet<UITouch>, event: Option<&UIEvent>) {
            if let Some(unhandled) = self.handle_touch_set(touches, event) {
                // SAFETY: This invokes the overridden method on `UIResponder`.
                unsafe { msg_send![super(self), touchesEnded: &*unhandled, withEvent: event] }
            }
        }

        #[unsafe(method(touchesCancelled:withEvent:))]
        fn touches_cancelled(&self, touches: &NSSet<UITouch>, event: Option<&UIEvent>) {
            if let Some(unhandled) = self.handle_touch_set(touches, event) {
                // SAFETY: This invokes the overridden method on `UIResponder`.
                unsafe { msg_send![super(self), touchesCancelled: &*unhandled, withEvent: event] }
            }
        }

        #[unsafe(method(pressesBegan:withEvent:))]
        fn presses_began(&self, presses: &NSSet<UIPress>, event: Option<&UIPressesEvent>) {
            if let Some(unhandled) = self.handle_press_set(presses) {
                // SAFETY: This invokes the overridden method on `UIResponder`.
                unsafe { msg_send![super(self), pressesBegan: &*unhandled, withEvent: event] }
            }
        }

        #[unsafe(method(pressesChanged:withEvent:))]
        fn presses_changed(&self, presses: &NSSet<UIPress>, event: Option<&UIPressesEvent>) {
            if let Some(unhandled) = self.handle_press_set(presses) {
                // SAFETY: This invokes the overridden method on `UIResponder`.
                unsafe { msg_send![super(self), pressesChanged: &*unhandled, withEvent: event] }
            }
        }

        #[unsafe(method(pressesEnded:withEvent:))]
        fn presses_ended(&self, presses: &NSSet<UIPress>, event: Option<&UIPressesEvent>) {
            if let Some(unhandled) = self.handle_press_set(presses) {
                // SAFETY: This invokes the overridden method on `UIResponder`.
                unsafe { msg_send![super(self), pressesEnded: &*unhandled, withEvent: event] }
            }
        }

        #[unsafe(method(pressesCancelled:withEvent:))]
        fn presses_cancelled(&self, presses: &NSSet<UIPress>, event: Option<&UIPressesEvent>) {
            if let Some(unhandled) = self.handle_press_set(presses) {
                // SAFETY: This invokes the overridden method on `UIResponder`.
                unsafe { msg_send![super(self), pressesCancelled: &*unhandled, withEvent: event] }
            }
        }
    }
);

impl UIKitInputResponder {
    /// Create a reusable UIKit responder for touch, remote, and keyboard input.
    pub fn new(mtm: MainThreadMarker, host: Box<dyn UIKitInputResponderHost>) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(InputResponderState {
            host,
            pointers: RefCell::new(UIKitPointerState::default()),
        });
        // SAFETY: `UIResponder` has no additional initialization requirements.
        unsafe { msg_send![super(this), init] }
    }

    /// Dispatch each touch once and return only the touches the host did not handle.
    ///
    /// Forward the returned set to the matching superclass callback with the
    /// original event. An empty input or a fully handled batch returns `None`.
    #[must_use = "forward the unhandled touches to the matching UIKit callback"]
    pub fn handle_touch_set(
        &self,
        touches: &NSSet<UITouch>,
        event: Option<&UIEvent>,
    ) -> Option<Retained<NSSet<UITouch>>> {
        dispatch_set(touches, |touch| self.handle_touch(touch, event))
    }

    /// Translate a single `UITouch` and optional `UIEvent`, then forward it to
    /// the host.
    pub fn handle_touch(&self, touch: &UITouch, event: Option<&UIEvent>) -> EventDisposition {
        let scale_factor = self.ivars().host.pointer_scale_factor();
        let event = self
            .ivars()
            .pointers
            .borrow_mut()
            .event_from_touch(touch, event, scale_factor);
        if let Some(event) = event {
            self.ivars().host.handle_pointer_event(event)
        } else {
            EventDisposition::Unhandled
        }
    }

    /// Clear contact identity retained across UIKit callbacks.
    pub fn clear_pointer_state(&self) {
        self.ivars().pointers.borrow_mut().clear();
    }

    /// Dispatch each press once and return only the presses the host did not handle.
    ///
    /// Forward the returned set to the matching superclass callback with the
    /// original event. An empty input or a fully handled batch returns `None`.
    #[must_use = "forward the unhandled presses to the matching UIKit callback"]
    pub fn handle_press_set(&self, presses: &NSSet<UIPress>) -> Option<Retained<NSSet<UIPress>>> {
        let mtm = MainThreadMarker::from(self);
        dispatch_set(presses, |press| self.handle_press(press, mtm))
    }

    /// Translate a single `UIPress`, preferring attached `UIKey` information
    /// when available, then forward it to the host.
    pub fn handle_press(&self, press: &UIPress, mtm: MainThreadMarker) -> EventDisposition {
        let event = press
            .key(mtm)
            .as_deref()
            .and_then(|key: &UIKey| keyboard_event_from_uikey(press, key))
            .or_else(|| keyboard_event_from_uipress(press));
        if let Some(event) = event {
            self.ivars().host.handle_keyboard_event(event)
        } else {
            EventDisposition::Unhandled
        }
    }
}

// Retain the original native objects so the superclass sees the same contacts.
pub(crate) fn dispatch_set<T: objc2::Message>(
    items: &NSSet<T>,
    mut dispatch: impl FnMut(&T) -> EventDisposition,
) -> Option<Retained<NSSet<T>>> {
    let remaining: Vec<_> = items
        .iter()
        .filter(|item| !dispatch(item).is_handled())
        .collect();
    (!remaining.is_empty()).then(|| NSSet::from_retained_slice(&remaining))
}

#[cfg(test)]
mod tests {
    use super::*;
    use objc2_foundation::NSString;

    #[test]
    fn mixed_batch_dispatches_once_and_preserves_native_identity() {
        let first = NSString::from_str("first");
        let second = NSString::from_str("second");
        let set = NSSet::from_slice(&[&*first, &*second]);
        let mut visits = [0, 0];
        let remaining = dispatch_set(&set, |item| {
            if core::ptr::eq(item, &*first) {
                visits[0] += 1;
                EventDisposition::Handled
            } else {
                visits[1] += 1;
                EventDisposition::Unhandled
            }
        })
        .unwrap();
        assert_eq!(visits, [1, 1]);
        assert_eq!(remaining.len(), 1);
        assert!(core::ptr::eq(&*remaining.iter().next().unwrap(), &*second));
    }

    #[test]
    fn forward_only_nonempty_remainders() {
        let empty = NSSet::<NSString>::new();
        assert!(dispatch_set(&empty, |_| panic!()).is_none());
        let set = NSSet::from_retained_slice(&[NSString::from_str("a"), NSString::from_str("b")]);
        assert!(dispatch_set(&set, |_| EventDisposition::Handled).is_none());
        assert_eq!(
            dispatch_set(&set, |_| EventDisposition::Unhandled)
                .unwrap()
                .len(),
            2
        );
    }
}
