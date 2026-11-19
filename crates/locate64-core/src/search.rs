use crate::hit::Hit;
use crate::index::{EntryKind, Index};
use crate::query::{Expr, ModifierValue, Query, Term, TermKind};
use std::borrow::Cow;
use std::cell::OnceCell;

impl Index {
    /// Evaluates a Query, returning Hits in path order.
    pub fn search(&self, query: &Query) -> Vec<Hit> {
        (0..self.len())
            .filter(|&i| query.matches(self, i))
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

fn expr_matches(e: &Expr, c: &Candidate) -> bool {
    match e {
        Expr::Term(t) => term_matches(t, c),
        Expr::Modifier(m) => match m.parsed() {
            ModifierValue::Type(k) => *k == c.kind,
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
        Expr::Not { operand, .. } => !expr_matches(operand, c),
        Expr::And { operands, .. } => operands.iter().all(|e| expr_matches(e, c)),
        Expr::Or { alternatives, .. } => alternatives.iter().any(|e| expr_matches(e, c)),
        Expr::Group { inner, .. } => expr_matches(inner, c),
    }
}

impl Query {
    pub(crate) fn matches(&self, index: &Index, i: usize) -> bool {
        let Some(expr) = self.expr() else {
            return true;
        };
        let candidate = Candidate {
            index,
            i,
            kind: index.kind(i),
            case_all: self.is_case_sensitive(),
            name: ComparableText::new(
                Cow::Borrowed(index.name(i)),
                Cow::Borrowed(index.case_folded_name(i)),
            ),
            path: OnceCell::new(),
        };
        expr_matches(expr, &candidate)
    }
}
