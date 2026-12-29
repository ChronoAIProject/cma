use cma_conversation_service::media_continuations::{parent_source_is_valid, source_window_is_current};
use vstd::prelude::*;

verus! {

pub fn media_source_requires_future_expiry(expiry: i64, now: u64, generation: Option<u64>) {
    let observed = source_window_is_current(expiry, now, generation);
    let missing_generation = source_window_is_current(60, 59, None);
    let elapsed = source_window_is_current(59, 59, Some(4));
    let zero_generation = source_window_is_current(60, 59, Some(0));
    assert((observed ==> expiry as int > now as int && generation != Some(0)) && missing_generation && !elapsed && !zero_generation); // checks media_source_window with media_source_requires_future_expiry in media_source_requires_a_live_window_and_revisioned_binding_parent
}

pub fn media_parent_requires_exact_binding_prefix(
    has_continuation: bool, external_event: bool, revision: Option<u64>, authority: &[u8],
) {
    let observed = parent_source_is_valid(has_continuation, external_event, revision, authority);
    let binding = [b'b', b'i', b'n', b'd', b'i', b'n', b'g', b':'];
    let wrong = [b'b', b'i', b'n', b'd', b'i', b'n', b'g', b'-'];
    let root = parent_source_is_valid(false, true, Some(4), &binding);
    let lookalike = parent_source_is_valid(false, true, Some(4), &wrong);
    let continuation = parent_source_is_valid(true, true, Some(4), &binding);
    assert((observed ==> external_event && !has_continuation && revision is Some && revision != Some(0)) && root && !lookalike && !continuation); // checks media_parent_source with media_parent_requires_exact_binding_prefix in media_source_requires_a_live_window_and_revisioned_binding_parent
}

} // verus!
