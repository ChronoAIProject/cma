//! Durable store connection and deployment-specific writer policy.
use std::sync::Arc;

use crate::{config::Config, store::MongoStores};

pub(super) async fn connect(
    config: &Config,
    worker_holder: &str,
) -> Result<Arc<MongoStores>, String> {
    // The one released-default authority, shared by every consumer of new work
    // and by every store copy handed out while the stores open.
    let released: Arc<dyn layer3_adapter::ReleasedRuntimeSource> =
        Arc::new(layer3_adapter::PinnedReleasedRuntime::new(
            config.runtime.sandbox_image.clone(),
            config.runtime.machine_sandbox_image.clone(),
        ));
    let mut stores = MongoStores::connect_with_policy(
        &config.mongodb_uri,
        &config.mongodb_database,
        &config.deployment_id,
        &config.auth_encryption_key,
        config.activity_retention,
        (
            &config.runtime.sandbox_image,
            config.runtime.home_policy.as_ref(),
        ),
        crate::store::mongo::MongoConnectionPolicy {
            authority: config.mongodb_authority,
            shared_observation: config.features.agent_shared_observation,
            agent_manager_replicas: config.agent_manager_replicas.is_some(),
            startup_schema: config.startup_schema_mode,
            initial_settings: crate::store::settings_defaults::InitialSettings::new(
                config.features.visitor_two_sandbox_defaults,
            ),
            released: Some(released.clone()),
            runtime_pointer_required: config.runtime.runtime_pointer.is_some(),
            startup_document_containment: config.features.startup_document_containment,
        },
    )
    .await
    .map_err(|error| format!("durable stores are not usable: {error}"))?;
    stores.sandbox_model = Arc::new(
        (*stores.sandbox_model)
            .clone()
            .with_usage_capture(config.usage_capture.clone())
            .await
            .map_err(|error| format!("usage capture is not ready: {error}"))?,
    );
    stores = stores
        .configure_admission_ceilings(
            config.global_sandbox_limit,
            config.features.admission_ceilings_writes_enabled,
            config.features.pending_home_reconciliation,
        )
        .await
        .map_err(|error| format!("admission ceilings are not usable: {error}"))?;
    stores.trigger_definitions = Arc::new(
        (*stores.trigger_definitions)
            .clone()
            .with_global_sandbox_limit(config.global_sandbox_limit)
            .with_launch_admission_policy(config.features.launch_admission_policy()),
    );
    let mut sandbox_model = (*stores.sandbox_model).clone();
    let automatic = config.features.automatic_notifications;
    let notifications = cma_notifications::rules::notification_schema_requirement(
        config.features.notifications_enabled,
        Some(automatic),
    )
    .unwrap_or(automatic);
    if notifications {
        cma_notifications::store::NotificationCommitOrder::new(&stores.runtime_switch_database())
            .prepare()
            .await
            .map_err(|error| format!("notification commit order is not ready: {error}"))?;
    }
    if config.features.automatic_notifications {
        sandbox_model = sandbox_model.with_notice_publication(Arc::new(
            super::notifications::Publisher::open(&stores.runtime_switch_database()).await?,
        ));
    }
    sandbox_model.missing_runtime_stop_enabled = config.features.native_retirement_finality_enabled;
    sandbox_model.suggestion_control = config.runtime.suggestion_control.clone().map(|target| {
        crate::store::suggestion_control::SuggestionControl::new(&sandbox_model, target)
    });
    sandbox_model.runtime_image_origin_enabled = config.features.runtime_image_origin_enabled;
    let fresh_machine_image_origin_enabled = config.features.runtime_image_origin_enabled
        && config.features.fresh_machine_image_origin_enabled;
    sandbox_model.fresh_machine_image_origin_enabled = fresh_machine_image_origin_enabled;
    Arc::make_mut(&mut stores.agent_lifecycle).fresh_machine_image_origin_enabled =
        fresh_machine_image_origin_enabled;
    sandbox_model.managed_machine_updates = config.features.managed_machine_updates;
    sandbox_model.desktop_verified_runtime_image = config.desktop_verified_runtime_image.clone();
    sandbox_model.prepared_guidance =
        crate::agent_lifecycle::guidance::prepared_admission_instructions(&config.features);
    let sandbox_model = sandbox_model
        .configure_active_log_proofs(config.features.active_log_proofs)
        .await?
        .configure_legacy_answer_proofs(config.features.legacy_answer_proofs)
        .await?;
    sandbox_model
        .require_guild_shares(config.features.guild_shares)
        .await?;
    sandbox_model
        .require_account_notices(config.guild.identity_events)
        .await?;
    sandbox_model
        .require_guild_events(config.guild.runtime.is_some())
        .await?;
    sandbox_model
        .require_guild_registrations(config.guild.runtime.is_some())
        .await?;
    sandbox_model
        .require_guild_runs(config.guild.runtime.is_some())
        .await?;
    stores.sandbox_model = Arc::new(
        sandbox_model
            .with_runtime_loss_bounded_proof(config.features.runtime_loss_bounded_proof_enabled)
            .with_agent_inspection_parking(config.features.agent_inspection_parking)
            .with_ownership_retry_hints(config.features.ownership_retry_hints_enabled)
            .with_renewable_work(config.agent_manager_replicas.is_some())
            .with_workspace_authority_retry(config.features.workspace_authority_retry)
            .with_workspace_renewal_fence_reuse(config.features.workspace_renewal_fence_reuse)
            .with_title_effect_custody(config.agent_manager_replicas.is_some())
            .with_global_sandbox_limit(config.global_sandbox_limit)
            .with_public_owner_sandbox_limit(config.public_owner_sandbox_limit)
            .with_guild_launch(config.guild.launch)
            .with_platform_counter_shards(config.features.platform_counter_shards)
            .with_agent_control_write_coordination(config.features.agent_control_write_coordination)
            .with_bounded_inactivity_legacy_log(config.features.bounded_inactivity_legacy_log)
            .with_strict_inactivity_session_evidence(
                config.features.strict_inactivity_session_evidence,
            )
            .with_bounded_close_retries(config.features.bounded_close_retries)
            .with_retry_single_marker(config.features.retry_single_marker_enabled)
            .with_scan_cooperation(config.features.agent_log_scan_cooperative_enabled)
            .with_agent_connection_observations(config.features.agent_connection_observations)
            .with_bounded_approval_reads(config.features.bounded_approval_reads)
            .with_fleet_log_percentage(config.agent_log_fleet_percent)
            .with_segment_adoption_enabled(config.features.segment_adoption_enabled)
            .with_bounded_title_reads(config.features.bounded_title_reads)
            .with_access_snapshot_session(config.features.access_snapshot_session)
            .with_resource_list_batch_reads(config.features.resource_list_batch_reads)
            .with_runtime_policy(config.runtime_policy())
            .with_sandbox_snapshot_reads(config.features.sandbox_snapshot_reads)
            .with_sandbox_batched_reads(config.features.sandbox_batched_reads)
            .with_bounded_response_reads(config.features.bounded_response_reads)
            .with_bounded_transcript_reads(config.features.bounded_transcript_reads)
            .with_bounded_usage_reads(config.features.bounded_usage_reads)
            .prepare_bounded_admission(&config.bounded_admission_agents)
            .await?,
    );
    if config.agent_manager_replicas.is_some() {
        stores.sandbox_model = Arc::new(
            (*stores.sandbox_model)
                .clone()
                .enable_agent_ownership_with_admission(
                    worker_holder.to_owned(),
                    config.features.am_member_write_admission,
                )
                .await
                .map_err(|_| "Agent Manager ownership store is unavailable")?,
        );
    }
    if let (Some(policy), Some(path)) = (
        &config.runtime.migration.policy,
        &config.runtime.migration.bundle_path,
    ) {
        if policy.deployment_id != config.deployment_id || config.agent_manager_replicas.is_some() {
            return Err(
                "runtime migration policy requires the exact single-AM/OFF deployment".into(),
            );
        }
        let verifier = Arc::new(layer2_core::sandbox::RuntimeActivityVerifier::new(
            stores.sandbox_model.clone(),
            policy.qualified_sources.first().cloned(),
            policy.scoped_sandboxes.clone(),
        ));
        let authority = Arc::new(
            cma_agent_manager::runtime_migration::FileRuntimeMigrationAuthority::new(
                policy.clone(),
                path.clone(),
                verifier.clone(),
            ),
        );
        stores.sandbox_model = Arc::new(
            (*stores.sandbox_model)
                .clone()
                .with_runtime_migration_authority(
                    authority,
                    verifier,
                    config.runtime.migration.enabled,
                ),
        );
    }
    Arc::make_mut(&mut stores.sandbox_model).agent_command_admitted =
        Some(Arc::new(tokio::sync::Notify::new()));
    Arc::make_mut(&mut stores.agent_lifecycle).global_sandbox_limit = config.global_sandbox_limit;
    Ok(Arc::new(
        stores
            .with_empty_discovery(config.features.empty_discovery)
            .with_writer_policy(config.task_experience.clone())
            .with_creation_writer_epoch(
                config.creation_writer_epoch.as_deref(),
                config
                    .creation_outcomes
                    .as_ref()
                    .is_some_and(|outcomes| outcomes.terminal_settlement),
            ),
    ))
}

/// The operator's platform spend service over the Sandbox store's period row,
/// writable only behind the platform settings' third write gate.
pub(super) fn platform_spend(
    stores: &MongoStores,
    activity: &Arc<layer2_core::ActivityService>,
    settings: &layer2_core::PlatformSettingsService,
) -> Arc<layer2_core::budget::PlatformSpendService> {
    Arc::new(
        layer2_core::budget::PlatformSpendService::new(
            stores.sandbox_model.clone(),
            Arc::clone(activity),
        )
        .with_writes_enabled(settings.platform_spend_writes_enabled()),
    )
}

/// Compose the independently gated ceiling policy alongside the spend service.
pub(super) fn admission_ceilings(
    stores: &MongoStores,
    config: &Config,
) -> Arc<layer2_core::admission::AdmissionCeilingsService> {
    Arc::new(
        layer2_core::admission::AdmissionCeilingsService::new(stores.admission_ceilings.clone())
            .with_writes_enabled(config.features.admission_ceilings_writes_enabled),
    )
}

pub(super) fn admission_control(
    stores: &MongoStores,
    config: &Config,
) -> Arc<layer2_core::admission::AdmissionControlService> {
    Arc::new(
        layer2_core::admission::AdmissionControlService::new(stores.admission_control.clone())
            .with_writes_enabled(config.features.admission_control_writes_enabled),
    )
}
