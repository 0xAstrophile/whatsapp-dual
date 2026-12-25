#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#![allow(deprecated)]

mod accounts;
mod app;
mod audio;
mod backend;
mod bidi;
mod demo;
mod docview;
mod emoji;
mod icon;
mod format;
mod kinds;
mod links;
mod media;
mod motion;
mod multi;
mod net;
mod raster;
mod sounds;
mod store;
mod sys;
mod theme;
mod update;
mod vault;
mod video;

fn startup_log(message: &str) {
    use std::io::Write;
    let path = store::data_dir().join("startup.log");
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let t = chrono::Local::now().format("%Y-%m-%d %H:%M:%S");
        let _ = writeln!(f, "{t} {message}");
    }
}

#[cfg(windows)]
fn show_startup_error(message: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
    let text: Vec<u16> = format!(
        "WhatsApp Dual gagal dibuka.\n\n{message}\n\nDetailnya disimpan di:\n%APPDATA%\\whatsapp-rs\\startup.log"
    )
    .encode_utf16()
    .chain(Some(0))
    .collect();
    let title: Vec<u16> = "WhatsApp Dual".encode_utf16().chain(Some(0)).collect();
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            text.as_ptr(),
            title.as_ptr(),
            MB_OK | MB_ICONERROR,
        );
    }
}

#[cfg(not(windows))]
fn show_startup_error(_message: &str) {}

fn install_panic_hook() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let message = format!("panic: {info}");
        startup_log(&message);
        // A GUI-subsystem process has no visible stderr. Without this, a
        // startup panic looks exactly like double-clicking a blank icon.
        show_startup_error(&message);
        previous(info);
    }));
}

fn main() {
    install_panic_hook();
    let demo = std::env::args().any(|a| a == "--demo");
    let hidden = std::env::args().any(|a| a == "--background");
    if !demo {
        startup_log(&format!(
            "start version={} hidden={hidden} exe={:?}",
            env!("CARGO_PKG_VERSION"),
            std::env::current_exe().ok()
        ));
    }
    // (a hidden start at sign-in leaves an already running copy alone)
    if !demo && !sys::claim_main_instance(!hidden) {
        startup_log("another instance is already running; this launch exits");
        return; // already open; it was brought to the front
    }
    if !demo {
        // Data protection, before anything loads account data:
        // 1) apply a staged restore (backup import) if present,
        // 2) migrate legacy plaintext registry/chats/settings to DPAPI,
        // 3) decrypt session DBs for the protocol library.
        // Failures are logged and shown, never silently destructive.
        let root = store::data_dir();
        match vault::apply_pending_restore(&root) {
            Ok(true) => startup_log("restore backup diterapkan; data lama di pre-restore-backup-*"),
            Ok(false) => {}
            Err(e) => {
                startup_log(&format!("restore gagal: {e}"));
                if !hidden {
                    show_startup_error(&format!("Restore backup gagal: {e}"));
                }
            }
        }
        match vault::migrate_root(&root) {
            Ok(n) if n > 0 => startup_log(&format!("DPAPI: {n} file plaintext dimigrasi ke terenkripsi")),
            Ok(_) => {}
            Err(e) => {
                startup_log(&format!("DPAPI migrasi gagal: {e}"));
                if !hidden {
                    show_startup_error(&format!(
                        "Enkripsi data lokal (DPAPI) gagal: {e}\n\nData lama tidak diubah. App tetap dibuka."
                    ));
                }
            }
        }
        if let Err(e) = vault::unseal_sessions(&root) {
            startup_log(&format!("DPAPI unseal session gagal: {e}"));
            if !hidden {
                show_startup_error(&format!("Session tidak bisa didekripsi: {e}"));
            }
        }
        FileLog::install();
        // Cache cleanup is spawned by MultiApp once the registry is loaded,
        // so only registered account folders are pruned.
    }
    let (rgba, width, height) = icon::rgba(64);
    let viewport = egui::ViewportBuilder::default()
        .with_title(sys::TITLE)
        .with_app_id("whatsapp-rs")
        .with_inner_size([1200.0, 800.0])
        .with_min_inner_size([798.0, 480.0])
        .with_icon(egui::IconData { rgba, width, height });
    // started with Windows by "Background notifications": no window until you open it
    let run_result = backend::run(viewport, hidden, move |ctx| multi::MultiApp::new(ctx, demo));
    if !demo {
        // Clean shutdown: connections are already stopped by on_exit, so the
        // session DBs can be sealed with DPAPI again.
        match vault::seal_sessions(&store::data_dir()) {
            Ok(()) => startup_log("DPAPI: session DB terenkripsi saat app ditutup"),
            Err(e) => startup_log(&format!("DPAPI seal session gagal: {e}")),
        }
    }
    if let Err(e) = run_result {
        startup_log(&format!("backend error: {e}"));
        if !hidden {
            show_startup_error(&e);
        }
        eprintln!("{e}");
    }
}

/// This app's warnings and errors, in whatsapp.log next to the session (a fresh file each
/// run), so a failure that only shows as "didn't work" in the UI leaves a reason behind.
struct FileLog(std::sync::Mutex<std::fs::File>);

impl FileLog {
    fn install() {
        let Ok(f) = std::fs::File::create(store::data_dir().join("whatsapp.log")) else { return };
        if log::set_boxed_logger(Box::new(FileLog(std::sync::Mutex::new(f)))).is_ok() {
            log::set_max_level(log::LevelFilter::Warn);
        }
    }
}

impl log::Log for FileLog {
    fn enabled(&self, m: &log::Metadata) -> bool {
        m.level() <= log::Level::Warn
            && (m.target() == "whatsapp" || m.target().starts_with("whatsapp::"))
    }
    fn log(&self, r: &log::Record) {
        if self.enabled(r.metadata()) {
            use std::io::Write;
            let t = chrono::Local::now().format("%Y-%m-%d %H:%M:%S");
            if let Ok(mut f) = self.0.lock() {
                let _ = writeln!(f, "{t} {} {}", r.level(), r.args());
            }
        }
    }
    fn flush(&self) {}
}
