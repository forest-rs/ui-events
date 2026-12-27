<div align="center">

# UI Events for Winit 0.31

A library for bridging [`winit`] 0.31 ([`winit_core`]) events into the [`ui-events`] model.

[![Linebender Zulip, #general channel](https://img.shields.io/badge/Linebender-%23general-blue?logo=Zulip)](https://xi.zulipchat.com/#narrow/channel/147921-general)
[![Apache 2.0 or MIT license.](https://img.shields.io/badge/license-Apache--2.0_OR_MIT-blue.svg)](#license)
[![Build status](https://github.com/endoli/ui-events/workflows/CI/badge.svg)](https://github.com/endoli/ui-events/actions)

</div>

> **Beta / Unpublished**: This crate currently tracks the `winit-core` `0.31.0-beta.5` pre-release (`publish = false`) so `winit` 0.31 support can evolve alongside `ui-events-winit` (`winit` 0.30).

<!-- We use cargo-rdme to update the README with the contents of lib.rs.
To edit the following section, update it in lib.rs, then run:
cargo rdme --workspace-project=ui-events-winit-0-31 --heading-base-level=0
Full documentation at https://github.com/orium/cargo-rdme -->

<!-- Intra-doc links used in lib.rs should be evaluated here.
See https://linebender.org/blog/doc-include/ for related discussion. -->
[`ui-events`]: https://docs.rs/ui-events/
[`winit`]: https://docs.rs/winit/
[`winit_core`]: https://docs.rs/winit-core/
[`WindowEventReducer`]: src/lib.rs
[`WindowEventReducer::reduce`]: src/lib.rs
<!-- cargo-rdme start -->

This crate bridges [`winit`] 0.31's native input events (mouse, touch, tablet
tool, keyboard, IME, etc.) into the [`ui-events`] model via [`winit_core`].

Depending on [`winit_core`] rather than the top-level `winit` facade means
this adapter works for both standard `winit` 0.31 applications (since
`winit` re-exports `winit-core`'s event types) and custom `winit-core`
backends without pulling in platform windowing dependencies.

The primary entry point is [`WindowEventReducer`].

Call [`WindowEventReducer::reduce`] with nanoseconds in the host clock
domain so input, timers, frame sampling, submission timestamps, and
diagnostics can share one timeline.
The timestamp must be real monotonic nanoseconds, not milliseconds,
microseconds, frame counts, or a constant value; tap counting uses
nanosecond-duration thresholds.

[`ui-events`]: https://docs.rs/ui-events/
[`winit`]: https://docs.rs/winit/

<!-- cargo-rdme end -->

## Minimum supported Rust Version (MSRV)

This version of UI Events for Winit 0.31 requires **Rust 1.89** and later with the workspace lockfile.

Future versions of UI Events for Winit 0.31 might increase the Rust version requirement.
It will not be treated as a breaking change and as such can even happen with small patch releases.

## Community

[![Linebender Zulip](https://img.shields.io/badge/Xi%20Zulip-%23general-blue?logo=Zulip)](https://xi.zulipchat.com/#narrow/channel/147921-general)

Discussion of UI Events development happens in the [Linebender Zulip](https://xi.zulipchat.com/), specifically the [#general channel](https://xi.zulipchat.com/#narrow/channel/147921-general).
All public content can be read without logging in.

## License

Licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE) or <http://www.apache.org/licenses/LICENSE-2.0>)
- MIT license ([LICENSE-MIT](LICENSE-MIT) or <http://opensource.org/licenses/MIT>)

at your option.

## Contribution

Contributions are welcome by pull request. The [Rust code of conduct] applies.
Please feel free to add your name to the [AUTHORS] file in any substantive pull request.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in the work by you, as defined in the Apache-2.0 license, shall be licensed as above, without any additional terms or conditions.

[Rust Code of Conduct]: https://www.rust-lang.org/policies/code-of-conduct
[AUTHORS]: ../AUTHORS
