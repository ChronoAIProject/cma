use cma_sandbox_adapter::acp_provider_status::{
    provider_status, status_at, status_prefix, status_whitespace,
};
use vstd::prelude::*;

verus! {

pub fn check_provider_status_bound() {
    let empty: &[u8] = &[];
    assert(empty@.len() == 0);
    let none = provider_status(empty);
    assert(none is None);

    // "unexpected status 045: body", including the leading zero.
    let sample: &[u8] = &[
        b'u', b'n', b'e', b'x', b'p', b'e', b'c', b't', b'e', b'd', b' ',
        b's', b't', b'a', b't', b'u', b's', b' ', b'0', b'4', b'5', b':',
        b' ', b'b', b'o', b'd', b'y',
    ];
    proof {
        assert(sample@.subrange(0, 18) =~= status_prefix());
        assert(status_at(sample@, 0));
        assert forall |start: int| #[trigger] status_at(sample@, start)
            implies start == 0 by {
            if start > 0 {
                assert(status_whitespace(sample@[0]));
            }
        }
    }
    let ordinary = provider_status(sample);
    assert(ordinary == Some(45)); // checks provider_status_rule with acp_provider_status_client::check_provider_status_bound in acp_provider_status::status_parser_keeps_the_exact_decimal_and_opaque_suffix
}

}
