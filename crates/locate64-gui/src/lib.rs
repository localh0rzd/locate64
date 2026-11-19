//! Host glue for the locate64 GUI: runs the local searches the search-window
//! model asks for and formats what it shows. No window code lives here, so it
//! is testable headless.

pub mod format;
mod host;
pub mod server;

pub use host::LocalSearcher;
