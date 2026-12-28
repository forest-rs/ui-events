<!-- Instructions

This changelog follows the patterns described here: <https://keepachangelog.com/en/>.

Subheadings to categorize changes are `added, changed, deprecated, removed, fixed, security`.

-->

# Changelog

This crate is currently unpublished (`publish = false`) while tracking `winit-core` `0.31.0-beta.5`.

## [Unreleased]

This release has an [MSRV][] of 1.89.

### Changed

* Wheel deltas represent viewport navigation. Remove compensating sign flips on both axes for line and pixel deltas.

### Fixed

* Count completed taps per pointer type, device and button. Preserve a released touch across leave and clear held state on focus loss.
* Report fallback pressure for a pressed mouse button.

* Rejected preedit updates preserve composition state, including when the offset exceeds the portable range.

### Added

* Initial `ui-events-winit-0-31` adapter crate bridging `winit-core` `0.31.0-beta.5` events into `ui-events`.
* Host-clocked `WindowEventReducer` supporting unified pointer events (`PointerEntered`, `PointerLeft`, `PointerMoved`, `PointerButton`), mouse, multi-touch (with cancellation detection on un-released `PointerLeft`), tablet tools (pen/eraser/barrel buttons, pressure, tilt/angle orientation, tangential pressure), mouse wheel, pinch/rotation gestures, keyboard events (sharing `keyboard-types` 0.8 directly with `winit-core`), and IME events (`Preedit`, `Commit`, `DeleteSurrounding`, `Disabled`).

[MSRV]: README.md#minimum-supported-rust-version-msrv
