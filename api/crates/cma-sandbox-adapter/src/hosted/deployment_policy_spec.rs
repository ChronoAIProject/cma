verus! {
pub open spec fn oci_edge(byte: u8) -> bool {
    ||| 48 <= byte <= 57
    ||| 65 <= byte <= 90
    ||| 97 <= byte <= 122
}
pub open spec fn oci_name_character(byte: u8) -> bool {
    oci_edge(byte) || byte == 46 || byte == 95 || byte == 45 || byte == 47 || byte == 58
}
pub open spec fn oci_hex_character(byte: u8) -> bool {
    48 <= byte <= 57 || 97 <= byte <= 102
}
pub open spec fn oci_name_byte_rule(byte: u8, valid: bool) -> bool {
    valid <==> oci_name_character(byte)
}
pub open spec fn oci_name_edge_rule(byte: u8, valid: bool) -> bool {
    valid <==> oci_edge(byte)
}
pub open spec fn oci_digest_byte_rule(byte: u8, valid: bool) -> bool {
    valid <==> oci_hex_character(byte)
}
pub open spec fn oci_name_valid(name: Seq<u8>) -> bool {
    &&& 1 <= name.len() <= 2048
    &&& oci_edge(name[0]) && oci_edge(name[name.len() as int - 1])
    &&& forall|i: int| 0 <= i < name.len() ==> oci_name_character(#[trigger] name[i])
    &&& forall|i: int| 0 < i < name.len() ==> !(name[i - 1] == 47u8 && (#[trigger] name[i]) == 47u8)
}
pub open spec fn oci_reference_valid_rule(name: Seq<u8>, digest: Seq<u8>, valid: bool) -> bool {
    valid <==> (oci_name_valid(name)
        && digest.len() == 64
        && forall|i: int| 0 <= i < digest.len() ==> oci_hex_character(#[trigger] digest[i]))
}
pub open spec fn image_reference_rule(parts: Option<(&[u8], &[u8])>, result: ImageReference) -> bool {
    match parts {
        None => result == ImageReference::MissingDigest,
        Some((name, digest)) => {
            &&& (result == ImageReference::Valid <==> oci_reference_valid_rule(name@, digest@, true))
            &&& (result == ImageReference::Invalid <==> oci_reference_valid_rule(name@, digest@, false))
        },
    }
}
pub open spec fn positive_generation_rule(generation: u64, valid: bool) -> bool {
    valid <==> generation >= 1
}
pub open spec fn positive_capacity_rule(cpu: u32, memory: u32, valid: bool) -> bool {
    valid <==> (cpu >= 1 && memory >= 1)
}
}
