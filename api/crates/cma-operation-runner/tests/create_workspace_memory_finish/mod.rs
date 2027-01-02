use cma_operation_runner::fenced_timeout::create_workspace_memory_finish::*;

#[test]
fn memory_event_sequence_preserves_parent_and_overflow_priority() {
    use MemoryEventSequenceError::{Exhausted, MissingParent};
    assert_eq!(
        memory_event_sequence::<u64>(false, Some(Err(17))),
        Err(MissingParent)
    );
    assert_eq!(memory_event_sequence::<u64>(true, None), Ok(1));
    assert_eq!(memory_event_sequence::<u64>(true, Some(Ok(0))), Ok(1));
    assert_eq!(
        memory_event_sequence::<u64>(true, Some(Ok(u64::MAX - 1))),
        Ok(u64::MAX)
    );
    assert_eq!(
        memory_event_sequence::<u64>(true, Some(Ok(u64::MAX))),
        Err(Exhausted)
    );
    assert_eq!(
        memory_event_sequence(true, Some(Err(19u64))),
        Err(Exhausted)
    );
}

#[test]
fn memory_terminal_write_requires_both_effects() {
    use MemoryTerminalAction::*;
    use MemoryTerminalObservation::*;
    assert_eq!(
        memory_terminal_write::<u64, u64, u64>(Transition {
            workspace: 7,
            event: 11,
            result: Ok(())
        }),
        Append {
            workspace: 7,
            event: 11
        }
    );
    assert_eq!(
        memory_terminal_write::<u64, u64, u64>(Transition {
            workspace: 13,
            event: 17,
            result: Err(19)
        }),
        Refuse(19)
    );
    assert_eq!(
        memory_terminal_write::<u64, u64, u64>(Appended {
            workspace: 23,
            result: Ok(29)
        }),
        Install(23)
    );
    assert_eq!(
        memory_terminal_write::<u64, u64, u64>(Appended {
            workspace: 31,
            result: Err(37)
        }),
        Refuse(37)
    );
}

#[test]
fn memory_event_sequence_errors_map_to_distinct_store_errors() {
    use MemoryEventSequenceError::{Exhausted, MissingParent};

    assert_eq!(memory_event_sequence_error(MissingParent, 13, 17), 13);
    assert_eq!(memory_event_sequence_error(Exhausted, 13, 17), 17);
}
