verus! {

pub open spec fn diagnostic_refusal_label_rule(reason: Refusal, label: &str) -> bool {
    match reason {
        Refusal::AdmissionClosed => label@ == "admission_closed"@,
        Refusal::CoordinatorNotReady => label@ == "coordinator_not_ready"@,
        Refusal::AuthorizationUnavailable => label@ == "authorization_unavailable"@,
        Refusal::MembershipUnavailable => label@ == "membership_unavailable"@,
        Refusal::OwnerLookupUnavailable => label@ == "owner_lookup_unavailable"@,
        Refusal::OwnerMissing => label@ == "owner_missing"@,
        Refusal::OwnerMemberUnavailable => label@ == "owner_member_unavailable"@,
        Refusal::AuthorityChanged(_) => label@ == "authority_changed"@,
        Refusal::PeerSignature => label@ == "peer_signature"@,
        Refusal::PeerTransport => label@ == "peer_transport"@,
        Refusal::PeerResponse => label@ == "peer_response"@,
        Refusal::HandoffRecoveryDeadline => label@ == "handoff_recovery_deadline"@,
        Refusal::ObserverSlotsExhausted => label@ == "observer_slots_exhausted"@,
        Refusal::BodyBudgetExhausted => label@ == "body_budget_exhausted"@,
        Refusal::BodyTooLarge => label@ == "body_too_large"@,
        Refusal::InvalidAgent => label@ == "invalid_agent"@,
        Refusal::PeerProofMissing => label@ == "peer_proof_missing"@,
        Refusal::OwnerNotLocal => label@ == "owner_not_local"@,
        Refusal::ExecutionAuthorityMissing => label@ == "execution_authority_missing"@,
        Refusal::LiveUpdatesUnavailable => label@ == "live_updates_unavailable"@,
        Refusal::ControlTransportMissing => label@ == "control_transport_missing"@,
        Refusal::ControlBindingUnavailable => label@ == "control_binding_unavailable"@,
        Refusal::ControlExchangeFailed => label@ == "control_exchange_failed"@,
        Refusal::ControlExchangeDeadline => label@ == "control_exchange_deadline"@,
    }
}

pub open spec fn diagnostic_authority_label_rule(check: AuthorityCheck, label: &str) -> bool {
    match check {
        AuthorityCheck::FilePreviewIdentity => label@ == "file_preview_identity"@,
        AuthorityCheck::VerifiedFileOwner => label@ == "verified_file_owner"@,
        AuthorityCheck::ControlDestination => label@ == "control_destination"@,
        AuthorityCheck::ControlLineage => label@ == "control_lineage"@,
        AuthorityCheck::SignedReceiver => label@ == "signed_receiver"@,
        AuthorityCheck::LeaseDeadline => label@ == "lease_deadline"@,
        AuthorityCheck::LocalAcquireError => label@ == "local_acquire_error"@,
        AuthorityCheck::LocalAuthorityUnavailable => label@ == "local_authority_unavailable"@,
        AuthorityCheck::ResolvedAuthorityCurrent => label@ == "resolved_authority_current"@,
        AuthorityCheck::ResolvedOwnerToken => label@ == "resolved_owner_token"@,
        AuthorityCheck::SignedOwnerToken => label@ == "signed_owner_token"@,
        AuthorityCheck::ExecutionGuard => label@ == "execution_guard"@,
        AuthorityCheck::ExecutionAgent => label@ == "execution_agent"@,
    }
}

pub open spec fn diagnostic_recovery_trigger_rule(trigger: RecoveryTrigger, label: &str) -> bool {
    match trigger {
        RecoveryTrigger::PeerConnectionFailed => label@ == "peer_connection_failed"@,
        RecoveryTrigger::PeerOwnerHandoff => label@ == "peer_owner_handoff"@,
        RecoveryTrigger::VerifiedWriteNotEntered => label@ == "verified_write_not_entered"@,
    }
}

pub open spec fn diagnostic_refusal_authority_rule(
    reason: Refusal, label: Option<&str>,
) -> bool {
    match label {
        Some(value) => reason matches Refusal::AuthorityChanged(check) && diagnostic_authority_label_rule(check, value),
        None => !(reason is AuthorityChanged),
    }
}

}
