verus! {

pub open spec fn introduced_channel_binding_rule(
    change: &ChannelUsageChange, result: Option<&ChannelBindingReference>,
) -> bool {
    result == match change {
        ChannelUsageChange::Attach { binding } | ChannelUsageChange::Replace { binding, .. } => Some(binding),
        _ => None,
    }
}

pub open spec fn channel_detached_time_rule(change: &ChannelUsageChange, at: &str, result: Option<&str>) -> bool {
    match result {
        Some(timestamp) => timestamp@ == at@ && (change is Detach || change is Replace),
        None => change is Attach || change is Use,
    }
}

pub open spec fn channel_next_revision_rule(revision: u64, result: Option<u64>) -> bool {
    match result {
        Some(next) => next as int == revision as int + 1 && next <= i64::MAX,
        None => revision >= i64::MAX,
    }
}

pub open spec fn channel_change_reason_rule(
    change: &ChannelUsageChange, reason: ChannelBindingChangeReason, result: bool,
) -> bool {
    let expected = match change {
        ChannelUsageChange::Attach { .. } => reason is Attachment || reason is AdministrativeIntervention,
        ChannelUsageChange::Use { .. } => reason is AcceptedCommand,
        ChannelUsageChange::Detach { .. } => !(reason is Attachment || reason is AcceptedCommand),
        ChannelUsageChange::Replace { before_binding_id, binding } => {
            &&& (reason is Reset || reason is Rebind || reason is AdministrativeIntervention)
            &&& (binding.previous_binding_id matches Some(previous) && previous@ == before_binding_id@)
        },
    };
    result == expected
}

pub open spec fn retained_binding_fields(binding: &ChannelBindingReference) -> (Seq<char>, Seq<char>, Seq<char>, u64, Option<Seq<char>>) {
    let previous = match &binding.previous_binding_id {
        None => None,
        Some(before) => Some(before@),
    };
    (binding.binding_id@, binding.bridge_id@, binding.partition_id@, binding.generation, previous)
}

pub open spec fn exact_replay_change_rule(left: &ChannelUsageChange, right: &ChannelUsageChange, result: bool) -> bool {
    use ChannelUsageChange::{Attach, Detach, Replace, Use};

    result == match (left, right) {
        (Attach { binding: a }, Attach { binding: b }) =>
            retained_binding_fields(a) == retained_binding_fields(b),
        (Replace { before_binding_id: x, binding: a }, Replace { before_binding_id: y, binding: b }) =>
            (x@, retained_binding_fields(a)) == (y@, retained_binding_fields(b)),
        (Use { binding_id: a }, Use { binding_id: b })
        | (Detach { binding_id: a }, Detach { binding_id: b }) => a@ == b@,
        _ => false,
    }
}

pub open spec fn exact_replay_reason_rule(
    left: ChannelBindingChangeReason, right: ChannelBindingChangeReason, result: bool,
) -> bool {
    result == (left == right)
}

}
