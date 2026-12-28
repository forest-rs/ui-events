// Copyright 2026 the UI Events Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Minimal winit 0.31 beta example that translates [`winit::event::WindowEvent`]
//! into `ui-events` via `ui-events-winit-0-31` and logs each event.

#[cfg(not(target_arch = "wasm32"))]
mod app {
    use std::error::Error;
    use std::time::Instant;

    use ui_events::keyboard::{Key, KeyState, NamedKey};
    use ui_events_winit_0_31::{WindowEventReducer, WindowEventTranslation};
    use winit::application::ApplicationHandler;
    use winit::event::WindowEvent;
    use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
    use winit::window::{
        ImeCapabilities, ImeEnableRequest, ImeRequest, ImeRequestData, Window, WindowAttributes,
        WindowId,
    };

    struct App {
        window: Option<Box<dyn Window>>,
        reducer: WindowEventReducer,
        start: Instant,
    }

    impl App {
        fn new() -> Self {
            Self {
                window: None,
                reducer: WindowEventReducer::default(),
                start: Instant::now(),
            }
        }

        fn timestamp_ns(&self) -> u64 {
            u64::try_from(self.start.elapsed().as_nanos()).unwrap_or(u64::MAX)
        }
    }

    impl ApplicationHandler for App {
        fn can_create_surfaces(&mut self, event_loop: &dyn ActiveEventLoop) {
            if self.window.is_some() {
                return;
            }
            let attrs = WindowAttributes::default().with_title("ui-events winit 0.31 example");
            let window = event_loop
                .create_window(attrs)
                .expect("failed to create winit 0.31 window");
            let ime_enable =
                ImeEnableRequest::new(ImeCapabilities::new(), ImeRequestData::default())
                    .expect("empty IME capabilities should always validate");
            let _ = window.request_ime_update(ImeRequest::Enable(ime_enable));
            self.window = Some(window);
        }

        fn window_event(
            &mut self,
            event_loop: &dyn ActiveEventLoop,
            _window_id: WindowId,
            event: WindowEvent,
        ) {
            if matches!(event, WindowEvent::CloseRequested) {
                event_loop.exit();
                return;
            }

            let scale_factor = self.window.as_ref().map_or(1.0, |w| w.scale_factor());
            let time = self.timestamp_ns();

            if let Some(translated) = self.reducer.reduce(scale_factor, &event, time) {
                match &translated {
                    WindowEventTranslation::Keyboard(key_event) => {
                        println!("keyboard: {key_event:?}");
                        if key_event.state == KeyState::Down
                            && key_event.key == Key::Named(NamedKey::Escape)
                        {
                            event_loop.exit();
                        }
                    }
                    WindowEventTranslation::Pointer(pointer_event) => {
                        println!("pointer: {pointer_event:?}");
                    }
                    WindowEventTranslation::Text(text_events) => {
                        println!("text: {text_events:?}");
                    }
                }
            }
        }
    }

    pub(crate) fn run() -> Result<(), Box<dyn Error>> {
        let event_loop = EventLoop::new()?;
        event_loop.set_control_flow(ControlFlow::Wait);
        event_loop.run_app(Box::new(App::new()))?;
        Ok(())
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    app::run()
}

#[cfg(target_arch = "wasm32")]
fn main() {}
