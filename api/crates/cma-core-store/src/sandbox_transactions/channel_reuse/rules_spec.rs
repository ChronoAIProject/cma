verus! {
    pub open spec fn reuse_quiescence_result_rule<S, E>(
        current_status: S,
        pending: Result<bool, E>,
        result: Result<(), ReuseQuiescenceError<S, E>>,
    ) -> bool {
        match result {
            Ok(()) => pending == Ok(false),
            Err(ReuseQuiescenceError::Driver(error)) => pending == Err(error),
            Err(ReuseQuiescenceError::PendingSetup { status }) =>
                pending == Ok(true) && status == current_status,
        }
    }
}
