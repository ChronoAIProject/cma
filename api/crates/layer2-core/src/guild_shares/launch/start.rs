//! The rule every start under a grant is taken by, and what a command must
//! look like to have been admitted under one.
use super::{
    model::Instant, GuildLaunchGrant, GuildLaunchPolicy, GuildLaunchUse, GuildLaunchUseId,
};
use crate::{
    guild_shares::GuildShare,
    sandbox::agent_io::{
        AgentActor, AgentAuthorizationRevision, AgentCommand, AgentCommandEnvelope, AgentContent,
        AgentInputOrder, AgentOwner, AgentSourceKind, CommandReservation,
        GUILD_LAUNCH_AUTHORITY_PREFIX,
    },
};
use std::num::NonZeroU32;

const POLICY_REVISION: u64 = 1;

/// The limits a start is counted against: the configured values at the
/// moment it is taken, never values remembered from an earlier one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GuildLaunchLimits {
    pub daily: NonZeroU32,
    pub total: NonZeroU32,
}

impl GuildLaunchPolicy {
    /// `None` while launches are off or either limit is unconfigured: then
    /// nothing may start.
    pub fn limits(&self) -> Option<GuildLaunchLimits> {
        self.enabled
            .then_some(())
            .and(self.daily_limit)
            .zip(self.total_limit)
            .map(|(daily, total)| GuildLaunchLimits { daily, total })
    }
}

/// Why a grant cannot take another start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GuildLaunchStartRefusal {
    /// The grant has ended, or no longer speaks for the share as it stands.
    NotCovered,
    Expired,
    TotalLimitReached,
    /// Lifts at `retry_at`, the next 00:00 UTC.
    DailyLimitReached {
        retry_at: String,
    },
}

/// What the command store must prove and record in the transaction that
/// admits one launch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuildLaunchAdmission {
    /// The grant as the caller read it. The store reads it again.
    pub grant: GuildLaunchGrant,
    pub use_id: GuildLaunchUseId,
    /// Guild's own key for the run. One key starts at most one turn.
    pub use_key: String,
}

impl GuildLaunchAdmission {
    /// The use recorded with `request`'s command, or `None` when `request`
    /// is not a command this grant admits.
    pub fn admitted(&self, request: &CommandReservation) -> Option<GuildLaunchUse> {
        let response = request.response_id.clone()?;
        (self.grant.admits(&request.envelope) && request.binding.is_none()).then(|| {
            GuildLaunchUse::admitted(
                self.use_id.clone(),
                &self.grant,
                &self.use_key,
                request.envelope.command_id.clone(),
                response,
                &request.admitted_at,
            )
        })
    }
}

impl GuildLaunchGrant {
    /// The authority recorded on every command admitted under this grant.
    /// The grant id is part of it, so commands of an earlier grant and of
    /// this one never answer for each other.
    pub fn command_authority(&self) -> AgentAuthorizationRevision {
        AgentAuthorizationRevision {
            authority_id: format!("{GUILD_LAUNCH_AUTHORITY_PREFIX}{}", self.grant_id),
            policy_revision: POLICY_REVISION,
            grant_revision: Some(self.mapping_version),
            replay_principal: None,
        }
    }

    /// Whether `envelope` carries this grant's authority, for the bound
    /// Agent and in the owner's name, with no continuation.
    pub(super) fn speaks_in(&self, envelope: &AgentCommandEnvelope) -> bool {
        envelope.authorization == self.command_authority()
            && envelope.agent_id == self.agent_id
            && envelope.owner
                == (AgentOwner::Person {
                    subject: self.owner.clone(),
                })
            && envelope.actor
                == (AgentActor::Api {
                    subject: self.owner.clone(),
                    delegation_id: None,
                })
            && envelope.source.kind == AgentSourceKind::Api
            && envelope.continuation.is_none()
    }

    /// Whether `envelope` is the one kind of command this grant admits: a
    /// plain text message appended to the bound Agent's queue in the owner's
    /// name. Nothing with priority, a target turn or a continuation.
    pub fn admits(&self, envelope: &AgentCommandEnvelope) -> bool {
        self.speaks_in(envelope)
            && matches!(&envelope.command, AgentCommand::Message { input, order: AgentInputOrder::Append, metadata }
                if metadata.is_empty()
                    && input.task_acceptance.is_none()
                    && input.content.iter().all(|item| matches!(item, AgentContent::Text { .. })))
    }

    /// Whether work may still be admitted under this grant at `now`, the
    /// store's clock: it covers the share as it stands and has not expired.
    pub fn open_at(&self, share: &GuildShare, now: &str) -> bool {
        Instant::parse(now.to_owned()).is_some_and(|now| self.covers(share) && !self.expired(&now))
    }

    /// The grant after one more start at `now`, the store's clock. A start
    /// is counted in the UTC day it is taken; a new day begins at one.
    pub fn started(
        &self,
        share: &GuildShare,
        now: &str,
        limits: &GuildLaunchLimits,
    ) -> Result<Self, GuildLaunchStartRefusal> {
        let now = Instant::parse(now.to_owned()).ok_or(GuildLaunchStartRefusal::NotCovered)?;
        if !self.covers(share) {
            return Err(GuildLaunchStartRefusal::NotCovered);
        }
        if self.expired(&now) {
            return Err(GuildLaunchStartRefusal::Expired);
        }
        if self.used_total >= u64::from(limits.total.get()) {
            return Err(GuildLaunchStartRefusal::TotalLimitReached);
        }
        let usage = self.usage(None, None, &now);
        if usage.used_today >= u64::from(limits.daily.get()) {
            return Err(GuildLaunchStartRefusal::DailyLimitReached {
                retry_at: usage.resets_at,
            });
        }
        let mut next = self.clone();
        next.used_total += 1;
        next.used_today = usage.used_today + 1;
        next.usage_day = usage.usage_day;
        Ok(next)
    }
}
