//! What a turn gave for the values a workspace asks for with a piece of
//! work, as it is kept with the record of the work until the workspace has
//! the ending.
//!
//! This version reads what is kept there and gives the work up with it.
//! It writes none itself. A version that takes values from a turn writes
//! them only where every process that reads these records can read them.
use std::fmt;

/// The most all the values of one result come to, written as they leave.
/// A workspace takes a little more than this with a result.
pub const MAX_VALUES_BYTES: usize = 60_000;
/// The sets a turn may give that do not fit. No set is taken after them.
pub const MAX_UNFIT_SETS: u32 = 2;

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
        let set = serde_json::from_str::<serde_json::Value>(taken).ok();
        taken.len() <= MAX_VALUES_BYTES && set.is_some_and(|set| set.is_object())
    }
}

#[cfg(test)]
#[path = "values_tests.rs"]
mod tests;
