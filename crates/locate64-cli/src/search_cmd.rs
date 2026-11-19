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
        SearchWarning::NeverUpdated { database } => eprintln!(
            "warning: database `{database}` has no index yet; run `locate64 update {database}{hint_flags}`"
        ),
        SearchWarning::Unreadable { database, message } => {
            eprintln!("warning: database `{database}` is unreadable: {message}")
        }
        SearchWarning::SourceUnavailable { source, .. } => {
            eprintln!("warning: source `{source}` is not available in the local CLI")
        }
    }
}

/// Fails when none of the searched Databases has a usable Index: that is an
/// error (exit 2), not "no Hits". The searched Databases are those named by
/// `--db`, else all configured ones.
fn require_usable_index(
    env: &Env,
    args: &SearchArgs,
    warnings: &[SearchWarning],
) -> Result<(), Failure> {
    let unusable = |name: &str| {
        warnings.iter().any(|w| match w {
            SearchWarning::NeverUpdated { database }
            | SearchWarning::Unreadable { database, .. } => database == name,
            SearchWarning::SourceUnavailable { .. } => false,
        })
    };
    if env.config.databases().is_empty() {
        return Err(Failure("the config defines no databases".into()));
    }
    let usable = if args.db.is_empty() {
        env.config.databases().iter().any(|d| !unusable(d.name()))
    } else {
        args.db.iter().any(|d| !unusable(d))
    };
    if usable {
        Ok(())
    } else {
        Err(Failure("no searched database has a usable index".into()))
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
    let mut cut = e.position.min(text.len());
    while !text.is_char_boundary(cut) {
        cut -= 1;
    }
    let shown: String = text.chars().map(|c| shown_char_and_width(c).0).collect();
    let column: usize = text[..cut].chars().map(|c| shown_char_and_width(c).1).sum();
    Failure(format!(
        "{}\n  {shown}\n  {}^",
        e.message,
        " ".repeat(column)
    ))
}

fn sort_key(s: SortArg) -> SortKey {
    match s {
        SortArg::Name => SortKey::Name,
        SortArg::Path => SortKey::Path,
        SortArg::Size => SortKey::Size,
        SortArg::Modified => SortKey::Modified,
        SortArg::Created => SortKey::Created,
    }
}

pub fn run(env: &Env, args: &SearchArgs) -> Result<u8, Failure> {
    // Parse the user's own text first, so an error points into what they
    // typed and unbalanced parentheses cannot swallow the flag clauses.
    let user = args.query.as_deref().unwrap_or("");
    Query::parse(user).map_err(|e| query_error(&e, user))?;
    let composed = compose(args);
    let query = Query::parse(&composed).map_err(|e| query_error(&e, &composed))?;
    let databases = Databases::open(&env.data_dir, &env.config);
    let ctx = SearchContext::system_clock();

    if args.count {
        let r = databases
            .count(&query, &ctx)
            .map_err(|e| query_error(&e, &composed))?;
        r.warnings.iter().for_each(|w| warn(w, &env.hint_flags));
        require_usable_index(env, args, &r.warnings)?;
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
    require_usable_index(env, args, &r.warnings)?;
    emit(|o| write_hits(o, &r.hits, args.format()))?;
    Ok(u8::from(r.hits.is_empty()))
}
