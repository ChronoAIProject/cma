use cma_core_store::sandbox_storage::legacy_sessions::rules::*;
use vstd::prelude::*;

verus! {
    proof fn identity_examples()
        ensures
            "x"@.len() == 1,
            "x"@[0] == 'x',
            !"x"@[0].is_whitespace(),
            ""@.len() == 0,
            vstd::utf8::encode_utf8("x"@).len() == 1,
    {
        reveal_strlit("x");
        reveal_strlit("");
        assert("x"@ =~= seq!['x']);
        assert(vstd::utf8::encode_utf8(seq!['x']).len() == 1) by (compute);
        assert(!'x'.is_whitespace());
    }

    pub fn linked_legacy_target() {
        proof { identity_examples(); }
        let parent = valid_legacy_target(LegacySessionTarget::Sandbox("x"));
        let blank = valid_legacy_target(LegacySessionTarget::Sandbox(""));
        let lease = valid_legacy_target(LegacySessionTarget::Lease { sandbox: "x", session: "x" });
        let no_session = valid_legacy_target(LegacySessionTarget::Lease { sandbox: "x", session: "" });
        proof {
            assert(exists|i:int| 0 <= i < "x"@.len() && !(#[trigger] "x"@[i]).is_whitespace()) by {
                assert(!"x"@[0].is_whitespace());
            }
        }
        assert(parent && !blank && lease && !no_session); // checks legacy_target_result_rule with legacy_sessions_client::linked_legacy_target in legacy_sessions::legacy_session_targets_require_the_bounded_identity
    }

    pub fn linked_legacy_timed_target() {
        proof { identity_examples(); }
        let present = valid_legacy_timed_target(LegacySessionTarget::Sandbox("x"),
            || -> (sample: Option<u64>) ensures sample == Some(0u64), { Some(0) });
        let missing = valid_legacy_timed_target(LegacySessionTarget::Sandbox("x"),
            || -> (sample: Option<u64>) ensures sample is None, { None });
        let blank = valid_legacy_timed_target(LegacySessionTarget::Sandbox(""),
            || -> (sample: Option<u64>) requires false, ensures sample is None, { None });
        proof {
            assert(exists|i:int| 0 <= i < "x"@.len() && !(#[trigger] "x"@[i]).is_whitespace()) by {
                assert(!"x"@[0].is_whitespace());
            }
        }
        assert(present && !missing && !blank); // checks legacy_timed_target_rule with legacy_sessions_client::linked_legacy_timed_target in legacy_sessions::legacy_session_targets_require_the_bounded_identity
    }

    pub fn linked_legacy_session_write(count: u64) {
        let renew = legacy_session_write(LegacySessionWrite::Renew, count);
        let close = legacy_session_write(LegacySessionWrite::Close, count);
        let fence = legacy_session_write(LegacySessionWrite::ParentFence, count);
        let exact = legacy_session_write(LegacySessionWrite::Close, 1);
        let absent = legacy_session_write(LegacySessionWrite::Renew, 0);
        let ghost expected = exact == Ok(true) && absent == Err(LegacyWriteRefusal::MissingSession)
            && (count == 1 ==> renew == Ok(true) && close == Ok(true) && fence == Ok(false))
            && (count != 1 ==> renew == Err(LegacyWriteRefusal::MissingSession)
                && close == Ok(false) && fence == Err(LegacyWriteRefusal::ParentConflict));
        assert(expected); // checks legacy_session_write_rule with legacy_sessions_client::linked_legacy_session_write in legacy_sessions::legacy_session_write_preserves_the_parent_fence_and_refusal
    }

    pub fn linked_legacy_field_count(count: usize) {
        let candidate = legacy_field_count(count);
        let old = legacy_field_count(3);
        let extra = legacy_field_count(4);
        assert(candidate == (count == 3) && old && !extra); // checks legacy_field_count_rule with legacy_sessions_client::linked_legacy_field_count in legacy_sessions::legacy_session_targets_require_the_bounded_identity
    }
}
