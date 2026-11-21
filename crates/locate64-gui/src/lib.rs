//! Host glue for the locate64 GUI: runs the local searches the search-window
//! model asks for and formats what it shows. No window code lives here, so it
//! is testable headless.

pub mod config_watch;
pub mod desktop;
pub mod exists;
pub mod format;
pub mod history;
mod host;
pub mod input;
pub mod render;
pub mod rows;
pub mod secrets;
pub mod server;
pub mod settings;
pub mod settings_rows;

pub use host::LocalSearcher;
