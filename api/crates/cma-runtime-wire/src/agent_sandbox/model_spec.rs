use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn lower_alphanumeric(byte: u8) -> bool {
    48 <= byte <= 57 || 97 <= byte <= 122
}

pub open spec fn dns_label_rule(bytes: Seq<u8>) -> bool {
    1 <= bytes.len() <= 63
        && lower_alphanumeric(bytes[0])
        && lower_alphanumeric(bytes[bytes.len() - 1])
        && forall |i: int| 0 <= i < bytes.len() ==>
            lower_alphanumeric(#[trigger] bytes[i]) || bytes[i] == 45
}

pub open spec fn dns_label_list_rule(values: Seq<&str>, accepted: bool) -> bool {
    accepted == (forall |i: int| 0 <= i < values.len()
        ==> dns_label_rule((#[trigger] values[i]).spec_bytes()))
}

}
