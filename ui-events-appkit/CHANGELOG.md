<!-- Instructions

This changelog follows the patterns described here: <https://keepachangelog.com/en/>.

Subheadings to categorize changes are `added, changed, deprecated, removed, fixed, security`.

-->

# Changelog

UI Events AppKit has not yet been published.

## [Unreleased]

This release has an [MSRV][] of 1.85.

### Fixed

- Use Foundation’s `NSNotFound` for absent ranges and missed hit tests. Pass `NSNotFound` to omit a replacement target. Unrepresentable explicit ranges now reject the edit.

### Changed

- Use `NSTextInputClient`’s `setMarkedText:selectedRange:replacementRange:` for marked text. The responder no longer implements the deprecated two-argument selector.
- Return `EventDisposition` from host input callbacks so unhandled input can continue through AppKit.
- Preserve full logical key strings, including composed characters and dead keys.
- Mouse events carrying tablet samples retain pen data. Pointer IDs now derive from AppKit’s device ID. Use `AppKitInputResponder` or keep an `AppKitPointerState` per stream to identify erasers and persistent tools from proximity events. Clear it after missed exits.
- Both responders track left and right modifiers independently. Call `clear_keyboard_state()` on either responder when its window loses key status.
- `AppKitTextInputResponder::handle_keyboard_nsevent` now routes key downs through the input context first. Remove any duplicate host call to `handleEvent:`. Only declined key downs reach the keyboard callback. Releases and modifier changes still reach it independently.

### Added

- AppKit pointer and keyboard adapter helpers.
- `AppKitInputResponder`, a reusable `NSResponder` for pointer and keyboard input.
- Native text, composition, replacement-range, and edit-command callback adapters.
- Safe host-query adapters for AppKit text, ranges, geometry, and hit testing.
- `AppKitTextInputResponder`, including IME lifecycle notifications and native
  forwarding for unhandled keyboard and edit-command input.

[Unreleased]: https://github.com/endoli/ui-events/compare/v0.3.0...HEAD

[MSRV]: README.md#minimum-supported-rust-version-msrv
