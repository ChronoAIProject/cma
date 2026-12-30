use cma_runtime_wire::desktop_ownership::wire as desktop_header_wire;
use cma_runtime_wire::desktop_ownership::diagnostics::{desktop_attempt_text, desktop_attempt_value};

verus! {

pub fn check_desktop_attempt_text(first: Option<&str>, repeated: bool) {
    let actual = desktop_attempt_text(first, repeated);
    let ghost admitted = first.is_some() && !repeated && first.unwrap().spec_bytes().len() == 36;
    assert((admitted && actual == first) || (!admitted && actual.is_none())); // checks desktop_attempt_text_rule with check_desktop_attempt_text in desktop_header::desktop_attempt_header_requires_one_version_four_uuid
}

pub fn check_desktop_attempt_version(value: u128, version: usize) {
    let actual = desktop_attempt_value(value, version);
    assert((actual == Some(value)) == (version == 4) && (actual.is_none() == (version != 4))); // checks desktop_attempt_value_rule with check_desktop_attempt_version in desktop_header::desktop_attempt_header_requires_one_version_four_uuid
}

pub fn check_desktop_header_single<T: Copy>(first: Option<T>, repeated: bool) {
    let ghost expected = match (first, repeated) {
        (Some(value), false) => Some(value),
        _ => None,
    };
    let actual = desktop_header_wire::desktop_header_single(first, repeated);
    assert(actual == expected); // checks desktop_header_single_rule with check_desktop_header_single in desktop_header::desktop_header_requires_one_state_field
}

pub fn check_desktop_header_state(first: Option<&[u8]>, repeated: bool) {
    let value = desktop_header_wire::desktop_header_single(first, repeated);
    let actual = desktop_header_wire::desktop_header_classify(value);
    let ghost failed = seq![102u8, 97u8, 105u8, 108u8, 101u8, 100u8];
    let ghost starting = seq![115u8, 116u8, 97u8, 114u8, 116u8, 105u8, 110u8, 103u8];
    let ghost is_failure = !repeated && first.is_some() && first.unwrap()@ == failed;
    let ghost is_startup = !repeated && first.is_some() && first.unwrap()@ == starting;
    let ghost expected = if is_failure {
        Some("failed")
    } else if is_startup {
        Some("starting")
    } else {
        None
    };
    assert(actual == expected); // checks desktop_header_state_rule with check_desktop_header_state in desktop_header::desktop_header_classifies_exact_bytes_only

    let terminal = desktop_header_wire::desktop_header_is_failed(actual);
    proof {
        reveal_strlit("failed");
        reveal_strlit("starting");
    }
    assert(terminal == is_failure);
}

pub fn check_desktop_header_failed(state: Option<&str>) {
    let actual = desktop_header_wire::desktop_header_is_failed(state);
    assert(actual == (state.is_some() && state.unwrap()@ == "failed"@)); // checks desktop_header_failed_rule with check_desktop_header_failed in desktop_header::desktop_header_classifies_exact_bytes_only
}

proof fn desktop_header_literal_rules() {
    reveal_strlit("failed");
    reveal_strlit("starting");
    reveal_strlit("Failed");
    assert(desktop_header_wire::desktop_header_single_rule(None::<u8>, false) == None);
    assert(desktop_header_wire::desktop_header_single_rule(Some(7u8), false) == Some(7u8));
    assert(desktop_header_wire::desktop_header_single_rule(Some(7u8), true) == None);
    assert(desktop_header_wire::desktop_header_state_rule(None) == None);
    assert(desktop_header_wire::desktop_header_failed_rule(Some("failed")));
    assert(!desktop_header_wire::desktop_header_failed_rule(Some("starting")));
    assert(!desktop_header_wire::desktop_header_failed_rule(Some("Failed")));
    assert(!desktop_header_wire::desktop_header_failed_rule(None));
}

}
