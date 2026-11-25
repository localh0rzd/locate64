//! All of this crate's integration tests, linked into one test binary so
//! a build links the dependency tree once instead of once per file.

mod cli;
mod remote;
mod schedule;
