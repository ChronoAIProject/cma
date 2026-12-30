verus! {
pub open spec fn reclamation_resolve_result<T>(keys: Seq<T>, result: bool) -> bool {
    result <==> keys.len() > 0
}

pub open spec fn reclamation_marker_result<T>(
    row: Option<(T, bool)>, result: ReclamationMarker<T>,
) -> bool {
    match result {
        ReclamationMarker::Current(value) => row == Some((value, true)),
        ReclamationMarker::Legacy(value) => row == Some((value, false)),
        ReclamationMarker::Missing => row is None,
    }
}

pub open spec fn reclamation_worker_ready_result(
    observed: Result<bool, DocumentError>, result: Result<(), DocumentError>,
) -> bool {
    ((result is Ok) <==> (observed == Ok(true)))
        && (observed == Ok(false) ==> result == Err(DocumentError::Unavailable))
        && (observed is Err ==> result == Err(observed->Err_0))
}

pub open spec fn reclamation_pass_result<E, T>(
    observed: Result<Result<(), E>, T>, result: ReclamationPass<E>,
) -> bool {
    match result {
        ReclamationPass::Completed => observed is Ok && observed->Ok_0 is Ok,
        ReclamationPass::Stopped(error) => observed == Ok(Err(error)),
        ReclamationPass::TimedOut => observed is Err,
    }
}

pub open spec fn reclamation_entry_result<T>(error: Option<DocumentError>, candidate: Option<T>, result: Result<Option<T>, DocumentError>) -> bool {
    &&& error is Some ==> result == Err(error->Some_0)
    &&& error is None ==> result == Ok(candidate)
}

pub open spec fn reclamation_step_result<K>(key: K, outcome: Result<(), DocumentError>, result: ReclamationStep<K>) -> bool {
    &&& outcome is Ok ==> result == ReclamationStep::Resolve(key)
    &&& outcome is Err ==> result == ReclamationStep::Repair(key, outcome->Err_0)
}

pub open spec fn reclamation_last_result<T>(entries: Seq<T>, result: Option<&T>) -> bool {
    &&& (result is None) == (entries.len() == 0)
    &&& result is Some ==> *result->Some_0 == entries.last()
}

pub open spec fn reclamation_delete_result<A,D>(
    observed: Result<A, (DocumentError, Option<D>)>,
    result: ReclamationDelete<A,D>,
) -> bool {
    match result {
        ReclamationDelete::Settle(acknowledged) => observed == Ok(acknowledged),
        ReclamationDelete::Defer { reason, delay } => observed == Err((reason, delay)),
    }
}

pub open spec fn reclamation_effect_progress_result<K>(
    key: K,
    recorded: Result<(), DocumentError>,
    retry: bool,
    result: Result<(K, bool), DocumentError>,
) -> bool {
    &&& recorded is Err ==> result == Err(recorded->Err_0)
    &&& recorded is Ok ==> result is Ok && result->Ok_0.0 == key && result->Ok_0.1 == !retry
}
}
