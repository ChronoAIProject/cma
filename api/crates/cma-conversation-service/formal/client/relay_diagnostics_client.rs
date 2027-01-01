use cma_conversation_service::relay_diagnostics::{AuthorityCheck, RecoveryTrigger, Refusal};
use vstd::prelude::*;

verus! {

pub fn check_diagnostic_refusal_label() {
    let changed = Refusal::AuthorityChanged(AuthorityCheck::FilePreviewIdentity).as_str();
    let owner = Refusal::OwnerMissing.as_str();
    assert(changed@ == "authority_changed"@ && owner@ == "owner_missing"@); // checks diagnostic_refusal_label_rule with relay_diagnostics_client::check_diagnostic_refusal_label in relay_diagnostics::has_the_original_refusal_and_authority_labels
}

pub fn check_diagnostic_refusal_authority() {
    let changed = Refusal::AuthorityChanged(AuthorityCheck::LeaseDeadline).authority_check();
    let missing = Refusal::OwnerMissing.authority_check();
    assert(changed matches Some(label) && label@ == "lease_deadline"@ && missing is None); // checks diagnostic_refusal_authority_rule with relay_diagnostics_client::check_diagnostic_refusal_authority in relay_diagnostics::has_the_original_refusal_and_authority_labels
}

pub fn check_diagnostic_authority_label() {
    let preview = AuthorityCheck::FilePreviewIdentity.as_str();
    let receiver = AuthorityCheck::SignedReceiver.as_str();
    assert(preview@ == "file_preview_identity"@ && receiver@ == "signed_receiver"@); // checks diagnostic_authority_label_rule with relay_diagnostics_client::check_diagnostic_authority_label in relay_diagnostics::has_the_original_refusal_and_authority_labels
}

pub fn check_diagnostic_recovery_trigger() {
    let marked = RecoveryTrigger::PeerOwnerHandoff.as_str();
    let unentered = RecoveryTrigger::VerifiedWriteNotEntered.as_str();
    assert(marked@ == "peer_owner_handoff"@ && unentered@ == "verified_write_not_entered"@); // checks diagnostic_recovery_trigger_rule with relay_diagnostics_client::check_diagnostic_recovery_trigger in relay_diagnostics::has_the_original_recovery_trigger_labels
}

}
