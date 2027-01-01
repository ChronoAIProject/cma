use cma_conversation_service::observation_batch_rules::*;
use vstd::prelude::*;

verus! {

pub fn observation_batch_keeps_order_and_separates_failures() {
    let complete = observation_batch::<u64, (), ()>(3, Ok(Ok(vec![8u64, 3, 8])));
    let empty = observation_batch::<u64, (), ()>(0, Ok(Ok(Vec::new())));
    let short = observation_batch::<u64, (), ()>(2, Ok(Ok(vec![8u64])));
    let long = observation_batch::<u64, (), ()>(0, Ok(Ok(vec![8u64])));
    let store = observation_batch::<u64, (), ()>(0, Ok(Err(())));
    let deadline = observation_batch::<u64, (), ()>(0, Err(()));
    assert((complete matches Ok(records) && records@ == seq![8u64, 3, 8]) && (empty matches Ok(records) && records@.len() == 0) && (short matches Err(ObservationBatchFailure::Incomplete)) && (long matches Err(ObservationBatchFailure::Incomplete)) && (store matches Err(ObservationBatchFailure::StoreError)) && (deadline matches Err(ObservationBatchFailure::Deadline))); // checks observation_batch_rule with observation_batch_rules_client::observation_batch_keeps_order_and_separates_failures in observation_batch_rules::observation_batch_keeps_order_and_separates_failures
}

}
