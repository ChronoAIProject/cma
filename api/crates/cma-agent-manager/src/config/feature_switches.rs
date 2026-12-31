use crate::bundle_part::bundle_part_number;
use crate::feature_validation::{
    bundle_start, entry_refusal, pair_separator, strict_switch, BundleStart, EntryRefusal,
};
use crate::startup_gate_decision::{
    bundle_setting_kind, bundle_value, contains_switch_name, numbered_part_conflicts,
    standalone_conflicts, BundleSettingKind,
};
use std::{borrow::Cow, collections::BTreeMap};

const BUNDLE: &str = "CHRONO_FEATURE_SWITCHES";
const PART_PREFIX: &str = "CHRONO_FEATURE_SWITCHES_";
const MAX_BUNDLE_BYTES: usize = 16 * 1024;
const MAX_PART_BYTES: usize = 4 * 1024;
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
    "CHRONO_SANDBOX_PROFILE_READABILITY_ENABLED",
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
// formal: blocked — Read bundle sources in order and apply the proved conflict rules to map entries. | startup_boundary::bundle_parts_keep_canonical_numbering_and_source_precedence
pub fn with_bundle(
    mut lookup: impl FnMut(&str) -> Result<Option<String>, String>,
    names: impl IntoIterator<Item = String>,
) -> Result<impl FnMut(&str) -> Result<Option<String>, String>, String> {
    let raw = lookup(BUNDLE)?.unwrap_or_default();
    let mut bundled: BTreeMap<_, _> = parse(BUNDLE, &raw, MAX_BUNDLE_BYTES)?
        .into_iter()
        .map(|(key, value)| (key, (value, BUNDLE.to_owned())))
        .collect();

    for source in numbered_parts(names)?.into_values() {
        let Some(raw) = lookup(&source)? else {
            continue;
        };
        for (key, value) in parse(&source, &raw, MAX_PART_BYTES)? {
            let first = bundled.get(&key).map(|(_, source)| source);
            if numbered_part_conflicts(first.is_some()) {
                let first = first.expect("conflict has an earlier source");
                return Err(format!("{key} appears in both {first} and {source}"));
            }
            bundled.insert(key, (value, source.clone()));
        }
    }
    for (key, (_, source)) in &bundled {
        let numbered = source != BUNDLE;
        // Base entries are resolved later by the returned lookup, which gives
        // the standalone value precedence.
        let standalone = numbered && lookup(key)?.is_some();
        if standalone_conflicts(numbered, standalone) {
            return Err(format!(
                "{key} appears in both {source} and standalone variable {key}"
            ));
        }
    }

    for key in RETIRED {
        bundled.remove(*key);
    }
    Ok(move |key: &str| {
        let standalone = lookup(key)?.map(Cow::Owned);
        let fallback = bundled
            .get(key)
            .map(|(value, _)| Cow::Borrowed(value.as_str()));
        Ok(bundle_value(standalone, fallback).map(Cow::into_owned))
    })
}

// formal: blocked — Extract the part prefix and order names using the proved suffix parser. | startup_boundary::bundle_parts_keep_canonical_numbering_and_source_precedence
fn numbered_parts(
    names: impl IntoIterator<Item = String>,
) -> Result<BTreeMap<u64, String>, String> {
    let mut parts = BTreeMap::new();
    for name in names {
        let Some(suffix) = name.strip_prefix(PART_PREFIX) else {
            continue;
        };
        let number = bundle_part_number(suffix.as_bytes()).ok_or_else(|| {
            format!("{PART_PREFIX} requires a positive integer suffix without leading zeros")
        })?;
        parts.insert(number, name);
    }
    Ok(parts)
}

// formal: blocked — Decode switch entries and apply proved refusal precedence to the resulting map. | feature_bundles_report_empty_unknown_invalid_and_duplicate_entries
fn parse(source: &str, raw: &str, max_bytes: usize) -> Result<BTreeMap<String, String>, String> {
    let trimmed = if raw.len() <= max_bytes {
        raw.trim()
    } else {
        ""
    };
    let mut remaining = match bundle_start(raw.len(), max_bytes, trimmed.is_empty()) {
        BundleStart::Oversized => return Err(format!("{source} exceeds {max_bytes} bytes")),
        BundleStart::Empty => return Ok(BTreeMap::new()),
        BundleStart::Parse => Some(trimmed),
    };
    let mut settings = BTreeMap::new();
    let mut index = 0;
    while let Some(entry) = remaining {
        index += 1;
        let invalid = || format!("{source} entry {index} must be a key=value pair");
        let separator = pair_separator(entry.as_bytes()).ok_or_else(invalid)?;
        // An ASCII '=' cannot be part of a multibyte UTF-8 character.
        let name = entry[..separator].trim();
        let value = &entry[separator + 1..];
        let is_text = contains_switch_name(name, STRING_SETTINGS);
        let is_current = contains_switch_name(name, SUPPORTED);
        let is_retired = !is_current && contains_switch_name(name, RETIRED);
        let kind = bundle_setting_kind(is_text, is_current, is_retired);
        let string_setting = matches!(kind, BundleSettingKind::String);
        let boolean_setting = matches!(
            kind,
            BundleSettingKind::Boolean | BundleSettingKind::Retired
        );
        let parsed = if string_setting {
            parse_string(value)
        } else if boolean_setting {
            let (value, next) = value
                .split_once(',')
                .map_or((value, None), |(value, next)| (value, Some(next)));
            let value = value.trim();
            strict_switch(Some(value), false).map(|_| (value.to_owned(), next))
        } else {
            None
        };
        if let Some(refusal) = entry_refusal(
            string_setting,
            boolean_setting,
            parsed.is_some(),
            settings.contains_key(name),
        ) {
            return Err(match refusal {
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
            });
        }
        let (value, next) = parsed.expect("accepted switch value");
        settings.insert(name.to_owned(), value);
        remaining = next;
    }
    Ok(settings)
}

// formal: blocked — Decode an escaped JSON string and its delimiter using serde_json. | feature_bundles_report_empty_unknown_invalid_and_duplicate_entries
fn parse_string(raw: &str) -> Option<(String, Option<&str>)> {
    let mut values = serde_json::Deserializer::from_str(raw).into_iter::<String>();
    let value = values.next()?.ok()?;
    let rest = raw.get(values.byte_offset()..)?.trim_start();
    if rest.is_empty() {
        Some((value, None))
    } else {
        Some((value, Some(rest.strip_prefix(',')?)))
    }
}
