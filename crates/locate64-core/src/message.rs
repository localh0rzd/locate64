//! Fluent message ids with arguments, shared by the window models.

/// A Fluent message argument.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(untagged)]
pub enum MessageArg {
    /// A number.
    Number(u64),
    /// Plain text.
    Text(String),
    /// A list of plain texts; the renderer joins them.
    List(Vec<String>),
}

/// A Fluent message id with arguments; the UI renders it.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Message {
    /// The Fluent message id.
    pub id: &'static str,
    /// Named arguments.
    #[serde(serialize_with = "args_as_object")]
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

/// Arguments as a JSON object keyed by name (a JS host reads `args.count`).
fn args_as_object<S: serde::Serializer>(
    args: &[(&'static str, MessageArg)],
    serializer: S,
) -> Result<S::Ok, S::Error> {
    use serde::ser::SerializeMap;
    let mut map = serializer.serialize_map(Some(args.len()))?;
    for (name, value) in args {
        map.serialize_entry(name, value)?;
    }
    map.end()
}
