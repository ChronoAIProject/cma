//! Verify the deciding function from the source used by the adapter.

#[path = "../../src/hosted/retained_output_identity.rs"]
mod retained_output_identity;

use retained_output_identity::{retained_recovery_error, session_id_refusal, RetainedFailure, SessionIdCheck};
use vstd::prelude::*;

verus! {

fn check_scoped_session_id(id: SessionIdCheck) {
    let result = session_id_refusal(id);
    assert((result is Some) == !matches!(id, SessionIdCheck::String { matches_session: true }));
}

fn check_refusal_labels() {
    let missing = session_id_refusal(SessionIdCheck::Missing);
    assert(missing is Some && missing->Some_0@ == "missing"@); // checks session_id_refusal_rule with check_refusal_labels in absent_and_wrong_type_identity_preserve_fixed_missing_identity_error
    let non_string = session_id_refusal(SessionIdCheck::NonString);
    assert(non_string is Some && non_string->Some_0@ == "not_string"@);
    let different = session_id_refusal(SessionIdCheck::String { matches_session: false });
    assert(different is Some && different->Some_0@ == "different"@);
    let matching = session_id_refusal(SessionIdCheck::String { matches_session: true });
    assert(matching is None);
}

fn retained_failure_for_every_kind(failure: RetainedFailure) {
    let result = retained_recovery_error(failure, 1u8, 2u8);
    assert((result == 1u8) <==> failure is OperationIdentityConflict);
    assert((result == 2u8) <==> !(failure is OperationIdentityConflict));
}

fn retained_failure_selects_exact_recovery_error() {
    let conflict = retained_recovery_error(RetainedFailure::OperationIdentityConflict, 1u8, 2u8);
    let unavailable = retained_recovery_error(RetainedFailure::Unavailable, 1u8, 2u8);
    let stale = retained_recovery_error(RetainedFailure::StaleFence, 1u8, 2u8);
    assert(conflict == 1u8 && unavailable == 2u8 && stale == 2u8); // checks retained_recovery_error_rule with retained_failure_selects_exact_recovery_error in hosted::provider_transport::tests::capacity_recovery::retained_failure_prevents_input_reattachment
}
}
