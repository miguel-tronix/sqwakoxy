//! Library root for the Sqwakvox XFCE Rust GUI Presenter.
//!
//! Keeps command line handling ([`Config`]) and the entrypoint ([`run`]) out of
//! `main.rs` so the presenter boots through a plain, testable API.

pub mod app;
pub mod theme;

use std::path::PathBuf;

pub use app::{PresenterApp, configure_fonts};

/// Presentation configuration gathered from the command line.
#[derive(Clone, Debug, Default)]
pub struct Config {
    /// Documents to open on startup, in the order they were given.
    pub initial_docs: Vec<PathBuf>,
}

impl Config {
    /// Group command line arguments into a [`Config`].
    ///
    /// Every argument is a document path (file or URL), so there is nothing to
    /// reject here: unknown files are reported through the status bar instead.
    pub fn build(args: &[String]) -> Config {
        Config {
            initial_docs: args.iter().map(PathBuf::from).collect(),
        }
    }
}

/// Configure the window and hand control over to the egui application.
pub fn run(config: Config) -> eframe::Result<()> {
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
            configure_fonts(&cc.egui_ctx);
            Ok(Box::new(PresenterApp::new(config.initial_docs)))
        }),
    )
}
