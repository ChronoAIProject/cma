//! Verify the deciding function from the source used by the adapter.

#[path = "../../src/hosted/live/retained_output_identity.rs"]
mod retained_output_identity;

use retained_output_identity::{session_id_refusal, SessionIdCheck};
use vstd::prelude::*;

verus! {

fn check_scoped_session_id(id: SessionIdCheck) {
    let result = session_id_refusal(id);
    assert((result is Some) == !matches!(id, SessionIdCheck::String { matches_session: true }));
}

fn check_refusal_labels() {
    let missing = session_id_refusal(SessionIdCheck::Missing);
    assert(missing is Some && missing->Some_0@ == "missing"@); // checks session_id_refusal_rule with retained_output_identity::check_refusal_labels in acp_session_identity_tests::absent_and_wrong_type_identity_preserve_fixed_missing_identity_error
    let non_string = session_id_refusal(SessionIdCheck::NonString);
    assert(non_string is Some && non_string->Some_0@ == "not_string"@);
    let different = session_id_refusal(SessionIdCheck::String { matches_session: false });
    assert(different is Some && different->Some_0@ == "different"@);
    let matching = session_id_refusal(SessionIdCheck::String { matches_session: true });
    assert(matching is None);
}

}
