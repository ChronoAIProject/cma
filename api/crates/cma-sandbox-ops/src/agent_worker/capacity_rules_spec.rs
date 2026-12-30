verus! {

pub open spec fn capacity_identity_rule(current: CapacityIdentity<'_>, retained: CapacityIdentity<'_>, result: bool) -> bool {
    let current_conversation = match current.conversation {
        Some(value) => Some(value@),
        None => None,
    };
    let retained_conversation = match retained.conversation {
        Some(value) => Some(value@),
        None => None,
    };
    result == (
        (current.agent@, current.creation_key@, current.creation_fingerprint@, current_conversation, current.generation, current.active_turn)
        == (retained.agent@, retained.creation_key@, retained.creation_fingerprint@, retained_conversation, retained.generation, retained.active_turn)
    )
}

pub open spec fn capacity_fence_rule(writer: u64, next_agent: u64, next_work: u64, result: bool) -> bool {
    result == (next_work <= next_agent && next_agent as int - writer as int == 1)
}

pub open spec fn capacity_boot_rule(boot: Option<&str>, generation: Option<u64>, result: Option<(&str, u64)>) -> bool {
    match result {
        Some((observed_boot, observed_generation)) => boot.is_some() && observed_boot@ == boot.unwrap()@ && generation == Some(observed_generation),
        None => boot.is_none() || generation.is_none(),
    }
}

pub open spec fn capacity_completion_rule(attaching: bool, revision: u64, result: RecoveryCompletion) -> bool {
    match result {
        RecoveryCompletion::Retained => !attaching,
        RecoveryCompletion::Finish { revision: successor } => attaching && successor as int == revision as int + 1,
        RecoveryCompletion::Overflow => attaching && revision == u64::MAX,
    }
}

}
