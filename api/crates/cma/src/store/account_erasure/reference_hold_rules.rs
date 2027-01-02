//! Holds for unsupported retained identity and live log-gate slots.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("reference_hold_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct AttributedSubject<'a> {
    pub subject: &'a str,
    pub in_cohort: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(found =>
    ensures account_reference_first_subject_rule(observed@, found),
))]
pub fn first_attributed_subject<'a>(observed: &[AttributedSubject<'a>]) -> Option<&'a str> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= observed.len(),
            forall|i: int| 0 <= i < index ==> !((#[trigger] observed@[i]).in_cohort),
        decreases observed.len() - index,
    ))]
    while index < observed.len() {
        let row = &observed[index];
        if row.in_cohort {
            return Some(row.subject);
        }
        index += 1;
    }
    None
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct GateSlot {
    pub scoped: bool,
    pub expires_at: i64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum GateSlots {
    Wait,
    Remove(Vec<i64>),
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures account_reference_gate_slots_rule(slots@, now, plan),
))]
pub fn gate_slots(slots: &[GateSlot], now: i64) -> GateSlots {
    let mut expired = Vec::new();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= slots.len(),
            expired@ == scoped_expiry_prefix(slots@, index as nat),
            forall|i: int| 0 <= i < index && (#[trigger] slots@[i]).scoped ==> slots@[i].expires_at <= now,
        decreases slots.len() - index,
    ))]
    while index < slots.len() {
        let slot = &slots[index];
        if slot.scoped {
            if slot.expires_at > now {
                return GateSlots::Wait;
            }
            expired.push(slot.expires_at);
        }
        #[cfg(verus_keep_ghost)]
        proof! { reveal_with_fuel(scoped_expiry_prefix, 2); }
        index += 1;
    }
    GateSlots::Remove(expired)
}

#[cfg_attr(verus_keep_ghost, verus_spec(enabled =>
    ensures account_reference_gate_rollout_rule(was_enabled, owners, agents, zero_rollout, enabled),
))]
pub fn gate_rollout_enabled(
    was_enabled: bool,
    owners: usize,
    agents: usize,
    zero_rollout: bool,
) -> bool {
    was_enabled && (owners != 0 || agents != 0 || !zero_rollout)
}

/// Visit only the stored identity fields in the declared order.
#[cfg_attr(verus_keep_ghost, verus_spec(paths =>
    ensures account_identity_reference_paths_rule(collection, paths@),
))]
pub fn identity_reference_paths(collection: &str) -> &'static [&'static str] {
    if collection == "resource_policies" {
        &["record.organization_evidence.admitted_by.subject"]
    } else if collection == "provider_bindings" {
        &["record.manager"]
    } else if collection == "agent_creation_provenance" {
        &[
            "record.created_by.subject",
            "record.creation_origin.launching_actor.subject",
        ]
    } else if collection == "agent_commands" {
        &["record.receipt.envelope.actor.subject"]
    } else if collection == "command_authorization_audits" {
        &[
            "record.actor.subject",
            "record.resources.actor.subject",
            "record.resources.observations.basis.subject",
        ]
    } else if collection == "resource_shares" {
        &[
            "record.issuer_actor.subject",
            "record.link.accepted_subjects",
            "record.link.audience.subjects",
            "accepted_subjects",
        ]
    } else if collection == "resource_share_commands" {
        &[
            "record.actor.subject",
            "record.share.issuer_actor.subject",
            "record.share.link.accepted_subjects",
            "record.share.link.audience.subjects",
        ]
    } else if collection == "sandbox_controls" {
        &[
            "record.envelope.actor.subject",
            "record.admission_audit.actor.subject",
            "record.execution_audit.actor.subject",
            "record.admission_audit.observations.basis.subject",
            "record.execution_audit.observations.basis.subject",
        ]
    } else if collection == "agent_artifacts" {
        &[
            "record.authorization.actor.subject",
            "record.authorization.observations.basis.subject",
        ]
    } else if collection == "bots" {
        &[
            "bot.ownership.created_by.subject",
            "bot.ownership.credential_subject",
        ]
    } else if collection == "activity" {
        &[
            "record.actor",
            "record.detail.subject",
        ]
    } else if collection == "agent_lifecycle_operations" {
        &[
            "input.actor.subject",
            "owner",
        ]
    } else if collection == "agent_channel_usage" {
        &[
            "record.state.creation.created_by.subject",
            "record.state.creation.creation_origin.launching_actor.subject",
        ]
    } else if collection == "channel_usage_events" {
        &[
            "record.actor.subject",
            "record.before.creation.created_by.subject",
            "record.before.creation.creation_origin.launching_actor.subject",
            "record.after.creation.created_by.subject",
            "record.after.creation.creation_origin.launching_actor.subject",
        ]
    } else {
        &[]
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(found =>
    ensures account_slot_scope_rule(holder@, prefixes@, found),
))]
pub fn slot_matches(holder: &[u8], prefixes: &[Vec<u8>]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= prefixes.len(),
            forall|i: int| 0 <= i < index ==>
                !exact_slot_prefix(holder@, (#[trigger] prefixes@[i])@),
        decreases prefixes.len() - index,
    ))]
    while index < prefixes.len() {
        let prefix = prefixes[index].as_slice();
        if prefix.len() <= holder.len() {
            let mut byte = 0;
            #[cfg_attr(verus_keep_ghost, verus_spec(
                invariant byte <= prefix.len() <= holder.len(),
                    forall|i: int| 0 <= i < byte ==> holder@[i] == #[trigger] prefix@[i],
                decreases prefix.len() - byte,
            ))]
            while byte < prefix.len() && holder[byte] == prefix[byte] {
                byte += 1;
            }
            if byte == prefix.len() {
                return true;
            }
        }
        index += 1;
    }
    false
}
