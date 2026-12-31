//! Exact replay identity and ordered retained mutation authority.
use crate::indexed_authority::{Disposition, Resource};
use crate::mutation_subject::MutationSubject;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("authority_history_spec.rs");

/// Immediate authority decision before comparing retained identities.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuthorityRoute {
    Admit,
    Retired,
    Stale,
    Compare,
}

/// Retirement wins over staleness. A newer Skill sequence admits before same-resource replay checks.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures authority_route_rule(latest, incoming, result)))]
pub fn authority_route(latest: Option<(u64, Disposition, Option<u64>)>, incoming: (u64, Disposition, Option<u64>)) -> AuthorityRoute {
    use crate::authority_admission::{authority_retired, authority_stale, skill_successor};
    let Some((prior_fence, prior_kind, prior_sequence)) = latest else {
        return AuthorityRoute::Admit;
    };
    if authority_retired(prior_kind, incoming.1) {
        AuthorityRoute::Retired
    } else if authority_stale(incoming.0, prior_fence) {
        AuthorityRoute::Stale
    } else if skill_successor(prior_sequence, incoming.2, prior_fence, incoming.0) {
        AuthorityRoute::Admit
    } else {
        AuthorityRoute::Compare
    }
}

/// Require the exact operation ID and both stored replay digests.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures replay_keys_rule(left, right, result)))]
pub fn replay_keys(left: (&[u8], &[u8], &[u8]), right: (&[u8], &[u8], &[u8])) -> bool {
    crate::enforcement::exact_bytes(left.0, right.0)
        && crate::enforcement::exact_bytes(left.1, right.1)
        && crate::enforcement::exact_bytes(left.2, right.2)
}

/// A Skill pair requires both checked wire digests. Otherwise compare every ordinary subject coordinate.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures replay_subject_rule(left, right, left_wire, right_wire, result)))]
pub fn replay_subject(left: MutationSubject, right: MutationSubject, left_wire: Option<(&[u8], bool)>, right_wire: Option<(&[u8], bool)>) -> bool {
    match (left_wire, right_wire) {
        (Some((a, true)), Some((b, true))) => crate::enforcement::exact_bytes(a, b),
        (None, None) => crate::mutation_subject::same_ordinary_mutation_subject(left, right),
        _ => false,
    }
}

/// Retain the V1 filename transcript byte one for create authority and two for retirement.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures disposition_byte_rule(kind, result)))]
pub fn disposition_byte(kind: Disposition) -> u8 {
    match kind { Disposition::Present => 1, Disposition::Absent => 2 }
}

/// Remove operations contribute absent authority. All create operations contribute present authority.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures authority_effect_rule(subject, result)))]
pub fn authority_effect(subject: MutationSubject) -> bool {
    !matches!(subject, MutationSubject::RemoveWorktree { .. } | MutationSubject::RemoveAgentHome { .. } | MutationSubject::CloseAgent { .. })
}

/// Compare replay identity only at the same fence and the same disposition.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures duplicate_admission_rule(prior, incoming, result)))]
pub fn duplicate_admission(prior: (u64, Disposition), incoming: (u64, Disposition)) -> bool {
    crate::authority_admission::same_coordinate(prior, incoming)
}

/// A changed Skill identity must strictly advance both the sequence and fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ordered_install_rule(prior, incoming, result)))]
pub fn ordered_install(prior: (Option<u64>, u64), incoming: (Option<u64>, u64)) -> bool {
    crate::authority_admission::advance_history(prior.0, incoming.0, prior.1, incoming.1)
}

/// Retirement cannot precede a retained create when an absence is present.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures history_fence_rule(retired, present, result)))]
pub fn history_fence(retired: Option<u64>, present: u64) -> bool {
    match retired { None => true, Some(fence) => crate::authority_admission::retires_before(fence, present) }
}

/// Require the stored sandbox, generation, schema version and a nonzero fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_stamp_rule(stored, sandbox, generation, fence, result)))]
pub fn retained_stamp(stored: (u32, &str, Option<u64>), sandbox: &str, generation: Option<u64>, fence: u64) -> bool {
    crate::authority_admission::authority_stamp(stored, sandbox, generation)
        && crate::authority_admission::authority_epoch(fence)
}

/// Use the exact retained resource coordinates and the same create or retire disposition.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures indexed_resource_rule(saved, computed, stored, expected, result)))]
pub fn indexed_resource(saved: Resource, computed: Resource, stored: Disposition, expected: Disposition) -> bool {
    crate::indexed_authority::resource_matches(saved, computed) && crate::authority_admission::authority_kind(stored, expected)
}

/// Only a Skill subject belongs in a progressive installation history.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures skill_path_rule(subject, result)))]
pub fn skill_path(subject: MutationSubject) -> bool {
    matches!(subject, MutationSubject::InstallAgentSkill)
}
