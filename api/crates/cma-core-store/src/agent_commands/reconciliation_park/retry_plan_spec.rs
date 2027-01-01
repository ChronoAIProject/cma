verus! {

pub open spec fn park_retry_eligible_result(parked: bool, terminal: bool, result: bool) -> bool {
    (terminal || !parked) <==> !result
}

pub open spec fn park_retry_identity_result<C, D, A>(
    evidence: &ParkRetryEvidence<'_, C, D, A>, result: (&str, &C, u64, &D, &A, u64, Option<u64>),
) -> bool {
    &&& (result.0@, result.1, result.2, result.3)
        == (evidence.marker@, evidence.command, evidence.command_revision, evidence.dispatch)
    &&& (result.4, result.5, result.6)
        == (evidence.agent, evidence.agent_revision, evidence.runtime_generation)
}

pub open spec fn park_retry_action_result<D>(
    token: &str, submitted: Option<&str>, agent: &D, command: &D,
    recheck: Option<Reason>, result: &ParkRetryAction<'_, D>,
) -> bool {
    match result {
        ParkRetryAction::ShowToken(displayed) => submitted.is_none() && displayed@ == token@,
        ParkRetryAction::Refuse => submitted matches Some(value) && value@ != token@,
        ParkRetryAction::Requeue { effects } => {
            &&& submitted matches Some(value) && value@ == token@
            &&& effects@[0] matches ParkRetryEffect::FenceAgent(row) && row == agent
            &&& effects@[1] matches ParkRetryEffect::UpdateCommand { row, update } && row == command
                && match update {
                    ParkRetryUpdate::RetainRecheck(reason) => recheck == Some(reason),
                    ParkRetryUpdate::RemoveMarker => recheck.is_none(),
                }
        }
    }
}

pub open spec fn park_retry_read_result<R>(
    submitted: Option<&str>, receipt: Option<&R>, result: &ParkRetryRead<'_, R>,
) -> bool {
    match result {
        ParkRetryRead::Missing => submitted.is_none() && receipt.is_none(),
        ParkRetryRead::Display(observed) => submitted.is_none() && receipt == Some(*observed),
        ParkRetryRead::Unchanged => submitted.is_some(),
    }
}

#[verifier::prophetic]
pub open spec fn park_retry_admitted_result<E, C: FnOnce() -> Result<(), E>>(
    parked: bool, terminal: bool, cancellation: C, result: bool,
) -> bool {
    if park_retry_eligible_result(parked, terminal, true) {
        exists |checked: Result<(), E>| #[trigger] cancellation.ensures((), checked) && result == (checked is Ok)
    } else {
        !result
    }
}

// Only an eligible park reads its cancellation.
pub open spec fn park_retry_asks(parked: bool, terminal: bool) -> bool {
    park_retry_eligible_result(parked, terminal, true)
}

// The retained cancellation is read with one result.
#[verifier::prophetic]
pub open spec fn single_cancellation_answer<E, C: FnOnce() -> Result<(), E>>(cancellation: C) -> bool {
    forall |a: Result<(), E>, b: Result<(), E>| #[trigger] cancellation.ensures((), a) && #[trigger] cancellation.ensures((), b) ==> a == b
}

}
