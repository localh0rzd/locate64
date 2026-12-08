//! All of this crate's integration tests, linked into one test binary so
//! a build links the dependency tree once instead of once per file.

#[path = "../../locate64-core/tests/common/mod.rs"]
#[allow(unexpected_cfgs)]
mod common;
mod support;

mod access_rules;
mod admin_credentials;
mod audit;
mod auth;
mod browse;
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
mod saved_searches;
mod streaming;
mod thumbnail;
mod updates;
mod walking_skeleton;
mod web_app;
mod web_links;
mod web_preview;
