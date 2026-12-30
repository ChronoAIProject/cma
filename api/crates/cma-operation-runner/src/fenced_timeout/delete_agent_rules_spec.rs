verus! {

pub open spec fn delete_purge_action_result<R, E>(
    reply: Result<Option<R>, DeletePurgeFailure<E>>,
    action: DeletePurgeAction<R, E>,
) -> bool {
    match action {
        DeletePurgeAction::Settle(receipt) => reply == Ok(Some(receipt)),
        DeletePurgeAction::AwaitingQuiescence => reply == Ok(None),
        DeletePurgeAction::StaleFence => reply == Err(DeletePurgeFailure::StaleFence),
        DeletePurgeAction::Superseded => reply == Err(DeletePurgeFailure::AccessRevoked),
        DeletePurgeAction::Retry(error) => reply == Err(DeletePurgeFailure::Retryable(error)),
    }
}

}
