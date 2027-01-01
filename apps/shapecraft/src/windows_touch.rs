//! Fingers on a Windows touch screen (a Surface), beside the mouse (#264): they go through the touch model the tablets and
//! Linux use, so one finger turns the view, and two move and zoom it. A pen stays the pointer.

use shapecraft_ui::ShapeCraftApp;
use shapecraft_ui::tablet::NativeTouch;
use winit::platform::windows::is_pen;

pub struct Desktop {
    inner: ShapeCraftApp,
    touch: NativeTouch,
}

impl Desktop {
    pub fn new(inner: ShapeCraftApp) -> Self {
        Self { inner, touch: NativeTouch::default() }
    }
}

impl eframe::App for Desktop {
    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw: &mut egui::RawInput) {
        self.touch.fingers_beside_mouse(raw, is_pen, self.inner.workspace());
    }

    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        self.inner.logic(ctx, frame);
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        self.inner.ui(ui, frame);
        let over_view = self.inner.workspace().is_some_and(|ws| ws.viewport_hot);
        self.touch.after_frame(ui.ctx(), over_view);
    }

    fn on_exit(&mut self) {
        self.inner.on_exit();
    }
}
