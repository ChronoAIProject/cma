//! How work taken under a run key came out, and the answer a key is given
//! when its work is not to be started after all. Reading changes nothing.
use super::{GuildLaunchService, GuildLaunchStartError};
use crate::guild_shares::{
    launch::{GuildLaunchStop, GuildLaunchUse, GuildLaunchUseState},
    GuildShareId,
};
use layer2_core::sandbox::agent_io::{AgentResponseStatus, CommandFailureCode};

/// How the command admitted for a run key ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuildLaunchFinish {
    Completed,
    /// With the reason the command's own record gives, if it gives one.
    Failed(Option<CommandFailureCode>),
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuildLaunchOutcome {
    pub record: GuildLaunchUse,
    /// The stop recorded against the work, if any.
    pub stop: Option<GuildLaunchStop>,
    /// Whether the grant the work was taken under has ended. A record
    /// taken under no grant counts as one whose grant has.
    pub grant_ended: bool,
    /// `None` while the record is open, and when no command stands
    /// behind it.
    pub finish: Option<GuildLaunchFinish>,
    /// The command still waits for its turn while another turn of its
    /// Agent runs: someone else's work came first.
    pub held_up: bool,
}

impl GuildLaunchService {
    /// A question uses the grant that paid for this turn. It costs no
    /// additional start, even when the turn used the last one.
    // Open proof obligation — guild_question_grant proves switch, handover and exact Agent, owner and workspace; durable grant/share reads and expiry/coverage recheck remain open.
    pub(crate) async fn question_granted(
        &self,
        record: &GuildLaunchUse,
        workspace: &str,
    ) -> Result<bool, crate::guild_shares::GuildShareError> {
        let Some(id) = &record.grant_id else {
            return Ok(false);
        };
        let Some(grant) = self.grants.get(id).await? else {
            return Ok(false);
        };
        let Some(current) = self.shares.resolve(&record.share_id).await? else {
            return Ok(false);
        };
        Ok(crate::rules::guild_question_grant(
            self.policy.enabled,
            current.handover_pending,
            grant.agent_id.as_str(),
            record.agent_id.as_str(),
            grant.owner.as_str(),
            record.owner.as_str(),
            &grant.guild_workspace_id,
            workspace,
        ) && grant.covers_question_at(&current.share, &self.grants.now().await?))
    }

    /// The answer `use_key` has, brought up to date with its command, with
    /// what it takes to tell how the work came out. `None` when the key
    /// has no answer.
    pub async fn outcome(
        &self,
        share_id: &GuildShareId,
        use_key: &str,
    ) -> Result<Option<GuildLaunchOutcome>, GuildLaunchStartError> {
        let Some(answer) = self.recorded(share_id, use_key).await? else {
            return Ok(None);
        };
        let record = answer.record;
        let grant_ended = match &record.grant_id {
            Some(id) => {
                let grant = self.grants.get(id).await?;
                grant.is_none_or(|grant| grant.end.is_some())
            }
            None => true,
        };
        let finish = match &record.command_id {
            Some(id) if !record.state.open() => {
                let command = self.ledger.get_command(id).await;
                let command = command.map_err(|_| GuildLaunchStartError::Unavailable)?;
                let command = command.ok_or(GuildLaunchStartError::Unavailable)?;
                match command.status {
                    AgentResponseStatus::Completed => Some(GuildLaunchFinish::Completed),
                    AgentResponseStatus::Failed => {
                        let code = command.work.failure.map(|failure| failure.code);
                        Some(GuildLaunchFinish::Failed(code))
                    }
                    AgentResponseStatus::Cancelled => Some(GuildLaunchFinish::Cancelled),
                    // The record settled from this command's end, so a
                    // command read as unfinished was not read as it is.
                    _ => return Err(GuildLaunchStartError::Unavailable),
                }
            }
            _ => None,
        };
        let held_up = match record.state {
            GuildLaunchUseState::Admitted => {
                let facts = self.shares.agent_facts(&record.agent_id).await?;
                facts.is_some_and(|facts| facts.turn_running)
            }
            _ => false,
        };
        Ok(Some(GuildLaunchOutcome {
            record,
            stop: answer.stop,
            grant_ended,
            finish,
            held_up,
        }))
    }

    /// Gives `use_key` a final answer without admitting anything: the work
    /// it stands for is not to be started. The record that stands for the
    /// key afterwards is returned. It is the refusal, unless the key had
    /// an answer already, and then nothing is changed.
    ///
    /// Neither the launch switch nor a limit is consulted: giving up work
    /// must stay possible when starting it is not.
    pub async fn decline(
        &self,
        share_id: &GuildShareId,
        use_key: &str,
        refusal: &'static str,
    ) -> Result<GuildLaunchUse, GuildLaunchStartError> {
        if !super::valid_use_key(use_key) {
            return Err(GuildLaunchStartError::Invalid("invalid run key"));
        }
        if let Some(existing) = self.uses.for_key(share_id, use_key).await? {
            return Ok(existing);
        }
        let resolution = self.shares.resolve(share_id).await?;
        let share = resolution
            .ok_or(GuildLaunchStartError::ShareNotFound)?
            .share;
        let grant = self.grants.active(share_id).await?;
        let now = self.grants.now().await?;
        let refused = GuildLaunchUse::refused(&share, grant.as_ref(), use_key, refusal, &now);
        Ok(self.uses.refuse(&refused).await?)
    }
}
