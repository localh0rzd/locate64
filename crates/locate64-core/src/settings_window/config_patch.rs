//! What one config write changed, as a patch that can be applied again to a
//! different text of the file.
//!
//! The Settings window edits its document in place (a Server signs in, the
//! theme changes, a Remap rule is added) and writes it. When the file turns out
//! to have been changed by someone else meanwhile, the write is refused and
//! the window starts over from the file's text: the patches of the refused
//! writes are what puts its own changes back on top. One mechanism serves every
//! kind of edit, because a patch is computed from the text a write was based
//! on and the text it wrote, not recorded by each edit.
//!
//! A patch is a list of changes at key paths. Scalars are set, tables are
//! created or removed whole, and arrays (Global exclusions, Remap rules) are
//! changed element by element, also when the write made the array or emptied
//! it: what the write removed is removed, what it added is appended unless the
//! list has it (an edit's new element takes the place of the one it replaces,
//! another one goes next to its neighbour). Only a write that moved elements
//! both sides have puts its order on the list: otherwise the order the file has
//! stays, also one that someone else set. The array is dropped only when it
//! ends empty, and keeps the file's kind (an inline array or `[[tables]]`). A
//! change inside an entry of a table of tables (a Server) that the write found
//! there is applied only if the file still has the entry: a Server someone
//! removed is not made again out of one of its settings. Applying a patch
//! twice, or to a text that already has its changes, does nothing more. The
//! top-level `databases` table is not part of it: the Database drafts merge by
//! their own rules.

use toml_edit::{Array, ArrayOfTables, DocumentMut, Item, Table, TableLike, Value};

/// The key that is left out: the Databases have their own merge.
const SKIPPED: &str = "databases";

/// The changes of one write.
#[derive(Clone, Debug, Default)]
pub(super) struct ConfigPatch(Vec<Change>);

#[derive(Clone, Debug)]
enum Change {
    /// A table is there (empty if it was not).
    Table(Vec<String>),
    /// The key holds this value (or an inline table, or a table of tables).
    Set(Vec<String>, Item),
    /// The key is gone.
    Remove(Vec<String>),
    /// The table is gone if nothing is left in it: it held entries that were
    /// removed one by one, and what someone else put there meanwhile stays.
    RemoveIfEmpty(Vec<String>),
    /// The array lost these elements and gained these, in order.
    Elements(ListChange),
    /// The change is applied only if the table at the path (an entry of a
    /// table of tables the write found there) is still there.
    Within(Vec<String>, Box<Change>),
}

/// What a write did to one array.
#[derive(Clone, Debug)]
struct ListChange {
    path: Vec<String>,
    removed: Vec<Element>,
    added: Vec<Element>,
    /// Whether the array is a `[[table]]` list.
    tables: bool,
    /// The elements of our list, all of them, in our order: the order of
    /// those the file has (only after a move), and the neighbours of the added
    /// ones.
    target: Vec<String>,
    /// Whether the write moved elements it did not remove or add.
    moved: bool,
    /// (removed, added) at the same index: an edit, the new one takes the place.
    edits: Vec<(String, String)>,
    /// Whether the array is there (empty) when the write ends.
    empty_ok: bool,
}

/// An element of an array, by its text without decoration.
#[derive(Clone, Debug)]
struct Element {
    key: String,
    item: Item,
}

impl ConfigPatch {
    /// What it takes to turn `before` into `after`.
    pub(super) fn between(before: &DocumentMut, after: &DocumentMut) -> ConfigPatch {
        let mut changes = Vec::new();
        diff_tables(
            before.as_table(),
            after.as_table(),
            &mut Vec::new(),
            &mut changes,
        );
        let changes = changes
            .into_iter()
            .map(|change| match entry_of(before, &change) {
                Some(entry) => Change::Within(entry, Box::new(change)),
                None => change,
            })
            .collect();
        ConfigPatch(changes)
    }

    /// This patch, then `later`'s changes.
    pub(super) fn append(&mut self, mut later: ConfigPatch) {
        self.0.append(&mut later.0);
    }

    /// This patch without its change of the key `table.key`: the file's value stays.
    pub(super) fn without_key(&self, table: &str, key: &str) -> ConfigPatch {
        let path = [table.to_string(), key.to_string()];
        let changes = self
            .0
            .iter()
            .filter(|change| match change {
                Change::Set(p, _) | Change::Remove(p) => p[..] != path[..],
                _ => true,
            })
            .map(|change| match change {
                // the whole table was made by the write: it goes on without the key
                Change::Set(p, item) if p.len() == 1 && p[0] == table => {
                    let mut item = item.clone();
                    if let Some(t) = item.as_table_like_mut() {
                        t.remove(key);
                    }
                    Change::Set(p.clone(), item)
                }
                other => other.clone(),
            })
            .collect();
        ConfigPatch(changes)
    }

    /// The changes of this patch that `planned` (a text about to be written)
    /// still has and `told` (what the file was last reported to hold) lacks:
    /// what it removed is not in the one and is in the other, what it set or
    /// added the other way round. A later change took back what `planned`
    /// does not have. What `told` has already must not be applied to a yet
    /// newer text, where it would undo what someone else did meanwhile.
    ///
    /// A value is owed only while the file holds none for the key or one of
    /// those this patch sets there: another one was set by someone else. A
    /// table that was removed with its last key is owed while `planned` lacks
    /// it, whatever the file has in it.
    ///
    /// A list change keeps only those elements. Its `empty_ok` is taken from
    /// `planned`, so that applying it there never drops or makes the array,
    /// and its `target` is cleared unless applying it to `planned` leaves the
    /// order as it is: an order that a later change replaced is not put back.
    /// A list change left with no element is dropped unless it was a move.
    pub(super) fn still_owed(&self, planned: &DocumentMut, told: &DocumentMut) -> ConfigPatch {
        ConfigPatch(
            self.0
                .iter()
                .filter_map(|change| still_owed(planned, told, change, &self.0))
                .collect(),
        )
    }

    /// Whether the patch changes nothing.
    #[cfg(test)]
    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Puts the changes on `doc`.
    pub(super) fn apply(&self, doc: &mut DocumentMut) {
        for change in &self.0 {
            apply_change(doc.as_table_mut(), change);
        }
    }
}

/// Whether applying `change` to `doc` leaves it as it is.
fn changes_nothing(doc: &DocumentMut, change: &Change) -> bool {
    let mut after = doc.clone();
    apply_change(after.as_table_mut(), change);
    after.to_string() == doc.to_string()
}

/// The elements of the list at `path`, `None` if there is no list.
fn list_at(doc: &DocumentMut, path: &[String]) -> Option<Vec<Element>> {
    item_at(doc, path).map(elements_of)
}

/// The part of `change` that is still owed (see [`ConfigPatch::still_owed`]).
fn still_owed(
    planned: &DocumentMut,
    told: &DocumentMut,
    change: &Change,
    all: &[Change],
) -> Option<Change> {
    match change {
        Change::Within(entry, inner) => {
            // without the entry the change is not applied at all
            table_at_existing(planned.clone().as_table_mut(), entry)?;
            table_at_existing(told.clone().as_table_mut(), entry)?;
            let inner = still_owed(planned, told, inner, all)?;
            Some(Change::Within(entry.clone(), Box::new(inner)))
        }
        // element by element: one that was taken back does not take the rest
        Change::Elements(list) => {
            let in_planned = list_at(planned, &list.path);
            let empty_ok = in_planned.as_ref().is_some_and(Vec::is_empty);
            let in_planned = in_planned.unwrap_or_default();
            let in_told = list_at(told, &list.path).unwrap_or_default();
            let has = |list: &[Element], e: &Element| list.iter().any(|h| h.key == e.key);
            let a_move = list.removed.is_empty() && list.added.is_empty();
            let mut list = list.clone();
            list.removed
                .retain(|e| !has(&in_planned, e) && has(&in_told, e));
            list.added
                .retain(|e| has(&in_planned, e) && !has(&in_told, e));
            let empty = list.removed.is_empty() && list.added.is_empty();
            if empty && !a_move {
                return None;
            }
            list.empty_ok = empty_ok;
            if !changes_nothing(planned, &Change::Elements(list.clone())) {
                list.target.clear();
            }
            let change = Change::Elements(list);
            (changes_nothing(planned, &change) && !(empty && changes_nothing(told, &change)))
                .then_some(change)
        }
        // while the last value of the key is owed, the earlier ones are kept
        // with it (in order, so the last stays on top): known as ours later
        Change::Set(path, _) => {
            let values: Vec<&Item> = all.iter().filter_map(|c| set_at(c, path)).collect();
            let last = Change::Set(path.clone(), (*values.last()?).clone());
            let ours = item_at(told, path)
                .is_none_or(|file| values.iter().any(|v| canon(v) == canon(file)));
            (ours && changes_nothing(planned, &last) && !changes_nothing(told, &last))
                .then(|| change.clone())
        }
        // the header goes with the last key, also one only the file still has
        Change::RemoveIfEmpty(path) => item_at(planned, path).is_none().then(|| change.clone()),
        other => (changes_nothing(planned, other) && !changes_nothing(told, other))
            .then(|| other.clone()),
    }
}

/// The value `change` sets at `path`, if it sets one there.
fn set_at<'a>(change: &'a Change, path: &[String]) -> Option<&'a Item> {
    match change {
        Change::Set(p, item) if p == path => Some(item),
        Change::Within(_, inner) => set_at(inner, path),
        _ => None,
    }
}

/// What `doc` has at `path`.
fn item_at<'a>(doc: &'a DocumentMut, path: &[String]) -> Option<&'a Item> {
    let mut item = doc.as_item();
    for key in path {
        item = item.get(key.as_str())?;
    }
    Some(item)
}

fn canon_value(v: &Value) -> String {
    match v {
        Value::String(s) => format!("{:?}", s.value()),
        Value::Integer(i) => i.value().to_string(),
        Value::Float(f) => f.value().to_string(),
        Value::Boolean(b) => b.value().to_string(),
        Value::Datetime(d) => d.value().to_string(),
        Value::Array(a) => {
            let inner: Vec<String> = a.iter().map(canon_value).collect();
            format!("[{}]", inner.join(","))
        }
        Value::InlineTable(t) => canon_table(t),
    }
}

fn canon_table(t: &dyn TableLike) -> String {
    let mut inner: Vec<String> = t
        .iter()
        .map(|(k, v)| format!("{:?}={}", k, canon(v)))
        .collect();
    inner.sort();
    format!("{{{}}}", inner.join(","))
}

fn path_of(path: &[String], key: &str) -> Vec<String> {
    let mut p = path.to_vec();
    p.push(key.to_string());
    p
}

fn diff_tables(
    before: &dyn TableLike,
    after: &dyn TableLike,
    path: &mut Vec<String>,
    out: &mut Vec<Change>,
) {
    for (key, old) in before.iter() {
        if path.is_empty() && key == SKIPPED {
            continue;
        }
        if after.get(key).is_none() {
            let entry = !path.is_empty() && before.iter().all(|(_, v)| v.as_table_like().is_some());
            remove_item(key, old, entry, path, out);
        } else if let Some(new) = after.get(key) {
            diff_items(key, old, new, path, out);
        }
    }
    for (key, new) in after.iter() {
        if path.is_empty() && key == SKIPPED {
            continue;
        }
        if before.get(key).is_none() {
            match new {
                Item::Table(t) => {
                    out.push(Change::Table(path_of(path, key)));
                    path.push(key.to_string());
                    diff_tables(&Table::new(), t as &dyn TableLike, path, out);
                    path.pop();
                }
                Item::Value(Value::Array(_)) | Item::ArrayOfTables(_) => {
                    push_list(path_of(path, key), None, Some(new), out)
                }
                other => out.push(Change::Set(path_of(path, key), other.clone())),
            }
        }
    }
}

/// `old` under `key` is gone. A table of tables (the Servers) is a container:
/// its entries are removed, not the table with whatever else it holds now.
///
/// `entry`: it is an entry of a table of tables. Another table is removed key
/// by key, so that what the file added meanwhile stays; an entry goes whole.
fn remove_item(key: &str, old: &Item, entry: bool, path: &mut Vec<String>, out: &mut Vec<Change>) {
    let container = old
        .as_table_like()
        .is_some_and(|t| t.iter().all(|(_, v)| v.as_table_like().is_some()));
    match old.as_table_like() {
        // (an empty table has no entries: it goes if it is still empty)
        Some(t) if container => {
            path.push(key.to_string());
            for (k, v) in t.iter() {
                remove_item(k, v, true, path, out);
            }
            path.pop();
            out.push(Change::RemoveIfEmpty(path_of(path, key)));
        }
        Some(t) if !entry && !is_list(old) => {
            path.push(key.to_string());
            for (k, v) in t.iter() {
                remove_item(k, v, false, path, out);
            }
            path.pop();
            out.push(Change::RemoveIfEmpty(path_of(path, key)));
        }
        _ if is_list(old) => push_list(path_of(path, key), Some(old), None, out),
        _ => out.push(Change::Remove(path_of(path, key))),
    }
}

fn is_list(item: &Item) -> bool {
    matches!(item, Item::Value(Value::Array(_)) | Item::ArrayOfTables(_))
}

/// The entry of a table of tables that `change` is inside, if `before` had it.
fn entry_of(before: &DocumentMut, change: &Change) -> Option<Vec<String>> {
    let path = match change {
        Change::Table(p)
        | Change::Set(p, _)
        | Change::Remove(p)
        | Change::RemoveIfEmpty(p)
        | Change::Elements(ListChange { path: p, .. }) => p,
        Change::Within(..) => return None,
    };
    let parent = path.split_last()?.1;
    let mut table: &dyn TableLike = before.as_table();
    for (depth, key) in parent.iter().enumerate() {
        let container = table.iter().all(|(_, v)| v.as_table_like().is_some());
        table = table.get(key)?.as_table_like()?;
        if depth >= 1 && container {
            return Some(parent[..=depth].to_vec());
        }
    }
    None
}

fn diff_items(key: &str, old: &Item, new: &Item, path: &mut Vec<String>, out: &mut Vec<Change>) {
    match (old, new) {
        _ if old.as_table_like().is_some() && new.as_table_like().is_some() => {
            // tables and inline tables alike: only the keys that changed
            let (Some(a), Some(b)) = (old.as_table_like(), new.as_table_like()) else {
                return;
            };
            path.push(key.to_string());
            diff_tables(a, b, path, out);
            path.pop();
        }
        (Item::Value(Value::Array(_)), Item::Value(Value::Array(_)))
        | (Item::ArrayOfTables(_), Item::ArrayOfTables(_))
        | (Item::Value(Value::Array(_)), Item::ArrayOfTables(_))
        | (Item::ArrayOfTables(_), Item::Value(Value::Array(_))) => {
            push_list(path_of(path, key), Some(old), Some(new), out)
        }
        _ => {
            if canon(old) != canon(new) {
                out.push(Change::Set(path_of(path, key), new.clone()));
            }
        }
    }
}

fn element(item: Item) -> Element {
    Element {
        key: canon(&item),
        item,
    }
}

/// An item's content without its decoration, the way it is quoted or the
/// order of its keys: the same for `'a'` and `"a"`, for `{ a = 1 }` and a
/// table that holds `a = 1`.
fn canon(item: &Item) -> String {
    match item {
        Item::Value(v) => canon_value(v),
        Item::Table(t) => canon_table(t),
        Item::ArrayOfTables(a) => {
            let inner: Vec<String> = a.iter().map(|t| canon_table(t)).collect();
            format!("[{}]", inner.join(","))
        }
        Item::None => String::new(),
    }
}

/// The elements of a list item.
fn elements_of(item: &Item) -> Vec<Element> {
    match item {
        Item::Value(Value::Array(a)) => a.iter().map(|v| element(Item::Value(v.clone()))).collect(),
        Item::ArrayOfTables(a) => a.iter().map(|t| element(Item::Table(t.clone()))).collect(),
        _ => Vec::new(),
    }
}

/// What the list at `path` went through, `None` for a list that was not
/// there (before) or is not there (after).
fn push_list(
    path: Vec<String>,
    before: Option<&Item>,
    after: Option<&Item>,
    out: &mut Vec<Change>,
) {
    let old = before.map(elements_of).unwrap_or_default();
    let new = after.map(elements_of).unwrap_or_default();
    let removed = missing_from(&old, &new);
    let added = missing_from(&new, &old);
    // the elements that stayed, in the order each side has them
    let stayed_old = without(&old, &removed);
    let stayed_new = without(&new, &added);
    let moved = stayed_old != stayed_new;
    let target: Vec<String> = new.iter().map(|e| e.key.clone()).collect();
    let empty_ok = after.is_some() && new.is_empty();
    if removed.is_empty() && added.is_empty() && !moved && before.is_some() == after.is_some() {
        return;
    }
    let edits = old
        .iter()
        .zip(&new)
        .filter(|(o, n)| {
            removed.iter().any(|r| r.key == o.key) && added.iter().any(|a| a.key == n.key)
        })
        .map(|(o, n)| (o.key.clone(), n.key.clone()))
        .collect();
    let tables = matches!(after.or(before), Some(Item::ArrayOfTables(_)));
    out.push(Change::Elements(ListChange {
        path,
        removed,
        added,
        tables,
        target,
        moved,
        edits,
        empty_ok,
    }));
}

/// The keys of `all` without those of `gone` (each counted once).
fn without(all: &[Element], gone: &[Element]) -> Vec<String> {
    let mut gone: Vec<&Element> = gone.iter().collect();
    all.iter()
        .filter(|e| match gone.iter().position(|g| g.key == e.key) {
            Some(i) => {
                gone.remove(i);
                false
            }
            None => true,
        })
        .map(|e| e.key.clone())
        .collect()
}

/// The elements of `of` that `other` does not have (a repeated element counts
/// each time).
fn missing_from(of: &[Element], other: &[Element]) -> Vec<Element> {
    let mut left: Vec<&Element> = other.iter().collect();
    of.iter()
        .filter(|e| match left.iter().position(|o| o.key == e.key) {
            Some(i) => {
                left.remove(i);
                false
            }
            None => true,
        })
        .cloned()
        .collect()
}

/// The table at `path` (a table or an inline table), made (with implicit
/// parents) when it is not there or something else is in its place.
fn table_at<'a>(table: &'a mut dyn TableLike, path: &[String]) -> &'a mut dyn TableLike {
    let Some((key, rest)) = path.split_first() else {
        return table;
    };
    if !table.get(key).is_some_and(|i| i.as_table_like().is_some()) {
        let mut t = Table::new();
        t.set_implicit(!rest.is_empty());
        table.insert(key, Item::Table(t));
    }
    let Some(next) = table.get_mut(key).and_then(Item::as_table_like_mut) else {
        unreachable!("a table was just inserted");
    };
    table_at(next, rest)
}

fn apply_change(root: &mut dyn TableLike, change: &Change) {
    match change {
        Change::Table(path) => {
            table_at(root, path);
        }
        Change::Set(path, item) => {
            let Some((key, parent)) = path.split_last() else {
                return;
            };
            let table = table_at(root, parent);
            // already so: leave its formatting alone
            if table.get(key).is_some_and(|old| canon(old) == canon(item)) {
                return;
            }
            table.insert(key, item.clone());
        }
        Change::RemoveIfEmpty(path) => {
            let Some((key, parent)) = path.split_last() else {
                return;
            };
            if let Some(table) = table_at_existing(root, parent)
                && table
                    .get(key)
                    .and_then(Item::as_table_like)
                    .is_some_and(|t| t.is_empty())
            {
                table.remove(key);
            }
        }
        Change::Remove(path) => {
            let Some((key, parent)) = path.split_last() else {
                return;
            };
            let table = table_at_existing(root, parent);
            if let Some(table) = table {
                table.remove(key);
            }
        }
        Change::Elements(list) => {
            let Some((key, parent)) = list.path.split_last() else {
                return;
            };
            let table = table_at(root, parent);
            apply_elements(table, key, list);
        }
        Change::Within(entry, inner) => {
            if table_at_existing(root, entry).is_some() {
                apply_change(root, inner);
            }
        }
    }
}

/// The table at `path` if it is all there.
fn table_at_existing<'a>(
    table: &'a mut dyn TableLike,
    path: &[String],
) -> Option<&'a mut dyn TableLike> {
    let Some((key, rest)) = path.split_first() else {
        return Some(table);
    };
    let next = table.get_mut(key).and_then(Item::as_table_like_mut)?;
    table_at_existing(next, rest)
}

fn apply_elements(table: &mut dyn TableLike, key: &str, change: &ListChange) {
    // what the file has now
    let current = table.get(key);
    let mut have: Vec<Element> = current.map(elements_of).unwrap_or_default();
    // the file's kind stays
    let tables = match current {
        Some(Item::ArrayOfTables(_)) => true,
        Some(Item::Value(Value::Array(_))) => false,
        _ => change.tables,
    };
    let mut positions: Vec<isize> = match current {
        Some(Item::ArrayOfTables(a)) => a.iter().filter_map(|t| t.position()).collect(),
        _ => Vec::new(),
    };
    positions.sort_unstable();
    // an edit's new element takes the place of the old one
    let mut removed: Vec<&Element> = change.removed.iter().collect();
    for (old, new) in &change.edits {
        let gone = removed.iter().position(|r| r.key == *old);
        let added = change.added.iter().find(|a| a.key == *new);
        let at = have.iter().position(|h| h.key == *old);
        let (Some(gone), Some(added), Some(at)) = (gone, added, at) else {
            continue;
        };
        removed.remove(gone);
        if have.iter().any(|h| h.key == *new) {
            have.remove(at);
        } else {
            have[at] = added.clone();
        }
    }
    for r in removed {
        if let Some(i) = have.iter().position(|h| h.key == r.key) {
            have.remove(i);
        }
    }
    for a in &change.added {
        if !have.iter().any(|h| h.key == a.key) {
            have.insert(place_of(&have, a, change), a.clone());
        }
    }
    let have = if change.moved {
        arrange(have, &change.target)
    } else {
        have
    };
    // keep the file's array (and its look) when nothing changes
    let unchanged = current.is_some_and(|c| {
        let now = elements_of(c);
        now.len() == have.len() && now.iter().zip(&have).all(|(a, b)| a.key == b.key)
    });
    if unchanged && !(have.is_empty() && !change.empty_ok) {
        return;
    }
    if have.is_empty() {
        if change.empty_ok {
            table.insert(key, Item::Value(Value::Array(Array::new())));
        } else {
            table.remove(key);
        }
        return;
    }
    if tables {
        let mut list = ArrayOfTables::new();
        for h in have {
            match h.item {
                Item::Table(t) => list.push(t),
                Item::Value(Value::InlineTable(t)) => list.push(t.into_table()),
                _ => {}
            }
        }
        // the tables are written in the order of their positions: the places
        // of the file's tables go to them in their order, the ones beyond
        // follow the table before them (a position of our own text means
        // nothing in the file's)
        let mut places = positions.into_iter();
        for t in list.iter_mut() {
            t.set_position(places.next());
        }
        table.insert(key, Item::ArrayOfTables(list));
    } else {
        let values: Vec<Value> = have
            .into_iter()
            .filter_map(|h| match h.item {
                Item::Value(v) => Some(v),
                Item::Table(t) => Some(Value::InlineTable(t.into_inline_table())),
                _ => None,
            })
            .collect();
        // the file's own array is edited in place so its layout stays
        match table.get_mut(key).and_then(Item::as_array_mut) {
            Some(array) => rewrite(array, values),
            None => {
                let mut array = Array::new();
                for v in values {
                    array.push(v.decorated("", ""));
                }
                table.insert(key, Item::Value(Value::Array(array)));
            }
        }
    }
}

/// Where an added element goes: at the end if it was at the end of our list
/// (only added ones follow it there), else after the nearest element before it
/// in our list that `have` has, else before the nearest one after it.
fn place_of(have: &[Element], added: &Element, change: &ListChange) -> usize {
    let at = |key: &String| have.iter().position(|h| h.key == *key);
    let is_added = |key: &String| change.added.iter().any(|a| a.key == *key);
    let Some(i) = change.target.iter().position(|k| *k == added.key) else {
        return have.len();
    };
    let (before, after) = change.target.split_at(i);
    if after[1..].iter().all(is_added) {
        return have.len();
    }
    before
        .iter()
        .rev()
        .find_map(|k| at(k).map(|p| p + 1))
        .or_else(|| after[1..].iter().find_map(at))
        .unwrap_or(have.len())
}

/// `have` with our elements (those `target` names) in our order, the others
/// (what the file has besides) at the gap between our elements they were in.
fn arrange(have: Vec<Element>, target: &[String]) -> Vec<Element> {
    let mut pool: Vec<&String> = target.iter().collect();
    let mut ours: Vec<Element> = Vec::new();
    // (our elements before it, the element)
    let mut others: Vec<(usize, Element)> = Vec::new();
    for h in have {
        match pool.iter().position(|k| **k == h.key) {
            Some(p) => {
                pool.remove(p);
                ours.push(h);
            }
            None => others.push((ours.len(), h)),
        }
    }
    let mut sorted: Vec<Element> = Vec::new();
    for k in target {
        if let Some(p) = ours.iter().position(|e| e.key == *k) {
            sorted.push(ours.remove(p));
        }
    }
    let mut out = Vec::new();
    let mut others = others.into_iter().peekable();
    for (i, e) in sorted.into_iter().enumerate() {
        while let Some((_, o)) = others.next_if(|(gap, _)| *gap <= i) {
            out.push(o);
        }
        out.push(e);
    }
    out.extend(others.map(|(_, o)| o));
    out
}

/// Makes `array` hold `values`: elements it has keep their look, the others
/// go, new ones are appended. An array that stays in order is edited in place
/// (its layout stays); one that was reordered is made again from its elements.
fn rewrite(array: &mut Array, values: Vec<Value>) {
    let want: Vec<(String, Value)> = values.into_iter().map(|v| (canon_value(&v), v)).collect();
    // the elements of the array that are wanted, and the ones to append
    let mut pool: Vec<String> = want.iter().map(|(k, _)| k.clone()).collect();
    let mut kept: Vec<String> = Vec::new();
    let mut unwanted: Vec<usize> = Vec::new();
    for (i, v) in array.iter().enumerate() {
        let k = canon_value(v);
        match pool.iter().position(|w| *w == k) {
            Some(p) => {
                pool.remove(p);
                kept.push(k);
            }
            None => unwanted.push(i),
        }
    }
    let mut left = kept.clone();
    let mut restricted: Vec<String> = Vec::new();
    // whether a new element is wanted before one that stays
    let mut new_first = false;
    let mut seen_new = false;
    for (k, _) in &want {
        if let Some(p) = left.iter().position(|l| l == k) {
            left.remove(p);
            restricted.push(k.clone());
            new_first |= seen_new;
        } else {
            seen_new = true;
        }
    }
    if restricted == kept && !new_first {
        for i in unwanted.into_iter().rev() {
            array.remove(i);
        }
        for (k, v) in &want {
            if let Some(p) = pool.iter().position(|w| w == k) {
                pool.remove(p);
                array.push(v.clone().decorated("", ""));
            }
        }
    } else {
        let mut existing: Vec<(String, Value)> =
            array.iter().map(|v| (canon_value(v), v.clone())).collect();
        array.clear();
        for (k, v) in want {
            match existing.iter().position(|(e, _)| *e == k) {
                Some(p) => array.push(existing.remove(p).1),
                None => array.push(v.decorated("", "")),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(text: &str) -> DocumentMut {
        text.parse().unwrap()
    }

    fn patch(before: &str, after: &str) -> ConfigPatch {
        ConfigPatch::between(&doc(before), &doc(after))
    }

    fn applied(patch: &ConfigPatch, text: &str) -> String {
        let mut d = doc(text);
        patch.apply(&mut d);
        d.to_string()
    }

    #[test]
    fn a_scalar_set_by_the_write_is_set_on_the_new_text() {
        let p = patch("a = 1\n", "a = 1\n[appearance]\ntheme = \"dark\"\n");
        let out = applied(&p, "a = 1\nb = 2\n");
        let d = doc(&out);
        assert_eq!(d["b"].as_integer(), Some(2));
        assert_eq!(d["appearance"]["theme"].as_str(), Some("dark"));
    }

    #[test]
    fn the_new_text_keeps_what_the_write_did_not_touch() {
        let p = patch("[x]\na = 1\n", "[x]\na = 2\n");
        let out = applied(&p, "[x]\na = 1\nb = 3 # mine\n[y]\nc = 4\n");
        assert_eq!(out, "[x]\na = 2\nb = 3 # mine\n[y]\nc = 4\n");
    }

    #[test]
    fn a_removed_key_or_table_is_removed() {
        let p = patch(
            "[servers.\"u\"]\ntoken_id = 3\n[other]\nk = 1\n",
            "[other]\nk = 1\n",
        );
        let out = applied(&p, "[servers.\"u\"]\ntoken_id = 3\n[other]\nk = 1\nz = 9\n");
        assert_eq!(out, "[other]\nk = 1\nz = 9\n");
    }

    #[test]
    fn the_last_entry_of_a_container_removed_leaves_what_the_file_added_meanwhile() {
        for (before, after, file) in [
            (
                "[servers.\"u\"]\ntoken_id = 3\n",
                "[servers]\n",
                "[servers.\"u\"]\ntoken_id = 3\n[servers.\"v\"]\ntoken_id = 4\n",
            ),
            (
                "servers = { \"u\" = { token_id = 3 } }\n",
                "",
                "servers = { \"u\" = { token_id = 3 }, \"v\" = { token_id = 4 } }\n",
            ),
            (
                "servers = {}\n",
                "servers = { \"u\" = { token_id = 3 } }\n",
                "servers = { \"v\" = { token_id = 4 } }\n",
            ),
        ] {
            let out = applied(&patch(before, after), file);
            let d = doc(&out);
            assert_eq!(d["servers"]["v"]["token_id"].as_integer(), Some(4), "{out}");
            assert!(
                d["servers"].get("u").is_none() || before == "servers = {}\n",
                "{out}"
            );
        }
    }

    #[test]
    fn a_new_table_is_added_without_replacing_one_the_file_made_too() {
        let p = patch("", "[servers.\"u\"]\ntoken_id = 3\n");
        let out = applied(&p, "[servers.\"u\"]\ntoken_storage = \"file\"\n");
        let d = doc(&out);
        assert_eq!(d["servers"]["u"]["token_id"].as_integer(), Some(3));
        assert_eq!(d["servers"]["u"]["token_storage"].as_str(), Some("file"));
    }

    #[test]
    fn arrays_gain_and_lose_single_elements() {
        let p = patch("exclude = [\"a\", \"b\"]\n", "exclude = [\"a\", \"c\"]\n");
        let out = applied(&p, "exclude = [\"a\", \"b\", \"d\"]\n");
        let d = doc(&out);
        let list: Vec<&str> = d["exclude"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        // "c" replaced "b" at its index: an edit keeps its place
        assert_eq!(list, ["a", "c", "d"]);
    }

    #[test]
    fn a_list_that_was_not_there_is_made() {
        let p = patch("", "exclude = [\"a\"]\n");
        let out = applied(&p, "k = 1\n");
        assert_eq!(doc(&out)["exclude"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn table_lists_are_changed_by_element_too() {
        let before = "[servers.\"u\"]\n[[servers.\"u\".remap]]\nfrom = \"/a\"\nto = \"/b\"\n";
        let after = "[servers.\"u\"]\n[[servers.\"u\".remap]]\nfrom = \"/a\"\nto = \"/b\"\n[[servers.\"u\".remap]]\nfrom = \"/c\"\nto = \"/d\"\n";
        let p = patch(before, after);
        let file = "[servers.\"u\"]\n[[servers.\"u\".remap]]\nfrom = \"/a\"\nto = \"/b\"\n[[servers.\"u\".remap]]\nfrom = \"/e\"\nto = \"/f\"\n";
        let d = doc(&applied(&p, file));
        let rules = d["servers"]["u"]["remap"].as_array_of_tables().unwrap();
        let from: Vec<&str> = rules.iter().filter_map(|t| t["from"].as_str()).collect();
        assert_eq!(from, ["/a", "/e", "/c"]);
    }

    #[test]
    fn a_moved_rule_is_moved_on_the_new_text_and_the_files_own_stay_in_place() {
        let rules = |names: &[&str]| -> String {
            names
                .iter()
                .map(|n| format!("[[s.\"u\".remap]]\nfrom = \"{n}\"\n"))
                .collect()
        };
        let p = patch(&rules(&["a", "b"]), &rules(&["b", "a"]));
        let d = doc(&applied(&p, &rules(&["a", "x", "b"])));
        let from: Vec<&str> = d["s"]["u"]["remap"]
            .as_array_of_tables()
            .unwrap()
            .iter()
            .filter_map(|t| t["from"].as_str())
            .collect();
        assert_eq!(from, ["b", "x", "a"]);
    }

    #[test]
    fn a_moved_rule_is_the_same_rule_however_its_strings_are_quoted() {
        let before = "[servers.\"h\"]\nu = 1\n\n[[servers.\"h\".remap]]\nfrom = \"/m\"\nto = \"/media\"\n\n[[servers.\"h\".remap]]\nfrom = \"/t\"\nto = \"M:\\\\t\"\n";
        let after = "[servers.\"h\"]\nu = 1\n\n[[servers.\"h\".remap]]\nfrom = \"/t\"\nto = 'M:\\t'\n\n[[servers.\"h\".remap]]\nfrom = \"/m\"\nto = \"/media\"\n";
        let p = patch(before, after);
        let out = applied(&p, &format!("o = 5\n{before}"));
        // the file's own quoting stays
        assert_eq!(
            out,
            format!("o = 5\n{}", after.replace("'M:\\t'", "\"M:\\\\t\""))
        );
    }

    #[test]
    fn two_edits_in_one_patch_each_keep_their_place_in_a_reordered_list() {
        let p = patch(
            "x = [\"a\", \"b\", \"c\"]\n",
            "x = [\"a\", \"b2\", \"c2\"]\n",
        );
        let out = applied(&p, "x = [\"c\", \"b\", \"a\"]\n");
        let got: Vec<_> = doc(&out)["x"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|v| v.as_str().map(String::from))
            .collect();
        assert_eq!(got, ["c2", "b2", "a"]);
    }

    #[test]
    fn applying_a_patch_twice_changes_nothing_more() {
        let p = patch(
            "exclude = [\"a\"]\n[x]\nk = 1\n",
            "exclude = [\"b\"]\n[x]\nk = 2\n[y]\nn = 1\n",
        );
        let once = applied(&p, "exclude = [\"a\", \"z\"]\n[x]\nk = 1\n");
        assert_eq!(applied(&p, &once), once);
    }

    #[test]
    fn the_databases_are_not_part_of_a_patch() {
        let p = patch(
            "[databases.a]\n",
            "[databases.a]\none_filesystem = false\n[databases.b]\n",
        );
        assert!(p.is_empty());
    }

    #[test]
    fn a_patch_of_equal_texts_is_empty() {
        assert!(patch("a = 1\n[x]\nk = [1, 2]\n", "a = 1\n[x]\nk = [1, 2]\n").is_empty());
    }

    // ---- the order of a list is the user's: first match wins ----

    fn froms(text: &str) -> Vec<String> {
        let d = doc(text);
        match d.get("remap") {
            Some(Item::ArrayOfTables(a)) => a
                .iter()
                .map(|t| t["from"].as_str().unwrap().to_string())
                .collect(),
            Some(Item::Value(Value::Array(a))) => a
                .iter()
                .map(|v| {
                    v.as_inline_table().unwrap()["from"]
                        .as_str()
                        .unwrap()
                        .to_string()
                })
                .collect(),
            _ => Vec::new(),
        }
    }

    const INLINE: &str =
        "remap = [{ from = \"/mnt/media\", to = \"/m\" }, { from = \"/mnt\", to = \"/all\" }]\n";
    const RULES: &str = "[[remap]]\nfrom = \"/mnt/media\"\nto = \"/m\"\n\n[[remap]]\nfrom = \"/mnt\"\nto = \"/all\"\n";

    #[test]
    fn an_edited_rule_keeps_its_place_in_an_inline_array_the_file_only_commented() {
        let ours = INLINE.replace("/mnt/media", "/media");
        let p = patch(INLINE, &ours);
        let out = applied(&p, &format!("# hand note\n{INLINE}"));
        assert_eq!(froms(&out), ["/media", "/mnt"]);
    }

    #[test]
    fn an_edited_rule_keeps_its_place_among_tables_the_file_lost_one_before() {
        let before = format!("[db]\nk = 1\n\n{RULES}");
        let ours = before.replace("/mnt/media", "/media");
        let p = patch(&before, &ours);
        let out = applied(&p, RULES);
        assert_eq!(froms(&out), ["/media", "/mnt"]);
    }

    #[test]
    fn a_rule_added_last_is_last_when_the_file_got_tables_before_the_rules() {
        let ours = format!("{RULES}\n[[remap]]\nfrom = \"/\"\nto = \"/root\"\n");
        let p = patch(RULES, &ours);
        let out = applied(&p, &format!("[d1]\na = 1\n\n[d2]\na = 2\n\n{RULES}"));
        assert_eq!(froms(&out), ["/mnt/media", "/mnt", "/"]);
        assert!(out.contains("[d1]") && out.contains("[d2]"));
        // and printed that way
        assert_eq!(froms(&doc(&out).to_string()), ["/mnt/media", "/mnt", "/"]);
    }

    #[test]
    fn a_rule_written_with_to_before_from_is_the_same_rule() {
        let hand = "[[remap]]\nto = \"/m\"\nfrom = \"/mnt/media\"\n\n[[remap]]\nfrom = \"/mnt\"\nto = \"/all\"\n";
        let ours = format!("{RULES}\n[[remap]]\nfrom = \"/\"\nto = \"/root\"\n");
        let p = patch(hand, &ours);
        let out = applied(&p, hand);
        assert_eq!(froms(&out), ["/mnt/media", "/mnt", "/"]);
    }

    #[test]
    fn rules_the_file_added_in_the_middle_stay_between_ours() {
        let ours = format!("{RULES}\n[[remap]]\nfrom = \"/z\"\nto = \"/zz\"\n");
        let p = patch(RULES, &ours);
        let theirs = "[[remap]]\nfrom = \"/mnt/media\"\nto = \"/m\"\n\n[[remap]]\nfrom = \"/theirs\"\nto = \"/t\"\n\n[[remap]]\nfrom = \"/mnt\"\nto = \"/all\"\n";
        let out = applied(&p, theirs);
        assert_eq!(froms(&out), ["/mnt/media", "/theirs", "/mnt", "/z"]);
    }

    // ---- a property test over small random documents ----

    /// A document of the shapes the patch handles: scalars, an inline array,
    /// a table and an array of tables.
    #[derive(Clone, Debug, PartialEq)]
    struct Shape {
        scalars: Vec<(String, i64)>,
        list: Vec<String>,
        inner: Vec<(String, i64)>,
        rules: Vec<(String, i64)>,
    }

    impl Shape {
        fn text(&self, inline_list: bool) -> String {
            let mut t = String::new();
            for (k, v) in &self.scalars {
                t += &format!("{k} = {v}\n");
            }
            if !self.list.is_empty() || inline_list {
                let items: Vec<String> = self.list.iter().map(|s| format!("{s:?}")).collect();
                t += &format!("list = [{}]\n", items.join(", "));
            }
            if !self.inner.is_empty() {
                t += "[t]\n";
                for (k, v) in &self.inner {
                    t += &format!("{k} = {v}\n");
                }
            }
            for (n, v) in &self.rules {
                t += &format!("[[r]]\nn = {n:?}\nv = {v}\n");
            }
            t
        }

        fn parse(d: &DocumentMut) -> Shape {
            let mut s = Shape {
                scalars: vec![],
                list: vec![],
                inner: vec![],
                rules: vec![],
            };
            for (k, v) in d.iter() {
                if let Some(i) = v.as_integer() {
                    s.scalars.push((k.to_string(), i));
                }
            }
            if let Some(a) = d.get("list").and_then(Item::as_array) {
                s.list = a
                    .iter()
                    .filter_map(|v| v.as_str())
                    .map(String::from)
                    .collect();
            }
            if let Some(t) = d.get("t").and_then(Item::as_table_like) {
                for (k, v) in t.iter() {
                    if let Some(i) = v.as_integer() {
                        s.inner.push((k.to_string(), i));
                    }
                }
            }
            if let Some(a) = d.get("r").and_then(Item::as_array_of_tables) {
                for t in a.iter() {
                    s.rules.push((
                        t["n"].as_str().unwrap().to_string(),
                        t["v"].as_integer().unwrap(),
                    ));
                }
            }
            s.scalars.sort();
            s.inner.sort();
            s
        }
    }

    struct Rng(u64);

    impl Rng {
        fn below(&mut self, n: usize) -> usize {
            self.0 = self
                .0
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            ((self.0 >> 33) as usize) % n
        }
    }

    fn random_shape(rng: &mut Rng, tag: &str) -> Shape {
        let mut n = 0;
        let mut name = |p: &str| {
            n += 1;
            format!("{p}{tag}{n}")
        };
        Shape {
            scalars: (0..rng.below(4))
                .map(|_| (name("k"), rng.below(9) as i64))
                .collect(),
            list: (0..rng.below(5)).map(|_| name("e")).collect(),
            inner: (0..rng.below(4))
                .map(|_| (name("i"), rng.below(9) as i64))
                .collect(),
            rules: (0..rng.below(4))
                .map(|_| (name("n"), rng.below(9) as i64))
                .collect(),
        }
    }

    /// Changes, removes, adds and moves things, as a user would.
    fn mutate(rng: &mut Rng, base: &Shape) -> Shape {
        let mut s = base.clone();
        for step in 0..1 + rng.below(4) {
            let fresh = format!("m{step}x{}", rng.below(1000));
            match rng.below(11) {
                0 if !s.scalars.is_empty() => {
                    let i = rng.below(s.scalars.len());
                    s.scalars[i].1 += 100;
                }
                1 if !s.scalars.is_empty() => {
                    s.scalars.remove(rng.below(s.scalars.len()));
                }
                2 => s.scalars.push((format!("k{fresh}"), 1)),
                3 if !s.list.is_empty() => {
                    s.list.remove(rng.below(s.list.len()));
                }
                // the window only ever adds at the end
                4 => s.list.push(format!("e{fresh}")),
                5 if s.list.len() > 1 => {
                    let at = rng.below(s.list.len());
                    if !base.list.contains(&s.list[at]) {
                        continue;
                    }
                    let e = s.list.remove(at);
                    let at = rng.below(s.list.len() + 1);
                    s.list.insert(at, e);
                }
                6 if !s.inner.is_empty() => {
                    s.inner.remove(rng.below(s.inner.len()));
                }
                7 => s.inner.push((format!("i{fresh}"), 2)),
                8 if !s.rules.is_empty() => {
                    s.rules.remove(rng.below(s.rules.len()));
                }
                9 => s.rules.push((format!("n{fresh}"), 3)),
                10 if s.rules.len() > 1 => {
                    let at = rng.below(s.rules.len());
                    if !base.rules.contains(&s.rules[at]) {
                        continue;
                    }
                    let e = s.rules.remove(at);
                    let at = rng.below(s.rules.len() + 1);
                    s.rules.insert(at, e);
                }
                _ => {}
            }
        }
        s.scalars.sort();
        s.scalars.dedup_by(|a, b| a.0 == b.0);
        s.inner.sort();
        s.inner.dedup_by(|a, b| a.0 == b.0);
        s
    }

    /// What only the file adds: new keys, new elements at the end.
    fn with_additions(rng: &mut Rng, s: &Shape) -> (Shape, Shape) {
        let mut t = s.clone();
        let mut added = Shape {
            scalars: vec![],
            list: vec![],
            inner: vec![],
            rules: vec![],
        };
        for k in 0..1 + rng.below(3) {
            match rng.below(4) {
                0 => added.scalars.push((format!("zk{k}"), 7)),
                1 => added.list.push(format!("theirs{k}")),
                2 => added.inner.push((format!("zi{k}"), 8)),
                _ => added.rules.push((format!("zn{k}"), 9)),
            }
        }
        t.scalars.extend(added.scalars.clone());
        t.list.extend(added.list.clone());
        t.inner.extend(added.inner.clone());
        t.rules.extend(added.rules.clone());
        (t, added)
    }

    #[test]
    fn a_patch_applies_to_what_it_came_from_once_and_keeps_what_only_the_file_added() {
        for seed in 0..3000u64 {
            let mut rng = Rng(seed + 1);
            let before = random_shape(&mut rng, "b");
            let ours = mutate(&mut rng, &before);
            let inline = rng.below(2) == 0;
            let (theirs, added) = with_additions(&mut rng, &before);
            let before_text = before.text(inline);
            let p = ConfigPatch::between(&doc(&before_text), &doc(&ours.text(inline)));
            let why = format!(
                "seed {seed}\nbefore:\n{before_text}\nours:\n{}",
                ours.text(inline)
            );

            // 1: onto what it was made from, it gives ours
            let mut d = doc(&before_text);
            p.apply(&mut d);
            assert_eq!(Shape::parse(&d), ours, "{why}\ngot:\n{d}");

            // 2: and twice is once
            let mut twice = d.clone();
            p.apply(&mut twice);
            assert_eq!(
                Shape::parse(&twice),
                Shape::parse(&d),
                "twice\n{why}\n{twice}"
            );

            // 3: onto a file that only grew, ours and the file's additions
            let mut d = doc(&theirs.text(inline));
            p.apply(&mut d);
            let got = Shape::parse(&d);
            let again = {
                let mut x = d.clone();
                p.apply(&mut x);
                Shape::parse(&x)
            };
            assert_eq!(got, again, "twice on theirs\n{why}\n{d}");
            for kv in &added.scalars {
                assert!(got.scalars.contains(kv), "lost {kv:?}\n{why}\n{d}");
            }
            for kv in &added.inner {
                assert!(got.inner.contains(kv), "lost {kv:?}\n{why}\n{d}");
            }
            for e in &added.list {
                assert!(got.list.contains(e), "lost {e:?}\n{why}\n{d}");
            }
            for r in &added.rules {
                assert!(got.rules.contains(r), "lost {r:?}\n{why}\n{d}");
            }
            // our elements are in our order, whatever the file added
            let order = |all: &[String], ours: &[String]| -> Vec<String> {
                all.iter().filter(|e| ours.contains(e)).cloned().collect()
            };
            assert_eq!(
                order(&got.list, &ours.list),
                ours.list,
                "list order\n{why}\n{d}"
            );
            let rule_names =
                |r: &[(String, i64)]| r.iter().map(|x| x.0.clone()).collect::<Vec<_>>();
            let (got_rules, our_rules) = (rule_names(&got.rules), rule_names(&ours.rules));
            assert_eq!(
                order(&got_rules, &our_rules),
                our_rules,
                "rule order\n{why}\n{d}"
            );
            // what we changed is still ours
            for kv in &ours.scalars {
                assert!(
                    got.scalars.contains(kv) || !before.scalars.iter().all(|b| b.0 != kv.0),
                    "{why}\n{d}"
                );
            }
            for e in ours.list.iter().filter(|e| !before.list.contains(e)) {
                assert!(got.list.contains(e), "our new {e:?} lost\n{why}\n{d}");
            }
            for e in before.list.iter().filter(|e| !ours.list.contains(e)) {
                assert!(!got.list.contains(e), "removed {e:?} is back\n{why}\n{d}");
            }
        }
    }

    #[test]
    fn a_list_change_is_owed_only_for_what_the_file_lacks_of_it() {
        let owed = |before: &str, after: &str, told: &str| {
            patch(before, after).still_owed(&doc(after), &doc(told))
        };
        let (ab, ba) = ("x = [\"a\", \"b\"]\n", "x = [\"b\", \"a\"]\n");
        // added, and the file has it: nothing is left, not even the order
        assert!(owed("x = [\"a\"]\n", ab, ab).is_empty());
        assert!(!owed("x = [\"a\"]\n", ab, "x = [\"a\"]\n").is_empty());
        // a move is owed until the file has the new order
        assert!(!owed(ab, ba, ab).is_empty());
        assert!(owed(ab, ba, ba).is_empty());
    }
}
