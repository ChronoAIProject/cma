verus! {

// Each settlement failure has exactly its public diagnostic label.
pub open spec fn failure_label(failure: ReceiverSettlementFailure, label: &str) -> bool {
    &&& (failure is Deadline) == (label@ == "deadline"@)
    &&& (failure is Unavailable) == (label@ == "unavailable"@)
    &&& (failure is IncompatibleProtocol) == (label@ == "incompatible_protocol"@)
    &&& (failure is Invalid) == (label@ == "invalid"@)
    &&& (failure is AuthorityLost) == (label@ == "authority_lost"@)
    &&& (failure is Unclassified) == (label@ == "unclassified"@)
}

// Deadline and unavailable are the only failures safe to treat as transient.
pub open spec fn transient_failure(failure: ReceiverSettlementFailure, answer: bool) -> bool {
    answer == (failure is Deadline || failure is Unavailable)
}

}
