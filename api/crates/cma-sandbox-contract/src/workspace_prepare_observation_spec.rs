verus! {

pub open spec fn workspace_initialization_rule(observing: bool, plan: InitializationPlan) -> bool {
    plan is MarkTransport <==> observing
}

pub open spec fn workspace_observation_rule(event: ObservationEvent, observation: Option<Observation>) -> bool {
    let unrelated_transport = event matches ObservationEvent::NativeTransport { initializing }
        && !initializing;
    &&& (observation.is_none() <==> unrelated_transport)
    &&& (observation.is_some() ==> {
        let observed = observation.unwrap();
        &&& observed.wire_retryable.is_none()
        &&& (event is NativeTransport ==> observed.stage is PrepareRpc && observed.code is Transport)
        &&& (event is Inspection ==> observed.stage is RuntimeInspection && observed.code is Local)
        &&& (event is InvalidReceipt ==> observed.stage is ReceiptValidation && observed.code is InvalidReceipt)
    })
}

}
