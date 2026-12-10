use super::*;
use crate::agent_lifecycle::ImageResolver;
use crate::auth::AuthMode;
use axum::Router;
use layer1_public::rest::{AgentLifecycleImageReference, AgentLifecycleProvisioningError};
use layer2_core::bots::BotError;
use layer2_core::bots::{BotControl, BotService, BotWorker};
use layer2_core::profiles::{
    AgentProfileContent, AgentProvider, ModelAccess, PermissionLevel,
    PrivateProfileCreationService, ProfileCapacityBounds, SandboxProfileContent, SkillRef,
    SkillSource, ThinkingEffort, WorkspaceLocation, WorkspaceProfileContent,
};
use layer2_core::{
    bots::{BotInlineProfileResolver, BotProfiles, CreateBot},
    profiles::WorkspaceProfileRef,
    sandbox::{SandboxCredentialPrerequisite, SandboxCredentialPrerequisiteError},
    SubjectId,
};
use std::sync::Arc;

pub(crate) struct BotComposition {
    pub(super) service: Arc<BotService>,
    worker: BotWorker,
    activity: Arc<ActivityService>,
}

struct InlineBotProfileResolver {
    database: Option<mongodb::Database>,
    profiles: Arc<PrivateProfileCreationService>,
    image_resolver: Arc<dyn ImageResolver>,
    connections: Arc<dyn SandboxCredentialPrerequisite>,
    capacity: layer3_adapter::SandboxCapacity,
    default_model: String,
}

mod inline;

pub(super) struct BotCompositionDependencies<'a> {
    pub config: &'a Config,
    pub stores: &'a MongoStores,
    pub auth: Arc<AuthState>,
    pub profiles: Arc<layer2_core::event_workers::EventWorkerProfileService>,
    pub image_resolver: Arc<dyn ImageResolver>,
    pub connections: Arc<dyn SandboxCredentialPrerequisite>,
    pub profile_bounds: ProfileCapacityBounds,
    pub profile_scanner: Arc<dyn layer2_core::profiles::PublicValueScanner>,
}

impl BotComposition {
    pub(super) fn build(
        dependencies: BotCompositionDependencies<'_>,
    ) -> Result<(Router, Option<Self>), String> {
        let BotCompositionDependencies {
            config,
            stores,
            auth,
            profiles,
            image_resolver,
            connections,
            profile_bounds,
            profile_scanner,
        } = dependencies;
        let Some(gateway) = &config.gateway else {
            return Ok((Router::new(), None));
        };
        let AuthMode::Provider { base_url, .. } = &config.auth_mode else {
            return Err("CMAEG bots require NyxID authentication".into());
        };
        let external =
            crate::gateway::GatewayBots::new(gateway, auth, base_url, &config.deployment_id)?;
        let inline_profiles = Arc::new(InlineBotProfileResolver {
            database: Some(stores.runtime_switch_database()),
            profiles: PrivateProfileCreationService::new(
                stores.sandbox_profiles.clone(),
                profile_bounds,
                profile_scanner,
            ),
            image_resolver,
            connections,
            capacity: layer3_adapter::SandboxCapacity {
                cpu_millis: config.default_profiles.cpu_millis,
                memory_mib: config.default_profiles.memory_mib,
            },
            default_model: config.default_profiles.agent_model.clone(),
        });
        let service = BotService::new(stores.bots.clone(), profiles, "cma_codex".into())
            .with_effect_reservations(config.features.bot_effect_reservations)
            .with_inline_profiles(inline_profiles);
        let router = rest::bot_router(BotControl::new(service.clone(), external.clone()));
        let worker = BotWorker::new(
            service.clone(),
            external,
            format!("{}:bots:{}", config.deployment_id, uuid::Uuid::new_v4()),
        );
        Ok((
            router,
            Some(Self {
                service,
                worker,
                activity: ActivityService::new(stores.activity.clone()),
            }),
        ))
    }
    pub(crate) fn spawn(
        self,
        shutdown: tokio::sync::watch::Receiver<bool>,
    ) -> tokio::task::JoinHandle<()> {
        tokio::spawn(async move {
            let mut after = None;
            let mut ticks = tokio::time::interval(std::time::Duration::from_secs(1));
            ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                tokio::select! { _ = crate::shutdown::signalled(shutdown.clone()) => break, _ = ticks.tick() => {} }
                let pass = async {
                    let rows = self.service.pending(after.as_deref(), 100).await?;
                    after = if rows.len() == 100 {
                        rows.last().map(|b| b.bot_id.clone())
                    } else {
                        None
                    };
                    for row in rows {
                        if !due(&row) {
                            continue;
                        }
                        let outcome = if let Err(error) = self.worker.run_due(&row.bot_id).await {
                            // Only bounded error enums and internal Bot IDs; no opaque references.
                            tracing::warn!(bot_id = %row.bot_id, %error, "bot work will retry");
                            layer2_core::ActivityOutcome::Failed("bot_work_retry".into())
                        } else {
                            layer2_core::ActivityOutcome::Succeeded
                        };
                        let mut record = layer2_core::ActivityRecord::new(
                            layer2_core::ActivityAction::Update,
                            outcome,
                        )
                        .on(layer2_core::ActivityTarget::Resource(row.bot_id));
                        record.actor = Some(row.owner);
                        if self.activity.record(&record).await.is_err() {
                            tracing::warn!("bot work activity could not be persisted");
                        }
                    }
                    Ok::<_, layer2_core::bots::BotError>(())
                };
                tokio::select! {
                    _ = crate::shutdown::signalled(shutdown.clone()) => break,
                    result = pass => { if result.is_err() { tracing::warn!("bot work discovery will retry"); } }
                }
            }
        })
    }
}

fn due(bot: &layer2_core::bots::Bot) -> bool {
    let now = layer2_core::seconds_from_rfc3339(&layer2_core::now_rfc3339()).unwrap_or_default();
    if let Some(work) = &bot.work {
        if work.effect.is_some() {
            return false;
        }
        work.expires_at
            .as_deref()
            .and_then(layer2_core::seconds_from_rfc3339)
            .is_none_or(|expiry| expiry <= now)
    } else {
        bot.resources
            .credentials
            .expires_at
            .as_deref()
            .and_then(layer2_core::seconds_from_rfc3339)
            .is_some_and(|expiry| expiry <= now.saturating_add(3 * 86400))
    }
}

#[cfg(test)]
#[path = "bots_tests.rs"]
mod tests;

pub(super) struct BotSetupComposition {
    pub(super) router: Router,
    pub(super) actor_continuations: Option<Arc<crate::bot_setups::ActorContinuationWorker>>,
}

pub(super) fn compose_setup(
    config: &Config,
    stores: Arc<MongoStores>,
    auth: Arc<AuthState>,
    settings: Arc<PlatformSettingsService>,
    bots: Option<&BotComposition>,
    command_service: Arc<layer2_core::sandbox::agent_io::AgentCommandService>,
    resource_routes: Router,
) -> Result<BotSetupComposition, String> {
    let mut actor_continuations = None;
    let resource_routes = if config.bot_father.is_some() {
        let bot_service = bots
            .ok_or("Bot Father requires Bot management")?
            .service
            .clone();
        let dependencies = crate::bot_setups::SetupDependencies::build(
            config,
            stores,
            auth,
            settings,
            bot_service,
        )?;
        let service = dependencies.service();
        actor_continuations = Some(crate::bot_setups::ActorContinuationWorker::new(
            dependencies.clone(),
            command_service,
            resource_routes.clone(),
        ));
        let delegation_routes = dependencies.delegation_router(resource_routes.clone());
        resource_routes
            .merge(rest::bot_setup_router(service.clone()))
            .merge(delegation_routes)
            .layer(axum::Extension(service))
    } else {
        resource_routes
    };
    Ok(BotSetupComposition {
        router: resource_routes,
        actor_continuations,
    })
}

pub(super) fn event_worker_profiles(
    config: &Config,
    stores: &MongoStores,
    settings: &Arc<PlatformSettingsService>,
) -> Arc<layer2_core::event_workers::EventWorkerProfileService> {
    layer2_core::event_workers::EventWorkerProfileService::new(
        stores.event_workers.clone(),
        layer2_core::bots::PublishedBotProfiles::new(
            stores.sandbox_profiles.clone(),
            Arc::clone(settings),
            config.default_profiles.agent_model.clone(),
        ),
        "cma_codex".into(),
    )
}
