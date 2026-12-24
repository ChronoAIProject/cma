//! Starting a shared Agent for Guild under its owner's grant: taking one
//! run key into the Agent's own command queue, and judging again, from the
//! records alone, a command that waits there.
use super::{
    valid_use_key, GuildLaunchAdmission, GuildLaunchGrant, GuildLaunchGrantId,
    GuildLaunchGrantStore, GuildLaunchLimits, GuildLaunchPolicy, GuildLaunchStartRefusal,
    GuildLaunchUse, GuildLaunchUseId, GuildLaunchUseStore,
};
use crate::{
    account_deletion::AccountStanding,
    guild_shares::{GuildShare, GuildShareError, GuildShareId, GuildShareService, GuildShareState},
    resource_access::{AccessError, ResourceAccessError, ResourceAccessService},
    sandbox::agent_io::{
        AdmittedAgentCommand, AgentCommand, AgentCommandEnvelope, AgentCommandService,
        AgentCommandStore, CommandAdmissionError, CommandAuthorizationError, CommandLedgerError,
        QueuedCommandAuthorization, ResourceCommandAuthorizationError,
    },
};
use std::sync::Arc;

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
            Self::Unavailable => "guild_share_unavailable",
        }
    }
}

impl From<GuildShareError> for GuildLaunchStartError {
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
}

pub struct GuildLaunchService {
    pub(super) shares: Arc<GuildShareService>,
    pub(super) grants: Arc<dyn GuildLaunchGrantStore>,
    pub(super) uses: Arc<dyn GuildLaunchUseStore>,
    standing: Arc<dyn AccountStanding>,
    pub(super) commands: Arc<AgentCommandService>,
    pub(super) ledger: Arc<dyn AgentCommandStore>,
    pub(super) policy: GuildLaunchPolicy,
}

impl GuildLaunchService {
    pub fn new(
        shares: Arc<GuildShareService>,
        grants: Arc<dyn GuildLaunchGrantStore>,
        uses: Arc<dyn GuildLaunchUseStore>,
        standing: Arc<dyn AccountStanding>,
        commands: Arc<AgentCommandService>,
        ledger: Arc<dyn AgentCommandStore>,
        policy: GuildLaunchPolicy,
    ) -> Self {
        Self {
            shares,
            grants,
            uses,
            standing,
            commands,
            ledger,
            policy,
        }
    }

    /// Takes one run of Guild's into the shared Agent's queue as a plain
    /// message. Only the text comes from Guild: the Agent, its settings and
    /// its permissions are the owner's, as the grant binds them.
    ///
    /// The returned record is the answer `use_key` has from now on. A
    /// `refused` one is final. An error recorded nothing.
    pub async fn admit(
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
        let limits = match self.policy.limits() {
            Some(limits) => limits,
            None if self.policy.enabled => return Err(GuildLaunchStartError::LimitsUnconfigured),
            None => return Err(GuildLaunchStartError::Disabled),
        };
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
        let mut share = resolution.share;
        let mut handover_pending = resolution.handover_pending;
        let grant = self.grants.active(run.share_id).await?;
        if grant
            .as_ref()
            .is_some_and(|grant| grant.mapping_version > share.mapping_version)
        {
            // The share was read before this grant was given, so it says
            // nothing about the grant. Judge the grant by the share read again.
            let current = self
                .shares
                .resolve(run.share_id)
                .await?
                .ok_or(GuildLaunchStartError::ShareNotFound)?;
            share = current.share;
            handover_pending = current.handover_pending;
        }
        let now = self.grants.now().await?;
        let (grant, wait) = match self.judge(run, &share, grant, &now) {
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

    fn judge(
        &self,
        run: &Run<'_>,
        share: &GuildShare,
        grant: Option<GuildLaunchGrant>,
        now: &str,
    ) -> Judged {
        if share.guild_workspace_id != run.guild_workspace_id {
            return Judged::Refused(grant, refusal::WORKSPACE_MISMATCH);
        }
        if share.state != GuildShareState::Active {
            return Judged::Refused(grant, refusal::SHARE_NOT_ACTIVE);
        }
        let Some(grant) = grant else {
            return Judged::Refused(None, refusal::NOT_GRANTED);
        };
        match grant.started(share, now, run.limits) {
            Ok(_) => Judged::Admissible(grant, None),
            Err(GuildLaunchStartRefusal::DailyLimitReached { retry_at }) => Judged::Admissible(
                grant,
                Some(GuildLaunchStartError::DailyLimitReached { retry_at }),
            ),
            Err(GuildLaunchStartRefusal::NotCovered) => {
                Judged::Refused(Some(grant), refusal::GRANT_MISMATCH)
            }
            Err(GuildLaunchStartRefusal::Expired) => {
                Judged::Refused(Some(grant), refusal::GRANT_EXPIRED)
            }
            Err(GuildLaunchStartRefusal::TotalLimitReached) => {
                Judged::Refused(Some(grant), refusal::TOTAL_LIMIT_REACHED)
            }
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

    /// The record a key already has, brought up to date with its command.
    async fn answer(
        &self,
        record: GuildLaunchUse,
        fingerprint: &str,
    ) -> Result<GuildLaunchUse, GuildLaunchStartError> {
        let Some(command) = self.command(&record).await? else {
            return Ok(record);
        };
        if command.receipt.envelope.request_fingerprint != fingerprint {
            return Err(GuildLaunchStartError::KeyConflict);
        }
        let now = self.grants.now().await?;
        self.settled(record, &command, &now).await
    }

    /// The record brought up to date with its command: settled once the
    /// command has finished, unchanged while it has not.
    pub(super) async fn settle(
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
        if resolution.handover_pending {
            return Err(Unavailable);
        }
        Ok(grant)
    }

    pub(super) async fn authorize(
        &self,
        access: &ResourceAccessService,
        envelope: &AgentCommandEnvelope,
    ) -> Result<
        crate::sandbox::agent_io::CommandExecutionAuthorization,
        ResourceCommandAuthorizationError,
    > {
        let grant = self.standing(envelope).await?;
        Ok(access
            .authorize_guild_launch_execution(&grant.owner, envelope)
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
        Ok(access
            .authorize_queued_guild_launch(&grant.owner, command)
            .await?)
    }

    pub(super) async fn authorize_revival(
        &self,
        access: &ResourceAccessService,
        command: &AdmittedAgentCommand,
    ) -> Result<
        Arc<crate::sandbox::agent_io::CommandRevivalAuthorization>,
        ResourceCommandAuthorizationError,
    > {
        let grant = self.standing(&command.receipt.envelope).await?;
        Ok(access
            .authorize_guild_launch_revival(&grant.owner, command)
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
