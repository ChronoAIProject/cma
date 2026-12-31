use cma_sandbox_domain::runtime_update_records::{valid_version, terminal_request, valid_update_state, UpdateObservation};
use cma_types::resource_access::has_non_whitespace;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_retained_runtime_version(value: &str) {
    let accepted = valid_version(value);
    assert(accepted ==> forall |i: int| 0 <= i < value@.len() ==> { // checks retained_runtime_version_rule with runtime_update_records_client::check_retained_runtime_version in runtime_update_records::retained_versions_preserve_the_legacy_text_bound
        let scalar = #[trigger] value@[i];
        scalar > '\u{1f}' && (scalar < '\u{7f}' || scalar > '\u{9f}')
    });
    assert(accepted ==> value.spec_bytes().len() <= 512 && has_non_whitespace(value@));
    proof {
        reveal_strlit("v");
        reveal_strlit(" ");
        vstd::string::is_ascii_spec_bytes("v");
        assert("v"@[0] == 'v');
        assert(forall |i: int| 0 <= i < "v"@.len() ==> #[trigger] "v"@[i] == 'v');
    }
    let exact = valid_version("v");
    assert(exact);
    let blank = valid_version(" ");
    assert(!blank);
}

pub fn check_terminal_request() {
    let completed = terminal_request(Some("done"), None);
    let failed = terminal_request(None, Some("failed"));
    let outstanding = terminal_request(None, None);
    assert(completed && failed && !outstanding); // checks terminal_request_rule with runtime_update_records_client::check_terminal_request in runtime_update_records::terminal_requests_require_consistent_evidence
}

pub fn check_valid_update_state(when: &str, version: &str)
    requires !cma_types::clock::utc_text_result(when, None),
        cma_sandbox_domain::runtime_update_records::retained_runtime_version_rule(version, true),
{
    let completed = valid_update_state(when, version, Some(UpdateObservation {
        target: version, requested: when, started: Some(when), completed: Some(when), failed: None, failure: None,
    }));
    let conflicting = valid_update_state(when, version, Some(UpdateObservation {
        target: version, requested: when, started: Some(when), completed: Some(when), failed: Some(when), failure: None,
    }));
    assert(completed is Ok && conflicting is Err); // checks valid_update_state_rule with runtime_update_records_client::check_valid_update_state in runtime_update_records::terminal_requests_require_consistent_evidence
}

}
