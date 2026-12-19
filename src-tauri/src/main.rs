// No console window on Windows. The hook jobs (--pulse-status, --pulse-reply) still write to the pipes
// Claude Code gives them.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
// Parsers for the other operating system are still compiled (and tested) everywhere.
#![allow(dead_code)]

mod app;
mod claude_config;
mod hook_cli;
mod hub;
mod icon;
mod media;
mod net;
mod phone;
mod platform;
mod store;
mod system;
mod util;
mod watchers;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    // Claude Code runs this same executable for the status line and the reply hook: do that job and exit,
    // without starting the island.
    if let Some(code) = hook_cli::run(&args) {
        std::process::exit(code);
    }
    app::run();
}
