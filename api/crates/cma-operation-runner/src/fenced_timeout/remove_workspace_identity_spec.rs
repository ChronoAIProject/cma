use cma_runtime_wire::agent_process_identity::decimal_bytes_value;

verus! {

pub open spec fn removal_prefix_matches(raw: Seq<u8>, prefix: Seq<u8>) -> bool {
    prefix.len() <= raw.len() && raw.take(prefix.len() as int) =~= prefix
}

pub open spec fn removal_suffix_rule(raw: Seq<u8>, prefix: Seq<u8>, result: Option<&[u8]>) -> bool {
    match result {
        Some(tail) => removal_prefix_matches(raw, prefix) && tail@ == raw.skip(prefix.len() as int),
        None => !removal_prefix_matches(raw, prefix),
    }
}

pub open spec fn removal_number(digits: Seq<u8>) -> Option<u64> {
    let value = decimal_bytes_value(digits);
    if digits =~= seq![b'1'] {
        Some(1)
    } else if digits.len() > 0 && digits[0] != b'0' && 1 < value <= u64::MAX
        && (forall |i: int| 0 <= i < digits.len() ==> 48 <= #[trigger] digits[i] <= 57)
    {
        Some(value as u64)
    } else {
        None
    }
}

pub open spec fn removal_number_result(digits: Seq<u8>, result: Option<u64>) -> bool {
    result == removal_number(digits)
}

pub open spec fn scoped_removal_identity_rule(
    workspace: &str, operation_id: &str, result: Option<RemovalIdentity>,
) -> bool {
    result == decoded_removal_identity(workspace@, operation_id@)
}

pub open spec fn decoded_removal_identity(workspace: Seq<char>, operation_id: Seq<char>) -> Option<RemovalIdentity> {
    let prefix = vstd::utf8::encode_utf8("workspace:"@ + workspace);
    let raw = vstd::utf8::encode_utf8(operation_id);
    let tail = raw.skip(prefix.len() as int);
    let revision = b":remove:"@;
    let predecessor = b":remove-after:"@;
    if !removal_prefix_matches(raw, prefix) {
        None
    } else if removal_prefix_matches(tail, revision) {
        match removal_number(tail.skip(revision.len() as int)) {
            Some(number) => Some(RemovalIdentity::Revision(number)),
            None => None,
        }
    } else if removal_prefix_matches(tail, predecessor) {
        match removal_number(tail.skip(predecessor.len() as int)) {
            Some(number) => Some(RemovalIdentity::PredecessorFence(number)),
            None => None,
        }
    } else {
        None
    }
}

}
