verus! {

pub open spec fn cached_instruction_support_rule(value: u8, result: Option<bool>) -> bool {
    match result {
        Some(true) => value == 1,
        Some(false) => value == 2,
        None => value != 1 && value != 2,
    }
}

pub open spec fn instruction_support_after_probe_rule(
    observation: InstructionSupportObservation, result: (bool, Option<u8>),
) -> bool {
    match observation {
        InstructionSupportObservation::Reply { supported, version } => {
            let enabled = supported == Some(true) && version == Some(1);
            result.0 == enabled && result.1 == (if enabled { Some(1u8) } else { Some(2u8) })
        },
        InstructionSupportObservation::Rejected => result == (false, Some(2u8)),
        InstructionSupportObservation::Unavailable => result == (false, None),
    }
}

}
