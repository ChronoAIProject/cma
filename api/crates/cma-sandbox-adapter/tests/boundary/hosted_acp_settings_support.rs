use cma_sandbox_adapter::hosted_acp_settings_support::{
    cached_instruction_support, instruction_support_after_probe, InstructionSupportObservation,
};

#[test]
fn instruction_support_cache_preserves_both_confirmed_states() {
    for (byte, expected) in [
        (0, None),
        (1, Some(true)),
        (2, Some(false)),
        (3, None),
        (u8::MAX, None),
    ] {
        assert_eq!(cached_instruction_support(byte), expected);
    }
}

#[test]
fn instruction_probe_writes_only_the_original_cache_values() {
    for (supported, version, expected) in [
        (Some(true), Some(1), (true, Some(1))),
        (Some(false), Some(1), (false, Some(2))),
        (None, Some(1), (false, Some(2))),
        (Some(true), None, (false, Some(2))),
        (Some(true), Some(0), (false, Some(2))),
        (Some(true), Some(2), (false, Some(2))),
    ] {
        assert_eq!(
            instruction_support_after_probe(InstructionSupportObservation::Reply {
                supported,
                version,
            }),
            expected
        );
    }
    assert_eq!(
        instruction_support_after_probe(InstructionSupportObservation::Rejected),
        (false, Some(2))
    );
    assert_eq!(
        instruction_support_after_probe(InstructionSupportObservation::Unavailable),
        (false, None)
    );
}
