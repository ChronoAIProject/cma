verus! {

pub open spec fn receiver_identity_prefix_result(byte_len: u64, bytes: [u8; 8]) -> bool {
    (((bytes@[0] as u64) << 56)
        | ((bytes@[1] as u64) << 48)
        | ((bytes@[2] as u64) << 40)
        | ((bytes@[3] as u64) << 32)
        | ((bytes@[4] as u64) << 24)
        | ((bytes@[5] as u64) << 16)
        | ((bytes@[6] as u64) << 8)
        | (bytes@[7] as u64)) == byte_len
}

pub open spec fn receiver_confirmation_prefix_result(
    confirmed_count: usize, registered_count: usize, complete: bool,
) -> bool {
    !complete <==> confirmed_count < registered_count || confirmed_count > registered_count
}

pub open spec fn receiver_registry_present_result(registered: &[&str], present: bool) -> bool {
    present <==> registered@.len() > 0
}

pub open spec fn receiver_acknowledged(acknowledged: Seq<&str>, name: Seq<char>) -> bool {
    exists |i: int| 0 <= i < acknowledged.len() && (#[trigger] acknowledged[i])@ == name
}

pub open spec fn receiver_acknowledgement_index_result(
    name: &str, acknowledged: &[&str], result: Option<usize>,
) -> bool {
    &&& (result is Some <==> receiver_acknowledged(acknowledged@, name@))
    &&& (result matches Some(index) ==> index < acknowledged@.len()
        && acknowledged@[index as int]@ == name@
        && (forall |i: int| 0 <= i < index ==> (#[trigger] acknowledged@[i])@ != name@))
}

pub open spec fn receiver_name_coverage_result(
    registered: &[&str], acknowledged: &[&str], complete: bool,
) -> bool {
    complete <==> forall |i: int| 0 <= i < registered@.len() ==>
        #[trigger] receiver_acknowledged(acknowledged@, registered@[i]@)
}

}
