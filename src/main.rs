#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
use std::path::PathBuf;
use wallfly::app::{App, Homes};
use wallfly::tour::Tour;

const HELP: &str = "Wallfly: every photo you own on one wall you can fly through.

  wallfly                     opens the folders you used last time
  wallfly FOLDER...           opens these folders
  wallfly --tour SCRIPT OUT   records a scripted flight (see src/tour.rs)
  wallfly --version

Set WALLFLY_HOME to keep the thumbnails and settings somewhere else.";

fn main() {
    if let Err(e) = run() {
        eprintln!("wallfly: {e}");
        // Started by double click there is no terminal to read, so use a window.
        rfd::MessageDialog::new().set_title("Wallfly cannot start").set_description(&e).show();
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let mut args: Vec<_> = std::env::args_os().skip(1).collect();
    let mut tour = None;
    match args.first().and_then(|a| a.to_str()) {
        Some("--help" | "-h") => {
            println!("{HELP}");
            return Ok(());
        }
        Some("--version" | "-V") => {
            println!("wallfly {}", env!("CARGO_PKG_VERSION"));
            return Ok(());
        }
        Some("--tour") => {
            if args.len() < 3 {
                return Err("--tour needs a script and an output file".into());
            }
            tour = Some(Tour::load(args[1].as_ref(), &PathBuf::from(&args[2]))?);
            args.drain(..3);
        }
        _ => {}
    }
    let mut folders = Vec::new();
    for a in args {
        // Whole paths, so the photo is recognised next time from anywhere.
        let p = std::path::absolute(&a).map_err(|e| e.to_string())?;
        if !p.is_dir() {
            return Err(format!("{} is not a folder", p.display()));
        }
        folders.push(p);
    }
    let size = if tour.is_some() { [1280.0, 720.0] } else { [1360.0, 860.0] };
    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png")).unwrap_or_default();
    let mut o = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_title("Wallfly").with_app_id("wallfly").with_inner_size(size).with_min_inner_size([640.0, 420.0]).with_icon(icon),
        renderer: eframe::Renderer::Wgpu,
        ..Default::default()
    };
    if let eframe::egui_wgpu::WgpuSetup::CreateNew(s) = &mut o.wgpu_options.wgpu_setup {
        // Ask for what this card can really do, so large photos stay whole.
        s.device_descriptor = std::sync::Arc::new(|a: &eframe::wgpu::Adapter| {
            let have = a.limits();
            let base = if a.get_info().backend == eframe::wgpu::Backend::Gl { eframe::wgpu::Limits::downlevel_defaults() } else { eframe::wgpu::Limits::default() };
            eframe::wgpu::DeviceDescriptor {
                label: Some("wallfly"),
                required_limits: eframe::wgpu::Limits {
                    max_texture_dimension_2d: have.max_texture_dimension_2d.min(16_384),
                    max_texture_array_layers: have.max_texture_array_layers.min(2048),
                    max_buffer_size: have.max_buffer_size,
                    ..base
                },
                ..Default::default()
            }
        });
    }
    eframe::run_native("wallfly", o, Box::new(move |cc| Ok(Box::new(App::new(cc, Homes::usual(), folders, tour)?)))).map_err(|e| e.to_string())
}
