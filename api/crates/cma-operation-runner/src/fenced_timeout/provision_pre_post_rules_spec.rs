verus! {

pub open spec fn pre_post_retry_millis(attempt: u32) -> u64 {
    if attempt == 0 {
        250
    } else if attempt == 1 {
        500
    } else if attempt == 2 {
        1000
    } else {
        2000
    }
}

pub open spec fn funding_retries(class: FundingClass) -> bool {
    class is Conflict || class is NotFound || class is RateLimited || class is Retryable
}

pub open spec fn provision_pre_post_result<'a, H, E>(
    observed: PrePostObservation<'a, H, E>,
    attempt: u32,
    action: PrePostAction<'a, H, E>,
) -> bool {
    &&& ((action matches PrePostAction::Fatal) <==> (
        observed matches PrePostObservation::Image(None)
        || (observed matches PrePostObservation::Coverage { result: Err(class), .. }
            && !funding_retries(class))))
    &&& ((action == PrePostAction::RetryAfterMillis(pre_post_retry_millis(attempt))) <==> (
        (observed matches PrePostObservation::Coverage { result: Err(class), .. }
            && funding_retries(class))
        || observed matches PrePostObservation::Acknowledgement(DispatchAnswer::Superseded)
        || observed matches PrePostObservation::Acknowledgement(DispatchAnswer::StoreError)))
    &&& ((action matches PrePostAction::CustodyLost) <==> (
        observed matches PrePostObservation::Acknowledgement(DispatchAnswer::StaleFence)
        || (observed matches PrePostObservation::Placement(accepted) && !accepted)))
    &&& (forall|image: &'a str|
        action == PrePostAction::Fund { image } <==>
            observed == PrePostObservation::Image(Some(image)))
    &&& (forall|covered: Option<u64>|
        action == PrePostAction::BeginJournaled { covered } <==> (
            observed matches PrePostObservation::Coverage { journaled, result: Ok(got) }
                && journaled
                && got == covered))
    &&& (forall|covered: Option<u64>|
        action == PrePostAction::BeginPlain { covered } <==> (
            observed matches PrePostObservation::Coverage { journaled, result: Ok(got) }
                && !journaled
                && got == covered))
    &&& ((action matches PrePostAction::Place) <==>
        (observed matches PrePostObservation::Acknowledgement(DispatchAnswer::Applied)))
    &&& ((action matches PrePostAction::CallProvider) <==>
        (observed matches PrePostObservation::Placement(accepted) && accepted))
    &&& (forall|result: Result<H, E>|
        action == PrePostAction::Returned(result) <==>
            observed == PrePostObservation::Provider(result))
}

}
