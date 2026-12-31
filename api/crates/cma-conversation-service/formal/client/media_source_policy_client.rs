use cma_conversation_service::media_continuations::{media_binding_suffix, parent_source_is_valid, source_window_is_current};
use vstd::string::{is_ascii_spec_bytes, StringSliceAdditionalSpecFns};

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


pub fn media_binding_suffix_preserves_the_provider_id(authority: &str) {
    proof {
        reveal_strlit("binding:x");
        reveal_strlit("binding:");
        reveal_strlit("Binding:x");
        reveal_strlit("x");
        is_ascii_spec_bytes("binding:x");
        is_ascii_spec_bytes("binding:");
        is_ascii_spec_bytes("Binding:x");
        is_ascii_spec_bytes("x");
    }
    let projected = media_binding_suffix(authority);
    if let Some(id) = projected {
        assert(authority.spec_bytes().len() == id.spec_bytes().len() + 8);
        assert(authority.spec_bytes()[7] == b':');
    }
    let binding = media_binding_suffix("binding:x");
    assert(match binding { Some(id) => id.spec_bytes() == "x".spec_bytes(), None => false }); // checks media_binding_suffix_rule with media_binding_suffix_preserves_the_provider_id in media_attestation_uses_the_exact_provider_binding_suffix
    let empty = media_binding_suffix("binding:");
    assert(match empty { Some(id) => id.spec_bytes().len() == 0, None => false });
    let foreign = media_binding_suffix("Binding:x");
    assert(foreign is None);
}

} // verus!
