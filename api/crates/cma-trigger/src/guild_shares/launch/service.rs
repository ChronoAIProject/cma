use super::{
    GuildLaunchAccess, GuildLaunchEndReason, GuildLaunchError, GuildLaunchGrant,
    GuildLaunchGrantId, GuildLaunchGrantInsert, GuildLaunchGrantState, GuildLaunchGrantStore,
    GuildLaunchLimits, GuildLaunchUsage, GuildLaunchUse, GuildLaunchUseId, GuildLaunchUseStore,
    Instant,
};
use crate::guild_shares::{
    GuildShare, GuildShareError, GuildShareId, GuildShareService, GuildShareState,
};
use layer2_core::{account_deletion::AccountStanding, account_presence::AccountPresence, Caller};
use std::{num::NonZeroU32, sync::Arc};

const MAX_PAGE: usize = 100;
const MAX_KEY_BYTES: usize = 255;

/// Deployment settings every grant is checked against as they stand now.
/// None of them is copied into a grant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct GuildLaunchPolicy {
    /// Off: no grant is given. Reading and ending grants stay available.
    pub enabled: bool,
    /// Starts allowed per grant in one UTC day.
    pub daily_limit: Option<NonZeroU32>,
    /// Starts allowed over the life of one grant.
    pub total_limit: Option<NonZeroU32>,
}

impl GuildLaunchPolicy {
    /// `None` while launches are off or either limit is unconfigured: then
    /// nothing may start.
    // Open proof obligation — guild_policy_limits proves the exact joint limits and refusals; NonZeroU32 record construction and optional output projection remain open.
    pub fn limits(&self) -> Option<GuildLaunchLimits> {
        crate::rules::guild_policy_limits(self.enabled, self.daily_limit, self.total_limit)
            .ok()
            .map(|(daily, total)| GuildLaunchLimits { daily, total })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuildLaunchGrantRequest {
    /// The share version the owner is deciding on.
    pub expected_version: u64,
    pub access: String,
    pub expires_at: String,
}

/// A grant with its run counts as an owner reads them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuildLaunchGrantView {
    pub grant: GuildLaunchGrant,
    pub usage: GuildLaunchUsage,
}

pub struct GuildLaunchGrantService {
    shares: Arc<GuildShareService>,
    store: Arc<dyn GuildLaunchGrantStore>,
    uses: Arc<dyn GuildLaunchUseStore>,
    standing: Arc<dyn AccountStanding>,
    presence: Arc<dyn AccountPresence>,
    policy: GuildLaunchPolicy,
}

impl GuildLaunchGrantService {
    /// `presence` is asked about the owner before a grant is given.
    // formal: no decision — Store the supplied fields and service references.
    pub fn new(
        shares: Arc<GuildShareService>,
        store: Arc<dyn GuildLaunchGrantStore>,
        uses: Arc<dyn GuildLaunchUseStore>,
        standing: Arc<dyn AccountStanding>,
        presence: Arc<dyn AccountPresence>,
        policy: GuildLaunchPolicy,
    ) -> Self {
        Self {
            shares,
            store,
            uses,
            standing,
            presence,
            policy,
        }
    }

    /// Returns the grant and whether this call created it. A repeated request
    /// key returns the grant it created as it stands, ended or not, and never
    /// gives a new one.
    pub async fn grant(
        &self,
        caller: &Caller,
        share_id: &GuildShareId,
        request: &GuildLaunchGrantRequest,
        request_key: &str,
    ) -> Result<(GuildLaunchGrantView, bool), GuildLaunchError> {
        let share = self.shares.get(caller, share_id).await?;
        if request_key.is_empty() || request_key.len() > MAX_KEY_BYTES {
            return Err(GuildLaunchError::Invalid("invalid request key"));
        }
        self.shares
            .check_grant_origin(&caller.subject, &share.current_agent_id)
            .await?;
        let key = layer2_core::document_artifacts::digest(request_key.as_bytes());
        let now = self.now().await?;
        if let Some(existing) = self.store.for_key(share_id, &key).await? {
            return Ok((self.read(caller, &share, existing, &now).await?, false));
        }
        use crate::rules::GuildPolicyRefusal;
        crate::rules::guild_policy_limits(
            self.policy.enabled,
            self.policy.daily_limit,
            self.policy.total_limit,
        )
        .map_err(|error| match error {
            GuildPolicyRefusal::Disabled => GuildLaunchError::Disabled,
            GuildPolicyRefusal::LimitsUnconfigured => GuildLaunchError::LimitsUnconfigured,
        })?;
        if self
            .standing
            .erasing(&caller.subject)
            .await
            .map_err(|_| GuildShareError::Unavailable)?
        {
            return Err(GuildShareError::AccountDeletionInProgress.into());
        }
        if request.access != GuildLaunchAccess::Owner.as_str() {
            return Err(GuildLaunchError::Invalid("access must be owner"));
        }
        let grant = GuildLaunchGrant::new(&share, key, &now, &request.expires_at)?;
        match share.state {
            GuildShareState::Active => {}
            GuildShareState::Cancelled => return Err(GuildShareError::StateConflict.into()),
            GuildShareState::Closed => return Err(GuildShareError::Closed.into()),
        }
        if share.mapping_version != request.expected_version {
            return Err(GuildShareError::VersionConflict.into());
        }
        if let Some(active) = self.store.active(share_id).await? {
            let active = self.settled(caller, &share, active, &now).await?;
            if active.key_sha256 == grant.key_sha256 {
                // An earlier attempt of this same request landed first.
                return Ok((self.view(active, &now), false));
            }
            if active.state == GuildLaunchGrantState::Active {
                return Err(GuildLaunchError::GrantActive);
            }
        }
        let grant = self.witnessed(grant).await?;
        match self.store.insert(&grant).await? {
            GuildLaunchGrantInsert::Inserted => Ok((self.view(grant, &now), true)),
            GuildLaunchGrantInsert::ActiveExists => Err(GuildLaunchError::GrantActive),
            GuildLaunchGrantInsert::KeyUsed => {
                let existing = self
                    .store
                    .for_key(share_id, &grant.key_sha256)
                    .await?
                    .ok_or(GuildShareError::Unavailable)?;
                Ok((self.read(caller, &share, existing, &now).await?, false))
            }
        }
    }

    /// Ends the grant at the owner's request. It has no precondition, and
    /// repeating it returns the grant as it stands.
    pub async fn revoke(
        &self,
        caller: &Caller,
        share_id: &GuildShareId,
        grant_id: &GuildLaunchGrantId,
    ) -> Result<GuildLaunchGrantView, GuildLaunchError> {
        let share = self.shares.get(caller, share_id).await?;
        let grant = self.owned(&share, grant_id).await?;
        let now = self.now().await?;
        let mut grant = self.settled(caller, &share, grant, &now).await?;
        if grant.state == GuildLaunchGrantState::Active {
            grant = self
                .store
                .end(grant_id, GuildLaunchEndReason::Revoked)
                .await?
                .ok_or(GuildLaunchError::GrantNotFound)?;
        }
        Ok(self.view(grant, &now))
    }

    /// Every grant of the share, newest first, ended ones included. A page
    /// request is refused like one for the shares themselves.
    pub async fn list(
        &self,
        caller: &Caller,
        share_id: &GuildShareId,
        after: Option<&GuildLaunchGrantId>,
        limit: usize,
    ) -> Result<Vec<GuildLaunchGrantView>, GuildLaunchError> {
        let share = self.shares.get(caller, share_id).await?;
        if !(1..=MAX_PAGE).contains(&limit) {
            return Err(GuildShareError::Invalid("limit must be between 1 and 100").into());
        }
        let after = match after {
            Some(id) => match self.owned(&share, id).await {
                Ok(grant) => Some(grant),
                Err(GuildLaunchError::GrantNotFound) => {
                    return Err(GuildShareError::Invalid("unknown cursor").into());
                }
                Err(error) => return Err(error),
            },
            None => None,
        };
        let now = self.now().await?;
        let mut grants = Vec::new();
        for grant in self.store.list(share_id, after.as_ref(), limit).await? {
            grants.push(self.read(caller, &share, grant, &now).await?);
        }
        Ok(grants)
    }

    /// The run keys Guild presented under one grant, in the order of their
    /// ids, with what became of each. They are read as recorded: a use
    /// whose turn has just finished shows it once the ending rounds settle it.
    pub async fn uses(
        &self,
        caller: &Caller,
        share_id: &GuildShareId,
        grant_id: &GuildLaunchGrantId,
        after: Option<&GuildLaunchUseId>,
        limit: usize,
    ) -> Result<Vec<GuildLaunchUse>, GuildLaunchError> {
        let share = self.shares.get(caller, share_id).await?;
        if !(1..=MAX_PAGE).contains(&limit) {
            return Err(GuildShareError::Invalid("limit must be between 1 and 100").into());
        }
        let grant = self.owned(&share, grant_id).await?;
        Ok(self.uses.list(&grant.grant_id, after, limit).await?)
    }

    async fn now(&self) -> Result<Instant, GuildLaunchError> {
        Instant::parse(self.store.now().await?).ok_or(GuildShareError::Unavailable.into())
    }

    /// Asks the source of identities about the owner, last of all and
    /// before the grant is written, and keeps with the grant when it says
    /// their account was last disabled. A later answer that names another
    /// time shows the account was disabled in between, also when that
    /// happened between this question and the write.
    ///
    /// No grant is given for an owner the source does not answer for, or
    /// says cannot sign in.
    async fn witnessed(
        &self,
        grant: GuildLaunchGrant,
    ) -> Result<GuildLaunchGrant, GuildLaunchError> {
        let owner = std::slice::from_ref(&grant.owner);
        let answers = self.presence.present(owner).await;
        match answers.as_deref() {
            Ok([seen]) if seen.present => Ok(GuildLaunchGrant {
                owner_last_disabled_ms: seen.last_disabled_ms,
                ..grant
            }),
            Ok([_]) => Err(GuildShareError::Forbidden.into()),
            _ => Err(GuildShareError::Unavailable.into()),
        }
    }

    async fn owned(
        &self,
        share: &GuildShare,
        id: &GuildLaunchGrantId,
    ) -> Result<GuildLaunchGrant, GuildLaunchError> {
        self.store
            .get(id)
            .await?
            .filter(|grant| grant.share_id == share.share_id && grant.owner == share.owner)
            .ok_or(GuildLaunchError::GrantNotFound)
    }

    async fn read(
        &self,
        caller: &Caller,
        share: &GuildShare,
        grant: GuildLaunchGrant,
        now: &Instant,
    ) -> Result<GuildLaunchGrantView, GuildLaunchError> {
        let grant = self.settled(caller, share, grant, now).await?;
        Ok(self.view(grant, now))
    }

    /// Ends an active grant that has expired or no longer matches its share,
    /// so that no reader takes it for usable and a new one can be given.
    /// `share` is the caller's share as this call first read it.
    async fn settled(
        &self,
        caller: &Caller,
        share: &GuildShare,
        grant: GuildLaunchGrant,
        now: &Instant,
    ) -> Result<GuildLaunchGrant, GuildLaunchError> {
        let reason = if grant.state != GuildLaunchGrantState::Active {
            return Ok(grant);
        } else if grant.expired(now) {
            GuildLaunchEndReason::Expired
        } else if self.covered(caller, share, &grant).await? {
            return Ok(grant);
        } else {
            GuildLaunchEndReason::ShareChanged
        };
        Ok(self
            .store
            .end(&grant.grant_id, reason)
            .await?
            .ok_or(GuildShareError::Unavailable)?)
    }

    /// Whether the share still stands as `grant` was bound to it. A share
    /// read before the grant was given says nothing about that grant, so a
    /// grant bound to a later version is judged by the share read again.
    async fn covered(
        &self,
        caller: &Caller,
        share: &GuildShare,
        grant: &GuildLaunchGrant,
    ) -> Result<bool, GuildLaunchError> {
        if !crate::rules::guild_share_needs_refresh(
            share.mapping_version,
            Some(grant.mapping_version),
        ) {
            return Ok(grant.covers(share));
        }
        let current = self.shares.get(caller, &share.share_id).await?;
        Ok(grant.covers(&current))
    }

    fn view(&self, grant: GuildLaunchGrant, now: &Instant) -> GuildLaunchGrantView {
        let limit = |limit: Option<NonZeroU32>| limit.map(NonZeroU32::get);
        let usage = grant.usage(
            limit(self.policy.daily_limit),
            limit(self.policy.total_limit),
            now,
        );
        GuildLaunchGrantView { grant, usage }
    }
}
