//! Admit only the original bounded recovery command and runtime evidence.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("runtime_recovery_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const IO_LIMIT: usize = 64 * 1024;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const ARGUMENT_LIMIT: usize = 64 * 1024;

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_arg_no_nul_rule(bytes@, result)))]
pub fn recovery_arg_no_nul(bytes: &[u8]) -> bool {
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= bytes.len(),
            forall |i: int| 0 <= i < index ==> #[trigger] bytes@[i] != 0,
        decreases bytes.len() - index,
    ))]
    for index in 0..bytes.len() {
        if bytes[index] == 0 {
            return false;
        }
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_argument_size_rule(total, next, result)))]
pub fn recovery_argument_size(total: usize, next: usize) -> Option<usize> {
    if total > ARGUMENT_LIMIT || next > ARGUMENT_LIMIT - total {
        None
    } else {
        Some(total + next)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_command_bound_rule(program@, args@, input_len, result)))]
pub fn recovery_command_allowed(program: &[u8], args: &[String], input_len: usize) -> bool {
    if program.is_empty()
        || program[0] != b'/'
        || !recovery_arg_no_nul(program)
        || program.len() > ARGUMENT_LIMIT
        || args.len() > 64
        || input_len > IO_LIMIT
    {
        return false;
    }
    let mut total = program.len();
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= args.len(), args.len() <= 64, input_len <= IO_LIMIT,
            program.len() > 0, program@[0] == b'/',
            recovery_arg_no_nul_rule(program@, true), program.len() <= ARGUMENT_LIMIT,
            total as int == program.len() + recovery_arg_prefix_bytes(args@, index as nat),
            forall |i: int| 0 <= i < index ==> recovery_arg_no_nul_rule(recovery_arg_bytes(#[trigger] args@[i]), true),
            forall |i: nat| i <= index ==> program.len() + #[trigger] recovery_arg_prefix_bytes(args@, i) <= ARGUMENT_LIMIT,
        decreases args.len() - index,
    ))]
    for index in 0..args.len() {
        let bytes = args[index].as_str().as_bytes();
        if !recovery_arg_no_nul(bytes) {
            return false;
        }
        let Some(next) = recovery_argument_size(total, bytes.len()) else {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(recovery_arg_prefix_bytes(args@, (index + 1) as nat)
                    == recovery_arg_prefix_bytes(args@, index as nat) + bytes.len());
            }
            return false;
        };
        total = next;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_sandbox_rule(name, uid, retained_name, retained_uid, result)))]
pub fn recovery_sandbox_matches(
    name: &str,
    uid: &str,
    retained_name: &str,
    retained_uid: &str,
) -> bool {
    name == retained_name && uid == retained_uid
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_output_rule(bytes, result)))]
pub fn recovery_output_fits(bytes: usize) -> bool {
    bytes <= IO_LIMIT
}

#[derive(Clone, Copy)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RetainedPodBinding<'a> {
    pub sandbox_name: &'a str,
    pub sandbox_uid: &'a str,
    pub pod_name: &'a str,
    pub pod_uid: &'a str,
    pub ipv6: bool,
    pub address: u128,
    pub generation: Option<u64>,
    pub container: Option<&'a str>,
    pub restarts: Option<i32>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_pod_binding_matches_rule(actual, expected, result)))]
pub fn retained_pod_binding_matches(
    actual: RetainedPodBinding<'_>,
    expected: RetainedPodBinding<'_>,
) -> bool {
    let same_container = match (actual.container, expected.container) {
        (Some(actual), Some(expected)) => actual == expected,
        (None, None) => true,
        _ => false,
    };
    actual.sandbox_name == expected.sandbox_name
        && actual.sandbox_uid == expected.sandbox_uid
        && actual.pod_name == expected.pod_name
        && actual.pod_uid == expected.pod_uid
        && actual.ipv6 == expected.ipv6
        && actual.address == expected.address
        && actual.generation == expected.generation
        && same_container
        && actual.restarts == expected.restarts
}
