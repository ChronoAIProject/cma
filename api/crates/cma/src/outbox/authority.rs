//! Production authorities that qualify claimed Outbox debts from durable records.

use std::{collections::BTreeSet, sync::Arc};

use layer2_core::bots::{Bot, BotError};
use layer3_adapter::agent_sandbox::{NativePoolCleanup, NativePoolControl, NativePoolHomeOrigin};
use mongodb::bson::Document;

use super::{
    home::{HomeReleaseFailure, HomeRetirementAuthority, RecoveredHome},
    worker::{ChannelDebtAuthority, QualifiedChannelDebt, QualifiedChannelTarget},
};
use crate::{
    auth::{persistence::SecretValue, AuthState},
    gateway::unbind::{ConnectionCustody, UnbindFailure},
    store::outbox_debts::{
        AttemptError, ChannelRouteStore, ClaimToken, CleanupCheckpoint, DebtCandidate,
        HomeAllocationFence, HomeReleaseTarget, OutboxDebtStore, UnbindTarget, WriterError,
    },
};

mod dispatched_home;

/// Home release authority backed by the Sandbox record and the claimed debt row.
pub(crate) struct StoredHomeAuthority {
    store: OutboxDebtStore,
}

impl StoredHomeAuthority {
    pub(crate) fn new(store: OutboxDebtStore) -> Self {
        Self { store }
    }
}

#[async_trait::async_trait]
impl HomeRetirementAuthority for StoredHomeAuthority {
    async fn release_dispatched(
        &self,
        debt: &DebtCandidate,
        target: &crate::store::outbox_debts::DispatchedHome,
        storage: &dyn layer3_adapter::HomeVolumeStore,
        current: &(dyn Fn() -> bool + Send + Sync),
    ) -> Result<layer3_adapter::HomeFinalityReceipt, HomeReleaseFailure> {
        dispatched_home::release(&self.store, debt, target, storage, current).await
    }

    /// The producer wrote this debt in the same transaction that moved the exact
    /// owner's Sandbox to Failed or Retiring. Neither state, nor Retired, has a
    /// transition back to an allocating state, so the fence read here lasts.
    async fn fence_allocator(
        &self,
        debt: &DebtCandidate,
        target: &HomeReleaseTarget,
        effect: &str,
        current: &(dyn Fn() -> bool + Send + Sync),
    ) -> Result<(), HomeReleaseFailure> {
        if !current() {
            return Err(HomeReleaseFailure::CustodyLost);
        }
        if effect.is_empty() {
            return Err(HomeReleaseFailure::Permanent(AttemptError::InvalidPayload));
        }
        let home = match target {
            HomeReleaseTarget::Dispatched(home) => &home.request,
            HomeReleaseTarget::Confirmed(home) => &home.home,
            HomeReleaseTarget::Reservation(cleanup) => &cleanup.request.home,
        };
        if home.sandbox_id != debt.sandbox_id {
            return Err(HomeReleaseFailure::Permanent(
                AttemptError::AuthorityMismatch,
            ));
        }
        match self
            .store
            .home_allocation_fence(&debt.sandbox_id, &debt.owner_id)
            .await
        {
            Ok(HomeAllocationFence::Fenced) => {}
            // A Sandbox that may still allocate keeps its home. A missing row
            // supplies no owner proof. Both stay pending and visible.
            Ok(HomeAllocationFence::Open | HomeAllocationFence::Missing) => {
                return Err(HomeReleaseFailure::Retry(AttemptError::ProofUnavailable))
            }
            Err(_) => return Err(HomeReleaseFailure::Retry(AttemptError::Unavailable)),
        }
        if current() {
            Ok(())
        } else {
            Err(HomeReleaseFailure::CustodyLost)
        }
    }

    /// Historical migrated homes need a provider lookup of their retained
    /// bindings that no production path has proved. They stay pending.
    async fn recover_migrated(
        &self,
        _: &DebtCandidate,
        _: &Document,
    ) -> Result<RecoveredHome, HomeReleaseFailure> {
        Err(HomeReleaseFailure::Retry(AttemptError::ProofUnavailable))
    }

    async fn checkpoint_cleanup(
        &self,
        claim: &ClaimToken,
        effect: &str,
        prior: &NativePoolCleanup,
        observed: &NativePoolCleanup,
    ) -> Result<NativePoolCleanup, HomeReleaseFailure> {
        match self
            .store
            .checkpoint_home_cleanup(claim, effect, prior, observed)
            .await
        {
            Ok(CleanupCheckpoint::Durable(plan)) => Ok(*plan),
            Ok(CleanupCheckpoint::ClaimLost) => Err(HomeReleaseFailure::CustodyLost),
            Err(WriterError::Mongo(_)) => Err(HomeReleaseFailure::Retry(AttemptError::Unavailable)),
            Err(_) => Err(HomeReleaseFailure::Permanent(
                AttemptError::AuthorityMismatch,
            )),
        }
    }

    async fn observe_retirement_usage(
        &self,
        debt: &DebtCandidate,
        claim: &ClaimToken,
        pools: &dyn NativePoolControl,
        origin: &NativePoolHomeOrigin,
    ) -> Result<(), HomeReleaseFailure> {
        if debt.origin.is_none() {
            return Ok(());
        }
        let observed_ms = match self.store.server_time_ms().await {
            Ok(at) => at,
            Err(error) => {
                tracing::warn!(%error, "retirement usage observation clock unavailable");
                return Ok(());
            }
        };
        let (runtime_present, disk_present) = match pools.retirement_presence(origin).await {
            Ok(presence) => presence,
            Err(error) => {
                tracing::warn!(%error, "retirement resource presence unavailable");
                return Ok(());
            }
        };
        match self
            .store
            .retain_retirement_usage_observation(
                claim,
                origin,
                observed_ms,
                runtime_present,
                disk_present,
            )
            .await
        {
            Ok(true) => Ok(()),
            Ok(false) => Err(HomeReleaseFailure::CustodyLost),
            Err(error) => {
                tracing::warn!(%error, "retirement usage observation could not be retained");
                Ok(())
            }
        }
    }
}

/// The owner authority that the Bot's own effects use for its Gateway resources.
#[async_trait::async_trait]
pub(crate) trait ChannelGrants: Send + Sync {
    async fn route_grant(&self, bot: &Bot) -> Result<SecretValue, BotError>;
}

#[async_trait::async_trait]
impl ChannelGrants for AuthState {
    async fn route_grant(&self, bot: &Bot) -> Result<SecretValue, BotError> {
        self.bot_authority_token(bot).await
    }
}

/// Channel qualification backed by the Bot routes that the retirement seal captured.
pub(crate) struct StoredChannelAuthority {
    routes: ChannelRouteStore,
    grants: Arc<dyn ChannelGrants>,
}

impl StoredChannelAuthority {
    pub(crate) fn new(routes: ChannelRouteStore, grants: Arc<dyn ChannelGrants>) -> Self {
        Self { routes, grants }
    }
}

#[async_trait::async_trait]
impl ChannelDebtAuthority for StoredChannelAuthority {
    async fn qualify(
        &self,
        debt: &DebtCandidate,
        targets: &[UnbindTarget],
        after_version_conflict: bool,
    ) -> Result<QualifiedChannelDebt, UnbindFailure> {
        use UnbindFailure::{Permanent, Retry};

        if targets.is_empty() {
            return Err(Permanent(AttemptError::InvalidPayload));
        }
        let retiring: Vec<String> = targets
            .iter()
            .map(|target| target.binding_id.clone())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let mut authority: Option<Bot> = None;
        let mut qualified = Vec::with_capacity(targets.len());
        for target in targets {
            let route = self
                .routes
                .route(&debt.owner_id, target)
                .await
                .map_err(store_failure)?
                .ok_or(Retry(AttemptError::ProofUnavailable))?;
            match &authority {
                Some(first) if !same_authority(first, &route.bot) => {
                    return Err(Permanent(AttemptError::AuthorityMismatch));
                }
                Some(_) => {}
                None => authority = Some(route.bot.clone()),
            }
            let shared = self
                .routes
                .connection_shared(&debt.owner_id, &target.connection_ref, &retiring)
                .await
                .map_err(store_failure)?;
            qualified.push(QualifiedChannelTarget {
                original: target.clone(),
                connection: if shared {
                    ConnectionCustody::Shared
                } else {
                    ConnectionCustody::Exclusive
                },
                requalified: (after_version_conflict && route.current.version > target.version)
                    .then_some(route.current),
            });
        }
        let bot = authority.ok_or(Permanent(AttemptError::InvalidPayload))?;
        let grant = self
            .grants
            .route_grant(&bot)
            .await
            .map_err(|error| match error {
                BotError::Forbidden => Retry(AttemptError::ReauthorizationRequired),
                _ => Retry(AttemptError::Unavailable),
            })?;
        Ok(QualifiedChannelDebt {
            owner: bot.resource_owner(),
            grant,
            targets: qualified,
        })
    }
}

/// One debt is delivered under one owner grant, so every route must share it.
fn same_authority(left: &Bot, right: &Bot) -> bool {
    left.resource_owner() == right.resource_owner()
        && left.credential_subject() == right.credential_subject()
        && left.authorization_grant_id() == right.authorization_grant_id()
        && left.credential_incarnation() == right.credential_incarnation()
}

fn store_failure(error: WriterError) -> UnbindFailure {
    match error {
        WriterError::Mongo(_) => UnbindFailure::Retry(AttemptError::Unavailable),
        _ => UnbindFailure::Permanent(AttemptError::AuthorityMismatch),
    }
}
