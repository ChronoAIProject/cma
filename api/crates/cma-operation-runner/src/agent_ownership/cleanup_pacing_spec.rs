verus! {

pub open spec fn background_handoff_ownership_error(
    source: BackgroundHandoffError, result: OwnershipError,
) -> bool {
    &&& (source matches BackgroundHandoffError::ReceiverUnavailable(detail)
        ==> result == OwnershipError::Unavailable(detail))
    &&& (source matches BackgroundHandoffError::Ownership(error) ==> result == error)
}

pub open spec fn background_handoff_error_result(
    acknowledged: bool, original: OwnershipError, result: BackgroundHandoffError,
) -> bool {
    let receiver_unavailable = !acknowledged && original is Unavailable;
    &&& (result is ReceiverUnavailable <==> receiver_unavailable)
    &&& (result matches BackgroundHandoffError::ReceiverUnavailable(detail)
        ==> original == OwnershipError::Unavailable(detail))
    &&& (result matches BackgroundHandoffError::Ownership(error) ==> original == error)
}

pub open spec fn handoff_retry_evidence_result(
    original: BackgroundHandoffError, evidence: (HandoffFailure, bool),
) -> bool {
    &&& (evidence.0 matches HandoffFailure::ReceiverUnavailable(detail)
        ==> original == BackgroundHandoffError::ReceiverUnavailable(detail))
    &&& (evidence.0 matches HandoffFailure::Ownership(error)
        ==> original == BackgroundHandoffError::Ownership(error))
    &&& (evidence.1 <==> (original matches BackgroundHandoffError::Ownership(error)
        && error is Unavailable))
}

pub open spec fn cleanup_attempt_slot_result(
    agent_active: bool, active_count: usize, capacity: usize, admitted: bool,
) -> bool {
    !admitted <==> agent_active || active_count >= capacity
}

pub open spec fn cleanup_deferral_result(
    enabled: bool, active: Option<bool>, cooldown_ns: Option<u128>, result: CleanupDeferral,
) -> bool {
    let positive_cooldown = cooldown_ns matches Some(remaining) && remaining > 0;
    &&& (result is Disabled <==> !enabled)
    &&& (result is ReadActive <==> enabled && active is None)
    &&& (result is ReadCooldown <==> enabled && active == Some(false) && cooldown_ns is None)
    &&& (result is Deferred <==> enabled
        && (active == Some(true) || (active == Some(false) && positive_cooldown)))
    &&& (result is Due <==> enabled && active == Some(false) && cooldown_ns == Some(0))
}

pub open spec fn cleanup_intervention_result(failures: u32, intervention: bool) -> bool {
    !intervention <==> failures < 10
}

pub open spec fn cleanup_history_agent_result<Agent>(enabled: bool, agent: &Agent, result: Option<&Agent>) -> bool {
    &&& (result is Some <==> enabled)
    &&& (result matches Some(acknowledged) ==> acknowledged == agent)
}

pub open spec fn confirmed_cleanup_binding_result<Binding>(
    observation: Option<(Binding, bool)>, result: Option<Binding>,
) -> bool {
    &&& (result is Some <==> observation matches Some((_, true)))
    &&& (result matches Some(binding) ==> observation == Some((binding, true)))
}

}
