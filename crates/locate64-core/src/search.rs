use crate::hit::Hit;
use crate::index::{EntryKind, Index};
use crate::query::{Expr, ModifierValue, Query, Term, TermKind};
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

/// One Entry under evaluation; lowercased text is computed at most once.
struct Candidate<'a> {
    index: &'a Index,
    i: usize,
    kind: EntryKind,
    name: Vec<char>,
    path: OnceCell<Vec<char>>,
}

impl Candidate<'_> {
    fn path(&self) -> &[char] {
        self.path.get_or_init(|| {
            self.index
                .published_path(self.i)
                .to_lowercase()
                .chars()
                .collect()
        })
    }
}

fn term_matches(t: &Term, c: &Candidate) -> bool {
    match t.kind() {
        TermKind::Substring => contains_chars(&c.name, t.lowered()),
        TermKind::Glob => glob_match(t.lowered(), &c.name, false),
        TermKind::Path if t.has_wildcards() => path_glob_match(t.lowered(), c.path()),
        TermKind::Path => contains_chars(c.path(), t.lowered()),
    }
}

fn expr_matches(e: &Expr, c: &Candidate) -> bool {
    match e {
        Expr::Term(t) => term_matches(t, c),
        Expr::Modifier(m) => match m.parsed() {
            ModifierValue::Type(k) => *k == c.kind,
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
        // TODO: lowercasing every name per search is temporary. It goes away
        // once Folded names and Unicode case folding are stored at Update
        // time (local-index-core tickets 03/07, ADR-0003).
        let candidate = Candidate {
            index,
            i,
            kind: index.kind(i),
            name: index.name(i).to_lowercase().chars().collect(),
            path: OnceCell::new(),
        };
        expr_matches(expr, &candidate)
    }
}
