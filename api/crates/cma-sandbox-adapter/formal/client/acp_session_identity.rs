use cma_sandbox_adapter::acp_session_validation::{project_session, validate, Refusal};
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_acp_session_identity(session: &str) {
    let result = validate(session);
    let ghost allowed = 0 < session.spec_bytes().len() < 1_025
        && (forall |i: int| 0 <= i < session@.len() ==> {
            let scalar = (#[trigger] session@[i]) as int;
            32 <= scalar < 127 || scalar > 159
        });
    assert((result == Ok(())) == allowed); // checks acp_session_identity_rule with check_acp_session_identity in acp_session_identity_preserves_unicode_and_byte_boundaries
    assert(!allowed ==> result == Err(Refusal::Invalid));

    let plain = validate("x");
    let control = validate("\u{9f}");
    proof {
        reveal_strlit("x");
        reveal_strlit("\u{9f}");
        assert("x"@ =~= seq!['x']);
        assert("\u{9f}"@ =~= seq!['\u{9f}']);
        assert("x".spec_bytes().len() == 1) by (compute);
    }
    assert(plain == Ok(()));
    assert(control == Err(Refusal::Invalid));
}

pub fn check_acp_session_projection(session: Option<&str>, bounded: bool) {
    let result = project_session(session, bounded);
    let ghost expected = match session {
        None => Err(Refusal::Missing),
        Some(original) => {
            let valid_text = 1 <= original.spec_bytes().len() < 1_025
                && forall |i: int| 0 <= i < original@.len() ==> {
                    let c = (#[trigger] original@[i]) as int;
                    32 <= c < 127 || 160 <= c
                };
            if !bounded || valid_text { Ok(original) } else { Err(Refusal::Invalid) }
        },
    };
    let ghost same_projection = match (result, expected) {
        (Ok(actual), Ok(original)) => actual@ == original@,
        (Err(actual), Err(refusal)) => actual == refusal,
        _ => false,
    };
    assert(same_projection); // checks acp_session_projection_rule with check_acp_session_projection in acp_session_projection_preserves_legacy_and_bounded_returns
    let absent = project_session(None, false);
    let legacy_empty = project_session(Some(""), false);
    let bounded_empty = project_session(Some(""), true);
    proof {
        reveal_strlit("");
        assert("".spec_bytes().len() == 0) by (compute);
    }
    assert(absent == Err(Refusal::Missing));
    assert(legacy_empty == Ok(""));
    assert(bounded_empty == Err(Refusal::Invalid));
}

}
