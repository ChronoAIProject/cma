use cma_sandbox_adapter::connection::{
    metadata_ascii_fold, metadata_component_matches, metadata_target_allowed,
};
use vstd::prelude::*;

verus! {

spec fn compatible(left: int, right: int, fold_ascii: bool) -> bool {
    left == right || (fold_ascii && (
        (65 <= left <= 90 && right == left + 32)
        || (65 <= right <= 90 && left == right + 32)
    ))
}

spec fn component_allowed(received: Option<&[u8]>, expected: Option<&[u8]>, fold_ascii: bool) -> bool {
    match received {
        None => true,
        Some(received) => expected is Some && expected->Some_0@.len() == received@.len()
            && forall |i: int| 0 <= i < received@.len() ==>
                compatible((#[trigger] received@[i]) as int, expected->Some_0@[i] as int, fold_ascii),
    }
}

pub fn check_metadata_ascii_fold(byte: u8) {
    let result = metadata_ascii_fold(byte);
    let ghost in_uppercase = (b'A' as int) <= byte as int <= (b'Z' as int);
    assert((in_uppercase ==> result as int - byte as int == 32) && (!in_uppercase ==> result == byte)); // checks metadata_ascii_fold_rule with check_metadata_ascii_fold in metadata_authority_preserves_uri_and_host_comparison
    let lower = metadata_ascii_fold(b'Z');
    let other = metadata_ascii_fold(b'[');
    assert(lower == b'z' && other == b'[');
}

pub fn check_metadata_component(received: Option<&[u8]>, expected: Option<&[u8]>, fold_ascii: bool) {
    let result = metadata_component_matches(received, expected, fold_ascii);
    assert(result == component_allowed(received, expected, fold_ascii)); // checks metadata_component_rule with check_metadata_component in metadata_authority_preserves_uri_and_host_comparison

    let absent = metadata_component_matches(None, None, false);
    let unpinned = metadata_component_matches(Some(&[b'A']), None, true);
    let folded = metadata_component_matches(Some(&[b'A']), Some(&[b'a']), true);
    let exact = metadata_component_matches(Some(&[b'A']), Some(&[b'a']), false);
    assert(absent && !unpinned && folded && !exact);
}

pub fn check_metadata_target(
    authority: Option<&[u8]>, scheme: Option<&[u8]>, host: Option<&[u8]>,
    expected_authority: Option<&[u8]>, expected_scheme: Option<&[u8]>,
) {
    let result = metadata_target_allowed(authority, scheme, host, expected_authority, expected_scheme);
    let ghost expected = component_allowed(authority, expected_authority, true)
        && component_allowed(scheme, expected_scheme, true)
        && component_allowed(host, expected_authority, false);
    assert(result == expected); // checks metadata_target_rule with check_metadata_target in metadata_authority_preserves_uri_and_host_comparison

    let uri_case = metadata_target_allowed(Some(&[b'A']), None, None, Some(&[b'a']), None);
    let host_case = metadata_target_allowed(None, None, Some(&[b'A']), Some(&[b'a']), None);
    let changed_scheme = metadata_target_allowed(None, Some(&[b'H']), None, None, Some(&[b'S']));
    assert(uri_case && !host_case && !changed_scheme);
}

}
