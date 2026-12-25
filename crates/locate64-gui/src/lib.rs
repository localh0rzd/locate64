//! Host glue for the locate64 GUI: runs the local searches the search-window
//! model asks for and formats what it shows. No window code lives here, so it
//! is testable headless.

pub mod app_icon;
pub mod appearance;
#[cfg(target_os = "linux")]
pub mod appimage_entry;
pub mod clock;
pub mod column_widths;
pub mod config_watch;
#[cfg(windows)]
pub mod console;
pub mod desktop;
#[cfg(unix)]
mod desktop_entry;
pub mod error_list_view;
pub mod exists;
#[cfg(unix)]
mod file_uri;
pub mod first_run;
pub mod format;
pub mod fsio;
pub mod history;
mod host;
pub mod icons;
pub mod inbox;
pub mod input;
pub mod keyboard;
pub mod latest;
pub mod link_handling;
pub mod live_config;
pub mod logging;
#[cfg(target_os = "linux")]
mod mime_db;
pub mod preview;
pub mod protocol;
pub mod render;
pub mod row_window;
pub mod rows;
pub mod saved_searches;
pub mod secrets;
#[cfg(windows)]
pub mod secrets_windows;
pub mod server;
pub mod settings;
pub mod settings_access_rows;
pub mod settings_add_server;
pub mod settings_admin_rows;
pub mod settings_certificates;
pub mod settings_credentials_rows;
pub mod settings_footer;
pub mod settings_marks;
pub mod settings_page;
pub mod settings_prefs_rows;
pub mod settings_prompt;
pub mod settings_remap_rows;
pub mod settings_rows;
pub mod settings_schedule;
pub mod settings_sync_rows;
pub mod settings_users_rows;
pub mod settings_web_links_rows;
pub mod settings_wizard_page;
#[cfg(unix)]
pub mod single_instance;
pub mod sso;
pub mod startup_config;
pub mod storage;
pub mod sync_host;
pub mod sync_http;
pub mod thumbnails;
pub mod tile_thumbs;
pub mod update_host;
pub mod view_settings;
pub mod views;
#[cfg(windows)]
mod win32;
pub mod window_fit;
pub mod window_placement;
pub mod window_size;
#[cfg(unix)]
mod xdg;

pub use host::LocalSearcher;
