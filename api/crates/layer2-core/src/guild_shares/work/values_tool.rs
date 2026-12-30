//! The Agent tool's port for giving the values a held Guild turn's work
//! asks for, with the limits and faults the tool names to the Agent.
use super::question_tool::{GuildQuestionCaller, GuildQuestionError};
use crate::guild_shares::GuildShareError;
use serde_json::{Map, Value};

/// The longest text one value may be, in characters: as long as an answer.
pub const MAX_VALUE_CHARS: usize = 20_000;
/// The most all the values of one result may come to, written as they
/// leave. A workspace takes a little more than this with a result.
pub const MAX_VALUES_BYTES: usize = 60_000;
/// How deep the parts of one value may lie in one another.
pub const MAX_VALUE_DEPTH: usize = 8;

/// What is wrong with a set of values a turn gave. Each names the value
/// by the workspace's name for it, and none says what was given.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GuildValueFault {
    /// The workspace takes no result without it, and it is not there, or
    /// is nothing, or is an empty text.
    Required(String),
    Number(String),
    Text(String),
    Boolean(String),
    /// Not one of the texts the workspace lists, letter for letter.
    Choice(String),
    /// Longer than one value may be, by so many characters.
    Long {
        name: String,
        over: usize,
    },
    /// Its parts lie deeper in one another than a value's may.
    Deep(String),
    /// Something in it looks like a credential.
    Credential(String),
    /// All of them together are more than a result holds, by so many
    /// bytes.
    Large {
        over: usize,
    },
}

/// Why a set of values was not taken.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GuildValuesError {
    OutsideTurn,
    GrantEnded,
    /// The turn has put a question, and gives its values in the turn
    /// that follows the answer.
    Asked,
    /// The work asks for no values.
    NotWanted,
    /// The turn gave as many sets that did not fit as a turn may.
    Closed,
    /// The set does not fit. `last` when no further set is taken, and
    /// `stands` when a set the turn gave before was taken and still is.
    Unfit {
        faults: Vec<GuildValueFault>,
        last: bool,
        stands: bool,
    },
    /// The set could not be looked through for credentials.
    Screen {
        stands: bool,
    },
    Lost,
    Unavailable,
}

impl From<GuildShareError> for GuildValuesError {
    fn from(_: GuildShareError) -> Self {
        Self::Unavailable
    }
}

impl From<GuildQuestionError> for GuildValuesError {
    fn from(error: GuildQuestionError) -> Self {
        match error {
            GuildQuestionError::OutsideTurn => Self::OutsideTurn,
            GuildQuestionError::GrantEnded => Self::GrantEnded,
            _ => Self::Unavailable,
        }
    }
}

/// A set that was taken.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GuildValuesTaken {
    /// Names that were given and that the work does not ask for. Nothing
    /// given under them leaves.
    pub unasked: Vec<String>,
}

#[async_trait::async_trait]
pub trait GuildValuesTool: Send + Sync {
    /// Takes `given`, values by name, as what the turn `reference` names
    /// hands in with its answer. A set taken later stands in its place.
    async fn give_values(
        &self,
        caller: &GuildQuestionCaller,
        reference: &str,
        given: &Map<String, Value>,
    ) -> Result<GuildValuesTaken, GuildValuesError>;
}
