//! Core of locate64: Index format, Query parser and search engine.
//!
//! The Index reader, Query parser and search engine are free of OS-specific
//! code so that they also compile to WASM (ADR-0001). Everything that touches
//! the filesystem (Scanner, Update, mmap, platform directories) sits behind
//! the `native` feature, which is on by default.

#[cfg(feature = "native")]
mod chunk_dir;
mod chunk_http;
mod chunk_sync;
mod civil;
mod config;
#[cfg(feature = "content")]
pub mod content;
mod content_kind;
mod databases;
mod display;
mod error_list;
mod exclude;
mod export;
pub use exclude::{ExclusionMatcher, ExclusionProblem, compile_exclusions};
mod fingerprint;
pub mod first_run;
#[cfg(feature = "native")]
mod fsutil;
mod hit;
mod hit_json;
mod hit_link;
mod index;
mod link;
mod message;
mod query;
mod regex_literals;
mod remap;
mod rules;
#[cfg(feature = "native")]
mod scanner;
mod search;
pub mod search_window;
mod server_token;
pub mod settings_window;
mod text;
mod viewer;
mod web_link;
mod window_state;
mod zone;
pub use text::nfc;
mod transform;
#[cfg(feature = "native")]
mod update;
mod update_control;
mod update_progress;
#[cfg(feature = "native")]
mod update_runtime;

mod sync_coordinator;
#[cfg(feature = "native")]
mod synced_storage;
#[cfg(feature = "native")]
pub use chunk_dir::DirChunkStore;
pub use chunk_http::{
    Conditions, HttpExport, HttpGet, HttpReply, ListReply, chunk_path, export_path,
    read_chunk_reply, read_list_reply,
};
#[cfg(feature = "native")]
pub use chunk_sync::sync;
pub use chunk_sync::{
    Accepted, ChunkFetcher, ChunkListSource, DEFAULT_GC_GRACE, FetchError, Finished, REPAIR_ROUNDS,
    SyncError, SyncEvent, SyncOptions, SyncPlan, SyncReport, SyncState, collect_garbage,
};
pub use civil::{CivilTime, civil_from_unix};
pub use config::{
    Config, ConfigError, ConfigProblem, DatabaseDef, RemapProblem, RemapRuleText, RootDef,
    ServerDef, SyncedDatabaseDef, TokenStorage, TransformPreset, valid_database_name,
};
#[cfg(feature = "native")]
pub use config::{
    ConfigLoadError, default_config_path, default_sync_dir, default_thumbnail_cache_dir,
};
pub use databases::{CountResults, Databases, SearchResults, SearchWarning, StreamOutcome};
pub use display::{
    THUMBNAIL_BUCKETS, duration_ms_text, duration_text, hit_flags_text, hit_type_text, size_text,
    thumbnail_bucket_for,
};
pub use error_list::{
    ErrorList, ErrorListError, ErrorListEvent, ErrorListHeader, ErrorListModel, ErrorRow,
    ErrorRowKind, PathError, read_error_list, read_error_list_header,
    read_error_list_index_version,
};
pub use export::{
    AssembleError, ChunkHash, ChunkList, ChunkRef, ChunkStore, ChunkStoreError, Chunker,
    ContentDefinedChunker, EXPORT_FORMAT_VERSION, Export, ExportHeader, FoldedNames,
    MemoryChunkStore, SyncedIndex, SyncedSource, decompress_chunk,
};
pub use fingerprint::Fingerprint;
#[cfg(feature = "native")]
pub use fsutil::{
    Replaced, WriteMode, atomic_write, replace_user_file, replace_user_file_if_unchanged,
};
pub use hit::{Hit, RankClass};
pub use hit_json::{HitJson, WireHit};
pub use hit_link::{FollowedHitLink, HitLink, HitLinkAccess, HitLinkRoute};
pub use index::{
    BuildError, BuiltIndex, Entry, EntryFlags, EntryKind, FolderSizePass, FolderTotals, Index,
    IndexBuilder, LoadError, PublishedSegments, canonical_published_path, published_segments,
    published_subtree_holds, read_index_version, same_published_path,
};
#[cfg(feature = "native")]
pub use index::{OpenError, open_index};
pub use link::{
    FileClass, Link, LinkAction, LinkDecision, LinkError, classify_link_target, decide_link,
    percent_encode_component,
};
pub use message::{Message, MessageArg};
pub use query::{
    DateRange, Expr, Modifier, ModifierName, ModifierValue, PathFilter, Query, QueryError,
    QueryErrorKind, RegexPattern, ResolvedRange, SizeRange, Term, TermKind,
};
pub use remap::{RemapRule, RemappedPrefix, remap_path};
pub use rules::{FilterError, InvalidRulePath, RulePath, RuleSet};
#[cfg(feature = "native")]
pub use scanner::{ErrorReport, ScanError, ScanResult, root_precedence, roots_covering, scan};
pub use search::{Direction, Order, SearchContext, SearchOptions, SortKey, name_extension};
pub use search_window::server_source_id;
pub use server_token::{normal_url, normalise_server_url, token_file_path};
pub use sync_coordinator::{SyncCoordinator, SyncProgress};
#[cfg(feature = "native")]
pub use synced_storage::{
    IndexFileError, OpenedIndex, SavedState, ServerStorage, StateError, StateFile, StoredSync,
    StoredSyncError, SyncedStorage, sync_stored, unix_now,
};
#[cfg(feature = "native")]
pub use update::{
    LockRetry, UpdateError, UpdateOptions, UpdateReport, default_data_dir, error_list_path,
    index_file_suffixes, index_files, index_path, load_error_list, lock_path, update, update_with,
};
pub use update_control::{ProgressReport, UpdateAccess, UpdateControl, UpdateField, UpdateOutcome};
pub use update_progress::{
    ProgressSink, RootProgress, RootSink, UPDATE_CANCELLED_EXIT, UpdateClock, UpdatePhase,
    UpdateProgress, format_path_error_line, parse_path_error_line,
};
#[cfg(feature = "native")]
pub use update_runtime::{
    RunningUpdate, UpdateTrigger, default_runtime_dir, progress_path, request_stop,
    running_updates, stop_path, update_published, wait_until_idle,
};
pub use viewer::Viewer;
pub use web_link::{WebLinkError, WebLinkRule, matching_web_link_rule, web_folder_link, web_link};
pub use window_state::WindowState;
pub use zone::QueryZone;
