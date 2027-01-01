//! Pure rollout policy and gate record decisions.

use crate::{
    agent_log_reader_rules::{gate_admission, gate_policy_matches, GateAdmission},
    agent_log_storage::{
        publication_admission::rules::{GateName, GateProof},
        write_plan::AGENT_LOG_GATES,
    },
};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("writer_gate_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures rollout_policy_json_bound(raw@, valid)))]
pub fn policy_json_fits(raw: &[u8]) -> bool {
    raw.len() <= 48 * 1024
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures rollout_token_rule(text@, valid)))]
pub fn token_scalars_valid(text: &str) -> bool {
    let mut scalars = text.chars();
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant token_prefix(text@, vstd::std_specs::iter::IteratorSpec::remaining(&scalars)),
        decreases vstd::std_specs::iter::IteratorSpec::remaining(&scalars).len(),
    ))]
    loop {
        let Some(scalar) = scalars.next() else {
            return true;
        };
        // Unicode General Category Cc occupies the C0 and C1 control ranges.
        if matches!(scalar, '\0'..='\u{1f}' | '\u{7f}'..='\u{9f}') || scalar.is_whitespace() {
            return false;
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures rollout_ids_rule(ids@, valid)))]
pub fn cohort_ids_valid(ids: &[String]) -> bool {
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant forall |i: int| 0 <= i < index ==> valid_cohort_id((#[trigger] ids@[i])@),
            forall |i: int, j: int| 0 <= j < i < index ==> (#[trigger] ids@[i])@ != (#[trigger] ids@[j])@,
    ))]
    for index in 0..ids.len() {
        let id = &ids[index];
        if id.as_str().is_empty()
            || id.as_str().as_bytes().len() > 512
            || id.as_str() == "*"
            || !token_scalars_valid(id)
        {
            return false;
        }
        #[cfg_attr(verus_keep_ghost, verus_spec(
            invariant index < ids.len(), *id == ids@[index as int],
                valid_cohort_id(ids@[index as int]@),
                forall |j: int| 0 <= j < prior ==> id@ != (#[trigger] ids@[j])@,
        ))]
        for prior in 0..index {
            if id == &ids[prior] {
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! {
                    let i = index as int;
                    let j = prior as int;
                    assert(0 <= j < i < ids@.len());
                    assert(ids@[i]@ == ids@[j]@);
                    assert(!distinct_cohort_ids(ids@));
                }
                return false;
            }
        }
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures
    rollout_policy_rule(enabled, agents@, owners@, seed@, basis_points, valid),
))]
pub fn policy_valid(
    enabled: bool,
    agents: &[String],
    owners: &[String],
    seed: &str,
    basis_points: u16,
) -> bool {
    let Some(count) = agents.len().checked_add(owners.len()) else {
        return false;
    };
    count <= 64
        && basis_points <= 10_000
        && seed.as_bytes().len() <= 128
        && token_scalars_valid(seed)
        && (basis_points == 0 || !seed.is_empty())
        && (!enabled || count > 0 || basis_points > 0)
        && cohort_ids_valid(agents)
        && cohort_ids_valid(owners)
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures
    rollout_policy_scope_rule(name, owners@, seed@, basis_points, valid),
))]
pub fn policy_scope_valid(
    name: GateName,
    owners: &[String],
    seed: &str,
    basis_points: u16,
) -> bool {
    !matches!(name, GateName::CapacityRecovery)
        || (owners.is_empty() && seed.is_empty() && basis_points == 0)
}

#[cfg_attr(verus_keep_ghost, verus_spec(fields => ensures rollout_gate_integer_fields(fields@)))]
pub fn gate_integer_fields() -> [&'static str; 3] {
    ["format_version", "revision", "admission_fence"]
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures
    rollout_gate_record_rule(expected, actual, format, revision, admission, valid),
))]
pub fn gate_record_valid(
    expected: GateName,
    actual: GateName,
    format: i64,
    revision: i64,
    admission: i64,
) -> bool {
    matches!(
        (expected, actual),
        (GateName::Segments, GateName::Segments)
            | (GateName::CapacityRecovery, GateName::CapacityRecovery)
    ) && format == 1
        && revision >= 1
        && admission >= 0
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct GateLookup {
    pub collection: &'static str,
    pub id_field: &'static str,
    pub name: GateName,
    pub snapshot: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures rollout_gate_lookup_rule(name, plan)))]
pub fn gate_lookup(name: GateName) -> GateLookup {
    GateLookup {
        collection: AGENT_LOG_GATES,
        id_field: "_id",
        name,
        snapshot: false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(found => ensures cohort_membership_rule(ids@, subject@, found)))]
pub fn cohort_contains(ids: &[String], subject: &str) -> bool {
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant forall |i: int| 0 <= i < index ==> (#[trigger] ids@[i])@ != subject@,
    ))]
    for index in 0..ids.len() {
        if ids[index].as_str() == subject {
            return true;
        }
    }
    false
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CohortSelection<'a> {
    Excluded,
    Named,
    Bucket {
        seed: &'a str,
        agent: &'a str,
        incarnation: &'a str,
        basis_points: u16,
    },
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    cohort_selection_rule(enabled, agents@, owners@, seed, agent, owner, incarnation, basis_points, result),
))]
pub fn cohort_selection<'a>(
    enabled: bool,
    agents: &[String],
    owners: &[String],
    seed: &'a str,
    agent: &'a str,
    owner: &str,
    incarnation: &'a str,
    basis_points: u16,
) -> CohortSelection<'a> {
    if !enabled {
        return CohortSelection::Excluded;
    }
    if cohort_contains(agents, agent) || cohort_contains(owners, owner) {
        return CohortSelection::Named;
    }
    if basis_points == 0 {
        return CohortSelection::Excluded;
    }
    CohortSelection::Bucket {
        seed,
        agent,
        incarnation,
        basis_points,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures cohort_threshold_rule(bucket, basis_points, selected)))]
pub fn cohort_threshold(bucket: u16, basis_points: u16) -> bool {
    bucket < basis_points
}

#[cfg_attr(verus_keep_ghost, verus_spec(fields => ensures cohort_hash_fields_rule(seed, agent, incarnation, fields)))]
pub fn cohort_hash_fields<'a>(
    seed: &'a str,
    agent: &'a str,
    incarnation: &'a str,
) -> (&'static str, [&'a str; 3]) {
    ("cma.agent-log.cohort.v1\0", [seed, agent, incarnation])
}

#[cfg_attr(verus_keep_ghost, verus_spec(bucket => ensures cohort_digest_bucket_rule(bytes@, bucket)))]
pub fn cohort_digest_bucket(bytes: &[u8; 32]) -> u16 {
    let prefix = bytes[0] as u64 * 72_057_594_037_927_936
        + bytes[1] as u64 * 281_474_976_710_656
        + bytes[2] as u64 * 1_099_511_627_776
        + bytes[3] as u64 * 4_294_967_296
        + bytes[4] as u64 * 16_777_216
        + bytes[5] as u64 * 65_536
        + bytes[6] as u64 * 256
        + bytes[7] as u64;
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { reveal_with_fuel(big_endian_prefix, 9); }
    (prefix % 10_000) as u16
}

#[cfg_attr(verus_keep_ghost, verus_spec(gates => ensures pending_gate_order_rule(gates@)))]
pub fn pending_gate_order() -> [GateName; 2] {
    [GateName::CapacityRecovery, GateName::Segments]
}

#[cfg_attr(verus_keep_ghost, verus_spec(proceed => ensures pending_gate_continuation_rule(selected, proceed)))]
pub fn pending_gate_continues(selected: Option<bool>) -> bool {
    matches!(selected, Some(true))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum FencePlan {
    Closed,
    Exhausted,
    Write {
        proof: GateProof,
        admission_fence: i64,
    },
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures gate_fence_rule(name, selected, revision, admission_fence, plan)))]
pub fn gate_fence_plan(
    name: GateName,
    selected: bool,
    revision: i64,
    admission_fence: i64,
) -> FencePlan {
    match gate_admission(selected, admission_fence) {
        GateAdmission::Closed => FencePlan::Closed,
        GateAdmission::Exhausted => FencePlan::Exhausted,
        GateAdmission::Fence => FencePlan::Write {
            proof: GateProof { name, revision },
            admission_fence,
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CurrentGate<'a, S> {
    pub revision: i64,
    pub seed: &'a str,
    pub admission_fence: i64,
    pub slots: &'a [S],
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct GateReplacement<'a, S> {
    pub incumbent: Option<(i64, i64)>,
    pub admission_fence: i64,
    pub slots: &'a [S],
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    gate_replacement_rule(expected, requested, current, result),
))]
pub fn gate_replacement_plan<'a, S>(
    expected: i64,
    requested: &str,
    current: Option<CurrentGate<'a, S>>,
) -> Option<GateReplacement<'a, S>> {
    match current {
        Some(current)
            if gate_policy_matches(current.revision, expected, current.seed, requested) =>
        {
            Some(GateReplacement {
                incumbent: Some((current.revision, current.admission_fence)),
                admission_fence: current.admission_fence,
                slots: current.slots,
            })
        }
        None if gate_policy_matches(0, expected, "", requested) => Some(GateReplacement {
            incumbent: None,
            admission_fence: 0,
            slots: &[],
        }),
        _ => None,
    }
}
