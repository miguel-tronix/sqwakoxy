//! Entry point for the Sqwakvox XFCE Rust GUI Presenter.

mod app;

use std::path::PathBuf;

use tracing_subscriber::EnvFilter;

fn main() -> eframe::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::from_default_env())
        .init();

    let initial_docs: Vec<PathBuf> = std::env::args().skip(1).map(PathBuf::from).collect();
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("Sqwakvox — ACP Document Presenter")
            .with_inner_size([1360.0, 860.0])
            .with_min_inner_size([960.0, 600.0]),
        ..Default::default()
    };

    eframe::run_native(
        "Sqwakvox",
        options,
        Box::new(move |cc| {
            app::configure_fonts(&cc.egui_ctx);
            Ok(Box::new(app::PresenterApp::new(initial_docs)))
        }),
    )
}
