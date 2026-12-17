//! What the bootstrapper tells the window that shows its progress.

use std::sync::{Arc, Mutex};

use eframe::egui;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Taskbar {
    #[default]
    Indeterminate,
    Normal,
    Error,
}

#[derive(Clone, Debug, Default)]
pub struct DialogState {
    pub message: String,
    /// From 0 to 1, or `None` for a progress bar that just moves.
    pub progress: Option<f32>,
    pub taskbar: Taskbar,
    pub cancel_enabled: bool,
    pub closed: bool,
}

#[derive(Default)]
struct Shared {
    state: Mutex<DialogState>,
    context: Mutex<Option<egui::Context>>,
}

#[derive(Clone, Default)]
pub struct DialogHandle(Arc<Shared>);

impl DialogHandle {
    pub fn new(message: &str) -> Self {
        let handle = Self::default();
        handle.update(|state| state.message = message.into());
        handle
    }

    pub fn state(&self) -> DialogState {
        self.0.state.lock().unwrap().clone()
    }

    pub fn update(&self, change: impl FnOnce(&mut DialogState)) {
        change(&mut self.0.state.lock().unwrap());
        if let Some(context) = &*self.0.context.lock().unwrap() {
            context.request_repaint();
        }
    }

    pub fn close(&self) {
        self.update(|state| state.closed = true);
    }

    /// Lets changes redraw the window right away.
    pub fn attach(&self, context: &egui::Context) {
        *self.0.context.lock().unwrap() = Some(context.clone());
    }
}
