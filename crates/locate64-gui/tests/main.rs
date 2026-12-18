//! All of this crate's integration tests, linked into one test binary so
//! a build links the dependency tree once instead of once per file.

mod app_icon;
mod appearance;
mod appimage_entry;
#[path = "../../locate64-core/tests/common/mod.rs"]
#[allow(unexpected_cfgs)]
mod common;
mod config_watch;
mod design_tokens;
mod desktop;
mod exists;
mod first_run;
mod format;
mod fsio;
mod history;
mod host;
mod icons;
mod inbox;
mod input;
mod link_handling;
mod live_config;
mod logging;
mod popups;
mod preview;
mod protocol_cli;
mod protocol_registration;
mod protocol_settings;
mod protocol_windows;
mod render;
mod row_window;
mod rows;
mod saved_searches;
mod server;
mod settings;
mod settings_access_rows;
mod settings_add_server;
mod settings_admin_rows;
mod settings_certificates;
mod settings_credentials_rows;
mod settings_page;
mod settings_prefs_rows;
mod settings_prompt;
mod settings_remap_rows;
mod settings_rows;
mod settings_sync_rows;
mod settings_tls;
mod settings_users_rows;
mod settings_web_links_rows;
mod settings_wizard_page;
mod single_instance;
mod sso;
mod sso_end_to_end;
mod startup_config;
mod storage;
mod support;
mod sync_http;
#[path = "../../locate64-server/src/test_log.rs"]
mod test_log;
mod tile_thumbs;
mod ui_glyphs;
mod update_host;
mod view_settings;
mod views;
mod window_placement;
mod window_size;
mod windows_subsystem;
