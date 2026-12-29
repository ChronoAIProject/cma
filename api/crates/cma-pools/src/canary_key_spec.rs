use vstd::prelude::{proof, proof_decl};

use vstd::string::StringSliceAdditionalSpecFns;

verus! {
pub open spec fn reserved_canary_key(key: &str, r: bool) -> bool {
    let bytes = key.spec_bytes();
    r == (bytes.len() == 256 && bytes.take(15) =~=
        seq![114u8, 117u8, 110u8, 116u8, 105u8, 109u8, 101u8, 45u8, 99u8, 97u8, 110u8, 97u8, 114u8, 121u8, 47u8])
}

pub open spec fn canary_key_parse(key: &str, r: Option<&str>) -> bool {
    let bytes = key.spec_bytes();
    let accepted = reserved_canary_key(key, true)
        && (forall |i: int| 15 <= i < 47 ==> crate::runtime_pointer::hex_digit(#[trigger] bytes[i]))
        && (forall |i: int| 47 <= i < 256 ==> #[trigger] bytes[i] == 46);
    match r {
        None => !accepted,
        Some(id) => accepted && id.spec_bytes() == bytes.subrange(15,47),
    }
}

pub open spec fn canary_profile_key(operation_id: &str, kind: &str, result: String) -> bool {
    result@ == "runtime-canary-profile:"@ + operation_id@ + ":"@ + kind@
}

pub open spec fn canary_admission_key(id: &str, result: String) -> bool {
    let unpadded = "runtime-canary/"@ + id@;
    &&& result@.len() == unpadded.len() + (241 - id.spec_bytes().len())
    &&& result@.take(unpadded.len() as int) == unpadded
    &&& forall |i: int| unpadded.len() <= i < result@.len() ==> #[trigger] result@[i] == '.'
}
}
