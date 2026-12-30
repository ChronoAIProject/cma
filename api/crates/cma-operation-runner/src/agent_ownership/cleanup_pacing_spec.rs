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

pub open spec fn cleanup_attempt_slot_result(
    agent_active: bool, active_count: usize, capacity: usize, admitted: bool,
) -> bool {
    !admitted <==> agent_active || active_count >= capacity
}

}
