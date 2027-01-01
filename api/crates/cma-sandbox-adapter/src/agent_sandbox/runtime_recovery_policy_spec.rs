verus! {

pub open spec fn recovery_arg_no_nul_rule(bytes: Seq<u8>, result: bool) -> bool {
    result <==> (forall |i: int| 0 <= i < bytes.len() ==> #[trigger] bytes[i] != 0)
}

pub open spec fn recovery_argument_size_rule(total: usize, next: usize, result: Option<usize>) -> bool {
    let size = total as int + next;
    result == if size <= ARGUMENT_LIMIT {
        Some(size as usize)
    } else {
        None
    }
}

pub open spec fn recovery_arg_bytes(arg: String) -> Seq<u8> {
    vstd::utf8::encode_utf8(arg@)
}

pub open spec fn recovery_arg_prefix_bytes(args: Seq<String>, count: nat) -> int
    decreases count,
{
    if count == 0 {
        0
    } else {
        recovery_arg_prefix_bytes(args, (count - 1) as nat)
            + recovery_arg_bytes(args[count - 1]).len()
    }
}

pub open spec fn recovery_command_bound_rule(
    program: Seq<u8>, args: Seq<String>, input_len: usize, result: bool,
) -> bool {
    result <==> program.len() > 0 && program[0] == b'/'
        && recovery_arg_no_nul_rule(program, true) && program.len() <= ARGUMENT_LIMIT
        && args.len() <= 64 && input_len <= IO_LIMIT
        && (forall |i: int| 0 <= i < args.len()
            ==> recovery_arg_no_nul_rule(recovery_arg_bytes(#[trigger] args[i]), true))
        && (forall |i: nat| i <= args.len()
            ==> program.len() + #[trigger] recovery_arg_prefix_bytes(args, i) <= ARGUMENT_LIMIT)
}

pub open spec fn recovery_sandbox_rule(
    name: &str, uid: &str, retained_name: &str, retained_uid: &str, result: bool,
) -> bool {
    result <==> name@ == retained_name@ && uid@ == retained_uid@
}

pub open spec fn recovery_output_rule(bytes: usize, result: bool) -> bool {
    result <==> bytes <= IO_LIMIT
}

pub open spec fn retained_pod_binding_matches_rule(
    actual: RetainedPodBinding<'_>, expected: RetainedPodBinding<'_>, result: bool,
) -> bool {
    let container = match (actual.container, expected.container) {
        (Some(actual), Some(expected)) => actual@ == expected@,
        (None, None) => true,
        _ => false,
    };
    result <==> (actual.sandbox_name@, actual.sandbox_uid@, actual.pod_name@, actual.pod_uid@)
        == (expected.sandbox_name@, expected.sandbox_uid@, expected.pod_name@, expected.pod_uid@)
        && (actual.ipv6, actual.address) == (expected.ipv6, expected.address)
        && actual.generation == expected.generation
        && container && actual.restarts == expected.restarts
}

}
