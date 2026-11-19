//! Core of locate64: Index format, Query parser and search engine.
//!
//! This crate is free of OS-specific dependencies so that it can also be
//! compiled to WASM (ADR-0001).

mod hit;
mod index;
mod query;
mod search;

pub use hit::Hit;
pub use index::{BuildError, Entry, EntryKind, Index, IndexBuilder, LoadError};
pub use query::{Expr, Modifier, ModifierName, ModifierValue, Query, QueryError, Term, TermKind};
