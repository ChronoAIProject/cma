use cma_runtime_wire::provider_finality::provider_finality_identifier_rule;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {
pub open spec fn metadata_text_rule(text: &str, bound: usize, valid: bool) -> bool {
    valid <==> (text.spec_bytes().len() <= bound && provider_finality_identifier_rule(text@))
}

pub open spec fn ascii_decimal_byte(byte: u8) -> bool { 48 <= byte <= 57 }

pub open spec fn ascii_decimal_sequence(bytes: Seq<u8>) -> bool {
    forall |i: int| 0 <= i < bytes.len() ==> ascii_decimal_byte(#[trigger] bytes[i])
}

pub open spec fn decimal_bytes_value(bytes: Seq<u8>) -> int
    decreases bytes.len(),
{
    if bytes.len() == 0 { 0 } else { 10 * decimal_bytes_value(bytes.drop_last()) + bytes.last() as int - 48 }
}

pub open spec fn metadata_generation_rule(bytes: Seq<u8>, result: Option<u64>) -> bool {
    let value = decimal_bytes_value(bytes);
    result == if bytes.len() > 0 && bytes[0] != b'0' && ascii_decimal_sequence(bytes) && 0 < value <= u64::MAX {
        Some(value as u64)
    } else {
        None
    }
}

}
