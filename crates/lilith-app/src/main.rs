//! Lilith 2.0 (Rust): a native desktop companion. Transparent click-through window, Spine render on Direct3D 11,
//! smooth drag, gravity, her life behaviours, Claude Code reactions and Drive mode, local chat through Ollama.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

#![cfg_attr(not(windows), allow(dead_code))]

mod audio;
mod chat;
mod mcp;
mod motion;
mod pet;
mod rig;
mod talk;
#[cfg(windows)]
mod chatbox;
#[cfg(windows)]
mod desk;
#[cfg(windows)]
mod drive;
#[cfg(windows)]
mod gfx;
#[cfg(windows)]
mod menu;
#[cfg(windows)]
mod cardbox;
#[cfg(windows)]
mod setup;
#[cfg(windows)]
mod win;
#[cfg(windows)]
mod music;
#[cfg(windows)]
mod bar;
#[cfg(windows)]
mod level;
#[cfg(windows)]
mod panel;

fn main() {
    #[cfg(windows)]
    if let Err(e) = win::run() {
        win::fatal(&e);
        std::process::exit(1);
    }
    #[cfg(not(windows))]
    eprintln!("lilith-rs runs on Windows; the platform-independent parts are tested with `cargo test`.");
}

pub fn log_line(line: &str) {
    #[cfg(windows)]
    win::log_line(line);
    #[cfg(not(windows))]
    eprintln!("{line}");
}
