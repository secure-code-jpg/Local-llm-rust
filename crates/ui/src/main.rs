#[cfg(not(target_os = "linux"))]
compile_error!("Local LLM requires Linux with Wayland and Flatpak.");

use std::{env, ffi::OsStr, path::Path, process::ExitCode};

use eframe::egui;

mod demo;
mod live;
mod welcome;

const APP_ID: &str = "io.github.secure_code_jpg.LocalLlm";

fn check_session(in_flatpak: bool, display: Option<&OsStr>) -> Result<(), &'static str> {
    if !in_flatpak {
        return Err("Launch Local LLM through Flatpak.");
    }
    if display.is_none_or(OsStr::is_empty) {
        return Err("Local LLM requires a Wayland session.");
    }
    Ok(())
}

fn main() -> ExitCode {
    let role = sandbox::Role::Ui;
    if let Err(reason) = sandbox::enter(role).and_then(|()| sandbox::context(role)) {
        eprintln!("Window isolation failed. {reason}");
        return ExitCode::FAILURE;
    }
    if let Err(message) = check_session(
        Path::new("/.flatpak-info").is_file(),
        env::var_os("WAYLAND_DISPLAY").as_deref(),
    ) {
        eprintln!("{message}");
        return ExitCode::FAILURE;
    }

    let Ok(local_llm_core::cpu::Notice::Inventory(inventory)) =
        local_llm_core::wire::read(std::io::stdin().lock(), &mut [0; 1024])
    else {
        return ExitCode::FAILURE;
    };
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_app_id(APP_ID)
            .with_inner_size([880.0, 650.0])
            .with_min_inner_size([360.0, 440.0]),
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };
    match eframe::run_native(
        "Local LLM",
        options,
        Box::new(move |cc| Ok(Box::new(welcome::App::new(cc.egui_ctx.clone(), inventory)))),
    ) {
        Ok(()) => ExitCode::SUCCESS,
        Err(_) => {
            eprintln!("Local LLM could not open its Wayland window. Check Wayland and DRI access.");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requires_flatpak_even_with_a_display() {
        assert!(check_session(false, Some(OsStr::new("wayland-0"))).is_err());
    }

    #[test]
    fn refuses_a_missing_or_empty_wayland_display() {
        assert!(check_session(true, None).is_err());
        assert!(check_session(true, Some(OsStr::new(""))).is_err());
    }

    #[test]
    fn accepts_a_wayland_session_in_flatpak() {
        assert_eq!(check_session(true, Some(OsStr::new("wayland-1"))), Ok(()));
    }
}
