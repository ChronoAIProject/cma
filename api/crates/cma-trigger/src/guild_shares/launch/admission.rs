//! Starting a shared Agent for Guild under its owner's grant: taking one
//! run key into the Agent's own command queue, and judging again, from the
//! records alone, a command that waits there.
use layer2_core::sandbox::agent_io::AgentCommandPolicy as _;
use super::{
    valid_use_key, GuildLaunchAdmission, GuildLaunchGrant, GuildLaunchGrantId,
    GuildLaunchGrantStore, GuildLaunchLimits, GuildLaunchMarkStore, GuildLaunchPolicy,
    GuildLaunchStartRefusal, GuildLaunchUse, GuildLaunchUseId, GuildLaunchUseState,
    GuildLaunchUseStore,
};
use crate::guild_shares::{
    GuildShare, GuildShareError, GuildShareId, GuildShareResolution, GuildShareService,
    GuildShareState,
};
use crate::rules::{guild_grant_readiness, GuildGrantReadiness};
use cma_conversation_service::agent_command_service::{AgentCommandService, CommandAdmissionError};
use cma_core_store::agent_command_store::AgentCommandStore;
use layer2_core::{
    account_deletion::AccountStanding,
    account_presence::AccountPresence,
    resource_access::{AccessError, ResourceAccessError, ResourceAccessService},
    sandbox::agent_io::{
        AdmittedAgentCommand, AgentCommand, AgentCommandEnvelope, CommandAuthorizationError,
        CommandLedgerError, QueuedCommandAuthorization, ResourceCommandAuthorizationError,
    },
};
use std::sync::Arc;

#[path = "admission_answers.rs"]
mod answers;
pub use answers::{GuildLaunchAnswer, GuildLaunchReadiness};

/// A refused reservation is judged once more from what stands afterwards.
const ATTEMPTS: usize = 2;

/// Why a run key got no answer. Nothing was recorded for the key, so the
/// same key may be presented again.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum GuildLaunchStartError {
    #[error("guild launches are disabled")]
    Disabled,
    #[error("guild launch limits are not configured")]
    LimitsUnconfigured,
    #[error("guild share not found")]
    ShareNotFound,
    #[error("{0}")]
    Invalid(&'static str),
    #[error("run key was already used with a different message")]
    KeyConflict,
    #[error("the previous agent has not finished its work")]
    HandoverPending,
    #[error("guild share already has a launch that has not finished")]
    Busy,
    /// Starts are counted by UTC day. `retry_at` is the next 00:00 UTC.
    #[error("guild launch daily limit is reached until {retry_at}")]
    DailyLimitReached { retry_at: String },
    #[error("agent cannot take a launch now")]
    AgentUnavailable,
    /// Only `ready` says this: a run admitted now would wait its turn.
    #[error("agent has other work to finish first")]
    AgentBusy,
    #[error("guild launch dependency is unavailable")]
    Unavailable,
}

impl GuildLaunchStartError {
    pub const fn code(&self) -> &'static str {
        match self {
            Self::Disabled => "guild_launch_disabled",
            Self::LimitsUnconfigured => "guild_launch_limits_unconfigured",
            Self::ShareNotFound => "guild_share_not_found",
            Self::Invalid(_) => "guild_launch_invalid",
            Self::KeyConflict => "guild_launch_key_conflict",
            Self::HandoverPending => "guild_share_handover_pending",
            Self::Busy => "guild_launch_busy",
            Self::DailyLimitReached { .. } => "guild_launch_daily_limit_reached",
            Self::AgentUnavailable => "guild_launch_agent_unavailable",
            Self::AgentBusy => "guild_launch_agent_busy",
            Self::Unavailable => "guild_share_unavailable",
        }
    }
}

impl From<GuildShareError> for GuildLaunchStartError {
    // formal: no decision — Construct the fixed unavailable error.
    fn from(_: GuildShareError) -> Self {
        Self::Unavailable
    }
}

/// Final answers given before any command exists. Each stands until the
/// owner decides again, and a new decision is a new grant with new keys.
pub mod refusal {
    pub const WORKSPACE_MISMATCH: &str = "guild_launch_workspace_mismatch";
    pub const SHARE_NOT_ACTIVE: &str = "guild_share_not_active";
    pub const NOT_GRANTED: &str = "guild_launch_not_granted";
    pub const GRANT_MISMATCH: &str = "guild_launch_grant_mismatch";
    pub const GRANT_EXPIRED: &str = "guild_launch_grant_expired";
    pub const TOTAL_LIMIT_REACHED: &str = "guild_launch_total_limit_reached";
    pub const ACCOUNT_DELETION: &str = "account_deletion_in_progress";
    /// The work a workspace gave was not put to the Agent, for a reason
    /// that passes by itself.
    pub const NOT_TAKEN: &str = "guild_launch_not_taken";
    /// The work a workspace gave cannot be put to an Agent as written.
    pub const TASK_REJECTED: &str = "guild_launch_task_rejected";
}

pub struct GuildLaunchService {
    pub(super) shares: Arc<GuildShareService>,
    pub(super) grants: Arc<dyn GuildLaunchGrantStore>,
    pub(super) uses: Arc<dyn GuildLaunchUseStore>,
    pub(super) marks: Arc<dyn GuildLaunchMarkStore>,
    standing: Arc<dyn AccountStanding>,
    /// Asked before a run is taken, and about every owner now and then.
    pub(super) presence: Arc<dyn AccountPresence>,
    pub(super) commands: Arc<AgentCommandService>,
    pub(super) ledger: Arc<dyn AgentCommandStore>,
    pub(super) policy: GuildLaunchPolicy,
}

impl GuildLaunchService {
    #[allow(clippy::too_many_arguments)]
    // formal: no decision — Store the supplied fields and service references.
    pub fn new(
        shares: Arc<GuildShareService>,
        grants: Arc<dyn GuildLaunchGrantStore>,
        uses: Arc<dyn GuildLaunchUseStore>,
        marks: Arc<dyn GuildLaunchMarkStore>,
        standing: Arc<dyn AccountStanding>,
        presence: Arc<dyn AccountPresence>,
        commands: Arc<AgentCommandService>,
        ledger: Arc<dyn AgentCommandStore>,
        policy: GuildLaunchPolicy,
    ) -> Self {
        Self {
            shares,
            grants,
            uses,
            marks,
            standing,
            presence,
            commands,
            ledger,
            policy,
        }
    }

    // Open proof obligation — guild_policy_limits proves exact configured values and refusal precedence; the typed start-error and NonZeroU32 projection remain open.
    fn limits(&self) -> Result<GuildLaunchLimits, GuildLaunchStartError> {
        use crate::rules::GuildPolicyRefusal;
        crate::rules::guild_policy_limits(
            self.policy.enabled,
            self.policy.daily_limit,
            self.policy.total_limit,
        )
        .map(|(daily, total)| GuildLaunchLimits { daily, total })
        .map_err(|error| match error {
            GuildPolicyRefusal::Disabled => GuildLaunchStartError::Disabled,
            GuildPolicyRefusal::LimitsUnconfigured => GuildLaunchStartError::LimitsUnconfigured,
        })
    }

    /// The share with its active grant, the share never read before the
    /// grant was given.
    async fn bound(
        &self,
        resolution: GuildShareResolution,
    ) -> Result<(GuildShareResolution, Option<GuildLaunchGrant>), GuildLaunchStartError> {
        let share_id = &resolution.share.share_id;
        let grant = self.grants.active(share_id).await?;
        if !crate::rules::guild_share_needs_refresh(
            resolution.share.mapping_version,
            grant.as_ref().map(|grant| grant.mapping_version),
        ) {
            return Ok((resolution, grant));
        }
        // The share was read before this grant was given, so it says
        // nothing about the grant. Judge the grant by the share read again.
        let current = self
            .shares
            .resolve(share_id)
            .await?
            .ok_or(GuildLaunchStartError::ShareNotFound)?;
        Ok((current, grant))
    }

    /// Takes one run of Guild's into the shared Agent's queue as a plain
    /// message. Only the text comes from Guild: the Agent, its settings and
    /// its permissions are the owner's, as the grant binds them.
    ///
    /// The returned record is the answer `use_key` has from now on. A
    /// `refused` one is final. An error recorded nothing.
    ///
    /// A run that would otherwise be taken waits for the source of
    /// identities to say that the owner can still sign in. Without that
    /// answer it is not taken, and nothing is recorded or ended.
    pub async fn admit_run(
        &self,
        share_id: &GuildShareId,
        guild_workspace_id: &str,
        use_key: &str,
        text: &str,
    ) -> Result<GuildLaunchUse, GuildLaunchStartError> {
        if !valid_use_key(use_key) {
            return Err(GuildLaunchStartError::Invalid("invalid run key"));
        }
        let fingerprint = AgentCommand::message(text)
            .canonical()
            .and_then(|message| message.fingerprint())
            .map_err(|_| GuildLaunchStartError::Invalid("invalid message"))?;
        let limits = self.limits()?;
        let run = Run {
            share_id,
            guild_workspace_id,
            use_key,
            text,
            fingerprint: &fingerprint,
            limits: &limits,
        };
        for _ in 0..ATTEMPTS {
            if let Some(answer) = self.attempt(&run).await? {
                return Ok(answer);
            }
        }
        Err(GuildLaunchStartError::AgentUnavailable)
    }

    /// `None` when the command store refused the reservation: something
    /// changed since it was judged, and it must be judged again.
    async fn attempt(
        &self,
        run: &Run<'_>,
    ) -> Result<Option<GuildLaunchUse>, GuildLaunchStartError> {
        let resolution = self
            .shares
            .resolve(run.share_id)
            .await?
            .ok_or(GuildLaunchStartError::ShareNotFound)?;
        if let Some(existing) = self.uses.for_key(run.share_id, run.use_key).await? {
            return self.answer(existing, run.fingerprint).await.map(Some);
        }
        let (resolution, grant) = self.bound(resolution).await?;
        let share = resolution.share;
        let handover_pending = resolution.handover_pending;
        let now = self.grants.now().await?;
        let judged = self.judge(run.guild_workspace_id, run.limits, &share, grant, &now);
        let (grant, wait) = match judged {
            Judged::Admissible(grant, wait) => (grant, wait),
            Judged::Refused(grant, code) => {
                return self.refuse(&share, grant.as_ref(), run, code, &now).await;
            }
        };
        if self
            .standing
            .erasing(&share.owner)
            .await
            .map_err(|_| GuildLaunchStartError::Unavailable)?
        {
            return self
                .refuse(&share, Some(&grant), run, refusal::ACCOUNT_DELETION, &now)
                .await;
        }
        if handover_pending {
            return Err(GuildLaunchStartError::HandoverPending);
        }
        if let Some(open) = self.uses.open(run.share_id).await? {
            if self.settle(open, &now).await?.state.open() {
                return Err(GuildLaunchStartError::Busy);
            }
        }
        if let Some(wait) = wait {
            return Err(wait);
        }
        if !self.owner_stands(&grant, &now).await? {
            // The grant is ended now. Judged again, the run is refused as
            // for any grant its owner took back.
            return Ok(None);
        }
        let admission = GuildLaunchAdmission {
            grant,
            use_id: GuildLaunchUseId::generate(),
            use_key: run.use_key.to_owned(),
        };
        match self.commands.admit_guild_launch(&admission, run.text).await {
            Ok(_) => self
                .uses
                .for_key(run.share_id, run.use_key)
                .await?
                .ok_or(GuildLaunchStartError::Unavailable)
                .map(Some),
            Err(error) => reservation_refused(error).map(|()| None),
        }
    }

    // Open proof obligation — guild_grant_readiness proves workspace, share and grant refusal priority and exact grant retention; the retained GuildLaunchGrant::started result mapping remains open.
    fn judge(
        &self,
        guild_workspace_id: &str,
        limits: &GuildLaunchLimits,
        share: &GuildShare,
        grant: Option<GuildLaunchGrant>,
        now: &str,
    ) -> Judged {
        let grant = match guild_grant_readiness(
            guild_workspace_id,
            &share.guild_workspace_id,
            share.state == GuildShareState::Active,
            grant,
        ) {
            GuildGrantReadiness::WorkspaceMismatch(grant) => {
                return Judged::Refused(grant, refusal::WORKSPACE_MISMATCH);
            }
            GuildGrantReadiness::ShareInactive(grant) => {
                return Judged::Refused(grant, refusal::SHARE_NOT_ACTIVE);
            }
            GuildGrantReadiness::GrantMissing => {
                return Judged::Refused(None, refusal::NOT_GRANTED);
            }
            GuildGrantReadiness::CheckGrant(grant) => grant,
        };
        use crate::rules::GuildRunStart;
        let state = match grant.started(share, now, limits) {
            Ok(_) => GuildRunStart::Allowed,
            Err(GuildLaunchStartRefusal::DailyLimitReached { retry_at }) => {
                GuildRunStart::DailyLimit(retry_at)
            }
            Err(GuildLaunchStartRefusal::NotCovered) => GuildRunStart::NotCovered,
            Err(GuildLaunchStartRefusal::Expired) => GuildRunStart::Expired,
            Err(GuildLaunchStartRefusal::TotalLimitReached) => GuildRunStart::TotalLimit,
        };
        match crate::rules::guild_run_start(state) {
            Ok(retry_at) => Judged::Admissible(
                grant,
                retry_at.map(|retry_at| GuildLaunchStartError::DailyLimitReached { retry_at }),
            ),
            Err(code) => Judged::Refused(Some(grant), code),
        }
    }

    async fn refuse(
        &self,
        share: &GuildShare,
        grant: Option<&GuildLaunchGrant>,
        run: &Run<'_>,
        code: &str,
        now: &str,
    ) -> Result<Option<GuildLaunchUse>, GuildLaunchStartError> {
        let refused = GuildLaunchUse::refused(share, grant, run.use_key, code, now);
        Ok(Some(self.uses.refuse(&refused).await?))
    }

    /// Whether a stop recorded against the use of `envelope`'s command
    /// keeps that command from starting or going on. A stop that leaves a
    /// begun turn alone holds back only a command still waiting.
    async fn withheld(
        &self,
        grant: &GuildLaunchGrant,
        envelope: &AgentCommandEnvelope,
    ) -> Result<bool, GuildShareError> {
        let open = self.uses.open(&grant.share_id).await?;
        let Some(open) = open.filter(|open| open.command_id.as_ref() == Some(&envelope.command_id))
        else {
            return Ok(false);
        };
        let mark = self.marks.get(&open.use_id).await?;
        Ok(crate::rules::guild_gate_stop(
            mark.and_then(|mark| mark.stop)
                .map(|stop| stop.reason.interrupts()),
            open.state == GuildLaunchUseState::Admitted,
        ))
    }

    /// Whether a command admitted under a grant may still be started,
    /// judged from the records as they stand. It reads and counts nothing:
    /// the start itself is taken, and counted, where the turn begins.
    /// `Revoked` is final for the command; `Unavailable` means ask again.
    async fn standing(
        &self,
        envelope: &AgentCommandEnvelope,
    ) -> Result<GuildLaunchGrant, CommandAuthorizationError> {
        use CommandAuthorizationError::{Revoked, Unavailable};
        let limits: GuildLaunchLimits = self.policy.limits().ok_or(Revoked)?;
        let id = envelope.guild_launch_grant().ok_or(Revoked)?;
        let grant = self
            .grants
            .get(&GuildLaunchGrantId(id.to_owned()))
            .await
            .map_err(|_| Unavailable)?
            .ok_or(Revoked)?;
        if !grant.admits(envelope) {
            return Err(Revoked);
        }
        let resolution = self
            .shares
            .resolve(&grant.share_id)
            .await
            .map_err(|_| Unavailable)?
            .ok_or(Revoked)?;
        let now = self.grants.now().await.map_err(|_| Unavailable)?;
        grant
            .started(&resolution.share, &now, &limits)
            .map_err(|_| Revoked)?;
        let withheld = self
            .withheld(&grant, envelope)
            .await
            .map_err(|_| Unavailable)?;
        crate::rules::guild_standing_refusal(
            withheld,
            resolution.handover_pending,
            Revoked,
            Unavailable,
        )?;
        Ok(grant)
    }

    pub(super) async fn authorize(
        &self,
        access: &ResourceAccessService,
        envelope: &AgentCommandEnvelope,
    ) -> Result<
        layer2_core::sandbox::agent_io::CommandExecutionAuthorization,
        ResourceCommandAuthorizationError,
    > {
        let grant = self.standing(envelope).await?;
        Ok(access
            .authorize_guild_grant_execution(&grant, envelope)
            .await?)
    }

    pub(super) async fn authorize_queued(
        &self,
        access: &ResourceAccessService,
        command: &AdmittedAgentCommand,
    ) -> Result<QueuedCommandAuthorization, ResourceCommandAuthorizationError> {
        let envelope = &command.receipt.envelope;
        let grant = if envelope.command == AgentCommand::Interrupt {
            self.stopping(command).await?
        } else {
            self.standing(envelope).await?
        };
        Ok(access.authorize_queued_guild_grant(&grant, command).await?)
    }

    pub(super) async fn authorize_revival(
        &self,
        access: &ResourceAccessService,
        command: &AdmittedAgentCommand,
    ) -> Result<
        Arc<layer2_core::sandbox::agent_io::CommandRevivalAuthorization>,
        ResourceCommandAuthorizationError,
    > {
        let grant = self.standing(&command.receipt.envelope).await?;
        Ok(access
            .authorize_guild_grant_revival(&grant, command)
            .await?)
    }
}

/// What a share and its grant allow a run.
enum Judged {
    /// A start can be taken under the grant. The reason, if any, is why to
    /// come back later: today's starts are used up.
    Admissible(GuildLaunchGrant, Option<GuildLaunchStartError>),
    /// None can be taken, for good: the reason, and the grant if there is one.
    Refused(Option<GuildLaunchGrant>, &'static str),
}

struct Run<'a> {
    share_id: &'a GuildShareId,
    guild_workspace_id: &'a str,
    use_key: &'a str,
    text: &'a str,
    fingerprint: &'a str,
    limits: &'a GuildLaunchLimits,
}

/// `Ok` when the refusal may come from a record that changed after it was
/// judged; the caller then judges again.
fn reservation_refused(error: CommandAdmissionError) -> Result<(), GuildLaunchStartError> {
    use CommandLedgerError as Ledger;
    match error {
        CommandAdmissionError::Ledger(
            Ledger::NotAdmissible | Ledger::Conflict | Ledger::KnownAborted | Ledger::NotFound,
        )
        | CommandAdmissionError::Access(
            ResourceAccessError::AccountDeletionInProgress
            | ResourceAccessError::Access(AccessError::NotFound),
        ) => Ok(()),
        CommandAdmissionError::Ledger(Ledger::IdempotencyConflict) => {
            Err(GuildLaunchStartError::KeyConflict)
        }
        CommandAdmissionError::Ledger(Ledger::Invalid) => {
            Err(GuildLaunchStartError::Invalid("invalid message"))
        }
        CommandAdmissionError::Ledger(Ledger::Unavailable | Ledger::Corrupt)
        | CommandAdmissionError::Access(_)
        | CommandAdmissionError::Authority(_)
        | CommandAdmissionError::ModelMismatch => Err(GuildLaunchStartError::Unavailable),
        CommandAdmissionError::Ledger(_) | CommandAdmissionError::Input(_) => {
            Err(GuildLaunchStartError::AgentUnavailable)
        }
    }
}
