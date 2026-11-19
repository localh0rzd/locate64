use crate::index::EntryKind;

/// A parsed Query: ANDed terms.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Query {
    /// Lowercased name substrings.
    terms: Vec<String>,
    /// Every `type:` constraint; an Entry must satisfy all of them.
    kinds: Vec<EntryKind>,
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

/// Splits on Unicode whitespace, yielding (byte position, word).
fn words(input: &str) -> impl Iterator<Item = (usize, &str)> {
    let mut chars = input.char_indices().peekable();
    std::iter::from_fn(move || {
        while chars.next_if(|(_, c)| c.is_whitespace()).is_some() {}
        let (start, _) = *chars.peek()?;
        let mut end = input.len();
        for (i, c) in chars.by_ref() {
            if c.is_whitespace() {
                end = i;
                break;
            }
        }
        Some((start, &input[start..end]))
    })
}

impl Query {
    pub fn parse(input: &str) -> Result<Query, QueryError> {
        let mut query = Query {
            terms: Vec::new(),
            kinds: Vec::new(),
        };
        for (start, word) in words(input) {
            match word.split_once(':') {
                Some((key, value)) if key.eq_ignore_ascii_case("type") => {
                    query.kinds.push(match value.to_ascii_lowercase().as_str() {
                        "file" => EntryKind::File,
                        "dir" => EntryKind::Dir,
                        "link" => EntryKind::Link,
                        _ => {
                            return Err(QueryError {
                                message: format!(
                                    "unknown type `{value}` (expected file, dir or link)"
                                ),
                                position: start + key.len() + 1,
                            });
                        }
                    });
                }
                _ => query.terms.push(word.to_lowercase()),
            }
        }
        Ok(query)
    }

    pub(crate) fn matches(&self, kind: EntryKind, name: &str) -> bool {
        if self.kinds.iter().any(|&k| k != kind) {
            return false;
        }
        if self.terms.is_empty() {
            return true;
        }
        // TODO: lowercasing every name per search is temporary. It goes away
        // once Folded names and Unicode case folding are stored at Update
        // time (local-index-core tickets 03/07, ADR-0003).
        let name = name.to_lowercase();
        self.terms.iter().all(|t| name.contains(t.as_str()))
    }
}
