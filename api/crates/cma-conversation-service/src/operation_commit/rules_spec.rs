verus! {

pub open spec fn operation_write_retry_rule<T, E>(
    observed: Result<T, Option<E>>,
    result: OperationWrite<T, E>,
) -> bool {
    match result {
        OperationWrite::Dispatch(prepared) => observed == Ok(prepared),
        OperationWrite::Retry => observed == Err(None),
        OperationWrite::Refuse(error) => observed == Err(Some(error)),
    }
}

pub open spec fn operation_revision_rule(current: u64, proposed: u64, result: Revision) -> bool {
    match result {
        Revision::Advance(revision) => current == proposed && revision as int == current as int + 1,
        Revision::Preserve(revision) => proposed != current && revision == proposed,
        Revision::Overflow => proposed == current && current == u64::MAX,
    }
}

pub open spec fn operation_last_sequence_rule(previous: u64, count: usize, result: Option<u64>) -> bool {
    let last = previous as int + count as int;
    match result {
        Some(sequence) => sequence as int == last,
        None => last > u64::MAX as int,
    }
}

pub open spec fn operation_fences_rule<G, S, C, E, T>(
    admission: Option<&G>, observed: OperationFences<S, C, E, T>, result: OperationFences<S, C, E, T>,
) -> bool {
    (admission is Some ==> observed == result)
        && (admission is None ==> result.settings is None && result.command is None
            && result.execution is None && result.trigger is None)
}

}
