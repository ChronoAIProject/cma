//! Collection construction without serving initialization or database writes.
use super::*;
use crate::store;

impl MongoSandboxStore {
    // Collection handles only. Kept separate so read-only audits never invoke
    // serving initialization, settings writes, index DDL or effect workers.
    pub(super) fn handles(
        client: &Client,
        name: &str,
        checkpoint_objects: MongoCheckpointObjectStore,
        bindings: store::bindings::BindingCollections,
        initial_settings: store::settings_defaults::InitialSettings,
    ) -> Self {
        let database = client.database(name);
        Self {
            core: cma_core_store::CoreStore::new(database.clone()),
            notice_publication: None,
            sandbox_admission_routing: Default::default(),
            credit_standing: Default::default(),
            sandbox_post_commit_wake: Default::default(),
            missing_runtime_stop_enabled: false,
            creation_writer_epoch: None,
            usage_capture: None,
            initial_settings,
            empty_discovery: Default::default(),
            agent_connection_observations: None,
            segment_logs: store::agent_log_segments::SegmentCollections::new(&database),
            source_keys_index_verified: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            global_sandbox_limit: 0,
            public_owner_sandbox_limit: None,
            guild_launch: Default::default(),
            #[cfg(test)]
            request_budget_clock: None,
            bounded_admission_agents: Default::default(),
            runtime_migration_authority: None,
            runtime_migration_verifier: None,
            runtime_migration_enabled: false,
            renewable_work: false,
            workspace_authority_retry: false,
            workspace_renewal_fence_reuse: false,
            segment_adoption_enabled: false,
            bounded_approval_reads: false,
            runtime_loss_bounded_proof_enabled: false,
            startup_document_containment: false,
            bounded_close_retries: false,
            retry_single_marker_enabled: false,
            retry_audits: Default::default(),
            scan_cooperation: Default::default(),
            fleet_log_activation: Default::default(),
            platform_counter_shards: false,
            bounded_title_reads: false,
            title_effect_custody: false,
            bounded_transcript_reads: false,
            bounded_usage_reads: false,
            access_snapshot_session: false,
            resource_list_batch_reads: false,
            sandbox_agent_projection: false,
            runtime_policy: None,
            sandbox_snapshot_reads: false,
            sandbox_batched_reads: false,
            bounded_response_reads: false,
            active_log_proofs: false,
            legacy_answer_proofs: false,
            writer_policy: Default::default(),
            bindings,
            client: client.clone(),
            transaction_quarantine: Arc::new(
                store::transaction_terminal::QuarantineCapacity::with_fallback_client(
                    client.clone(),
                ),
            ),
            checkpoint_objects,
            sandboxes: majority_collection(&database, SANDBOXES),
            lifecycle_operations: majority_collection(
                &database,
                store::agent_lifecycle_operations::COLLECTION,
            ),
            sandbox_sessions: majority_collection(&database, SANDBOX_SESSIONS),
            strict_inactivity_session_evidence: false,
            workspaces: majority_collection(&database, WORKSPACES),
            bounded_inactivity_legacy_log: false,
            inactivity_log_preparation: std::sync::Arc::new(tokio::sync::Semaphore::new(1)),
            worktrees: majority_collection(&database, WORKTREES),
            agents: majority_collection(&database, AGENTS),
            agent_writes: Default::default(),
            agent_control_write_coordination: false,
            agent_ownership: None,
            heartbeat_client: None,
            agent_inspection_parking: false,
            ownership_retry_hints_enabled: false,
            #[cfg(test)]
            ownership_retry_hint_now: None,
            agent_manager_instance: None,
            platform: Default::default(),
            agent_access_tools: majority_collection(
                &database,
                store::agent_access_tools::COLLECTION,
            ),
            agent_access_requests: majority_collection(
                &database,
                store::agent_access_requests::COLLECTION,
            ),
            agent_reuse_bindings: majority_collection(&database, AGENT_REUSE_BINDINGS),
            agent_log: majority_collection(&database, AGENT_LOG),
            suggestions: majority_collection(&database, "agent_suggestions"),
            suggestion_control: None,
            agent_creation_provenance: majority_collection(&database, "agent_creation_provenance"),
            agent_channel_usage: majority_collection(&database, "agent_channel_usage"),
            channel_usage_events: majority_collection(&database, "channel_usage_events"),
            agent_commands: majority_collection(&database, AGENT_COMMANDS),
            model_budget: majority_collection(&database, store::budget::COLLECTION),
            budget_settings: majority_collection(&database, "platform_settings"),
            agent_artifacts: majority_collection(&database, AGENT_ARTIFACTS),
            media_uploads: majority_collection(&database, store::media_uploads::COLLECTION),
            sandbox_controls: majority_collection(&database, SANDBOX_CONTROLS),
            command_authorization_audits: majority_collection(
                &database,
                COMMAND_AUTHORIZATION_AUDITS,
            ),
            agent_command_orders: majority_collection(&database, AGENT_COMMAND_ORDERS),
            resource_policies: majority_collection(&database, RESOURCE_POLICIES),
            resource_share_commands: majority_collection(&database, RESOURCE_SHARE_COMMANDS),
            resource_shares: majority_collection(&database, RESOURCE_SHARES),
            sandbox_events: majority_collection(&database, SANDBOX_EVENTS),
            sandbox_usage: majority_collection(&database, store::sandbox_usage::STATES),
            sandbox_usage_events: majority_collection(&database, store::sandbox_usage::EVENTS),
            sandbox_billing: majority_collection(&database, SANDBOX_BILLING),
            sandbox_admissions: majority_collection(&database, SANDBOX_ADMISSIONS),
            checkpoints: majority_collection(&database, CHECKPOINTS),
            sandbox_profiles: majority_collection(&database, SANDBOX_PROFILES),
            warm_sandboxes: majority_collection(&database, WARM_SANDBOXES),
            native_prepared: majority_collection(&database, store::native_prepared::COLLECTION),
            #[cfg(test)]
            warm_runtime_version: None,
            managed_runtime_version: None,
            runtime_image_origin_enabled: false,
            fresh_machine_image_origin_enabled: false,
            managed_machine_updates: Default::default(),
            desktop_verified_runtime_image: None,
            prepared_guidance: crate::agent_lifecycle::guidance::managed_v3(),
            released_lanes: None,
            managed_machine_runtime_version: None,
            released: None,
            #[cfg(test)]
            warm_home_policy: None,
            prepared_consumptions: std::sync::Arc::default(),
            prepared_health: std::sync::Arc::default(),
            sandbox_admitted: std::sync::Arc::new(tokio::sync::Notify::new()),
            sandbox_retry_wake: std::sync::Arc::default(),
            access_admitted: std::sync::Arc::new(tokio::sync::Notify::new()),
            agent_admitted: std::sync::Arc::new(tokio::sync::Notify::new()),
            agent_command_admitted: None,
            agent_parent_ready: std::sync::Arc::new(tokio::sync::Notify::new()),
            agent_turn_terminal: tokio::sync::broadcast::channel(128).0,
        }
    }

    pub(in crate::store) fn audit_handles(client: &Client, name: &str) -> Self {
        let database = client.database(name);
        Self::handles(
            client,
            name,
            MongoCheckpointObjectStore::handles(
                client,
                name,
                std::sync::Arc::new(store::checkpoint_storage::RetiredCheckpointStorage),
            ),
            store::bindings::BindingCollections::handles(&database, Default::default()),
            Default::default(),
        )
    }

    #[cfg(test)]
    pub(crate) fn with_machine_runtime_version(mut self, version: Option<String>) -> Self {
        self.managed_machine_runtime_version = version;
        self
    }

    #[cfg(test)]
    pub(crate) fn with_transaction_quarantine(
        mut self,
        quarantine: Arc<store::transaction_terminal::QuarantineCapacity>,
    ) -> Self {
        self.transaction_quarantine = quarantine;
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn new_work_uses_the_published_release_with_the_bootstrap_pin_as_fallback() {
        let client = Client::with_uri_str("mongodb://127.0.0.1:1").await.unwrap();
        let store = MongoSandboxStore::audit_handles(&client, "released_runtime_fixture");
        assert_eq!(store.managed_agent_release(), None);
        assert_eq!(
            store.released_runtime(),
            layer3_adapter::ReleasedRuntime {
                revision: 0,
                agent: String::new(),
                machine: None,
                lane_revisions: None,
            }
        );
        let store = store
            .with_managed_runtime_version("bootstrap-agent".into())
            .with_machine_runtime_version(Some("bootstrap-machine".into()));
        assert_eq!(
            store.managed_agent_release().as_deref(),
            Some("bootstrap-agent")
        );
        assert_eq!(
            store.released_runtime(),
            layer3_adapter::ReleasedRuntime {
                revision: 0,
                agent: "bootstrap-agent".into(),
                machine: Some("bootstrap-machine".into()),
                lane_revisions: None,
            }
        );

        let stores = store.with_released_runtime(std::sync::Arc::new(
            layer3_adapter::PinnedReleasedRuntime::new(
                "released-agent",
                Some("released-machine".into()),
            ),
        ));
        assert_eq!(
            stores.managed_agent_release().as_deref(),
            Some("released-agent")
        );
        assert_eq!(
            stores.released_runtime().machine.as_deref(),
            Some("released-machine")
        );
    }

    #[tokio::test]
    async fn sandbox_admission_routing_is_shared_across_store_clones() {
        let client = Client::with_uri_str("mongodb://127.0.0.1:1").await.unwrap();
        let store = MongoSandboxStore::audit_handles(&client, "sandbox_admission_routing_fixture");
        let clone = store.clone();
        assert!(clone.sandbox_admission_routing().is_none());

        store.install_sandbox_admission_routing_fixture().unwrap();
        let original = store.sandbox_admission_routing().unwrap();
        let view = original.snapshot(tokio::time::Instant::now()).unwrap();
        let bucket = layer2_core::sandbox_shard_id("sbx_fixture");
        assert_eq!(view.owner_of(bucket).unwrap().instance_id, "fixture-member");
        assert!(std::ptr::eq(
            original,
            clone.sandbox_admission_routing().unwrap()
        ));

        let (_router, replacement) = DispatchRouting::standalone("second-fixture-member".into());
        assert!(clone
            .install_sandbox_admission_routing(replacement)
            .is_err());
        assert!(std::ptr::eq(
            original,
            clone.sandbox_admission_routing().unwrap()
        ));
    }
    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn retained_update_selects_the_published_agent_instead_of_the_old_pin() {
        use layer2_core::sandbox::{
            store::SandboxStore as _, RuntimeBinding, SandboxRuntimeUpdateService,
        };
        use std::sync::Arc;

        let (client, name, store) =
            crate::store::sandbox_maintenance::mongo_integration_tests::database().await;
        let old_pin = format!("registry.example/runtime@sha256:{}", "a".repeat(64));
        let retained_image = format!("registry.example/runtime@sha256:{}", "b".repeat(64));
        let published = format!("registry.example/runtime@sha256:{}", "c".repeat(64));
        let mut retained = crate::store::sandbox_admission_mongo_integration_tests::sandbox(
            "sbx_retained_release",
            "fixture-owner",
        );
        retained.runtime = Some(RuntimeBinding {
            runtime_id: "agent-sandbox:retained:uid".into(),
            runtime_version: retained_image,
            provision_generation: Some(1),
            boot_id: None,
            bound_at: retained.updated_at.clone(),
        });
        let store = store.with_managed_runtime_version(old_pin.clone());
        let before = SandboxRuntimeUpdateService::new(Arc::new(store.clone()), old_pin.clone());
        assert_eq!(
            store.managed_agent_release().as_deref(),
            Some(old_pin.as_str())
        );
        assert!(before.target_is_qualified(&retained, &old_pin));

        let store = store.with_released_runtime(Arc::new(
            layer3_adapter::PinnedReleasedRuntime::new(published.clone(), None),
        ));
        assert_eq!(
            store.managed_agent_release().as_deref(),
            Some(published.as_str())
        );
        assert_eq!(
            store.managed_runtime_for_release(&retained, &store.released_runtime()),
            Some((
                layer2_core::released_runtime::ReleasedLane::Agent,
                published.as_str()
            ))
        );
        client.database(&name).drop().await.unwrap();
    }
}
