//! Audited namespace policies; see private maintainer guidance.
//! Empty means unsupported closure: ANY row refuses the archive, never omission.
#[derive(Clone, Copy, Debug)]
pub(super) enum Policy {
    Sandbox(&'static [&'static str]),
    Agent(&'static [&'static str]),
    Command,
    Budget,
    Activity,
    Documents,
    Independent,
    Empty,
}
use crate::store::legacy_schema::NATIVE_COLD_POOL_RETIREMENTS as COLD_POOL_RETIREMENTS;
use cma_service_migrations::{atomic_lifecycle as migration, warm_pool_v2};
use mongodb::bson::{doc, Document};
use std::sync::LazyLock;
use Policy::*;

// Operational recovery authority is checked in the census snapshot and has
// no archive payload. Leaving it out of the descriptor preserves old receipts.
pub(super) const OPERATIONAL_ONLY: &[&str] = &[migration::OUTBOX_DEBTS, migration::LEDGER];

pub(super) async fn require_settled_debt(
    db: &mongodb::Database,
    sandbox: &str,
    session: &mut mongodb::ClientSession,
) -> super::Result<()> {
    let unsettled = db
        .collection::<Document>(migration::OUTBOX_DEBTS)
        .find_one(blocking_debt(sandbox))
        .projection(doc! {"_id": 1})
        .max_time(std::time::Duration::from_secs(5))
        .session(session)
        .await
        .map_err(|_| super::REFUSED)?;
    if unsettled.is_some() {
        return Err(super::REFUSED);
    }
    Ok(())
}

fn blocking_debt(sandbox: &str) -> Document {
    // Aggregation expressions check the BSON value itself. Query equality
    // and query type checks can accept one element of a malformed array.
    doc! {"$expr": {"$or": [
        {"$ne": [{"$type": "$sandbox_id"}, "string"]},
        {"$eq": ["$sandbox_id", ""]},
        {"$and": [
            {"$eq": ["$sandbox_id", {"$literal": sandbox}]},
            {"$or": [
                {"$ne": [{"$type": "$status"}, "string"]},
                {"$ne": ["$status", "settled"]},
            ]},
        ]},
    ]}}
}

// Deployment release and pool retirement authority is independent of any Sandbox. Keep it out
// of the persisted census so the preceding build can read these archives.
pub(super) const DEPLOYMENT_ONLY: &[&str] = &[
    crate::store::released_runtimes::COLLECTION,
    crate::store::released_runtimes::TRANSITIONS_COLLECTION,
    COLD_POOL_RETIREMENTS,
    warm_pool_v2::LANE_RELEASES,
    warm_pool_v2::WARM_POOL_TARGETS_V2,
    warm_pool_v2::POOL_CLAIM_LEASES,
];

// Detached custody, report projections, and declared operational recovery
// collections have no Sandbox archive entry.
pub(super) static OUTSIDE_MANIFEST: LazyLock<Vec<&'static str>> = LazyLock::new(|| {
    [
        super::super::retained_consents::COLLECTION,
        crate::store::migrations::measured_custody::COLLECTION,
        crate::store::migrations::usage_projections::COLLECTION,
        crate::store::migrations::measured_batches::COLLECTION,
        crate::store::migrations::measured_index::PROJECTIONS,
        crate::store::migrations::measured_index::MANIFESTS,
        crate::store::migrations::measured_index::BATCHES,
        // Reconstructible proof over segmented source bytes. Segmented heads already refuse legacy archives.
        crate::store::agent_log_segments::active_proof::COLLECTION,
        // Legacy answer certificates are reconstructible from the archived source.
        crate::store::legacy_answer::COLLECTION,
        // A Guild share belongs to its owner and outlives any one Sandbox.
        crate::store::guild_shares::COLLECTION,
        // Launch grants, their uses, what is recorded against a use and
        // archive notices follow the share, not a Sandbox.
        crate::store::guild_launch::GRANTS,
        crate::store::guild_launch::USES,
        crate::store::guild_launch::MARKS,
        crate::store::guild_launch::ARCHIVE_TODOS,
        // A notice is about a person's account, not about a Sandbox.
        crate::store::account_notices::COLLECTION,
        // Inbox items, command receipts, read state and presentation receipts
        // stay with their account or broadcast when a linked Sandbox retires.
        cma_notifications::rules::NOTIFICATION_ITEMS,
        cma_notifications::rules::NOTIFICATION_COMMANDS,
        cma_notifications::rules::NOTIFICATION_USER_STATE,
        cma_notifications::rules::NOTIFICATION_RECEIPTS,
        cma_usage::credit_standing::CREDIT_STANDING_COLLECTION,
        // What a Guild workspace reported is about its work, not a Sandbox.
        crate::store::guild_events::COLLECTION,
        // What a workspace was told of a share is about the share, not a
        // Sandbox.
        crate::store::guild_registrations::COLLECTION,
        // Nor is the work a share holds from its workspace.
        crate::store::guild_runs::COLLECTION,
        // Account erasure control is bound to receipts, never to a Sandbox.
        crate::store::account_deletions::PROGRESS,
        crate::store::account_deletions::DRAIN_EVIDENCE,
        crate::store::account_erasure::qualification_record::QUALIFICATIONS,
    ]
    .into_iter()
    .chain(
        OPERATIONAL_ONLY
            .iter()
            .copied()
            .filter(|namespace| super::super::isolation::COLLECTIONS.contains(namespace)),
    )
    .collect()
});
pub(super) const AUDIT: &[(&str, Policy)] = &[
    ("account_deletions", Independent),
    ("account_deletion_events", Independent),
    (warm_pool_v2::LANE_RELEASES, Independent),
    (warm_pool_v2::WARM_POOL_TARGETS_V2, Independent),
    (warm_pool_v2::POOL_CLAIM_LEASES, Independent),
    ("model_budget_reservations", Budget),
    ("sandbox_metric_bindings", Sandbox(&["sandbox_id"])),
    ("sandbox_metric_rollups", Sandbox(&["sandbox_id"])),
    ("sandbox_usage_rollups", Sandbox(&["sandbox_id"])),
    (
        "sandbox_usage_allocation_buckets_v1",
        Sandbox(&["sandbox_id"]),
    ),
    ("sandbox_usage_reports", Empty),
    ("sandbox_usage_report_rows", Sandbox(&["sandbox_id"])),
    ("sandbox_usage_report_charts", Sandbox(&["sandbox_id"])),
    ("sandbox_usage_report_control", Independent),
    ("request_rate_limits", Independent),
    ("visitor_launch_days", Independent),
    ("cma_document_artifacts", Documents),
    ("cma_document_quotas", Independent),
    ("native_warm_pool_targets", Independent),
    (COLD_POOL_RETIREMENTS, Independent),
    ("released_runtimes", Independent),
    ("released_runtime_transitions", Independent),
    ("native_prepared_sandboxes", Empty),
    ("runtime_backend_routes", Sandbox(&["sandbox_id"])),
    ("activity", Activity),
    ("agent_artifacts", Agent(&["agent_id"])),
    // Global read-coordination epochs stay in place across Sandbox capture and
    // restore. Only database backup/recovery may restore these watermarks.
    ("agent_read_observers_v1", Independent),
    ("agent_channel_usage", Agent(&["_id"])),
    ("agent_suggestions", Agent(&["agent_id"])),
    ("agent_command_orders", Agent(&["_id"])),
    ("agent_commands", Agent(&["agent_id"])),
    ("agent_creation_provenance", Sandbox(&["record.sandbox_id"])),
    ("agent_access_tools", Agent(&["agent_id"])),
    (
        "agent_access_requests",
        Sandbox(&["record.requester.sandbox_id"]),
    ),
    ("agent_log", Agent(&["agent_id"])),
    // The archive's legacy closure cannot certify segmented histories or their
    // retained publication/recovery authority. Nonempty sidecars must refuse.
    ("agent_log_heads", Empty),
    ("agent_log_segments", Empty),
    ("agent_log_publications", Empty),
    ("agent_log_projections", Empty),
    ("agent_log_evidence", Empty),
    ("agent_log_audits", Empty),
    ("agent_log_gates", Empty),
    ("agent_log_admissions", Empty),
    ("agent_capacity_recovery_work", Empty),
    ("agent_message_feedback", Agent(&["agent_id"])),
    ("agent_lifecycle_operations", Sandbox(&["sandbox_id"])),
    ("agent_profile_revisions", Independent),
    ("agent_profiles", Independent),
    ("agent_reuse_bindings", Sandbox(&["sandbox_id"])),
    ("agents", Sandbox(&["sandbox_id"])),
    ("auth_api_bearers", Independent),
    ("auth_actor_links", Empty),
    ("auth_nyxid_proxy_grants", Independent),
    ("auth_browser_logins", Independent),
    ("auth_login_attempts", Independent),
    ("auth_subjects", Independent),
    ("binding_conversations", Empty),
    ("binding_event_media_uploads", Empty),
    ("bot_setups", Empty),
    ("bot_setup_contexts", Empty),
    ("bots", Empty),
    ("bridge_allocation_heads", Empty),
    ("bridge_allocations", Empty),
    ("bridge_callback_dispositions", Empty),
    ("bridge_callback_inbox", Empty),
    ("bridge_callback_platform_messages", Empty),
    ("bridge_callback_rates", Empty),
    ("bridge_callback_receipts", Empty),
    ("bridge_callback_replies", Empty),
    ("bridge_channel_capabilities", Empty),
    ("bridge_channel_control_aliases", Empty),
    ("bridge_channel_control_intents", Empty),
    ("bridge_channel_control_references", Empty),
    ("bridge_credentials", Empty),
    ("bridge_definition_receipts", Empty),
    ("bridge_definitions", Empty),
    ("bridge_invoke_audits", Empty),
    ("bridge_invoke_grants", Empty),
    ("bridge_invoke_receipts", Empty),
    ("bridge_outbox_audits", Empty),
    ("bridge_outbox_heads", Empty),
    ("bridge_outbox_invocations", Empty),
    ("bridge_outbox_items", Empty),
    ("bridge_outbox_recoveries", Empty),
    ("bridge_outbox_scans", Empty),
    ("bridge_outbox_send_rates", Empty),
    ("bridge_partition_command_receipts", Empty),
    ("bridge_refused_control_aliases", Empty),
    ("bridge_refused_control_intents", Empty),
    ("bridge_source_control_audits", Empty),
    ("bridge_source_control_policies", Empty),
    ("bridge_source_control_receipts", Empty),
    ("bridge_text_attachments", Empty),
    ("channel_child_cleanup_job_admissions_v1", Empty),
    ("channel_child_cleanup_jobs_v1", Empty),
    ("channel_command_revival_audits", Empty),
    ("channel_credential_renewal_audits", Empty),
    ("channel_history_references", Empty),
    ("channel_lifecycle_credential_audits", Empty),
    ("channel_mint_orphan_audits", Empty),
    ("channel_mint_orphans", Empty),
    ("channel_provider_dispatch_journals", Empty),
    ("channel_provider_finality_receipts", Empty),
    ("channel_provider_teardown_receipts", Empty),
    ("channel_retirement_audits", Empty),
    ("channel_retirement_finalizations", Empty),
    ("channel_reuse_cleanup_admission_audits", Empty),
    ("channel_reuse_cleanup_admissions", Empty),
    ("channel_reuse_cleanup_audits", Empty),
    ("channel_reuse_cleanup_removal_audits", Empty),
    ("channel_reuse_cleanup_requests", Empty),
    ("channel_reuse_cleanup_tombstones", Empty),
    ("channel_usage_events", Agent(&["agent_id"])),
    ("checkpoint_archive_gates", Empty),
    ("checkpoint_archive_tombstones", Empty),
    ("checkpoint_objects", Empty),
    ("checkpoints", Empty),
    ("codex_subscription_connections", Independent),
    ("event_worker_profiles", Independent),
    ("event_worker_profile_revisions", Independent),
    ("command_authorization_audits", Command),
    ("operation_claims", Empty),
    ("owned_workspace_cleanup_audits_v1", Empty),
    ("owned_workspace_cleanup_consents_v1", Empty),
    ("owned_workspace_cleanup_jobs_v1", Empty),
    ("owned_workspace_cleanup_tombstones_v1", Empty),
    ("platform_settings", Independent),
    ("provider_bindings", Empty),
    ("provider_binding_preparations", Empty),
    ("provider_tool_opens", Empty),
    ("provider_tool_relays", Empty),
    // Serialized execution records lack a qualified per-Sandbox archive closure.
    ("resource_execution_effects_v1", Empty),
    ("resource_execution_grants_v1", Empty),
    ("resource_execution_records_v1", Empty),
    ("resource_policies", Sandbox(&["_id"])),
    ("resource_revocation_operations_v1", Empty),
    ("resource_share_commands", Sandbox(&["sandbox_id"])),
    ("resource_shares", Sandbox(&["sandbox_id"])),
    ("sandbox_admissions", Independent),
    (super::super::creation_outcomes::COLLECTION, Independent),
    ("sandbox_billing_state", Sandbox(&["_id"])),
    ("sandbox_colors", Empty),
    ("sandbox_controls", Sandbox(&["sandbox_id"])),
    // Legacy archive/restore cannot retire a retained no-resend obligation.
    ("sandbox_credential_issuance", Empty),
    ("sandbox_credential_revocations", Sandbox(&["sandbox_id"])),
    ("sandbox_credentials", Sandbox(&["sandbox_id"])),
    ("sandbox_events", Sandbox(&["sandbox_id"])),
    ("sandbox_usage", Sandbox(&["_id"])),
    ("sandbox_usage_events", Sandbox(&["sandbox_id"])),
    ("sandbox_usage_captures_v1", Empty),
    ("sandbox_usage_evidence_v1", Empty),
    ("sandbox_usage_outbox_v1", Empty),
    ("sandbox_usage_streams_v1", Empty),
    ("sandbox_usage_inventory_v1", Empty),
    ("sandbox_profile_revisions", Independent),
    ("sandbox_profiles", Independent),
    ("sandbox_retained_availability", Sandbox(&["_id"])),
    ("sandbox_sessions", Sandbox(&["sandbox_id"])),
    ("sandboxes", Sandbox(&["_id"])),
    ("home_backup_schedules", Sandbox(&["_id"])),
    ("home_backups", Sandbox(&["sandbox_id"])),
    ("service_connection_handoffs", Empty),
    ("trigger_definition_revisions", Empty),
    ("trigger_definitions", Empty),
    ("trigger_first_message_bindings", Agent(&["agent_id"])),
    ("trigger_launch_events", Empty),
    ("trigger_launch_input_protocols", Empty),
    ("trigger_launches", Empty),
    ("users", Independent),
    ("warm_sandboxes", Empty),
    ("workspace_profile_revisions", Independent),
    ("workspace_profiles", Independent),
    ("workspaces", Sandbox(&["sandbox_id"])),
    ("worktrees", Sandbox(&["sandbox_id"])),
];
