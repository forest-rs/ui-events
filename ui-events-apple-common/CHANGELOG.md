<!-- Instructions

This changelog follows the patterns described here: <https://keepachangelog.com/en/>.

Subheadings to categorize changes are `added, changed, deprecated, removed, fixed, security`.

-->

# Changelog

UI Events Apple Common has not yet been published.

## [Unreleased]

This release has an [MSRV][] of 1.85.

### Changed

- Default pointer contact size stays in physical pixels. Avoid scaling it again.
- Extra mouse buttons no longer imply eraser contact.
- Clamp pressure and tangential pressure to their documented ranges.

### Added

- `EventDisposition` for preserving native responder routing after host callbacks.

- Shared `no_std` mapping helpers for the AppKit and UIKit adapters.

[Unreleased]: https://github.com/endoli/ui-events/compare/v0.3.0...HEAD

[MSRV]: README.md#minimum-supported-rust-version-msrv
