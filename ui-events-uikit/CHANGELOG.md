<!-- Instructions

This changelog follows the patterns described here: <https://keepachangelog.com/en/>.

Subheadings to categorize changes are `added, changed, deprecated, removed, fixed, security`.

-->

# Changelog

UI Events UIKit has not yet been published.

## [Unreleased]

This release has an [MSRV][] of 1.85.

### Fixed

- Pass Foundation’s `NSNotFound` to omit the marked-text selection. An invalid range now rejects the update.

### Changed

- Preserve multi-scalar logical key strings and report empty produced strings as dead keys.

### Added

- UIKit touch, remote, and keyboard adapter helpers.
- `UIKitInputResponder`, a reusable `UIResponder` for touch, remote, and keyboard input.
- `UIKitTextInputView`, a hierarchy-backed `UIView` implementing `UIKeyInput`
  and `UITextInput` for software keyboards and multistage input.
- Native text, composition, and soft-keyboard callback adapters.
- Host-query adapters for UIKit text, ranges, geometry, and hit testing.

[Unreleased]: https://github.com/endoli/ui-events/compare/v0.3.0...HEAD

[MSRV]: README.md#minimum-supported-rust-version-msrv
