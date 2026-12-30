use super::{GuildLaunchError, GuildLaunchGrantId};
use crate::{
    account_presence::AccountAnswer,
    guild_shares::{valid_guild_workspace_id, GuildShare, GuildShareId, GuildShareState},
    AgentId, SubjectId,
};
use serde::{Deserialize, Serialize};
use std::time::{Duration, UNIX_EPOCH};

pub use super::grant_rules::MAX_GRANT_SECONDS;
const DAY_SECONDS: u64 = 86_400;

/// What the grant lets Guild act as. The owner's own Agent settings apply;
/// no wider or narrower access can be granted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GuildLaunchAccess {
    Owner,
}

impl GuildLaunchAccess {
    pub const fn as_str(self) -> &'static str {
        "owner"
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GuildLaunchGrantState {
    Active,
    /// Terminal. An ended grant never becomes active again.
    Ended,
}

impl GuildLaunchGrantState {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Ended => "ended",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GuildLaunchEndReason {
    Revoked,
    Expired,
    /// The share was cancelled, restored, closed or given another Agent.
    ShareChanged,
    /// Every start the grant allowed was taken and the last of them has
    /// finished. Nothing is stopped for this reason.
    Exhausted,
    /// The workspace took the shared Agent off its list, as it does when
    /// the owner leaves the workspace or is removed from it. The Agent is
    /// listed there again only under a grant given after that.
    RemovedFromWorkspace,
}

impl GuildLaunchEndReason {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Revoked => "revoked",
            Self::Expired => "expired",
            Self::ShareChanged => "share_changed",
            Self::Exhausted => "exhausted",
            Self::RemovedFromWorkspace => "removed_from_workspace",
        }
    }
}

/// How far the work that follows an ended grant has come.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GuildLaunchEndPhase {
    /// No new work starts. Work already started may still be stopping.
    Stopping,
    Done,
}

impl GuildLaunchEndPhase {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Stopping => "stopping",
            Self::Done => "done",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GuildLaunchEnd {
    pub reason: GuildLaunchEndReason,
    pub at: String,
    pub phase: GuildLaunchEndPhase,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GuildLaunchGrant {
    pub grant_id: GuildLaunchGrantId,
    pub owner: SubjectId,
    pub guild_workspace_id: String,
    pub share_id: GuildShareId,
    /// The Agent the share named when the owner decided.
    pub agent_id: AgentId,
    /// The share version the owner decided on. Any later version voids the grant.
    pub mapping_version: u64,
    pub access: GuildLaunchAccess,
    pub state: GuildLaunchGrantState,
    /// Present exactly when the grant has ended.
    pub end: Option<GuildLaunchEnd>,
    pub granted_at: String,
    pub expires_at: String,
    /// Starts taken under this grant. Never decreases.
    pub used_total: u64,
    /// The UTC day `used_today` counts, as `YYYY-MM-DD`.
    pub usage_day: String,
    pub used_today: u64,
    /// Advances whenever work is admitted under this grant.
    pub admission_fence: u64,
    /// Digest of the request key that created the grant.
    pub key_sha256: String,
    /// When the owner's account had last been disabled, as the source of
    /// identities named it just before the grant was given, in milliseconds
    /// since the Unix epoch. `None` when it named no such time, and for a
    /// grant given before this was kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner_last_disabled_ms: Option<i64>,
}

/// The run counts of a grant as they stand on the store's clock.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuildLaunchUsage {
    /// Current configuration. `None` means unconfigured: no work can start.
    pub daily_limit: Option<u32>,
    pub total_limit: Option<u32>,
    /// Starts taken during `usage_day`.
    pub used_today: u64,
    pub used_total: u64,
    /// The current UTC day. Days change at 00:00 UTC, in no local time zone.
    pub usage_day: String,
    /// The next 00:00 UTC, when `used_today` returns to zero.
    pub resets_at: String,
}

/// An instant read from the store's clock.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Instant {
    stamp: String,
    seconds: u64,
}

impl Instant {
    pub fn parse(stamp: String) -> Option<Self> {
        let seconds = crate::seconds_from_rfc3339(&stamp)?;
        Some(Self { stamp, seconds })
    }

    fn day(&self) -> &str {
        &self.stamp[..10]
    }

    fn next_day(&self) -> String {
        let next = (self.seconds / DAY_SECONDS + 1) * DAY_SECONDS;
        crate::rfc3339_at(UNIX_EPOCH + Duration::from_secs(next))
    }
}

impl GuildLaunchGrant {
    /// Binds a new grant to `share` as it stands. `expires_at` must lie after
    /// `now` and no more than thirty days ahead.
    pub fn new(
        share: &GuildShare,
        key_sha256: String,
        now: &Instant,
        expires_at: &str,
    ) -> Result<Self, GuildLaunchError> {
        use super::grant_rules::{grant_expiry, ExpiryGate};
        match grant_expiry(now.seconds, crate::seconds_from_rfc3339(expires_at)) {
            ExpiryGate::Unreadable => {
                return Err(GuildLaunchError::Invalid(
                    "expires_at must be in UTC, in whole seconds, exactly YYYY-MM-DDTHH:MM:SSZ",
                ))
            }
            ExpiryGate::NotFuture => {
                return Err(GuildLaunchError::Invalid(
                    "expires_at must be in the future",
                ))
            }
            ExpiryGate::TooFar => {
                return Err(GuildLaunchError::Invalid(
                    "expires_at must be within 30 days",
                ))
            }
            ExpiryGate::Valid => {}
        }
        Ok(Self {
            grant_id: GuildLaunchGrantId::generate(),
            owner: share.owner.clone(),
            guild_workspace_id: share.guild_workspace_id.clone(),
            share_id: share.share_id.clone(),
            agent_id: share.current_agent_id.clone(),
            mapping_version: share.mapping_version,
            access: GuildLaunchAccess::Owner,
            state: GuildLaunchGrantState::Active,
            end: None,
            granted_at: now.stamp.clone(),
            expires_at: expires_at.to_owned(),
            used_total: 0,
            usage_day: now.day().to_owned(),
            used_today: 0,
            admission_fence: 0,
            key_sha256,
            owner_last_disabled_ms: None,
        })
    }

    /// Whether the owner's account was disabled after the source of
    /// identities was asked for this grant, going by what it says now.
    ///
    /// Only a time it names now that is not the one kept with the grant
    /// says so. A source that names none says nothing: being disabled does
    /// not take such a time away, so its absence is the source's doing, an
    /// earlier version of it answering, and not the owner's.
    pub fn owner_disabled_since(&self, now: &AccountAnswer) -> bool {
        super::grant_rules::grant_disabled(self.owner_last_disabled_ms, now.last_disabled_ms)
    }

    pub fn validate(&self) -> Result<(), GuildLaunchError> {
        let granted = crate::seconds_from_rfc3339(&self.granted_at);
        let expires = crate::seconds_from_rfc3339(&self.expires_at);
        let lifetime = granted
            .zip(expires)
            .and_then(|(granted, expires)| expires.checked_sub(granted));
        let day = format!("{}T00:00:00Z", self.usage_day);
        let ended = self
            .end
            .as_ref()
            .is_none_or(|end| crate::seconds_from_rfc3339(&end.at).is_some());
        if !crate::document_artifacts::valid_id(self.grant_id.as_str(), "ggr_")
            || !crate::document_artifacts::valid_id(self.share_id.as_str(), "gsh_")
            || self.owner.as_str().is_empty()
            || !valid_guild_workspace_id(&self.guild_workspace_id)
            || self.agent_id.as_str().is_empty()
            || self.mapping_version == 0
            || !lifetime.is_some_and(|seconds| (1..=MAX_GRANT_SECONDS).contains(&seconds))
            || crate::seconds_from_rfc3339(&day).is_none()
            || self.used_today > self.used_total
            || (self.state == GuildLaunchGrantState::Active) != self.end.is_none()
            || !ended
            || self.key_sha256.len() != 64
            || !self.key_sha256.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err(GuildLaunchError::Invalid("invalid guild launch grant"));
        }
        Ok(())
    }

    /// Whether this grant still speaks for `share`: active, and bound to the
    /// same owner, workspace, share, Agent and version the share has now.
    pub fn covers(&self, share: &GuildShare) -> bool {
        self.state == GuildLaunchGrantState::Active && self.matches_share(share)
    }

    /// Exhaustion prevents another start. The last start may still have
    /// a question to deliver or a pause to record after its turn ends.
    // Open proof obligation — The grant rules prove active/exhausted state and exact share binding. RFC3339 and expiry projection remain open.
    pub fn covers_question_at(&self, share: &GuildShare, now: &str) -> bool {
        let allowed = super::grant_rules::question_state(
            self.state == GuildLaunchGrantState::Active,
            self.end
                .as_ref()
                .map(|end| end.reason == GuildLaunchEndReason::Exhausted),
        );
        allowed
            && self.matches_share(share)
            && Instant::parse(now.to_owned()).is_some_and(|now| !self.expired(&now))
    }

    fn matches_share(&self, share: &GuildShare) -> bool {
        use super::grant_rules::{binding_matches, GrantBinding};
        binding_matches(
            GrantBinding {
                owner: self.owner.as_str(),
                workspace: &self.guild_workspace_id,
                share: self.share_id.as_str(),
                agent: self.agent_id.as_str(),
                version: self.mapping_version,
            },
            GrantBinding {
                owner: share.owner.as_str(),
                workspace: &share.guild_workspace_id,
                share: share.share_id.as_str(),
                agent: share.current_agent_id.as_str(),
                version: share.mapping_version,
            },
            share.state == GuildShareState::Active,
        )
    }

    pub fn expired(&self, now: &Instant) -> bool {
        // Both stamps have one fixed shape, so they order as text.
        self.expires_at.as_str() <= now.stamp.as_str()
    }

    /// The grant as ended. An ended grant is returned unchanged.
    pub fn ended(&self, reason: GuildLaunchEndReason, at: String) -> Self {
        let mut next = self.clone();
        if next.state == GuildLaunchGrantState::Active {
            next.state = GuildLaunchGrantState::Ended;
            next.end = Some(GuildLaunchEnd {
                reason,
                at,
                phase: GuildLaunchEndPhase::Stopping,
            });
        }
        next
    }

    pub fn usage(
        &self,
        daily_limit: Option<u32>,
        total_limit: Option<u32>,
        now: &Instant,
    ) -> GuildLaunchUsage {
        GuildLaunchUsage {
            daily_limit,
            total_limit,
            used_today: super::grant_rules::usage_today(
                &self.usage_day,
                now.day(),
                self.used_today,
            ),
            used_total: self.used_total,
            usage_day: now.day().to_owned(),
            resets_at: now.next_day(),
        }
    }
}
