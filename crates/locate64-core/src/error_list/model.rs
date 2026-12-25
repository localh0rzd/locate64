//! The model of the Error list window: no I/O, driven by the desktop GUI and,
//! through wasm, the web app.

use super::{ErrorList, PathError, one_line};
use crate::text::case_fold_into;
use memchr::memmem;
use std::cmp::Ordering;
use std::fmt::Write as _;
use std::ops::Range;

/// What a row of the Error list window stands for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize))]
pub enum ErrorRowKind {
    /// The errors with one message.
    Group,
    /// The errors in and below one folder of a group.
    Folder,
    /// One error.
    Path,
}

/// One row of the visible list. Its texts are each one line: a newline or
/// carriage return is written `\n` or `\r`, as "Copy all" writes it.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize))]
pub struct ErrorRow {
    /// What [`ErrorListEvent::Toggle`] takes; also tells rows apart.
    pub id: u32,
    /// How many rows it is nested in: 0 for a group.
    pub depth: u32,
    pub kind: ErrorRowKind,
    /// The message of a group. A folder's or path's text below its parent
    /// folder, with a chain of single folders written as one; a folder's own
    /// error, listed inside it, shows its path in full.
    pub label: String,
    /// `label` in two pieces, for a host that cuts it in the middle: `head`
    /// gives way, `tail` (the last name, or the end of a long one) stays. A
    /// group's is all `head`.
    pub head: String,
    pub tail: String,
    /// The folder or the error's path in full; empty for a group.
    pub path: String,
    pub message: String,
    /// The errors the row holds: 1 for a path.
    pub count: u32,
    pub open: bool,
}

/// What a host tells the model.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
pub enum ErrorListEvent {
    /// Open or close the group or folder row with this id.
    Toggle { id: u32 },
    /// Keep the errors whose path or message contains `text`, ignoring case,
    /// and group them again. Which rows are open starts over.
    SetFilter { text: String },
}

/// A folder with at most this many errors lists their paths.
const SMALL_FOLDER: u32 = 3;

#[derive(Clone, Copy)]
enum Item {
    /// A group or folder: an index into `nodes`.
    Folder(u32),
    /// One error: an index into `list.errors`.
    Error(u32),
}

/// A message group (`segments == 0`) or a folder inside one. Its path is a
/// prefix of one of its errors' paths, so no path is stored twice.
struct Node {
    sample: u32,
    segments: u32,
    count: u32,
    open: bool,
    /// Where in `items` its rows are.
    children: Range<u32>,
}

#[derive(Clone, Copy)]
struct Visible {
    item: Item,
    parent: u32,
    depth: u32,
}

/// One error at its place in the order every grouping reads: by message, then
/// by path segments.
#[derive(Clone, Copy)]
struct Sorted {
    error: u32,
    /// Which message, counted in message order.
    message: u32,
    /// The segments of its path.
    depth: u32,
    /// The segments it shares with the entry before it, if that one has the
    /// same message. Between two entries further apart, the least of the
    /// values from one to the other.
    shared: u32,
}

/// The Error list grouped by message, then by folder. A folder's count is
/// the errors on it and below it; an error on a folder that has errors below
/// it is the first path inside that folder (not so for `/` itself, which is a
/// folder of no other path and stands beside them). Rows are made when asked
/// for.
pub struct ErrorListModel {
    list: ErrorList,
    sorted: Vec<Sorted>,
    search: Search,
    /// The case-folded filter text.
    filter: String,
    /// Per error of the list: whether the filter keeps it.
    kept: Vec<bool>,
    /// The id of `nodes[0]`: it moves on with every regrouping, so that an id
    /// from before toggles nothing (until the `u32` has gone round).
    first_id: u32,
    nodes: Vec<Node>,
    /// The rows of every node, each node's side by side.
    items: Vec<Item>,
    /// Where in `items` the groups are.
    groups: Range<u32>,
    visible: Vec<Visible>,
}

/// Whether `c` separates the segments of `path`. A backslash does in a
/// Windows path (drive letter or UNC, wherever the list is read) and is part
/// of a name elsewhere.
fn separator(path: &str) -> impl Fn(char) -> bool + Copy {
    let b = path.as_bytes();
    let drive = b.first().is_some_and(u8::is_ascii_alphabetic)
        && b.get(1) == Some(&b':')
        && b.get(2).is_none_or(|&c| c == b'/' || c == b'\\');
    let windows = drive || path.starts_with(r"\\") || path.starts_with("//");
    move |c| c == '/' || (windows && c == '\\')
}

/// The characters a label keeps at its end.
const TAIL: usize = 20;

/// Right-to-left letters: Hebrew, Arabic and their neighbours.
fn right_to_left(c: char) -> bool {
    matches!(c, '\u{590}'..='\u{8ff}' | '\u{fb1d}'..='\u{fdff}' | '\u{fe70}'..='\u{fefc}'
        | '\u{10800}'..='\u{10fff}' | '\u{1e800}'..='\u{1efff}')
}

/// Where the tail of `label`, a part of `path`, starts: at its last separator
/// if the name after it is short, else [`TAIL`] characters before the end. A
/// label with right-to-left characters is not cut (0 tail: the whole label is
/// the head), as two boxes would put its pieces in the wrong order.
fn tail_start(label: &str, path: &str) -> usize {
    if label.contains(right_to_left) {
        return label.len();
    }
    let nth_last = label.char_indices().nth_back(TAIL - 1);
    let long = nth_last.map_or(0, |(i, _)| i);
    let last = label.rfind(separator(path));
    last.map_or(long, |i| i.max(long))
}

/// The byte lengths of the folder prefixes of `path`, ending with the path
/// itself (without trailing separators). Leading separators belong to the
/// first segment.
fn segment_ends(path: &str) -> impl Iterator<Item = usize> + '_ {
    let sep = separator(path);
    let trimmed = path.trim_end_matches(sep).len();
    let end = if trimmed == 0 { path.len() } else { trimmed };
    let mut in_name = false;
    path[..end]
        .char_indices()
        .filter_map(move |(i, c)| {
            let boundary = in_name && sep(c);
            in_name = !sep(c);
            boundary.then_some(i)
        })
        .chain(std::iter::once(end))
}

/// The segments of `path`, without the separators between them.
fn segments(path: &str) -> impl Iterator<Item = &str> {
    let sep = separator(path);
    let mut start = 0;
    segment_ends(path).map(move |end| {
        let segment = &path[start..end];
        let name = if start == 0 {
            segment
        } else {
            segment.trim_start_matches(sep)
        };
        start = end;
        name
    })
}

/// The first `n` segments of `path`, and the rest without its leading
/// separators.
fn split_after(path: &str, n: u32) -> (&str, &str) {
    if n == 0 {
        return ("", path);
    }
    let end = segment_ends(path).nth(n as usize - 1).unwrap_or(path.len());
    let rest = path[end..].trim_start_matches(separator(path));
    (&path[..end], rest)
}

/// How many bytes two texts start with alike.
fn common_prefix(a: &[u8], b: &[u8]) -> usize {
    let len = a.len().min(b.len());
    let mut alike = 0;
    while alike + 16 <= len && a[alike..alike + 16] == b[alike..alike + 16] {
        alike += 16;
    }
    while alike < len && a[alike] == b[alike] {
        alike += 1;
    }
    alike
}

/// Where to start comparing the segments of two paths whose first `alike`
/// bytes are the same: the last segment boundary among them, or 0.
fn boundary(a: &str, alike: usize) -> usize {
    // under 3 bytes the two need not be the same kind of path
    if alike < 3 {
        return 0;
    }
    let sep = separator(a);
    let is_sep = |i: usize| sep(char::from(a.as_bytes()[i]));
    (1..alike)
        .rev()
        .find(|&i| is_sep(i) && !is_sep(i - 1))
        .unwrap_or(0)
}

/// The segments of `path` after the boundary `at`, which is not 0.
fn segments_from(path: &str, at: usize) -> impl Iterator<Item = &str> {
    path[at..]
        .split(separator(path))
        .filter(|name| !name.is_empty())
}

/// Orders paths segment by segment, a folder before what is below it.
fn compare_paths(a: &str, b: &str) -> Ordering {
    let (a_bytes, b_bytes) = (a.as_bytes(), b.as_bytes());
    let alike = common_prefix(a_bytes, b_bytes);
    // Where the paths first differ usually tells: a name that ends there
    // comes first, else the bytes order the names.
    if alike >= 3 {
        let sep = separator(a);
        let is_sep = |c: u8| sep(char::from(c));
        let in_name = !is_sep(a_bytes[alike - 1]);
        match (a_bytes.get(alike), b_bytes.get(alike)) {
            (Some(&x), Some(&y)) if !is_sep(x) && !is_sep(y) => return x.cmp(&y),
            (Some(&x), Some(&y)) if in_name && is_sep(x) && !is_sep(y) => return Ordering::Less,
            (Some(&x), Some(&y)) if in_name && !is_sep(x) && is_sep(y) => return Ordering::Greater,
            (None, Some(&y)) if in_name && !is_sep(y) => return Ordering::Less,
            (Some(&x), None) if in_name && !is_sep(x) => return Ordering::Greater,
            _ => {}
        }
    }
    match boundary(a, alike) {
        0 => segments(a).cmp(segments(b)),
        at => segments_from(a, at).cmp(segments_from(b, at)),
    }
}

/// How many leading segments two paths have in common.
fn shared_segments(a: &str, b: &str) -> u32 {
    fn equal<'a>(a: impl Iterator<Item = &'a str>, b: impl Iterator<Item = &'a str>) -> usize {
        a.zip(b).take_while(|(a, b)| a == b).count()
    }
    let shared = match boundary(a, common_prefix(a.as_bytes(), b.as_bytes())) {
        0 => equal(segments(a), segments(b)),
        at => segments(&a[..at]).count() + equal(segments_from(a, at), segments_from(b, at)),
    };
    shared as u32
}

/// The list's errors by message, then path; equal ones in the list's order.
fn sort(list: &ErrorList) -> Vec<Sorted> {
    let errors = &list.errors;
    let mut order: Vec<u32> = (0..errors.len() as u32).collect();
    // A stored list arrives nearly in this order, which this sort is quick on.
    order.sort_by(|&i, &j| {
        let (a, b) = (&errors[i as usize], &errors[j as usize]);
        a.message
            .cmp(&b.message)
            .then_with(|| compare_paths(&a.path, &b.path))
    });
    let mut message = 0;
    let mut previous: Option<&PathError> = None;
    order
        .into_iter()
        .map(|i| {
            let error = &errors[i as usize];
            let shared = match previous.replace(error) {
                Some(p) if p.message == error.message => shared_segments(&p.path, &error.path),
                Some(_) => {
                    message += 1;
                    0
                }
                None => 0,
            };
            Sorted {
                error: i,
                message,
                depth: segments(&error.path).count() as u32,
                shared,
            }
        })
        .collect()
}

/// What the filter reads. ASCII text is lowercased as it is searched; other
/// paths are case-folded once, here, because that is what takes time.
struct Search {
    /// The folded paths that are not ASCII, one after another.
    folded: String,
    /// Where each error's ends; nothing for an ASCII path.
    ends: Vec<u32>,
}

impl Search {
    fn new(list: &ErrorList) -> Search {
        let mut folded = String::new();
        let ends = list
            .errors
            .iter()
            .map(|error| {
                if !error.path.is_ascii() {
                    case_fold_into(&mut folded, &error.path);
                }
                folded.len() as u32
            })
            .collect();
        folded.shrink_to_fit();
        Search { folded, ends }
    }

    /// Marks in `kept` the errors whose path or message contains the
    /// case-folded `filter`, compared as the Query compares plain text.
    fn keep(&self, list: &ErrorList, sorted: &[Sorted], filter: &str, kept: &mut [bool]) {
        let needle = memmem::Finder::new(filter);
        let found = |text: &str| needle.find(text.as_bytes()).is_some();
        let mut buffer = String::new();
        let mut contains = |text: &str| {
            buffer.clear();
            case_fold_into(&mut buffer, text);
            found(&buffer)
        };
        let mut message = (u32::MAX, false);
        for entry in sorted {
            let i = entry.error as usize;
            let error = &list.errors[i];
            // each message is read once
            if entry.message != message.0 {
                message = (entry.message, contains(&error.message));
            }
            kept[i] = filter.is_empty()
                || message.1
                || if error.path.is_ascii() {
                    filter.is_ascii() && contains(&error.path)
                } else {
                    let start = i.checked_sub(1).map_or(0, |before| self.ends[before]);
                    found(&self.folded[start as usize..self.ends[i] as usize])
                };
        }
    }
}

/// A folder, or a whole group, that the walk over the sorted errors is in.
struct Frame {
    depth: u32,
    /// Where its errors start in [`Builder::run`], and its rows in
    /// [`Builder::pending`].
    run_start: usize,
    pending_start: usize,
    /// Where the nodes and items of the folders inside it start.
    nodes_start: usize,
    items_start: usize,
    /// The errors on the folder itself: its first rows.
    own: usize,
    /// Whether any of its errors lies below it: else it is no folder.
    below: bool,
    /// The first in the list of its errors: its path is written as that one's.
    sample: u32,
}

/// Builds each group's folders in turn from its errors in path order, given
/// for each how many segments it shares with the next. A stack stands in for
/// recursion, as a path can be nested without bound.
struct Builder<'a> {
    nodes: &'a mut Vec<Node>,
    items: &'a mut Vec<Item>,
    /// The group's errors so far.
    run: Vec<u32>,
    /// The rows of the frames on the stack.
    pending: Vec<Item>,
    stack: Vec<Frame>,
}

impl<'a> Builder<'a> {
    fn new(nodes: &'a mut Vec<Node>, items: &'a mut Vec<Item>) -> Builder<'a> {
        Builder {
            nodes,
            items,
            run: Vec::new(),
            pending: Vec::new(),
            stack: Vec::new(),
        }
    }

    fn frame(&self, depth: u32, sample: u32) -> Frame {
        Frame {
            depth,
            run_start: self.run.len(),
            pending_start: self.pending.len(),
            nodes_start: self.nodes.len(),
            items_start: self.items.len(),
            own: 0,
            below: false,
            sample,
        }
    }

    fn top(&mut self) -> &mut Frame {
        self.stack.last_mut().expect("the group's own frame stays")
    }

    /// The next error of the group, sharing `next` segments with the one
    /// after it (0 for the last).
    ///
    /// For example, `/r/a/1`, `/r/a/2` and `/r/b` in one group (3, 3 and 2
    /// segments deep):
    ///
    /// | error | `next` | stack, by depth |
    /// |---|---|---|
    /// | `/r/a/1` | 2 | the group's frame (0) is pushed, then `/r/a` (2), as the next error is in it too |
    /// | `/r/a/2` | 1 | joins `/r/a`, which is deeper than 1 and so is closed into one folder row; `/r` has no frame yet, so this one is reused for it (1), holding that row |
    /// | `/r/b` | 0 | joins `/r`, which is closed in turn: with only 3 errors it drops the `/r/a` row and lists the three paths. The group's frame (0) stays, for [`Builder::finish`] |
    fn add(&mut self, error: u32, depth: u32, next: u32) {
        if self.stack.is_empty() {
            let group = self.frame(0, error);
            self.stack.push(group);
        }
        if next > self.top().depth {
            let folder = self.frame(next, error);
            self.stack.push(folder);
        }
        self.run.push(error);
        self.pending.push(Item::Error(error));
        let top = self.top();
        top.sample = top.sample.min(error);
        if depth == top.depth {
            top.own += 1;
        } else {
            top.below = true;
        }
        while self.top().depth > next {
            let mut done = self.stack.pop().expect("`top` found one");
            self.close(&done);
            if next > self.top().depth {
                // the folder above it starts with it
                done.depth = next;
                done.own = 0;
                done.below = true;
                self.stack.push(done);
            } else {
                let top = self.top();
                top.sample = top.sample.min(done.sample);
                top.below = true;
            }
        }
    }

    /// Turns a folder's rows into its own single row. One with nothing below
    /// it is no folder, and leaves its errors as rows of the folder above.
    fn close(&mut self, frame: &Frame) {
        if !frame.below {
            return;
        }
        let count = (self.run.len() - frame.run_start) as u32;
        let children = if count <= SMALL_FOLDER {
            // the folders inside give way to their paths
            self.nodes.truncate(frame.nodes_start);
            self.items.truncate(frame.items_start);
            self.pending.truncate(frame.pending_start);
            let paths = self.run[frame.run_start..].iter().map(|&i| Item::Error(i));
            append(self.items, paths)
        } else {
            let nodes = &*self.nodes;
            // stable, so equal counts stay in name order
            self.pending[frame.pending_start + frame.own..]
                .sort_by_key(|&item| std::cmp::Reverse(count_of(nodes, item)));
            append(self.items, self.pending.drain(frame.pending_start..))
        };
        self.pending.push(Item::Folder(self.nodes.len() as u32));
        self.nodes.push(Node {
            sample: frame.sample,
            segments: frame.depth,
            count,
            open: false,
            children,
        });
    }

    /// The group's node, once its last error was added.
    fn finish(&mut self) -> u32 {
        let group = self.stack.pop().expect("a group has an error");
        let nodes = &*self.nodes;
        self.pending
            .sort_by_key(|&item| std::cmp::Reverse(count_of(nodes, item)));
        let children = append(self.items, self.pending.drain(..));
        self.nodes.push(Node {
            sample: group.sample,
            segments: 0,
            count: self.run.len() as u32,
            open: false,
            children,
        });
        self.run.clear();
        self.nodes.len() as u32 - 1
    }
}

/// Puts `rows` at the end of `items` and says where they are.
fn append(items: &mut Vec<Item>, rows: impl Iterator<Item = Item>) -> Range<u32> {
    let start = items.len() as u32;
    items.extend(rows);
    start..items.len() as u32
}

fn count_of(nodes: &[Node], item: Item) -> u32 {
    match item {
        Item::Folder(n) => nodes[n as usize].count,
        Item::Error(_) => 1,
    }
}

impl ErrorListModel {
    pub fn new(list: ErrorList) -> ErrorListModel {
        let mut model = ErrorListModel {
            sorted: sort(&list),
            search: Search::new(&list),
            filter: String::new(),
            kept: vec![true; list.errors.len()],
            list,
            first_id: 0,
            nodes: Vec::new(),
            items: Vec::new(),
            groups: 0..0,
            visible: Vec::new(),
        };
        model.group();
        model
    }

    /// Groups the errors the filter keeps.
    fn group(&mut self) {
        let given = self.nodes.len() + self.list.errors.len();
        self.first_id = self.first_id.wrapping_add(given as u32);
        self.nodes.clear();
        self.items.clear();

        let mut groups = Vec::new();
        let mut builder = Builder::new(&mut self.nodes, &mut self.items);
        // the last kept entry, waiting to learn what it shares with the next
        let mut waiting: Option<Sorted> = None;
        let mut shared = u32::MAX;
        for &entry in &self.sorted {
            shared = shared.min(entry.shared);
            if !self.kept[entry.error as usize] {
                continue;
            }
            if let Some(previous) = waiting.replace(entry) {
                let same = previous.message == entry.message;
                builder.add(
                    previous.error,
                    previous.depth,
                    if same { shared } else { 0 },
                );
                if !same {
                    groups.push(builder.finish());
                }
            }
            shared = u32::MAX;
        }
        if let Some(last) = waiting {
            builder.add(last.error, last.depth, 0);
            groups.push(builder.finish());
        }

        // stable, so equal counts stay in message order
        groups.sort_by_key(|&n| std::cmp::Reverse(self.nodes[n as usize].count));
        if let [only] = groups[..] {
            self.nodes[only as usize].open = true;
        }
        self.groups = append(&mut self.items, groups.into_iter().map(Item::Folder));
        self.flatten();
    }

    /// Lists the rows the open groups and folders show.
    fn flatten(&mut self) {
        self.visible.clear();
        // the rows still to list at each depth, and whose they are
        let mut stack = vec![(self.groups.clone(), 0)];
        while let Some((rows, parent)) = stack.last_mut() {
            let parent = *parent;
            let Some(at) = rows.next() else {
                stack.pop();
                continue;
            };
            let item = self.items[at as usize];
            self.visible.push(Visible {
                item,
                parent,
                depth: stack.len() as u32 - 1,
            });
            if let Item::Folder(n) = item {
                let node = &self.nodes[n as usize];
                if node.open {
                    stack.push((node.children.clone(), n));
                }
            }
        }
    }

    pub fn dispatch(&mut self, event: ErrorListEvent) {
        match event {
            ErrorListEvent::SetFilter { text } => {
                let mut folded = String::new();
                case_fold_into(&mut folded, &text);
                if folded != self.filter {
                    self.filter = folded;
                    self.search
                        .keep(&self.list, &self.sorted, &self.filter, &mut self.kept);
                    self.group();
                }
            }
            ErrorListEvent::Toggle { id } => {
                let index = id.wrapping_sub(self.first_id) as usize;
                if let Some(node) = self.nodes.get_mut(index) {
                    node.open = !node.open;
                    self.flatten();
                }
            }
        }
    }

    pub fn row_count(&self) -> usize {
        self.visible.len()
    }

    /// The rows `[start, end)` of the visible list, cut at its end.
    pub fn rows(&self, start: usize, end: usize) -> Vec<ErrorRow> {
        let end = end.min(self.visible.len());
        self.visible[start.min(end)..end]
            .iter()
            .map(|v| self.row(v))
            .collect()
    }

    /// How many errors the filter keeps.
    pub fn error_count(&self) -> usize {
        let groups = &self.items[self.groups.start as usize..self.groups.end as usize];
        groups
            .iter()
            .map(|&group| count_of(&self.nodes, group) as usize)
            .sum()
    }

    /// The row that row `at` is in: `None` for a group, or past the end.
    pub fn parent_row(&self, at: usize) -> Option<usize> {
        let depth = self.visible.get(at)?.depth;
        self.visible[..at].iter().rposition(|v| v.depth < depth)
    }

    /// The errors the filter keeps, one [`PathError`] line each, in the
    /// list's order, for the host to put on the clipboard.
    pub fn copy_all(&self) -> String {
        let mut out = String::new();
        for (error, _) in self.list.errors.iter().zip(&self.kept).filter(|e| *e.1) {
            let _ = writeln!(out, "{error}");
        }
        out
    }

    fn row(&self, v: &Visible) -> ErrorRow {
        let above = self.nodes[v.parent as usize].segments;
        let (id, kind, count, open, error, label, path) = match v.item {
            Item::Folder(n) => {
                let node = &self.nodes[n as usize];
                let error = &self.list.errors[node.sample as usize];
                let (kind, label, path) = if node.segments == 0 {
                    (ErrorRowKind::Group, error.message.as_str(), "")
                } else {
                    let path = split_after(&error.path, node.segments).0;
                    (ErrorRowKind::Folder, split_after(path, above).1, path)
                };
                (n, kind, node.count, node.open, error, label, path)
            }
            Item::Error(i) => {
                let error = &self.list.errors[i as usize];
                let rest = split_after(&error.path, above).1;
                let label = if rest.is_empty() { &error.path } else { rest };
                let id = self.nodes.len() as u32 + i;
                let path = error.path.as_str();
                (id, ErrorRowKind::Path, 1, false, error, label, path)
            }
        };
        // cut before the line breaks are written out: their `\` separates nothing
        let at = match kind {
            ErrorRowKind::Group => label.len(),
            _ => tail_start(label, path),
        };
        let (head, tail) = label.split_at(at);
        ErrorRow {
            id: self.first_id.wrapping_add(id),
            depth: v.depth,
            kind,
            label: one_line(label).into(),
            head: one_line(head).into(),
            tail: one_line(tail).into(),
            path: one_line(path).into(),
            message: one_line(&error.message).into(),
            count,
            open,
        }
    }
}
