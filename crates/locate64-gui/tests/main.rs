//! All of this crate's integration tests, linked into one test binary so
//! a build links the dependency tree once instead of once per file.

mod appearance;
mod config_watch;
mod desktop;
mod exists;
mod format;
mod fsio;
mod history;
mod host;
mod icons;
mod input;
mod link_handling;
mod preview;
mod protocol_cli;
mod protocol_registration;
mod protocol_settings;
mod render;
mod rows;
mod saved_searches;
mod server;
mod settings;
mod settings_access_rows;
mod settings_admin_rows;
mod settings_credentials_rows;
mod settings_rows;
mod settings_users_rows;
mod single_instance;
mod sso;
mod sso_end_to_end;
mod startup_config;
mod storage;
mod support;
mod sync_http;
mod update_host;
mod view_settings;
mod views;
