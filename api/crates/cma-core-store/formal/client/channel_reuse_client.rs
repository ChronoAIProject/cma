use cma_core_store::sandbox_transactions::channel_reuse::rules::{
    require_reuse_quiescence, ReuseQuiescenceError,
};
use vstd::prelude::*;

verus! {
    pub fn linked_reuse_quiescence_result(status: u16, observed: Result<bool, u32>) {
        let result = require_reuse_quiescence(status, observed);
        match observed {
            Ok(false) => assert(result == Ok(())),
            Ok(true) => assert(result == Err(ReuseQuiescenceError::PendingSetup { status })), // checks reuse_quiescence_result_rule with channel_reuse_client::linked_reuse_quiescence_result in channel_reuse::reuse_setup_preserves_failure_and_current_status
            Err(error) => assert(result == Err(ReuseQuiescenceError::Driver(error))),
        }
        let quiet = require_reuse_quiescence::<u16, u32>(41, Ok(false));
        let pending = require_reuse_quiescence::<u16, u32>(13, Ok(true));
        let driver = require_reuse_quiescence(53u16, Err(79u32));
        assert(quiet == Ok(()));
        assert(pending is Err);
        assert(driver == Err(ReuseQuiescenceError::Driver(79u32)));
    }
}
