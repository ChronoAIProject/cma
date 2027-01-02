verus! {

pub open spec fn account_reference_first_subject_rule<'a>(
    observed: Seq<AttributedSubject<'a>>, found: Option<&'a str>,
) -> bool {
    match found {
        Some(subject) => exists|i: int| 0 <= i < observed.len()
            && (#[trigger] observed[i]).in_cohort && observed[i].subject@ == subject@
            && (forall|j: int| 0 <= j < i ==> !((#[trigger] observed[j]).in_cohort)),
        None => forall|i: int| 0 <= i < observed.len() ==> !((#[trigger] observed[i]).in_cohort),
    }
}

pub open spec fn scoped_expiry_prefix(slots: Seq<GateSlot>, end: nat) -> Seq<i64>
    decreases end,
{
    if end == 0 {
        Seq::empty()
    } else {
        let previous = scoped_expiry_prefix(slots, (end - 1) as nat);
        let next = slots[end - 1];
        if next.scoped { previous.push(next.expires_at) } else { previous }
    }
}

pub open spec fn account_reference_gate_slots_rule(slots: Seq<GateSlot>, now: i64, plan: GateSlots) -> bool {
    let live = exists|i: int| 0 <= i < slots.len() && (#[trigger] slots[i]).scoped && slots[i].expires_at > now;
    match plan {
        GateSlots::Wait => live,
        GateSlots::Remove(expired) => !live && expired@ == scoped_expiry_prefix(slots, slots.len()),
    }
}

pub open spec fn account_reference_gate_rollout_rule(
    was_enabled: bool, owners: usize, agents: usize, zero_rollout: bool, enabled: bool,
) -> bool {
    !enabled <==> (!was_enabled || (owners == 0 && agents == 0 && zero_rollout))
}

pub open spec fn identity_paths_for_collection(collection: &str) -> Seq<&'static str> {
    if collection@ == "resource_policies"@ {
        seq!["record.organization_evidence.admitted_by.subject"]
    } else if collection@ == "provider_bindings"@ {
        seq!["record.manager"]
    } else if collection@ == "agent_creation_provenance"@ {
        seq![
            "record.created_by.subject",
            "record.creation_origin.launching_actor.subject",
        ]
    } else if collection@ == "agent_commands"@ {
        seq!["record.receipt.envelope.actor.subject"]
    } else if collection@ == "command_authorization_audits"@ {
        seq![
            "record.actor.subject",
            "record.resources.actor.subject",
            "record.resources.observations.basis.subject",
        ]
    } else if collection@ == "resource_shares"@ {
        seq![
            "record.issuer_actor.subject",
            "record.link.accepted_subjects",
            "record.link.audience.subjects",
            "accepted_subjects",
        ]
    } else if collection@ == "resource_share_commands"@ {
        seq![
            "record.actor.subject",
            "record.share.issuer_actor.subject",
            "record.share.link.accepted_subjects",
            "record.share.link.audience.subjects",
        ]
    } else if collection@ == "sandbox_controls"@ {
        seq![
            "record.envelope.actor.subject",
            "record.admission_audit.actor.subject",
            "record.execution_audit.actor.subject",
            "record.admission_audit.observations.basis.subject",
            "record.execution_audit.observations.basis.subject",
        ]
    } else if collection@ == "agent_artifacts"@ {
        seq![
            "record.authorization.actor.subject",
            "record.authorization.observations.basis.subject",
        ]
    } else if collection@ == "bots"@ {
        seq![
            "bot.ownership.created_by.subject",
            "bot.ownership.credential_subject",
        ]
    } else if collection@ == "activity"@ {
        seq![
            "record.actor",
            "record.detail.subject",
        ]
    } else if collection@ == "agent_lifecycle_operations"@ {
        seq![
            "input.actor.subject",
            "owner",
        ]
    } else if collection@ == "agent_channel_usage"@ {
        seq![
            "record.state.creation.created_by.subject",
            "record.state.creation.creation_origin.launching_actor.subject",
        ]
    } else if collection@ == "channel_usage_events"@ {
        seq![
            "record.actor.subject",
            "record.before.creation.created_by.subject",
            "record.before.creation.creation_origin.launching_actor.subject",
            "record.after.creation.created_by.subject",
            "record.after.creation.creation_origin.launching_actor.subject",
        ]
    } else {
        Seq::empty()
    }
}

pub open spec fn account_identity_reference_paths_rule(
    collection: &str, paths: Seq<&'static str>,
) -> bool {
    paths =~= identity_paths_for_collection(collection)
}

pub open spec fn exact_slot_prefix(holder: Seq<u8>, prefix: Seq<u8>) -> bool {
    &&& prefix.len() <= holder.len()
    &&& forall|i: int| 0 <= i < prefix.len() ==> holder[i] == #[trigger] prefix[i]
}

pub open spec fn account_slot_scope_rule(holder: Seq<u8>, prefixes: Seq<Vec<u8>>, found: bool) -> bool {
    found <==> exists|i: int| 0 <= i < prefixes.len()
        && exact_slot_prefix(holder, (#[trigger] prefixes[i])@)
}

}
