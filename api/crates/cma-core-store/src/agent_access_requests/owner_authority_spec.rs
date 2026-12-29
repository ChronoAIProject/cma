use vstd::prelude::proof;

verus! {

pub open spec fn encoded_control_at(bytes: Seq<u8>, i: int) -> bool {
    ||| bytes[i] <= 31
    ||| bytes[i] == 127
    ||| (bytes[i] == 194 && i + 1 < bytes.len() && 128 <= bytes[i + 1] <= 159)
}

pub open spec fn control_free_text(bytes: Seq<u8>, clean: bool) -> bool {
    clean <==> forall |i: int| 0 <= i < bytes.len() ==> !#[trigger] encoded_control_at(bytes, i)
}

pub open spec fn authority_prefix_matches(value: Seq<u8>, prefix: Seq<u8>, matches: bool) -> bool {
    matches <==> {
        &&& prefix.len() <= value.len()
        &&& forall |i: int| 0 <= i < prefix.len() ==> value[i] == prefix[i]
    }
}

pub open spec fn owner_api_identifier(bytes: Seq<u8>, valid: bool) -> bool {
    valid <==> {
        &&& bytes.len() >= 75
        &&& bytes[74] == b':'
        &&& forall |i: int| 10 <= i < 74 ==> crate::rules::lower_hex_digit(bytes[i])
    }
}

pub open spec fn decimal_digit(byte: u8) -> bool {
    48 <= byte <= 57
}

pub open spec fn numeral_start(bytes: Seq<u8>, offset: int) -> int {
    if 0 <= offset < bytes.len() && bytes[offset] == b'+' { offset + 1 } else { offset }
}

pub open spec fn numeral_value(bytes: Seq<u8>, start: int, end: int) -> nat
    decreases end - start,
{
    if end <= start {
        0
    } else {
        10 * numeral_value(bytes, start, end - 1) + (bytes[end - 1] as int - 48) as nat
    }
}

pub proof fn numeral_value_grows(bytes: Seq<u8>, start: int, split: int, end: int)
    requires 0 <= start <= split <= end <= bytes.len(),
    ensures numeral_value(bytes, start, split) <= numeral_value(bytes, start, end),
    decreases end - split,
{
    if split < end {
        numeral_value_grows(bytes, start, split, end - 1);
    }
}

pub open spec fn positive_u64_decimal_suffix(bytes: Seq<u8>, offset: usize, valid: bool) -> bool {
    let start = numeral_start(bytes, offset as int);
    let value = numeral_value(bytes, start, bytes.len() as int);
    valid <==> {
        &&& 1 <= value <= u64::MAX
        &&& start < bytes.len()
        &&& forall |i: int| start <= i < bytes.len() ==> decimal_digit(bytes[i])
    }
}

pub open spec fn owner_authority_matches(
    policy_revision: u64, grant_revision: Option<u64>, replay_principal: bool,
    id: Seq<u8>, accepted: bool,
) -> bool {
    accepted <==> {
        &&& policy_revision > 0
        &&& grant_revision.is_none()
        &&& !replay_principal
        &&& control_free_text(id, true)
        &&& ((authority_prefix_matches(id, PERSONAL_PREFIX@, true) && id.len() > 9)
            || (authority_prefix_matches(id, API_PREFIX@, true)
                && owner_api_identifier(id, true)
                && positive_u64_decimal_suffix(id, 75, true)))
    }
}

}
