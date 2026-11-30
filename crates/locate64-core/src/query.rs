use crate::index::EntryKind;
use crate::text::{case_fold, nfc};
use crate::zone::QueryZone;
use regex::{Regex, RegexBuilder};
use std::ops::Range;

/// A parsed Query: an optional expression tree with byte ranges into the
/// source text for every node (the search window's chip sync depends on them).
///
/// An empty Query has no expression and matches every Entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Query {
    expr: Option<Expr>,
    /// A bare `case:` appeared: every term is compared case-sensitively.
    case_sensitive: bool,
    /// `fold:off` appeared: terms do not match Folded names.
    fold_off: bool,
}

/// A node of the Query AST. Every node knows its byte range in the source.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Expr {
    Term(Term),
    Modifier(Modifier),
    /// `-x`: the range covers the `-` and its operand.
    Not {
        operand: Box<Expr>,
        range: Range<usize>,
    },
    /// Juxtaposed operands, all of which must match. Always two or more.
    And {
        operands: Vec<Expr>,
        range: Range<usize>,
    },
    /// `a OR b`. Always two or more alternatives.
    Or {
        alternatives: Vec<Expr>,
        range: Range<usize>,
    },
    /// `( ... )`: the range covers both parentheses.
    Group {
        inner: Box<Expr>,
        range: Range<usize>,
    },
}

impl Expr {
    /// Calls `f` for every modifier in the tree, in source order.
    pub(crate) fn for_each_modifier(&self, f: &mut impl FnMut(&Modifier)) {
        match self {
            Expr::Term(_) => {}
            Expr::Modifier(m) => f(m),
            Expr::Not { operand: e, .. } | Expr::Group { inner: e, .. } => e.for_each_modifier(f),
            Expr::And { operands: es, .. }
            | Expr::Or {
                alternatives: es, ..
            } => es.iter().for_each(|e| e.for_each_modifier(f)),
        }
    }

    /// The byte range of this node in the Query text.
    pub fn range(&self) -> Range<usize> {
        match self {
            Expr::Term(t) => t.range(),
            Expr::Modifier(m) => m.range(),
            Expr::Not { range, .. }
            | Expr::And { range, .. }
            | Expr::Or { range, .. }
            | Expr::Group { range, .. } => range.clone(),
        }
    }
}

/// How a [`Term`] is matched.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TermKind {
    /// Case-insensitive substring of the name.
    Substring,
    /// Whole-name glob (`*` and `?`).
    Glob,
    /// Contains a path separator: matched against the full Published path.
    /// Without `*`/`?` (or when quoted) it is a case-insensitive substring of
    /// the path. As a glob, `*` and `?` never match `/`; a glob starting with
    /// `/` is anchored to the whole Published path, and any other path glob
    /// must match a suffix of the path that starts at a segment boundary
    /// (`photos/2024/*.jpg` finds `/data/photos/2024/a.jpg`, while
    /// `/data/*.jpg` does not match `/data/x/a.jpg`).
    Path,
}

/// A name or path term.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Term {
    text: String,
    quoted: bool,
    range: Range<usize>,
    /// NFC text, original casing.
    exact: Vec<char>,
    /// NFC text after Unicode case folding.
    case_folded: Vec<char>,
    /// Decided once at parse time; the search reads it for every Entry.
    kind: TermKind,
    wildcards: bool,
    case_sensitive: bool,
}

impl Term {
    /// The term text (without quotes when quoted).
    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn is_quoted(&self) -> bool {
        self.quoted
    }

    /// The byte range including quotes.
    pub fn range(&self) -> Range<usize> {
        self.range.clone()
    }

    pub fn kind(&self) -> TermKind {
        self.kind
    }

    /// Whether this term was marked `case:` (a bare `case:` elsewhere in the
    /// Query makes every term case-sensitive; see [`Query::is_case_sensitive`]).
    pub fn is_case_sensitive(&self) -> bool {
        self.case_sensitive
    }

    pub(crate) fn exact(&self) -> &[char] {
        &self.exact
    }

    pub(crate) fn case_folded(&self) -> &[char] {
        &self.case_folded
    }

    pub(crate) fn has_wildcards(&self) -> bool {
        self.wildcards
    }
}

/// The modifier names the grammar knows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModifierName {
    Path,
    Ext,
    Type,
    Size,
    Modified,
    Created,
    Regex,
    Case,
    Fold,
    Db,
    Source,
}

impl ModifierName {
    const ALL: [(ModifierName, &'static str); 11] = [
        (ModifierName::Path, "path"),
        (ModifierName::Ext, "ext"),
        (ModifierName::Type, "type"),
        (ModifierName::Size, "size"),
        (ModifierName::Modified, "modified"),
        (ModifierName::Created, "created"),
        (ModifierName::Regex, "regex"),
        (ModifierName::Case, "case"),
        (ModifierName::Fold, "fold"),
        (ModifierName::Db, "db"),
        (ModifierName::Source, "source"),
    ];

    /// Every modifier name, in grammar order.
    pub fn all() -> impl Iterator<Item = ModifierName> {
        Self::ALL.iter().map(|&(m, _)| m)
    }

    fn from_word(word: &str) -> Option<ModifierName> {
        Self::ALL
            .iter()
            .find(|(_, n)| n.eq_ignore_ascii_case(word))
            .map(|&(m, _)| m)
    }

    /// The canonical lowercase name.
    pub fn as_str(self) -> &'static str {
        Self::ALL.iter().find(|(m, _)| *m == self).unwrap().1
    }
}

/// A modifier's value, parsed and validated.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ModifierValue {
    Path(PathFilter),
    /// Case-folded extensions, without the dot.
    Ext(Vec<String>),
    Type(EntryKind),
    Size(SizeRange),
    Modified(DateRange),
    Created(DateRange),
    /// `case:term` carries the case-sensitive term; a bare `case:` carries
    /// `None` and makes the whole Query case-sensitive.
    Case(Option<Term>),
    Regex(RegexPattern),
    /// `fold:off`: makes the whole Query ignore Folded names.
    FoldOff,
    /// `db:name`: only Hits from that Database. The parser cannot know which
    /// names exist; [`crate::Databases::check`] does.
    Db(String),
    /// `source:name`: only Hits from that Source. `local` (any casing) is the
    /// only Source there is today and has no effect.
    Source(String),
}

/// A comparison operator in front of a modifier value.
#[derive(Clone, Copy)]
enum Cmp {
    Lt,
    Le,
    Gt,
    Ge,
    Eq,
}

impl Cmp {
    /// Splits a leading operator off `text`; no operator means `Eq`.
    fn split(text: &str) -> (Cmp, &str) {
        const OPS: [(&str, Cmp); 4] = [
            ("<=", Cmp::Le),
            (">=", Cmp::Ge),
            ("<", Cmp::Lt),
            (">", Cmp::Gt),
        ];
        OPS.iter()
            .find_map(|&(op, cmp)| text.strip_prefix(op).map(|rest| (cmp, rest)))
            .unwrap_or((Cmp::Eq, text))
    }
}

/// A `size:` value as an inclusive byte range. Units are binary multiples
/// (`K` = 1024) and only `K`, `M`, `G`, `T` (case-insensitive) exist; a bare
/// number is bytes. Accepted forms: `N`, `>N`, `<N`, `>=N`, `<=N` and `A..B`
/// (inclusive both ends).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SizeRange {
    min: u64,
    max: u64,
}

fn size_err<T>(what: &str, position: usize) -> Result<T, QueryError> {
    err_kind(
        QueryErrorKind::InvalidSize,
        format!("invalid size: {what} (expected e.g. `>1G`, `<10K`, `1M..10M`)"),
        position,
    )
}

impl SizeRange {
    /// Whether `bytes` lies in the range. Used for file size, and for Folder
    /// size when the `size:` is scoped to directories.
    pub fn contains(&self, bytes: u64) -> bool {
        self.min <= bytes && bytes <= self.max
    }

    /// `base` is the byte offset of `text` in the Query, for error positions.
    fn parse(text: &str, base: usize) -> Result<SizeRange, QueryError> {
        if let Some((lo, hi)) = text.split_once("..") {
            let min = Self::bytes(lo, base)?;
            let max = Self::bytes(hi, base + lo.len() + 2)?;
            if min > max {
                return size_err("range start is larger than its end", base);
            }
            return Ok(SizeRange { min, max });
        }
        let (cmp, rest) = Cmp::split(text);
        let n = Self::bytes(rest, base + text.len() - rest.len())?;
        // An unreachable bound (`<0`, `>` the largest u64) is an empty range.
        let empty = SizeRange { min: 1, max: 0 };
        Ok(match cmp {
            Cmp::Lt => n
                .checked_sub(1)
                .map_or(empty, |max| SizeRange { min: 0, max }),
            Cmp::Le => SizeRange { min: 0, max: n },
            Cmp::Gt => n
                .checked_add(1)
                .map_or(empty, |min| SizeRange { min, max: u64::MAX }),
            Cmp::Ge => SizeRange {
                min: n,
                max: u64::MAX,
            },
            Cmp::Eq => SizeRange { min: n, max: n },
        })
    }

    /// One bound such as `10G`, found at byte offset `at` in the Query.
    fn bytes(text: &str, at: usize) -> Result<u64, QueryError> {
        let digits_end = text
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(text.len());
        let (digits, unit) = text.split_at(digits_end);
        if digits.is_empty() {
            return size_err(&format!("`{text}` has no number"), at);
        }
        let multiplier: u64 = match unit.to_ascii_lowercase().as_str() {
            "" => 1,
            "k" => 1 << 10,
            "m" => 1 << 20,
            "g" => 1 << 30,
            "t" => 1 << 40,
            _ => {
                return size_err(&format!("unknown unit in `{text}` (use K, M, G or T)"), at);
            }
        };
        digits
            .parse::<u64>()
            .ok()
            .and_then(|n| n.checked_mul(multiplier))
            .map_or_else(|| size_err(&format!("`{text}` is too large"), at), Ok)
    }
}

/// A `path:` value. One that starts with `/` (or a drive such as `C:/`)
/// selects a subtree: the directory itself and everything beneath it
/// (a trailing `/` is ignored). Anything else is a substring of the Published
/// path. Both compare case-insensitively, or exactly under a bare `case:`;
/// there are no wildcards.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PathFilter {
    subtree: bool,
    /// NFC text, original casing (subtree form: without trailing `/`).
    exact: String,
    /// NFC text after case folding (same trailing-`/` treatment).
    case_folded: String,
}

impl PathFilter {
    fn parse(value: &str) -> PathFilter {
        let b = value.as_bytes();
        let subtree = value.starts_with('/')
            || (b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'/');
        let text = if subtree {
            value.trim_end_matches('/')
        } else {
            value
        };
        PathFilter {
            subtree,
            exact: nfc(text),
            case_folded: case_fold(text),
        }
    }

    /// Whether this selects a subtree rather than a substring.
    pub fn is_subtree(&self) -> bool {
        self.subtree
    }

    /// `path` is the Published path, in the form chosen by `case_sensitive`.
    pub(crate) fn matches(&self, path: &str, case_sensitive: bool) -> bool {
        let needle = if case_sensitive {
            &self.exact
        } else {
            &self.case_folded
        };
        if !self.subtree {
            return path.contains(needle.as_str());
        }
        path.strip_prefix(needle.as_str())
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    }
}

/// One end of a [`DateRange`], inclusive, in seconds since the Unix epoch
/// once resolved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Edge {
    /// `shift` seconds after the first instant of a calendar day, which
    /// depends on the Query time zone and so stays a date until a search
    /// resolves it. `days` counts from 1970-01-01.
    DayStart { days: i64, shift: i64 },
    /// `now + offset`.
    Rel(i64),
}

impl Edge {
    fn resolve(self, now: i64, zone: &QueryZone) -> i64 {
        match self {
            Edge::DayStart { days, shift } => zone
                .start_of_day(days)
                // beyond the zone database's years: UTC days
                .unwrap_or_else(|| days.saturating_mul(86_400))
                .saturating_add(shift),
            Edge::Rel(offset) => now.saturating_add(offset),
        }
    }

    fn shift(self, by: i64) -> Edge {
        match self {
            Edge::DayStart { days, shift } => Edge::DayStart {
                days,
                shift: shift.saturating_add(by),
            },
            Edge::Rel(o) => Edge::Rel(o.saturating_add(by)),
        }
    }

    /// The edge's place in a zone-free ordering, for rejecting a range that
    /// ends before it starts.
    fn order_key(self) -> i64 {
        match self {
            Edge::DayStart { days, shift } => days.saturating_mul(86_400).saturating_add(shift),
            Edge::Rel(o) => o,
        }
    }
}

/// A `modified:` / `created:` value: an inclusive time range whose ends may
/// depend on "now" (relative values), with one-second resolution.
///
/// Calendar dates stay dates in the parsed range: they become instants only
/// when a search names the Query time zone (see [`QueryZone`], ADR 0013), so
/// one parsed Query serves searchers in different zones.
///
/// Forms: a date (`2024`, `2024-03`, `2024-03-15`, meaning that whole year,
/// month or day in the Query time zone), a relative age (`N` + `h`, `d` or `w`), each with an
/// optional `>`, `>=`, `<`, `<=`, or `A..B` with both ends required.
///
/// - A date with `>` / `<` compares whole periods: `>2024-03` is after the
///   end of March, `<2024-03` before its start, `>=` / `<=` include it.
/// - A relative value is an age: bare `7d` and `<=7d` mean "at most 7 days
///   old" (including future times), `<7d` younger than, `>7d` older than,
///   `>=7d` at least that old.
/// - In a range both ends are inclusive and whole periods: `2024-03..2024-06`
///   runs from the start of March to the end of June. Ends are written
///   oldest first (`14d..7d`) and may mix dates and relative values.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DateRange {
    lo: Option<Edge>,
    hi: Option<Edge>,
}

/// A [`DateRange`] resolved for one "now" and one Query time zone: each test
/// is an integer comparison.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResolvedRange {
    lo: Option<i64>,
    hi: Option<i64>,
}

impl ResolvedRange {
    /// Whether `time` lies in the range.
    pub fn contains(&self, time: i64) -> bool {
        self.lo.is_none_or(|lo| lo <= time) && self.hi.is_none_or(|hi| time <= hi)
    }
}

fn date_err<T>(what: &str, position: usize) -> Result<T, QueryError> {
    err_kind(
        QueryErrorKind::InvalidDate,
        format!(
            "invalid date: {what} (expected e.g. `2024`, `2024-03-15`, `>2024-03`, `7d`, `<2w`, `2024-03..2024-06`)"
        ),
        position,
    )
}

/// Days since 1970-01-01 of a proleptic Gregorian date.
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn days_in_month(y: i64, m: i64) -> i64 {
    match m {
        2 if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// A single value: its first and last instant.
struct Point {
    first: Edge,
    last: Edge,
}

impl Point {
    fn parse(text: &str, at: usize) -> Result<Point, QueryError> {
        let digits_end = text
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(text.len());
        let (digits, unit) = text.split_at(digits_end);
        let seconds = match unit.to_ascii_lowercase().as_str() {
            "h" => Some(3600),
            "d" => Some(86_400),
            "w" => Some(604_800),
            _ => None,
        };
        if let (Some(unit_secs), false) = (seconds, digits.is_empty()) {
            let age = digits
                .parse::<i64>()
                .ok()
                .and_then(|n| n.checked_mul(unit_secs))
                .filter(|&a| a < i64::MAX / 2);
            let Some(age) = age else {
                return date_err(&format!("`{text}` is too large"), at);
            };
            return Ok(Point {
                first: Edge::Rel(-age),
                last: Edge::Rel(-age),
            });
        }
        let parts: Vec<&str> = text.split('-').collect();
        let shape_ok = parts.len() <= 3
            && parts
                .iter()
                .zip([4, 2, 2])
                .all(|(p, len)| p.len() == len && p.bytes().all(|b| b.is_ascii_digit()));
        if !shape_ok {
            return date_err(&format!("`{text}` is not a date or a relative age"), at);
        }
        let num = |i: usize| parts.get(i).map(|p| p.parse::<i64>().unwrap());
        let y = num(0).unwrap();
        let (m, d) = (num(1), num(2));
        if m.is_some_and(|m| !(1..=12).contains(&m)) {
            return date_err(&format!("`{text}` has no such month"), at);
        }
        if let (Some(m), Some(d)) = (m, d)
            && !(1..=days_in_month(y, m)).contains(&d)
        {
            return date_err(&format!("`{text}` has no such day"), at);
        }
        let start = days_from_civil(y, m.unwrap_or(1), d.unwrap_or(1));
        let next = match (m, d) {
            (None, _) => days_from_civil(y + 1, 1, 1),
            (Some(12), None) => days_from_civil(y + 1, 1, 1),
            (Some(m), None) => days_from_civil(y, m + 1, 1),
            (Some(_), Some(_)) => start + 1,
        };
        Ok(Point {
            first: Edge::DayStart {
                days: start,
                shift: 0,
            },
            last: Edge::DayStart {
                days: next,
                shift: -1,
            },
        })
    }
}

impl DateRange {
    /// Whether an edge is relative to the current time (`7d`), so the range
    /// matches different Entries as time passes.
    pub fn is_relative(&self) -> bool {
        [self.lo, self.hi]
            .into_iter()
            .flatten()
            .any(|e| matches!(e, Edge::Rel(_)))
    }

    /// Whether `time` lies in the range, given the current time `now` and
    /// the zone in which calendar dates count days. A search resolves the
    /// range once instead ([`DateRange::resolve`]).
    pub fn contains(&self, time: i64, now: i64, zone: &QueryZone) -> bool {
        self.resolve(now, zone).contains(time)
    }

    /// The range as plain instants, for a search that tests many times.
    pub fn resolve(&self, now: i64, zone: &QueryZone) -> ResolvedRange {
        ResolvedRange {
            lo: self.lo.map(|e| e.resolve(now, zone)),
            hi: self.hi.map(|e| e.resolve(now, zone)),
        }
    }

    /// `base` is the byte offset of `text` in the Query, for error positions.
    fn parse(text: &str, base: usize) -> Result<DateRange, QueryError> {
        if let Some((a, b)) = text.split_once("..") {
            let lo = Point::parse(a, base)?.first;
            let hi = Point::parse(b, base + a.len() + 2)?.last;
            let inverted = match (lo, hi) {
                (Edge::DayStart { .. }, Edge::DayStart { .. }) | (Edge::Rel(_), Edge::Rel(_)) => {
                    lo.order_key() > hi.order_key()
                }
                _ => false,
            };
            if inverted {
                return date_err("range start is later than its end", base);
            }
            return Ok(DateRange {
                lo: Some(lo),
                hi: Some(hi),
            });
        }
        let (cmp, rest) = Cmp::split(text);
        let p = Point::parse(rest, base + text.len() - rest.len())?;
        let (lo, hi) = (Some(p.first), Some(p.last));
        let (lo, hi) = if matches!(p.first, Edge::Rel(_)) {
            // The value is an age, so "younger" means a later time.
            match cmp {
                Cmp::Eq | Cmp::Le => (lo, None),
                Cmp::Lt => (lo.map(|e| e.shift(1)), None),
                Cmp::Gt => (None, hi.map(|e| e.shift(-1))),
                Cmp::Ge => (None, hi),
            }
        } else {
            match cmp {
                Cmp::Eq => (lo, hi),
                Cmp::Gt => (hi.map(|e| e.shift(1)), None),
                Cmp::Ge => (lo, None),
                Cmp::Lt => (None, lo.map(|e| e.shift(-1))),
                Cmp::Le => (None, hi),
            }
        };
        Ok(DateRange { lo, hi })
    }
}

/// A validated `regex:` pattern, compiled for both case modes. Matched
/// against the name, or against the Published path when the pattern contains
/// a path separator.
///
/// The pattern is NFC-normalized before compiling (`as_str` keeps the text as
/// typed). Limitation: case-insensitive matching is the regex engine's simple
/// one-to-one case mapping, not Unicode full case folding, so `regex:strasse`
/// does not match `straße`; use a plain term for that.
#[derive(Clone, Debug)]
pub struct RegexPattern {
    source: String,
    insensitive: Regex,
    sensitive: Regex,
    /// Case-folded literals such that every matched name's case-folded form
    /// contains one of them; `None` for a
    /// path regex or one without a usable literal.
    literals: Option<Vec<String>>,
}

impl RegexPattern {
    pub fn as_str(&self) -> &str {
        &self.source
    }

    /// Whether the pattern is matched against the path rather than the name.
    pub fn matches_path(&self) -> bool {
        self.source.contains('/')
    }

    /// See [`crate::regex_literals::required_literals`]: for the name-blob
    /// prefilter, which is only sound for the name, so never for a path regex.
    pub(crate) fn required_literals(&self) -> Option<&[String]> {
        self.literals.as_deref()
    }

    pub(crate) fn is_match(&self, text: &str, case_sensitive: bool) -> bool {
        if case_sensitive {
            self.sensitive.is_match(text)
        } else {
            self.insensitive.is_match(text)
        }
    }

    /// Byte ranges of the non-empty matches in `text`.
    pub(crate) fn match_ranges(&self, text: &str, case_sensitive: bool) -> Vec<Range<usize>> {
        let regex = if case_sensitive {
            &self.sensitive
        } else {
            &self.insensitive
        };
        regex
            .find_iter(text)
            .map(|m| m.range())
            .filter(|r| !r.is_empty())
            .collect()
    }
}

impl PartialEq for RegexPattern {
    fn eq(&self, other: &Self) -> bool {
        self.source == other.source
    }
}

impl Eq for RegexPattern {}

/// A `name:value` modifier.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Modifier {
    name: ModifierName,
    value: String,
    range: Range<usize>,
    name_range: Range<usize>,
    value_range: Range<usize>,
    value_pos: usize,
    parsed: ModifierValue,
}

impl Modifier {
    pub fn name(&self) -> ModifierName {
        self.name
    }

    /// The parsed value.
    pub fn parsed(&self) -> &ModifierValue {
        &self.parsed
    }

    /// The value text (without quotes when quoted).
    pub fn value(&self) -> &str {
        &self.value
    }

    /// The whole modifier, `name:value`.
    pub fn range(&self) -> Range<usize> {
        self.range.clone()
    }

    /// The name, without the colon.
    pub fn name_range(&self) -> Range<usize> {
        self.name_range.clone()
    }

    /// Where the value text starts: just inside the opening quote if quoted.
    pub fn value_position(&self) -> usize {
        self.value_pos
    }

    /// The value, including quotes when quoted.
    pub fn value_range(&self) -> Range<usize> {
        self.value_range.clone()
    }
}

/// A malformed Query, with the byte position of the problem.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QueryError {
    pub kind: QueryErrorKind,
    pub message: String,
    pub position: usize,
}

/// What went wrong in a malformed Query, for UIs that word the error themselves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QueryErrorKind {
    UnclosedParen,
    EmptyParens,
    UnterminatedQuote,
    InvalidSize,
    InvalidDate,
    InvalidRegex,
    /// Any other problem; `message` explains it.
    Other,
}

impl std::fmt::Display for QueryError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} at position {}", self.message, self.position)
    }
}

impl std::error::Error for QueryError {}

struct Parser<'a> {
    src: &'a str,
    pos: usize,
    /// Set when a bare `case:` is parsed.
    case_all: bool,
    /// Set when `fold:off` is parsed.
    fold_off: bool,
}

fn err<T>(message: impl Into<String>, position: usize) -> Result<T, QueryError> {
    err_kind(QueryErrorKind::Other, message, position)
}

fn err_kind<T>(
    kind: QueryErrorKind,
    message: impl Into<String>,
    position: usize,
) -> Result<T, QueryError> {
    Err(QueryError {
        kind,
        message: message.into(),
        position,
    })
}

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<char> {
        self.src[self.pos..].chars().next()
    }

    fn skip_ws(&mut self) {
        while let Some(c) = self.peek().filter(|c| c.is_whitespace()) {
            self.pos += c.len_utf8();
        }
    }

    /// End of the bare word starting at `from`: whitespace, `(` or `)`.
    fn word_end(&self, from: usize) -> usize {
        self.src[from..]
            .find(|c: char| c.is_whitespace() || c == '(' || c == ')')
            .map_or(self.src.len(), |i| from + i)
    }

    /// End of an unquoted `regex:` value starting at `from`: whitespace, or a
    /// `)` that has no matching `(` inside the value. A backslash escapes the
    /// next character, and parentheses inside a `[...]` character class
    /// (including nested classes and the leading `]` / `^]` forms) don't count.
    fn regex_value_end(&self, from: usize) -> usize {
        let mut depth = 0usize;
        let mut class_depth = 0usize;
        // Just after a class's `[` or `[^`, where a `]` is a literal.
        let mut class_open = false;
        let mut chars = self.src[from..].char_indices().peekable();
        while let Some((i, c)) = chars.next() {
            if c.is_whitespace() {
                return from + i;
            }
            let was_class_open = std::mem::take(&mut class_open);
            match c {
                '\\' => {
                    chars.next();
                }
                '[' => {
                    class_depth += 1;
                    class_open = true;
                    // `[^` keeps a following `]` literal, like `[`.
                    chars.next_if(|&(_, n)| n == '^');
                }
                ']' if class_depth > 0 && !was_class_open => class_depth -= 1,
                _ if class_depth > 0 => {}
                '(' => depth += 1,
                ')' if depth == 0 => return from + i,
                ')' => depth -= 1,
                _ => {}
            }
        }
        self.src.len()
    }

    /// If an unquoted `OR` keyword is next, its range.
    fn at_or(&self) -> Option<Range<usize>> {
        let end = self.word_end(self.pos);
        self.src[self.pos..end]
            .eq_ignore_ascii_case("or")
            .then_some(self.pos..end)
    }

    /// `None` when there is nothing to parse (empty text or just `)` next).
    fn parse_or(&mut self) -> Result<Option<Expr>, QueryError> {
        let mut alts = Vec::new();
        let mut current = self.parse_and()?;
        loop {
            self.skip_ws();
            let Some(or) = self.at_or() else { break };
            let Some(left) = current.take() else {
                return err("`OR` needs a term before it", or.start);
            };
            alts.push(left);
            self.pos = or.end;
            current = self.parse_and()?;
            if current.is_none() {
                return err("`OR` needs a term after it", or.start);
            }
        }
        if alts.is_empty() {
            return Ok(current);
        }
        alts.extend(current);
        if let Some(pos) = alts.iter().find_map(query_wide_switch) {
            return err(QUERY_WIDE_SWITCH_MISUSE, pos);
        }
        let range = span(&alts);
        Ok(Some(Expr::Or {
            alternatives: alts,
            range,
        }))
    }

    fn parse_and(&mut self) -> Result<Option<Expr>, QueryError> {
        let mut items = Vec::new();
        loop {
            self.skip_ws();
            if self.peek().is_none_or(|c| c == ')') || self.at_or().is_some() {
                break;
            }
            items.push(self.parse_unary()?);
        }
        Ok(match items.len() {
            0 => None,
            1 => items.pop(),
            _ => {
                let range = span(&items);
                Some(Expr::And {
                    operands: items,
                    range,
                })
            }
        })
    }

    fn parse_unary(&mut self) -> Result<Expr, QueryError> {
        let start = self.pos;
        match self.peek().expect("caller checked for input") {
            '(' => {
                self.pos += 1;
                let inner = self.parse_or()?;
                self.skip_ws();
                if self.peek() != Some(')') {
                    return err_kind(QueryErrorKind::UnclosedParen, "unclosed `(`", start);
                }
                self.pos += 1;
                match inner {
                    Some(e) => Ok(Expr::Group {
                        inner: Box::new(e),
                        range: start..self.pos,
                    }),
                    None => err_kind(QueryErrorKind::EmptyParens, "empty parentheses", start),
                }
            }
            '-' if self
                .src
                .get(start + 1..)
                .and_then(|r| r.chars().next())
                .is_some_and(|c| !c.is_whitespace() && c != ')') =>
            {
                self.pos += 1;
                let inner = self.parse_unary()?;
                if let Some(pos) = query_wide_switch(&inner) {
                    return err(QUERY_WIDE_SWITCH_MISUSE, pos);
                }
                Ok(Expr::Not {
                    operand: Box::new(inner),
                    range: start..self.pos,
                })
            }
            '"' => {
                let (text, range) = self.parse_quoted()?;
                Ok(Expr::Term(term(text, true, range, false)))
            }
            _ => self.parse_word(),
        }
    }

    /// Parses `"..."` at the cursor: (content, range including quotes).
    /// Inside quotes `\"` is a quote and `\\` a backslash; any other
    /// backslash is literal. The quotes must not be empty and must be
    /// followed by whitespace, `)` or the end of the Query.
    fn parse_quoted(&mut self) -> Result<(String, Range<usize>), QueryError> {
        let start = self.pos;
        let mut text = String::new();
        let mut chars = self.src[start + 1..].char_indices();
        let end = loop {
            match chars.next() {
                None => {
                    return err_kind(
                        QueryErrorKind::UnterminatedQuote,
                        "unterminated quote",
                        start,
                    );
                }
                Some((i, '"')) => break start + 1 + i + 1,
                Some((_, '\\')) => {
                    let rest = chars.as_str();
                    if rest.starts_with(['"', '\\']) {
                        text.push(rest.chars().next().unwrap());
                        chars.next();
                    } else {
                        text.push('\\');
                    }
                }
                Some((_, c)) => text.push(c),
            }
        };
        if text.is_empty() {
            return err("empty quotes", start);
        }
        if self.src[end..]
            .chars()
            .next()
            .is_some_and(|c| !c.is_whitespace() && c != ')')
        {
            return err("closing quote must be followed by a space", end);
        }
        self.pos = end;
        Ok((text, start..end))
    }

    fn parse_word(&mut self) -> Result<Expr, QueryError> {
        let start = self.pos;
        let prefix_len = self.src[start..]
            .find(|c: char| !c.is_ascii_alphabetic())
            .unwrap_or(self.src.len() - start);
        // A one-letter prefix is left alone so `C:/x` stays a term.
        if prefix_len >= 2 && self.src[start + prefix_len..].starts_with(':') {
            return self.parse_modifier(prefix_len);
        }
        let end = self.word_end(start);
        self.pos = end;
        Ok(Expr::Term(term(
            self.src[start..end].to_string(),
            false,
            start..end,
            false,
        )))
    }

    fn parse_modifier(&mut self, prefix_len: usize) -> Result<Expr, QueryError> {
        let start = self.pos;
        let name_range = start..start + prefix_len;
        let word = &self.src[name_range.clone()];
        let Some(name) = ModifierName::from_word(word) else {
            return err(
                format!("unknown modifier `{word}` (quote the term to search for it literally)"),
                start,
            );
        };
        self.pos = name_range.end + 1;
        let value_start = self.pos;
        let (value, value_range) = if self.peek() == Some('"') {
            self.parse_quoted()?
        } else {
            let end = if name == ModifierName::Regex {
                self.regex_value_end(value_start)
            } else {
                self.word_end(value_start)
            };
            self.pos = end;
            (self.src[value_start..end].to_string(), value_start..end)
        };
        if value.is_empty() && name != ModifierName::Case {
            return err(
                format!("modifier `{}:` needs a value", name.as_str()),
                value_start,
            );
        }
        // Where the value text starts: just inside the opening quote if quoted.
        let value_pos =
            value_range.start + usize::from(self.src[value_range.clone()].starts_with('"'));
        let parsed = match name {
            ModifierName::Type => ModifierValue::Type(match value.to_ascii_lowercase().as_str() {
                "file" => EntryKind::File,
                "dir" => EntryKind::Dir,
                "link" => EntryKind::Link,
                _ => {
                    return err(
                        format!("unknown type `{value}` (expected file, dir or link)"),
                        value_pos,
                    );
                }
            }),
            ModifierName::Size => ModifierValue::Size(SizeRange::parse(&value, value_pos)?),
            ModifierName::Modified => ModifierValue::Modified(DateRange::parse(&value, value_pos)?),
            ModifierName::Created => ModifierValue::Created(DateRange::parse(&value, value_pos)?),
            ModifierName::Path => ModifierValue::Path(PathFilter::parse(&value)),
            ModifierName::Ext => {
                let mut exts = Vec::new();
                let mut at = value_pos;
                for item in value.split(',') {
                    let ext = item.strip_prefix('.').unwrap_or(item);
                    if ext.is_empty() {
                        return err("empty extension (expected e.g. `ext:mkv,mp4`)", at);
                    }
                    exts.push(case_fold(ext));
                    at += item.len() + 1;
                }
                ModifierValue::Ext(exts)
            }
            ModifierName::Case => {
                if value.is_empty() {
                    if self.peek() == Some('(') {
                        return err(
                            "`case:` takes a term, or stands alone to make the whole Query case-sensitive",
                            value_start,
                        );
                    }
                    self.case_all = true;
                    ModifierValue::Case(None)
                } else {
                    let quoted = self.src[value_range.clone()].starts_with('"');
                    ModifierValue::Case(Some(term(
                        value.clone(),
                        quoted,
                        value_range.clone(),
                        true,
                    )))
                }
            }
            ModifierName::Fold => {
                if !value.eq_ignore_ascii_case("off") {
                    return err("`fold:` only accepts `off`", value_pos);
                }
                self.fold_off = true;
                ModifierValue::FoldOff
            }
            ModifierName::Regex => {
                let pattern = nfc(&value);
                let build = |case_insensitive| {
                    RegexBuilder::new(&pattern)
                        .case_insensitive(case_insensitive)
                        .build()
                };
                match (build(true), build(false)) {
                    (Ok(insensitive), Ok(sensitive)) => ModifierValue::Regex(RegexPattern {
                        source: value.clone(),
                        insensitive,
                        sensitive,
                        literals: if value.contains('/') {
                            None
                        } else {
                            crate::regex_literals::required_literals(&pattern)
                        },
                    }),
                    (Err(e), _) | (_, Err(e)) => {
                        // The regex crate renders a multi-line message; its
                        // last `error:` line is the explanation.
                        let text = e.to_string();
                        let reason = text
                            .lines()
                            .rev()
                            .find_map(|l| l.strip_prefix("error: "))
                            .unwrap_or(text.lines().next().unwrap_or("syntax error"));
                        return err_kind(
                            QueryErrorKind::InvalidRegex,
                            format!("invalid regex: {reason}"),
                            value_pos,
                        );
                    }
                }
            }
            ModifierName::Db => ModifierValue::Db(value.clone()),
            ModifierName::Source => ModifierValue::Source(value.clone()),
        };
        Ok(Expr::Modifier(Modifier {
            name,
            value,
            range: start..self.pos,
            name_range,
            value_range,
            value_pos,
            parsed,
        }))
    }
}

const QUERY_WIDE_SWITCH_MISUSE: &str = "a bare `case:` or `fold:off` applies to the whole Query and cannot be negated or used in an `OR`";

/// The position of a bare `case:` or `fold:off` that is `e` itself or an AND item or group
/// content of it.
fn query_wide_switch(e: &Expr) -> Option<usize> {
    match e {
        Expr::Modifier(m)
            if matches!(
                m.parsed(),
                ModifierValue::Case(None) | ModifierValue::FoldOff
            ) =>
        {
            Some(m.range().start)
        }
        Expr::And { operands, .. } => operands.iter().find_map(query_wide_switch),
        Expr::Group { inner, .. } => query_wide_switch(inner),
        _ => None,
    }
}

/// The range from the start of the first item to the end of the last.
fn span(items: &[Expr]) -> Range<usize> {
    items[0].range().start..items[items.len() - 1].range().end
}

fn term(text: String, quoted: bool, range: Range<usize>, case_sensitive: bool) -> Term {
    let exact_text = nfc(&text);
    let case_folded_text = case_fold(&text);
    let wildcards = !quoted && text.contains(['*', '?']);
    let kind = if text.contains('/') {
        TermKind::Path
    } else if wildcards {
        TermKind::Glob
    } else {
        TermKind::Substring
    };
    Term {
        text,
        quoted,
        range,
        exact: exact_text.chars().collect(),
        case_folded: case_folded_text.chars().collect(),
        kind,
        wildcards,
        case_sensitive,
    }
}

impl Query {
    pub fn parse(input: &str) -> Result<Query, QueryError> {
        let mut parser = Parser {
            src: input,
            pos: 0,
            case_all: false,
            fold_off: false,
        };
        let expr = parser.parse_or()?;
        parser.skip_ws();
        if parser.peek().is_some() {
            return err(
                "unmatched `)` (quote the term to match a literal parenthesis)",
                parser.pos,
            );
        }
        Ok(Query {
            expr,
            case_sensitive: parser.case_all,
            fold_off: parser.fold_off,
        })
    }

    /// Whether a bare `case:` makes every term and regex case-sensitive.
    pub fn is_case_sensitive(&self) -> bool {
        self.case_sensitive
    }

    /// Whether `fold:off` stops terms matching Folded names.
    pub fn is_fold_off(&self) -> bool {
        self.fold_off
    }

    /// The root of the AST; `None` for an empty Query.
    pub fn expr(&self) -> Option<&Expr> {
        self.expr.as_ref()
    }
}
