//! The values a workspace asks for with a piece of work, so that a program
//! can read what the work came to: which values those are, whether what a
//! turn gave fits them, and what is kept of that until the work is given
//! up. Whether a value fits is the workspace's rule, and it holds a result
//! against the same rule when it takes it. The limits are this service's.
//!
//! Nothing here keeps what the workspace wrote. A name is kept only as
//! the key of a value that was given under it.
use layer2_core::guild_shares::work::{
    GuildValueFault, MAX_VALUES_BYTES, MAX_VALUE_CHARS, MAX_VALUE_DEPTH,
};
use serde_json::{Map, Value};
use std::fmt;

/// One value may be as long as an answer, and no longer.
const _: () = assert!(MAX_VALUE_CHARS == super::task::MAX_ANSWER_CHARS);
/// The sets a turn may give that do not fit. No set is taken after them.
pub const MAX_UNFIT_SETS: u32 = 2;
/// The longest name a value goes by.
const MAX_NAME_BYTES: usize = 64;

/// What kind of value is asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GuildValueKind {
    Number,
    Text,
    Boolean,
    /// One of the texts the workspace lists.
    Choice,
    /// A kind this version does not know, in the workspace's word for it.
    /// Whatever is given for it is passed on as it is.
    Other(String),
}

/// One value a workspace asks for, under the name it is to be given by.
#[derive(Clone, PartialEq, Eq)]
pub struct GuildWantedValue {
    pub name: String,
    pub kind: GuildValueKind,
    pub choices: Vec<String>,
    /// The workspace takes no result without it.
    pub required: bool,
    /// What it means, in the workspace's words.
    pub description: String,
}

/// What a workspace asks for is its people's text and is not shown here.
impl fmt::Debug for GuildWantedValue {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("GuildWantedValue")
            .finish_non_exhaustive()
    }
}

fn named(name: &str) -> bool {
    let of_a_name = |byte: u8| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'-');
    !name.is_empty() && name.len() <= MAX_NAME_BYTES && name.bytes().all(of_a_name)
}

/// Whether a value can be given for each of `wanted` under its name: the
/// names are a workspace's own kind of name, and each is there once. A
/// list that fails this cannot be answered rightly, and is not shown.
pub fn wanted_readable(wanted: &[GuildWantedValue]) -> bool {
    let once = |at: usize| wanted[..at].iter().all(|one| one.name != wanted[at].name);
    (0..wanted.len()).all(|at| named(&wanted[at].name) && once(at))
}

/// A set of values held against what the workspace asks for.
pub(super) struct Sorted {
    /// What is asked for and was given, by name. Only this leaves.
    pub kept: Map<String, Value>,
    /// Names that were given and are not asked for.
    pub unasked: Vec<String>,
    pub faults: Vec<GuildValueFault>,
}

/// How deep the parts of `value` lie, and its longest text in characters.
/// The names of its parts are texts of it too.
fn measured(value: &Value) -> (usize, usize) {
    let parts: Vec<(usize, &Value)> = match value {
        Value::String(text) => return (0, text.chars().count()),
        Value::Array(parts) => parts.iter().map(|part| (0, part)).collect(),
        Value::Object(parts) => {
            let named = |(name, part): (&String, _)| (name.chars().count(), part);
            parts.iter().map(named).collect()
        }
        Value::Null | Value::Bool(_) | Value::Number(_) => return (0, 0),
    };
    parts
        .into_iter()
        .fold((1, 0), |(deep, long), (name, part)| {
            let (deeper, longer) = measured(part);
            (deep.max(deeper + 1), long.max(longer).max(name))
        })
}

/// What is wrong with `value` as the one `want` asks for.
fn fault(want: &GuildWantedValue, value: &Value) -> Option<GuildValueFault> {
    use GuildValueFault as Fault;
    let name = || want.name.clone();
    let listed = |text: &str| want.choices.iter().any(|choice| choice == text);
    let wrong = match &want.kind {
        GuildValueKind::Number => (!value.is_number()).then(|| Fault::Number(name())),
        GuildValueKind::Text => (!value.is_string()).then(|| Fault::Text(name())),
        GuildValueKind::Boolean => (!value.is_boolean()).then(|| Fault::Boolean(name())),
        GuildValueKind::Choice => {
            (!value.as_str().is_some_and(listed)).then(|| Fault::Choice(name()))
        }
        GuildValueKind::Other(_) => None,
    };
    if wrong.is_some() {
        return wrong;
    }
    let (deep, long) = measured(value);
    if deep > MAX_VALUE_DEPTH {
        return Some(Fault::Deep(name()));
    }
    let over = long.saturating_sub(MAX_VALUE_CHARS);
    (over > 0).then(|| Fault::Long { name: name(), over })
}

/// Holds what a turn gave against what the workspace asks for. A value
/// that is nothing is as good as none, and is passed on as nothing when
/// the workspace can do without it.
pub(super) fn sorted(wanted: &[GuildWantedValue], given: &Map<String, Value>) -> Sorted {
    let mut kept = Map::new();
    let mut faults = Vec::new();
    for want in wanted {
        let there = given.get(&want.name);
        let said = there.filter(|value| !value.is_null());
        if want.required && said.is_none_or(|value| value == "") {
            faults.push(GuildValueFault::Required(want.name.clone()));
            continue;
        }
        match (said, there) {
            (Some(value), _) => match fault(want, value) {
                Some(fault) => faults.push(fault),
                None => {
                    kept.insert(want.name.clone(), value.clone());
                }
            },
            (None, Some(_)) => {
                kept.insert(want.name.clone(), Value::Null);
            }
            (None, None) => {}
        }
    }
    let asked = |name: &&String| wanted.iter().any(|want| &want.name == *name);
    let unasked = given.keys().filter(|name| !asked(name)).cloned().collect();
    if faults.is_empty() {
        let bytes = written(&kept).len();
        if bytes > MAX_VALUES_BYTES {
            let over = bytes - MAX_VALUES_BYTES;
            faults.push(GuildValueFault::Large { over });
        }
    }
    Sorted {
        kept,
        unasked,
        faults,
    }
}

/// `values` as they leave for the workspace.
pub(super) fn written(values: &Map<String, Value>) -> String {
    Value::Object(values.clone()).to_string()
}

/// What a turn has given so far for the values its work asks for. It
/// stays with the record of the work until the workspace has the ending.
#[derive(Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GuildValues {
    /// The workspace takes no result without a value, as it said when the
    /// turn last gave a set.
    pub required: bool,
    /// The set last taken, by name, written as it leaves and looked
    /// through for credentials. `None` while none was taken.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub taken: Option<String>,
    /// Sets that were given and did not fit.
    pub unfit: u32,
    /// The last set that was not taken was kept back for what looked like
    /// a credential in it, or because it could not be looked through.
    pub withheld: bool,
}

/// Values are the Agent's own and are not shown here.
impl fmt::Debug for GuildValues {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("GuildValues")
    }
}

impl GuildValues {
    /// Whether what is kept reads as this service writes it: a set that
    /// was taken is values by name, in no more than a result holds.
    pub fn readable(&self) -> bool {
        let Some(taken) = &self.taken else {
            return true;
        };
        let set = serde_json::from_str::<Value>(taken).ok();
        taken.len() <= MAX_VALUES_BYTES && set.is_some_and(|set| set.is_object())
    }
}

#[cfg(test)]
#[path = "values_tests.rs"]
mod tests;
