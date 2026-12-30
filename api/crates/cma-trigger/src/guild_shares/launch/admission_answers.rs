//! The answer a run key has and what is asked of it without admitting
//! anything: whether a share could take a run now, the record brought up
//! to date with its command, and the request to stop work whose grant
//! still stands.
use super::{refusal, GuildLaunchService, GuildLaunchStartError, Judged};
use crate::guild_shares::{
    launch::{GuildLaunchStop, GuildLaunchStopReason, GuildLaunchUse},
    GuildShareId,
};
use layer2_core::sandbox::agent_io::AdmittedAgentCommand;

/// What the records say about a run before anything is recorded for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuildLaunchReadiness {
    /// A run admitted now begins its turn without waiting for another.
    Ready,
    /// `admit_run` would record this refusal as the run's final answer.
    Refused(&'static str),
}

/// The answer a run key has, and the stop recorded against it, if any.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuildLaunchAnswer {
    pub record: GuildLaunchUse,
    pub stop: Option<GuildLaunchStop>,
}

impl GuildLaunchService {
    /// Whether a run for `share_id` would begin its turn at once if it were
    /// admitted now. Nothing is recorded for a run here, neither a refusal
    /// nor a command, and nothing is promised: `admit_run` judges again.
    ///
    /// An error is a reason to come back later, the one `admit_run` would give.
    /// `AgentBusy` is given here alone: the Agent has a turn running, an
    /// approval pending, or input of its owner's waiting, so the run would
    /// wait behind it. A paused Sandbox is no such reason; admitting the
    /// run wakes it.
    ///
    /// A run that would begin is held to its owner's account first, as
    /// `admit_run` holds it. Given no answer, this says to come back later. So
    /// it does when told that the owner can no longer sign in, after
    /// ending their grants: what the share can take then is read from the
    /// records the next time it is asked, not assumed from this answer.
    pub async fn ready(
        &self,
        share_id: &GuildShareId,
        guild_workspace_id: &str,
    ) -> Result<GuildLaunchReadiness, GuildLaunchStartError> {
        let limits = self.limits()?;
        let resolution = self
            .shares
            .resolve(share_id)
            .await?
            .ok_or(GuildLaunchStartError::ShareNotFound)?;
        let (resolution, grant) = self.bound(resolution).await?;
        let share = resolution.share;
        let now = self.grants.now().await?;
        let (grant, wait) = match self.judge(guild_workspace_id, &limits, &share, grant, &now) {
            Judged::Admissible(grant, wait) => (grant, wait),
            Judged::Refused(_, code) => return Ok(GuildLaunchReadiness::Refused(code)),
        };
        if self
            .standing
            .erasing(&share.owner)
            .await
            .map_err(|_| GuildLaunchStartError::Unavailable)?
        {
            return Ok(GuildLaunchReadiness::Refused(refusal::ACCOUNT_DELETION));
        }
        if resolution.handover_pending {
            return Err(GuildLaunchStartError::HandoverPending);
        }
        if self.uses.open(share_id).await?.is_some() {
            return Err(GuildLaunchStartError::Busy);
        }
        if let Some(wait) = wait {
            return Err(wait);
        }
        match self.shares.agent_facts(&grant.agent_id).await? {
            None => return Err(GuildLaunchStartError::AgentUnavailable),
            Some(facts) if facts.turn_open => return Err(GuildLaunchStartError::AgentBusy),
            Some(_) => {}
        }
        // The Agent's record does not show a message of the owner's that
        // waits in the command queue, as one does while the Sandbox wakes.
        let waiting = self
            .ledger
            .list_queued_inputs(&grant.agent_id)
            .await
            .map_err(|_| GuildLaunchStartError::Unavailable)?;
        if !waiting.is_empty() {
            return Err(GuildLaunchStartError::AgentBusy);
        }
        // Asked last, and only for a run that would begin: whether the
        // owner can still sign in, and was not disabled since the grant.
        if self.owner_stands(&grant, &now).await? {
            Ok(GuildLaunchReadiness::Ready)
        } else {
            Err(GuildLaunchStartError::Unavailable)
        }
    }

    /// The answer `use_key` has, brought up to date with its command, and
    /// the stop recorded against it. `None` when the key has no answer.
    pub async fn recorded(
        &self,
        share_id: &GuildShareId,
        use_key: &str,
    ) -> Result<Option<GuildLaunchAnswer>, GuildLaunchStartError> {
        let Some(mut record) = self.uses.for_key(share_id, use_key).await? else {
            return Ok(None);
        };
        if record.state.open() {
            let now = self.grants.now().await?;
            record = self.settle(record, &now).await?;
        }
        self.answered(record).await.map(Some)
    }

    /// Asks for the work under `use_key` to be stopped although its grant
    /// stands. A command that still waits is refused. A turn that has begun
    /// is interrupted, unless `reason` leaves a begun turn alone.
    ///
    /// The request is a record. The rounds every replica runs act on it,
    /// so this returns before anything has stopped, and `recorded` says
    /// when it has. Work that has settled is left as it is. Neither the
    /// launch switch nor a limit is consulted: work that began must stay
    /// stoppable. `None` when the key has no answer.
    pub async fn request_stop(
        &self,
        share_id: &GuildShareId,
        use_key: &str,
        reason: GuildLaunchStopReason,
    ) -> Result<Option<GuildLaunchAnswer>, GuildLaunchStartError> {
        if reason == GuildLaunchStopReason::ApprovalOverdue {
            // The rounds alone time an approval.
            return Err(GuildLaunchStartError::Invalid("invalid stop reason"));
        }
        let Some(record) = self.uses.for_key(share_id, use_key).await? else {
            return Ok(None);
        };
        if !record.state.open() {
            return self.answered(record).await.map(Some);
        }
        let stop = self.marks.stop(&record, reason).await?.stop;
        Ok(Some(GuildLaunchAnswer { record, stop }))
    }

    async fn answered(
        &self,
        record: GuildLaunchUse,
    ) -> Result<GuildLaunchAnswer, GuildLaunchStartError> {
        let mark = self.marks.get(&record.use_id).await?;
        Ok(GuildLaunchAnswer {
            record,
            stop: mark.and_then(|mark| mark.stop),
        })
    }

    /// The record a key already has, brought up to date with its command.
    pub(super) async fn answer(
        &self,
        record: GuildLaunchUse,
        fingerprint: &str,
    ) -> Result<GuildLaunchUse, GuildLaunchStartError> {
        let Some(command) = self.command(&record).await? else {
            return Ok(record);
        };
        if !crate::rules::same_command_fingerprint(
            &command.receipt.envelope.request_fingerprint,
            fingerprint,
        ) {
            return Err(GuildLaunchStartError::KeyConflict);
        }
        let now = self.grants.now().await?;
        self.settled(record, &command, &now).await
    }

    /// The record brought up to date with its command: settled once the
    /// command has finished, unchanged while it has not.
    pub(in crate::guild_shares::launch) async fn settle(
        &self,
        record: GuildLaunchUse,
        now: &str,
    ) -> Result<GuildLaunchUse, GuildLaunchStartError> {
        match self.command(&record).await? {
            Some(command) => self.settled(record, &command, now).await,
            None => Ok(record),
        }
    }

    async fn settled(
        &self,
        record: GuildLaunchUse,
        command: &AdmittedAgentCommand,
        now: &str,
    ) -> Result<GuildLaunchUse, GuildLaunchStartError> {
        let Some(next) = record.settled(command, now) else {
            return Ok(record);
        };
        self.uses.settle(&next).await?;
        Ok(next)
    }

    async fn command(
        &self,
        record: &GuildLaunchUse,
    ) -> Result<Option<AdmittedAgentCommand>, GuildLaunchStartError> {
        let Some(id) = &record.command_id else {
            return Ok(None);
        };
        self.ledger
            .get_command(id)
            .await
            .map_err(|_| GuildLaunchStartError::Unavailable)?
            .ok_or(GuildLaunchStartError::Unavailable)
            .map(Some)
    }
}
