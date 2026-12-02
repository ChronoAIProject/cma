//! Compose the production Outbox worker for one execution generation.
//!
//! Home release always composes, since every production adapter supplies its own
//! home authority or refuses the effect by name. Credential retirement needs the
//! NyxID issuer, and channel unbind needs the Event Gateway. A debt whose
//! effects are absent from this deployment stays pending and visible.

use super::*;
use tokio::sync::Notify;

use crate::{
    agent_manager::shard_router::DispatchRouting,
    auth::keys::KeyIssuer,
    gateway::GatewayBots,
    outbox::{
        authority::{ChannelGrants, StoredChannelAuthority, StoredHomeAuthority},
        home::HomeRelease,
        worker::{ChannelEffects, CredentialEffects, OutboxDependencies},
    },
    sandbox::OwnerTokenSource,
    store::MongoSandboxStore,
    worker_supervision::Activity,
};

/// The external clients and owner authorities each effect family settles with.
pub(super) struct OutboxEffects {
    pub adapter: Arc<dyn layer3_adapter::SandboxAdapter>,
    /// The NyxID issuer and the owner grants it retires credentials under.
    /// Exact key-only targets have no issuer receipt yet, so they stay pending.
    pub credentials: Option<(Arc<KeyIssuer>, Arc<dyn OwnerTokenSource>)>,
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
        credentials: effects
            .credentials
            .map(|(issuer, grants)| CredentialEffects {
                issuer,
                grants,
                exact_keys: None,
            }),
        channels: effects.channels.map(|(gateway, grants)| ChannelEffects {
            gateway,
            authority: Arc::new(StoredChannelAuthority::new(store.channel_routes(), grants)),
        }),
        home_release: HomeRelease::new(
            effects.adapter,
            Arc::new(StoredHomeAuthority::new(store.outbox_debts())),
        ),
    }
}

/// Production effects from the deployment's NyxID and Event Gateway configuration.
pub(super) fn production_effects(
    config: &Config,
    auth: &Arc<AuthState>,
    adapter: Arc<dyn layer3_adapter::SandboxAdapter>,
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
        adapter,
        credentials: credentials.map(|authority| {
            let grants: Arc<dyn OwnerTokenSource> = authority.tokens.clone();
            (authority.issuer.clone(), grants)
        }),
        channels,
    })
}

#[cfg(test)]
#[path = "outbox_tests.rs"]
mod tests;
