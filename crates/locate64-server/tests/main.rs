//! All of this crate's integration tests, linked into one test binary so
//! a build links the dependency tree once instead of once per file.

// `crate::task` is the one place that spawns tasks (see `clippy.toml`); tests may spawn their own.
#![allow(clippy::disallowed_methods)]

#[path = "../../locate64-core/tests/common/mod.rs"]
#[allow(unexpected_cfgs)]
mod common;
mod support;
#[path = "../src/test_log.rs"]
mod test_log;

mod access_rules;
mod admin_credentials;
mod audit;
mod auth;
mod browse;
mod cloudflare_access;
mod cloudflared;
mod content;
mod databases;
mod deployment;
mod events;
mod exports;
mod first_run;
mod guest_access;
mod header_auth;
mod oidc;
mod paged_search;
mod preview;
mod public_url;
mod saved_searches;
mod startup_summary;
mod streaming;
mod thumbnail;
mod tunnel;
mod tunnel_status;
mod updates;
mod walking_skeleton;
mod web_app;
mod web_links;
mod web_preview;
