verus! {

pub open spec fn provider_metadata_url_byte(byte: u8) -> bool {
    (b'A' <= byte <= b'Z') || (b'a' <= byte <= b'z') || (b'0' <= byte <= b'9')
        || byte == b'-' || byte == b'_'
}

pub open spec fn provider_metadata_label_shape(value: Seq<u8>, decoding: bool) -> bool {
    if decoding {
        value.len() == 45 && value[0] == b'h' && value[1] == b'.'
            && (value[2] == b'-' || value[2] == b'_')
    } else {
        value.len() == 43 && (value[0] == b'-' || value[0] == b'_')
    }
}

pub open spec fn provider_metadata_label_rule(value: Seq<u8>, decoding: bool, rewrite: bool) -> bool {
    let start = if decoding { 2int } else { 0int };
    rewrite == (provider_metadata_label_shape(value, decoding)
        && forall |i: int| start <= i < value.len() ==> provider_metadata_url_byte(#[trigger] value[i]))
}

}
