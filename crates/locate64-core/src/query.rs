use crate::index::EntryKind;
use std::ops::Range;

/// A parsed Query: an optional expression tree with byte ranges into the
/// source text for every node (the search window's chip sync depends on them).
///
/// An empty Query has no expression and matches every Entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Query {
    expr: Option<Expr>,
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
    lowered: Vec<char>,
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
        if self.text.contains('/') {
            TermKind::Path
        } else if self.has_wildcards() {
            TermKind::Glob
        } else {
            TermKind::Substring
        }
    }

    pub(crate) fn lowered(&self) -> &[char] {
        &self.lowered
    }

    pub(crate) fn has_wildcards(&self) -> bool {
        !self.quoted && self.text.contains(['*', '?'])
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

    /// Whether the search engine can evaluate this modifier yet.
    /// (Others arrive with local-index-core tickets 02, 03, 07 and 09.)
    fn is_evaluable(self) -> bool {
        matches!(self, ModifierName::Type)
    }
}

/// A modifier's value, parsed and validated.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ModifierValue {
    Type(EntryKind),
}

/// A `name:value` modifier.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Modifier {
    name: ModifierName,
    value: String,
    range: Range<usize>,
    name_range: Range<usize>,
    value_range: Range<usize>,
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

    /// The value, including quotes when quoted.
    pub fn value_range(&self) -> Range<usize> {
        self.value_range.clone()
    }
}

/// A malformed Query, with the byte position of the problem.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QueryError {
    pub message: String,
    pub position: usize,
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
}

fn err<T>(message: impl Into<String>, position: usize) -> Result<T, QueryError> {
    Err(QueryError {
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
                    return err("unclosed `(`", start);
                }
                self.pos += 1;
                match inner {
                    Some(e) => Ok(Expr::Group {
                        inner: Box::new(e),
                        range: start..self.pos,
                    }),
                    None => err("empty parentheses", start),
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
                Ok(Expr::Not {
                    operand: Box::new(inner),
                    range: start..self.pos,
                })
            }
            '"' => {
                let (text, range) = self.parse_quoted()?;
                Ok(Expr::Term(term(text, true, range)))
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
                None => return err("unterminated quote", start),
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
        if !name.is_evaluable() {
            return err(
                format!("modifier `{}` is not supported yet", name.as_str()),
                start,
            );
        }
        self.pos = name_range.end + 1;
        let value_start = self.pos;
        let (value, value_range) = if self.peek() == Some('"') {
            self.parse_quoted()?
        } else {
            let end = self.word_end(value_start);
            self.pos = end;
            (self.src[value_start..end].to_string(), value_start..end)
        };
        if value.is_empty() {
            return err(
                format!("modifier `{}:` needs a value", name.as_str()),
                value_start,
            );
        }
        let parsed = match name {
            ModifierName::Type => ModifierValue::Type(match value.to_ascii_lowercase().as_str() {
                "file" => EntryKind::File,
                "dir" => EntryKind::Dir,
                "link" => EntryKind::Link,
                _ => {
                    return err(
                        format!("unknown type `{value}` (expected file, dir or link)"),
                        value_range.start,
                    );
                }
            }),
            _ => unreachable!("only evaluable modifiers get this far"),
        };
        Ok(Expr::Modifier(Modifier {
            name,
            value,
            range: start..self.pos,
            name_range,
            value_range,
            parsed,
        }))
    }
}

/// The range from the start of the first item to the end of the last.
fn span(items: &[Expr]) -> Range<usize> {
    items[0].range().start..items[items.len() - 1].range().end
}

fn term(text: String, quoted: bool, range: Range<usize>) -> Term {
    // TODO: plain lowercasing is temporary; ticket 03 replaces it with NFC +
    // Unicode case folding.
    let lowered = text.to_lowercase().chars().collect();
    Term {
        text,
        quoted,
        range,
        lowered,
    }
}

impl Query {
    pub fn parse(input: &str) -> Result<Query, QueryError> {
        let mut parser = Parser { src: input, pos: 0 };
        let expr = parser.parse_or()?;
        parser.skip_ws();
        if parser.peek().is_some() {
            return err(
                "unmatched `)` (quote the term to match a literal parenthesis)",
                parser.pos,
            );
        }
        Ok(Query { expr })
    }

    /// The root of the AST; `None` for an empty Query.
    pub fn expr(&self) -> Option<&Expr> {
        self.expr.as_ref()
    }
}
