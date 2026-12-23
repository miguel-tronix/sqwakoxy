//! Entry point for the Sqwakvox XFCE Rust GUI Presenter.

mod app;
mod theme;

use std::path::PathBuf;

use tracing_subscriber::EnvFilter;

fn main() -> eframe::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::from_default_env())
        .init();

    let initial_docs: Vec<PathBuf> = std::env::args().skip(1).map(PathBuf::from).collect();
    let mut viewport = eframe::egui::ViewportBuilder::default()
        .with_title("Sqwakvox — ACP Document Presenter")
        .with_app_id("sqwakoxy")
        .with_inner_size([1360.0, 860.0])
        .with_min_inner_size([960.0, 600.0]);
    if let Ok(icon) =
        eframe::icon_data::from_png_bytes(include_bytes!("../assets/sqwakoxy-256.png"))
    {
        viewport = viewport.with_icon(std::sync::Arc::new(icon));
    }

    let options = eframe::NativeOptions {
        viewport,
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
