verus! {

pub open spec fn memory_event_sequence_result<E>(parent_present: bool, count: Option<Result<u64,E>>, result: Result<u64,MemoryEventSequenceError>) -> bool {
    if !parent_present {
        result == Err(MemoryEventSequenceError::MissingParent)
    } else {
        match count {
            None => result == Ok(1),
            Some(Ok(count)) => if count < u64::MAX { result matches Ok(next) && next as int == count as int + 1 } else { result == Err(MemoryEventSequenceError::Exhausted) },
            Some(Err(_)) => result == Err(MemoryEventSequenceError::Exhausted),
        }
    }
}

pub open spec fn memory_terminal_write_result<W,V,E>(observed: MemoryTerminalObservation<W,V,E>, action: MemoryTerminalAction<W,V,E>) -> bool {
    match observed {
        MemoryTerminalObservation::Transition { workspace, event, result: Ok(()) } => action == MemoryTerminalAction::Append { workspace, event },
        MemoryTerminalObservation::Appended { workspace, result: Ok(_) } => action == MemoryTerminalAction::Install(workspace),
        MemoryTerminalObservation::Transition { result: Err(error), .. } => action == MemoryTerminalAction::Refuse(error),
        MemoryTerminalObservation::Appended { result: Err(error), .. } => action == MemoryTerminalAction::Refuse(error),
    }
}

pub open spec fn memory_event_sequence_error_result<E>(
    error: MemoryEventSequenceError, not_found: E, sequence_conflict: E, result: E,
) -> bool {
    match error {
        MemoryEventSequenceError::MissingParent => result == not_found,
        MemoryEventSequenceError::Exhausted => result == sequence_conflict,
    }
}

}
