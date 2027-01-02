use crate::feature_bundle_decision::{
    bundle_boolean, bundle_entry_number, bundle_entry_value, bundle_input, bundle_key_kind, bundle_pair_fields, bundle_retired_lookup,
    bundle_source_limit, bundle_standalone_source, bundle_suffix, numbered_bundle_sources,
    BundleInput, BundleSuffix,
};
use crate::feature_validation::EntryRefusal;
use crate::startup_gate_decision::{bundle_value, numbered_part_conflicts, BundleSettingKind};
use std::{borrow::Cow, collections::BTreeMap};

const BUNDLE: &str = "CHRONO_FEATURE_SWITCHES";
const PART_PREFIX: &str = "CHRONO_FEATURE_SWITCHES_";
// Older deploy bundles can carry these boolean keys during the rollout.
const RETIRED: &[&str] = &[
    "CHRONO_IMAGE_MANAGER_RETIREMENT_ENABLED",
    "CHRONO_AM_EMPTY_WARM_POOL_STARTUP_ENABLED",
    "CHRONO_FIXED_PIN_COLD_POOL_DISCOVERY_ENABLED",
];

const STRING_SETTINGS: &[&str] = &[
    "CHRONO_ACTIVITY_GATEWAY_AUDIT_SUBJECT",
    "CHRONO_MANAGED_MACHINE_RUNTIME_UPDATES",
];

// Each switch uses the startup lookup on its serving path. Switches that also
// drive independent environment readers, such as role generation, stay standalone.
const SUPPORTED: &[&str] = &[
    "CHRONO_ACCESS_SNAPSHOT_SESSION_ENABLED",
    "CHRONO_ACCOUNT_DELETION_ENABLED",
    "CHRONO_ACCOUNT_PRIVACY_EXPORT_ENABLED",
    "CHRONO_ACTIVITY_INGRESS_AUDIT_ENABLED",
    "CHRONO_ADMIN_RUNTIME_INVENTORY_ENABLED",
    "CHRONO_ADMISSION_CEILINGS_WRITES_ENABLED",
    "CHRONO_ADMISSION_CONTROL_WRITES_ENABLED",
    "CHRONO_AGENT_APPROVAL_BOUNDED_READS_ENABLED",
    "CHRONO_AGENT_CAPACITY_RECOVERY_ENABLED",
    "CHRONO_AGENT_CLEANUP_CONTINUATION_ENABLED",
    "CHRONO_AGENT_CLOSE_RETRY_BOUNDED_ENABLED",
    "CHRONO_AGENT_CONFIRMED_OPEN_CLOSE_ENABLED",
    "CHRONO_AGENT_CONTROL_ADMISSION_ENABLED",
    "CHRONO_AGENT_ENVIRONMENT_ASYNC_ENABLED",
    "CHRONO_AGENT_EVENT_PAGE_SINGLE_FENCE_ENABLED",
    "CHRONO_AGENT_EVENT_STREAM_WAKE_ENABLED",
    "CHRONO_AGENT_FILE_PREVIEW_PEER_IDENTITY_ENABLED",
    "CHRONO_AGENT_FILE_READ_TIMINGS_ENABLED",
    "CHRONO_AGENT_FILE_RENAME_ENABLED",
    "CHRONO_AGENT_FILE_SINGLE_EXCHANGE_ENABLED",
    "CHRONO_AGENT_FILE_WRITE_HANDOFF_ENABLED",
    "CHRONO_AGENT_INCREMENTAL_TEXT_ENABLED",
    "CHRONO_AGENT_INSPECTION_PARKING_ENABLED",
    "CHRONO_AGENT_LIVE_BUFFER_BUDGET_ENABLED",
    "CHRONO_AGENT_LEGACY_ANSWER_PROOFS_ENABLED",
    "CHRONO_AGENT_LOG_ACTIVE_PROOFS_ENABLED",
    "CHRONO_AGENT_LOG_SCAN_COOPERATIVE_ENABLED",
    "CHRONO_AGENT_LOG_SEGMENT_ADOPTION_ENABLED",
    "CHRONO_AGENT_MANAGER_FAILURE_CONTAINMENT_ENABLED",
    "CHRONO_AGENT_MODEL_CREDIT_REQUIRED",
    "CHRONO_AGENT_MODEL_DISCOVERY_CACHE_ENABLED",
    "CHRONO_AGENT_OUTPUT_QUIET_COALESCE_ENABLED",
    "CHRONO_AGENT_OWNERSHIP_RETRY_HINT_ENABLED",
    "CHRONO_AGENT_OWNER_STOP_SETTLEMENT_ENABLED",
    "CHRONO_AGENT_PARENT_NOT_READY_PACING_ENABLED",
    "CHRONO_AGENT_RECONCILIATION_DEFER_FOREIGN_OWNERSHIP_ENABLED",
    "CHRONO_AGENT_RECONCILIATION_EVENT_DRIVEN_ENABLED",
    "CHRONO_AGENT_RECONCILIATION_IDLE_PACING_ENABLED",
    "CHRONO_AGENT_DISCOVERY_IDLE_PACING_ENABLED",
    "CHRONO_AGENT_RECONCILIATION_RESUME_ENABLED",
    "CHRONO_AGENT_RECONCILIATION_SKIP_INELIGIBLE_OWNERSHIP_ENABLED",
    "CHRONO_AGENT_RECONCILIATION_VALIDATION_REUSE_ENABLED",
    "CHRONO_AGENT_RESPONSE_BOUNDED_READS_ENABLED",
    "CHRONO_AGENT_RETRY_SINGLE_MARKER_ENABLED",
    "CHRONO_AGENT_SESSION_GUIDANCE_V4_ENABLED",
    "CHRONO_AGENT_SESSION_GUIDANCE_V5_ENABLED",
    "CHRONO_AGENT_SESSION_GUIDANCE_V6_ENABLED",
    "CHRONO_AGENT_SESSION_GUIDANCE_V7_ENABLED",
    "CHRONO_AGENT_SESSION_GUIDANCE_V8_ENABLED",
    "CHRONO_PUBLIC_GITHUB_READS_V1_ENABLED",
    "CHRONO_REQUESTABLE_SERVICE_CATALOG_V1_ENABLED",
    "CHRONO_AGENT_SETTINGS_OWNER_RELAY_ENABLED",
    "CHRONO_AGENT_SHARED_OBSERVATION_ENABLED",
    "CHRONO_AGENT_SKILL_UPGRADE_ENABLED",
    "CHRONO_AGENT_STARTUP_SIBLING_HOLD_ENABLED",
    "CHRONO_AGENT_TITLE_BOUNDED_READS_ENABLED",
    "CHRONO_AGENT_TRANSCRIPT_BOUNDED_READS_ENABLED",
    "CHRONO_AGENT_USAGE_BOUNDED_READS_ENABLED",
    "CHRONO_AGUI_BOUNDED_REPLAY_ENABLED",
    "CHRONO_AM_BATCH_OWNERSHIP_RENEWAL",
    "CHRONO_AM_MEMBER_WRITE_ADMISSION_ENABLED",
    "CHRONO_AM_STARTUP_HEALTH_SERVING_ENABLED",
    "CHRONO_BINDING_CONVERSATION_RESET_ENABLED",
    "CHRONO_AUTOMATIC_NOTIFICATIONS_ENABLED",
    "CHRONO_NOTIFICATIONS_ENABLED",
    "CHRONO_BINDING_DIAGNOSTICS_ENABLED",
    "CHRONO_BOT_EFFECT_RESERVATIONS_ENABLED",
    "CHRONO_BOUNDED_INACTIVITY_LEGACY_LOG_ENABLED",
    "CHRONO_CMAEG_BINDING_PREPARATION_ENABLED",
    "CHRONO_CMAEG_CONTEXT_DIAGNOSTICS_ENABLED",
    "CHRONO_CMAEG_RETAINED_CONTEXT_LOOKUP_ENABLED",
    "CHRONO_COMMAND_CANCEL_WAKE_ENABLED",
    "CHRONO_CREATE_REFUSAL_EVIDENCE_ENABLED",
    "CHRONO_DOCUMENT_DELETION_ENABLED",
    "CHRONO_DOCUMENT_OBJECT_DELETION_ENABLED",
    "CHRONO_DOCUMENT_QUOTAS_ENABLED",
    "CHRONO_DOCUMENT_RECLAIM_ENABLED",
    "CHRONO_DOCUMENT_REVOCATION_RESERVE_ENABLED",
    "CHRONO_DOCUMENT_SOURCE_COMMITS_ENABLED",
    "CHRONO_DOCUMENT_STORAGE_RESILIENCE_ENABLED",
    "CHRONO_EMPTY_DISCOVERY_COALESCING_ENABLED",
    "CHRONO_ERASURE_RETAIN_LEGAL_CONSENTS",
    "CHRONO_FRESH_MACHINE_IMAGE_ORIGIN_ENABLED",
    "CHRONO_GITHUB_CONNECTION_APPROVAL_ENABLED",
    "CHRONO_GITHUB_CONNECTION_RECOVERY_ENABLED",
    "CHRONO_GITHUB_REPOSITORY_PREFLIGHT_ENABLED",
    "CHRONO_GUILD_ACCESS_WAITS_ENABLED",
    "CHRONO_GUILD_LAUNCH_ENABLED",
    "CHRONO_GUILD_RUNTIME_ENABLED",
    "CHRONO_GUILD_SHARES_ENABLED",
    "CHRONO_HOME_BACKUP_ENABLED",
    "CHRONO_HOME_BACKUP_EXPIRY_ENABLED",
    "CHRONO_IDENTITY_EVENTS_ENABLED",
    "CHRONO_INGRESS_COORDINATOR_ENABLED",
    "CHRONO_MODEL_BUDGET_WRITES_ENABLED",
    "CHRONO_OWNER_DAY_TIMEZONE_CATALOG_ENABLED",
    "CHRONO_MODEL_REQUEST_BUDGET_WRITES_ENABLED",
    "CHRONO_NATIVE_CLOSE_AGENT_LANE_ENABLED",
    "CHRONO_NATIVE_PREPARED_GUIDANCE_ALIGNMENT_ENABLED",
    "CHRONO_NATIVE_RETIREMENT_CAPTURE_ENABLED",
    "CHRONO_NATIVE_RETIREMENT_FINALITY_ENABLED",
    "CHRONO_NYXID_PROXY_ENABLED",
    "CHRONO_NYXID_PROXY_REPLAY_PRINCIPAL_ENABLED",
    "CHRONO_NYXID_PROXY_REQUIRE_REQUEST_PROOF",
    "CHRONO_NYXID_RESOURCE_REQUEST_ENABLED",
    "CHRONO_OWNER_AGENT_RESTART_ENABLED",
    "CHRONO_PENDING_HOME_RECONCILIATION_ENABLED",
    "CHRONO_PLATFORM_COUNTER_SHARDS_ENABLED",
    "CHRONO_PLATFORM_SPEND_WRITES_ENABLED",
    "CHRONO_PUBLIC_REPOSITORY_SNAPSHOT_ENABLED",
    "CHRONO_READ_FRAME_BUDGET_ENABLED",
    "CHRONO_RECEIVER_HOUSEKEEPING_CONTAINMENT_ENABLED",
    "CHRONO_RESOURCE_LIST_BATCH_READS_ENABLED",
    "CHRONO_RESPONSE_PAGED_EVENTS_ENABLED",
    "CHRONO_RETAINED_REOPEN_ENABLED",
    "CHRONO_RETAINED_REPEAT_REOPEN_ENABLED",
    "CHRONO_RETAINED_RUNTIME_TRANSITIONS_ENABLED",
    "CHRONO_RETAINED_SUSPENDED_REOPEN_ENABLED",
    "CHRONO_RETIREMENT_REAUTHORIZATION_ENABLED",
    "CHRONO_REVIEWED_SANDBOX_RETIREMENT_ENABLED",
    "CHRONO_RUNTIME_IMAGE_ORIGIN_ENABLED",
    "CHRONO_RUNTIME_JSON_RETENTION_BOUNDS_ENABLED",
    "CHRONO_RUNTIME_LOSS_BOUNDED_PROOF_ENABLED",
    "CHRONO_RUNTIME_MIGRATION_ENABLED",
    "CHRONO_RUNTIME_OUTPUT_JSON_BUDGET_ENABLED",
    "CHRONO_RUNTIME_PERMISSION_BOUNDS_ENABLED",
    "CHRONO_RUNTIME_POINTER_ENABLED",
    "CHRONO_RUNTIME_RAW_OUTPUT_BOUNDS_ENABLED",
    "CHRONO_RUNTIME_SHARED_OUTPUT_ENABLED",
    "CHRONO_RUNTIME_UPDATE_RELAY_BOUNDED_ENABLED",
    "CHRONO_RUNTIME_UPDATE_REOPEN_OUTPUT_REFUSAL_ENABLED",
    "CHRONO_SANDBOX_AGENT_PROJECTION_ENABLED",
    "CHRONO_SANDBOX_BATCHED_READS_ENABLED",
    "CHRONO_SANDBOX_BINDING_HOLD_METRICS_ENABLED",
    "CHRONO_SANDBOX_CREATION_OUTCOME_LEGACY_CUSTODY",
    "CHRONO_SANDBOX_CREATION_OUTCOME_LOOKUP_ENABLED",
    "CHRONO_SANDBOX_DETAIL_ENRICHMENT_CONCURRENT_ENABLED",
    "CHRONO_SANDBOX_NATIVE_CREATE_RETRY_ENABLED",
    "CHRONO_SANDBOX_NATIVE_HOME_READINESS_RECHECK_ENABLED",
    "CHRONO_SANDBOX_NATIVE_INSTALL_FALLBACK_ENABLED",
    "CHRONO_SANDBOX_PREPARED_CREATE_ENGINE_ENABLED",
    "CHRONO_SANDBOX_PROFILE_READABILITY_ENABLED",
    "CHRONO_SANDBOX_PROVISION_ENGINE_ENABLED",
    "CHRONO_SANDBOX_RECONCILIATION_RESERVED_LANE_ENABLED",
    "CHRONO_SANDBOX_RUNTIME_STARTUP_BREAKER_ENABLED",
    "CHRONO_SANDBOX_SNAPSHOT_READS_ENABLED",
    "CHRONO_SERVER_RATE_ANONYMOUS_PUBLIC_ENABLED",
    "CHRONO_SERVER_RATE_CONTROL_ENABLED",
    "CHRONO_SERVER_RATE_RESPONSE_INPUT_ENABLED",
    "CHRONO_SERVICE_AUTHORIZATION_ENABLED",
    "CHRONO_SILENT_SIGN_IN_ENABLED",
    "CHRONO_STALE_TURN_RECONCILIATION_ENABLED",
    "CHRONO_STALE_TURN_TERMINAL_ENABLED",
    "CHRONO_STARTUP_DOCUMENT_CONTAINMENT_ENABLED",
    "CHRONO_STARTUP_NATIVE_HOME_HOLD_ENABLED",
    "CHRONO_STRICT_INACTIVITY_SESSION_EVIDENCE_ENABLED",
    "CHRONO_TRIGGER_COMMAND_ADMISSION_ENABLED",
    "CHRONO_USAGE_ALLOCATION_ROLLUPS_ENABLED",
    "CHRONO_USAGE_METRICS_ENABLED",
    "CHRONO_USAGE_REPORT_AGGREGATE_PROJECTIONS_ENABLED",
    "CHRONO_USAGE_REPORT_VIEWS_ENABLED",
    "CHRONO_USAGE_SIGNED_CURSORS_ENABLED",
    "CHRONO_USAGE_SNAPSHOT_CURSORS_ENABLED",
    "CHRONO_USAGE_STRICT_CURSORS_ENABLED",
    "CHRONO_V2_UI_TRANSPORT_ENABLED",
    "CHRONO_VISITOR_LAUNCH_ADMISSION_ENABLED",
    "CHRONO_VISITOR_TWO_SANDBOX_DEFAULTS_ENABLED",
    "CHRONO_WORKSPACE_AUTHORITY_RETRY_ENABLED",
    "CHRONO_WORKSPACE_RENEWAL_FENCE_REUSE_ENABLED",
    "CHRONO_WORK_RETRY_POLICY_ENABLED",
];

// formal: blocked — Enumerate Unicode configuration names from the operating system. | startup_boundary::bundle_parts_keep_canonical_numbering_and_source_precedence
pub fn env_names() -> impl Iterator<Item = String> {
    std::env::vars_os().filter_map(|(name, _)| name.into_string().ok())
}

/// Parse the original bundle and the numbered parts in ascending order. A
/// standalone setting can override the original bundle. Numbered entries
/// require one source per switch.
// formal: blocked — Read the source order from numbered_bundle_sources, then apply numbered_part_conflicts, bundle_standalone_source, bundle_retired_lookup and bundle_value. | startup_boundary::bundle_parts_keep_canonical_numbering_and_source_precedence
pub fn with_bundle(
    mut lookup: impl FnMut(&str) -> Result<Option<String>, String>,
    names: impl IntoIterator<Item = String>,
) -> Result<impl FnMut(&str) -> Result<Option<String>, String>, String> {
    let raw = lookup(BUNDLE)?.unwrap_or_default();
    let mut bundled: BTreeMap<_, _> = parse(BUNDLE, &raw)?
        .into_iter()
        .map(|(key, value)| (key, (value, BUNDLE.to_owned())))
        .collect();

    for (_, source) in numbered_bundle_sources(&names.into_iter().collect::<Vec<_>>()).ok_or_else(|| {
        format!("{PART_PREFIX} requires a positive integer suffix without leading zeros")
    })? {
        let Some(raw) = lookup(&source)? else {
            continue;
        };
        for (key, value) in parse(&source, &raw)? {
            let first = bundled.get(&key).map(|(_, source)| source);
            if numbered_part_conflicts(first.is_some()) {
                let first = first.expect("conflict has an earlier source");
                return Err(format!("{key} appears in both {first} and {source}"));
            }
            bundled.insert(key, (value, source.clone()));
        }
    }
    for (key, (_, source)) in &bundled {
        // Base entries are resolved later by the returned lookup, which gives
        // the standalone value precedence.
        let Some(source) = bundle_standalone_source(source) else {
            continue;
        };
        if lookup(key)?.is_some() {
            return Err(format!(
                "{key} appears in both {source} and standalone variable {key}"
            ));
        }
    }

    Ok(move |key: &str| {
        let standalone = lookup(key)?.map(Cow::Owned);
        let fallback = bundle_retired_lookup(
            key,
            RETIRED,
            bundled.get(key).map(|(value, _)| value.as_str()),
        ).map(Cow::Borrowed);
        Ok(bundle_value(standalone, fallback).map(Cow::into_owned))
    })
}

// formal: blocked — Apply bundle_input, bundle_entry_number, bundle_pair_fields and bundle_entry_value around the JSON decoder. | feature_bundles_report_empty_unknown_invalid_and_duplicate_entries
fn parse(source: &str, raw: &str) -> Result<BTreeMap<String, String>, String> {
    let max_bytes = bundle_source_limit(source);
    let input = match bundle_input(raw, max_bytes) {
        BundleInput::Oversized => return Err(format!("{source} exceeds {max_bytes} bytes")),
        BundleInput::Empty => return Ok(BTreeMap::new()),
        BundleInput::Parse(input) => input,
    };
    let mut remaining = Some(input.as_str());
    let mut settings: BTreeMap<String, String> = BTreeMap::new();
    let mut index = 0;
    while let Some(entry) = remaining {
        index = bundle_entry_number(index).expect("bundle entry count is bounded by its bytes");
        let invalid = || format!("{source} entry {index} must be a key=value pair");
        let (raw_name, value) = bundle_pair_fields(entry).ok_or_else(invalid)?;
        let trimmed_name = crate::config_list_decision::config_nonblank(raw_name);
        let name = trimmed_name.as_deref().unwrap_or_default();
        let kind = bundle_key_kind(name, STRING_SETTINGS, SUPPORTED, RETIRED);
        let parsed = match kind {
            BundleSettingKind::String => parse_string(value),
            BundleSettingKind::Boolean | BundleSettingKind::Retired => bundle_boolean(value),
            BundleSettingKind::Unsupported => None,
        };
        let previous = settings.get(name).map(String::as_str);
        let (value, next) = bundle_entry_value(kind, parsed, previous).map_err(|refusal| {
            match refusal {
                EntryRefusal::Unsupported => {
                    format!("{source} entry {index} has an unsupported switch")
                }
                EntryRefusal::JsonString => {
                    format!("{source} entry {index} must use a JSON string value for {name}")
                }
                EntryRefusal::Boolean => {
                    format!("{source} entry {index} must set {name} to true or false")
                }
                EntryRefusal::Duplicate => format!("{source} entry {index} repeats {name}"),
            }
        })?;
        settings.insert(name.to_owned(), value);
        remaining = next;
    }
    Ok(settings)
}

// formal: blocked — Use the JSON codec's offset and apply bundle_suffix to the remainder. | feature_bundles_report_empty_unknown_invalid_and_duplicate_entries
fn parse_string(raw: &str) -> Option<(String, Option<&str>)> {
    let mut values = serde_json::Deserializer::from_str(raw).into_iter::<String>();
    let value = values.next()?.ok()?;
    let rest = raw.get(values.byte_offset()..)?;
    match bundle_suffix(rest) {
        BundleSuffix::End => Some((value, None)),
        BundleSuffix::Invalid => None,
        BundleSuffix::AfterComma(count) => Some((value, Some(rest.get(count..)?))),
    }
}
