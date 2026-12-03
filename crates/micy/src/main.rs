//! Micy — native Linux configuration app for ATK A9-family mice.
//!
//! The window is drawn on the CPU (see [`window`]): a settings panel does not
//! need a GPU, and skipping the graphics driver keeps the app light.

mod app;
mod theme;
mod window;

fn main() -> Result<(), winit::error::EventLoopError> {
    let viewport = egui::ViewportBuilder::default()
        .with_title("Micy")
        .with_app_id("Micy")
        .with_inner_size([1000.0, 740.0])
        .with_min_inner_size([840.0, 620.0]);
    window::run(viewport, app::Micy::new)
}

impl window::App for app::Micy {
    fn ui(&mut self, ui: &mut egui::Ui) {
        app::Micy::ui(self, ui);
    }
}
