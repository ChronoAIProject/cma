use cma_operation_runner::fenced_timeout::create_workspace_memory_finish::*;
use vstd::prelude::*;

verus! {

pub fn check_memory_event_sequence() {
    let missing = memory_event_sequence::<u64>(false, Some(Err(17)));
    let empty = memory_event_sequence::<u64>(true, None);
    let first = memory_event_sequence::<u64>(true, Some(Ok(0)));
    let last = memory_event_sequence::<u64>(true, Some(Ok(u64::MAX - 1)));
    let overflow = memory_event_sequence::<u64>(true, Some(Ok(u64::MAX)));
    let unreadable = memory_event_sequence(true, Some(Err(19u64)));
    assert(missing == Err(MemoryEventSequenceError::MissingParent) && empty == Ok(1) && first == Ok(1) && last == Ok(u64::MAX) && overflow == Err(MemoryEventSequenceError::Exhausted) && unreadable == Err(MemoryEventSequenceError::Exhausted)); // checks memory_event_sequence_result with create_workspace_memory_finish_client::check_memory_event_sequence in create_workspace_memory_finish::memory_event_sequence_preserves_parent_and_overflow_priority
}

pub fn check_memory_terminal_write() {
    let append = memory_terminal_write::<u64,u64,u64>(MemoryTerminalObservation::Transition { workspace: 7, event: 11, result: Ok(()) });
    let refused = memory_terminal_write::<u64,u64,u64>(MemoryTerminalObservation::Transition { workspace: 13, event: 17, result: Err(19) });
    let install = memory_terminal_write::<u64,u64,u64>(MemoryTerminalObservation::Appended { workspace: 23, result: Ok(29) });
    let failed_event = memory_terminal_write::<u64,u64,u64>(MemoryTerminalObservation::Appended { workspace: 31, result: Err(37) });
    assert(append == MemoryTerminalAction::Append { workspace: 7, event: 11 } && refused == MemoryTerminalAction::Refuse(19) && install == MemoryTerminalAction::Install(23) && failed_event == MemoryTerminalAction::Refuse(37)); // checks memory_terminal_write_result with create_workspace_memory_finish_client::check_memory_terminal_write in create_workspace_memory_finish::memory_terminal_write_requires_both_effects
}

pub fn check_memory_event_sequence_error() {
    let missing = memory_event_sequence_error(MemoryEventSequenceError::MissingParent, 13u64, 17u64);
    let exhausted = memory_event_sequence_error(MemoryEventSequenceError::Exhausted, 13u64, 17u64);
    assert(missing == 13 && exhausted == 17); // checks memory_event_sequence_error_result with create_workspace_memory_finish_client::check_memory_event_sequence_error in create_workspace_memory_finish::memory_event_sequence_errors_map_to_distinct_store_errors
}

}
