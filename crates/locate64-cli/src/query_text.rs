//! Translates convenience flags into Query text. No matching happens here.
use crate::cli::SearchArgs;

/// Quotes `value` for the Query language when it needs it.
pub fn quote(value: &str) -> String {
    let plain = !value.is_empty()
        && !value
            .chars()
            .any(|c| c.is_whitespace() || matches!(c, '"' | '\\' | '(' | ')'));
    if plain {
        return value.to_string();
    }
    let mut out = String::from('"');
    for c in value.chars() {
        if matches!(c, '"' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('"');
    out
}

/// The user's Query (grouped when flags follow, so `a OR b` stays whole)
/// ANDed with one clause per flag.
pub fn compose(args: &SearchArgs) -> String {
    let user = args.query.as_deref().unwrap_or("");
    let mut clauses: Vec<String> = Vec::new();
    if !args.ext.is_empty() {
        let exts: Vec<&str> = args.ext.iter().flat_map(|e| e.split(',')).collect();
        clauses.push(format!("ext:{}", quote(&exts.join(","))));
    }
    if let Some(kind) = &args.kind {
        clauses.push(format!("type:{}", quote(kind)));
    }
    clauses.extend(args.size.iter().map(|s| format!("size:{}", quote(s))));
    clauses.extend(
        args.modified
            .iter()
            .map(|m| format!("modified:{}", quote(m))),
    );
    match args.db.as_slice() {
        [] => {}
        [one] => clauses.push(format!("db:{}", quote(one))),
        many => {
            let alts: Vec<String> = many.iter().map(|d| format!("db:{}", quote(d))).collect();
            clauses.push(format!("({})", alts.join(" OR ")));
        }
    }
    if args.case {
        clauses.push("case:".to_string());
    }
    if clauses.is_empty() {
        return user.to_string();
    }
    let mut text = if user.trim().is_empty() {
        String::new()
    } else {
        format!("({user})")
    };
    for clause in clauses {
        if !text.is_empty() {
            text.push(' ');
        }
        text.push_str(&clause);
    }
    text
}
