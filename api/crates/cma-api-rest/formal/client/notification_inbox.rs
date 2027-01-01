use cma_api_rest::notifications::inbox::{inbox_mutation_status, inbox_problem, inbox_request_owner};
use cma_notifications::{
    inbox::{inbox_credential_class, inbox_subject_value},
    rules::CredentialClass,
    service::SendError,
};
use vstd::prelude::*;

verus! {

pub fn check_inbox_request_owner() {
    proof { reveal_strlit("alice"); reveal_strlit("bob"); reveal_strlit(""); }
    let browser = inbox_request_owner("alice", false, Some(("alice", CredentialClass::PersonBrowser)));
    let key = inbox_request_owner("alice", false, Some(("alice", CredentialClass::Key)));
    let foreign = inbox_request_owner("alice", false, Some(("bob", CredentialClass::Key)));
    let binding = inbox_request_owner("alice", true, Some(("alice", CredentialClass::Key)));
    let missing = inbox_request_owner("alice", false, None);
    let ghost exact = browser is Some && key is Some
        && inbox_subject_value(browser->Some_0)@ == "alice"@
        && inbox_credential_class(browser->Some_0) is PersonBrowser
        && inbox_subject_value(key->Some_0)@ == "alice"@
        && inbox_credential_class(key->Some_0) is Key
        && foreign is None && binding is None && missing is None;
    assert(exact); // checks request_owner_result with notification_inbox::check_inbox_request_owner in inbox_custody_refuses_absent_wrong_subject_and_binding_evidence
}

pub fn check_inbox_mutation_status() {
    let saved = inbox_mutation_status(Ok(Some(7_i64)));
    let missing = inbox_mutation_status(Ok(None::<i64>));
    let refused = inbox_mutation_status::<i64>(Err(SendError::Forbidden));
    assert(saved == Ok(()) && missing == Err(None) && refused == Err(Some(SendError::Forbidden))); // checks mutation_result with notification_inbox::check_inbox_mutation_status in inbox_routes_pass_exact_owner_class_and_request_fields
}

pub fn check_inbox_problem() {
    proof { reveal_strlit("forbidden"); reveal_strlit("invalid_notification"); reveal_strlit("notification_unavailable"); reveal_strlit("This caller cannot access this inbox."); reveal_strlit("The notification request is invalid."); reveal_strlit("Notifications are temporarily unavailable."); }
    let denied = inbox_problem(SendError::Forbidden);
    let invalid = inbox_problem(SendError::Invalid);
    let failed = inbox_problem(SendError::Corrupt);
    let ghost exact = denied.0 == 403 && denied.3@ == "forbidden"@
        && invalid.0 == 400 && invalid.3@ == "invalid_notification"@
        && failed.0 == 503 && failed.3@ == "notification_unavailable"@;
    assert(exact); // checks inbox_problem_result with notification_inbox::check_inbox_problem in inbox_routes_pass_exact_owner_class_and_request_fields
}

}
