use cma_operation_runner::fenced_timeout::memory_startup_ready_rules::{
    memory_ready_authority, memory_ready_clear_legacy_message, memory_ready_log_slots,
    memory_ready_step, MemoryReadyAuthority, MemoryReadyCommand, MemoryReadyObservation,
    MemoryReadyReplay, MemoryReadyStep,
};
use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind};

#[test]
fn selected_ready_authority_respects_stale_fence_priority() {
    let original = ActiveOpLease::successor(
        None,
        "start".into(),
        MajorOpKind::StartAgent,
        "first".into(),
        0,
    )
    .unwrap();
    let successor = original.take_over("second".into(), 6100).unwrap();
    assert!(matches!(
        memory_ready_authority(Some(&successor), Some(&original), &original),
        MemoryReadyAuthority::StaleFence
    ));
    assert!(matches!(
        memory_ready_authority(Some(&original), Some(&successor), &original),
        MemoryReadyAuthority::Match(lease) if std::ptr::eq(lease, &original)
    ));
    assert!(matches!(
        memory_ready_authority(None, Some(&original), &original),
        MemoryReadyAuthority::Match(lease) if std::ptr::eq(lease, &original)
    ));
}

#[test]
fn publication_steps_keep_replay_and_first_command_before_writes() {
    let retained = |pin_matches, proof_matches, readback| MemoryReadyObservation::Pinned {
        pin_matches,
        prior: MemoryReadyReplay::Retained {
            proof_matches,
            source_matches: true,
            readback,
        },
    };
    for (observation, result) in [
        (retained(false, false, None), MemoryReadyStep::Superseded),
        (
            retained(false, true, Some(true)),
            MemoryReadyStep::Unresolved,
        ),
        (
            retained(true, true, None),
            MemoryReadyStep::ReadPriorEvidence,
        ),
        (
            retained(true, true, Some(false)),
            MemoryReadyStep::Unresolved,
        ),
        (retained(true, true, Some(true)), MemoryReadyStep::Replayed),
    ] {
        assert_eq!(memory_ready_step(observation), result);
    }
    let command =
        |has_release, command_key_matches, record_matches| MemoryReadyObservation::Command {
            first: Some(MemoryReadyCommand {
                has_release,
                command_key_matches,
                record_matches,
            }),
        };
    for (observation, result) in [
        (command(true, None, None), MemoryReadyStep::Superseded),
        (
            command(false, None, Some(true)),
            MemoryReadyStep::ReadCommandKey,
        ),
        (
            command(false, Some(false), Some(true)),
            MemoryReadyStep::Superseded,
        ),
        (
            command(false, Some(true), None),
            MemoryReadyStep::ReadCommandRecord,
        ),
        (
            command(false, Some(true), Some(false)),
            MemoryReadyStep::Superseded,
        ),
        (
            command(false, Some(true), Some(true)),
            MemoryReadyStep::StageWrites,
        ),
    ] {
        assert_eq!(memory_ready_step(observation), result);
    }
}

#[test]
fn message_binding_and_both_log_slots_are_preserved() {
    assert!(!memory_ready_clear_legacy_message::<u64>(None));
    assert!(memory_ready_clear_legacy_message::<u64>(Some(None)));
    assert!(!memory_ready_clear_legacy_message(Some(Some(&7))));
    assert_eq!(memory_ready_log_slots(7), Some([8, 9]));
    assert_eq!(
        memory_ready_log_slots(u64::MAX - 2),
        Some([u64::MAX - 1, u64::MAX])
    );
    assert_eq!(memory_ready_log_slots(u64::MAX - 1), None);
}
