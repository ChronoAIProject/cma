//! Admission and measured custody decisions for explicit operator commands.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("measured_capture_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum MeasuredBatch {
    Freeze,
    Evidence,
    Period,
    Replay,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum MeasuredRoute<'a> {
    Backfill(Option<&'a str>),
    Certify,
    Batch(MeasuredBatch),
    Preview,
    Capture,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MeasuredWindow {
    pub from: u64,
    pub to: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MeasuredWindowInput<'a> {
    pub target: &'a str,
    pub from: &'a str,
    pub to: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MeasuredBatchInput<'a> {
    pub file: &'a str,
    pub destination: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum MeasuredDeadline {
    Preview,
    Capture,
    Batch,
    Index,
}

pub const AUTHORITY: &str = "measured capture requires isolated append-only custody authority";
pub const INVALID: &str =
    "measured capture requires one Sandbox and a past window of at most 900 seconds";
pub const PREVIEW_INVALID: &str =
    "measured preview requires one physical sample ID and a past window of at most 900 seconds";

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures measured_writer_floor_rule(observed, result)))]
pub fn measured_writer_floor<Floor, Unreadable>(
    observed: Result<Option<Floor>, Unreadable>,
) -> Result<Option<Floor>, &'static str> {
    match observed {
        Ok(floor) => Ok(floor),
        Err(_) => Err(AUTHORITY),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures measured_route_rule(arguments@, route)))]
pub fn measured_route(arguments: &[String]) -> MeasuredRoute<'_> {
    let Some(first) = arguments.first() else {
        return MeasuredRoute::Capture;
    };
    let first = first.as_str();
    if first == "--measured-index-backfill" && arguments.len() == 2 {
        MeasuredRoute::Backfill(Some(arguments[1].as_str()))
    } else if first == "--measured-index-backfill" && arguments.len() == 1 {
        MeasuredRoute::Backfill(None)
    } else if first == "--measured-index-certify" && arguments.len() == 1 {
        MeasuredRoute::Certify
    } else if first == "--measured-freeze" {
        MeasuredRoute::Batch(MeasuredBatch::Freeze)
    } else if first == "--measured-evidence-read" {
        MeasuredRoute::Batch(MeasuredBatch::Evidence)
    } else if first == "--measured-period-read" {
        MeasuredRoute::Batch(MeasuredBatch::Period)
    } else if first == "--measured-period-replay" {
        MeasuredRoute::Batch(MeasuredBatch::Replay)
    } else if first == "--measured-preview" {
        MeasuredRoute::Preview
    } else {
        MeasuredRoute::Capture
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(input => ensures measured_window_input_rule(arguments@, preview, input)))]
pub fn measured_window_input(
    arguments: &[String],
    preview: bool,
) -> Option<MeasuredWindowInput<'_>> {
    if arguments.len() != 4 {
        return None;
    }
    let command = arguments[0].as_str();
    let target = arguments[1].as_str();
    let accepted = if preview {
        command == "--measured-preview" && measured_target(target, true)
    } else {
        command == "--measured-capture" && measured_target(target, false)
    };
    if !accepted {
        return None;
    }
    Some(MeasuredWindowInput {
        target,
        from: arguments[2].as_str(),
        to: arguments[3].as_str(),
    })
}

#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures measured_target_rule(vstd::utf8::encode_utf8(target@), preview, accepted)))]
pub fn measured_target(target: &str, preview: bool) -> bool {
    let bytes = target.as_bytes();
    let mut offset = 0;
    if preview {
        if bytes.len() != 64 {
            return false;
        }
    } else {
        if bytes.len() < 5
            || bytes.len() > 128
            || bytes[0] != b's'
            || bytes[1] != b'b'
            || bytes[2] != b'x'
            || bytes[3] != b'_'
        {
            return false;
        }
        offset = 4;
    }
    let mut index = offset;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= bytes.len(),
            offset <= index,
            offset == if preview { 0usize } else { 4usize },
            bytes@ == vstd::utf8::encode_utf8(target@),
            measured_target_prefix(bytes@, preview, offset),
            forall|j: int| offset <= j < index ==> measured_target_byte(#[trigger] bytes@[j], preview),
        decreases bytes.len() - index
    ))]
    while index < bytes.len() {
        let byte = bytes[index];
        let valid = if preview {
            matches!(byte, b'0'..=b'9' | b'a'..=b'f')
        } else {
            matches!(byte, b'0'..=b'9' | b'A'..=b'Z' | b'a'..=b'z' | b'_')
        };
        if !valid {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!measured_target_byte(bytes@[index as int], preview));
                assert(!(forall|j: int| offset <= j < bytes@.len()
                    ==> measured_target_byte(#[trigger] bytes@[j], preview)));
                assert(measured_target_rule(bytes@, preview, false));
            }
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(window => ensures measured_window_rule(from, to, now, window)))]
pub fn measured_window(from: u64, to: u64, now: u64) -> Option<MeasuredWindow> {
    if from < to && to - from <= 900 && to <= now {
        Some(MeasuredWindow { from, to })
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(input => ensures measured_batch_input_rule(arguments@, input)))]
pub fn measured_batch_input(arguments: &[String]) -> Option<MeasuredBatchInput<'_>> {
    if arguments.len() == 3 {
        Some(MeasuredBatchInput {
            file: arguments[1].as_str(),
            destination: arguments[2].as_str(),
        })
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(enabled => ensures measured_enabled_rule(observed, enabled)))]
pub fn measured_enabled(observed: Option<&str>) -> bool {
    match observed {
        Some(value) => value == "true",
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(seconds => ensures measured_deadline_rule(kind, seconds)))]
pub fn measured_deadline(kind: MeasuredDeadline) -> u64 {
    match kind {
        MeasuredDeadline::Preview => 30,
        MeasuredDeadline::Capture => 90,
        MeasuredDeadline::Batch => 45,
        MeasuredDeadline::Index => 300,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures measured_cutoff_rule(cutoff_ms, now, allowed)))]
pub fn measured_cutoff(cutoff_ms: u64, now: u64) -> bool {
    match now.checked_mul(1000) {
        Some(maximum) => cutoff_ms <= maximum,
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum MeasuredIndexAuthority {
    RequireSchema,
    CheckLegacyGeneration,
    Ready,
    MissingGrant,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures measured_index_authority_rule(indexed, indexed_grant, legacy_manifest_grant, plan)))]
pub fn measured_index_authority(
    indexed: bool,
    indexed_grant: bool,
    legacy_manifest_grant: bool,
) -> MeasuredIndexAuthority {
    if indexed {
        if indexed_grant {
            MeasuredIndexAuthority::RequireSchema
        } else {
            MeasuredIndexAuthority::MissingGrant
        }
    } else if legacy_manifest_grant {
        MeasuredIndexAuthority::CheckLegacyGeneration
    } else {
        MeasuredIndexAuthority::Ready
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures measured_legacy_writer_rule(started, allowed)))]
pub fn measured_legacy_writer(started: bool) -> bool {
    !started
}

#[cfg_attr(verus_keep_ghost, verus_spec(ready => ensures measured_pending_schema_rule(pending, ready)))]
pub fn measured_pending_schema(pending: usize) -> bool {
    pending == 0
}

#[cfg_attr(verus_keep_ghost, verus_spec(revision => ensures measured_observer_revision_rule(value, revision)))]
pub fn measured_observer_revision(value: Option<i64>) -> Option<u64> {
    match value {
        Some(value) if value > 0 => Some(value as u64),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(limit => ensures measured_binding_query_limit_rule(limit)))]
pub fn measured_binding_query_limit() -> i64 {
    17
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures measured_binding_observation_rule(count, sandbox, expected, verified, first_owner, current_owner, allowed)))]
pub fn measured_binding_observation(
    count: usize,
    sandbox: &str,
    expected: &str,
    verified: bool,
    first_owner: Option<&str>,
    current_owner: &str,
) -> bool {
    count < 16
        && sandbox == expected
        && verified
        && match first_owner {
            Some(owner) => owner == current_owner,
            None => true,
        }
}

#[cfg_attr(verus_keep_ghost, verus_spec(ready => ensures measured_binding_set_rule(count, ready)))]
pub fn measured_binding_set(count: usize) -> bool {
    count != 0
}

#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures measured_source_metric_rule(volume, home, selected)))]
pub fn measured_source_metric(volume: bool, home: bool) -> bool {
    volume == home
}

#[cfg_attr(verus_keep_ghost, verus_spec(name => ensures measured_source_name_rule(volume, pvc, pod, name)))]
pub fn measured_source_name<'a>(
    volume: bool,
    pvc: &'a str,
    pod: Option<&'a str>,
) -> Option<&'a str> {
    if volume {
        Some(pvc)
    } else {
        pod
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(active => ensures measured_active_window_rule(window, active)))]
pub fn measured_active_window(window: MeasuredWindow) -> bool {
    window.from != window.to
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct MeasuredSourceIdentity<'a> {
    pub pvc: Option<&'a str>,
    pub retained_pvc: &'a str,
    pub pod: Option<&'a str>,
    pub retained_pod: Option<&'a str>,
    pub container: Option<&'a str>,
    pub retained_container: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures measured_source_identity_rule(volume, identity, accepted)))]
pub fn measured_source_identity(volume: bool, identity: MeasuredSourceIdentity<'_>) -> bool {
    if volume {
        return match identity.pvc {
            Some(pvc) => pvc == identity.retained_pvc,
            None => false,
        };
    }
    match (identity.pod, identity.retained_pod, identity.container, identity.retained_container) {
        (Some(pod), Some(retained_pod), Some(container), Some(retained_container)) => {
            pod == retained_pod && container == retained_container
        }
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures measured_observation_budget_rule(existing, next, allowed)))]
pub fn measured_observation_budget(existing: usize, next: usize) -> bool {
    existing <= 2048 && next <= 2048 - existing
}

#[cfg_attr(verus_keep_ghost, verus_spec(empty => ensures measured_no_observations_rule(count, empty)))]
pub fn measured_no_observations(count: usize) -> bool {
    count == 0
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum MeasuredSchema {
    Capture,
    Batch,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures measured_required_schema_rule(schema, ready, result)))]
pub fn measured_required_schema(schema: MeasuredSchema, ready: bool) -> Result<(), &'static str> {
    if ready {
        Ok(())
    } else {
        Err(match schema {
            MeasuredSchema::Capture => "measured custody requires its explicit schema migration",
            MeasuredSchema::Batch => {
                "measured batch custody requires its explicit schema migration"
            }
        })
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures measured_operator_authority_rule(isolated, allowed)))]
pub fn measured_operator_authority(isolated: bool) -> bool {
    isolated
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures measured_unique_output_rule(exists, allowed)))]
pub fn measured_unique_output(exists: bool) -> bool {
    !exists
}
