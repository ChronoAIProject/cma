use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn binding_preparation_header(bytes: Seq<u8>) -> bool {
    bytes.len() == 70 && bytes[0] == b'b' && bytes[1] == b'p' && bytes[2] == b'r'
        && bytes[3] == b'e' && bytes[4] == b'p' && bytes[5] == b'_'
}

pub open spec fn binding_preparation_digit(byte: u8) -> bool {
    b'0' <= byte <= b'9' || b'a' <= byte <= b'f'
}

pub open spec fn binding_generation_guard_rule(
    guard: &BindingGenerationGuard, current: u64, accepted: bool,
) -> bool {
    let operation = vstd::utf8::encode_utf8(guard.operation_id@);
    accepted == (guard.generation == current && binding_preparation_header(operation)
        && forall|i: int| 6 <= i < operation.len() ==> binding_preparation_digit(#[trigger] operation[i]))
}

}
