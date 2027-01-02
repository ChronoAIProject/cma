//! Rules for stored and replayed Agent Startup Open evidence.

use cma_operation_runner::fenced_timeout::start_agent_rules::StartupProvenance;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("startup_open_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartupOpenPin {
    Absent,
    Current,
    Closed,
    Conflict,
    Corrupt,
}

/// Classify the retained Open receiver before choosing an execution or rollback action.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_open_pin_result(pinned, current, result)))]
pub fn startup_open_pin(
    pinned: Option<StartupProvenance<'_>>,
    current: StartupProvenance<'_>,
) -> StartupOpenPin {
    let Some(pinned) = pinned else {
        return StartupOpenPin::Absent;
    };
    if pinned.generation == 0 || pinned.generation > current.generation {
        return StartupOpenPin::Corrupt;
    }
    let same_operation = pinned.sandbox == current.sandbox
        && matches!((pinned.workspace, current.workspace), (Some(pinned), Some(current)) if pinned == current)
        && pinned.origin > 0
        && pinned.origin == current.origin
        && !pinned.home.is_empty()
        && pinned.home == current.home;
    if pinned.generation < current.generation {
        return if same_operation && !pinned.boot.is_empty() {
            StartupOpenPin::Closed
        } else {
            StartupOpenPin::Corrupt
        };
    }
    if same_operation && pinned.boot == current.boot {
        StartupOpenPin::Current
    } else {
        StartupOpenPin::Conflict
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub enum StartupSkillDisposition {
    Invalid,
    Missing,
    NotFound,
}

/// Map the stored skill failure to its original public class and message.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_skill_failure_result(failure, result)))]
pub fn startup_skill_failure_fields(
    failure: StartupSkillDisposition,
) -> (&'static str, &'static str) {
    match failure {
        StartupSkillDisposition::Invalid => (
            "agent_skill_invalid",
            "Resolved Agent skill material is invalid",
        ),
        StartupSkillDisposition::Missing => (
            "agent_skill_material_missing",
            "The retained Agent home has no pinned skill material",
        ),
        StartupSkillDisposition::NotFound => (
            "agent_skill_not_found",
            "An Agent profile skill is unavailable",
        ),
    }
}

/// The recovery command keeps the preceding admission identity only at a prior positive fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_command_origin_result(operation, recorded, current, result)))]
pub fn startup_command_origin_valid(operation: &str, recorded: u64, current: u64) -> bool {
    !operation.is_empty() && recorded > 0 && recorded < current
}

/// Match the original checkout refusal, including the 64-digit request identifier.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_checkout_refusal_result(expected, effect, request_digest, detail, result)))]
pub fn startup_checkout_refusal_matches(
    expected: Option<&str>,
    effect: &str,
    request_digest: &[u8],
    detail: &str,
) -> bool {
    if !matches!(expected, Some(key) if key == effect) || request_digest.len() != 64 {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= request_digest.len(),
        forall |i: int| 0 <= i < index ==> startup_hex_digit(#[trigger] request_digest@[i]),
        decreases request_digest.len() - index
    ))]
    while index < request_digest.len() {
        let byte = request_digest[index];
        if !(byte.is_ascii_hexdigit()) {
            return false;
        }
        index += 1;
    }
    !detail.is_empty()
}

/// The retained checkout refusal keeps the original class, prefix and supplied detail.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_checkout_failure_result(detail, result)))]
pub fn startup_checkout_failure_fields(detail: &str) -> (&'static str, &'static str, &str) {
    (
        "agent_runtime_rejected",
        "agent_worktree_checkout_retained: ",
        detail,
    )
}

/// Preserve the observed non-null BSON skill value, regardless of its shape.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires startup_record_answers(stored, is_null),
    ensures startup_record_skill_result(stored, is_null, result)
))]
pub fn startup_record_skill<'a, T, F: Fn(&'a T) -> bool>(
    stored: Option<&'a T>,
    is_null: F,
) -> Option<&'a T> {
    match stored {
        Some(value) if !is_null(value) => Some(value),
        _ => None,
    }
}

/// Bind replay provenance to the retained positive runtime generation and boot.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_runtime_provenance_result(generation, boot, result)))]
pub fn startup_runtime_provenance(generation: Option<u64>, boot: &[u8]) -> Option<u64> {
    let generation = generation?;
    if generation == 0 {
        return None;
    }
    if boot.len() != 32 {
        return None;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= boot.len(),
        forall |i: int| 0 <= i < index ==> startup_lower_hex(#[trigger] boot@[i]),
        decreases boot.len() - index
    ))]
    while index < boot.len() {
        let byte = boot[index];
        if !(b'0' <= byte && byte <= b'9' || b'a' <= byte && byte <= b'f') {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!startup_lower_hex(boot@[index as int]));
            }
            return None;
        }
        index += 1;
    }
    Some(generation)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum StartupAttachmentError {
    MissingRuntime,
    Unsigned(u64),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct StartupAttachmentFields<'a> {
    pub runtime_id: &'a str,
    pub generation: i64,
    pub boot_id: &'a str,
    pub effect_key: &'a str,
    pub authority_fence: i64,
    pub conversation_id: &'a str,
    pub conversation_generation: i64,
}

/// Project the original attachment fields and identify the first value outside signed BSON range.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_attachment_result(runtime_id, generation, boot_id, effect_key, authority, conversation_id, conversation_generation, result)))]
pub fn startup_attachment_fields<'a>(
    runtime_id: Option<&'a str>,
    generation: u64,
    boot_id: &'a str,
    effect_key: &'a str,
    authority: u64,
    conversation_id: &'a str,
    conversation_generation: u64,
) -> Result<StartupAttachmentFields<'a>, StartupAttachmentError> {
    let Some(runtime_id) = runtime_id else {
        return Err(StartupAttachmentError::MissingRuntime);
    };
    let limit = i64::MAX as u64;
    if generation > limit {
        return Err(StartupAttachmentError::Unsigned(generation));
    }
    if authority > limit {
        return Err(StartupAttachmentError::Unsigned(authority));
    }
    if conversation_generation > limit {
        return Err(StartupAttachmentError::Unsigned(conversation_generation));
    }
    Ok(StartupAttachmentFields {
        runtime_id,
        generation: generation as i64,
        boot_id,
        effect_key,
        authority_fence: authority as i64,
        conversation_id,
        conversation_generation: conversation_generation as i64,
    })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct StartupOpenTarget<'a> {
    pub effect: &'a str,
    pub agent: &'a str,
    pub workspace: &'a str,
    pub worktree: &'a str,
    pub base: Option<&'a str>,
}

/// Bind a replayed Open payload to the original effect, Agent, Worktree and resolved base.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_open_target_result(expected, payload, result)))]
pub fn startup_open_target_matches(
    expected: StartupOpenTarget<'_>,
    payload: StartupOpenTarget<'_>,
) -> bool {
    expected.effect == payload.effect
        && expected.agent == payload.agent
        && expected.workspace == payload.workspace
        && expected.worktree == payload.worktree
        && matches!((expected.base, payload.base), (Some(base), Some(actual)) if base == actual)
}

/// Select the available skill material from the highest authority.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_skill_material_result(pinned, supplied, retained, result)))]
pub fn startup_skill_material<'a, T>(
    pinned: Option<&'a [T]>,
    supplied: Option<&'a [T]>,
    retained: Option<&'a [T]>,
) -> Option<&'a [T]> {
    match (pinned, supplied) {
        (Some(_), _) => pinned,
        (None, Some(_)) => supplied,
        (None, None) => retained,
    }
}

/// Require exact material whenever the caller or current Agent has already supplied a pin.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires startup_material_answers(supplied, retained, material, equal),
    ensures startup_skill_agreement_result(supplied, retained, material, equal, result)
))]
pub fn startup_skill_material_agrees<'a, T, F: Fn(&'a [T], &'a [T]) -> bool>(
    supplied: Option<&'a [T]>,
    retained: Option<&'a [T]>,
    material: &'a [T],
    equal: F,
) -> bool {
    if let Some(supplied) = supplied {
        if !equal(supplied, material) {
            return false;
        }
    }
    match retained {
        Some(retained) => equal(retained, material),
        None => true,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct StartupSkillArchive<'a> {
    pub id: &'a str,
    pub version: Option<&'a str>,
    pub archive_sha256: &'a str,
}

/// A runtime entry must provide the selected archive's immutable identity and version.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_skill_archive_result(selected, runtime, result)))]
pub fn startup_skill_archive_matches(
    selected: StartupSkillArchive<'_>,
    runtime: StartupSkillArchive<'_>,
) -> bool {
    selected.id == runtime.id
        && matches!((selected.version, runtime.version), (Some(version), Some(actual)) if version == actual)
        && selected.archive_sha256 == runtime.archive_sha256
}

/// Check cardinality before comparing the selected and runtime skill entries in order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_skill_count_result(selected, runtime, result)))]
pub fn startup_skill_count_matches(selected: usize, runtime: usize) -> bool {
    selected == runtime
}

/// Reconstruct only the startup archives that have both a retained reference and runtime entry.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_legacy_skill_count_result(references, runtime, result)))]
pub fn startup_legacy_skill_count(references: usize, runtime: usize) -> usize {
    references.min(runtime)
}

/// Reuse a checkout refusal only once StartAgent reaches the rollback fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_checkout_lease_result(start_agent, fencing_rollback, result)))]
pub fn startup_checkout_lease_allowed(start_agent: bool, fencing_rollback: bool) -> bool {
    start_agent && fencing_rollback
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct StartupLegacySkillFields<'a, S, I> {
    pub source: S,
    pub id: &'a I,
    pub name: Option<&'a str>,
    pub version: &'a str,
    pub archive_sha256: &'a str,
}

/// Retain the profile source and ID with the runtime archive, leaving the historical display name absent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_legacy_skill_fields_result(source, id, version, archive_sha256, result)))]
pub fn startup_legacy_skill_fields<'a, S: Copy, I>(
    source: S,
    id: &'a I,
    version: Option<&'a str>,
    archive_sha256: &'a str,
) -> Option<StartupLegacySkillFields<'a, S, I>> {
    Some(StartupLegacySkillFields {
        source,
        id,
        name: None,
        version: version?,
        archive_sha256,
    })
}

/// Match the complete stored BSON value against its freshly encoded counterpart.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires startup_bson_answers(observed, expected, equal),
    ensures startup_retained_bson_result(observed, expected, equal, result)
))]
pub fn startup_retained_bson_matches<'a, T, F: Fn(&'a T, &'a T) -> bool>(
    observed: Option<&'a T>,
    expected: &'a T,
    equal: F,
) -> bool {
    match observed {
        Some(observed) => equal(observed, expected),
        None => false,
    }
}

/// Every selected archive must be the runtime entry at the same place, and no entry may be left over.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_skill_archives_result(selected@, runtime@, result)))]
pub fn startup_skill_archives_match(
    selected: &[StartupSkillArchive<'_>],
    runtime: &[StartupSkillArchive<'_>],
) -> bool {
    if !startup_skill_count_matches(selected.len(), runtime.len()) {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= selected.len(), selected.len() == runtime.len(),
        forall |i: int| 0 <= i < index ==> startup_skill_archive_result(#[trigger] selected@[i], runtime@[i], true),
        decreases selected.len() - index
    ))]
    while index < selected.len() {
        if !startup_skill_archive_matches(selected[index], runtime[index]) {
            return false;
        }
        index += 1;
    }
    true
}

/// Keep a skill pin only when the retained material, the caller policy and the runtime archives agree, asked in this order.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires
        startup_material_answers(supplied, retained, material, equal),
        startup_skill_pin_answers(supplied, retained, material, equal, selection, archives),
    ensures startup_skill_pin_result(supplied, retained, material, equal, selection, archives, result)
))]
pub fn startup_skill_pin_accepted<'a, T, E, F, S, A>(
    supplied: Option<&'a [T]>,
    retained: Option<&'a [T]>,
    material: &'a [T],
    equal: F,
    selection: S,
    archives: A,
) -> bool
where
    F: Fn(&'a [T], &'a [T]) -> bool,
    S: FnOnce() -> Result<(), E>,
    A: FnOnce() -> bool,
{
    startup_skill_material_agrees(supplied, retained, material, equal)
        && selection().is_ok()
        && archives()
}

/// Replay an Open only when its provenance, skill pin, target and skill selection all hold, asked in this order.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires provenance ==> startup_pin_replay_answers(skills, target, selection),
    ensures startup_pin_replay_result(provenance, skills, target, selection, result)
))]
pub fn startup_pin_replays<V, E, R, S, T, C>(
    provenance: bool,
    skills: S,
    target: T,
    selection: C,
) -> Result<bool, E>
where
    S: FnOnce() -> Result<bool, E>,
    T: FnOnce() -> bool,
    C: FnOnce() -> Result<V, R>,
{
    if !provenance {
        return Ok(false);
    }
    match skills() {
        Ok(true) => Ok(target() && selection().is_ok()),
        other => other,
    }
}
