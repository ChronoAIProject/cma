use cma_conversation_service::observation_batch_rules::{observation_batch, ObservationBatchFailure};

#[test]
fn observation_batch_keeps_order_and_separates_failures() {
    let classify = observation_batch::<u64, &str, &str>;
    assert_eq!(
        classify(3, Ok(Ok(vec![8, 3, 8]))),
        Ok(vec![8, 3, 8]),
    );
    assert_eq!(classify(0, Ok(Ok(Vec::new()))), Ok(Vec::new()));
    assert_eq!(classify(2, Ok(Ok(vec![8]))), Err(ObservationBatchFailure::Incomplete));
    assert_eq!(classify(0, Ok(Ok(vec![8]))), Err(ObservationBatchFailure::Incomplete));
    assert_eq!(classify(0, Ok(Err("store"))), Err(ObservationBatchFailure::StoreError));
    assert_eq!(classify(0, Err("timeout")), Err(ObservationBatchFailure::Deadline));
}
