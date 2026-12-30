verus! {
    pub open spec fn reuse_quiescence_result_rule<S, E>(
        current_status: S,
        pending: Result<bool, E>,
        result: Result<(), ReuseQuiescenceError<S, E>>,
    ) -> bool {
        &&& (result is Ok) == (pending == Ok(false))
        &&& match pending {
            Ok(false) => true,
            Ok(true) => result matches Err(ReuseQuiescenceError::PendingSetup { status }) && status == current_status,
            Err(error) => result == Err(ReuseQuiescenceError::Driver(error)),
        }
    }
}
