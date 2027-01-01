use cma_sandbox_domain::agent::lifecycle::{flag_unset, unset_flag_rule};
use cma_sandbox_domain::dependency_diagnostics::response_integrity::{bare_file_name, bare_file_name_rule, path_separator};
use cma_sandbox_domain::dependency_diagnostics::*;
use vstd::prelude::*;

verus! {

pub fn check_operation_entry() {
    let first = operation_entry(Operation::Authentication);
    let file = operation_entry(Operation::FileContent);
    let ghost exact = first.0 == 0 && first.1@ == "authentication"@ && file.0 == 1 && file.1@ == "file_content"@;
    assert(exact); // checks operation_entry_rule with dependency_diagnostics_client::check_operation_entry in dependency_labels::each_operation_keeps_its_label
}

pub fn check_dependency_entry() {
    let first = dependency_entry(Dependency::Local);
    let runtime = dependency_entry(Dependency::Runtime);
    let ghost exact = first.0 == 0 && first.1@ == "local"@ && runtime.0 == 3 && runtime.1@ == "runtime"@;
    assert(exact); // checks dependency_entry_rule with dependency_diagnostics_client::check_dependency_entry in dependency_labels::each_dependency_keeps_its_label
}

pub fn check_reason_entry() {
    let limited = reason_entry(Reason::RateLimited);
    let last = reason_entry(Reason::Unknown);
    let ghost exact = limited.0 == 8 && limited.1@ == "http_429"@ && last.0 == 24 && last.1@ == "unknown"@;
    assert(exact); // checks reason_entry_rule with dependency_diagnostics_client::check_reason_entry in dependency_labels::each_reason_keeps_its_label
}

pub fn check_keep_first(first: u8, second: u8) {
    let kept = keep_first(Some(first), second);
    let new = keep_first(None, second);
    let ghost exact = kept == first && new == second;
    assert(exact); // checks keep_first_rule with dependency_diagnostics_client::check_keep_first in dependency_labels::the_first_value_stays
}

pub fn check_reported_failure() {
    let known = reported_failure(Some(Failure { dependency: Dependency::Storage, reason: Reason::Corrupt }));
    let none = reported_failure(None);
    let ghost exact = known.dependency is Storage && known.reason is Corrupt && none.dependency is Local && none.reason is Unknown;
    assert(exact); // checks reported_failure_rule with dependency_diagnostics_client::check_reported_failure in dependency_labels::a_failure_without_a_cause_is_unknown
}

pub fn check_counter_index() {
    let first = counter_index(Operation::Authentication, Failure { dependency: Dependency::Local, reason: Reason::Unavailable });
    let inner = counter_index(Operation::FileContent, Failure { dependency: Dependency::Runtime, reason: Reason::RateLimited });
    let last = counter_index(Operation::ModelList, Failure { dependency: Dependency::AuthenticationAuthority, reason: Reason::Unknown });
    let ghost exact = first == 0 && inner == 233 && last == 449;
    assert(exact); // checks counter_index_rule with dependency_diagnostics_client::check_counter_index in dependency_labels::each_failure_has_its_own_counter
}

pub fn check_bare_file_name(name: &'static str, path: &'static str)
    requires
        forall |i: int| 0 <= i < vstd::utf8::encode_utf8(name@).len() ==> !path_separator(#[trigger] vstd::utf8::encode_utf8(name@)[i]),
        vstd::utf8::encode_utf8(path@).len() > 0, vstd::utf8::encode_utf8(path@)[0] == 47,
{
    let kept = bare_file_name(name);
    let hidden = bare_file_name(path);
    proof {
        assert(path_separator(vstd::utf8::encode_utf8(path@)[0]));
    }
    let ghost exact = kept@ == name@ && hidden@ == ""@;
    assert(exact); // checks bare_file_name_rule with dependency_diagnostics_client::check_bare_file_name in dependency_labels::a_source_path_is_never_kept
}

pub fn check_unset_flag() {
    let absent = flag_unset(&false);
    let present = flag_unset(&true);
    let ghost exact = absent && !present;
    assert(exact); // checks unset_flag_rule with dependency_diagnostics_client::check_unset_flag in dependency_labels::a_flag_is_left_out_while_it_is_not_set
}

} // verus!
