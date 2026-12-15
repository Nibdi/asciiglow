// Windows: a GUI program (no console window when the screensaver starts).
#![cfg_attr(windows, windows_subsystem = "windows")]

mod anim;
mod app;
mod cache;
mod cachedir;
mod colour;
mod config;
#[cfg(target_os = "linux")]
mod daemon;
mod debounce;
mod dismiss;
mod example;
mod files;
mod grid;
mod icon;
mod logfile;
mod media;
mod monitor;
#[cfg(target_os = "linux")]
mod notify;
mod platform;
mod render;
#[cfg(target_os = "linux")]
mod saver;
#[cfg(target_os = "linux")]
mod screen_off;
mod scene;
#[cfg_attr(not(windows), allow(dead_code))]
mod scr;
mod settings;
mod show;
mod update;
mod video;
#[cfg(target_os = "linux")]
mod wl;
#[cfg_attr(not(windows), allow(dead_code))]
mod win;

fn main() {
    logfile::mark_start();
    #[cfg(windows)]
    log_to_file();
    #[cfg(target_os = "linux")]
    if linux_flags() {
        return;
    }
    #[cfg(windows)]
    {
        let args: Vec<String> = std::env::args().skip(1).collect();
        // The new copy of an update (run from the update folder), before anything else.
        if let Some((pid, dir)) = update::finish::parse_finish_args(&args) {
            std::process::exit(update::windows::finish_update(pid, dir));
        }
        // Called by asciiglow-setup.exe and its uninstaller.
        if let Some(pick) = win::setup::parse_pick_args(&args) {
            std::process::exit(win::setup::pick_folder(&pick));
        }
        if let Some(job) = win::setup::parse_args(&args) {
            std::process::exit(win::setup::run_job(job));
        }
        // An installed copy first puts right a swap that was interrupted.
        update::windows::startup_recovery();
        match scr::parse_scr_args(&args) {
            Some(scr::ScrMode::Run) => std::process::exit(windows_saver()),
            Some(scr::ScrMode::Configure) => {
                settings::run(config::default_config_path());
                return;
            }
            // The small preview in Windows' dialog is not drawn (yet).
            Some(scr::ScrMode::Preview) => return,
            None if args.iter().any(|a| a == "--saver") => std::process::exit(windows_saver()),
            None => {}
        }
    }
    if std::env::args().any(|a| a == "--settings") {
        // A finished update leaves its download in the temp folder.
        #[cfg(target_os = "linux")]
        update::linux::clean_work_dirs();
        settings::run(config::default_config_path());
        return;
    }
    let cfg = config::load_or_create(&config::default_config_path());
    app::run(cfg);
}

/// Linux-only modes. True when one ran (and main should return).
#[cfg(target_os = "linux")]
fn linux_flags() -> bool {
    if std::env::args().any(|a| a == "--check") {
        match wl::desktop_mode() {
            Ok(wl::Mode::LayerShell) => {
                println!("Supported (layer shell).");
                if screen_off::backend() == screen_off::Backend::Omarchy {
                    let cfg = config::load_or_create(&config::default_config_path());
                    println!("{}", screen_off::omarchy_check_note(cfg.screen_off_ms()));
                }
            }
            Ok(wl::Mode::Gnome) => {
                println!("Supported (GNOME mode).");
                let cfg = config::load_or_create(&config::default_config_path());
                if let Some(w) = screen_off::gnome_suspend_warning(cfg.screen_off_ms()) {
                    println!("{w}");
                }
            }
            Err(reason) => {
                eprintln!("{}", wl::unsupported_message(&reason));
                std::process::exit(1);
            }
        }
        return true;
    }
    if std::env::args().any(|a| a == "--install-screen-off") {
        let cfg = config::load_or_create(&config::default_config_path());
        let installed = screen_off::install(cfg.screen_off_ms());
        if installed.is_ok()
            && let Err(e) = screen_off::write_marker(&screen_off::setup_marker())
        {
            eprintln!("note: could not record the screen-off setup: {e}");
        }
        match installed {
            Ok((b, o @ screen_off::Outcome::Changed { .. })) => {
                println!(
                    "{} This keeps it from cutting the screensaver short. uninstall.sh puts it back.",
                    screen_off::describe_for(b, &o)
                );
                if b == screen_off::Backend::Omarchy {
                    println!(
                        "ASCII Glow also turned off Omarchy's own screensaver, so it does not cover this one. \
                         uninstall.sh turns it back on."
                    );
                }
                if b == screen_off::Backend::Gnome {
                    println!(
                        "GNOME locks the screen when it blanks, so its automatic lock now also waits until then. \
                         Keep \"Lock when the screensaver closes\" on in the settings."
                    );
                }
            }
            Ok((b, o @ screen_off::Outcome::ScreensaverOff { .. })) => {
                println!("{} uninstall.sh turns it back on.", screen_off::describe_for(b, &o))
            }
            Ok((b, o)) => println!("{}", screen_off::describe_for(b, &o)),
            Err(e) => {
                eprintln!("could not change screen-off: {e}");
                std::process::exit(1);
            }
        }
        return true;
    }
    if std::env::args().any(|a| a == "--restore-screen-off") {
        match screen_off::uninstall() {
            Ok((b, o)) => println!("{}", screen_off::describe_for(b, &o).replace("changed from", "set back from")),
            Err(e) => {
                eprintln!("could not restore screen-off: {e}");
                std::process::exit(1);
            }
        }
        return true;
    }
    if std::env::args().any(|a| a == "--daemon") {
        // The daemon has no terminal of its own; the saver it starts inherits the log.
        log_to_file();
        std::process::exit(daemon::run());
    }
    if std::env::args().any(|a| a == "--saver") {
        // The daemon starts the saver via /proc/self/exe, which names the
        // process "exe"; name it back so process lists show asciiglow.
        #[cfg(target_os = "linux")]
        let _ = std::fs::write("/proc/self/comm", "asciiglow");
        let cfg = config::load_or_create(&config::default_config_path());
        let from_daemon = std::env::args().any(|a| a == "--from-daemon");
        std::process::exit(saver::run(cfg, from_daemon));
    }
    false
}

/// Send stderr and stdout to the one capped log, `config::log_file()`, and
/// write a start line. Windows has no console; on Linux this is the daemon,
/// whose saver children inherit it.
fn log_to_file() {
    let _ = std::fs::create_dir_all(config::cache_dir());
    if let Ok(mut f) = logfile::open_log(&config::log_file(), 1024 * 1024) {
        use std::io::Write;
        let args: Vec<String> = std::env::args().skip(1).collect();
        let _ = writeln!(f, "--- {} start: {} (pid {})", logfile::local_stamp(), args.join(" "), std::process::id());
        redirect_std(f);
    }
}

#[cfg(windows)]
fn redirect_std(f: std::fs::File) {
    use std::os::windows::io::IntoRawHandle;
    use windows_sys::Win32::System::Console::{SetStdHandle, STD_ERROR_HANDLE, STD_OUTPUT_HANDLE};
    let h = f.into_raw_handle();
    // SAFETY: h is a valid file handle that stays open for the process.
    unsafe {
        SetStdHandle(STD_ERROR_HANDLE, h);
        SetStdHandle(STD_OUTPUT_HANDLE, h);
    }
}

#[cfg(target_os = "linux")]
fn redirect_std(f: std::fs::File) {
    use std::os::fd::AsRawFd;
    unsafe extern "C" {
        fn dup2(old: i32, new: i32) -> i32;
    }
    // SAFETY: f is an open file (append mode); dup2 copies it onto stdout and
    // stderr, which share its offset and append flag, then f can close.
    unsafe {
        dup2(f.as_raw_fd(), 1);
        dup2(f.as_raw_fd(), 2);
    }
}

/// Windows: run the screensaver.
#[cfg(windows)]
fn windows_saver() -> i32 {
    let cfg = config::load_or_create(&config::default_config_path());
    let code = win::saver::run(cfg);
    eprintln!("saver: exiting with {code}");
    code
}
