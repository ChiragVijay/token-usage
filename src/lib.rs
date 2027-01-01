/// Whether this is a build to try out, from `cargo run` or without optimizations.
/// It leaves the installed app alone: it does not install or update itself, does
/// not touch opening at startup, and runs beside the installed one with its own
/// settings.
pub fn development() -> bool {
    // Cargo sets this for the program it runs, also with `--release`. Programs
    // started from there inherit it, so it has to name this project's folder.
    cfg!(debug_assertions)
        || std::env::var_os("CARGO_MANIFEST_DIR")
            .is_some_and(|folder| folder == env!("CARGO_MANIFEST_DIR"))
}

pub mod alerts;
pub mod analytics;
pub mod config;
pub mod connections;
mod input;
#[cfg(any(windows, test))]
pub mod install;
pub mod licenses;
pub mod model;
pub mod pricing;
pub mod providers;
pub mod runway;
pub mod startup;
mod storage;
pub mod store;
pub mod update;
