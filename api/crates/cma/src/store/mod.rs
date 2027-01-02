//! Durable adapters that do not depend on a resource aggregate.
mod admission_capacity;
mod admission_checks;

pub(crate) mod account_deletions;
pub(crate) mod account_erasure;
pub(crate) mod account_notices;
pub mod activity;
pub(crate) mod admission_ceilings;
pub(crate) mod admission_control;
#[cfg(test)]
mod admission_wake_test_support;
pub(crate) mod agent_access_requests;
mod agent_access_tools;
mod agent_admission;
mod agent_admission_records;
pub(crate) mod agent_capacity_recovery;
mod agent_capacity_recovery_presence;
mod agent_channel_usage;
mod agent_commands;
pub(crate) use agent_commands::reconcile_park::recovery as command_reconciliation_recovery;
pub(crate) use agent_commands::reconcile_park::Block as CommandReconciliationBlock;
pub(crate) use agent_commands::ApplyError as AgentCommandApplyError;
mod agent_connection_observations;
mod agent_control_attempt;
mod agent_control_lineage;
mod agent_control_receipt;
mod agent_control_store;
mod agent_control_transaction;
mod agent_conversation_store;
pub(crate) mod agent_failure_pacing;
pub(crate) mod agent_inspection_park;
mod agent_lifecycle_operations;
mod cancel_output_revisions;
pub(crate) use agent_lifecycle_operations::released::managed_lifecycle_release_lane;
mod agent_log;
mod agent_log_integrity {
    //! Name the shared legacy log proofs, limits and appends for the existing application callers.
    use super::{agent_log_telemetry::ScanCaller, sandbox_mongo::MongoSandboxStore};
    use cma_core_store::agent_log_storage::legacy_proof as proof;
    use layer2_core::{
        ids::AgentId,
        sandbox::{store::SandboxStoreError, Agent, AgentLogEntry},
    };
    use mongodb::bson::{doc, Document};
    use sha2::{Digest, Sha256};

    #[cfg(test)]
    use super::agent_log::log_document;
    #[cfg(test)]
    use cma_core_store::{
        agent_log_segments::writer_plan::{
            DELETE_RESERVE_ENTRIES, STOP_AGENT_LOG_ENTRIES, STOP_RESERVE_ENTRIES,
        },
        agent_log_storage::{metadata::history_identity, INTEGRITY_HASH_BYTES as HASH_BYTES},
    };
    #[cfg(test)]
    use mongodb::bson::RawDocumentBuf;

    #[cfg(test)]
    pub(super) const STOP_AGENT_LOG_BYTES: usize = NORMAL_AGENT_LOG_BYTES + STOP_RESERVE_BYTES;

    pub(super) use cma_core_store::{
        agent_log_segments::{
            writer_plan::{ensure_append_batch_size, AppendCapacity},
            TransactionLogError, NORMAL_AGENT_LOG_BYTES,
        },
        agent_log_storage::{
            legacy_append::{
                audit_checkpoint, carry_integrity_for_revision, empty_summary,
                ensure_append_capacity, ensure_reopen_capacity, ensure_reopen_capacity_for,
                integrity_document, prepare_append, trusted_summary_at_head, PreparedAppend,
            },
            parse_integrity,
            scan_options::PHYSICAL_AGENT_LOG_BYTES,
            summary::LogSummary,
            INTEGRITY_FIELD, QUARANTINE_FIELD,
        },
    };
    #[cfg(test)]
    pub(super) use cma_core_store::{
        agent_log_segments::{DELETE_RESERVE_BYTES, STOP_RESERVE_BYTES},
        agent_log_storage::parse_semantic,
    };
    pub(super) use layer2_core::sandbox::{
        store::NORMAL_AGENT_LOG_ENTRIES, AgentLogCheckpoint as SemanticCheckpoint,
    };
    pub(super) use proof::{trusted_summary, trusted_summary_and_tail_at_head};
    pub(super) use scan::{
        publication_summary, scan_collection, scan_complete_log_with_policy,
        scan_complete_log_with_session, scan_complete_log_with_snapshot_policy,
        scan_complete_log_with_snapshot_session, IntegrityFailurePolicy, ScanOptions,
    };

    #[cfg(not(test))]
    use cma_core_store::agent_log_storage::metadata::hash_raw;

    #[cfg(test)]
    fn hash_raw(raw: &[u8]) -> [u8; HASH_BYTES] {
        let _ = tests::HASH_CALLS.try_with(|count| count.set(count.get() + 1));
        cma_core_store::agent_log_storage::metadata::hash_raw(raw)
    }

    pub(crate) mod fleet;
    pub(super) mod inactivity {
        //! Name the shared audit of a dormant legacy log for its application caller.
        pub(in crate::store) use cma_core_store::agent_log_storage::inactivity::audit::{
            advance, current, Proof,
        };

        #[cfg(test)]
        use super::*;
        #[cfg(test)]
        use cma_core_store::{
            agent_log_codec::log_id,
            agent_log_storage::{
                inactivity::{
                    audit::{page_sizes, point_size, start_progress},
                    encode_progress, invalid, require_tip, row_bytes, sequence,
                },
                legacy_append::MAX_AGENT_LOG_DOCUMENT_BYTES,
            },
        };
        #[cfg(test)]
        use mongodb::bson::Bson;
        #[cfg(test)]
        mod tests;
    }
    mod preparation;
    mod proof_adapter;
    #[cfg(test)]
    mod quarantine_tests;
    pub(super) mod read {
        //! Name the shared read-only proofs for the existing application callers.
        pub(in crate::store) use cma_core_store::agent_log_storage::legacy_proof::read::{
            read_proven_agent, scan_complete_log_with_session,
        };

        #[cfg(test)]
        #[derive(Debug, PartialEq, Eq)]
        pub(in crate::store) struct ReadHead {
            pub(in crate::store) last_seq: u64,
            pub(in crate::store) trusted: bool,
        }

        #[cfg(test)]
        pub(in crate::store) async fn read_head(
            store: &super::MongoSandboxStore,
            agent_id: &super::AgentId,
            session: &mut mongodb::ClientSession,
        ) -> Result<Option<ReadHead>, super::SandboxStoreError> {
            Ok(read_proven_agent(store.logs(), agent_id, session)
                .await?
                .map(|(agent, trusted)| ReadHead {
                    last_seq: agent.conversation.last_seq,
                    trusted,
                }))
        }
    }
    #[cfg(test)]
    mod reopen_capacity_tests;
    #[path = "scan_adapter.rs"]
    mod scan;
    #[cfg(test)]
    mod semantic_tests;
    #[cfg(test)]
    mod tests;
}
mod agent_log_reads {
    //! Bind the shared public windows to the application's scans and command evidence.
    use super::{agent_log_store, sandbox_mongo::MongoSandboxStore};
    use cma_core_store::agent_log_reads as shared;
    use futures_util::future::BoxFuture;
    use layer2_core::sandbox::{agent_io::CommandOutputBinding, store::SandboxStoreError};
    use mongodb::ClientSession;

    #[cfg(test)]
    pub(super) use shared::read_with_integrity;
    pub(super) use shared::{
        read_answer_range, read_bound_prefix, read_bounded, read_prefix_with_tail, read_window,
        snapshot_session, Window,
    };

    pub(super) mod integrity {
        //! Name the shared snapshot heads for the existing application callers.
        pub(in crate::store) use cma_core_store::agent_log_reads::integrity::{
            read_response_head, CapturedIntegrity, LogReadIntegrity, PreparedIntegrity, ReadHead,
        };

        #[cfg(test)]
        mod legacy_tests;
        #[cfg(test)]
        pub(in crate::store) use legacy_tests::LegacyIntegrity;
    }

    // formal: no decision — Verify the command with the application's bounded evidence read.
    pub(super) fn verify_command<'a>(
        store: &'a MongoSandboxStore,
        binding: &'a CommandOutputBinding,
        head: &'a integrity::ReadHead,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<(), SandboxStoreError>> {
        Box::pin(async move {
            agent_log_store::verify_command_at(store, binding, head, session)
                .await
                .map(|_| ())
        })
    }
}
pub(crate) mod agent_log_segment_reads {
    //! Bind the shared segmented readers to the application's legacy opening readers.
    use super::{agent_opening_reads, sandbox_mongo::MongoSandboxStore};
    use cma_core_store::agent_log_segment_reads as shared;
    use futures_util::future::BoxFuture;
    use layer2_core::sandbox::{
        store::SandboxStoreError, Agent, AgentTranscriptPage, AgentTranscriptPageRequest,
        AgentUsageReading,
    };
    use mongodb::ClientSession;

    pub(super) use shared::{
        output_source, page, projected_transcript, projected_usage, range_transaction,
        range_with_snapshot, selected, transcript_page, AnswerReader,
    };

    #[cfg(test)]
    mod format_tests;
    #[cfg(test)]
    pub(super) use format_tests::is_segmented;

    pub(super) mod reply_preview {
        //! Name the shared reply preview for the existing application caller.
        pub(in crate::store) use cma_core_store::agent_log_segment_reads::reply_preview::read;

        #[cfg(test)]
        use super::MongoSandboxStore;
        #[cfg(test)]
        use layer2_core::sandbox::{
            store::SandboxStoreError, Agent, AgentLogEntry, AgentLogKind, AgentReplyPreview,
            AssistantReplyPreview,
        };
        #[cfg(test)]
        use mongodb::bson::doc;
        #[cfg(test)]
        mod tests;
    }

    #[cfg(test)]
    mod transcript {
        //! Bind the database tests of the shared turn pages to the application's store.
        use super::shared::transcript::{page_with_capture, MAX_BYTES};
        use crate::store::{
            agent_log_segments::{self as segments, capture, projection},
            sandbox_mongo::MongoSandboxStore,
        };
        use cma_core_store::agent_log_segments::transcript_materialize::append;
        use layer2_core::sandbox::{
            store::SandboxStoreError, Agent, AgentLogEntry, AgentLogKind, AgentTranscript,
            AgentTranscriptPage, AgentTranscriptPageRequest, AgentTranscriptTurn,
            AgentUsageReading,
        };
        use mongodb::{bson::doc, options::ReadConcern, ClientSession};

        mod tests;

        async fn page(
            store: &MongoSandboxStore,
            agent: &Agent,
            session: &mut ClientSession,
            request: &AgentTranscriptPageRequest,
        ) -> Result<Option<AgentTranscriptPage>, SandboxStoreError> {
            let mode = capture::CaptureMode::Snapshot;
            page_with_capture(
                store.logs(),
                agent,
                session,
                request,
                mode,
                super::LEGACY_PAGES,
            )
            .await
        }
    }

    /// Both kinds of page of a legacy log.
    pub(super) const LEGACY_PAGES: shared::LegacyPages<MongoSandboxStore> = shared::LegacyPages {
        page: legacy_page,
        export: legacy_export,
    };

    // formal: no decision — Read the usage of a legacy log in the caller's snapshot.
    pub(super) fn legacy_usage<'a>(
        store: &'a MongoSandboxStore,
        agent: &'a Agent,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<Option<AgentUsageReading>, SandboxStoreError>> {
        Box::pin(agent_opening_reads::usage(store, agent, session))
    }

    // formal: no decision — Read one page of a legacy log at the caller's watermark.
    fn legacy_page<'a>(
        store: &'a MongoSandboxStore,
        agent: &'a Agent,
        session: &'a mut ClientSession,
        request: &'a AgentTranscriptPageRequest,
        watermark: u64,
    ) -> BoxFuture<'a, Result<Option<AgentTranscriptPage>, SandboxStoreError>> {
        Box::pin(agent_opening_reads::transcript::page(
            store, agent, session, request, watermark,
        ))
    }

    // formal: no decision — Read one export page of a legacy log in the caller's snapshot.
    fn legacy_export<'a>(
        store: &'a MongoSandboxStore,
        agent: &'a Agent,
        session: &'a mut ClientSession,
        request: &'a AgentTranscriptPageRequest,
    ) -> BoxFuture<'a, Result<Option<AgentTranscriptPage>, SandboxStoreError>> {
        Box::pin(agent_opening_reads::transcript::export_page(
            store, agent, session, request,
        ))
    }
}
pub(crate) mod agent_log_segments;
mod agent_log_store;
pub(crate) mod agent_log_telemetry;
mod agent_log_transcript {
    //! Keep the application's rollout switch in front of the shared legacy transcript.
    use super::sandbox_mongo::MongoSandboxStore;
    use layer2_core::sandbox::{store::SandboxStoreError, Agent, AgentLogEntry};

    const ROLLOUT_FLAG: &str = "CHRONO_AGENT_TRANSCRIPT_BOUNDED_READS_ENABLED";

    impl MongoSandboxStore {
        pub(crate) fn with_bounded_transcript_reads(mut self, enabled: bool) -> Self {
            self.bounded_transcript_reads = enabled;
            self
        }

        pub(super) async fn read_transcript_log(
            &self,
            expected: &Agent,
        ) -> Result<Option<Vec<AgentLogEntry>>, SandboxStoreError> {
            if !self.bounded_transcript_reads
                && std::env::var(ROLLOUT_FLAG).as_deref() != Ok("true")
            {
                return Ok(None);
            }
            cma_core_store::agent_log_transcript::read_transcript_log(self.logs(), expected).await
        }
    }
}
mod agent_log_usage;
pub(crate) mod agent_observation;
mod agent_opening_reads;
pub(crate) mod agent_ownership;
mod agent_profiles;
mod agent_provenance;
mod agent_provenance_backfill;
mod agent_provenance_inventory;
mod agent_reads;
pub(crate) mod agent_receiver_pause;
pub(crate) mod agent_runtime_attachment;
mod agent_stop_runtime;
mod agent_task_status;
mod agent_title_claims;
mod agent_title_effect;
#[cfg(test)]
mod agent_title_rollback_tests;
use cma_core_store::agent_title_state;
mod agent_title_writes;
mod agent_titles;
mod agent_tool_open;
mod agent_worker_capacity;
mod agent_worker_reconcile;
mod agent_worker_store;
pub(crate) mod agent_worker_transaction;
pub(crate) mod retained_choice_warning;
pub(crate) use agent_worker_transaction::startup_open;
pub(crate) mod stale_turns;
pub(crate) use cma_core_store::transaction_barrier;
pub(crate) mod turn_timeouts;
#[cfg(test)]
pub(crate) use agent_worker_transaction::adoption_probe;
#[cfg(test)]
pub(crate) use agent_worker_transaction::skill_result_test_support;
mod agent_worktree_recovery;
mod agent_write_coordination;
pub(crate) use agent_ownership::admission::PUBLISH_CONNECTION_DEADLINE;
mod agents;
pub mod auth;
mod billing_authority;
mod bindings;
pub(crate) mod bot_setup_contexts;
pub(crate) mod bot_setups;
pub(crate) mod bots;
#[cfg(test)]
mod bots_mongo_integration_tests;
mod budget;
#[cfg(test)]
mod management_tests;
mod member_write_diagnostics {
    use cma_operation_runner::agent_ownership::member_write_diagnostics as runner;
    use layer2_core::diagnostic_context::DiagnosticContext;
    use mongodb::bson::Document;

    pub(crate) use cma_kit_mongo::transactions::driver_code;
    pub(super) type CommandTiming = runner::CommandTiming<StoreMemberDiagnostics>;
    pub(super) type MemberWrite = runner::MemberWrite<StoreMemberDiagnostics>;

    pub(crate) struct StoreMemberDiagnostics;

    impl runner::MemberWriteContext for StoreMemberDiagnostics {
        // formal: no decision — Observe the requested member under the existing transaction scope.
        fn session_mismatch(session: &Document, member: &str) -> bool {
            super::transaction_terminal::session_has_mismatched_member_permit(session, member)
        }

        // formal: no decision — Read the existing session's first permit for the diagnostic.
        fn first_permit(session: &Document) -> Option<u64> {
            super::transaction_terminal::admitted_permit_id(session)
        }

        // formal: no decision — Read the permit for the exact requested member.
        fn member_permit(session: &Document, member: &str) -> Option<u64> {
            super::transaction_terminal::admitted_permit_id_for_member(session, member)
        }

        // formal: no decision — Borrow the worker and phase labels of the current task.
        fn labels() -> (&'static str, &'static str) {
            let context = DiagnosticContext::current();
            (context.worker, context.phase)
        }
    }

    #[cfg(test)]
    mod tests {
        include!("member_write_diagnostics_tests.rs");
    }
}
mod read_transaction;
pub(crate) use budget::inventory as turn_budget_inventory;
#[cfg(test)]
pub(crate) mod budget_test_fixture;
mod channel_storage_retention;
mod checkpoint_capture;
mod checkpoint_objects;
mod checkpoint_storage;
mod checkpoints;
mod child_writer_claims;
mod codex_subscriptions;
mod connection_recovery_activity;
mod contention;
pub(crate) mod creation_outcomes;
mod default_profiles;
pub mod directory;
mod durability;
mod empty_discovery;
mod encryption;
pub(crate) mod legal_consents;
mod media_uploads;
mod online_backfill;
pub(crate) mod provenance_progress;
pub(crate) mod registration_capacity;
mod retained_consents;
mod segment_response;
mod transaction_scope;
/// Existing path of the guarded terminal commands in the core store crate.
pub(crate) mod transaction_terminal {
    pub(crate) use cma_core_store::transaction_terminal::{
        box_future, join_cleanup, kill_session, run_admitted, run_admitted_until_settled,
        session_is_admitted_for, with_member_permit, with_member_permit_until_settled,
        AdmittedTransaction, GuardedSession, GuardedTerminal, QuarantineCapacity, QuarantineScope,
        QuarantinedSession,
    };

    pub(super) use cma_core_store::transaction_terminal::guarded::{
        admitted_permit_id, admitted_permit_id_for_member, session_has_mismatched_member_permit,
    };

    #[cfg(test)]
    pub(crate) use cma_core_store::transaction_terminal::TerminalSession;

    #[cfg(test)]
    pub(crate) use cma_core_store::transaction_terminal::guarded::{
        track_cleanup, TERMINAL_CLEANUP,
    };
    #[cfg(test)]
    pub(crate) use cma_core_store::transaction_terminal::quarantine::{
        QuarantineCapacityExhausted, DEFAULT_QUARANTINE_CAPACITY,
    };

    #[cfg(test)]
    pub(crate) mod kill_fixture;
    #[cfg(test)]
    mod tests;
}
use cma_core_store::agent_log_storage::scan_telemetry::{cooperative_budget, execution_sections};
pub(crate) use segment_response::emit as emit_response_reads;

pub(crate) async fn backfill_progress_command(
    arguments: &[String],
) -> Option<Result<serde_json::Value, &'static str>> {
    if online_backfill::is_command(arguments) {
        Some(online_backfill::command(arguments).await)
    } else if provenance_progress::is_command(arguments) {
        Some(provenance_progress::command(arguments).await)
    } else {
        None
    }
}

// Retain legacy persistence contracts for migration verification; production
// Gateway records belong to the independently deployed Event Gateway.
#[cfg(test)]
mod gateway_interactions;
#[cfg(test)]
mod gateway_records;
#[cfg(test)]
mod gateway_records_mongo_integration_tests;
pub(crate) mod guild_events;
pub(crate) mod guild_launch;
pub(crate) mod guild_registrations;
pub(crate) mod guild_runs;
pub(crate) mod guild_shares;
pub(crate) mod guild_waits;
mod hierarchy;
#[allow(dead_code)] // Foundation primitives have no production capture worker.
pub(crate) mod home_backups;
mod launch_context;
#[cfg(test)]
mod launch_context_mongo_integration_tests;
pub(crate) mod launch_home_capacity;
pub(crate) mod ledger_census;
#[path = "ledger_collection_adapter.rs"]
pub(crate) mod ledger_collection;
mod ledger_collection_progress;
#[path = "ledger_retirement_backend.rs"]
pub(crate) mod ledger_retirement;
mod legacy_answer;
mod legacy_schema;
mod lifecycle_execution;
pub(crate) mod lifecycle_transaction;
mod marketplace;
#[cfg(test)]
mod marketplace_mongo_integration_tests;
mod marketplace_mutations;
mod marketplace_query;
mod marketplace_support;
mod marketplace_visibility;
pub(crate) mod measured_capture;
#[cfg(test)]
#[path = "message_feedback_test_fixture.rs"]
mod message_feedback;
pub(crate) mod migrations;
pub mod mongo;
pub(crate) mod runtime_switches;

fn mongo_request_unavailable(
    error: mongodb::error::Error,
) -> layer2_core::sandbox::store::SandboxStoreError {
    crate::startup::observe_mongo_request_error(&error);
    layer2_core::sandbox::store::SandboxStoreError::Unavailable(error.to_string())
}
mod mongo_diagnostics;
pub(crate) mod pending_launch_homes;
#[cfg(test)]
pub(crate) mod test_visibility;
#[cfg(test)]
pub(crate) use mongo_diagnostics::attach_readiness_fixture;
mod fresh_machine_origin;
mod managed_machine_origin;
pub(crate) mod mongo_latency;
pub(crate) mod mongo_read_telemetry;
pub(crate) mod native_prepared;
mod notification_reads;
pub(crate) mod native_retirement_action;
pub mod operation;
mod operator_profiles;
mod operator_sandboxes;
pub(crate) mod outbox_debts;
mod platform_write_coordination;
mod profile_documents;
mod profile_draft_admission;
#[cfg(test)]
mod profile_index_tests;
#[cfg(test)]
mod profile_initial_publication_mongo_tests;
mod profile_mongo;
#[cfg(test)]
mod profile_operator_mongo_integration_tests;
mod profile_pin_admission;
mod profile_references;
mod profiles;
pub(crate) mod request_limits;
mod resource_access;
mod retained_reopen;
pub(crate) mod retirement_archive;
mod sandbox_admission;
pub(crate) use sandbox_admission::atomic_create::HomeDispatch;
mod credit_admission_rules;
pub(crate) mod credit_stop;
#[cfg(test)]
pub(crate) mod sandbox_admission_mongo_integration_tests;
pub(crate) mod sandbox_billing;
pub(crate) mod sandbox_color_schema;
mod sandbox_controls;
mod sandbox_credit_admission_rules;
mod sandbox_credentials;
mod sandbox_events;
pub(crate) mod sandbox_maintenance;
mod sandbox_mongo;
#[cfg(test)]
mod sandbox_mongo_integration_tests;
mod snapshot_collection;
#[cfg(test)]
pub(crate) mod test_measurement;
#[cfg(test)]
mod worker_runtime_supervision_tests;
#[cfg(test)]
pub(crate) use sandbox_mongo_integration_tests::agent_worker_tests::reconciliation_context_tests::{
    retained_connection_agent, ReconnectAdapter,
};
#[cfg(test)]
pub(crate) use sandbox_mongo_integration_tests::capacity_fixtures::fill_normal_capacity as fill_agent_capacity_fixture;
#[cfg(test)]
pub(crate) const AGENT_STOP_CAPACITY_BYTES: usize = agent_log_integrity::STOP_AGENT_LOG_BYTES;
#[cfg(test)]
pub(crate) use sandbox_mongo_integration_tests::capacity_fixtures::fill_to as fill_agent_capacity_to_fixture;
#[cfg(test)]
pub(crate) use sandbox_mongo_integration_tests::capacity_fixtures::fingerprint as agent_capacity_fixture_fingerprint;
#[cfg(test)]
mod sandbox_operator_mongo_integration_tests;
mod sandbox_profiles;
mod sandbox_quarantine;
mod sandbox_reconciliation;
mod sandbox_sessions;
mod sandbox_transactions;
pub(crate) use sandbox_transactions::atomic_update::{
    ImageUpdateBatchDispatch, ImageUpdateEffect, ImageUpdatePermit, ImageUpdatePublication,
    ImageUpdateReopenChanges, ImageUpdateTargetFinality,
};
pub(crate) use sandbox_transactions::cold_allocation_custody::V2ExecutingHomeRecovery;
pub(crate) use sandbox_transactions::receiver_incarnation;
pub(crate) use sandbox_transactions::{LostIssuance, OwnedLeaseRenewal};
mod sandbox_unpublished_recovery;
pub(crate) mod sandbox_usage;
pub(crate) mod sandbox_usage_export;
mod sandbox_worker_store;
mod sandboxes;
#[cfg(test)]
mod sandboxes_tests;
pub(crate) mod schema;
#[cfg(test)]
mod stored_format_pins_tests;
#[cfg(test)]
pub(crate) async fn prepare_startup_floor_for_test(database: &mongodb::Database) {
    schema::floor_indexes::prepare_test_database(database).await;
}
/// Creates what the explicit Guild share schema step creates.
#[cfg(test)]
pub(crate) async fn prepare_guild_shares_for_test(database: &mongodb::Database) {
    for (_, index) in migrations::guild_shares::inspect(database).await.unwrap() {
        assert!(migrations::guild_shares::create(database, index)
            .await
            .unwrap());
    }
}
/// Creates what the explicit Guild launch schema step creates.
#[cfg(test)]
pub(crate) async fn prepare_guild_launch_for_test(database: &mongodb::Database) {
    for (collection, index) in migrations::guild_launch::inspect(database).await.unwrap() {
        assert!(
            migrations::guild_launch::create(database, collection, index)
                .await
                .unwrap()
        );
    }
}
/// Creates what the explicit Guild event schema step creates.
#[cfg(test)]
pub(crate) async fn prepare_guild_events_for_test(database: &mongodb::Database) {
    for (_, index) in migrations::guild_events::inspect(database).await.unwrap() {
        assert!(migrations::guild_events::create(database, index)
            .await
            .unwrap());
    }
}
/// Creates what the explicit Guild registration schema step creates.
#[cfg(test)]
pub(crate) async fn prepare_guild_registrations_for_test(database: &mongodb::Database) {
    for (_, index) in migrations::guild_registrations::inspect(database)
        .await
        .unwrap()
    {
        assert!(migrations::guild_registrations::create(database, index)
            .await
            .unwrap());
    }
}
/// Creates what the explicit Guild run schema step creates.
#[cfg(test)]
pub(crate) async fn prepare_guild_runs_for_test(database: &mongodb::Database) {
    for (_, index) in migrations::guild_runs::inspect(database).await.unwrap() {
        assert!(migrations::guild_runs::create(database, index)
            .await
            .unwrap());
    }
}
/// Creates what the explicit account notice schema step creates.
#[cfg(test)]
pub(crate) async fn prepare_account_notices_for_test(database: &mongodb::Database) {
    for (_, index) in migrations::account_notices::inspect(database)
        .await
        .unwrap()
    {
        assert!(migrations::account_notices::create(database, index)
            .await
            .unwrap());
    }
}
/// Creates what the explicit Guild launch mark schema step creates.
#[cfg(test)]
pub(crate) async fn prepare_guild_launch_marks_for_test(database: &mongodb::Database) {
    for (_, index) in migrations::guild_launch_marks::inspect(database)
        .await
        .unwrap()
    {
        assert!(migrations::guild_launch_marks::create(database, index)
            .await
            .unwrap());
    }
}
#[cfg(test)]
mod schema_mongo_integration_tests;
#[path = "segment_operator_adapter.rs"]
pub(crate) mod segment_operations;
pub mod settings;
mod settings_barrier;
pub(crate) use cma_platform::settings_defaults;
mod shared_child_capacity;
pub(crate) mod suggestion_control;
mod suggestions;
pub(crate) mod task_audit;
mod trigger_definitions;
mod trigger_first_messages;
mod work_claim_authority;
mod work_lease_parent;
mod work_lease_renewal;
mod work_lease_update;
mod work_publication;
mod work_schema;
pub(crate) use work_schema::ActiveReceiverPurpose;
pub(crate) mod worker_observations;
mod workspace_admission;
mod workspace_prepare_recovery;
mod workspace_profiles;
mod workspace_removal;
mod workspace_worker_store;
#[cfg(test)]
pub(crate) use workspace_worker_store::{WorkspacePublicationGate, WORKSPACE_PUBLICATION_GATE};
mod workspaces;
mod worktrees;

pub use activity::MongoActivityStore;
pub use admission_ceilings::MongoAdmissionCeilingsStore;
pub use admission_control::MongoAdmissionControlStore;
#[cfg(test)]
pub(crate) use agent_access_tools::fixtures as agent_access_fixtures;
pub(crate) use agent_access_tools::MongoAgentAccessToolSource;
pub(crate) use agent_lifecycle_operations::canary_admission as runtime_canary;
pub(crate) use agent_lifecycle_operations::canary_key;
pub(crate) use agent_lifecycle_operations::{
    CanaryProfiles, CreateResult, LifecycleAdmission, LifecycleBehavior, LifecycleCreateError,
    LifecycleInput, LifecycleLease, LifecycleRecord, LifecycleTakeover, MongoAgentLifecycleStore,
    PublicRepositoryPin, RepositoryAccessPin, DISCOVERY_BATCH, HEARTBEAT,
};
pub use auth::MongoAuthStore;
pub(crate) use bindings::{MongoBindingCredentials, MongoProviderToolSource};
pub use checkpoint_objects::MongoCheckpointObjectStore;
pub(crate) use checkpoint_storage::CheckpointBlobStore;
#[cfg(test)]
pub(crate) use checkpoint_storage::RetiredCheckpointStorage;
pub(crate) use codex_subscriptions::MongoSubscriptionStore;
pub(crate) use contention::backoff as contention_backoff;
pub(crate) use default_profiles::DefaultProfileSpec;
pub use directory::MongoUserDirectoryStore;
pub(crate) use encryption::AuthEncryptionKey;
pub(crate) use member_write_diagnostics::driver_code;
pub use mongo::MongoStores;
pub use operation::MongoOperationStore;
pub use registration_capacity::MongoRegistrationCapacityStore;
pub(crate) use sandbox_credentials::{
    custody::finalize_retired_credential_custody, MongoSandboxCredentialStore,
};
pub(crate) use sandbox_mongo::{
    commit_transaction, is_confirmed_body_retry, is_transient, start_transaction, CommitOutcome,
    TRANSACTION_ATTEMPTS,
};
pub use sandbox_mongo::{MongoProfileStore, MongoSandboxStore};
pub use settings::MongoPlatformSettingsStore;
pub use trigger_definitions::MongoTriggerDefinitionStore;

pub(crate) mod event_workers;
pub(crate) mod isolation;
mod legacy_finalization;
pub(crate) mod runtime_routing;

pub(crate) mod released_runtimes;
pub(crate) mod warm_pools_v2;

// Measured reporting read models (#1332); independent of lifecycle writes.
pub(crate) mod allocation_buckets;
pub(crate) mod sandbox_metric_bindings;
pub(crate) mod sandbox_metric_rollups;
pub(crate) mod sandbox_usage_rollups;
pub(crate) mod usage_reports;

#[cfg(test)]
pub(crate) async fn open_pointer_fixture_sandbox_store(
    database: &mongodb::Database,
    pin: String,
    released: std::sync::Arc<released_runtimes::StoreReleasedRuntime>,
) -> Result<MongoSandboxStore, layer2_core::StoreError> {
    let mut store = MongoSandboxStore::open(database.client(), database.name())
        .await?
        .with_managed_runtime_version(pin);
    store.released_lanes = Some(released.lanes.clone());
    Ok(store.with_released_runtime(released))
}

impl MongoSandboxStore {
    pub(crate) fn scoped_agent_startup_writes(
        self: &std::sync::Arc<Self>,
    ) -> Option<crate::sandbox::AgentStartupWrites> {
        let ownership = self.agent_ownership.clone()?;
        let custody = std::sync::Arc::new(
            agent_log_segments::startup_failure::MongoAgentStartupCustody::new(self.clone()),
        );
        Some(crate::sandbox::AgentStartupWrites::new(
            self.client.clone(),
            self.agents.clone(),
            custody,
            ownership,
        ))
    }
}
