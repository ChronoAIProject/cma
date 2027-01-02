//! Who may advance an audit, and which stored progress may be resumed.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("progress_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
const LEASE_MS: i64 = 30_000;
#[cfg_attr(verus_keep_ghost, verus_verify)]
const GENERATION_BYTES: usize = 160;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum AuditStatus {
    Running,
    Complete,
    Installed,
    Cancelled,
    Corrupt,
}

/// These positions are stored as Int64. The first list belongs to the record, the second to each checkpoint.
#[cfg_attr(verus_keep_ghost, verus_spec(fields => ensures
    agent_log_audit_integer_fields_rule(fields.0, fields.1),
))]
pub fn progress_integer_fields() -> ([&'static str; 6], [&'static str; 3]) {
    (
        [
            "format_version",
            "expires_at_ms",
            "fence",
            "step",
            "through_seq",
            "head_revision",
        ],
        ["next_ordinal", "checked_entries", "checked_bytes"],
    )
}

/// Read only the five stored spellings.
#[cfg_attr(verus_keep_ghost, verus_spec(status => ensures
    agent_log_audit_status_rule(stored, status),
))]
pub fn audit_status(stored: &str) -> Option<AuditStatus> {
    if stored == "running" {
        Some(AuditStatus::Running)
    } else if stored == "complete" {
        Some(AuditStatus::Complete)
    } else if stored == "installed" {
        Some(AuditStatus::Installed)
    } else if stored == "cancelled" {
        Some(AuditStatus::Cancelled)
    } else if stored == "corrupt" {
        Some(AuditStatus::Corrupt)
    } else {
        None
    }
}

/// Both identifiers are present and bounded in bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted => ensures
    agent_log_audit_request_rule(agent, audit, admitted),
))]
pub fn audit_request(agent: &str, audit: &str) -> bool {
    let (agent, audit) = (agent.as_bytes().len(), audit.as_bytes().len());
    agent != 0 && agent <= 512 && audit != 0 && audit <= 128
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct StoredClaim {
    pub status: AuditStatus,
    pub expires: i64,
    pub fence: i64,
    pub collecting: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ClaimWrite {
    pub fence: i64,
    pub expires: i64,
    pub keep_stage: bool,
    pub expired_by: Option<i64>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ClaimStep {
    Settled,
    Held,
    Exhausted,
    Write(ClaimWrite),
}

/// A settled audit is only reported. A live lease refuses everyone but a cancellation. Each new
/// holder takes the next fence and drops a partly collected unit, and a cancellation drops any.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures
    agent_log_audit_claim_rule(stored, cancel, now, step),
))]
pub fn claim_step(stored: StoredClaim, cancel: bool, now: i64) -> ClaimStep {
    if !matches!(stored.status, AuditStatus::Running) {
        return ClaimStep::Settled;
    }
    if !cancel && stored.expires > now {
        return ClaimStep::Held;
    }
    let (Some(fence), Some(expires)) = (stored.fence.checked_add(1), now.checked_add(LEASE_MS))
    else {
        return ClaimStep::Exhausted;
    };
    ClaimStep::Write(ClaimWrite {
        fence,
        expires: if cancel { 0 } else { expires },
        keep_stage: !cancel && !stored.collecting,
        expired_by: if cancel { None } else { Some(now) },
    })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct WriteLease {
    pub step: i64,
    pub expires: i64,
}

/// Every write takes the next step. Only an audit that keeps running renews its lease.
#[cfg_attr(verus_keep_ghost, verus_spec(lease => ensures
    agent_log_audit_lease_rule(keep, step, now, lease),
))]
pub fn write_lease(keep: bool, step: i64, now: i64) -> Option<WriteLease> {
    let step = step.checked_add(1)?;
    let expires = if keep { now.checked_add(LEASE_MS)? } else { 0 };
    Some(WriteLease { step, expires })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ProgressIdentity<'a> {
    pub id: &'a str,
    pub agent: &'a str,
    pub audit: &'a str,
    pub incarnation: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct StoredProgress<'a> {
    pub identity: ProgressIdentity<'a>,
    pub format: i64,
    pub status: Option<AuditStatus>,
    pub staged: bool,
    pub through: i64,
    pub revision: i64,
    pub fence: i64,
    pub step: i64,
    pub generation: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CapturedLog<'a> {
    pub agent: &'a str,
    pub agent_last: u64,
    pub head_agent: &'a str,
    pub incarnation: &'a str,
    pub last: i64,
    pub revision: i64,
    pub ordinal: i64,
    pub lifetime: i64,
    pub generation: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct StoredCheckpoint {
    pub next_ordinal: i64,
    pub entries: i64,
    pub bytes: i64,
    pub semantic: u64,
}

/// A stored prefix is within the captured log and its semantic state ends at the same row.
#[cfg_attr(verus_keep_ghost, verus_spec(within => ensures
    within == audit_checkpoint_within(checkpoint, captured),
))]
pub fn checkpoint_within(checkpoint: StoredCheckpoint, captured: &CapturedLog<'_>) -> bool {
    checkpoint.next_ordinal >= 0
        && match captured.ordinal.checked_add(1) {
            Some(end) => checkpoint.next_ordinal <= end,
            None => true,
        }
        && checkpoint.entries >= 0
        && checkpoint.entries <= captured.last
        && checkpoint.bytes >= 0
        && checkpoint.bytes <= captured.lifetime
        && checkpoint.semantic == checkpoint.entries as u64
}

/// Resume only the exact audit of this Agent, with every copied coordinate equal to its source.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted => ensures
    agent_log_audit_progress_rule(stored, expected, captured, checkpoint, admitted),
))]
pub fn progress_admitted(
    stored: StoredProgress<'_>,
    expected: ProgressIdentity<'_>,
    captured: CapturedLog<'_>,
    checkpoint: StoredCheckpoint,
) -> bool {
    stored.format == 2
        && stored.identity.id == expected.id
        && stored.identity.agent == expected.agent
        && stored.identity.audit == expected.audit
        && stored.identity.incarnation == expected.incarnation
        && captured.agent == expected.agent
        && captured.head_agent == expected.agent
        && captured.incarnation == expected.incarnation
        && stored.through == captured.last
        && stored.revision == captured.revision
        && stored.through >= 0
        && captured.agent_last == stored.through as u64
        && stored.fence >= 0
        && stored.step >= 0
        && generation_bounded(stored.generation)
        && stored.generation != captured.generation
        && checkpoint_within(checkpoint, &captured)
        && match stored.status {
            Some(AuditStatus::Running) => true,
            Some(_) => !stored.staged,
            None => false,
        }
}

#[cfg_attr(verus_keep_ghost, verus_spec(bounded => ensures
    bounded == audit_generation_bounded(generation),
))]
pub fn generation_bounded(generation: &str) -> bool {
    let bytes = generation.as_bytes().len();
    bytes != 0 && bytes <= GENERATION_BYTES
}

/// Staged evidence never shares its generation with the audit result or the live head.
#[cfg_attr(verus_keep_ghost, verus_spec(private => ensures
    agent_log_audit_stage_rule(generation, result, live, private),
))]
pub fn stage_private(generation: &str, result: &str, live: &str) -> bool {
    generation_bounded(generation) && generation != result && generation != live
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PromotingUnit<'a> {
    pub completed: StoredCheckpoint,
    pub tail: bool,
    pub cursor: Option<&'a str>,
}

/// Only a promoting stage stores the checkpoint of its unit.
#[cfg_attr(verus_keep_ghost, verus_spec(stored => ensures
    agent_log_audit_stage_phase_rule(phase, stored),
))]
pub fn stage_checkpointed(phase: Option<&str>) -> bool {
    match phase {
        Some(phase) => phase == "promoting",
        None => false,
    }
}

/// A stage keeps its private generation, and a promoting one is also exactly the next unit.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted => ensures
    agent_log_audit_stage_admission_rule(generation, result, promoting, checkpoint, captured, limits, admitted),
))]
pub fn stage_admitted(
    generation: &str,
    result: &str,
    promoting: Option<PromotingUnit<'_>>,
    checkpoint: StoredCheckpoint,
    captured: CapturedLog<'_>,
    limits: (i64, i64),
) -> bool {
    stage_private(generation, result, captured.generation)
        && match promoting {
            Some(unit) => promotion_admitted(unit, checkpoint, captured, limits),
            None => true,
        }
}

/// A promoting unit is exactly the next one, within one unit's limits, and names the tail truthfully.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted => ensures
    agent_log_audit_promotion_rule(unit, checkpoint, captured, limits, admitted),
))]
pub fn promotion_admitted(
    unit: PromotingUnit<'_>,
    checkpoint: StoredCheckpoint,
    captured: CapturedLog<'_>,
    limits: (i64, i64),
) -> bool {
    let (Some(next), Some(end)) = (
        checkpoint.next_ordinal.checked_add(1),
        captured.ordinal.checked_add(1),
    ) else {
        return false;
    };
    let completed = unit.completed;
    completed.next_ordinal == next
        && checkpoint.entries >= 0
        && completed.entries >= checkpoint.entries
        && completed.entries <= captured.last
        && completed.entries - checkpoint.entries <= limits.0
        && checkpoint.bytes >= 0
        && completed.bytes >= checkpoint.bytes
        && completed.bytes <= captured.lifetime
        && completed.bytes - checkpoint.bytes <= limits.1
        && completed.semantic == completed.entries as u64
        && unit.tail == (completed.next_ordinal == end)
        && match unit.cursor {
            Some(cursor) => {
                let bytes = cursor.as_bytes().len();
                bytes != 0 && bytes <= 2048
            }
            None => true,
        }
}
