mod app;
mod theme;

use std::path::PathBuf;
use uni_t_multimeter_dashboard::{device, storage::StoragePaths};

fn main() -> eframe::Result {
    let mut demo = false;
    let mut screenshot = None;
    let mut replay = None;
    let mut data_dir = None;
    let mut args = std::env::args().skip(1).peekable();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--demo" => demo = true,
            "--screenshot" | "--replay" | "--data-dir" => {
                let path = args
                    .next()
                    .filter(|s| !s.is_empty() && !s.starts_with("--"))
                    .unwrap_or_else(|| usage_error(&format!("{arg} requires a path")));
                if arg == "--replay" {
                    replay = Some(PathBuf::from(path));
                } else if arg == "--data-dir" {
                    data_dir = Some(PathBuf::from(path));
                } else {
                    screenshot = Some(PathBuf::from(path));
                }
            }
            "--verify-hold" => {
                match device::verify_hold() {
                    Ok(()) => println!("HOLD toggle verified; original state restored."),
                    Err(error) => {
                        eprintln!("{error}");
                        std::process::exit(1);
                    }
                }
                return Ok(());
            }
            "--probe" => {
                let count = if args.peek().is_some_and(|s| !s.starts_with("--")) {
                    args.next().unwrap().parse().unwrap_or_else(|_| {
                        usage_error("Probe count must be an integer from 1 to 100")
                    })
                } else {
                    3
                };
                if args.peek().is_some() || demo || replay.is_some() || screenshot.is_some() {
                    usage_error("--probe must be used on its own");
                }
                match device::probe(count) {
                    Ok(samples) => {
                        for sample in samples {
                            println!(
                                "{}",
                                serde_json::to_string(&sample).expect("serializable reading")
                            );
                        }
                        return Ok(());
                    }
                    Err(error) => {
                        eprintln!("{error}");
                        std::process::exit(1);
                    }
                }
            }
            "--help" | "-h" => {
                println!(
                    "UNI-T Multimeter Dashboard\n\nUsage: uni-t-multimeter-dashboard [OPTIONS]\n\n  --demo              Explore a simulated signal\n  --replay FILE       Open a recorded CSV session\n  --data-dir DIR      Store settings and recordings in DIR\n  --probe [COUNT]     Read the connected meter without opening a window\n  --screenshot FILE  Save a PNG of the window, then exit\n  --help              Show this help"
                );
                return Ok(());
            }
            _ => {
                eprintln!("Unknown option: {arg}");
                std::process::exit(2);
            }
        }
    }
    if demo && replay.is_some() {
        usage_error("Choose either --demo or --replay");
    }
    let paths = StoragePaths::from_env(data_dir)
        .and_then(|paths| {
            paths.prepare()?;
            Ok(paths)
        })
        .unwrap_or_else(|error| {
            eprintln!("{error}");
            std::process::exit(1)
        });
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("UNI-T Multimeter Dashboard")
            .with_inner_size([1280.0, 880.0])
            .with_min_inner_size([940.0, 720.0]),
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };
    eframe::run_native(
        "UNI-T Multimeter Dashboard",
        options,
        Box::new(move |cc| {
            Ok(Box::new(app::Dashboard::new(
                &cc.egui_ctx,
                paths,
                demo,
                replay,
                screenshot,
            )))
        }),
    )
}

fn usage_error(message: &str) -> ! {
    eprintln!("{message}\nUse --help for available options.");
    std::process::exit(2)
}
