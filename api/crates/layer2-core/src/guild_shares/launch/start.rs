//! The rule every start under a grant is taken by, and what a command must
//! look like to have been admitted under one.
use super::{model::Instant, GuildLaunchGrant, GuildLaunchUse, GuildLaunchUseId};
use crate::{
    guild_shares::GuildShare,
    sandbox::agent_io::{
        AgentActor, AgentAuthorizationRevision, AgentCommand, AgentCommandEnvelope, AgentContent,
        AgentInputOrder, AgentOwner, AgentSourceKind, CommandReservation,
        GUILD_LAUNCH_AUTHORITY_PREFIX,
    },
};
use std::num::NonZeroU32;

use super::grant_rules::POLICY_REVISION;

/// The limits a start is counted against: the configured values at the
/// moment it is taken, never values remembered from an earlier one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GuildLaunchLimits {
    pub daily: NonZeroU32,
    pub total: NonZeroU32,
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
        use super::grant_rules::{command_binding, CommandEvidence, CommandGrant};
        let person_owner = match &envelope.owner {
            AgentOwner::Person { subject } => Some(subject.as_str()),
            AgentOwner::Organization { .. } => None,
        };
        let direct_api_actor = match &envelope.actor {
            AgentActor::Api {
                subject,
                delegation_id: None,
            } => Some(subject.as_str()),
            _ => None,
        };
        command_binding(
            CommandGrant {
                id: self.grant_id.as_str(),
                agent: self.agent_id.as_str(),
                owner: self.owner.as_str(),
                mapping_version: self.mapping_version,
            },
            CommandEvidence {
                grant_id: envelope.guild_launch_grant(),
                agent: envelope.agent_id.as_str(),
                person_owner,
                direct_api_actor,
                policy_revision: envelope.authorization.policy_revision,
                grant_revision: envelope.authorization.grant_revision,
                replay_principal_present: envelope.authorization.replay_principal.is_some(),
                api_source: envelope.source.kind == AgentSourceKind::Api,
                continuation_present: envelope.continuation.is_some(),
            },
        )
    }

    /// Whether this grant's authority permits an interrupt envelope.
    /// The matching started turn and recorded stop are checked by the service.
    pub fn interrupts(&self, envelope: &AgentCommandEnvelope) -> bool {
        self.speaks_in(envelope) && envelope.command == AgentCommand::Interrupt
    }

    /// Whether `envelope` is the one kind of command this grant admits: a
    /// plain text message appended to the bound Agent's queue in the owner's
    /// name. Nothing with priority, a target turn or a continuation.
    pub fn admits(&self, envelope: &AgentCommandEnvelope) -> bool {
        if !self.speaks_in(envelope) {
            return false;
        }
        let AgentCommand::Message {
            input,
            order,
            metadata,
        } = &envelope.command
        else {
            return false;
        };
        super::grant_rules::grant_message(
            *order == AgentInputOrder::Append,
            metadata.is_empty(),
            input.task_acceptance.is_some(),
            input
                .content
                .iter()
                .all(|item| matches!(item, AgentContent::Text { .. })),
        )
    }

    /// Whether work may still be admitted under this grant at `now`, the
    /// store's clock: it covers the share as it stands and has not expired.
    pub fn open_at(&self, share: &GuildShare, now: &str) -> bool {
        Instant::parse(now.to_owned()).is_some_and(|now| self.covers(share) && !self.expired(&now))
    }

    /// The grant after one more start at `now`, the store's clock. A start
    /// is counted in the UTC day it is taken; a new day begins at one.
    // Open proof obligation — The grant rules prove identity, refusal order and counters. Exact RFC3339 projection and retained record update remain open.
    pub fn started(
        &self,
        share: &GuildShare,
        now: &str,
        limits: &GuildLaunchLimits,
    ) -> Result<Self, GuildLaunchStartRefusal> {
        let now = Instant::parse(now.to_owned()).ok_or(GuildLaunchStartRefusal::NotCovered)?;
        use super::grant_rules::{count_start, start_gate, CountStart, StartGate};
        match start_gate(
            self.covers(share),
            self.expired(&now),
            self.used_total,
            limits.total.get(),
        ) {
            StartGate::NotCovered => return Err(GuildLaunchStartRefusal::NotCovered),
            StartGate::Expired => return Err(GuildLaunchStartRefusal::Expired),
            StartGate::TotalLimitReached => return Err(GuildLaunchStartRefusal::TotalLimitReached),
            StartGate::Continue => {}
        }
        let usage = self.usage(None, None, &now);
        let (total, daily) = match count_start(
            self.used_total,
            usage.used_today,
            limits.total.get(),
            limits.daily.get(),
        ) {
            CountStart::DailyLimitReached => {
                return Err(GuildLaunchStartRefusal::DailyLimitReached {
                    retry_at: usage.resets_at,
                });
            }
            CountStart::Counted { total, daily } => (total, daily),
        };
        let mut next = self.clone();
        next.used_total = total;
        next.used_today = daily;
        next.usage_day = usage.usage_day;
        Ok(next)
    }
}
