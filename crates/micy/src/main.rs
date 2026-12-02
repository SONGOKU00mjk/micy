//! Native Linux configuration app for ATK A9-family mice.

mod app;
mod theme;

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Micy")
            .with_inner_size([1000.0, 740.0])
            .with_min_inner_size([840.0, 620.0]),
        ..Default::default()
    };
    eframe::run_native(
        "Micy",
        options,
        Box::new(|cc| Ok(Box::new(app::Micy::new(cc)))),
    )
}
