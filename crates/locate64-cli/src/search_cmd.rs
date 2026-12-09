use crate::cli::{SearchArgs, SortArg};
use crate::output::write_hits;
use crate::query_text::compose;
use crate::{Env, Failure, emit};
use locate64_core::{
    Databases, Direction, Query, QueryError, SearchContext, SearchOptions, SearchWarning, SortKey,
};
use unicode_width::UnicodeWidthChar;

fn warn(w: &SearchWarning, hint_flags: &str) {
    match w {
        SearchWarning::NeverUpdated { database } => tracing::warn!(
            "warning: database `{database}` has no index yet; run `locate64 update {database}{hint_flags}`"
        ),
        SearchWarning::Unreadable { database, message } => {
            tracing::warn!("warning: database `{database}` is unreadable: {message}")
        }
        SearchWarning::SourceUnavailable { source, .. } => {
            tracing::warn!("warning: source `{source}` is not available in the local CLI")
        }
    }
}

/// The error when no searched Database can be searched.
pub(crate) const NO_USABLE_INDEX: &str = "no searched database has a usable index";

/// Fails when none of the searched Databases has a usable Index: that is an
/// error (exit 2), not "no Hits". The searched Databases are those named by
/// `--db`, else all configured ones.
fn require_usable_index(
    env: &Env,
    args: &SearchArgs,
    warnings: &[SearchWarning],
    synced: usize,
) -> Result<(), Failure> {
    let unusable = |name: &str| {
        warnings.iter().any(|w| match w {
            SearchWarning::NeverUpdated { database }
            | SearchWarning::Unreadable { database, .. } => database == name,
            SearchWarning::SourceUnavailable { .. } => false,
        })
    };
    if env.config.databases().is_empty() && synced == 0 {
        return Err(Failure("the config defines no databases".into()));
    }
    let usable = if args.db.is_empty() {
        synced > 0 || env.config.databases().iter().any(|d| !unusable(d.name()))
    } else {
        args.db.iter().any(|d| !unusable(d))
    };
    if usable {
        Ok(())
    } else {
        Err(Failure(NO_USABLE_INDEX.into()))
    }
}

/// How many terminal columns `c` takes; control characters show as a space.
fn shown_char_and_width(c: char) -> (char, usize) {
    if c.is_control() {
        (' ', 1)
    } else {
        (c, c.width().unwrap_or(0))
    }
}

/// The error message with the Query and a caret under the position.
fn query_error(e: &QueryError, text: &str) -> Failure {
    query_error_at(&e.message, e.position, text)
}

/// [`query_error`] from a message and byte position, such as a Server sends.
pub(crate) fn query_error_at(message: &str, position: usize, text: &str) -> Failure {
    let mut cut = position.min(text.len());
    while !text.is_char_boundary(cut) {
        cut -= 1;
    }
    let shown: String = text.chars().map(|c| shown_char_and_width(c).0).collect();
    let column: usize = text[..cut].chars().map(|c| shown_char_and_width(c).1).sum();
    Failure(format!("{message}\n  {shown}\n  {}^", " ".repeat(column)))
}

pub(crate) fn sort_key(s: SortArg) -> SortKey {
    match s {
        SortArg::Name => SortKey::Name,
        SortArg::Path => SortKey::Path,
        SortArg::Size => SortKey::Size,
        SortArg::Modified => SortKey::Modified,
        SortArg::Created => SortKey::Created,
    }
}

/// The Query text the flags compose, and its parse. The user's own text is
/// parsed first, so an error points into what they typed and unbalanced
/// parentheses cannot swallow the flag clauses.
pub fn composed_query(args: &SearchArgs) -> Result<(String, Query), Failure> {
    let user = args.query.as_deref().unwrap_or("");
    Query::parse(user).map_err(|e| query_error(&e, user))?;
    let composed = compose(args);
    let query = Query::parse(&composed).map_err(|e| query_error(&e, &composed))?;
    Ok((composed, query))
}

pub fn run(env: &Env, args: &SearchArgs) -> Result<u8, Failure> {
    let (composed, query) = composed_query(args)?;
    let (synced, synced_warnings) = crate::sync_cmd::load_synced_indexes(&env.config);
    synced_warnings.iter().for_each(|w| tracing::warn!("{w}"));
    let databases = synced.iter().fold(
        Databases::open(&env.data_dir, &env.config),
        Databases::with_synced_index,
    );
    let ctx = SearchContext::system_clock();

    if args.count {
        let r = databases
            .count(&query, &ctx)
            .map_err(|e| query_error(&e, &composed))?;
        r.warnings.iter().for_each(|w| warn(w, &env.hint_flags));
        require_usable_index(env, args, &r.warnings, synced.len())?;
        emit(|o| writeln!(o, "{}", r.count))?;
        return Ok(u8::from(r.count == 0));
    }

    let mut options = SearchOptions::new();
    if let Some(sort) = args.sort {
        let direction = if args.reverse {
            Direction::Descending
        } else {
            Direction::Ascending
        };
        options = options.sort_by(sort_key(sort), direction);
    }
    if let Some(n) = args.limit {
        options = options.limit(n);
    }
    let r = databases
        .search(&query, &ctx, &options)
        .map_err(|e| query_error(&e, &composed))?;
    r.warnings.iter().for_each(|w| warn(w, &env.hint_flags));
    require_usable_index(env, args, &r.warnings, synced.len())?;
    emit(|o| write_hits(o, &r.hits, args.format()))?;
    Ok(u8::from(r.hits.is_empty()))
}
