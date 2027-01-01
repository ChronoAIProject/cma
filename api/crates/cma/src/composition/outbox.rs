//! Compose the production Outbox worker for one execution generation.
//!
//! Home release always composes, since every production adapter supplies its own
//! home authority or refuses the effect by name. Credential retirement needs the
//! NyxID issuer, and channel unbind needs the Event Gateway. A debt whose
//! effects are absent from this deployment stays pending and visible.
//!
//! `CHRONO_CREDENTIAL_RETIREMENT_RECEIPTS` selects how credentials settle. When
//! enabled, only the issuer's exact retirement receipts settle them. Otherwise,
//! for an issuer that serves only key creation, listing and deletion, the exact
//! keys are deleted and their absence is proved from the owner's key listing.

use super::*;
use tokio::sync::Notify;

use super::agent_manager::ShardMembership;
use crate::{
    agent_manager::shard_router::DispatchRouting,
    auth::keys::KeyIssuer,
    gateway::GatewayBots,
    outbox::{
        authority::{ChannelGrants, StoredChannelAuthority, StoredHomeAuthority},
        credential::CredentialSettlement,
        home::HomeRelease,
        worker::{ChannelEffects, CredentialEffects, OutboxDependencies},
    },
    sandbox::OwnerTokenSource,
    store::{MongoSandboxStore, MongoStores},
    worker_supervision::{Activity, Workers},
};

/// The external clients and owner authorities each effect family settles with.
pub(super) struct OutboxEffects {
    pub adapter: Arc<dyn layer3_adapter::SandboxAdapter<layer3_adapter::ConcreteSandboxAdapterTypes>>,
    pub credentials: Option<CredentialEffects>,
    pub channels: Option<(Arc<GatewayBots>, Arc<dyn ChannelGrants>)>,
}

/// Assemble the dependencies that `register_outbox_worker` consumes once.
pub(super) fn dependencies(
    store: &MongoSandboxStore,
    routing: DispatchRouting,
    wake: Arc<Notify>,
    activity: Activity,
    effects: OutboxEffects,
) -> OutboxDependencies {
    OutboxDependencies {
        store: store.outbox_debts(),
        routing,
        wake,
        // Retirement publication runs on the Sandbox lane. A committed settlement
        // wakes it so the original retire fence can publish the parent.
        retirement_wake: store.sandbox_admitted.clone(),
        activity,
        credentials: effects.credentials,
        channels: effects.channels.map(|(gateway, grants)| ChannelEffects {
            gateway,
            authority: Arc::new(StoredChannelAuthority::new(store.channel_routes(), grants)),
        }),
        home_release: HomeRelease::new(
            effects.adapter,
            Arc::new(StoredHomeAuthority::new(store.outbox_debts())),
        ),
        // Warm Pool v2 composition injects its cleanup effects when enabled.
        pool_claim_cleanup: None,
    }
}

/// Retire credentials through the NyxID issuer under the owner's grant. No
/// pinned issuer serves an exact key-only receipt, so `exact_keys` stays absent:
/// with receipt settlement a key-only target stays pending. Without automated
/// owner reauthorization recovery, an outstanding debt is held for an operator
/// unless the expiry patrol settles it from the recorded key lifetime.
pub(super) fn credential_effects(
    issuer: Arc<KeyIssuer>,
    grants: Arc<dyn OwnerTokenSource>,
    retirement_receipts: bool,
    reauthorization_recovery: bool,
) -> CredentialEffects {
    CredentialEffects {
        issuer,
        grants,
        exact_keys: None,
        settlement: CredentialSettlement::from_receipts(retirement_receipts),
        reauthorization_recovery,
    }
}

impl OutboxEffects {
    /// The dependencies of this generation's Outbox worker on its shard lane.
    pub(super) fn worker(
        self,
        stores: &MongoStores,
        routing: DispatchRouting,
        membership: &ShardMembership,
        workers: &Workers,
    ) -> OutboxDependencies {
        let (wake, activity) = (membership.outbox_wake(), workers.get("outbox"));
        dependencies(&stores.sandbox_model, routing, wake, activity, self)
    }
}

/// Production effects from the deployment's NyxID and Event Gateway configuration.
pub(super) fn effects(
    config: &Config,
    auth: &Arc<AuthState>,
    adapter: &Arc<dyn layer3_adapter::SandboxAdapter<layer3_adapter::ConcreteSandboxAdapterTypes>>,
    credentials: Option<&credentials::ManagedCredentialAuthority>,
) -> Result<OutboxEffects, String> {
    let channels = match (&config.gateway, &config.auth_mode) {
        (Some(gateway), crate::auth::AuthMode::Provider { base_url, .. }) => {
            let bots = GatewayBots::new(gateway, auth.clone(), base_url, &config.deployment_id)?;
            let grants: Arc<dyn ChannelGrants> = auth.clone();
            Some((bots, grants))
        }
        _ => None,
    };
    Ok(OutboxEffects {
        adapter: adapter.clone(),
        credentials: credentials.map(|authority| {
            credential_effects(
                authority.issuer.clone(),
                authority.tokens.clone(),
                config.features.credential_retirement_receipts,
                super::credentials::retirement_reauthorization(config, auth),
            )
        }),
        channels,
    })
}

#[cfg(test)]
#[path = "outbox_tests.rs"]
mod tests;

#[cfg(test)]
pub(crate) use tests::absent_native_allocation;

#[cfg(test)]
#[path = "outbox_retirement_tests.rs"]
mod retirement_tests;
