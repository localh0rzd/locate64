//! Fluent message ids with arguments, shared by the window models.

/// A Fluent message argument.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MessageArg {
    /// A number.
    Number(u64),
    /// Plain text.
    Text(String),
    /// A list of plain texts; the renderer joins them.
    List(Vec<String>),
}

/// A Fluent message id with arguments; the UI renders it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Message {
    /// The Fluent message id.
    pub id: &'static str,
    /// Named arguments.
    pub args: Vec<(&'static str, MessageArg)>,
}

impl Message {
    /// A message without arguments.
    pub fn plain(id: &'static str) -> Message {
        Message {
            id,
            args: Vec::new(),
        }
    }
}
