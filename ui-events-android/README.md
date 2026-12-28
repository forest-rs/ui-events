<!-- We use cargo-rdme to update the README with the contents of lib.rs.
To edit the following section, update it in lib.rs, then run:
cargo rdme --workspace-project=ui-events-android --heading-base-level=0
Full documentation at https://github.com/orium/cargo-rdme -->

<!-- Intra-doc links used in lib.rs should be evaluated here.
See https://linebender.org/blog/doc-include/ for related discussion. -->
<!-- cargo-rdme start -->

Value adapters between Android `InputConnection` and [`ui-events`].

Android splits text input between a platform object and an editor.
A `View` creates a `BaseInputConnection` subclass, the connection receives
IME calls, and the editor reports selection/composition changes through
`InputMethodManager`. This crate translates the values they exchange.

- Text edits become [`TextInputEvent`] values.
- [`selection_from_utf16`] preserves the anchor and caret of `setSelection`.
- [`SurroundingTextProvider`] supplies UTF-16 surrounding text.
- Host snapshots supply selection and composition updates.

A platform integration still has to provide the Java/Kotlin or JNI object,
connection validity, thread affinity, nested batch-edit lifetime, styled
`CharSequence` handling, and `InputMethodManager` notifications.

Android calls Java UTF-16 code units “characters” in most `InputConnection`
methods. Its explicit code-point deletion method is kept separate here.
See the [Android input connection contract](https://developer.android.com/reference/android/view/inputmethod/InputConnection).

[`ui-events`]: https://docs.rs/ui-events/
[`SurroundingTextProvider`]: ui_text_input::SurroundingTextProvider
[`TextInputEvent`]: ui_events::text::TextInputEvent

<!-- cargo-rdme end -->

## Minimum supported Rust Version (MSRV)

This version of UI Events Android has been verified to compile with **Rust 1.85**
and later.

Future versions of UI Events Android might increase the Rust version requirement.

## License

Licensed under either of

* Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE) or
  <http://www.apache.org/licenses/LICENSE-2.0>)
* MIT license ([LICENSE-MIT](LICENSE-MIT) or
  <http://opensource.org/licenses/MIT>)

at your option.

## Contribution

Unless you explicitly state otherwise, any contribution intentionally submitted
for inclusion in the work by you, as defined in the Apache-2.0 license, shall be
dual-licensed as above, without any additional terms or conditions.
