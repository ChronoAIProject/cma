use cma_sandbox_adapter::retained_output_identity::{session_id_refusal, SessionIdCheck};
use vstd::prelude::*;

verus! {

pub fn check_scoped_session_id(id: SessionIdCheck<'_>, session: &str) {
    let result = session_id_refusal(id, session);
    let ghost accepted = match id {
        SessionIdCheck::String(actual) => actual@ == session@,
        _ => false,
    };
    assert((result is None) == accepted); // checks session_id_refusal_rule with check_scoped_session_id in retained_output_identity_keeps_distinct_refusals
    assert(match id {
        SessionIdCheck::Missing => result is Some && result->Some_0@ == "missing"@,
        SessionIdCheck::NonString => result is Some && result->Some_0@ == "not_string"@,
        SessionIdCheck::String(actual) => actual@ == session@
            || (result is Some && result->Some_0@ == "different"@),
    });
}

fn check_refusal_labels() {
    let missing = session_id_refusal(SessionIdCheck::Missing, "active");
    let non_string = session_id_refusal(SessionIdCheck::NonString, "active");
    let different = session_id_refusal(SessionIdCheck::String("earlier"), "active");
    let matching = session_id_refusal(SessionIdCheck::String("active"), "active");
    proof {
        reveal_strlit("earlier");
        reveal_strlit("active");
    }
    assert(missing is Some && missing->Some_0@ == "missing"@);
    assert(non_string is Some && non_string->Some_0@ == "not_string"@);
    assert(different is Some && different->Some_0@ == "different"@);
    assert(matching is None);
}

}
