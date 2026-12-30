use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn retained_channel_id_byte(byte: u8) -> bool {
    b'0' <= byte <= b'9'
        || b'A' <= byte <= b'Z'
        || b'a' <= byte <= b'z'
        || set![b'_', b'-', b'.', b':'].contains(byte)
}

pub open spec fn retained_channel_id_shape(value: Seq<u8>) -> bool {
    1 <= value.len() <= 128
        && forall |i: int| 0 <= i < value.len() ==> retained_channel_id_byte(#[trigger] value[i])
}

pub open spec fn retained_channel_identifier_rule(value: &str, result: bool) -> bool {
    result == retained_channel_id_shape(value.spec_bytes())
}

pub open spec fn retained_channel_reference_rule(reference: ChannelBindingIdentity, result: bool) -> bool {
    let identifiers = retained_channel_id_shape(reference.binding.spec_bytes())
        && retained_channel_id_shape(reference.bridge.spec_bytes())
        && retained_channel_id_shape(reference.partition.spec_bytes());
    let lineage = match reference.previous {
        Some(id) => reference.generation != 1
            && retained_channel_id_shape(id.spec_bytes())
            && id@ != reference.binding@,
        None => reference.generation == 1,
    };
    result == (identifiers && 1 <= reference.generation <= i64::MAX && lineage)
}

}
