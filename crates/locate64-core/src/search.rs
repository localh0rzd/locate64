use crate::hit::Hit;
use crate::index::{EntryKind, Index};
use crate::query::{Expr, ModifierValue, Query, Term, TermKind};
use std::borrow::Cow;
use std::cell::OnceCell;

/// What a search needs from outside the Index. Keeping it explicit lets tests
/// (and callers that cache results) fix the clock.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SearchContext {
    /// The current time in seconds since the Unix epoch, the reference point
    /// of relative `modified:` / `created:` values.
    pub now: i64,
}

impl SearchContext {
    /// A context using the system clock (the time is read here, once).
    /// Not available without `native`: `SystemTime::now` panics on wasm32.
    #[cfg(feature = "native")]
    pub fn system_clock() -> SearchContext {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX));
        SearchContext { now }
    }
}

impl Index {
    /// Evaluates a Query against the system clock, returning Hits in path order.
    #[cfg(feature = "native")]
    pub fn search(&self, query: &Query) -> Vec<Hit> {
        self.search_with(query, &SearchContext::system_clock())
    }

    /// Evaluates a Query, returning Hits in path order.
    pub fn search_with(&self, query: &Query, ctx: &SearchContext) -> Vec<Hit> {
        (0..self.len())
            .filter(|&i| query.matches(self, i, ctx))
            .map(|i| Hit::new(self.entry(i), self.folder_totals(i)))
            .collect()
    }
}

/// Whole-string glob match: `*` is any run of characters, `?` exactly one.
/// With `stop_at_slash`, neither matches `/`.
fn glob_match(pattern: &[char], text: &[char], stop_at_slash: bool) -> bool {
    let ok = |c: char| !(stop_at_slash && c == '/');
    let (mut p, mut t) = (0, 0);
    let mut backtrack: Option<(usize, usize)> = None;
    while t < text.len() {
        match pattern.get(p) {
            Some('*') => {
                backtrack = Some((p, t));
                p += 1;
            }
            Some(&c) if (c == '?' && ok(text[t])) || c == text[t] => {
                p += 1;
                t += 1;
            }
            _ => match backtrack {
                Some((bp, bt)) if ok(text[bt]) => {
                    backtrack = Some((bp, bt + 1));
                    p = bp + 1;
                    t = bt + 1;
                }
                _ => return false,
            },
        }
    }
    pattern[p..].iter().all(|&c| c == '*')
}

/// A path glob: anchored when it starts with `/`, else matching a suffix of
/// the path that starts at a segment boundary.
fn path_glob_match(pattern: &[char], path: &[char]) -> bool {
    if pattern.first() == Some(&'/') {
        return glob_match(pattern, path, true);
    }
    (0..path.len())
        .filter(|&i| i == 0 || path[i - 1] == '/')
        .any(|i| glob_match(pattern, &path[i..], true))
}

fn contains_chars(haystack: &[char], needle: &[char]) -> bool {
    needle.is_empty() || haystack.windows(needle.len()).any(|w| w == needle)
}

/// A piece of Entry text (name or path) in both comparison forms, with the
/// char vectors the matchers use built at most once.
struct ComparableText<'a> {
    exact: Cow<'a, str>,
    case_folded: Cow<'a, str>,
    exact_chars: OnceCell<Vec<char>>,
    case_folded_chars: OnceCell<Vec<char>>,
}

impl<'a> ComparableText<'a> {
    fn new(exact: Cow<'a, str>, case_folded: Cow<'a, str>) -> Self {
        ComparableText {
            exact,
            case_folded,
            exact_chars: OnceCell::new(),
            case_folded_chars: OnceCell::new(),
        }
    }

    fn chars(&self, sensitive: bool) -> &[char] {
        if sensitive {
            self.exact_chars
                .get_or_init(|| self.exact.chars().collect())
        } else {
            self.case_folded_chars
                .get_or_init(|| self.case_folded.chars().collect())
        }
    }
}

/// One Entry under evaluation. Names and paths are NFC (the Index stores them
/// so) and the Index holds their case-folded forms, derived at load.
struct Candidate<'a> {
    index: &'a Index,
    ctx: &'a SearchContext,
    i: usize,
    kind: EntryKind,
    /// A bare `case:` applies to the whole Query.
    case_all: bool,
    name: ComparableText<'a>,
    path: OnceCell<ComparableText<'a>>,
}

impl<'a> Candidate<'a> {
    fn path(&self) -> &ComparableText<'a> {
        self.path.get_or_init(|| {
            ComparableText::new(
                Cow::Owned(self.index.published_path(self.i)),
                Cow::Owned(self.index.case_folded_path(self.i)),
            )
        })
    }
}

fn term_matches(t: &Term, c: &Candidate) -> bool {
    let sensitive = t.is_case_sensitive() || c.case_all;
    let pattern = if sensitive {
        t.exact()
    } else {
        t.case_folded()
    };
    match t.kind() {
        TermKind::Substring => contains_chars(c.name.chars(sensitive), pattern),
        TermKind::Glob => glob_match(pattern, c.name.chars(sensitive), false),
        TermKind::Path if t.has_wildcards() => path_glob_match(pattern, c.path().chars(sensitive)),
        TermKind::Path => contains_chars(c.path().chars(sensitive), pattern),
    }
}

/// The extension of a name: the text after its last `.`, unless that dot
/// starts the name (a dotfile has no extension) or ends it.
fn name_extension(name: &str) -> Option<&str> {
    let dot = name.rfind('.').filter(|&d| d > 0)?;
    Some(&name[dot + 1..]).filter(|e| !e.is_empty())
}

/// Whether an AND's operands include a positive `type:dir`.
fn scopes_to_dirs(e: &Expr) -> bool {
    matches!(e, Expr::And { operands, .. } if operands.iter().any(is_type_dir))
}

/// Whether `e` is a positive `type:dir`, or a group holding one in an AND.
fn is_type_dir(e: &Expr) -> bool {
    match e {
        Expr::Modifier(m) => matches!(m.parsed(), ModifierValue::Type(EntryKind::Dir)),
        Expr::Group { inner, .. } => is_type_dir(inner) || scopes_to_dirs(inner),
        _ => false,
    }
}

/// `dir_scope`: a `size:` here matches directories by Folder size. It is set
/// by a positive `type:dir` among the operands of an enclosing AND (and
/// inherited by everything nested in that AND, including under `-` and `OR`);
/// `OR` alternatives and negated `type:dir` never set it for their siblings.
fn expr_matches(e: &Expr, c: &Candidate, dir_scope: bool) -> bool {
    match e {
        Expr::Term(t) => term_matches(t, c),
        Expr::Modifier(m) => match m.parsed() {
            ModifierValue::Type(k) => *k == c.kind,
            ModifierValue::Path(p) => {
                let path = c.path();
                if c.case_all {
                    p.matches(&path.exact, true)
                } else {
                    p.matches(&path.case_folded, false)
                }
            }
            ModifierValue::Ext(exts) => {
                name_extension(&c.name.case_folded).is_some_and(|ext| exts.iter().any(|e| e == ext))
            }
            ModifierValue::Modified(range) => range.contains(c.index.mtime(c.i), c.ctx.now),
            ModifierValue::Created(range) => c
                .index
                .btime(c.i)
                .is_some_and(|t| range.contains(t, c.ctx.now)),
            ModifierValue::Size(range) => match c.kind {
                EntryKind::File => range.contains(c.index.size(c.i)),
                EntryKind::Dir if dir_scope => c
                    .index
                    .folder_totals(c.i)
                    .is_some_and(|t| range.contains(t.size)),
                _ => false,
            },
            ModifierValue::Case(Some(t)) => term_matches(t, c),
            ModifierValue::Case(None) => true,
            ModifierValue::Regex(r) => {
                let text = if r.matches_path() {
                    &c.path().exact
                } else {
                    &c.name.exact
                };
                r.is_match(text, c.case_all)
            }
        },
        Expr::Not { operand, .. } => !expr_matches(operand, c, dir_scope),
        Expr::And { operands, .. } => {
            let scope = dir_scope || scopes_to_dirs(e);
            operands.iter().all(|e| expr_matches(e, c, scope))
        }
        Expr::Or { alternatives, .. } => alternatives.iter().any(|e| expr_matches(e, c, dir_scope)),
        Expr::Group { inner, .. } => expr_matches(inner, c, dir_scope),
    }
}

impl Query {
    pub(crate) fn matches(&self, index: &Index, i: usize, ctx: &SearchContext) -> bool {
        let Some(expr) = self.expr() else {
            return true;
        };
        let candidate = Candidate {
            index,
            ctx,
            i,
            kind: index.kind(i),
            case_all: self.is_case_sensitive(),
            name: ComparableText::new(
                Cow::Borrowed(index.name(i)),
                Cow::Borrowed(index.case_folded_name(i)),
            ),
            path: OnceCell::new(),
        };
        expr_matches(expr, &candidate, false)
    }
}
