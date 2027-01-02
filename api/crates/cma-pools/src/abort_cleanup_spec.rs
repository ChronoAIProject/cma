verus! {

pub open spec fn abort_cleanup_action_rule<T, E>(
    outcome: Result<T, E>, result: AbortCleanupAction<E>,
) -> bool {
    &&& (result is WakeOutbox <==> outcome.is_ok())
    &&& match result {
        AbortCleanupAction::Deferred(error) => outcome == Err(error),
        AbortCleanupAction::WakeOutbox => true,
    }
}

}
