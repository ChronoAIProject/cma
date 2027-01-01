//! The Agent tool's port for asking a question during a held Guild turn.
use crate::{guild_shares::GuildShareError, AgentId, SandboxId, SubjectId};

pub struct GuildQuestionCaller {
    pub agent_id: AgentId,
    pub owner: SubjectId,
    pub sandbox_id: SandboxId,
    pub conversation: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuildQuestionError {
    OutsideTurn,
    GrantEnded,
    Invalid,
    Conflict,
    /// The turn's own request for access has no answer yet.
    AccessOpen,
    Screen,
    Limit,
    Lost,
    Refused,
    Pending,
    Unavailable,
}

impl From<GuildShareError> for GuildQuestionError {
    fn from(_: GuildShareError) -> Self {
        Self::Unavailable
    }
}

#[async_trait::async_trait]
pub trait GuildQuestionTool: Send + Sync {
    async fn ask_question(
        &self,
        caller: &GuildQuestionCaller,
        reference: &str,
        text: &str,
    ) -> Result<(), GuildQuestionError>;
}
