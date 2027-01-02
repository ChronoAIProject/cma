use cma_operation_runner::fenced_timeout::provision_pre_post_rules::{
    provision_pre_post, DispatchAnswer, FundingClass, PrePostAction, PrePostObservation,
};

fn coverage(
    journaled: bool,
    result: Result<Option<u64>, FundingClass>,
) -> PrePostObservation<'static, u64, u64> {
    PrePostObservation::Coverage { journaled, result }
}

fn retry(class: FundingClass, attempt: u32) -> PrePostAction<'static, u64, u64> {
    let delay = match attempt {
        0 => 250,
        1 => 500,
        2 => 1000,
        _ => 2000,
    };
    assert_eq!(
        provision_pre_post(coverage(false, Err(class)), attempt),
        PrePostAction::RetryAfterMillis(delay)
    );
    PrePostAction::RetryAfterMillis(delay)
}

#[test]
fn pre_post_keeps_the_provider_result_and_the_retry_ties() {
    assert_eq!(
        provision_pre_post(PrePostObservation::<u64, u64>::Image(None), 0),
        PrePostAction::Fatal
    );
    assert_eq!(
        provision_pre_post(PrePostObservation::<u64, u64>::Image(Some("runtime")), 0),
        PrePostAction::Fund { image: "runtime" }
    );
    assert_eq!(
        retry(FundingClass::Conflict, 0),
        PrePostAction::RetryAfterMillis(250)
    );
    assert_eq!(
        retry(FundingClass::NotFound, 1),
        PrePostAction::RetryAfterMillis(500)
    );
    assert_eq!(
        retry(FundingClass::RateLimited, 2),
        PrePostAction::RetryAfterMillis(1000)
    );
    assert_eq!(
        retry(FundingClass::Retryable, 3),
        PrePostAction::RetryAfterMillis(2000)
    );
    assert_eq!(
        retry(FundingClass::Retryable, 4),
        PrePostAction::RetryAfterMillis(2000)
    );
    for class in [
        FundingClass::NotEnrolled,
        FundingClass::Unfunded,
        FundingClass::Invalid,
    ] {
        assert_eq!(
            provision_pre_post(coverage(true, Err(class)), 0),
            PrePostAction::Fatal
        );
    }
    assert_eq!(
        provision_pre_post(coverage(true, Ok(Some(40))), 0),
        PrePostAction::BeginJournaled { covered: Some(40) }
    );
    assert_eq!(
        provision_pre_post(coverage(false, Ok(None)), 0),
        PrePostAction::BeginPlain { covered: None }
    );
    assert_eq!(
        provision_pre_post(
            PrePostObservation::<u64, u64>::Acknowledgement(DispatchAnswer::Applied),
            0
        ),
        PrePostAction::Place
    );
    assert_eq!(
        provision_pre_post(
            PrePostObservation::<u64, u64>::Acknowledgement(DispatchAnswer::StaleFence),
            0
        ),
        PrePostAction::CustodyLost
    );
    assert_eq!(
        provision_pre_post(
            PrePostObservation::<u64, u64>::Acknowledgement(DispatchAnswer::Superseded),
            1
        ),
        PrePostAction::RetryAfterMillis(500)
    );
    assert_eq!(
        provision_pre_post(
            PrePostObservation::<u64, u64>::Acknowledgement(DispatchAnswer::StoreError),
            2
        ),
        PrePostAction::RetryAfterMillis(1000)
    );
    assert_eq!(
        provision_pre_post(PrePostObservation::<u64, u64>::Placement(true), 0),
        PrePostAction::CallProvider
    );
    assert_eq!(
        provision_pre_post(PrePostObservation::<u64, u64>::Placement(false), 0),
        PrePostAction::CustodyLost
    );
    assert_eq!(
        provision_pre_post(PrePostObservation::<u64, u64>::Provider(Ok(7)), 0),
        PrePostAction::Returned(Ok(7))
    );
    assert_eq!(
        provision_pre_post(PrePostObservation::<u64, u64>::Provider(Ok(8)), 0),
        PrePostAction::Returned(Ok(8))
    );
    assert_eq!(
        provision_pre_post(PrePostObservation::<u64, u64>::Provider(Err(3)), 0),
        PrePostAction::Returned(Err(3))
    );
    assert_eq!(
        provision_pre_post(PrePostObservation::<u64, u64>::Provider(Err(4)), 0),
        PrePostAction::Returned(Err(4))
    );
    assert_ne!(
        provision_pre_post(PrePostObservation::<u64, u64>::Provider(Ok(7)), 0),
        PrePostAction::Returned(Ok(8))
    );
    assert_ne!(
        provision_pre_post(PrePostObservation::<u64, u64>::Provider(Err(3)), 0),
        PrePostAction::Fatal
    );
}
