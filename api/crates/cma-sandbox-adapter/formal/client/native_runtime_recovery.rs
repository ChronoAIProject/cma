use cma_sandbox_adapter::runtime_recovery_policy::*;
use vstd::prelude::*;

verus! {

pub fn release_requires_all_retained_pod_binding_fields() {
    proof { reveal_strlit("sandbox"); reveal_strlit("sandbox-uid"); reveal_strlit("pod"); reveal_strlit("pod-uid"); reveal_strlit("container"); reveal_strlit("other"); }
    let before = RetainedPodBinding { sandbox_name: "sandbox", sandbox_uid: "sandbox-uid", pod_name: "pod", pod_uid: "pod-uid", ipv6: false, address: 1, generation: Some(7), container: Some("container"), restarts: Some(0) };
    let exact = retained_pod_binding_matches(before, before);
    let sandbox = retained_pod_binding_matches(RetainedPodBinding { sandbox_name: "other", ..before }, before);
    let sandbox_uid = retained_pod_binding_matches(RetainedPodBinding { sandbox_uid: "other", ..before }, before);
    let pod = retained_pod_binding_matches(RetainedPodBinding { pod_name: "other", ..before }, before);
    let pod_uid = retained_pod_binding_matches(RetainedPodBinding { pod_uid: "other", ..before }, before);
    let ip_family = retained_pod_binding_matches(RetainedPodBinding { ipv6: true, ..before }, before);
    let ip_address = retained_pod_binding_matches(RetainedPodBinding { address: 2, ..before }, before);
    let generation = retained_pod_binding_matches(RetainedPodBinding { generation: None, ..before }, before);
    let container = retained_pod_binding_matches(RetainedPodBinding { container: None, ..before }, before);
    let restarts = retained_pod_binding_matches(RetainedPodBinding { restarts: Some(1), ..before }, before);
    assert(exact && !sandbox && !sandbox_uid && !pod && !pod_uid && !ip_family && !ip_address && !generation && !container && !restarts); // checks retained_pod_binding_matches_rule with native_runtime_recovery::release_requires_all_retained_pod_binding_fields in native_runtime_recovery::native_recovery_requires_exact_sandbox_and_complete_container_identity
}

pub fn recovery_arguments_refuse_nul_but_allow_other_bytes() {
    let accepted = recovery_arg_no_nul(&[1u8, 255u8]);
    let refused = recovery_arg_no_nul(&[1u8, 0u8, 255u8]);
    assert(accepted && !refused); // checks recovery_arg_no_nul_rule with native_runtime_recovery::recovery_arguments_refuse_nul_but_allow_other_bytes in native_runtime_recovery::native_recovery_command_checks_raw_argv_and_exact_byte_limits
}

pub fn recovery_argument_sum_keeps_the_last_byte() {
    let exact = recovery_argument_size(65535, 1);
    let over = recovery_argument_size(65535, 2);
    let already_full = recovery_argument_size(65536, 0);
    let overflow = recovery_argument_size(usize::MAX, 1);
    assert(exact == Some(65536) && already_full == Some(65536) && over == None && overflow == None); // checks recovery_argument_size_rule with native_runtime_recovery::recovery_argument_sum_keeps_the_last_byte in native_runtime_recovery::native_recovery_command_checks_raw_argv_and_exact_byte_limits
}

pub fn the_command_checks_the_path_and_input_together() {
    let valid: &[u8] = &[b'/', b'x'];
    let relative: &[u8] = &[b'x'];
    proof {
        assert(valid@ =~= seq![b'/', b'x']);
        assert(relative@ =~= seq![b'x']);
    }
    let exact = recovery_command_allowed(valid, &[], 65536);
    let oversize = recovery_command_allowed(valid, &[], 65537);
    let invalid_path = recovery_command_allowed(relative, &[], 0);
    assert(exact && !oversize && !invalid_path); // checks recovery_command_bound_rule with native_runtime_recovery::the_command_checks_the_path_and_input_together in native_runtime_recovery::native_recovery_command_checks_raw_argv_and_exact_byte_limits
}

pub fn runtime_recovery_preserves_both_sandbox_fields() {
    proof { reveal_strlit("name"); reveal_strlit("uid"); reveal_strlit("other"); }
    let matched = recovery_sandbox_matches("name", "uid", "name", "uid");
    let new_name = recovery_sandbox_matches("name", "uid", "other", "uid");
    let new_uid = recovery_sandbox_matches("name", "uid", "name", "other");
    assert(matched && !new_name && !new_uid); // checks recovery_sandbox_rule with native_runtime_recovery::runtime_recovery_preserves_both_sandbox_fields in native_runtime_recovery::native_recovery_requires_exact_sandbox_and_complete_container_identity
}

pub fn recovery_output_includes_the_last_permitted_byte() {
    let exact = recovery_output_fits(65536);
    let over = recovery_output_fits(65537);
    assert(exact && !over); // checks recovery_output_rule with native_runtime_recovery::recovery_output_includes_the_last_permitted_byte in native_runtime_recovery::native_recovery_command_checks_raw_argv_and_exact_byte_limits
}

}
