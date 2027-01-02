use cma::store::account_erasure::activity_target_rules::{
    activity_id_byte, activity_window_matches, sandbox_activity_end, sandbox_activity_prefix,
    sandbox_activity_range, sandbox_activity_suffix,
};
use vstd::prelude::*;

verus! {

fn a_resource_target_yields_exactly_the_concrete_sandbox_id() {
    let plain_bytes: &[u8] = &[b's', b'a', b'n', b'd', b'b', b'o', b'x', b':', b'A', b'b', b'_', b'9', b'-'];
    let event_bytes: &[u8] = &[b's', b'a', b'n', b'd', b'b', b'o', b'x', b':', b'A', b'b', b'_', b'9', b'-', b':', b'e', b'v', b'e', b'n', b't', b's'];
    let invalid_bytes: &[u8] = &[b's', b'a', b'n', b'd', b'b', b'o', b'x', b'/', b'A', b'b', b'_', b'9', b'-'];
    let repeated_bytes: &[u8] = &[b's', b'a', b'n', b'd', b'b', b'o', b'x', b':', b'x', b':', b'e', b'v', b'e', b'n', b't', b's', b':', b'e', b'v', b'e', b'n', b't', b's'];
    let empty_bytes: &[u8] = &[b's', b'a', b'n', b'd', b'b', b'o', b'x', b':', b':', b'e', b'v', b'e', b'n', b't', b's'];
    proof! {
        let prefix = sandbox_activity_prefix();
        let suffix = sandbox_activity_suffix();
        let id = seq![b'A', b'b', b'_', b'9', b'-'];
        assert(plain_bytes@ =~= prefix + id);
        assert(event_bytes@ =~= prefix + id + suffix);
        assert(repeated_bytes@ =~= prefix + seq![b'x'] + suffix + suffix);
        assert(empty_bytes@ =~= prefix + suffix);
        assert(activity_window_matches(plain_bytes@, 0, prefix, 8));
        assert(activity_window_matches(event_bytes@, 0, prefix, 8));
        assert(activity_window_matches(event_bytes@, 13, suffix, 7));
        assert(activity_window_matches(repeated_bytes@, 16, suffix, 7));
        assert(activity_window_matches(empty_bytes@, 8, suffix, 7));
        assert(!activity_window_matches(invalid_bytes@, 0, prefix, 8)) by {
            assert(invalid_bytes@[7] != prefix[7]);
        }
        assert(sandbox_activity_end(plain_bytes@) == 13);
        assert(sandbox_activity_end(event_bytes@) == 13);
        assert(sandbox_activity_end(repeated_bytes@) == 16);
        assert(sandbox_activity_end(empty_bytes@) == 8);
        assert(!activity_id_byte(repeated_bytes@[9]));
        assert forall |i: int| 8 <= i < 13 implies activity_id_byte(#[trigger] plain_bytes@[i]) by {
            assert(plain_bytes@[i] == id[i - 8]);
        }
        assert forall |i: int| 8 <= i < 13 implies activity_id_byte(#[trigger] event_bytes@[i]) by {
            assert(event_bytes@[i] == id[i - 8]);
        }
    }
    let plain = sandbox_activity_range(Some("resource"), plain_bytes);
    let events = sandbox_activity_range(Some("resource"), event_bytes);
    let wrong_kind = sandbox_activity_range(Some("subject"), plain_bytes);
    let invalid_prefix = sandbox_activity_range(Some("resource"), invalid_bytes);
    let repeated_suffix = sandbox_activity_range(Some("resource"), repeated_bytes);
    let empty = sandbox_activity_range(Some("resource"), empty_bytes);
    assert(plain == Some((8, 13)) && events == Some((8, 13)) && wrong_kind.is_none() && invalid_prefix.is_none() && repeated_suffix.is_none() && empty.is_none()); // checks erasure_activity_target_rule with a_resource_target_yields_exactly_the_concrete_sandbox_id in store::account_erasure::round2_activity_tests::malformed_or_template_target_never_establishes_sandbox_identity
}

}
