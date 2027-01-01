use cma_sandbox_contract::error::stale_fence_from_conflict;
use vstd::prelude::*;

verus! {

pub fn check_stale_fence_conflict() {
    let accepted = stale_fence_from_conflict(
        409,
        #[verus_spec(fence: Option<u64> => ensures fence == Some(29))]
        || Some(29),
    );
    assert(accepted == Some(29)); // checks stale_fence_conflict_rule with stale_fence_client::check_stale_fence_conflict in boundary::errors::conflict_reports_only_the_exact_decoded_fence

    let unread = stale_fence_from_conflict(
        422,
        #[verus_spec(fence: Option<u64> => ensures fence == Some(29))]
        || Some(29),
    );
    assert(unread is None);
    let invalid = stale_fence_from_conflict(
        409,
        #[verus_spec(fence: Option<u64> => ensures fence == None)]
        || None,
    );
    assert(invalid is None);
}

}
